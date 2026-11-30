//! The download queue: one transfer at a time, resumable, and polite to
//! playback.
//!
//! A single worker task takes the oldest runnable download, transfers it to
//! `<path>.part` and renames it when complete. A partial file is continued
//! with a `Range` request whenever the server allows it.
//!
//! Playback always wins on a source that has no connection to spare. The
//! transfer holds a stream slot in the same bookkeeping players use
//! (`AppState::play_stop`), under a key starting with
//! [`DOWNLOAD_SLOT_PREFIX`](crate::utils::DOWNLOAD_SLOT_PREFIX). A download
//! only ever takes a free slot, and a play that needs one evicts the download
//! before any player. An evicted download becomes `paused` / `watching` and
//! is picked up again when the player exits.

use super::{
    DOWNLOADING, Download, FAILED, PAUSED, QUEUED, REASON_USER, REASON_WATCHING, current_address,
    free_bytes,
};
use crate::{
    log::log,
    sql,
    types::{AppState, ChannelHttpHeaders, Source},
    utils::{self, DOWNLOAD_SLOT_PREFIX},
};
use anyhow::{Context, Result, bail};
use reqwest::{
    Client, Response, StatusCode,
    header::{CONTENT_RANGE, HeaderMap, HeaderValue, RANGE},
};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, Runtime, State};
use tokio::io::AsyncWriteExt;
use tokio::sync::{Mutex, Notify};
use tokio_util::sync::CancellationToken;

/// Event sent to the interface with the changed [`Download`] as payload.
pub const CHANGED_EVENT: &str = "downloads-changed";
/// Progress is stored and reported at most this often.
const PROGRESS_INTERVAL: Duration = Duration::from_millis(500);
/// Waits between attempts after a network error. A transfer that made
/// progress starts this list from the top again.
const RETRY_DELAYS: [Duration; 5] = [
    Duration::from_secs(2),
    Duration::from_secs(5),
    Duration::from_secs(15),
    Duration::from_secs(30),
    Duration::from_secs(60),
];
/// How long a command waits for the running transfer to let go of its file.
const STOP_TIMEOUT: Duration = Duration::from_secs(10);
const DEFAULT_USER_AGENT: &str = "Fred TV";

/// Event sent when a download was removed from the library, with
/// `{ "id": <download id> }` as payload.
pub const REMOVED_EVENT: &str = "downloads-removed";

/// What the interface is told.
enum Notice<'a> {
    Changed(&'a Download),
    Removed(i64),
}

type Emit = Box<dyn Fn(Notice) + Send + Sync>;

/// Why the running transfer was told to stop. Without a reason it was evicted
/// from its stream slot by a playback.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Stop {
    Pause,
    Cancel,
}

struct Active {
    id: i64,
    source_id: i64,
    token: CancellationToken,
    stop: Option<Stop>,
    /// Cancelled once the transfer has released its file and its slot.
    finished: CancellationToken,
}

/// Shared state of the queue. Lives in [`AppState`].
pub struct Engine {
    wake: Notify,
    active: StdMutex<Option<Active>>,
    emit: StdMutex<Option<Emit>>,
    started: AtomicBool,
    /// Cancelled when the worker should end.
    shut_down: CancellationToken,
    retry_delays: Vec<Duration>,
}

impl Default for Engine {
    fn default() -> Self {
        Engine::with_retry_delays(RETRY_DELAYS.to_vec())
    }
}

impl std::fmt::Debug for Engine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("downloads::Engine")
            .field("started", &self.started.load(Ordering::Relaxed))
            .finish_non_exhaustive()
    }
}

impl Engine {
    pub fn with_retry_delays(retry_delays: Vec<Duration>) -> Self {
        Engine {
            wake: Notify::new(),
            active: StdMutex::new(None),
            emit: StdMutex::new(None),
            started: AtomicBool::new(false),
            shut_down: CancellationToken::new(),
            retry_delays,
        }
    }

