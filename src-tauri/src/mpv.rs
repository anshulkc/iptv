use crate::settings::get_default_record_path;
use crate::types::{AppState, ChannelHttpHeaders, Settings, Source};
use crate::utils::{find_macos_bin, get_bin};
use crate::{log, sql};
use crate::{media_type, settings::get_settings, source_type, types::Channel};
use anyhow::{Context, Result};
use chrono::Local;

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex as StdMutex};
use directories::UserDirs;
use std::{
    env::consts::OS,
    path::{Path, PathBuf},
    process::Stdio,
};
use tauri::State;
use tokio::sync::{Mutex, watch};
use std::time::Duration;
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, BufReader},
    process::{Child, Command},
};
use tokio_util::sync::CancellationToken;

const ARG_SAVE_POSITION_ON_QUIT: &str = "--save-position-on-quit";
const ARG_CACHE: &str = "--cache=";
const ARG_NO: &str = "no";
const ARG_RECORD: &str = "--stream-record=";
const ARG_TITLE: &str = "--title=";
const ARG_MSG_LEVEL: &str = "--msg-level=all=error";
const ARG_YTDLP_PATH: &str = "--script-opts-append=ytdl_hook-ytdl_path=";
const ARG_VOLUME: &str = "--volume=";
const ARG_HTTP_HEADERS: &str = "--http-header-fields=";
const ARG_USER_AGENT: &str = "--user-agent=";
const ARG_IGNORE_SSL: &str = "--ytdl-raw-options=no-check-certificates=True";
const ARG_PREFETCH_PLAYLIST: &str = "--prefetch-playlist=yes";
const ARG_LOOP_PLAYLIST: &str = "--loop-playlist=inf";
const ARG_HWDEC: &str = "--hwdec=auto";
const ARG_GPU_NEXT: &str = "--vo=gpu-next";
const ARG_GPU_PROFILE_HIGH_QUALITY: &str = "--profile=high-quality";
const ARG_NO_RESUME_PLAYBACK: &str = "--no-resume-playback";
const ARG_FORCE_WINDOW: &str = "--force-window=immediate";
const ARG_LIVE_ANALYZE_DURATION: &str = "--demuxer-lavf-analyzeduration=0.1";
const ARG_LIVE_RECONNECT: &str = "--stream-lavf-o=reconnect=1,reconnect_streamed=1,reconnect_on_network_error=1,reconnect_delay_max=4";
const ARG_NO_YTDL: &str = "--ytdl=no";
const ARG_FORCE_MEDIA_TITLE: &str = "--force-media-title=";
const ARG_SCRIPT_OPTS_APPEND: &str = "--script-opts-append=";
/// Window and on-screen-display defaults used when the player UI setting is on.
const PLAYER_UI_ARGS: [&str; 6] = [
    "--autofit=65%x65%",
    "--osd-font-size=30",
    "--osd-bar-h=1.5",
    "--osd-bar-w=40",
    "--osd-bar-align-y=0.85",
    "--osd-duration=1500",
];
/// On-screen-controller options. Skipped when the user has their own osc.conf.
const PLAYER_UI_OSC_OPTS: [&str; 4] = [
    "osc-layout=floating",
    "osc-hidetimeout=2000",
    "osc-timetotal=yes",
    "osc-idlescreen=no",
];
/// A live stream has no meaningful seek range to draw.
const PLAYER_UI_OSC_LIVE_OPT: &str = "osc-seekrangestyle=none";
const MPV_BIN_NAME: &str = "mpv";
const YTDLP_BIN_NAME: &str = "yt-dlp";
const HTTP_ORIGIN: &str = "origin:";
const HTTP_REFERRER: &str = "referer:";
static MPV_PATH: LazyLock<String> = LazyLock::new(|| get_bin(MPV_BIN_NAME));
static YTDLP_PATH: LazyLock<String> = LazyLock::new(|| find_macos_bin(YTDLP_BIN_NAME));

