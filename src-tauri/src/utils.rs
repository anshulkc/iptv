use crate::types::{AppState, Channel, ChannelPreserve};
use crate::{
    log::log,
    m3u,
    settings::{get_default_record_path, get_settings},
    source_type, sql,
    types::Source,
    xtream,
};
use anyhow::{Context, Result, anyhow, bail};
use chrono::{DateTime, Local, Utc};
use directories::ProjectDirs;
use indexmap::IndexMap;
use regex::Regex;
use reqwest::{
    Client,
    header::{HeaderMap, HeaderValue},
};
use serde::Serialize;
use std::{
    collections::HashMap,
    env::{consts::OS, current_exe},
    fs::File,
    path::{Path, PathBuf},
    sync::LazyLock,
};
use tauri::{AppHandle, Emitter, State};
use tokio::io::AsyncWriteExt;
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;
use which::which;

const MACOS_POTENTIAL_PATHS: [&str; 3] = [
    "/opt/local/bin",    // MacPorts
    "/opt/homebrew/bin", // Homebrew on AARCH64 Mac
    "/usr/local/bin",    // Homebrew on AMD64 Mac
];

const DEFAULT_USER_AGENT: &str = "Fred TV";

static ILLEGAL_CHARS_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"[<>:"/\\|?*\x00-\x1F]"#).unwrap());

pub async fn refresh_source(source: Source) -> Result<()> {
    let id = source.id;
    match source.source_type {
        source_type::M3U => m3u::read_m3u8(source, true)?,
        source_type::M3U_LINK => m3u::get_m3u8_from_link(source, true).await?,
        source_type::XTREAM => xtream::get_xtream(source, true).await?,
        source_type::CUSTOM => {}
        _ => return Err(anyhow!("invalid source_type")),
    }
    if let Some(id) = id {
        sql::update_source_last_updated(id)?;
    }
    Ok(())
}

pub async fn refresh_all() -> Result<()> {
    refresh_sources(sql::get_sources()?, refresh_source).await
}

/// Refreshes every enabled source with `refresh`. A source that fails does
/// not stop the others; the failures are reported together at the end.
async fn refresh_sources<F, Fut>(sources: Vec<Source>, refresh: F) -> Result<()>
where
    F: Fn(Source) -> Fut,
    Fut: Future<Output = Result<()>>,
{
    let mut failed: Vec<String> = Vec::new();
    for source in sources.into_iter().filter(|source| source.enabled) {
        let name = source.name.clone();
        if let Err(e) = refresh(source).await {
            log_refresh(format!(
                "{:?}",
                e.context(format!("Failed to refresh source {name}"))
            ));
            failed.push(name);
        }
    }
    if !failed.is_empty() {
        bail!("Failed to refresh: {}", failed.join(", "));
    }
    Ok(())
}

/// Logs a refresh problem. Tests print instead, so that they never write into
/// the real application log.
fn log_refresh(message: String) {
    #[cfg(not(test))]
    log(message);
    #[cfg(test)]
    eprintln!("{message}");
}

pub fn get_local_time(timestamp: i64) -> Result<DateTime<Local>> {
    let datetime = DateTime::<Utc>::from_timestamp(timestamp, 0).context("no time")?;
    Ok(DateTime::<Local>::from(datetime))
}

