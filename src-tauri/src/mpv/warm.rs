//! Warm players: mpv processes that are started idle, before they are needed,
//! and are told what to play over IPC.
//!
//! Starting mpv costs most of a second before any network work. Keeping one
//! idle "standby" process removes that from every click after the first, and
//! a player that is evicted by the next channel is handed the new stream
//! in place instead of being replaced by a new process and window.
//!
//! A standby is started with `--idle=once`, so from the moment it is given a
//! file it behaves like a normally spawned mpv: it exits when the user quits,
//! when the playlist ends, or with an error status when the stream fails.
//!
//! Everything here is an optimization. Whenever a warm player is not available
//! or cannot be set up, `play` falls back to `super::run_player`.

use super::ipc::{self, IpcClient, UserOption};
use super::{
    ARG_MSG_LEVEL, FILE_OPTIONS, GRACEFUL_EXIT_TIMEOUT, MPV_PATH, OPT_RECORD,
    OPT_SAVE_POSITION_ON_QUIT, PlayPlan, collect_output_tail, exit_result, run_player, runtime_dir,
    stop_gracefully,
};
use crate::log::log;
use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex as StdMutex};
use std::time::Duration;
use tokio::process::Command;
use tokio::sync::{Mutex, watch};
use tokio_util::sync::CancellationToken;

/// Set to any value to always spawn a fresh mpv per play.
const DISABLE_ENV: &str = "OPEN_TV_DISABLE_WARM_PLAYER";
const ARG_IDLE_ONCE: &str = "--idle=once";
/// The standby must stay invisible until it is given something to play.
const ARG_NO_WINDOW: &str = "--force-window=no";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
/// Lets the player that was just started get going before another mpv is launched.
const STANDBY_DELAY: Duration = Duration::from_millis(1000);
const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(5);
/// Give up on warm players after this many setup failures in a row.
const MAX_FAILURES: u32 = 3;

const WATCHDOG_FILE: &str = "open-tv-standby.lua";
const WATCHDOG_PING: &str = "open-tv-ping";
const WATCHDOG_READY: &str = "user-data/open-tv-standby";
const WATCHDOG_READY_ATTEMPTS: u32 = 75;
const WATCHDOG_READY_RETRY: Duration = Duration::from_millis(20);
/// An idle standby has no window, so nobody could ever close it. This script
/// makes it quit by itself once the app stops pinging it (crash, forced quit).
/// It never touches a player that has been given something to play.
const WATCHDOG_SCRIPT: &str = r#"local last_ping = mp.get_time()
mp.register_script_message("open-tv-ping", function() last_ping = mp.get_time() end)
mp.set_property_native("user-data/open-tv-standby", true)
mp.add_periodic_timer(5, function()
    if mp.get_property_native("idle-active") and mp.get_time() - last_ping > 20 then
        mp.command("quit")
    end
end)
"#;

type ExitResult = Result<(), String>;
type PlayerKey = (i64, String);

static NEXT_ID: AtomicU64 = AtomicU64::new(1);
static FAILURES: AtomicU32 = AtomicU32::new(0);
static HEARTBEAT_STARTED: AtomicBool = AtomicBool::new(false);
static DISABLED_BY_ENV: LazyLock<bool> = LazyLock::new(|| std::env::var_os(DISABLE_ENV).is_some());
/// The idle player waiting for the next click.
static STANDBY: LazyLock<Mutex<Option<WarmPlayer>>> = LazyLock::new(Default::default);
/// Warm players that are playing, by source and channel. Whoever removes a
/// player from this map owns it and decides whether it is stopped or reused.
static PLAYING: LazyLock<StdMutex<HashMap<PlayerKey, WarmPlayer>>> =
    LazyLock::new(Default::default);

pub(super) struct WarmPlayer {
    id: u64,
    /// The process-level arguments it was started with, see `PlayPlan::signature`.
    signature: Vec<String>,
    ipc: IpcClient,
    /// Per-channel option values before anything was loaded.
    baseline: HashMap<String, String>,
    baseline_script_opts: HashMap<String, String>,
    exit: watch::Receiver<Option<ExitResult>>,
    /// Cancelling this makes the process be stopped by signal.
    kill: CancellationToken,
    records: bool,
    saves_position: bool,
}

impl WarmPlayer {
    fn alive(&self) -> bool {
        self.exit.borrow().is_none()
    }

    /// Whether `plan` can be loaded into this already playing process.
    /// Recordings always get their own process: switching streams in the
    /// middle of one would break the file.
    fn can_take_over(&self, plan: &PlayPlan, signature: &[String]) -> bool {
        self.alive()
            && self.signature == signature
            && !self.records
            && plan.file_opt(OPT_RECORD).is_none()
    }