    /// Tells the worker that something may have become runnable: a download
    /// was queued or a stream slot was freed.
    pub fn wake(&self) {
        self.wake.notify_one();
    }

    /// Ends the worker after the transfer it is busy with, if any, has been
    /// stopped. The download stays resumable.
    pub fn shut_down(&self) {
        self.shut_down.cancel();
        self.stop_active(None, None, Stop::Pause);
    }

    /// Sends the changed download to the interface.
    pub(crate) fn changed(&self, download: &Download) {
        if let Ok(emit) = self.emit.lock()
            && let Some(emit) = emit.as_ref()
        {
            emit(Notice::Changed(download));
        }
    }

    /// Tells the interface that download `id` is no longer in the library.
    pub(crate) fn removed(&self, id: i64) {
        if let Ok(emit) = self.emit.lock()
            && let Some(emit) = emit.as_ref()
        {
            emit(Notice::Removed(id));
        }
    }

    fn active_id(&self) -> Option<i64> {
        self.active.lock().ok()?.as_ref().map(|active| active.id)
    }

    /// Asks the running transfer to stop if it is `id` (or, with `source_id`,
    /// any transfer of that source), and returns a token that is cancelled
    /// when it has.
    fn stop_active(
        &self,
        id: Option<i64>,
        source_id: Option<i64>,
        stop: Stop,
    ) -> Option<CancellationToken> {
        let mut active = self.active.lock().ok()?;
        let active = active.as_mut()?;
        if id.is_some_and(|id| id != active.id)
            || source_id.is_some_and(|source_id| source_id != active.source_id)
        {
            return None;
        }
        // A cancel is never downgraded to a pause.
        if active.stop != Some(Stop::Cancel) {
            active.stop = Some(stop);
        }
        active.token.cancel();
        Some(active.finished.clone())
    }
}

async fn wait_stopped(finished: Option<CancellationToken>) {
    if let Some(finished) = finished {
        let _ = tokio::time::timeout(STOP_TIMEOUT, finished.cancelled()).await;
    }
}

/// The engine of this app.
pub async fn engine(state: &State<'_, Mutex<AppState>>) -> Arc<Engine> {
    state.lock().await.downloads.clone()
}

fn slot_key(id: i64) -> String {
    format!("{DOWNLOAD_SLOT_PREFIX}{id}")
}

/// Starts the queue: connects it to the interface, puts back what a previous
/// run left unfinished and spawns the worker. Does nothing the second time.
pub fn start<R: Runtime>(app: AppHandle<R>) {
    let Some(state) = app.try_state::<Mutex<AppState>>() else {
        return;
    };
    // Nothing else can hold the lock this early.
    let Ok(engine) = state.try_lock().map(|state| state.downloads.clone()) else {
        log("downloads: the queue could not be started".to_string());
        return;
    };
    if engine.started.swap(true, Ordering::SeqCst) {
        return;
    }
    let emitter = app.clone();
    if let Ok(mut emit) = engine.emit.lock() {
        *emit = Some(Box::new(move |notice| {
            let _ = match notice {
                Notice::Changed(download) => emitter.emit(CHANGED_EVENT, download),
                Notice::Removed(id) => emitter.emit(REMOVED_EVENT, serde_json::json!({ "id": id })),
            };
        }));
    }
    match sql::get_conn().and_then(|conn| super::requeue_interrupted(&conn)) {
        Ok(_) => {}
        Err(e) => log(format!("downloads: could not restore the queue: {e:#}")),
    }
    tauri::async_runtime::spawn(worker(app, engine));
}