pub async fn download<R: tauri::Runtime>(
    state: State<'_, Mutex<AppState>>,
    app: AppHandle<R>,
    channel: Channel,
    download_id: &str,
    path: Option<String>,
) -> Result<()> {
    let source_id = channel.source_id.context("no source id provided")?;
    let source = sql::get_source_from_id(source_id)
        .with_context(|| format!("failed to fetch source with id {}", source_id))?;

    let downloads = state.lock().await.downloads.clone();
    _ = handle_max_streams(&source, &state)
        .await
        .map_err(|e| log(format!("{:?}", e)));

    let token = CancellationToken::new();
    _ = insert_play_token(source_id, download_id.to_string(), token.clone(), &state)
        .await
        .map_err(|e| log(format!("{:?}", e)));

    let headers = sql::get_channel_headers_by_id(channel.id.context("no channel id?")?)?;
    let mut client = Client::builder();
    let mut headers_map = HeaderMap::new();
    if let Some(headers) = headers.as_ref() {
        if let Some(origin) = headers.http_origin.as_ref() {
            headers_map.insert("Origin", HeaderValue::from_str(origin)?);
        }
        if let Some(referrer) = headers.referrer.as_ref() {
            headers_map.insert("Referer", HeaderValue::from_str(referrer)?);
        }
        if let Some(ignore_ssl) = headers.ignore_ssl {
            if ignore_ssl {
                client = client.danger_accept_invalid_certs(true);
            }
        }
    }
    let user_agent = headers
        .and_then(|f| f.user_agent)
        .or(source.stream_user_agent)
        .unwrap_or_else(|| DEFAULT_USER_AGENT.to_string());
    let client = client
        .user_agent(user_agent)
        .default_headers(headers_map)
        .build()?;
    let url = channel.url.clone().context("no url provided")?;
    let name = channel.name.clone();
    let mut response = client.get(&url).send().await?;
    let total_size = response.content_length().unwrap_or(0);
    let mut downloaded = 0;
    let path = match path {
        Some(p) => p,
        None => get_download_path(get_filename(name, url)?)?,
    };
    let mut file = tokio::fs::File::create(&path).await?;
    let mut send_threshold: f64 = 0.1;
    if !response.status().is_success() {
        let error = response.status();
        bail!("Failed to download movie: HTTP {error}")
    }

    let result: Result<()> = loop {
        tokio::select! {
          chunk = response.chunk() => {
               match chunk {
                   Ok(Some(chunk)) => {
                       if let Err(e) = file.write_all(&chunk).await {
                           break Err(e.into());
                       }
                       downloaded += chunk.len() as u64;
                       if total_size > 0 {
                           let progress: f64 = (downloaded as f64 / total_size as f64) * 100.0;
                           let progress = (progress * 10.0).trunc() / 10.0;
                           if progress > send_threshold {
                               let _ = app.emit(&format!("progress-{}", download_id), progress);
                               send_threshold = progress + 0.1 as f64;
                           }
                       }
                   }
                   Ok(None) => break Ok(()),
                   Err(e) => break Err(e.into()),
               }
          }
          _ = token.cancelled() => {
               break Err(anyhow!("download aborted"));
          }
        }
    };

    _ = remove_from_play_stop(state, &source_id, &download_id.to_string())
        .await
        .map_err(|e| log(format!("{:?}", e)));
    // The slot is free again for the offline download queue.
    downloads.wake();

    if let Err(e) = &result {
        if e.to_string() == "download aborted" {
            drop(file);
            let _ = tokio::fs::remove_file(path).await;
            bail!("download aborted");
        }
    }
    result
}

pub async fn remove_from_play_stop(
    state: State<'_, Mutex<AppState>>,
    source_id: &i64,
    key: &str,
) -> Result<Option<CancellationToken>> {
    let mut state = state.lock().await;
    let map = state
        .play_stop
        .get_mut(&source_id)
        .context("no indexMap for sourceId")?;
    Ok(map.shift_remove(key))
}

pub async fn handle_max_streams(source: &Source, state: &State<'_, Mutex<AppState>>) -> Result<()> {
    let max_streams = source.max_streams.unwrap_or(1);
    let mut guard = state.lock().await;
    let channels = guard
        .play_stop
        .get_mut(source.id.as_ref().context("no id")?);
    if channels.is_none() {
        return Ok(());
    }
    let channels = channels.context("no channels")?;
    if channels.len() < max_streams.into() {
        return Ok(());
    }
    let (_, token) = channels
        .shift_remove_index(eviction_index(channels))
        .context("failed to remove channel from indexMap")?;
    token.cancel();
    Ok(())
}

/// Slot keys of the offline download queue start with this.
pub const DOWNLOAD_SLOT_PREFIX: &str = "download:";

/// Which slot gives way when a source is full: a queued download if there is
/// one (it resumes later by itself), else the oldest entry.
fn eviction_index(slots: &IndexMap<String, CancellationToken>) -> usize {
    slots
        .keys()
        .position(|key| key.starts_with(DOWNLOAD_SLOT_PREFIX))
        .unwrap_or(0)
}