    /// Makes this player play `plan`. Every per-channel option is set or put
    /// back to its baseline first, so nothing carries over from the channel
    /// that was playing before.
    async fn load(&mut self, plan: &PlayPlan, user: &HashMap<String, UserOption>) -> Result<()> {
        if self.saves_position {
            // The movie being replaced would lose its position otherwise.
            let _ = self.ipc.command(json!(["write-watch-later-config"])).await;
        }
        let commands = ipc::load_commands(&ipc::Load {
            urls: &plan.urls,
            file_opts: &plan.file_opts,
            all_file_options: &FILE_OPTIONS,
            script_opts: &plan.file_script_opts,
            script_opts_reset: &plan.file_script_opts_reset,
            baseline: &self.baseline,
            baseline_script_opts: &self.baseline_script_opts,
            user,
        });
        for command in commands {
            self.ipc.command(command).await?;
        }
        self.records = plan.file_opt(OPT_RECORD).is_some();
        self.saves_position = plan.file_opt(OPT_SAVE_POSITION_ON_QUIT).is_some();
        Ok(())
    }

    /// Quits the player like a user would, so recordings are finalized and
    /// positions saved, and returns once the process is gone.
    async fn stop(mut self) {
        if !self.alive() {
            return;
        }
        // mpv may close the connection before it answers; either is fine.
        let _ = self.ipc.command(json!(["quit"])).await;
        if tokio::time::timeout(GRACEFUL_EXIT_TIMEOUT, wait_exit(&mut self.exit))
            .await
            .is_err()
        {
            self.kill.cancel();
            let _ =
                tokio::time::timeout(GRACEFUL_EXIT_TIMEOUT * 2, wait_exit(&mut self.exit)).await;
        }
    }
}

impl Drop for WarmPlayer {
    fn drop(&mut self) {
        // A warm player nobody holds any more must not linger. A no-op when
        // the process has already exited.
        self.kill.cancel();
    }
}

async fn wait_exit(exit: &mut watch::Receiver<Option<ExitResult>>) -> ExitResult {
    match exit.wait_for(|result| result.is_some()).await {
        Ok(result) => result.clone().unwrap_or(Ok(())),
        Err(_) => Err("The player stopped unexpectedly".to_string()),
    }
}

fn enabled() -> bool {
    !*DISABLED_BY_ENV && FAILURES.load(Ordering::Relaxed) < MAX_FAILURES
}

fn note_failure(error: &anyhow::Error) {
    let failures = FAILURES.fetch_add(1, Ordering::Relaxed) + 1;
    log(format!("warm player unavailable: {error:#}"));
    if failures == MAX_FAILURES {
        log("warm players disabled, starting a new mpv for every play".to_string());
    }
}

/// Removes a playing warm player from the registry, handing its ownership to
/// the caller. With `id`, only if the entry is still that very player.
pub(super) fn take_playing(source_id: i64, key: &str, id: Option<u64>) -> Option<WarmPlayer> {
    let mut playing = PLAYING.lock().ok()?;
    let key = (source_id, key.to_string());
    if id.is_some_and(|id| playing.get(&key).is_none_or(|player| player.id != id)) {
        return None;
    }
    playing.remove(&key)
}

/// Plays `plan` in a warm player when one is available, otherwise in a freshly
/// spawned mpv. `evicted` are the warm players this play pushed out of their
/// stream slot; one of them is reused in place when it can be.
pub(super) async fn play(
    plan: &PlayPlan,
    key: PlayerKey,
    evicted: Vec<WarmPlayer>,
    token: &CancellationToken,
) -> Result<()> {
    let signature = plan.signature();
    let user = ipc::user_options(&plan.user_args);
    let mut player = None;
    for mut candidate in evicted {
        if player.is_none() && !token.is_cancelled() && candidate.can_take_over(plan, &signature) {
            match candidate.load(plan, &user).await {
                Ok(()) => {
                    player = Some(candidate);
                    continue;
                }
                Err(e) => log(format!("could not reuse player: {e:#}")),
            }
        }
        candidate.stop().await;
    }
    // Stopped or replaced while the evicted players were shutting down.
    if token.is_cancelled() {
        if let Some(player) = player {
            player.stop().await;
        }
        return Ok(());
    }
    if player.is_none()
        && enabled()
        && let Some(mut standby) = take_standby(&signature)
    {
        match standby.load(plan, &user).await {
            Ok(()) => {
                FAILURES.store(0, Ordering::Relaxed);
                player = Some(standby);
            }
            Err(e) => {
                note_failure(&e);
                standby.stop().await;
            }
        }
    }
    refresh_standby(signature);
    match player {
        Some(player) => run(player, key, token).await,
        None => run_player(plan.cli_args(), token).await,
    }
}

