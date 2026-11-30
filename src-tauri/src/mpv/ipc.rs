//! Minimal client for mpv's JSON IPC (`--input-ipc-server`), plus the pure
//! translation from "what to play" into the commands that make a running mpv
//! play it.

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, ReadHalf, WriteHalf};

#[cfg(unix)]
type IpcStream = tokio::net::UnixStream;
#[cfg(windows)]
type IpcStream = tokio::net::windows::named_pipe::NamedPipeClient;

/// sockaddr_un holds 104 bytes on macOS and 108 on Linux, terminator included.
const MAX_SOCKET_PATH: usize = 100;
const COMMAND_TIMEOUT: Duration = Duration::from_secs(2);
const CONNECT_RETRY: Duration = Duration::from_millis(10);

/// Where mpv should listen: a named pipe on Windows, otherwise a socket file
/// in `dir`. None when the socket path would not fit in a socket address.
pub fn endpoint(dir: &Path, name: &str) -> Option<String> {
    if cfg!(windows) {
        return Some(format!(r"\\.\pipe\{name}"));
    }
    let path = dir.join(format!("{name}.sock"));
    let path = path.to_str()?;
    (path.len() <= MAX_SOCKET_PATH).then(|| path.to_string())
}

/// Removes the socket file mpv leaves behind. Named pipes vanish on their own.
pub fn remove_endpoint(endpoint: &str) {
    if cfg!(unix) {
        let _ = std::fs::remove_file(endpoint);
    }
}

pub struct IpcClient {
    reader: BufReader<ReadHalf<IpcStream>>,
    writer: WriteHalf<IpcStream>,
    next_request_id: u64,
}

impl IpcClient {
    /// Connects to mpv's IPC endpoint, retrying until mpv has created it or
    /// `deadline` has passed.
    pub async fn connect(endpoint: &str, deadline: Duration) -> Result<Self> {
        let connecting = async {
            loop {
                if let Ok(stream) = open(endpoint).await {
                    return stream;
                }
                tokio::time::sleep(CONNECT_RETRY).await;
            }
        };
        let stream = tokio::time::timeout(deadline, connecting)
            .await
            .map_err(|_| anyhow!("mpv did not open its IPC endpoint in time"))?;
        let (reader, writer) = tokio::io::split(stream);
        Ok(IpcClient {
            reader: BufReader::new(reader),
            writer,
            next_request_id: 1,
        })
    }

    /// Sends one command (a JSON array, as in mpv's `command` key) and returns
    /// the `data` of its reply. Events arriving in between are skipped.
    pub async fn command(&mut self, command: Value) -> Result<Value> {
        tokio::time::timeout(COMMAND_TIMEOUT, self.exchange(command))
            .await
            .map_err(|_| anyhow!("mpv did not answer in time"))?
    }

    async fn exchange(&mut self, command: Value) -> Result<Value> {
        let request_id = self.next_request_id;
        self.next_request_id += 1;
        let name = command
            .get(0)
            .and_then(Value::as_str)
            .unwrap_or("?")
            .to_string();
        let mut line = encode_request(&command, request_id);
        line.push('\n');
        self.writer.write_all(line.as_bytes()).await?;
        self.writer.flush().await?;
        let mut reply = String::new();
        loop {
            reply.clear();
            if self.reader.read_line(&mut reply).await? == 0 {
                bail!("mpv closed the IPC connection");
            }
            if let Some(result) = decode_reply(&reply, request_id) {
                return result.with_context(|| format!("mpv rejected `{name}`"));
            }
        }
    }
}

#[cfg(unix)]
async fn open(endpoint: &str) -> std::io::Result<IpcStream> {
    IpcStream::connect(endpoint).await
}

#[cfg(windows)]
async fn open(endpoint: &str) -> std::io::Result<IpcStream> {
    tokio::net::windows::named_pipe::ClientOptions::new().open(endpoint)
}

fn encode_request(command: &Value, request_id: u64) -> String {
    json!({ "command": command, "request_id": request_id }).to_string()
}

/// None when `line` is an event or the reply to another request.
fn decode_reply(line: &str, request_id: u64) -> Option<Result<Value>> {
    let reply: Value = serde_json::from_str(line.trim()).ok()?;
    if reply.get("request_id").and_then(Value::as_u64) != Some(request_id) {
        return None;
    }
    Some(match reply.get("error").and_then(Value::as_str) {
        Some("success") => Ok(reply.get("data").cloned().unwrap_or(Value::Null)),
        Some(error) => Err(anyhow!("{error}")),
        None => Err(anyhow!("malformed reply")),
    })
}

/// What the user's own mpv parameters say about an option.
#[derive(Debug, Clone, PartialEq)]
pub enum UserOption {
    /// `--name=value`, `--name` or `--no-name`.
    Value(String),
    /// Changed in a way that has no single value (`--name-append=...`); the
    /// option is left exactly as mpv started with it.
    Touched,
}

const LIST_SUFFIXES: [&str; 8] = [
    "-append", "-add", "-pre", "-set", "-clr", "-remove", "-del", "-toggle",
];