/// Takes a stream slot for `key` only if the source has one to spare. Never
/// evicts anything: this is how a download starts, and a download must not
/// interrupt what is being watched. Returns whether the slot was taken.
pub async fn reserve_free_slot(
    source: &Source,
    key: String,
    token: CancellationToken,
    state: &State<'_, Mutex<AppState>>,
) -> Result<bool> {
    let source_id = source.id.context("no id")?;
    let max_streams = source.max_streams.unwrap_or(1).into();
    let mut guard = state.lock().await;
    Ok(reserve_free(
        &mut guard.play_stop,
        source_id,
        max_streams,
        key,
        token,
    ))
}

fn reserve_free(
    play_stop: &mut HashMap<i64, IndexMap<String, CancellationToken>>,
    source_id: i64,
    max_streams: usize,
    key: String,
    token: CancellationToken,
) -> bool {
    let slots = play_stop.entry(source_id).or_default();
    if slots.contains_key(&key) || slots.len() >= max_streams.max(1) {
        return false;
    }
    slots.insert(key, token);
    true
}

/// Gives back the slot `key` holds on `source_id`, if it still holds one.
pub async fn release_slot(state: &State<'_, Mutex<AppState>>, source_id: i64, key: &str) {
    let mut guard = state.lock().await;
    if let Some(slots) = guard.play_stop.get_mut(&source_id) {
        slots.shift_remove(key);
    }
}

/// Atomically takes a stream slot for `key` on `source`: evicts whatever has to
/// go to respect the source's stream limit and registers `token`, all under
/// one lock so two concurrent plays cannot both pass the limit check.
/// Returns the keys of the evicted entries; their tokens are already cancelled.
/// `on_evict` runs for each evicted key before its token is cancelled, while
/// the lock is still held, so the caller can take over whatever the evicted
/// entry owns before that entry's task reacts to the cancellation.
pub async fn reserve_play_slot(
    source: &Source,
    key: String,
    token: CancellationToken,
    state: &State<'_, Mutex<AppState>>,
    on_evict: impl FnMut(&str),
) -> Result<Vec<String>> {
    let source_id = source.id.context("no id")?;
    let max_streams = source.max_streams.unwrap_or(1).into();
    let mut guard = state.lock().await;
    Ok(reserve_slot(
        &mut guard.play_stop,
        source_id,
        max_streams,
        key,
        token,
        on_evict,
    ))
}

fn reserve_slot(
    play_stop: &mut HashMap<i64, IndexMap<String, CancellationToken>>,
    source_id: i64,
    max_streams: usize,
    key: String,
    token: CancellationToken,
    mut on_evict: impl FnMut(&str),
) -> Vec<String> {
    let slots = play_stop.entry(source_id).or_default();
    let mut evicted = Vec::new();
    // The same channel started twice replaces itself instead of leaking a token.
    if let Some(previous) = slots.shift_remove(&key) {
        on_evict(&key);
        previous.cancel();
        evicted.push(key.clone());
    }
    while slots.len() >= max_streams.max(1) {
        // A download gives way before anything that is being watched.
        let Some((oldest_key, oldest)) = slots.shift_remove_index(eviction_index(slots)) else {
            break;
        };
        on_evict(&oldest_key);
        oldest.cancel();
        evicted.push(oldest_key);
    }
    slots.insert(key, token);
    evicted
}

pub async fn insert_play_token(
    source_id: i64,
    key: String,
    token: CancellationToken,
    state: &State<'_, Mutex<AppState>>,
) -> Result<()> {
    let mut guard = state.lock().await;
    if guard.play_stop.get(&source_id).is_none() {
        guard
            .play_stop
            .insert(source_id, IndexMap::<String, CancellationToken>::new());
    }
    let map = guard
        .play_stop
        .get_mut(&source_id)
        .context("no indexMap found")?;
    map.insert(key, token);
    Ok(())
}

fn get_filename(channel_name: String, url: String) -> Result<String> {
    let extension = get_extension(url);
    let channel_name = sanitize(channel_name);
    let filename = format!("{channel_name}.{extension}").to_string();
    Ok(filename)
}

fn get_extension(url: String) -> String {
    url.rsplit(".")
        .next()
        .filter(|ext| !ext.starts_with("php?"))
        .unwrap_or("mp4")
        .to_string()
}

pub fn sanitize(str: String) -> String {
    ILLEGAL_CHARS_REGEX.replace_all(&str, "").to_string()
}