/// Waits for a loaded warm player to exit, or stops it when `token` is
/// cancelled, unless whoever cancelled it took the player over first.
async fn run(player: WarmPlayer, key: PlayerKey, token: &CancellationToken) -> Result<()> {
    let id = player.id;
    let mut exit = player.exit.clone();
    if let Ok(mut playing) = PLAYING.lock() {
        playing.insert(key.clone(), player);
    }
    tokio::select! {
        result = wait_exit(&mut exit) => {
            drop(take_playing(key.0, &key.1, Some(id)));
            result.map_err(|error| anyhow!(error))
        }
        _ = token.cancelled() => {
            if let Some(player) = take_playing(key.0, &key.1, Some(id)) {
                player.stop().await;
            }
            Ok(())
        }
    }
}

fn take_standby(signature: &[String]) -> Option<WarmPlayer> {
    // Never wait here: while a standby is being started or pinged, spawning
    // a fresh mpv is the faster choice.
    let mut standby = STANDBY.try_lock().ok()?;
    if standby
        .as_ref()
        .is_some_and(|player| player.alive() && player.signature == signature)
    {
        return standby.take();
    }
    None
}

/// Makes sure, in the background, that an idle player matching `signature` is
/// waiting for the next play.
fn refresh_standby(signature: Vec<String>) {
    if !enabled() {
        return;
    }
    if !HEARTBEAT_STARTED.swap(true, Ordering::Relaxed) {
        tokio::spawn(heartbeat());
    }
    tokio::spawn(async move {
        tokio::time::sleep(STANDBY_DELAY).await;
        let mut standby = STANDBY.lock().await;
        if standby
            .as_ref()
            .is_some_and(|player| player.alive() && player.signature == signature)
        {
            return;
        }
        if let Some(outdated) = standby.take() {
            outdated.stop().await;
        }
        let spawned = match runtime_dir() {
            Ok(dir) => spawn_standby(&dir, signature).await,
            Err(e) => Err(e),
        };
        match spawned {
            Ok(player) => *standby = Some(player),
            Err(e) => note_failure(&e),
        }
    });
}

/// Keeps the standby's watchdog fed and notices a standby that died.
async fn heartbeat() {
    loop {
        tokio::time::sleep(HEARTBEAT_INTERVAL).await;
        let mut standby = STANDBY.lock().await;
        let Some(player) = standby.as_mut() else {
            continue;
        };
        let pinged = player
            .ipc
            .command(json!(["script-message", WATCHDOG_PING]))
            .await;
        if (pinged.is_err() || !player.alive())
            && let Some(dead) = standby.take()
        {
            dead.stop().await;
        }
    }
}

/// Starts an idle mpv with the process-level arguments in `signature` and
/// connects to it. The process is killed again if any part of that fails.
async fn spawn_standby(dir: &Path, signature: Vec<String>) -> Result<WarmPlayer> {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let name = format!("otv-{}-{id}", std::process::id());
    let endpoint = ipc::endpoint(dir, &name)
        .or_else(|| ipc::endpoint(&std::env::temp_dir(), &name))
        .context("no path short enough for the IPC socket")?;
    ipc::remove_endpoint(&endpoint);
    let watchdog = dir.join(WATCHDOG_FILE);
    std::fs::write(&watchdog, WATCHDOG_SCRIPT)?;

    // Our own arguments go last: not even user parameters may turn the
    // standby into a visible or non-idle player.
    let mut child = Command::new(MPV_PATH.clone())
        .args(&signature)
        .arg(ARG_MSG_LEVEL)
        .arg(ARG_IDLE_ONCE)
        .arg(ARG_NO_WINDOW)
        .arg(format!("--input-ipc-server={endpoint}"))
        .arg(format!("--script={}", watchdog.display()))
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let output = child
        .stdout
        .take()
        .map(|stdout| tokio::spawn(collect_output_tail(stdout)));
    let (exited, exit) = watch::channel(None);
    let kill = CancellationToken::new();
    let reaper_kill = kill.clone();
    let reaper_endpoint = endpoint.clone();
    // Owns the process for its whole life, whoever holds the WarmPlayer.
    tokio::spawn(async move {
        let result = tokio::select! {
            status = child.wait() => match status {
                Ok(status) => exit_result(status, output).await,
                Err(e) => Err(e.to_string()),
            },
            _ = reaper_kill.cancelled() => {
                stop_gracefully(&mut child).await;
                Ok(())
            }
        };
        ipc::remove_endpoint(&reaper_endpoint);
        exited.send_replace(Some(result));
    });

    match connect(&endpoint).await {
        Ok((ipc, baseline, baseline_script_opts)) => Ok(WarmPlayer {
            id,
            signature,
            ipc,
            baseline,
            baseline_script_opts,
            exit,
            kill,
            records: false,
            saves_position: false,
        }),
        Err(e) => {
            kill.cancel();
            Err(e)
        }
    }
}