pub async fn play(
    channel: Channel,
    record: bool,
    record_path: Option<String>,
    state: State<'_, Mutex<AppState>>,
) -> Result<()> {
    channel.url.as_ref().context("no channel url")?;
    let source = channel
        .source_id
        .and_then(|id| {
            sql::get_source_from_id(id)
                .with_context(|| format!("failed to fetch source with id {}", id))
                .ok()
        })
        .or(None);
    let args = get_play_args(&channel, record, record_path, &source)?;
    let key = channel.id.context("no channel id")?.to_string();
    let token = CancellationToken::new();
    let source_id = source.as_ref().and_then(|s| s.id);

    // Take the stream slot before anything is spawned, then let whatever was
    // evicted really exit, so a provider that allows one connection never
    // sees two.
    let mut _exit_signal = None;
    if let (Some(source), Some(source_id)) = (source.as_ref(), source_id) {
        match crate::utils::reserve_play_slot(source, key.clone(), token.clone(), &state).await {
            Ok(evicted) => {
                let exits = evicted_exits(source_id, &evicted);
                _exit_signal = Some(ExitSignal::register(source_id, key.clone()));
                wait_for_exits(exits).await;
            }
            Err(e) => log::log(format!("{:?}", e)),
        }
    }

    // Stopped or replaced while waiting for the evicted player.
    let result = if token.is_cancelled() {
        Ok(())
    } else {
        run_player(args, &token).await
    };

    // Whoever cancels a token removes it from the map first (and may already
    // have put a newer one under the same key), so only clean up after a
    // natural exit.
    if let Some(source_id) = source_id
        && !token.is_cancelled()
    {
        _ = crate::utils::remove_from_play_stop(state, &source_id, &key)
            .await
            .map_err(|e| log::log(format!("{:?}", e)));
    }
    result
}

/// Runs one mpv process until it exits or `token` is cancelled.
async fn run_player(args: Vec<String>, token: &CancellationToken) -> Result<()> {
    let mut cmd = Command::new(MPV_PATH.clone())
        .args(args)
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    // Read mpv's output while it runs. A stream joined mid-GOP logs decode
    // errors until its first keyframe; left unread they fill the pipe and
    // block mpv.
    let output = cmd
        .stdout
        .take()
        .map(|stdout| tokio::spawn(collect_output_tail(stdout)));
    tokio::select! {
        status = cmd.wait() => {
            if status?.success() {
                return Ok(());
            }
            let error = match output {
                // A helper process may keep the pipe open after mpv is gone.
                Some(output) => tokio::time::timeout(OUTPUT_DRAIN_TIMEOUT, output)
                    .await
                    .ok()
                    .and_then(|joined| joined.ok())
                    .unwrap_or_default(),
                None => String::new(),
            };
            if error.is_empty() {
                Err(anyhow::anyhow!("Mpv encountered an unknown error"))
            } else {
                Err(anyhow::anyhow!(error))
            }
        },
        _ = token.cancelled() => {
            stop_gracefully(&mut cmd).await;
            Ok(())
        }
    }
}

/// How many trailing lines of mpv output are kept for the error dialog.
const OUTPUT_TAIL_LINES: usize = 40;
const OUTPUT_DRAIN_TIMEOUT: Duration = Duration::from_millis(500);

/// Consumes `reader` to the end and returns its last `OUTPUT_TAIL_LINES` lines.
async fn collect_output_tail(reader: impl AsyncRead + Unpin) -> String {
    let mut tail: VecDeque<String> = VecDeque::with_capacity(OUTPUT_TAIL_LINES);
    let mut lines = BufReader::new(reader).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        if tail.len() == OUTPUT_TAIL_LINES {
            tail.pop_front();
        }
        tail.push_back(line);
    }
    Vec::from(tail).join("\n")
}

/// Longest a new player waits for an evicted one: its graceful timeout plus
/// room for the hard kill.
const EVICTED_EXIT_TIMEOUT: Duration = Duration::from_millis(2500);

/// Players that hold (or are about to hold) a stream slot, keyed by source and
/// channel, so that whoever evicts one can wait until it is really gone.
static PLAYER_EXITS: LazyLock<StdMutex<HashMap<(i64, String), (u64, watch::Receiver<bool>)>>> =
    LazyLock::new(Default::default);
static NEXT_EXIT_ID: AtomicU64 = AtomicU64::new(0);

/// Held by a player for as long as it may have a connection open. Dropping it,
/// on any path out of `play`, tells waiters that the player is gone.
struct ExitSignal {
    key: (i64, String),
    id: u64,
    exited: watch::Sender<bool>,
}

impl ExitSignal {
    fn register(source_id: i64, key: String) -> Self {
        let (exited, receiver) = watch::channel(false);
        let id = NEXT_EXIT_ID.fetch_add(1, Ordering::Relaxed);
        let key = (source_id, key);
        if let Ok(mut exits) = PLAYER_EXITS.lock() {
            exits.insert(key.clone(), (id, receiver));
        }
        ExitSignal { key, id, exited }
    }
}