/// Indexes the user's mpv parameters by option name, so per-channel options
/// never override something the user set on purpose.
pub fn user_options(user_args: &[String]) -> HashMap<String, UserOption> {
    let mut options = HashMap::new();
    for arg in user_args {
        let Some(arg) = arg.strip_prefix("--") else {
            continue;
        };
        let (name, value) = match arg.split_once('=') {
            Some((name, value)) => (name, Some(value)),
            None => (arg, None),
        };
        if let Some(base) = LIST_SUFFIXES.iter().find_map(|s| name.strip_suffix(s)) {
            options.insert(base.to_string(), UserOption::Touched);
        } else if let (Some(name), None) = (name.strip_prefix("no-"), value) {
            options.insert(name.to_string(), UserOption::Value("no".to_string()));
        } else {
            let value = value.unwrap_or("yes").to_string();
            options.insert(name.to_string(), UserOption::Value(value));
        }
    }
    options
}

/// One channel's worth of settings for `load_commands`.
pub struct Load<'a> {
    pub urls: &'a [String],
    /// Per-channel options this channel wants, as (name, value).
    pub file_opts: &'a [(&'static str, String)],
    /// Every option any channel may set. Those this one does not set are put
    /// back to `baseline`, so nothing carries over from the previous channel.
    pub all_file_options: &'a [&'static str],
    /// `key=value` script-opts this channel wants.
    pub script_opts: &'a [&'static str],
    /// `key=default` script-opts to put back if a previous channel changed them.
    pub script_opts_reset: &'a [&'static str],
    /// Option values of the idle player before anything was loaded into it.
    pub baseline: &'a HashMap<String, String>,
    pub baseline_script_opts: &'a HashMap<String, String>,
    pub user: &'a HashMap<String, UserOption>,
}

/// The commands that make an already running mpv play `load`: every
/// per-channel option is set explicitly (to this channel's value, the user's,
/// or the baseline), then the first URL replaces the playlist and the rest are
/// queued.
pub fn load_commands(load: &Load) -> Vec<Value> {
    let mut commands = Vec::new();
    for name in load.all_file_options {
        let wanted = load
            .file_opts
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v);
        let value = match load.user.get(*name) {
            Some(UserOption::Touched) => continue,
            Some(UserOption::Value(value)) => Some(value),
            None => wanted.or_else(|| load.baseline.get(*name)),
        };
        if let Some(value) = value {
            commands.push(json!(["set", name, value]));
        }
    }
    if !load.user.contains_key("script-opts") {
        for opt in load.script_opts {
            commands.push(json!(["change-list", "script-opts", "append", opt]));
        }
        for reset in load.script_opts_reset {
            let (key, default) = reset.split_once('=').unwrap_or((reset, ""));
            let value = load
                .baseline_script_opts
                .get(key)
                .map(String::as_str)
                .unwrap_or(default);
            commands.push(json!([
                "change-list",
                "script-opts",
                "append",
                format!("{key}={value}")
            ]));
        }
    }
    for (index, url) in load.urls.iter().enumerate() {
        let mode = if index == 0 { "replace" } else { "append" };
        commands.push(json!(["loadfile", url, mode]));
    }
    commands
}

#[cfg(test)]
mod test_ipc {
    use super::*;

    const ALL: [&str; 4] = ["title", "user-agent", "stream-record", "loop-playlist"];

    fn baseline() -> HashMap<String, String> {
        HashMap::from([
            ("title".to_string(), "mpv".to_string()),
            ("user-agent".to_string(), "libmpv".to_string()),
            ("stream-record".to_string(), "".to_string()),
            ("loop-playlist".to_string(), "no".to_string()),
        ])
    }

