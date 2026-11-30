use crate::settings::get_default_record_path;
use crate::types::{AppState, ChannelHttpHeaders, Settings, Source};
use crate::utils::{find_macos_bin, get_bin};
use crate::{log, sql};
use crate::{media_type, settings::get_settings, source_type, types::Channel};
use anyhow::{Context, Result};
use chrono::Local;

use directories::UserDirs;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex as StdMutex};
use std::time::Duration;
use std::{
    env::consts::OS,
    path::{Path, PathBuf},
    process::{ExitStatus, Stdio},
};
use tauri::State;
use tokio::sync::{Mutex, watch};
use tokio::task::JoinHandle;
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, BufReader},
    process::{Child, Command},
};
use tokio_util::sync::CancellationToken;

mod ipc;
mod warm;

const ARG_CACHE: &str = "--cache=";
const ARG_NO: &str = "no";
const ARG_YES: &str = "yes";
const ARG_MSG_LEVEL: &str = "--msg-level=all=error";
const ARG_YTDLP_PATH: &str = "--script-opts-append=ytdl_hook-ytdl_path=";
const ARG_VOLUME: &str = "--volume=";
const ARG_HWDEC: &str = "--hwdec=auto";
const ARG_GPU_NEXT: &str = "--vo=gpu-next";
const ARG_GPU_PROFILE_HIGH_QUALITY: &str = "--profile=high-quality";
const ARG_NO_YTDL: &str = "--ytdl=no";
const ARG_SCRIPT_OPTS_APPEND: &str = "--script-opts-append=";

// Options that belong to one channel rather than to the mpv process.
const OPT_SAVE_POSITION_ON_QUIT: &str = "save-position-on-quit";
const OPT_RESUME_PLAYBACK: &str = "resume-playback";
const OPT_RECORD: &str = "stream-record";
const OPT_TITLE: &str = "title";
const OPT_FORCE_MEDIA_TITLE: &str = "force-media-title";
const OPT_FORCE_WINDOW: &str = "force-window";
const OPT_PREFETCH_PLAYLIST: &str = "prefetch-playlist";
const OPT_LOOP_PLAYLIST: &str = "loop-playlist";
const OPT_ANALYZE_DURATION: &str = "demuxer-lavf-analyzeduration";
const OPT_STREAM_LAVF_O: &str = "stream-lavf-o";
const OPT_USER_AGENT: &str = "user-agent";
const OPT_HTTP_HEADERS: &str = "http-header-fields";
const OPT_YTDL_RAW_OPTIONS: &str = "ytdl-raw-options";
/// Every option `build_play_plan` may put in `PlayPlan::file_opts`.
const FILE_OPTIONS: [&str; 13] = [
    OPT_SAVE_POSITION_ON_QUIT,
    OPT_RESUME_PLAYBACK,
    OPT_RECORD,
    OPT_TITLE,
    OPT_FORCE_MEDIA_TITLE,
    OPT_FORCE_WINDOW,
    OPT_PREFETCH_PLAYLIST,
    OPT_LOOP_PLAYLIST,
    OPT_ANALYZE_DURATION,
    OPT_STREAM_LAVF_O,
    OPT_USER_AGENT,
    OPT_HTTP_HEADERS,
    OPT_YTDL_RAW_OPTIONS,
];
const FORCE_WINDOW_IMMEDIATE: &str = "immediate";
const LIVE_ANALYZE_DURATION: &str = "0.1";
const LIVE_RECONNECT: &str =
    "reconnect=1,reconnect_streamed=1,reconnect_on_network_error=1,reconnect_delay_max=4";