impl Drop for ExitSignal {
    fn drop(&mut self) {
        self.exited.send_replace(true);
        if let Ok(mut exits) = PLAYER_EXITS.lock() {
            // A newer player for the same channel may have replaced the entry.
            if exits.get(&self.key).is_some_and(|(id, _)| *id == self.id) {
                exits.remove(&self.key);
            }
        }
    }
}

/// Exit receivers of the evicted players. Entries without one (a download, or
/// a player that is already gone) need no waiting.
fn evicted_exits(source_id: i64, evicted: &[String]) -> Vec<watch::Receiver<bool>> {
    let Ok(exits) = PLAYER_EXITS.lock() else {
        return Vec::new();
    };
    evicted
        .iter()
        .filter_map(|key| exits.get(&(source_id, key.clone())))
        .map(|(_, receiver)| receiver.clone())
        .collect()
}

async fn wait_for_exits(exits: Vec<watch::Receiver<bool>>) {
    let all_exited = async {
        for mut exit in exits {
            // An error means the sender is gone, which is an exit too.
            let _ = exit.wait_for(|exited| *exited).await;
        }
    };
    let _ = tokio::time::timeout(EVICTED_EXIT_TIMEOUT, all_exited).await;
}

/// How long mpv gets to quit on its own before it is killed.
const GRACEFUL_EXIT_TIMEOUT: Duration = Duration::from_millis(1000);

/// Stops a player the way a user quitting it would, so mpv can finalize a
/// recording (an mp4 killed mid-write has no index and is unplayable) and save
/// the playback position. Falls back to a hard kill if it does not exit in time.
/// Never call this while holding the AppState mutex.
async fn stop_gracefully(child: &mut Child) {
    if request_quit(child).await
        && tokio::time::timeout(GRACEFUL_EXIT_TIMEOUT, child.wait())
            .await
            .is_ok()
    {
        return;
    }
    let _ = child.kill().await;
}

/// Sends SIGTERM, which mpv handles as a normal quit.
#[cfg(unix)]
async fn request_quit(child: &Child) -> bool {
    unsafe extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    const SIGTERM: i32 = 15;
    // `id()` is None once the child has been reaped, so a recycled pid is never signalled.
    let Some(pid) = child.id().and_then(|pid| i32::try_from(pid).ok()) else {
        return false;
    };
    // SAFETY: kill(2) takes plain integers and has no memory safety requirements.
    unsafe { kill(pid, SIGTERM) == 0 }
}

/// `taskkill` without /F posts WM_CLOSE to the process windows, which mpv
/// handles as a normal quit. This is the closest Windows has to SIGTERM.
#[cfg(windows)]
async fn request_quit(child: &Child) -> bool {
    const CREATE_NO_WINDOW: u32 = 0x08000000;
    let Some(pid) = child.id() else {
        return false;
    };
    Command::new("taskkill")
        .args(["/PID", &pid.to_string()])
        .creation_flags(CREATE_NO_WINDOW)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await
        .map(|status| status.success())
        .unwrap_or(false)
}

#[cfg(not(any(unix, windows)))]
async fn request_quit(_child: &Child) -> bool {
    false
}

pub async fn cancel_play(
    source_id: i64,
    key: String,
    state: State<'_, Mutex<AppState>>,
) -> Result<()> {
    log::log(format!("Cancelling play for channel: {}", key));
    let token = crate::utils::remove_from_play_stop(state, &source_id, &key).await?;
    let token = token.context("no channel found")?;
    token.cancel();
    Ok(())
}

/// Everything `build_play_args` needs, gathered up front so the builder itself
/// does no I/O and can be unit tested.
struct PlayArgsInput<'a> {
    channel: &'a Channel,
    settings: &'a Settings,
    headers: Option<ChannelHttpHeaders>,
    source: Option<&'a Source>,
    /// URLs of the episodes that follow `channel` in its season.
    next_episodes: Vec<String>,
    /// Fully resolved output file when recording.
    record_path: Option<String>,
    /// Path handed to mpv's ytdl hook (macOS, when mpv is not on PATH).
    ytdlp_path: Option<String>,
    /// True when the user's mpv config dir has script-opts/osc.conf.
    has_user_osc_conf: bool,
    /// User supplied mpv parameters, already split. Always emitted last.
    extra_params: Vec<String>,
}