async fn worker<R: Runtime>(app: AppHandle<R>, engine: Arc<Engine>) {
    while !engine.shut_down.is_cancelled() {
        let state = app.state::<Mutex<AppState>>();
        match next_transfer(&state, &engine).await {
            Ok(Some((download, source, token))) => {
                run(&state, &engine, download, &source, token).await;
            }
            Ok(None) => {
                tokio::select! {
                    _ = engine.wake.notified() => {}
                    _ = engine.shut_down.cancelled() => {}
                }
            }
            Err(e) => {
                log(format!("downloads: {e:#}"));
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
        }
    }
}

/// Picks the oldest download that can run right now and takes a stream slot
/// for it. Downloads whose source has no free slot are marked as waiting for
/// the playback to end.
async fn next_transfer(
    state: &State<'_, Mutex<AppState>>,
    engine: &Arc<Engine>,
) -> Result<Option<(Download, Source, CancellationToken)>> {
    let candidates = super::runnable(&*sql::get_conn()?)?;
    for download in candidates {
        let source = match sql::get_source_from_id(download.source_id) {
            Ok(source) => source,
            Err(_) => {
                fail(
                    engine,
                    download.id,
                    "The source of this download was removed",
                );
                continue;
            }
        };
        let token = CancellationToken::new();
        // Registered before the slot is taken: a play that evicts the slot
        // must always find something to cancel.
        if let Ok(mut active) = engine.active.lock() {
            *active = Some(Active {
                id: download.id,
                source_id: download.source_id,
                token: token.clone(),
                stop: None,
                finished: CancellationToken::new(),
            });
        }
        let reserved =
            utils::reserve_free_slot(&source, slot_key(download.id), token.clone(), state).await;
        if reserved.unwrap_or(false) {
            let conn = sql::get_conn()?;
            let download = super::set_state(&conn, download.id, DOWNLOADING, None, None)?;
            engine.changed(&download);
            return Ok(Some((download, source, token)));
        }
        // Whoever asked this candidate to stop meanwhile must not wait for it.
        if let Ok(mut active) = engine.active.lock()
            && let Some(active) = active.take()
        {
            active.finished.cancel();
        }
        if download.state == QUEUED {
            let conn = sql::get_conn()?;
            let waiting =
                super::set_state(&conn, download.id, PAUSED, Some(REASON_WATCHING), None)?;
            engine.changed(&waiting);
        }
    }
    Ok(None)
}

fn fail(engine: &Engine, id: i64, error: &str) {
    let failed =
        sql::get_conn().and_then(|conn| super::set_state(&conn, id, FAILED, None, Some(error)));
    match failed {
        Ok(download) => engine.changed(&download),
        Err(e) => log(format!("downloads: {e:#}")),
    }
}

/// How one transfer ended.
#[derive(Debug, PartialEq)]
enum Outcome {
    Done(u64),
    Failed(String),
    Stopped,
}

/// Why one attempt did not complete.
#[derive(Debug, PartialEq)]
enum Interrupted {
    /// The token was cancelled.
    Stopped,
    /// Worth another attempt: the network or the server hiccuped.
    Retry(String),
    /// Trying again cannot help.
    Fatal(String),
}

/// Runs one download to its end, whatever that is, then records the result
/// and gives the stream slot back.
async fn run(
    state: &State<'_, Mutex<AppState>>,
    engine: &Arc<Engine>,
    download: Download,
    source: &Source,
    token: CancellationToken,
) {
    let key = slot_key(download.id);
    let outcome = {
        // Lets a play that evicted this download wait until its connection
        // is really closed before it opens its own.
        let _connection = crate::mpv::ExitSignal::register(download.source_id, key.clone());
        attempts(engine, &download, source, &token).await
    };
    utils::release_slot(state, download.source_id, &key).await;
    let (stop, finished) = match engine.active.lock() {
        Ok(mut active) => match active.take() {
            Some(active) => (active.stop, Some(active.finished)),
            None => (None, None),
        },
        Err(_) => (None, None),
    };
    if let Err(e) = record(engine, &download, outcome, stop) {
        log(format!("downloads: {e:#}"));
    }
    if let Some(finished) = finished {
        finished.cancel();
    }
}

fn record(
    engine: &Engine,
    download: &Download,
    outcome: Outcome,
    stop: Option<Stop>,
) -> Result<()> {
    let conn = sql::get_conn()?;
    let id = download.id;
    let changed = match (outcome, stop) {
        (Outcome::Done(bytes), _) => super::mark_done(&conn, id, bytes, super::now())?,
        (_, Some(Stop::Cancel)) => {
            let _ = std::fs::remove_file(download.part_path());
            if super::delete_row(&conn, id)? {
                engine.removed(id);
            }
            return Ok(());
        }
        (Outcome::Failed(error), _) => super::set_state(&conn, id, FAILED, None, Some(&error))?,
        (Outcome::Stopped, Some(Stop::Pause)) => {
            super::set_state(&conn, id, PAUSED, Some(REASON_USER), None)?
        }
        // Evicted from its stream slot: something is being watched.
        (Outcome::Stopped, None) => {
            super::set_state(&conn, id, PAUSED, Some(REASON_WATCHING), None)?
        }
    };
    engine.changed(&changed);
    Ok(())
}

async fn attempts(
    engine: &Engine,
    download: &Download,
    source: &Source,
    token: &CancellationToken,
) -> Outcome {
    let mut attempt = 0;
    let mut best = download.bytes_done;
    loop {
        let mut progress = Progress::new(engine, download);
        match transfer(download, source, token, &mut progress).await {
            Ok(bytes) => return Outcome::Done(bytes),
            Err(Interrupted::Stopped) => return Outcome::Stopped,
            Err(Interrupted::Fatal(error)) => return Outcome::Failed(error),
            Err(Interrupted::Retry(error)) => {
                // Getting further than before means the link works at all.
                if progress.done > best {
                    best = progress.done;
                    attempt = 0;
                }
                let Some(delay) = engine.retry_delays.get(attempt) else {
                    return Outcome::Failed(error);
                };
                attempt += 1;
                tokio::select! {
                    _ = tokio::time::sleep(*delay) => {}
                    _ = token.cancelled() => return Outcome::Stopped,
                }
            }
        }
    }
}

/// Stores and reports how far a transfer is, at most twice a second.
struct Progress<'a> {
    engine: &'a Engine,
    download: Download,
    done: u64,
    reported: Option<Instant>,
}