const IGNORE_SSL: &str = "no-check-certificates=True";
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
/// What the on-screen buttons run, all handled by the bundled player script.
///
/// Audio: mpv's own commands for the button can all end with no audio
/// selected (left click, middle click and the wheel cycle through "no audio",
/// and its track list deselects the track that is already playing).
/// Subtitles: a list with a labelled "Off" instead of blind cycling.
/// Menu: a short plain-language menu instead of mpv's raw lists of bindings,
/// properties and options.
/// Nothing an on-screen button does may print a stream address: for an
/// Xtream source it contains the account's user name and password.
const PLAYER_UI_OSC_SCRIPT_OPTS: [&str; 21] = [
    "osc-audio_track_mbtn_left_command=script-binding open_tv_player/select-audio",
    "osc-audio_track_mbtn_mid_command=script-binding open_tv_player/select-audio",
    "osc-audio_track_mbtn_right_command=script-binding open_tv_player/select-audio",
    "osc-audio_track_wheel_down_command=script-binding open_tv_player/next-audio",
    "osc-audio_track_wheel_up_command=script-binding open_tv_player/previous-audio",
    "osc-sub_track_mbtn_left_command=script-binding open_tv_player/select-subtitles; script-message-to osc osc-hide",
    "osc-sub_track_mbtn_mid_command=script-binding open_tv_player/select-subtitles; script-message-to osc osc-hide",
    "osc-sub_track_mbtn_right_command=script-binding open_tv_player/select-subtitles; script-message-to osc osc-hide",
    "osc-menu_mbtn_left_command=script-binding open_tv_player/menu; script-message-to osc osc-hide",
    "osc-menu_mbtn_mid_command=script-binding open_tv_player/menu; script-message-to osc osc-hide",
    "osc-menu_mbtn_right_command=script-binding open_tv_player/menu; script-message-to osc osc-hide",
    // The title: stock mpv opens a raw statistics page on left click, prints
    // the stream URL (which can hold credentials) on middle click and opens
    // the watch history on right click.
    "osc-title_mbtn_left_command=script-binding open_tv_player/stream-details",
    "osc-title_mbtn_mid_command=",
    "osc-title_mbtn_right_command=",
    // Playlist buttons: stock mpv prints the playlist, which is a list of
    // stream URLs, on left and middle click. Left click now only steps;
    // middle and right click list the entries by title.
    "osc-playlist_prev_mbtn_left_command=playlist-prev",
    "osc-playlist_prev_mbtn_mid_command=script-binding open_tv_player/select-playlist; script-message-to osc osc-hide",
    "osc-playlist_prev_mbtn_right_command=script-binding open_tv_player/select-playlist; script-message-to osc osc-hide",
    "osc-playlist_next_mbtn_left_command=playlist-next",
    "osc-playlist_next_mbtn_mid_command=script-binding open_tv_player/select-playlist; script-message-to osc osc-hide",
    "osc-playlist_next_mbtn_right_command=script-binding open_tv_player/select-playlist; script-message-to osc osc-hide",
    // Volume: no audio-device list, where a wrong pick means silence.
    "osc-volume_mbtn_right_command=",
];
const ARG_SCRIPT: &str = "--script=";
/// The file name is what mpv derives the script name `open_tv_player` from.
const PLAYER_SCRIPT_FILE: &str = "open-tv-player.lua";
const PLAYER_SCRIPT: &str = include_str!("mpv/player.lua");
/// A live stream has no meaningful seek range to draw.
const PLAYER_UI_OSC_LIVE_OPT: &str = "osc-seekrangestyle=none";
/// The on-screen-controller's own default, for when a live channel is followed
/// by a movie in the same mpv.
const PLAYER_UI_OSC_LIVE_RESET: &str = "osc-seekrangestyle=inverted";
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
    let downloads = crate::downloads::engine::engine(&state).await;
    let plan = get_play_plan(&channel, record, record_path, &source, Some(&downloads))?;
    let key = channel.id.context("no channel id")?.to_string();
    let token = CancellationToken::new();
    if plan.offline {
        return play_offline(plan, key, token, state).await;
    }
    let source_id = source.as_ref().and_then(|s| s.id);

    // Take the stream slot before anything is spawned, then let whatever was
    // evicted really exit, so a provider that allows one connection never
    // sees two.
    let mut _exit_signal = None;
    let mut evicted_warm = Vec::new();
    if let (Some(source), Some(source_id)) = (source.as_ref(), source_id) {
        let take_evicted = |evicted_key: &str| {
            evicted_warm.extend(warm::take_playing(source_id, evicted_key, None));
        };
        match crate::utils::reserve_play_slot(
            source,
            key.clone(),
            token.clone(),
            &state,
            take_evicted,
        )
        .await
        {
            Ok(evicted) => {
                let exits = evicted_exits(source_id, &evicted);
                _exit_signal = Some(ExitSignal::register(source_id, key.clone()));
                wait_for_exits(exits).await;
            }
            Err(e) => log::log(format!("{:?}", e)),
        }
    }

    let result = match source_id {
        Some(source_id) => warm::play(&plan, (source_id, key.clone()), evicted_warm, &token).await,
        // Not tied to a source (watching a local re-stream): plain spawn.
        None => run_player(plan.cli_args(), &token).await,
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
    // The connection this play used is free again: a download that was
    // waiting for it can go on.
    downloads.wake();
    result
}

/// The plan for playing a finished download straight from the library. It
/// needs no channel row, so it works for an episode whose series is not
/// loaded and for a download whose source was deleted.
fn download_play_plan(download: &crate::downloads::Download) -> Result<PlayPlan> {
    let channel = Channel {
        // Only used to look up per-channel headers, which a file does not need.
        id: Some(download.channel_id.unwrap_or(-download.id)),
        name: download.title.clone(),
        url: Some(download.path.clone()),
        group: None,
        image: None,
        media_type: media_type::MOVIE,
        source_id: None,
        series_id: None,
        group_id: None,
        favorite: false,
        stream_id: None,
        tv_archive: None,
        season_id: None,
        episode_num: None,
        hidden: Some(false),
        season_number: None,
    };
    let local = crate::downloads::Offline {
        file: Some(download.path.clone()),
        next_episodes: None,
        all_local: true,
    };
    plan_for(&channel, None, &None, local)
}

/// Plays a finished download from its file. Returns when the player exits.
pub async fn play_download(
    download: crate::downloads::Download,
    state: State<'_, Mutex<AppState>>,
) -> Result<()> {
    let plan = download_play_plan(&download)?;
    let key = download_play_key(&download);
    play_offline(plan, key, CancellationToken::new(), state).await
}

/// The key `cancel_play` stops this download's player under: the channel id
/// when the item is in the catalog, else the download id negated.
pub fn download_play_key(download: &crate::downloads::Download) -> String {
    download.channel_id.unwrap_or(-download.id).to_string()
}

/// Plays downloaded files. Nothing is streamed, so no stream slot is taken
/// and a running download or another player on the source is left alone.
async fn play_offline(
    plan: PlayPlan,
    key: String,
    token: CancellationToken,
    state: State<'_, Mutex<AppState>>,
) -> Result<()> {
    if let Some(previous) = state
        .lock()
        .await
        .local_plays
        .insert(key.clone(), token.clone())
    {
        previous.cancel();
    }
    let result = run_player(plan.cli_args(), &token).await;
    // Whoever cancelled the token already took it out, and may have put a
    // newer one under the same key.
    if !token.is_cancelled() {
        state.lock().await.local_plays.remove(&key);
    }
    result
}

/// Runs one mpv process until it exits or `token` is cancelled.
async fn run_player(args: Vec<String>, token: &CancellationToken) -> Result<()> {
    // Stopped or replaced while waiting for the evicted player.
    if token.is_cancelled() {
        return Ok(());
    }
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
            exit_result(status?, output).await.map_err(|error| anyhow::anyhow!(error))
        },
        _ = token.cancelled() => {
            stop_gracefully(&mut cmd).await;
            Ok(())
        }
    }
}