/// Connects to a fresh standby, checks that its watchdog is running and
/// records the option values per-channel options are later reset to.
async fn connect(
    endpoint: &str,
) -> Result<(IpcClient, HashMap<String, String>, HashMap<String, String>)> {
    let mut ipc = IpcClient::connect(endpoint, CONNECT_TIMEOUT).await?;
    // Without the watchdog (mpv built without Lua) an orphaned standby would
    // stay around forever, so warm players are not used at all.
    // mpv can accept IPC clients a moment before its scripts have run.
    let mut watchdog_ready = false;
    for _ in 0..WATCHDOG_READY_ATTEMPTS {
        let ready = ipc.command(json!(["get_property", WATCHDOG_READY])).await;
        if ready.ok() == Some(Value::Bool(true)) {
            watchdog_ready = true;
            break;
        }
        tokio::time::sleep(WATCHDOG_READY_RETRY).await;
    }
    if !watchdog_ready {
        bail!("mpv did not load the standby watchdog script");
    }
    let mut baseline = HashMap::new();
    for name in FILE_OPTIONS {
        let value = ipc
            .command(json!(["get_property_string", format!("options/{name}")]))
            .await?;
        let value = value.as_str().context("option value is not a string")?;
        baseline.insert(name.to_string(), value.to_string());
    }
    let script_opts = ipc
        .command(json!(["get_property", "options/script-opts"]))
        .await?;
    let baseline_script_opts = script_opts
        .as_object()
        .map(|opts| {
            opts.iter()
                .filter_map(|(key, value)| Some((key.clone(), value.as_str()?.to_string())))
                .collect()
        })
        .unwrap_or_default();
    Ok((ipc, baseline, baseline_script_opts))
}

#[cfg(test)]
mod test_warm {
    use super::super::{OPT_TITLE, OPT_USER_AGENT, write_player_script_to};
    use super::*;
    use std::path::PathBuf;

    fn test_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("otv-test-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn signature() -> Vec<String> {
        ["--no-config", "--vo=null", "--ao=null"]
            .iter()
            .map(|a| a.to_string())
            .collect()
    }

    fn plan(url: &str, title: &str) -> PlayPlan {
        PlayPlan {
            urls: vec![url.to_string()],
            file_opts: vec![
                (OPT_TITLE, title.to_string()),
                ("loop-playlist", "inf".to_string()),
            ],
            process_args: signature(),
            ..Default::default()
        }
    }

    async fn property(player: &mut WarmPlayer, name: &str) -> Value {
        player
            .ipc
            .command(json!(["get_property", name]))
            .await
            .unwrap()
    }