impl<'a> Progress<'a> {
    fn new(engine: &'a Engine, download: &Download) -> Self {
        Progress {
            engine,
            download: download.clone(),
            done: 0,
            reported: None,
        }
    }

    fn update(&mut self, done: u64, total: Option<u64>, force: bool) {
        self.done = done;
        if !force
            && self
                .reported
                .is_some_and(|at| at.elapsed() < PROGRESS_INTERVAL)
        {
            return;
        }
        self.reported = Some(Instant::now());
        self.download.bytes_done = done;
        if total.is_some() {
            self.download.bytes_total = total;
        }
        if let Ok(conn) = sql::get_conn() {
            let _ = super::set_progress(&conn, self.download.id, done, total);
        }
        self.engine.changed(&self.download);
    }
}

fn client_for(source: &Source, headers: Option<ChannelHttpHeaders>) -> Result<Client> {
    let mut builder = Client::builder()
        .connect_timeout(crate::xtream::CONNECT_TIMEOUT)
        .read_timeout(crate::xtream::READ_TIMEOUT);
    let mut default_headers = HeaderMap::new();
    if let Some(headers) = headers.as_ref() {
        if let Some(origin) = headers.http_origin.as_ref() {
            default_headers.insert("Origin", HeaderValue::from_str(origin)?);
        }
        if let Some(referrer) = headers.referrer.as_ref() {
            default_headers.insert("Referer", HeaderValue::from_str(referrer)?);
        }
        if headers.ignore_ssl == Some(true) {
            builder = builder.danger_accept_invalid_certs(true);
        }
    }
    let user_agent = headers
        .and_then(|headers| headers.user_agent)
        .or_else(|| source.stream_user_agent.clone())
        .unwrap_or_else(|| DEFAULT_USER_AGENT.to_string());
    Ok(builder
        .user_agent(user_agent)
        .default_headers(default_headers)
        .build()?)
}

