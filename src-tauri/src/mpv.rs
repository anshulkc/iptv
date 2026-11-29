use crate::settings::get_default_record_path;
use crate::types::{AppState, ChannelHttpHeaders, Settings, Source};
use crate::utils::{find_macos_bin, get_bin};
use crate::{log, sql};
use crate::{media_type, settings::get_settings, source_type, types::Channel};
use anyhow::{Context, Result};
use chrono::Local;

use std::sync::LazyLock;
use directories::UserDirs;
use std::{
    env::consts::OS,
    path::{Path, PathBuf},
    process::Stdio,
};
use tauri::State;
use tokio::sync::Mutex;
use std::time::Duration;
use tokio::{
    io::{AsyncBufReadExt, BufReader},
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
    if let Some(source) = source.as_ref() {
        _ = crate::utils::handle_max_streams(source, &state)
            .await
            .map_err(|e| log::log(format!("{:?}", e)));
    }

    let mut cmd = Command::new(MPV_PATH.clone())
        .args(args)
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let token = CancellationToken::new();
    let channel_id = channel.id.context("no channel id")?;
    if let Some(source_id) = source.as_ref().and_then(|s| s.id) {
        _ = crate::utils::insert_play_token(
            source_id,
            channel_id.to_string(),
            token.clone(),
            &state,
        )
        .await
        .map_err(|e| log::log(format!("{:?}", e)));
    }
    let result: Result<()> = tokio::select! {
        status = cmd.wait() => {
            let status = status?;
            if status.success() {
                Ok(())
            } else {
                let stdout = cmd.stdout.take();
                if stdout.is_none() {
                     Ok(())
                } else {
                    let stdout = stdout.context("no stdout")?;
                    let mut error: String = String::new();
                    let mut lines = BufReader::new(stdout).lines();
                    let mut first = true;
                    while let Some(line) = lines.next_line().await? {
                        error += &line;
                        if !first {
                            error += "\n";
                        } else {
                            first = false;
                        }
                    }
                    if error != "" {
                        Err(anyhow::anyhow!(error))
                    } else {
                        Err(anyhow::anyhow!("Mpv encountered an unknown error"))
                    }
                }
            }
        },
        _ = token.cancelled() => {
            stop_gracefully(&mut cmd).await;
            Ok(())
        }
    };

    if let Some(source_id) = source.as_ref().and_then(|s| s.id) {
        _ = crate::utils::remove_from_play_stop(state, &source_id, &channel_id.to_string())
            .await
            .map_err(|e| log::log(format!("{:?}", e)));
    }
    result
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
}