fn get_play_args(
    channel: &Channel,
    record: bool,
    record_path: Option<String>,
    source: &Option<Source>,
) -> Result<Vec<String>> {
    let settings = get_settings()?;
    let headers = sql::get_channel_headers_by_id(channel.id.context("no channel id?")?)?;
    let next_episodes = if channel.episode_num.is_some() {
        sql::find_all_episodes_after(channel)?
    } else {
        Vec::new()
    };
    let record_path = if record {
        Some(if let Some(p) = record_path {
            p
        } else if let Some(p) = settings.recording_path.clone().map(get_path) {
            p
        } else {
            get_path(get_default_record_path()?)
        })
    } else {
        None
    };
    let ytdlp_path = (OS == "macos" && *MPV_PATH != MPV_BIN_NAME).then(|| YTDLP_PATH.clone());
    let extra_params = match settings.mpv_params.as_deref() {
        #[cfg(not(target_os = "windows"))]
        Some(mpv_params) => shell_words::split(mpv_params)?,
        #[cfg(target_os = "windows")]
        Some(mpv_params) => winsplit::split(mpv_params),
        None => Vec::new(),
    };
    build_play_args(PlayArgsInput {
        channel,
        settings: &settings,
        headers,
        source: source.as_ref(),
        next_episodes,
        record_path,
        ytdlp_path,
        has_user_osc_conf: user_has_osc_conf(),
        extra_params,
    })
}

fn build_play_args(input: PlayArgsInput) -> Result<Vec<String>> {
    let PlayArgsInput {
        channel,
        settings,
        headers,
        source,
        next_episodes,
        record_path,
        ytdlp_path,
        has_user_osc_conf,
        mut extra_params,
    } = input;
    let is_live = channel.media_type == media_type::LIVESTREAM;
    let mut args = Vec::new();
    args.push(channel.url.clone().context("no url")?);
    if channel.episode_num.is_some() {
        args.extend(next_episodes);
        args.push(ARG_NO_RESUME_PLAYBACK.to_string());
    }
    if !is_live {
        args.push(ARG_SAVE_POSITION_ON_QUIT.to_string());
    }
    if settings.use_stream_caching == Some(false) {
        let stream_caching_arg = format!("{ARG_CACHE}{ARG_NO}",);
        args.push(stream_caching_arg);
    }
    if settings.enable_hwdec.unwrap_or(true) {
        args.push(ARG_HWDEC.to_string());
    }
    if settings.enable_gpu.unwrap_or(false) {
        args.push(ARG_GPU_NEXT.to_string());
        args.push(ARG_GPU_PROFILE_HIGH_QUALITY.to_string());
    }
    if let Some(path) = record_path {
        args.push(format!("{ARG_RECORD}{path}"));
    }
    if let Some(ytdlp_path) = ytdlp_path {
        args.push(format!("{ARG_YTDLP_PATH}{ytdlp_path}"));
    }
    args.push(format!("{}{}", ARG_TITLE, channel.name));
    args.push(ARG_MSG_LEVEL.to_string());
    // Show the window at once instead of only after the first decoded frame.
    args.push(ARG_FORCE_WINDOW.to_string());
    if is_live {
        args.push(ARG_PREFETCH_PLAYLIST.to_string());
        args.push(ARG_LOOP_PLAYLIST.to_string());
        // Bound stream analysis: up to ~0.6s faster to first frame on
        // providers that do not burst data at connect.
        args.push(ARG_LIVE_ANALYZE_DURATION.to_string());
        args.push(ARG_LIVE_RECONNECT.to_string());
    }
    if source.is_some_and(|s| s.source_type == source_type::XTREAM) {
        // Xtream URLs are direct media. Without this a failed stream is retried
        // through yt-dlp, which delays the error by several seconds.
        args.push(ARG_NO_YTDL.to_string());
    }
    if let Some(volume) = settings.volume {
        args.push(format!("{ARG_VOLUME}{volume}"));
    }
    if headers.is_some() || source.is_some() {
        set_headers(headers, &mut args, source);
    }
    if settings.enable_player_ui.unwrap_or(true) {
        // For a series mpv plays a playlist, so one fixed title would be wrong
        // for every episode after the first.
        if channel.episode_num.is_none() {
            args.push(format!("{ARG_FORCE_MEDIA_TITLE}{}", channel.name));
        }
        args.extend(PLAYER_UI_ARGS.iter().map(|a| a.to_string()));
        if !has_user_osc_conf {
            let live_opt = is_live.then_some(PLAYER_UI_OSC_LIVE_OPT);
            args.extend(
                PLAYER_UI_OSC_OPTS
                    .iter()
                    .copied()
                    .chain(live_opt)
                    .map(|opt| format!("{ARG_SCRIPT_OPTS_APPEND}{opt}")),
            );
        }
    }
    // User parameters stay last so they override everything above.
    args.append(&mut extra_params);
    Ok(args)
}