/// A network error in words. reqwest's own text contains the request URL,
/// which carries the account's credentials, so it is never used.
fn describe(error: &reqwest::Error) -> String {
    if error.is_timeout() {
        "The provider stopped responding".to_string()
    } else if error.is_connect() {
        "Could not connect to the provider".to_string()
    } else {
        "The connection to the provider was interrupted".to_string()
    }
}

/// What a response status means for the transfer. None: carry on.
fn refusal(status: StatusCode) -> Option<Interrupted> {
    let code = status.as_u16();
    match code {
        200 | 206 => None,
        401 | 403 => Some(Interrupted::Fatal(format!(
            "The provider refused the download (HTTP {code}). The account may have expired or be in use elsewhere"
        ))),
        404 => Some(Interrupted::Fatal(
            "The provider no longer has this file (HTTP 404)".to_string(),
        )),
        408 | 429 | 500..=599 => Some(Interrupted::Retry(format!(
            "The provider is not answering properly (HTTP {code})"
        ))),
        _ => Some(Interrupted::Fatal(format!(
            "The provider refused the download (HTTP {code})"
        ))),
    }
}

/// The offset the body starts at and the total size, from a
/// `Content-Range: bytes a-b/total` header.
fn content_range(response: &Response) -> Option<(u64, Option<u64>)> {
    let value = response.headers().get(CONTENT_RANGE)?.to_str().ok()?;
    parse_content_range(value)
}

fn parse_content_range(value: &str) -> Option<(u64, Option<u64>)> {
    let (range, total) = value.trim().strip_prefix("bytes")?.trim().split_once('/')?;
    let start = range.split_once('-')?.0.trim().parse().ok()?;
    Some((start, total.trim().parse().ok()))
}

fn format_bytes(bytes: u64) -> String {
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    let bytes = bytes as f64;
    if bytes >= GB {
        format!("{:.1} GB", bytes / GB)
    } else {
        format!("{:.0} MB", (bytes / MB).max(1.0))
    }
}

fn fatal(context: &str, error: impl std::fmt::Display) -> Interrupted {
    Interrupted::Fatal(format!("{context}: {error}"))
}