fn get_download_path(file_name: String) -> Result<String> {
    let settings = get_settings()?;
    let path = match settings.recording_path {
        Some(path) => path,
        None => get_default_record_path()?,
    };
    let mut path = Path::new(&path).to_path_buf();
    path.push(file_name);
    Ok(path.to_string_lossy().to_string())
}
pub fn get_bin(bin: &str) -> String {
    if OS == "linux" || which(bin).is_ok() {
        return bin.to_string();
    } else if OS == "macos" {
        return find_macos_bin(bin);
    }
    return get_bin_from_deps(bin);
}

fn get_bin_from_deps(bin: &str) -> String {
    let mut path = current_exe().unwrap();
    path.pop();
    path.push("deps");
    path.push(bin);
    return path.to_string_lossy().to_string();
}

pub fn find_macos_bin(bin: &str) -> String {
    return MACOS_POTENTIAL_PATHS
        .iter()
        .map(|path| {
            let mut path = Path::new(path).to_path_buf();
            path.push(bin);
            return path;
        })
        .find(|path| path.exists())
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| {
            log(format!("Could not find {} on MacOS host", bin));
            return bin.to_string();
        });
}

pub fn serialize_to_file<T: Serialize>(obj: T, path: String) -> Result<()> {
    let data = serde_json::to_string(&obj)?;
    std::fs::write(path, data)?;
    Ok(())
}

pub fn backup_favs(source_id: i64, path: String) -> Result<()> {
    sql::do_tx(|tx| {
        let preserve = sql::get_preserve(tx, source_id)?;
        serialize_to_file(preserve, path)?;
        Ok(())
    })?;
    Ok(())
}

pub fn restore_favs(source_id: i64, path: String) -> Result<()> {
    let data = std::fs::read_to_string(path)?;
    let preserve: Vec<ChannelPreserve> = serde_json::from_str(&data)?;
    sql::do_tx(|tx| {
        sql::restore_preserve(tx, source_id, preserve)?;
        Ok(())
    })?;
    Ok(())
}

pub fn is_container() -> bool {
    std::env::var("container").is_ok()
}

pub fn create_nuke_request() -> Result<()> {
    let path = get_nuke_path()?;
    File::create(path)?;
    std::process::exit(0);
}

fn get_nuke_path() -> Result<PathBuf> {
    let path = ProjectDirs::from("dev", "fredol", "open-tv").context("project dir not found")?;
    let path = path.cache_dir();
    let path = path.join("nuke.txt");
    Ok(path)
}

pub fn check_nuke() -> Result<()> {
    let path = get_nuke_path()?;
    if !path.exists() {
        return Ok(());
    }
    std::fs::remove_file(path)?;
    sql::remove_db_files()
}

pub fn get_user_agent_from_source(source: &Source) -> Result<String> {
    let user_agent: &str = source
        .user_agent
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(DEFAULT_USER_AGENT);
    Ok(user_agent.to_string())
}

#[cfg(test)]
mod test_utils {
    use super::{DOWNLOAD_SLOT_PREFIX, eviction_index, reserve_free, reserve_slot, sanitize};
    use indexmap::IndexMap;
    use std::collections::HashMap;
    use tokio_util::sync::CancellationToken;

    type Slots = HashMap<i64, IndexMap<String, CancellationToken>>;

    fn reserve(slots: &mut Slots, max: usize, key: &str) -> (CancellationToken, Vec<String>) {
        let token = CancellationToken::new();
        let evicted = reserve_slot(slots, 1, max, key.to_string(), token.clone(), |_| {});
        (token, evicted)
    }

    fn keys(slots: &Slots) -> Vec<&str> {
        slots[&1].keys().map(|k| k.as_str()).collect()
    }

    #[test]
    fn reserving_a_free_slot_evicts_nothing() {
        let mut slots = Slots::new();
        let (token, evicted) = reserve(&mut slots, 1, "a");
        assert!(evicted.is_empty());
        assert!(!token.is_cancelled());
        assert_eq!(keys(&slots), ["a"]);
    }

    #[test]
    fn a_full_source_evicts_the_oldest_stream() {
        let mut slots = Slots::new();
        let (a, _) = reserve(&mut slots, 2, "a");
        let (b, _) = reserve(&mut slots, 2, "b");
        let (c, evicted) = reserve(&mut slots, 2, "c");
        assert_eq!(evicted, ["a"]);
        assert!(a.is_cancelled());
        assert!(!b.is_cancelled() && !c.is_cancelled());
        assert_eq!(keys(&slots), ["b", "c"]);
    }