/// Turns mpv's exit status into the result shown to the user: the tail of its
/// output when it failed.
async fn exit_result(status: ExitStatus, output: Option<JoinHandle<String>>) -> Result<(), String> {
    if status.success() {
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
        Err("Mpv encountered an unknown error".to_string())
    } else {
        Err(error)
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
static PLAYER_EXITS: LazyLock<StdMutex<PlayerExits>> = LazyLock::new(Default::default);
/// (source id, channel key) -> (registration id, "has exited").
type PlayerExits = HashMap<(i64, String), (u64, watch::Receiver<bool>)>;
static NEXT_EXIT_ID: AtomicU64 = AtomicU64::new(0);

/// Held by a player for as long as it may have a connection open. Dropping it,
/// on any path out of `play`, tells waiters that the player is gone.
pub(crate) struct ExitSignal {
    key: (i64, String),
    id: u64,
    exited: watch::Sender<bool>,
}

impl ExitSignal {
    pub(crate) fn register(source_id: i64, key: String) -> Self {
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
    let token = {
        let mut state = state.lock().await;
        let streaming = state
            .play_stop
            .get_mut(&source_id)
            .and_then(|slots| slots.shift_remove(&key));
        // A downloaded file being played holds no stream slot.
        streaming.or_else(|| state.local_plays.remove(&key))
    };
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
    /// The downloaded file to play instead of `channel.url`.
    local_file: Option<String>,
    /// True when everything to play is a local file: no provider is
    /// contacted, so no provider headers are sent and no stream slot is used.
    offline: bool,
    /// URLs (or downloaded files) of the episodes that follow `channel` in
    /// its season.
    next_episodes: Vec<String>,
    /// Fully resolved output file when recording.
    record_path: Option<String>,
    /// Path handed to mpv's ytdl hook (macOS, when mpv is not on PATH).
    ytdlp_path: Option<String>,
    /// True when the user's mpv config dir has script-opts/osc.conf.
    has_user_osc_conf: bool,
    /// Path of the bundled player script, when it could be written.
    player_script: Option<String>,
    /// User supplied mpv parameters, already split. Always emitted last.
    extra_params: Vec<String>,
}

fn get_play_plan(
    channel: &Channel,
    record: bool,
    record_path: Option<String>,
    source: &Option<Source>,
    downloads: Option<&crate::downloads::engine::Engine>,
) -> Result<PlayPlan> {
    // A recording is always made from the stream.
    let local = if record {
        crate::downloads::Offline::default()
    } else {
        crate::downloads::offline_for(channel, downloads)
    };
    let record_path = if record {
        let settings = get_settings()?;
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
    plan_for(channel, record_path, source, local)
}

/// Gathers what a plan needs from settings and database. `local` says which
/// parts are played from downloaded files; `record_path` is the resolved
/// output file when recording.
fn plan_for(
    channel: &Channel,
    record_path: Option<String>,
    source: &Option<Source>,
    local: crate::downloads::Offline,
) -> Result<PlayPlan> {
    let settings = get_settings()?;
    let headers = sql::get_channel_headers_by_id(channel.id.context("no channel id?")?)?;
    let next_episodes = match local.next_episodes {
        Some(next_episodes) => next_episodes,
        None if channel.episode_num.is_some() => sql::find_all_episodes_after(channel)?,
        None => Vec::new(),
    };
    let ytdlp_path = (OS == "macos" && *MPV_PATH != MPV_BIN_NAME).then(|| YTDLP_PATH.clone());
    let extra_params = match settings.mpv_params.as_deref() {
        #[cfg(not(target_os = "windows"))]
        Some(mpv_params) => shell_words::split(mpv_params)?,
        #[cfg(target_os = "windows")]
        Some(mpv_params) => winsplit::split(mpv_params),
        None => Vec::new(),
    };
    build_play_plan(PlayArgsInput {
        channel,
        settings: &settings,
        headers,
        source: source.as_ref(),
        local_file: local.file,
        offline: local.all_local,
        next_episodes,
        record_path,
        ytdlp_path,
        has_user_osc_conf: user_has_osc_conf(),
        player_script: write_player_script(),
        extra_params,
    })
}

/// What to play and how, split by when each part can be applied:
/// `file_opts` and `file_script_opts` belong to one channel and can be set on
/// a running mpv, `process_args` and `user_args` are fixed once mpv has started.
#[derive(Debug, Clone, PartialEq, Default)]
struct PlayPlan {
    /// The stream, followed by any queued episodes.
    urls: Vec<String>,
    /// Everything in `urls` is a downloaded file.
    offline: bool,
    /// Per-channel mpv options as (name, value). Names come from `FILE_OPTIONS`.
    file_opts: Vec<(&'static str, String)>,
    /// Per-channel `script-opts` entries.
    file_script_opts: Vec<&'static str>,
    /// `script-opts` entries to put back to their defaults when this channel
    /// is loaded into an mpv that played another one. Not part of `cli_args`.
    file_script_opts_reset: Vec<&'static str>,
    process_args: Vec<String>,
    /// The user's own mpv parameters. Always last so they override the rest.
    user_args: Vec<String>,
}

impl PlayPlan {
    /// Identifies which running mpv processes can play this plan: only one
    /// started with exactly these process-level arguments.
    fn signature(&self) -> Vec<String> {
        self.process_args
            .iter()
            .chain(&self.user_args)
            .cloned()
            .collect()
    }

    fn file_opt(&self, name: &str) -> Option<&str> {
        self.file_opts
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, value)| value.as_str())
    }

    /// The full command line for a freshly spawned mpv.
    fn cli_args(&self) -> Vec<String> {
        let file_opts = self
            .file_opts
            .iter()
            .map(|(name, value)| format!("--{name}={value}"));
        let file_script_opts = self
            .file_script_opts
            .iter()
            .map(|opt| format!("{ARG_SCRIPT_OPTS_APPEND}{opt}"));
        self.urls
            .iter()
            .cloned()
            .chain(file_opts)
            .chain(self.process_args.iter().cloned())
            .chain(file_script_opts)
            .chain(self.user_args.iter().cloned())
            .collect()
    }
}

#[cfg(test)]
fn build_play_args(input: PlayArgsInput) -> Result<Vec<String>> {
    Ok(build_play_plan(input)?.cli_args())
}

fn build_play_plan(input: PlayArgsInput) -> Result<PlayPlan> {
    let PlayArgsInput {
        channel,
        settings,
        headers,
        source,
        local_file,
        offline,
        next_episodes,
        record_path,
        ytdlp_path,
        has_user_osc_conf,
        player_script,
        extra_params,
    } = input;
    let is_live = channel.media_type == media_type::LIVESTREAM;
    let first = match local_file {
        Some(local_file) => local_file,
        None => channel.url.clone().context("no url")?,
    };
    let mut plan = PlayPlan {
        urls: vec![first],
        offline,
        user_args: extra_params,
        ..Default::default()
    };
    let file_opts = &mut plan.file_opts;
    let args = &mut plan.process_args;
    if channel.episode_num.is_some() {
        plan.urls.extend(next_episodes);
        file_opts.push((OPT_RESUME_PLAYBACK, ARG_NO.to_string()));
    }
    if !is_live {
        file_opts.push((OPT_SAVE_POSITION_ON_QUIT, ARG_YES.to_string()));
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
        file_opts.push((OPT_RECORD, path));
    }
    if let Some(ytdlp_path) = ytdlp_path {
        args.push(format!("{ARG_YTDLP_PATH}{ytdlp_path}"));
    }
    file_opts.push((OPT_TITLE, channel.name.clone()));
    args.push(ARG_MSG_LEVEL.to_string());
    // Show the window at once instead of only after the first decoded frame.
    file_opts.push((OPT_FORCE_WINDOW, FORCE_WINDOW_IMMEDIATE.to_string()));
    if is_live {
        file_opts.push((OPT_PREFETCH_PLAYLIST, ARG_YES.to_string()));
        file_opts.push((OPT_LOOP_PLAYLIST, "inf".to_string()));
        // Bound stream analysis: up to ~0.6s faster to first frame on
        // providers that do not burst data at connect.
        file_opts.push((OPT_ANALYZE_DURATION, LIVE_ANALYZE_DURATION.to_string()));
        file_opts.push((OPT_STREAM_LAVF_O, LIVE_RECONNECT.to_string()));
    }
    if offline || source.is_some_and(|s| s.source_type == source_type::XTREAM) {
        // Xtream URLs are direct media. Without this a failed stream is retried
        // through yt-dlp, which delays the error by several seconds.
        args.push(ARG_NO_YTDL.to_string());
    }
    if let Some(volume) = settings.volume {
        args.push(format!("{ARG_VOLUME}{volume}"));
    }
    // Local files need no provider headers or user agent.
    if !offline && (headers.is_some() || source.is_some()) {
        set_headers(headers, file_opts, source);
    }
    if settings.enable_player_ui.unwrap_or(true) {
        // For a series mpv plays a playlist, so one fixed title would be wrong
        // for every episode after the first.
        if channel.episode_num.is_none() {
            file_opts.push((OPT_FORCE_MEDIA_TITLE, channel.name.clone()));
        }
        args.extend(PLAYER_UI_ARGS.iter().map(|a| a.to_string()));
        if !has_user_osc_conf {
            args.extend(
                PLAYER_UI_OSC_OPTS
                    .iter()
                    .map(|opt| format!("{ARG_SCRIPT_OPTS_APPEND}{opt}")),
            );
            // Without the script the button keeps mpv's own commands.
            if let Some(player_script) = player_script {
                args.push(format!("{ARG_SCRIPT}{player_script}"));
                args.extend(
                    PLAYER_UI_OSC_SCRIPT_OPTS
                        .iter()
                        .map(|opt| format!("{ARG_SCRIPT_OPTS_APPEND}{opt}")),
                );
            }
            if is_live {
                plan.file_script_opts.push(PLAYER_UI_OSC_LIVE_OPT);
            } else {
                plan.file_script_opts_reset.push(PLAYER_UI_OSC_LIVE_RESET);
            }
        }
    }
    Ok(plan)
}

/// A per-user directory for the files handed to mpv: bundled scripts and the
/// IPC socket.
fn runtime_dir() -> Result<PathBuf> {
    // Tests must not write into the real app's directories.
    #[cfg(test)]
    let dir = std::env::temp_dir().join(format!("otv-test-{}-runtime", std::process::id()));
    #[cfg(not(test))]
    let dir = directories::ProjectDirs::from("dev", "fredol", "open-tv")
        .context("can't find project folder")?
        .cache_dir()
        .to_owned();
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// Writes the bundled player script where mpv can load it. None when that is
/// not possible; playback then goes on with mpv's default button behaviour.
fn write_player_script() -> Option<String> {
    let written = runtime_dir().and_then(|dir| write_player_script_to(&dir));
    written
        .map_err(|e| log::log(format!("player script unavailable: {e:#}")))
        .ok()
}

fn write_player_script_to(dir: &Path) -> Result<String> {
    let path = dir.join(PLAYER_SCRIPT_FILE);
    // Rewritten only when missing or outdated, so a running mpv never sees
    // a half-written file.
    if std::fs::read_to_string(&path).ok().as_deref() != Some(PLAYER_SCRIPT) {
        std::fs::write(&path, PLAYER_SCRIPT)?;
    }
    Ok(path
        .to_str()
        .context("script path is not valid UTF-8")?
        .to_string())
}

/// mpv's config directory, following mpv's own lookup order closely enough to
/// find a user osc.conf: $MPV_HOME, then %APPDATA%/mpv on Windows, otherwise
/// $XDG_CONFIG_HOME/mpv or ~/.config/mpv.
fn mpv_config_dir() -> Option<PathBuf> {
    let env_dir = |key: &str| {
        std::env::var_os(key)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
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
    file_opts: &mut Vec<(&'static str, String)>,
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
        file_opts.push((OPT_USER_AGENT, user_agent));
    }
    if headers.ignore_ssl == Some(true) {
        file_opts.push((OPT_YTDL_RAW_OPTIONS, IGNORE_SSL.to_string()));
    }
    if !headers_vec.is_empty() {
        file_opts.push((OPT_HTTP_HEADERS, headers_vec.join(",")));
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

    const ARG_FORCE_WINDOW: &str = "--force-window=immediate";
    const ARG_SAVE_POSITION_ON_QUIT: &str = "--save-position-on-quit=yes";
    const ARG_NO_RESUME_PLAYBACK: &str = "--resume-playback=no";
    const ARG_PREFETCH_PLAYLIST: &str = "--prefetch-playlist=yes";
    const ARG_LOOP_PLAYLIST: &str = "--loop-playlist=inf";
    const ARG_LIVE_ANALYZE_DURATION: &str = "--demuxer-lavf-analyzeduration=0.1";
    const ARG_LIVE_RECONNECT: &str = "--stream-lavf-o=reconnect=1,reconnect_streamed=1,reconnect_on_network_error=1,reconnect_delay_max=4";
    const ARG_FORCE_MEDIA_TITLE: &str = "--force-media-title=";
    const ARG_RECORD: &str = "--stream-record=";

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
            season_number: None,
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
            local_file: None,
            offline: false,
            next_episodes: Vec::new(),
            record_path: None,
            ytdlp_path: None,
            has_user_osc_conf: false,
            player_script: Some("/cache/open-tv-player.lua".to_string()),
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
        let (c, s, src) = (
            channel(media_type::LIVESTREAM),
            settings(),
            source(source_type::XTREAM),
        );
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
        for arg in [
            ARG_LIVE_ANALYZE_DURATION,
            ARG_LIVE_RECONNECT,
            ARG_LOOP_PLAYLIST,
        ] {
            assert!(!has(&args, arg), "unexpected {arg}");
        }
    }

    #[test]
    fn ytdl_is_disabled_only_for_xtream_sources() {
        let (c, s) = (channel(media_type::LIVESTREAM), settings());
        let xtream = source(source_type::XTREAM);
        let m3u = source(source_type::M3U);
        let custom = source(source_type::CUSTOM);
        assert!(has(
            &build_play_args(input(&c, &s, Some(&xtream))).unwrap(),
            ARG_NO_YTDL
        ));
        assert!(!has(
            &build_play_args(input(&c, &s, Some(&m3u))).unwrap(),
            ARG_NO_YTDL
        ));
        assert!(!has(
            &build_play_args(input(&c, &s, Some(&custom))).unwrap(),
            ARG_NO_YTDL
        ));
        assert!(!has(
            &build_play_args(input(&c, &s, None)).unwrap(),
            ARG_NO_YTDL
        ));
    }

    #[test]
    fn episodes_are_queued_after_the_first_url() {
        let (mut c, s) = (channel(media_type::SERIE), settings());
        c.episode_num = Some(2);
        let mut i = input(&c, &s, None);
        i.next_episodes = vec!["http://e/3.mkv".to_string(), "http://e/4.mkv".to_string()];
        let args = build_play_args(i).unwrap();
        assert_eq!(
            &args[1..4],
            ["http://e/3.mkv", "http://e/4.mkv", ARG_NO_RESUME_PLAYBACK]
        );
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
            assert!(
                has(&args, &format!("--script-opts-append={opt}")),
                "missing {opt}"
            );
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
        assert!(has(
            &args,
            "--script-opts-append=ytdl_hook-ytdl_path=/opt/homebrew/bin/yt-dlp"
        ));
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
        let text: String = (0..OUTPUT_TAIL_LINES + 25)
            .map(|i| format!("line {i}\n"))
            .collect();
        let tail = collect_output_tail(text.as_bytes()).await;
        let lines: Vec<&str> = tail.lines().collect();
        assert_eq!(lines.len(), OUTPUT_TAIL_LINES);
        assert_eq!(lines[0], "line 25");
        assert_eq!(
            *lines.last().unwrap(),
            format!("line {}", OUTPUT_TAIL_LINES + 24)
        );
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
        let mut child = Command::new("sleep")
            .arg("30")
            .kill_on_drop(true)
            .spawn()
            .unwrap();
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
        assert!(
            recorded.windows(4).any(|w| w == b"moov"),
            "recording has no index"
        );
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
        let error = run_player(args, &CancellationToken::new())
            .await
            .unwrap_err();
        assert!(error.to_string().contains("open-tv-test.ts"), "{error}");
    }

    #[test]
    fn plan_separates_channel_options_from_process_options() {
        let (c, s, src) = (
            channel(media_type::LIVESTREAM),
            settings(),
            source(source_type::XTREAM),
        );
        let mut i = input(&c, &s, Some(&src));
        i.extra_params = vec!["--volume=5".to_string()];
        i.headers = Some(ChannelHttpHeaders {
            user_agent: Some("UA".to_string()),
            ignore_ssl: Some(true),
            ..Default::default()
        });
        let plan = build_play_plan(i).unwrap();
        assert_eq!(plan.urls, ["http://example.invalid/live/1.ts"]);
        assert_eq!(plan.user_args, ["--volume=5"]);
        assert_eq!(plan.file_script_opts, ["osc-seekrangestyle=none"]);
        // every per-channel option is one the warm player knows how to reset
        for (name, _) in &plan.file_opts {
            assert!(
                FILE_OPTIONS.contains(name),
                "{name} missing from FILE_OPTIONS"
            );
        }
        let file_opt = |name: &str| {
            plan.file_opts
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, v)| v.as_str())
        };
        assert_eq!(file_opt("title"), Some("News, 24/7: HD"));
        assert_eq!(file_opt("user-agent"), Some("UA"));
        assert_eq!(
            file_opt("ytdl-raw-options"),
            Some("no-check-certificates=True")
        );
        assert_eq!(file_opt("force-window"), Some("immediate"));
        // nothing about the channel leaks into what identifies a reusable process
        let process = plan.process_args.join(" ");
        assert!(!process.contains("News") && !process.contains("UA"));
        assert!(has(&plan.process_args, ARG_NO_YTDL));
        assert!(has(
            &plan.process_args,
            "--script-opts-append=osc-layout=floating"
        ));
    }

    #[test]
    fn two_channels_of_one_source_share_process_args() {
        let (a, s, src) = (
            channel(media_type::LIVESTREAM),
            settings(),
            source(source_type::XTREAM),
        );
        let mut b = channel(media_type::LIVESTREAM);
        b.name = "Other".to_string();
        b.url = Some("http://example.invalid/live/2.ts".to_string());
        let plan_a = build_play_plan(input(&a, &s, Some(&src))).unwrap();
        let plan_b = build_play_plan(input(&b, &s, Some(&src))).unwrap();
        assert_eq!(plan_a.process_args, plan_b.process_args);
        assert_ne!(plan_a.file_opts, plan_b.file_opts);
        // a movie differs only in per-channel options too
        let movie = channel(media_type::MOVIE);
        let plan_movie = build_play_plan(input(&movie, &s, Some(&src))).unwrap();
        assert_eq!(plan_a.process_args, plan_movie.process_args);
    }

    #[test]
    fn on_screen_buttons_run_the_bundled_script() {
        let (c, s) = (channel(media_type::LIVESTREAM), settings());
        let mut i = input(&c, &s, None);
        i.extra_params = vec!["--scripts=mine.lua".to_string()];
        let plan = build_play_plan(i).unwrap();
        let args = plan.cli_args();
        assert!(has(&args, "--script=/cache/open-tv-player.lua"));
        for button in ["left", "mid", "right"] {
            let opt = format!(
                "--script-opts-append=osc-audio_track_mbtn_{button}_command=script-binding open_tv_player/select-audio"
            );
            assert!(has(&args, &opt), "missing {button} click");
        }
        for (wheel, binding) in [("down", "next-audio"), ("up", "previous-audio")] {
            let opt = format!(
                "--script-opts-append=osc-audio_track_wheel_{wheel}_command=script-binding open_tv_player/{binding}"
            );
            assert!(has(&args, &opt), "missing wheel {wheel}");
            assert!(PLAYER_SCRIPT.contains(&format!(r#"mp.add_key_binding(nil, "{binding}""#)));
        }
        for (button, binding) in [("sub_track", "select-subtitles"), ("menu", "menu")] {
            for click in ["left", "mid", "right"] {
                let opt = format!(
                    "--script-opts-append=osc-{button}_mbtn_{click}_command=script-binding open_tv_player/{binding}; script-message-to osc osc-hide"
                );
                assert!(has(&args, &opt), "missing {button} {click}");
            }
            assert!(PLAYER_SCRIPT.contains(&format!(r#"mp.add_key_binding(nil, "{binding}""#)));
        }
        assert!(has(
            &args,
            "--script-opts-append=osc-title_mbtn_left_command=script-binding open_tv_player/stream-details"
        ));
        for button in ["playlist_prev", "playlist_next"] {
            for click in ["mid", "right"] {
                let opt = format!(
                    "--script-opts-append=osc-{button}_mbtn_{click}_command=script-binding open_tv_player/select-playlist; script-message-to osc osc-hide"
                );
                assert!(has(&args, &opt), "missing {button} {click}");
            }
        }
        assert!(has(
            &args,
            "--script-opts-append=osc-playlist_next_mbtn_left_command=playlist-next"
        ));
        assert!(has(
            &args,
            "--script-opts-append=osc-playlist_prev_mbtn_left_command=playlist-prev"
        ));
        assert!(has(
            &args,
            "--script-opts-append=osc-volume_mbtn_right_command="
        ));
        assert!(has(
            &args,
            "--script-opts-append=osc-title_mbtn_mid_command="
        ));
        // no button command and nothing in the script may print an address
        for leak in [
            "${path}",
            "${filename}",
            "stream-open-filename",
            "${playlist}",
            "show-text",
        ] {
            assert!(!args.iter().any(|a| a.contains(leak)), "{leak} in args");
            assert!(!PLAYER_SCRIPT.contains(leak), "{leak} in script");
        }
        for property in [r#""path""#, r#""filename""#, "entry.filename"] {
            assert!(!PLAYER_SCRIPT.contains(property), "script reads {property}");
        }
        // weak bindings, so the user's input.conf still wins
        assert!(PLAYER_SCRIPT.contains(r#"mp.add_key_binding("MBTN_RIGHT", "picture-menu""#));
        assert!(PLAYER_SCRIPT.contains(r#"mp.add_key_binding("SHARP", "next-audio-key""#));
        assert!(!PLAYER_SCRIPT.contains("add_forced_key_binding(\"MBTN_RIGHT\""));
        // no on-screen button we manage leads to mpv's raw lists or stats pages
        assert!(
            !args
                .iter()
                .any(|a| a.contains("select/") || a.contains("stats/"))
        );
        // nothing may point the button at commands that can deselect audio
        assert!(
            !args
                .iter()
                .any(|a| a.contains("select-aid") || a.contains("cycle audio"))
        );
        // part of the process args, so the warm standby loads it as well
        assert!(has(
            &plan.process_args,
            "--script=/cache/open-tv-player.lua"
        ));
        assert_eq!(args.last().unwrap(), "--scripts=mine.lua");
        // the binding name must match the script name mpv derives from the file
        assert_eq!(
            PLAYER_SCRIPT_FILE
                .replace('-', "_")
                .trim_end_matches(".lua"),
            "open_tv_player"
        );
        assert!(PLAYER_SCRIPT.contains(r#"mp.add_key_binding(nil, "select-audio""#));
    }

    #[test]
    fn on_screen_buttons_are_left_alone_without_script_or_when_opted_out() {
        let audio = |args: &[String]| {
            args.iter()
                .any(|a| a.contains("_command=") || a.starts_with(ARG_SCRIPT))
        };
        let (c, mut s) = (channel(media_type::LIVESTREAM), settings());
        // the script could not be written: mpv's defaults, playback unaffected
        let mut i = input(&c, &s, None);
        i.player_script = None;
        let args = build_play_args(i).unwrap();
        assert!(!audio(&args));
        assert!(has(&args, "--script-opts-append=osc-layout=floating"));
        // the user has their own osc.conf
        let mut i = input(&c, &s, None);
        i.has_user_osc_conf = true;
        assert!(!audio(&build_play_args(i).unwrap()));
        // player UI switched off
        s.enable_player_ui = Some(false);
        assert!(!audio(&build_play_args(input(&c, &s, None)).unwrap()));
    }

    #[test]
    fn player_script_is_written_once_and_refreshed_when_outdated() {
        let dir = std::env::temp_dir().join(format!("otv-test-{}-audio", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = write_player_script_to(&dir).unwrap();
        assert!(path.ends_with(PLAYER_SCRIPT_FILE));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), PLAYER_SCRIPT);
        std::fs::write(&path, "old version").unwrap();
        write_player_script_to(&dir).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), PLAYER_SCRIPT);
        assert!(write_player_script_to(&dir.join("missing")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A film and a two-episode season in the test database, as `Channel`s
    /// the way the interface sends them to `play`.
    fn offline_catalog(tag: &str) -> (Source, Channel, Vec<Channel>) {
        use crate::sql::test_sql::{test_channel, test_source};
        let source_id = test_source(&format!("offline-{tag}"));
        let conn = sql::get_conn().unwrap();
        conn.execute("DELETE FROM downloads", []).unwrap();
        conn.execute("DELETE FROM channels WHERE source_id = ?1", [source_id])
            .unwrap();
        conn.execute(
            "INSERT OR IGNORE INTO seasons (name, season_number, series_id, source_id) VALUES ('S1', 1, 900, ?1)",
            [source_id],
        )
        .unwrap();
        let season_id: i64 = conn
            .query_row(
                "SELECT id FROM seasons WHERE series_id = 900 AND source_id = ?1",
                [source_id],
                |row| row.get(0),
            )
            .unwrap();
        let mut film = test_channel(
            "Offline Film",
            "http://provider.invalid/movie/user/pass/501.mkv",
            source_id,
            media_type::MOVIE,
        );
        film.stream_id = Some(501);
        let mut episodes = Vec::new();
        for number in 1..=2 {
            let mut episode = test_channel(
                &format!("Offline Episode {number}"),
                &format!("http://provider.invalid/series/user/pass/60{number}.mkv"),
                source_id,
                media_type::MOVIE,
            );
            episode.stream_id = Some(600 + number as u64);
            episode.series_id = Some(900);
            episode.season_id = Some(season_id);
            episode.episode_num = Some(number);
            episodes.push(episode);
        }
        drop(conn);
        sql::do_tx(|tx| {
            sql::insert_channel(tx, film.clone())?;
            for episode in &episodes {
                sql::insert_channel(tx, episode.clone())?;
            }
            Ok(())
        })
        .unwrap();
        let conn = sql::get_conn().unwrap();
        let id_of = |channel: &Channel| -> i64 {
            conn.query_row(
                "SELECT id FROM channels WHERE source_id = ?1 AND stream_id = ?2",
                rusqlite::params![source_id, channel.stream_id],
                |row| row.get(0),
            )
            .unwrap()
        };
        film.id = Some(id_of(&film));
        for episode in &mut episodes {
            episode.id = Some(id_of(episode));
            // as the interface holds them: `search` leaves series_id out
            episode.series_id = None;
        }
        let mut source = sql::get_source_from_id(source_id).unwrap();
        source.source_type = source_type::M3U;
        source.stream_user_agent = Some("Provider UA".to_string());
        (source, film, episodes)
    }

    /// Marks `channel` as downloaded, with a real file, and returns the path.
    fn download_to_disk(channel: &Channel, dir: &Path) -> (i64, String) {
        std::fs::create_dir_all(dir).unwrap();
        let conn = sql::get_conn().unwrap();
        let path = dir
            .join(format!("{}.mkv", channel.stream_id.unwrap()))
            .to_string_lossy()
            .to_string();
        let download =
            crate::downloads::enqueue(&conn, channel.id.unwrap(), Some(path.clone()), dir, 1)
                .unwrap();
        std::fs::write(&path, b"video").unwrap();
        crate::downloads::mark_done(&conn, download.id, 5, 2).unwrap();
        (download.id, path)
    }

    fn opt<'a>(plan: &'a PlayPlan, name: &str) -> Option<&'a str> {
        plan.file_opt(name)
    }

    #[test]
    fn a_downloaded_film_is_played_from_its_file_without_the_provider() {
        let _guard = crate::sql::test_sql::db_test();
        let (source, film, _) = offline_catalog("film");
        let source = Some(source);
        let dir = std::env::temp_dir().join(format!("otv-offline-{}-film", std::process::id()));

        // not downloaded: streamed, with the provider's user agent
        let streamed = get_play_plan(&film, false, None, &source, None).unwrap();
        assert_eq!(streamed.urls, [film.url.clone().unwrap()]);
        assert!(!streamed.offline);
        assert_eq!(opt(&streamed, OPT_USER_AGENT), Some("Provider UA"));
        assert!(
            !has(&streamed.process_args, ARG_NO_YTDL),
            "an M3U source may need yt-dlp"
        );

        let (download_id, path) = download_to_disk(&film, &dir);
        let local = get_play_plan(&film, false, None, &source, None).unwrap();
        assert_eq!(local.urls, std::slice::from_ref(&path));
        assert!(local.offline, "no stream slot is needed");
        assert_eq!(opt(&local, OPT_USER_AGENT), None);
        assert_eq!(opt(&local, OPT_HTTP_HEADERS), None);
        assert!(has(&local.process_args, ARG_NO_YTDL));
        // title, resume and the rest stay as for a stream
        assert_eq!(opt(&local, OPT_TITLE), Some("Offline Film"));
        assert_eq!(opt(&local, OPT_FORCE_MEDIA_TITLE), Some("Offline Film"));
        assert_eq!(opt(&local, OPT_SAVE_POSITION_ON_QUIT), Some("yes"));
        assert_eq!(opt(&local, OPT_STREAM_LAVF_O), None);
        let args = local.cli_args();
        assert_eq!(args[0], path);
        assert!(
            !args
                .iter()
                .any(|arg| arg.contains("provider.invalid") || arg.contains("Provider UA"))
        );

        // recording always uses the stream
        let recording =
            get_play_plan(&film, true, Some("/tmp/rec.mp4".to_string()), &source, None).unwrap();
        assert_eq!(recording.urls, [film.url.clone().unwrap()]);
        assert!(!recording.offline);

        // the file disappears: the play falls back to the stream and the row says so
        std::fs::remove_file(&path).unwrap();
        let fallback = get_play_plan(&film, false, None, &source, None).unwrap();
        assert_eq!(fallback.urls, [film.url.clone().unwrap()]);
        assert!(!fallback.offline);
        assert_eq!(opt(&fallback, OPT_USER_AGENT), Some("Provider UA"));
        let conn = sql::get_conn().unwrap();
        let row = crate::downloads::get(&conn, download_id).unwrap();
        assert_eq!(row.state, crate::downloads::MISSING);
        conn.execute("DELETE FROM downloads", []).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_episode_queue_uses_local_files_where_it_has_them() {
        let _guard = crate::sql::test_sql::db_test();
        let (source, _, episodes) = offline_catalog("episodes");
        let source = Some(source);
        let dir = std::env::temp_dir().join(format!("otv-offline-{}-eps", std::process::id()));
        let second_url = episodes[1].url.clone().unwrap();

        // first episode downloaded, second streamed: a connection is needed
        let (_, first) = download_to_disk(&episodes[0], &dir);
        let mixed = get_play_plan(&episodes[0], false, None, &source, None).unwrap();
        assert_eq!(mixed.urls, [first.clone(), second_url.clone()]);
        assert!(!mixed.offline);
        assert_eq!(opt(&mixed, OPT_USER_AGENT), Some("Provider UA"));
        assert_eq!(opt(&mixed, OPT_RESUME_PLAYBACK), Some("no"));

        // both downloaded: fully offline
        let (_, second) = download_to_disk(&episodes[1], &dir);
        let local = get_play_plan(&episodes[0], false, None, &source, None).unwrap();
        assert_eq!(local.urls, [first, second.clone()]);
        assert!(local.offline);
        assert_eq!(opt(&local, OPT_USER_AGENT), None);
        // starting at the last episode
        let last = get_play_plan(&episodes[1], false, None, &source, None).unwrap();
        assert_eq!(last.urls, [second]);
        assert!(last.offline);
        sql::get_conn()
            .unwrap()
            .execute("DELETE FROM downloads", [])
            .unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_download_is_played_from_the_library_without_a_channel_row() {
        let _guard = crate::sql::test_sql::db_test();
        let (_, _, episodes) = offline_catalog("library");
        let dir = std::env::temp_dir().join(format!("otv-offline-{}-lib", std::process::id()));
        let (download_id, path) = download_to_disk(&episodes[0], &dir);
        let conn = sql::get_conn().unwrap();
        // a refresh deleted the episode rows; the download is all that is left
        conn.execute("DELETE FROM channels WHERE series_id = 900", [])
            .unwrap();
        conn.execute("UPDATE downloads SET channel_id = NULL", [])
            .unwrap();
        let download = crate::downloads::get(&conn, download_id).unwrap();
        let plan = download_play_plan(&download).unwrap();
        assert_eq!(plan.urls, [path]);
        assert!(plan.offline);
        assert_eq!(opt(&plan, OPT_TITLE), Some("Offline Episode 1"));
        assert_eq!(opt(&plan, OPT_SAVE_POSITION_ON_QUIT), Some("yes"));
        assert_eq!(opt(&plan, OPT_USER_AGENT), None);
        assert!(has(&plan.process_args, ARG_NO_YTDL));
        assert_eq!(download_play_key(&download), format!("-{download_id}"));
        conn.execute("DELETE FROM downloads", []).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stopping_a_local_play_needs_no_stream_slot() {
        use tauri::Manager;
        let app = tauri::test::mock_builder()
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .unwrap();
        app.manage(Mutex::new(AppState::default()));
        let state = || app.state::<Mutex<AppState>>();
        use tauri::async_runtime::block_on as block;
        let local = CancellationToken::new();
        let streaming = CancellationToken::new();
        {
            let state = state();
            let mut guard = block(state.lock());
            guard.local_plays.insert("7".to_string(), local.clone());
            guard
                .play_stop
                .entry(3)
                .or_default()
                .insert("8".to_string(), streaming.clone());
        }
        block(cancel_play(3, "7".to_string(), state())).unwrap();
        assert!(local.is_cancelled() && !streaming.is_cancelled());
        block(cancel_play(3, "8".to_string(), state())).unwrap();
        assert!(streaming.is_cancelled());
        // nothing left under either key
        assert!(block(cancel_play(3, "7".to_string(), state())).is_err());
        assert!(block(cancel_play(99, "8".to_string(), state())).is_err());
    }
}