/// One attempt: continues `<path>.part` when the server allows it, otherwise
/// starts over, and renames the file once every byte is there.
async fn transfer(
    download: &Download,
    source: &Source,
    token: &CancellationToken,
    progress: &mut Progress<'_>,
) -> Result<u64, Interrupted> {
    let lookup = || -> Result<(String, Option<ChannelHttpHeaders>)> {
        let conn = sql::get_conn()?;
        let (url, channel_id) = current_address(&conn, download)?;
        let headers = match channel_id {
            Some(channel_id) => sql::get_channel_headers_by_id(channel_id)?,
            None => None,
        };
        Ok((url, headers))
    };
    let (url, headers) = lookup().map_err(|e| fatal("Could not read the download", e))?;
    let client =
        client_for(source, headers).map_err(|e| fatal("Could not prepare the download", e))?;

    let final_path = Path::new(&download.path);
    let part = download.part_path();
    if let Some(folder) = final_path.parent() {
        tokio::fs::create_dir_all(folder)
            .await
            .map_err(|e| fatal("Could not create the download folder", e))?;
    }
    let mut done = tokio::fs::metadata(&part)
        .await
        .map(|m| m.len())
        .unwrap_or(0);
    progress.done = done;

    let mut request = client.get(&url);
    if done > 0 {
        request = request.header(RANGE, format!("bytes={done}-"));
    }
    let mut response = tokio::select! {
        response = request.send() => response.map_err(|e| Interrupted::Retry(describe(&e)))?,
        _ = token.cancelled() => return Err(Interrupted::Stopped),
    };
    let status = response.status();
    if status == StatusCode::RANGE_NOT_SATISFIABLE {
        // The partial file does not match what the server has: start over.
        let _ = tokio::fs::remove_file(&part).await;
        progress.update(0, None, true);
        return Err(Interrupted::Retry(
            "The partial file could not be continued".to_string(),
        ));
    }
    if let Some(refusal) = refusal(status) {
        return Err(refusal);
    }
    let total = if status == StatusCode::PARTIAL_CONTENT {
        match content_range(&response) {
            Some((start, _)) if start != done => {
                let _ = tokio::fs::remove_file(&part).await;
                progress.update(0, None, true);
                return Err(Interrupted::Retry(
                    "The provider answered with the wrong part of the file".to_string(),
                ));
            }
            Some((_, Some(total))) => Some(total),
            _ => response.content_length().map(|rest| done + rest),
        }
    } else {
        // 200 to a ranged request: the server ignores Range, start from zero.
        done = 0;
        response.content_length()
    };

    if let Some(total) = total {
        let needed = total.saturating_sub(done);
        if let Some(free) = free_bytes(final_path)
            && free < needed
        {
            return Err(Interrupted::Fatal(format!(
                "Not enough free disk space: {} needed, {} available",
                format_bytes(needed),
                format_bytes(free)
            )));
        }
    }

    let mut file = tokio::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(done > 0)
        .truncate(done == 0)
        .open(&part)
        .await
        .map_err(|e| fatal("Could not write the download", e))?;
    progress.update(done, total, true);

    loop {
        let chunk = tokio::select! {
            chunk = response.chunk() => chunk,
            _ = token.cancelled() => {
                let _ = file.flush().await;
                progress.update(done, total, true);
                return Err(Interrupted::Stopped);
            }
        };
        match chunk {
            Ok(Some(chunk)) => {
                if let Err(e) = file.write_all(&chunk).await {
                    progress.update(done, total, true);
                    return Err(fatal("Could not write the download", e));
                }
                done += chunk.len() as u64;
                progress.update(done, total, false);
            }
            Ok(None) => break,
            Err(e) => {
                let _ = file.flush().await;
                progress.update(done, total, true);
                return Err(Interrupted::Retry(describe(&e)));
            }
        }
    }
    file.flush()
        .await
        .map_err(|e| fatal("Could not write the download", e))?;
    drop(file);
    progress.update(done, total, true);
    match total {
        Some(total) if done < total => {
            return Err(Interrupted::Retry(
                "The download was cut off before the end".to_string(),
            ));
        }
        Some(total) if done > total => {
            let _ = tokio::fs::remove_file(&part).await;
            progress.update(0, None, true);
            return Err(Interrupted::Retry(
                "The downloaded file does not match the size the provider announced".to_string(),
            ));
        }
        None if done == 0 => {
            return Err(Interrupted::Retry(
                "The provider sent an empty file".to_string(),
            ));
        }
        _ => {}
    }
    // rename does not replace an existing file on Windows.
    if cfg!(windows) {
        let _ = tokio::fs::remove_file(final_path).await;
    }
    tokio::fs::rename(&part, final_path)
        .await
        .map_err(|e| fatal("Could not finish the download", e))?;
    Ok(done)
}

// ---------------------------------------------------------------- commands

/// Adds a film or an episode to the queue. `path` is a file the user chose.
pub async fn enqueue(
    state: &State<'_, Mutex<AppState>>,
    channel_id: i64,
    path: Option<String>,
) -> Result<Download> {
    let engine = engine(state).await;
    let folder = super::default_folder()?;
    let download = super::enqueue(&*sql::get_conn()?, channel_id, path, &folder, super::now())?;
    engine.changed(&download);
    engine.wake();
    Ok(download)
}