    #[test]
    fn the_limit_is_never_exceeded_even_if_it_was_lowered() {
        let mut slots = Slots::new();
        reserve(&mut slots, 3, "a");
        reserve(&mut slots, 3, "b");
        reserve(&mut slots, 3, "c");
        let (_, evicted) = reserve(&mut slots, 1, "d");
        assert_eq!(evicted, ["a", "b", "c"]);
        assert_eq!(keys(&slots), ["d"]);
        // a limit of 0 still allows the stream being started
        let (_, evicted) = reserve(&mut slots, 0, "e");
        assert_eq!(evicted, ["d"]);
        assert_eq!(keys(&slots), ["e"]);
    }

    #[test]
    fn restarting_the_same_channel_replaces_its_own_slot() {
        let mut slots = Slots::new();
        let (first, _) = reserve(&mut slots, 2, "a");
        reserve(&mut slots, 2, "b");
        let (second, evicted) = reserve(&mut slots, 2, "a");
        assert_eq!(evicted, ["a"]);
        assert!(first.is_cancelled());
        assert!(!second.is_cancelled());
        assert_eq!(keys(&slots), ["b", "a"]);
    }

    #[test]
    fn on_evict_sees_each_entry_before_it_is_cancelled() {
        let mut slots = Slots::new();
        let (a, _) = reserve(&mut slots, 2, "a");
        let (b, _) = reserve(&mut slots, 2, "b");
        let mut seen = Vec::new();
        let evicted = reserve_slot(
            &mut slots,
            1,
            1,
            "c".to_string(),
            CancellationToken::new(),
            |key| {
                let token = if key == "a" { &a } else { &b };
                seen.push((key.to_string(), token.is_cancelled()));
            },
        );
        assert_eq!(evicted, ["a", "b"]);
        assert_eq!(seen, [("a".to_string(), false), ("b".to_string(), false)]);
        assert!(a.is_cancelled() && b.is_cancelled());
    }

    fn download_key(id: i64) -> String {
        format!("{DOWNLOAD_SLOT_PREFIX}{id}")
    }

    /// What the download queue does to start a transfer.
    fn start_download(slots: &mut Slots, max: usize, id: i64) -> (CancellationToken, bool) {
        let token = CancellationToken::new();
        let taken = reserve_free(slots, 1, max, download_key(id), token.clone());
        (token, taken)
    }

    #[test]
    fn a_download_only_takes_a_free_slot() {
        let mut slots = Slots::new();
        // nothing is playing: the download runs
        let (download, taken) = start_download(&mut slots, 1, 7);
        assert!(taken && !download.is_cancelled());
        assert_eq!(keys(&slots), ["download:7"]);
        // one download at a time per key: asking twice does not double-book
        assert!(!start_download(&mut slots, 5, 7).1);

        // something is playing on a one-connection source: the download waits
        let mut slots = Slots::new();
        let (play, _) = reserve(&mut slots, 1, "a");
        let (_, taken) = start_download(&mut slots, 1, 7);
        assert!(!taken);
        assert!(
            !play.is_cancelled(),
            "a download never interrupts what is being watched"
        );
        assert_eq!(keys(&slots), ["a"]);
        // a limit of 0 is treated as 1, as for players
        assert!(!start_download(&mut slots, 0, 8).1);
    }

    #[test]
    fn a_play_on_a_full_source_pauses_the_download_not_a_player() {
        // one connection: the play takes the download's slot
        let mut slots = Slots::new();
        let (download, _) = start_download(&mut slots, 1, 7);
        let mut seen = Vec::new();
        let play = CancellationToken::new();
        let evicted = reserve_slot(&mut slots, 1, 1, "a".to_string(), play.clone(), |key| {
            seen.push(key.to_string())
        });
        assert_eq!(evicted, ["download:7"]);
        assert_eq!(seen, ["download:7"]);
        assert!(download.is_cancelled() && !play.is_cancelled());
        assert_eq!(keys(&slots), ["a"]);

        // two connections, an older player and a newer download: a third
        // stream evicts the download although the player is older
        let mut slots = Slots::new();
        let (older_play, _) = reserve(&mut slots, 2, "a");
        let (download, taken) = start_download(&mut slots, 2, 7);
        assert!(taken);
        let (_, evicted) = reserve(&mut slots, 2, "b");
        assert_eq!(evicted, ["download:7"]);
        assert!(download.is_cancelled() && !older_play.is_cancelled());
        assert_eq!(keys(&slots), ["a", "b"]);
        // with no download left, the oldest player goes as before
        let (_, evicted) = reserve(&mut slots, 2, "c");
        assert_eq!(evicted, ["a"]);
    }