/// mpv's config directory, following mpv's own lookup order closely enough to
/// find a user osc.conf: $MPV_HOME, then %APPDATA%/mpv on Windows, otherwise
/// $XDG_CONFIG_HOME/mpv or ~/.config/mpv.
fn mpv_config_dir() -> Option<PathBuf> {
    let env_dir = |key: &str| std::env::var_os(key).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(home) = env_dir("MPV_HOME") {
        return Some(home);
    }
    if OS == "windows" {
        return env_dir("APPDATA").map(|dir| dir.join("mpv"));
    }
    env_dir("XDG_CONFIG_HOME")
        .or_else(|| UserDirs::new().map(|dirs| dirs.home_dir().join(".config")))
        .map(|dir| dir.join("mpv"))
}

fn user_has_osc_conf() -> bool {
    mpv_config_dir().is_some_and(|dir| dir.join("script-opts").join("osc.conf").exists())
}

fn set_headers(
    headers: Option<ChannelHttpHeaders>,
    args: &mut Vec<String>,
    source: Option<&Source>,
) {
    let headers = headers.unwrap_or_default();
    let mut headers_vec: Vec<String> = Vec::with_capacity(2);
    if let Some(origin) = headers.http_origin {
        headers_vec.push(format!("{HTTP_ORIGIN}{origin}"));
    }
    if let Some(referrer) = headers.referrer {
        headers_vec.push(format!("{HTTP_REFERRER}{referrer}"));
    }
    if let Some(user_agent) = headers
        .user_agent
        .or_else(|| source.and_then(|f| f.stream_user_agent.clone()))
    {
        args.push(format!("{ARG_USER_AGENT}{user_agent}"));
    }
    if let Some(ignore_ssl) = headers.ignore_ssl {
        if ignore_ssl == true {
            args.push(ARG_IGNORE_SSL.to_string());
        }
    }
    if headers_vec.len() > 0 {
        let headers = headers_vec.join(",");
        args.push(format!("{ARG_HTTP_HEADERS}{headers}"));
    }
}

fn get_path(path_str: String) -> String {
    let path = Path::new(&path_str);
    let path = path.join(get_file_name());
    return path.to_string_lossy().to_string();
}

fn get_file_name() -> String {
    let current_time = Local::now();
    let formatted_time = current_time.format("%Y-%m-%d-%H-%M-%S").to_string();
    format!("{formatted_time}.mp4")
}

#[cfg(test)]
mod test_mpv {
    use super::*;

    fn channel(media_type: u8) -> Channel {
        Channel {
            id: Some(1),
            name: "News, 24/7: HD".to_string(),
            url: Some("http://example.invalid/live/1.ts".to_string()),
            group: None,
            image: None,
            media_type,
            source_id: Some(7),
            series_id: None,
            group_id: None,
            favorite: false,
            stream_id: None,
            tv_archive: None,
            season_id: None,
            episode_num: None,
            hidden: Some(false),
        }
    }

    fn settings() -> Settings {
        Settings {
            recording_path: None,
            mpv_params: None,
            use_stream_caching: None,
            default_view: None,
            volume: None,
            refresh_on_start: None,
            restream_port: None,
            enable_tray_icon: None,
            zoom: None,
            default_sort: None,
            enable_hwdec: None,
            always_ask_save: None,
            enable_gpu: None,
            enable_player_ui: None,
        }
    }

    fn source(source_type: u8) -> Source {
        Source {
            id: Some(7),
            name: "src".to_string(),
            url: None,
            url_origin: None,
            username: None,
            password: None,
            source_type,
            use_tvg_id: None,
            enabled: true,
            user_agent: None,
            max_streams: None,
            stream_user_agent: None,
            last_updated: None,
        }
    }