pub async fn pause(state: &State<'_, Mutex<AppState>>, id: i64) -> Result<Download> {
    let engine = engine(state).await;
    let stopping = engine.stop_active(Some(id), None, Stop::Pause);
    if stopping.is_some() {
        wait_stopped(stopping).await;
        return super::get(&*sql::get_conn()?, id);
    }
    let download = super::pause(&*sql::get_conn()?, id)?;
    engine.changed(&download);
    Ok(download)
}

pub async fn resume(state: &State<'_, Mutex<AppState>>, id: i64) -> Result<Download> {
    let engine = engine(state).await;
    let download = super::resume(&*sql::get_conn()?, id)?;
    engine.changed(&download);
    engine.wake();
    Ok(download)
}

pub async fn retry(state: &State<'_, Mutex<AppState>>, id: i64) -> Result<Download> {
    let engine = engine(state).await;
    let download = super::retry(&*sql::get_conn()?, id)?;
    engine.changed(&download);
    engine.wake();
    Ok(download)
}

/// Removes an unfinished download together with its partial file.
async fn remove_unfinished(engine: &Engine, download: &Download) -> Result<()> {
    // When it is the running transfer, the worker lets go of the file first.
    wait_stopped(engine.stop_active(Some(download.id), None, Stop::Cancel)).await;
    let _ = std::fs::remove_file(download.part_path());
    // Already gone when it was the running transfer: the worker removed it.
    if super::delete_row(&*sql::get_conn()?, download.id)? {
        engine.removed(download.id);
    }
    engine.wake();
    Ok(())
}

/// Cancels a download that is not finished. A finished one is only removed
/// by [`delete`], so a cancel can never cost the user a complete file.
pub async fn cancel(state: &State<'_, Mutex<AppState>>, id: i64) -> Result<()> {
    let engine = engine(state).await;
    let download = super::get(&*sql::get_conn()?, id)?;
    if download.is_finished() {
        bail!("This download is finished. Delete it instead");
    }
    remove_unfinished(&engine, &download).await
}

/// Removes a download from the library, and its file when `delete_file`.
pub async fn delete(state: &State<'_, Mutex<AppState>>, id: i64, delete_file: bool) -> Result<()> {
    let engine = engine(state).await;
    let download = super::get(&*sql::get_conn()?, id)?;
    if !download.is_finished() {
        return remove_unfinished(&engine, &download).await;
    }
    if delete_file {
        match std::fs::remove_file(&download.path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e).context("Could not delete the file"),
        }
    }
    if super::delete_row(&*sql::get_conn()?, id)? {
        engine.removed(id);
    }
    Ok(())
}

/// A source is being deleted: its unfinished downloads go with it, its
/// finished ones stay playable.
pub async fn remove_source(state: &State<'_, Mutex<AppState>>, source_id: i64) -> Result<()> {
    let engine = engine(state).await;
    wait_stopped(engine.stop_active(None, Some(source_id), Stop::Cancel)).await;
    let removed = super::remove_source(&*sql::get_conn()?, source_id)?;
    for download in removed {
        let _ = std::fs::remove_file(download.part_path());
        engine.removed(download.id);
    }
    engine.wake();
    Ok(())
}

/// Reports every download to the interface again. A source refresh, a
/// series fetch and a source removal change `channel_id` (and `source_id`)
/// of downloads directly in the database, outside the queue, so nothing else
/// tells the interface which catalog rows its downloads belong to now.
pub async fn announce_all(state: &State<'_, Mutex<AppState>>) {
    let engine = engine(state).await;
    match sql::get_conn().and_then(|conn| super::list(&conn)) {
        Ok(downloads) => downloads
            .iter()
            .for_each(|download| engine.changed(download)),
        Err(e) => log(format!("downloads: {e:#}")),
    }
}