    fn commands(
        file_opts: &[(&'static str, String)],
        user_args: &[&str],
        script_opts: &[&'static str],
        script_opts_reset: &[&'static str],
        urls: &[&str],
    ) -> Vec<String> {
        let user_args: Vec<String> = user_args.iter().map(|a| a.to_string()).collect();
        let urls: Vec<String> = urls.iter().map(|a| a.to_string()).collect();
        let baseline_script_opts =
            HashMap::from([("osc-layout".to_string(), "floating".to_string())]);
        load_commands(&Load {
            urls: &urls,
            file_opts,
            all_file_options: &ALL,
            script_opts,
            script_opts_reset,
            baseline: &baseline(),
            baseline_script_opts: &baseline_script_opts,
            user: &user_options(&user_args),
        })
        .iter()
        .map(|c| c.to_string())
        .collect()
    }

    #[test]
    fn every_channel_option_is_set_or_reset_before_loading() {
        let opts = [
            ("title", "News".to_string()),
            ("loop-playlist", "inf".to_string()),
        ];
        let got = commands(&opts, &[], &[], &[], &["http://a/1.ts"]);
        assert_eq!(
            got,
            [
                r#"["set","title","News"]"#,
                // not wanted by this channel: back to what mpv started with,
                // so the previous channel's agent or recording never leaks
                r#"["set","user-agent","libmpv"]"#,
                r#"["set","stream-record",""]"#,
                r#"["set","loop-playlist","inf"]"#,
                r#"["loadfile","http://a/1.ts","replace"]"#,
            ]
        );
    }

    #[test]
    fn user_parameters_win_over_channel_options() {
        let opts = [
            ("title", "News".to_string()),
            ("user-agent", "Chan UA".to_string()),
        ];
        let user = [
            "--title=Mine",
            "--no-loop-playlist",
            "--user-agent-append=x",
            "-v",
            "file",
        ];
        let got = commands(&opts, &user, &[], &[], &["u"]);
        assert_eq!(
            got,
            [
                r#"["set","title","Mine"]"#,
                // user-agent was "touched": left exactly as mpv started with it
                r#"["set","stream-record",""]"#,
                r#"["set","loop-playlist","no"]"#,
                r#"["loadfile","u","replace"]"#,
            ]
        );
    }

    #[test]
    fn episodes_are_appended_after_the_first_url() {
        let got = commands(
            &[],
            &[
                "--title=t",
                "--user-agent=u",
                "--stream-record=r",
                "--loop-playlist",
            ],
            &[],
            &[],
            &["e1", "e2", "e3"],
        );
        assert_eq!(
            &got[4..],
            [
                r#"["loadfile","e1","replace"]"#,
                r#"["loadfile","e2","append"]"#,
                r#"["loadfile","e3","append"]"#,
            ]
        );
        assert_eq!(got[3], r#"["set","loop-playlist","yes"]"#);
    }

    #[test]
    fn script_opts_are_appended_and_reset_from_the_baseline() {
        let live = commands(&[], &[], &["osc-seekrangestyle=none"], &[], &["u"]);
        assert!(live.contains(
            &r#"["change-list","script-opts","append","osc-seekrangestyle=none"]"#.to_string()
        ));
        let vod = commands(
            &[],
            &[],
            &[],
            &["osc-seekrangestyle=inverted", "osc-layout=bottombar"],
            &["u"],
        );
        assert!(vod.contains(
            &r#"["change-list","script-opts","append","osc-seekrangestyle=inverted"]"#.to_string()
        ));
        // the value mpv started with beats the built-in default
        assert!(vod.contains(
            &r#"["change-list","script-opts","append","osc-layout=floating"]"#.to_string()
        ));
        // a user who manages script-opts themselves is left alone
        let user = commands(
            &[],
            &["--script-opts=osc-layout=box"],
            &["osc-seekrangestyle=none"],
            &["osc-seekrangestyle=inverted"],
            &["u"],
        );
        assert!(!user.iter().any(|c| c.contains("change-list")));
    }

    #[test]
    fn user_options_understands_all_spellings() {
        let args: Vec<String> = [
            "--a=1",
            "--b",
            "--no-c",
            "--d-append=x=y",
            "--e=k=v",
            "plain",
            "-s",
        ]
        .iter()
        .map(|a| a.to_string())
        .collect();
        let got = user_options(&args);
        assert_eq!(got.get("a"), Some(&UserOption::Value("1".to_string())));
        assert_eq!(got.get("b"), Some(&UserOption::Value("yes".to_string())));
        assert_eq!(got.get("c"), Some(&UserOption::Value("no".to_string())));
        assert_eq!(got.get("d"), Some(&UserOption::Touched));
        assert_eq!(got.get("e"), Some(&UserOption::Value("k=v".to_string())));
        assert_eq!(got.len(), 5);
    }

    #[test]
    fn replies_are_matched_by_request_id() {
        assert_eq!(
            encode_request(&json!(["set", "title", "a\"b"]), 7),
            r#"{"command":["set","title","a\"b"],"request_id":7}"#
        );
        assert!(decode_reply(r#"{"event":"idle"}"#, 7).is_none());
        assert!(decode_reply(r#"{"request_id":6,"error":"success"}"#, 7).is_none());
        assert!(decode_reply("not json", 7).is_none());
        let ok = decode_reply(r#"{"data":"x","request_id":7,"error":"success"}"#, 7);
        assert_eq!(ok.unwrap().unwrap(), json!("x"));
        let no_data = decode_reply(r#"{"request_id":7,"error":"success"}"#, 7);
        assert_eq!(no_data.unwrap().unwrap(), Value::Null);
        let failed = decode_reply(r#"{"request_id":7,"error":"property not found"}"#, 7);
        assert_eq!(
            failed.unwrap().unwrap_err().to_string(),
            "property not found"
        );
    }

    #[cfg(unix)]
    #[test]
    fn socket_paths_that_do_not_fit_are_refused() {
        let short = endpoint(Path::new("/tmp"), "otv-1-2").unwrap();
        assert_eq!(short, "/tmp/otv-1-2.sock");
        let long = "/".to_string() + &"x".repeat(MAX_SOCKET_PATH);
        assert!(endpoint(Path::new(&long), "otv-1-2").is_none());
    }
}