    fn input<'a>(
        channel: &'a Channel,
        settings: &'a Settings,
        source: Option<&'a Source>,
    ) -> PlayArgsInput<'a> {
        PlayArgsInput {
            channel,
            settings,
            headers: None,
            source,
            next_episodes: Vec::new(),
            record_path: None,
            ytdlp_path: None,
            has_user_osc_conf: false,
            extra_params: Vec::new(),
        }
    }

    fn has(args: &[String], arg: &str) -> bool {
        args.iter().any(|a| a == arg)
    }

    fn has_prefix(args: &[String], prefix: &str) -> bool {
        args.iter().any(|a| a.starts_with(prefix))
    }

    #[test]
    fn url_is_first_and_user_params_are_last() {
        let (c, s, src) = (channel(media_type::LIVESTREAM), settings(), source(source_type::XTREAM));
        let mut i = input(&c, &s, Some(&src));
        i.extra_params = vec!["--force-window=no".to_string(), "--volume=5".to_string()];
        i.headers = Some(ChannelHttpHeaders {
            user_agent: Some("UA".to_string()),
            referrer: Some("http://r".to_string()),
            ..Default::default()
        });
        let args = build_play_args(i).unwrap();
        assert_eq!(args[0], "http://example.invalid/live/1.ts");
        assert_eq!(&args[args.len() - 2..], ["--force-window=no", "--volume=5"]);
        // every built-in option comes before the user's, so the user's wins
        let builtin = args.iter().position(|a| a == ARG_FORCE_WINDOW).unwrap();
        assert!(builtin < args.len() - 2);
        assert!(has(&args, "--user-agent=UA"));
        assert!(has(&args, "--http-header-fields=referer:http://r"));
    }

    #[test]
    fn live_gets_fast_start_and_reconnect_flags() {
        let (c, s) = (channel(media_type::LIVESTREAM), settings());
        let args = build_play_args(input(&c, &s, None)).unwrap();
        for arg in [
            ARG_FORCE_WINDOW,
            ARG_LIVE_ANALYZE_DURATION,
            ARG_LIVE_RECONNECT,
            ARG_PREFETCH_PLAYLIST,
            ARG_LOOP_PLAYLIST,
        ] {
            assert!(has(&args, arg), "missing {arg}");
        }
        assert!(!has(&args, ARG_SAVE_POSITION_ON_QUIT));
    }

    #[test]
    fn vod_keeps_full_probing_and_saves_position() {
        let (c, s) = (channel(media_type::MOVIE), settings());
        let args = build_play_args(input(&c, &s, None)).unwrap();
        assert!(has(&args, ARG_FORCE_WINDOW));
        assert!(has(&args, ARG_SAVE_POSITION_ON_QUIT));
        for arg in [ARG_LIVE_ANALYZE_DURATION, ARG_LIVE_RECONNECT, ARG_LOOP_PLAYLIST] {
            assert!(!has(&args, arg), "unexpected {arg}");
        }
    }

    #[test]
    fn ytdl_is_disabled_only_for_xtream_sources() {
        let (c, s) = (channel(media_type::LIVESTREAM), settings());
        let xtream = source(source_type::XTREAM);
        let m3u = source(source_type::M3U);
        let custom = source(source_type::CUSTOM);
        assert!(has(&build_play_args(input(&c, &s, Some(&xtream))).unwrap(), ARG_NO_YTDL));
        assert!(!has(&build_play_args(input(&c, &s, Some(&m3u))).unwrap(), ARG_NO_YTDL));
        assert!(!has(&build_play_args(input(&c, &s, Some(&custom))).unwrap(), ARG_NO_YTDL));
        assert!(!has(&build_play_args(input(&c, &s, None)).unwrap(), ARG_NO_YTDL));
    }

    #[test]
    fn episodes_are_queued_after_the_first_url() {
        let (mut c, s) = (channel(media_type::SERIE), settings());
        c.episode_num = Some(2);
        let mut i = input(&c, &s, None);
        i.next_episodes = vec!["http://e/3.mkv".to_string(), "http://e/4.mkv".to_string()];
        let args = build_play_args(i).unwrap();
        assert_eq!(&args[1..4], ["http://e/3.mkv", "http://e/4.mkv", ARG_NO_RESUME_PLAYBACK]);
    }

    #[test]
    fn recording_and_settings_flags() {
        let (c, mut s) = (channel(media_type::LIVESTREAM), settings());
        s.use_stream_caching = Some(false);
        s.enable_hwdec = Some(false);
        s.enable_gpu = Some(true);
        s.volume = Some(40);
        let mut i = input(&c, &s, None);
        i.record_path = Some("/tmp/out.mp4".to_string());
        let args = build_play_args(i).unwrap();
        assert!(has(&args, "--stream-record=/tmp/out.mp4"));
        assert!(has(&args, "--cache=no"));
        assert!(has(&args, "--volume=40"));
        assert!(has(&args, ARG_GPU_NEXT));
        assert!(!has(&args, ARG_HWDEC));
        assert!(!has_prefix(&args, ARG_YTDLP_PATH));
    }

    #[test]
    fn player_ui_is_on_by_default_and_before_user_params() {
        let (c, s) = (channel(media_type::LIVESTREAM), settings());
        let mut i = input(&c, &s, None);
        i.extra_params = vec!["--osd-font-size=55".to_string()];
        let args = build_play_args(i).unwrap();
        assert!(has(&args, "--force-media-title=News, 24/7: HD"));
        for arg in PLAYER_UI_ARGS {
            assert!(has(&args, arg), "missing {arg}");
        }
        for opt in PLAYER_UI_OSC_OPTS {
            assert!(has(&args, &format!("--script-opts-append={opt}")), "missing {opt}");
        }
        assert!(has(&args, "--script-opts-append=osc-seekrangestyle=none"));
        assert_eq!(args.last().unwrap(), "--osd-font-size=55");
        let builtin = args.iter().position(|a| a == "--osd-font-size=30").unwrap();
        assert!(builtin < args.len() - 1);
    }

    #[test]
    fn player_ui_opt_out_removes_every_ui_arg() {
        let (c, mut s) = (channel(media_type::LIVESTREAM), settings());
        s.enable_player_ui = Some(false);
        let args = build_play_args(input(&c, &s, None)).unwrap();
        assert!(!has_prefix(&args, ARG_FORCE_MEDIA_TITLE));
        assert!(!has_prefix(&args, "--script-opts"));
        assert!(!has_prefix(&args, "--osd-"));
        assert!(!has_prefix(&args, "--autofit"));
        // start-up flags are independent of the UI setting
        assert!(has(&args, ARG_FORCE_WINDOW));
    }

    #[test]
    fn user_osc_conf_suppresses_only_osc_options() {
        let (c, s) = (channel(media_type::LIVESTREAM), settings());
        let mut i = input(&c, &s, None);
        i.has_user_osc_conf = true;
        let args = build_play_args(i).unwrap();
        assert!(!has_prefix(&args, "--script-opts"));
        assert!(has(&args, "--autofit=65%x65%"));
        assert!(has_prefix(&args, ARG_FORCE_MEDIA_TITLE));
    }

    #[test]
    fn vod_has_no_live_osc_option_and_episodes_keep_their_own_titles() {
        let (mut c, s) = (channel(media_type::MOVIE), settings());
        let args = build_play_args(input(&c, &s, None)).unwrap();
        assert!(has(&args, "--script-opts-append=osc-layout=floating"));
        assert!(!has(&args, "--script-opts-append=osc-seekrangestyle=none"));
        assert!(has_prefix(&args, ARG_FORCE_MEDIA_TITLE));
        c.episode_num = Some(1);
        let args = build_play_args(input(&c, &s, None)).unwrap();
        assert!(!has_prefix(&args, ARG_FORCE_MEDIA_TITLE));
    }

    #[test]
    fn script_opts_are_always_appended_never_replaced() {
        let (c, s) = (channel(media_type::LIVESTREAM), settings());
        let mut i = input(&c, &s, None);
        i.ytdlp_path = Some("/opt/homebrew/bin/yt-dlp".to_string());
        let args = build_play_args(i).unwrap();
        assert!(has(&args, "--script-opts-append=ytdl_hook-ytdl_path=/opt/homebrew/bin/yt-dlp"));
        assert!(!has_prefix(&args, "--script-opts="));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn graceful_stop_terminates_with_sigterm() {
        use std::os::unix::process::ExitStatusExt;
        let mut child = Command::new("sleep").arg("30").spawn().unwrap();
        let started = std::time::Instant::now();
        stop_gracefully(&mut child).await;
        let status = child.wait().await.unwrap();
        assert_eq!(status.signal(), Some(15));
        assert!(started.elapsed() < GRACEFUL_EXIT_TIMEOUT);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn graceful_stop_kills_a_process_that_ignores_sigterm() {
        use std::os::unix::process::ExitStatusExt;
        let mut child = Command::new("sh")
            .args(["-c", "trap '' TERM; while :; do sleep 0.1; done"])
            .spawn()
            .unwrap();
        // let the shell install its trap first
        tokio::time::sleep(Duration::from_millis(300)).await;
        let started = std::time::Instant::now();
        stop_gracefully(&mut child).await;
        let status = child.wait().await.unwrap();
        assert_eq!(status.signal(), Some(9));
        assert!(started.elapsed() >= GRACEFUL_EXIT_TIMEOUT);
        assert!(started.elapsed() < GRACEFUL_EXIT_TIMEOUT * 3);
    }

    #[tokio::test]
    async fn output_tail_keeps_only_the_last_lines() {
        let text: String = (0..OUTPUT_TAIL_LINES + 25).map(|i| format!("line {i}\n")).collect();
        let tail = collect_output_tail(text.as_bytes()).await;
        let lines: Vec<&str> = tail.lines().collect();
        assert_eq!(lines.len(), OUTPUT_TAIL_LINES);
        assert_eq!(lines[0], "line 25");
        assert_eq!(*lines.last().unwrap(), format!("line {}", OUTPUT_TAIL_LINES + 24));
        assert_eq!(collect_output_tail(&b""[..]).await, "");
        assert_eq!(collect_output_tail(&b"only error"[..]).await, "only error");
    }

    #[tokio::test]
    async fn evictor_waits_until_the_evicted_player_is_gone() {
        let source_id = -101;
        let signal = ExitSignal::register(source_id, "a".to_string());
        let exits = evicted_exits(source_id, &["a".to_string(), "download".to_string()]);
        assert_eq!(exits.len(), 1, "entries without a player need no waiting");
        let started = std::time::Instant::now();
        let exiting = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(150)).await;
            drop(signal);
        });
        wait_for_exits(exits).await;
        assert!(started.elapsed() >= Duration::from_millis(150));
        assert!(started.elapsed() < EVICTED_EXIT_TIMEOUT);
        exiting.await.unwrap();
        assert!(evicted_exits(source_id, &["a".to_string()]).is_empty());
    }

    #[tokio::test]
    async fn an_old_player_exiting_does_not_unregister_its_replacement() {
        let source_id = -102;
        let old = ExitSignal::register(source_id, "a".to_string());
        let old_exit = evicted_exits(source_id, &["a".to_string()]);
        let _new = ExitSignal::register(source_id, "a".to_string());
        drop(old);
        wait_for_exits(old_exit).await;
        assert_eq!(evicted_exits(source_id, &["a".to_string()]).len(), 1);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn cancelling_a_running_player_stops_it_and_reports_success() {
        // `run_player` with a stand-in binary is not possible (MPV_PATH is
        // fixed), so exercise the same select on a plain child.
        let token = CancellationToken::new();
        let mut child = Command::new("sleep").arg("30").kill_on_drop(true).spawn().unwrap();
        let canceller = token.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(100)).await;
            canceller.cancel();
        });
        tokio::select! {
            _ = child.wait() => panic!("child exited on its own"),
            _ = token.cancelled() => stop_gracefully(&mut child).await,
        }
        assert!(child.try_wait().unwrap().is_some());
    }

    /// End-to-end check against a real mpv. Run with a local media file:
    /// `MPV_TEST_MEDIA=/path/clip.ts cargo test -- --ignored real_mpv`
    #[tokio::test]
    #[ignore = "needs mpv and MPV_TEST_MEDIA pointing at a local file"]
    async fn real_mpv_recording_is_finalized_when_cancelled() {
        let media = std::env::var("MPV_TEST_MEDIA").expect("MPV_TEST_MEDIA not set");
        let record = std::env::temp_dir().join(format!("open-tv-test-{}.mp4", std::process::id()));
        let args = vec![
            media,
            "--no-config".to_string(),
            "--vo=null".to_string(),
            "--ao=null".to_string(),
            "--loop-file=inf".to_string(),
            ARG_MSG_LEVEL.to_string(),
            format!("{ARG_RECORD}{}", record.display()),
        ];
        let token = CancellationToken::new();
        let canceller = token.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(3)).await;
            canceller.cancel();
        });
        let started = std::time::Instant::now();
        run_player(args, &token).await.unwrap();
        assert!(started.elapsed() < Duration::from_secs(3) + GRACEFUL_EXIT_TIMEOUT);
        let recorded = std::fs::read(&record).unwrap();
        let _ = std::fs::remove_file(&record);
        // an mp4 that was not finalized has no moov box
        assert!(recorded.windows(4).any(|w| w == b"moov"), "recording has no index");
    }

    #[tokio::test]
    #[ignore = "needs mpv"]
    async fn real_mpv_failure_reports_its_error_output() {
        let args = vec![
            "/nonexistent/open-tv-test.ts".to_string(),
            "--no-config".to_string(),
            "--vo=null".to_string(),
            "--ao=null".to_string(),
            ARG_MSG_LEVEL.to_string(),
        ];
        let error = run_player(args, &CancellationToken::new()).await.unwrap_err();
        assert!(error.to_string().contains("open-tv-test.ts"), "{error}");
    }
}