/// The finished download `id`, checked to still have its file. A download
/// whose file is gone is marked `missing` and refused.
pub async fn playable(state: &State<'_, Mutex<AppState>>, id: i64) -> Result<Download> {
    let engine = engine(state).await;
    let conn = sql::get_conn()?;
    let download = super::get(&conn, id)?;
    if !download.is_finished() {
        bail!("This download is not finished yet");
    }
    let file = super::local_file(&conn, &download)?;
    let current = super::get(&conn, id)?;
    if current.state != download.state {
        engine.changed(&current);
    }
    if file.is_none() {
        bail!("The downloaded file is no longer on this computer");
    }
    Ok(current)
}

/// The program and arguments that show `target` in the system's file
/// manager. `select`: highlight the file itself; otherwise `target` is a
/// folder to open. The path is always one whole argument, never part of a
/// shell command line.
fn file_manager_command(
    os: &str,
    target: &Path,
    select: bool,
) -> (String, Vec<std::ffi::OsString>) {
    let path = target.as_os_str().to_owned();
    match (os, select) {
        ("macos", true) => ("open".into(), vec!["-R".into(), path]),
        ("macos", false) => ("open".into(), vec![path]),
        ("windows", true) => {
            // explorer takes the switch and the path as one argument.
            let mut argument = std::ffi::OsString::from("/select,");
            argument.push(&path);
            ("explorer".into(), vec![argument])
        }
        ("windows", false) => ("explorer".into(), vec![path]),
        // No common way to select a file: open the folder that holds it.
        (_, true) => {
            let folder = target.parent().unwrap_or(target).as_os_str().to_owned();
            ("xdg-open".into(), vec![folder])
        }
        (_, false) => ("xdg-open".into(), vec![path]),
    }
}

#[cfg(test)]
pub(crate) static LAUNCHED: StdMutex<Vec<(String, Vec<std::ffi::OsString>)>> =
    StdMutex::new(Vec::new());

/// Tests record what would be launched instead of opening windows.
#[cfg(test)]
async fn launch(program: String, arguments: Vec<std::ffi::OsString>) -> Result<()> {
    LAUNCHED.lock().unwrap().push((program, arguments));
    Ok(())
}

#[cfg(not(test))]
async fn launch(program: String, arguments: Vec<std::ffi::OsString>) -> Result<()> {
    // explorer reports failure even when it worked, so only a program that
    // cannot be started at all is an error.
    let mut child = tokio::process::Command::new(&program)
        .args(arguments)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .with_context(|| format!("Could not start {program}"))?;
    tauri::async_runtime::spawn(async move {
        let _ = child.wait().await;
    });
    Ok(())
}

/// What to show for `download` in the file manager: its file, else its
/// partial file, else the folder it is (or would be) in.
fn reveal_target(download: &Download) -> Result<(std::path::PathBuf, bool)> {
    let file = Path::new(&download.path);
    if file.exists() {
        return Ok((file.to_path_buf(), true));
    }
    let part = download.part_path();
    if part.exists() {
        return Ok((part, true));
    }
    match file.parent().filter(|folder| folder.is_dir()) {
        Some(folder) => Ok((folder.to_path_buf(), false)),
        None => bail!("The folder of this download no longer exists"),
    }
}

/// Shows the file of download `id` in the system's file manager.
pub async fn reveal(id: i64) -> Result<()> {
    let download = super::get(&*sql::get_conn()?, id)?;
    let (target, select) = reveal_target(&download)?;
    let (program, arguments) = file_manager_command(std::env::consts::OS, &target, select);
    launch(program, arguments).await
}

/// Opens the folder downloads go to by default.
pub async fn open_folder() -> Result<()> {
    let folder = super::default_folder()?;
    std::fs::create_dir_all(&folder).context("Could not create the downloads folder")?;
    let (program, arguments) = file_manager_command(std::env::consts::OS, &folder, false);
    launch(program, arguments).await
}

/// Whether `id` is the download being transferred right now.
pub async fn is_active(state: &State<'_, Mutex<AppState>>, id: i64) -> bool {
    engine(state).await.active_id() == Some(id)
}

#[cfg(test)]
#[path = "engine_tests.rs"]
mod tests;