    async fn wait_until_playing(player: &mut WarmPlayer) {
        for _ in 0..200 {
            if player
                .ipc
                .command(json!(["get_property", "time-pos"]))
                .await
                .is_ok()
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("player never started playing");
    }

    fn media() -> String {
        std::env::var("MPV_TEST_MEDIA").expect("MPV_TEST_MEDIA not set")
    }

    /// `MPV_TEST_MEDIA=/path/clip.ts cargo test -- --ignored real_mpv`
    #[tokio::test]
    #[ignore = "needs mpv and MPV_TEST_MEDIA pointing at a local file"]
    async fn real_mpv_standby_loads_reuses_and_stops() {
        let dir = test_dir("reuse");
        let user = HashMap::new();
        let mut player = spawn_standby(&dir, signature()).await.unwrap();
        assert!(player.alive());
        assert_eq!(property(&mut player, "idle-active").await, json!(true));

        let mut first = plan(&media(), "First, channel");
        first
            .file_opts
            .push((OPT_USER_AGENT, "First UA".to_string()));
        let started = std::time::Instant::now();
        player.load(&first, &user).await.unwrap();
        wait_until_playing(&mut player).await;
        println!("standby load -> playing: {:?}", started.elapsed());
        assert_eq!(
            property(&mut player, "options/title").await,
            json!("First, channel")
        );
        assert_eq!(
            property(&mut player, "options/user-agent").await,
            json!("First UA")
        );

        // the next channel takes the same process over; nothing of the first one stays
        let second = plan(&media(), "Second");
        assert!(player.can_take_over(&second, &signature()));
        let started = std::time::Instant::now();
        player.load(&second, &user).await.unwrap();
        wait_until_playing(&mut player).await;
        println!("in-place load -> playing: {:?}", started.elapsed());
        assert_eq!(
            property(&mut player, "options/title").await,
            json!("Second")
        );
        assert_eq!(
            property(&mut player, "options/user-agent").await,
            json!("libmpv")
        );
        assert_eq!(property(&mut player, "playlist-count").await, json!(1));

        let mut other = signature();
        other.push("--ytdl=no".to_string());
        assert!(!player.can_take_over(&second, &other));

        let mut exit = player.exit.clone();
        let started = std::time::Instant::now();
        player.stop().await;
        assert!(started.elapsed() < GRACEFUL_EXIT_TIMEOUT);
        assert_eq!(wait_exit(&mut exit).await, Ok(()));
        // the reaper removes the socket mpv leaves behind
        tokio::time::sleep(Duration::from_millis(50)).await;
        let sockets = std::fs::read_dir(&dir)
            .unwrap()
            .filter(|e| {
                e.as_ref()
                    .unwrap()
                    .path()
                    .extension()
                    .is_some_and(|x| x == "sock")
            })
            .count();
        assert_eq!(sockets, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    #[ignore = "needs mpv"]
    async fn real_mpv_failed_stream_ends_the_player_with_its_error() {
        let dir = test_dir("fail");
        let mut player = spawn_standby(&dir, signature()).await.unwrap();
        let bad = plan("/nonexistent/open-tv-test.ts", "Broken");
        player.load(&bad, &HashMap::new()).await.unwrap();
        let mut exit = player.exit.clone();
        let error = tokio::time::timeout(Duration::from_secs(5), wait_exit(&mut exit))
            .await
            .expect("a failed stream must not leave an invisible idle player")
            .unwrap_err();
        assert!(error.contains("open-tv-test.ts"), "{error}");
        assert!(!player.alive());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    #[ignore = "needs mpv and MPV_TEST_MEDIA pointing at a local file"]
    async fn real_mpv_warm_recording_is_finalized_and_never_reused() {
        let dir = test_dir("record");
        let record = dir.join("out.mp4");
        let mut player = spawn_standby(&dir, signature()).await.unwrap();
        let mut recording = plan(&media(), "Recorded");
        recording
            .file_opts
            .push((OPT_RECORD, record.display().to_string()));
        player.load(&recording, &HashMap::new()).await.unwrap();
        wait_until_playing(&mut player).await;
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert!(!player.can_take_over(&plan(&media(), "Next"), &signature()));
        player.stop().await;
        let recorded = std::fs::read(&record).unwrap();
        assert!(
            recorded.windows(4).any(|w| w == b"moov"),
            "recording has no index"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    #[ignore = "needs mpv and MPV_TEST_MEDIA pointing at a local file"]
    async fn real_mpv_play_hands_an_evicted_player_to_the_next_channel() {
        let dir = test_dir("handover");
        let first = spawn_standby(&dir, signature()).await.unwrap();
        let first_id = first.id;
        let old_token = CancellationToken::new();
        let old_key = (-201, "old".to_string());
        // an "old" play that owns the player through the registry
        let mut loaded = first;
        loaded
            .load(&plan(&media(), "Old"), &HashMap::new())
            .await
            .unwrap();
        let old = tokio::spawn({
            let (token, key) = (old_token.clone(), old_key.clone());
            async move { run(loaded, key, &token).await }
        });
        tokio::time::sleep(Duration::from_millis(300)).await;

        // what `mpv::play` does when the new channel evicts the old one
        let evicted: Vec<WarmPlayer> = take_playing(old_key.0, &old_key.1, None)
            .into_iter()
            .collect();
        assert_eq!(evicted.len(), 1);
        old_token.cancel();
        // the old play ends at once and does not stop the player it no longer owns
        tokio::time::timeout(Duration::from_millis(500), old)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(evicted[0].alive());

        let new_token = CancellationToken::new();
        let new_key = (-201, "new".to_string());
        let new = tokio::spawn({
            let (token, key) = (new_token.clone(), new_key.clone());
            let plan = plan(&media(), "New");
            async move { play(&plan, key, evicted, &token).await }
        });
        tokio::time::sleep(Duration::from_millis(500)).await;
        {
            let playing = PLAYING.lock().unwrap();
            assert_eq!(
                playing.get(&new_key).map(|p| p.id),
                Some(first_id),
                "same process reused"
            );
        }
        new_token.cancel();
        tokio::time::timeout(Duration::from_secs(3), new)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(take_playing(new_key.0, &new_key.1, None).is_none());
        // `play` asked for a standby in the background; do not leave it behind
        tokio::time::sleep(STANDBY_DELAY + Duration::from_millis(1500)).await;
        if let Some(standby) = STANDBY.lock().await.take() {
            standby.stop().await;
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A player with the bundled player script loaded, playing `media`.
    async fn audio_player(name: &str, media: &str) -> (WarmPlayer, PathBuf) {
        script_player(name, &[media], &[]).await
    }

    /// Like `audio_player`, with a playlist and extra mpv arguments.
    async fn script_player(name: &str, urls: &[&str], extra: &[String]) -> (WarmPlayer, PathBuf) {
        let media = urls[0];
        let dir = test_dir(name);
        let mut signature = signature();
        signature.extend(extra.iter().cloned());
        signature.push(format!(
            "--script={}",
            write_player_script_to(&dir).unwrap()
        ));
        let mut player = spawn_standby(&dir, signature.clone()).await.unwrap();
        let mut plan = plan(media, "Audio");
        plan.urls = urls.iter().map(|url| url.to_string()).collect();
        plan.file_opts.retain(|(name, _)| *name != "loop-playlist");
        plan.process_args = signature;
        player.load(&plan, &HashMap::new()).await.unwrap();
        wait_until_playing(&mut player).await;
        (player, dir)
    }

    /// What every click on the on-screen audio button runs.
    async fn click_audio_button(player: &mut WarmPlayer) {
        player
            .ipc
            .command(json!(["script-binding", "open_tv_player/select-audio"]))
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(250)).await;
    }

    /// What scrolling over the on-screen audio button runs.
    async fn scroll_audio_button(player: &mut WarmPlayer, binding: &str) {
        player
            .ipc
            .command(json!([
                "script-binding",
                format!("open_tv_player/{binding}")
            ]))
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(150)).await;
    }

    async fn press(player: &mut WarmPlayer, key: &str) {
        player.ipc.command(json!(["keypress", key])).await.unwrap();
        tokio::time::sleep(Duration::from_millis(250)).await;
    }

    async fn set_aid(player: &mut WarmPlayer, aid: Value) {
        player
            .ipc
            .command(json!(["set_property", "aid", aid]))
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(150)).await;
    }

    #[tokio::test]
    #[ignore = "needs mpv and MPV_TEST_MEDIA pointing at a local file with one audio track"]
    async fn real_mpv_audio_button_never_silences_a_single_track_stream() {
        let (mut player, dir) = audio_player("audio1", &media()).await;
        assert_eq!(property(&mut player, "aid").await, json!(1));
        // stock mpv would switch to "no audio" on the first click
        for _ in 0..3 {
            click_audio_button(&mut player).await;
            assert_eq!(property(&mut player, "aid").await, json!(1));
        }
        // audio is off for whatever reason: a click brings it back
        set_aid(&mut player, json!("no")).await;
        assert_eq!(property(&mut player, "aid").await, json!(false));
        click_audio_button(&mut player).await;
        assert_eq!(property(&mut player, "aid").await, json!(1));
        // no selection list was opened that a later key press could act on
        press(&mut player, "ENTER").await;
        assert_eq!(property(&mut player, "aid").await, json!(1));
        // scrolling over the button cannot switch it off either
        for binding in ["next-audio", "previous-audio", "next-audio"] {
            scroll_audio_button(&mut player, binding).await;
            assert_eq!(property(&mut player, "aid").await, json!(1));
        }
        set_aid(&mut player, json!("no")).await;
        scroll_audio_button(&mut player, "previous-audio").await;
        assert_eq!(property(&mut player, "aid").await, json!(1));
        player.stop().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    #[ignore = "needs mpv and MPV_TEST_MEDIA_2AUDIO pointing at a local file with two audio tracks"]
    async fn real_mpv_audio_button_lists_only_real_tracks() {
        let media = std::env::var("MPV_TEST_MEDIA_2AUDIO").expect("MPV_TEST_MEDIA_2AUDIO not set");
        let (mut player, dir) = audio_player("audio2", &media).await;
        assert_eq!(property(&mut player, "aid").await, json!(1));
        // choosing the track that is already playing keeps it (mpv's own list
        // would deselect it)
        click_audio_button(&mut player).await;
        press(&mut player, "ENTER").await;
        assert_eq!(property(&mut player, "aid").await, json!(1));
        // choosing the other one switches
        click_audio_button(&mut player).await;
        press(&mut player, "DOWN").await;
        press(&mut player, "ENTER").await;
        assert_eq!(property(&mut player, "aid").await, json!(2));
        click_audio_button(&mut player).await;
        press(&mut player, "ENTER").await;
        assert_eq!(property(&mut player, "aid").await, json!(2));
        // the list has exactly the two tracks: one step past the last entry
        // wraps or stays, but can never land on a "none" entry
        click_audio_button(&mut player).await;
        press(&mut player, "DOWN").await;
        press(&mut player, "ENTER").await;
        assert_ne!(property(&mut player, "aid").await, json!(false));
        // closing the list changes nothing
        set_aid(&mut player, json!(2)).await;
        click_audio_button(&mut player).await;
        press(&mut player, "ESC").await;
        assert_eq!(property(&mut player, "aid").await, json!(2));
        // audio off: the list still only offers real tracks
        set_aid(&mut player, json!("no")).await;
        click_audio_button(&mut player).await;
        press(&mut player, "ENTER").await;
        assert_eq!(property(&mut player, "aid").await, json!(1));
        // scrolling steps through the real tracks only, in both directions
        let mut seen = Vec::new();
        for binding in ["next-audio", "next-audio", "next-audio", "previous-audio"] {
            scroll_audio_button(&mut player, binding).await;
            seen.push(property(&mut player, "aid").await);
        }
        assert_eq!(seen, [json!(2), json!(1), json!(2), json!(1)]);
        set_aid(&mut player, json!("no")).await;
        scroll_audio_button(&mut player, "next-audio").await;
        assert_eq!(property(&mut player, "aid").await, json!(1));
        player.stop().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    async fn open(player: &mut WarmPlayer, binding: &str) {
        player
            .ipc
            .command(json!([
                "script-binding",
                format!("open_tv_player/{binding}")
            ]))
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
    }

    #[tokio::test]
    #[ignore = "needs mpv and MPV_TEST_MEDIA pointing at a local file with one audio track"]
    async fn real_mpv_menu_entries_never_silence_playback() {
        let (mut player, dir) = audio_player("menu", &media()).await;
        // walk every menu entry, accepting whatever it offers first
        for entry in 0..5 {
            open(&mut player, "menu").await;
            for _ in 0..entry {
                press(&mut player, "DOWN").await;
            }
            press(&mut player, "ENTER").await;
            // a picker is open (ENTER takes its default) or a card (any key closes it)
            press(&mut player, "ENTER").await;
            assert_eq!(
                property(&mut player, "aid").await,
                json!(1),
                "menu entry {entry}"
            );
            assert_eq!(
                property(&mut player, "mute").await,
                json!(false),
                "menu entry {entry}"
            );
        }
        // audio is off: Menu > Audio track brings it back
        set_aid(&mut player, json!("no")).await;
        open(&mut player, "menu").await;
        press(&mut player, "ENTER").await;
        assert_eq!(property(&mut player, "aid").await, json!(1));

        // a card swallows the key that closes it, then gives the keys back
        assert_eq!(property(&mut player, "pause").await, json!(false));
        for card in ["shortcuts", "stream-details"] {
            open(&mut player, card).await;
            press(&mut player, "SPACE").await;
            assert_eq!(
                property(&mut player, "pause").await,
                json!(false),
                "{card} open"
            );
            press(&mut player, "SPACE").await;
            assert_eq!(
                property(&mut player, "pause").await,
                json!(true),
                "{card} closed"
            );
            press(&mut player, "SPACE").await;
        }
        // a stream without subtitles: the picker has nothing to switch
        open(&mut player, "select-subtitles").await;
        press(&mut player, "ENTER").await;
        assert_eq!(property(&mut player, "sid").await, json!(false));
        player.stop().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    #[ignore = "needs mpv and MPV_TEST_MEDIA_SUBS pointing at a local file with two subtitle tracks"]
    async fn real_mpv_subtitle_and_picture_pickers_do_what_they_say() {
        let media = std::env::var("MPV_TEST_MEDIA_SUBS").expect("MPV_TEST_MEDIA_SUBS not set");
        let (mut player, dir) = audio_player("subs", &media).await;
        set_aid(&mut player, json!(1)).await;
        player
            .ipc
            .command(json!(["set_property", "sid", 1]))
            .await
            .unwrap();
        // list: Off, track 1 (current, preselected), track 2
        open(&mut player, "select-subtitles").await;
        press(&mut player, "ENTER").await;
        assert_eq!(
            property(&mut player, "sid").await,
            json!(1),
            "current choice is kept"
        );
        open(&mut player, "select-subtitles").await;
        press(&mut player, "DOWN").await;
        press(&mut player, "ENTER").await;
        assert_eq!(property(&mut player, "sid").await, json!(2));
        open(&mut player, "select-subtitles").await;
        press(&mut player, "UP").await;
        press(&mut player, "UP").await;
        press(&mut player, "ENTER").await;
        assert_eq!(
            property(&mut player, "sid").await,
            json!(false),
            "Off is the first entry"
        );
        // with subtitles off, Off is preselected and stays off
        open(&mut player, "select-subtitles").await;
        press(&mut player, "ENTER").await;
        assert_eq!(property(&mut player, "sid").await, json!(false));

        // picture shape: Fit (current), 16:9, 4:3, Fill
        let mut seen = Vec::new();
        for _ in 0..4 {
            open(&mut player, "picture-shape").await;
            press(&mut player, "DOWN").await;
            press(&mut player, "ENTER").await;
            let aspect = property(&mut player, "video-aspect-override").await;
            let panscan = property(&mut player, "panscan").await;
            seen.push((
                format!("{:.2}", aspect.as_f64().unwrap()),
                panscan.as_f64().unwrap(),
            ));
        }
        let expected = [("1.78", 0.0), ("1.33", 0.0), ("-2.00", 1.0), ("-2.00", 0.0)];
        let expected: Vec<(String, f64)> =
            expected.iter().map(|(a, p)| (a.to_string(), *p)).collect();
        assert_eq!(seen, expected);
        // none of this touched the audio
        assert_eq!(property(&mut player, "aid").await, json!(1));
        player.stop().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    const LAST_ACTION: &str = "user-data/open-tv-player/last-action";

    async fn last_action(player: &mut WarmPlayer) -> Value {
        // unset until the script has run its first action
        let read = json!(["get_property", LAST_ACTION]);
        let action = player.ipc.command(read).await.unwrap_or(json!(""));
        let reset = json!(["set_property", LAST_ACTION, ""]);
        player.ipc.command(reset).await.unwrap();
        action
    }

    #[tokio::test]
    #[ignore = "needs mpv and MPV_TEST_MEDIA pointing at a local file with one audio track"]
    async fn real_mpv_right_click_and_sharp_key_are_safe_by_default() {
        let (mut player, dir) = audio_player("keys1", &media()).await;
        // right click on the picture: our menu, not mpv's raw context menu
        press(&mut player, "MBTN_RIGHT").await;
        assert_eq!(last_action(&mut player).await, json!("menu"));
        press(&mut player, "ESC").await;
        // #: stock mpv cycles to "no audio" here
        for _ in 0..3 {
            press(&mut player, "SHARP").await;
            assert_eq!(property(&mut player, "aid").await, json!(1));
        }
        assert_eq!(last_action(&mut player).await, json!("cycle-audio"));
        set_aid(&mut player, json!("no")).await;
        press(&mut player, "SHARP").await;
        assert_eq!(property(&mut player, "aid").await, json!(1));
        player.stop().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    #[ignore = "needs mpv and MPV_TEST_MEDIA_2AUDIO pointing at a local file with two audio tracks"]
    async fn real_mpv_sharp_key_steps_through_real_tracks_only() {
        let media = std::env::var("MPV_TEST_MEDIA_2AUDIO").expect("MPV_TEST_MEDIA_2AUDIO not set");
        let (mut player, dir) = audio_player("keys2", &media).await;
        let mut seen = Vec::new();
        for _ in 0..4 {
            press(&mut player, "SHARP").await;
            seen.push(property(&mut player, "aid").await);
        }
        assert_eq!(seen, [json!(2), json!(1), json!(2), json!(1)]);
        player.stop().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    #[ignore = "needs mpv and MPV_TEST_MEDIA pointing at a local file with one audio track"]
    async fn real_mpv_user_input_conf_overrides_our_bindings() {
        let conf = test_dir("keys3-conf").join("input.conf");
        std::fs::write(&conf, "MBTN_RIGHT cycle pause\nSHARP cycle mute\n").unwrap();
        let extra = [format!("--input-conf={}", conf.display())];
        let (mut player, dir) = script_player("keys3", &[&media()], &extra).await;
        last_action(&mut player).await;
        press(&mut player, "MBTN_RIGHT").await;
        assert_eq!(property(&mut player, "pause").await, json!(true));
        press(&mut player, "SHARP").await;
        assert_eq!(property(&mut player, "mute").await, json!(true));
        // neither of our actions ran
        assert_eq!(last_action(&mut player).await, json!(""));
        assert_eq!(property(&mut player, "aid").await, json!(1));
        player.stop().await;
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(conf.parent().unwrap());
    }

    #[tokio::test]
    #[ignore = "needs mpv and MPV_TEST_MEDIA pointing at a local file"]
    async fn real_mpv_playlist_list_jumps_between_entries() {
        let media = media();
        let (mut player, dir) = script_player("queue", &[&media, &media, &media], &[]).await;
        assert_eq!(property(&mut player, "playlist-count").await, json!(3));
        assert_eq!(property(&mut player, "playlist-pos").await, json!(0));
        // the list opens on the current entry; choosing it changes nothing
        open(&mut player, "select-playlist").await;
        press(&mut player, "ENTER").await;
        assert_eq!(property(&mut player, "playlist-pos").await, json!(0));
        open(&mut player, "select-playlist").await;
        press(&mut player, "DOWN").await;
        press(&mut player, "DOWN").await;
        press(&mut player, "ENTER").await;
        assert_eq!(property(&mut player, "playlist-pos").await, json!(2));
        assert_eq!(last_action(&mut player).await, json!("select-playlist"));
        player.stop().await;
        let _ = std::fs::remove_dir_all(&dir);

        // a single stream has nothing to list, and no list is left open
        let (mut single, dir) = audio_player("queue1", &media).await;
        open(&mut single, "select-playlist").await;
        press(&mut single, "SPACE").await;
        assert_eq!(property(&mut single, "pause").await, json!(true));
        single.stop().await;
        let _ = std::fs::remove_dir_all(&dir);
    }
}