    #[test]
    fn a_download_keeps_going_while_the_source_has_a_slot_to_spare() {
        let mut slots = Slots::new();
        let (download, _) = start_download(&mut slots, 2, 7);
        let (play, evicted) = reserve(&mut slots, 2, "a");
        assert!(evicted.is_empty());
        assert!(!download.is_cancelled() && !play.is_cancelled());
        assert_eq!(keys(&slots), ["download:7", "a"]);
        // and the other way round
        let mut slots = Slots::new();
        reserve(&mut slots, 2, "a");
        assert!(start_download(&mut slots, 2, 7).1);
    }

    #[test]
    fn the_download_resumes_once_the_player_has_left() {
        let mut slots = Slots::new();
        start_download(&mut slots, 1, 7);
        reserve(&mut slots, 1, "a");
        assert!(!start_download(&mut slots, 1, 7).1, "still being watched");
        // the player exits and gives its slot back
        slots.get_mut(&1).unwrap().shift_remove("a");
        let (resumed, taken) = start_download(&mut slots, 1, 7);
        assert!(taken && !resumed.is_cancelled());
    }

    #[test]
    fn eviction_prefers_a_download_wherever_it_sits() {
        let mut slots: IndexMap<String, CancellationToken> = IndexMap::new();
        assert_eq!(eviction_index(&slots), 0);
        for key in ["a", "b", "download:3", "c"] {
            slots.insert(key.to_string(), CancellationToken::new());
        }
        assert_eq!(eviction_index(&slots), 2);
        slots.shift_remove("download:3");
        assert_eq!(eviction_index(&slots), 0);
    }

    #[test]
    fn sources_do_not_share_slots() {
        let mut slots = Slots::new();
        let (a, _) = reserve(&mut slots, 1, "a");
        let other = CancellationToken::new();
        let evicted = reserve_slot(&mut slots, 2, 1, "a".to_string(), other, |_| {});
        assert!(evicted.is_empty());
        assert!(!a.is_cancelled());
    }

    use super::refresh_sources;
    use crate::{source_type, types::Source};
    use anyhow::bail;
    use std::sync::Mutex;

    fn source(name: &str, enabled: bool) -> Source {
        Source {
            id: None,
            name: name.to_string(),
            url: None,
            url_origin: None,
            username: None,
            password: None,
            source_type: source_type::CUSTOM,
            use_tvg_id: None,
            enabled,
            user_agent: None,
            max_streams: None,
            stream_user_agent: None,
            last_updated: None,
        }
    }

    #[tokio::test]
    async fn refresh_continues_past_a_failure_and_skips_disabled_sources() {
        let refreshed: Mutex<Vec<String>> = Mutex::new(Vec::new());
        let result = refresh_sources(
            vec![
                source("broken", true),
                source("disabled", false),
                source("good", true),
            ],
            |source| {
                refreshed.lock().unwrap().push(source.name.clone());
                async move {
                    if source.name == "broken" {
                        bail!("provider unreachable");
                    }
                    Ok(())
                }
            },
        )
        .await;
        assert_eq!(*refreshed.lock().unwrap(), ["broken", "good"]);
        let error = result.unwrap_err().to_string();
        assert!(
            error.contains("broken") && !error.contains("good"),
            "{error}"
        );
    }

    #[tokio::test]
    async fn refresh_succeeds_when_every_enabled_source_does() {
        let result = refresh_sources(vec![source("a", true), source("b", false)], |_| async {
            Ok(())
        })
        .await;
        assert!(result.is_ok());
    }

    #[test]
    fn test_sanitize() {
        assert_eq!(
            "SuperShow Who will win the million".to_string(),
            sanitize("SuperShow: Who will win the million?".to_string())
        );
    }
}
