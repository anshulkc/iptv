//! The queue end to end: a real engine on Tauri's mock runtime, the test
//! database, and a server on this machine that plays the provider.

use super::*;
use crate::downloads::{self, DONE, MISSING};
use crate::sql::test_sql::{db_test, test_channel, test_source};
use serde_json::Value;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, Mutex as StdMutex};
use tauri::Listener;
use tauri::test::{MockRuntime, mock_builder, mock_context, noop_assets};

/// How the fake provider answers.
#[derive(Clone, Copy)]
enum Behaviour {
    /// Serves the file, honouring `Range`.
    Normal,
    /// Closes the connection after this many body bytes, on the first
    /// request only; later requests are served in full and honour `Range`.
    CutFirst(usize),
    /// Like `CutFirst`, but the server does not know `Range`: it always
    /// answers 200 with the whole file.
    CutFirstIgnoreRange(usize),
    /// Always answers with this status and no body.
    Status(u16),
    /// Sends the file in small pieces with pauses, honouring `Range`.
    Slow,
    /// Claims more bytes than it sends, every time.
    AlwaysShort,
}

struct Provider {
    url: String,
    /// The `Range` header of every request received, in order.
    ranges: Arc<StdMutex<Vec<Option<String>>>>,
}

impl Provider {
    fn ranges(&self) -> Vec<Option<String>> {
        self.ranges.lock().unwrap().clone()
    }
}

fn header(request: &str, name: &str) -> Option<String> {
    request.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        key.eq_ignore_ascii_case(name)
            .then(|| value.trim().to_string())
    })
}

fn answer(
    mut stream: std::net::TcpStream,
    body: &[u8],
    behaviour: Behaviour,
    index: usize,
    ranges: &StdMutex<Vec<Option<String>>>,
) {
    let mut request = Vec::new();
    let mut buffer = [0_u8; 1024];
    while !request.windows(4).any(|w| w == b"\r\n\r\n") {
        match stream.read(&mut buffer) {
            Ok(0) | Err(_) => return,
            Ok(n) => request.extend_from_slice(&buffer[..n]),
        }
    }
    let request = String::from_utf8_lossy(&request).to_string();
    let range = header(&request, "range");
    ranges.lock().unwrap().push(range.clone());
    if let Behaviour::Status(code) = behaviour {
        let head =
            format!("HTTP/1.1 {code} Nope\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        let _ = stream.write_all(head.as_bytes());
        return;
    }
    let knows_range = !matches!(behaviour, Behaviour::CutFirstIgnoreRange(_));
    let start = range
        .filter(|_| knows_range)
        .and_then(|range| {
            range
                .strip_prefix("bytes=")?
                .strip_suffix('-')?
                .parse::<usize>()
                .ok()
        })
        .filter(|start| *start < body.len());
    let (head, rest) = match start {
        Some(start) => (
            format!(
                "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{}/{}\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\nConnection: close\r\n\r\n",
                body.len() - 1,
                body.len(),
                body.len() - start
            ),
            &body[start..],
        ),
        None => (
            format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            ),
            body,
        ),
    };
    let _ = stream.write_all(head.as_bytes());
    match behaviour {
        Behaviour::CutFirst(cut) | Behaviour::CutFirstIgnoreRange(cut) if index == 0 => {
            let _ = stream.write_all(&rest[..cut.min(rest.len())]);
        }
        Behaviour::AlwaysShort => {
            let _ = stream.write_all(&rest[..rest.len() / 2]);
        }
        Behaviour::Slow => {
            for piece in rest.chunks(2048) {
                if stream.write_all(piece).is_err() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(15));
            }
        }
        _ => {
            let _ = stream.write_all(rest);
        }
    }
    let _ = stream.flush();
}

/// A provider on this machine serving `body` at the returned address.
fn serve(body: Vec<u8>, behaviour: Behaviour) -> Provider {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let ranges = Arc::new(StdMutex::new(Vec::new()));
    let seen = ranges.clone();
    let body = Arc::new(body);
    let count = Arc::new(AtomicUsize::new(0));
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (body, seen) = (body.clone(), seen.clone());
            let index = count.fetch_add(1, Ordering::SeqCst);
            std::thread::spawn(move || answer(stream, &body, behaviour, index, &seen));
        }
    });
    Provider {
        // shaped like an Xtream address: the credentials are in the path
        url: format!("http://{address}/movie/secretuser/secretpass/1.mkv"),
        ranges,
    }
}

fn film_bytes(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i * 31 % 251) as u8).collect()
}

struct Fixture {
    app: tauri::App<MockRuntime>,
    events: Arc<StdMutex<Vec<Value>>>,
    dir: PathBuf,
    source_id: i64,
}

impl Fixture {
    fn state(&self) -> State<'_, Mutex<AppState>> {
        self.app.state::<Mutex<AppState>>()
    }

    /// A film of this fixture's source pointing at `url`; returns its row id.
    fn film(&self, name: &str, url: &str) -> i64 {
        let mut channel = test_channel(name, url, self.source_id, crate::media_type::MOVIE);
        channel.stream_id = Some(name.len() as u64 * 1000 + url.len() as u64);
        sql::do_tx(|tx| sql::insert_channel(tx, channel)).unwrap();
        sql::get_conn()
            .unwrap()
            .query_row(
                "SELECT id FROM channels WHERE name = ?1 AND source_id = ?2",
                rusqlite::params![name, self.source_id],
                |row| row.get(0),
            )
            .unwrap()
    }

    fn path(&self, name: &str) -> String {
        self.dir.join(name).to_string_lossy().to_string()
    }

    fn enqueue(&self, channel_id: i64, file: &str) -> Download {
        block(enqueue(&self.state(), channel_id, Some(self.path(file)))).unwrap()
    }

    fn get(&self, id: i64) -> Download {
        downloads::get(&sql::get_conn().unwrap(), id).unwrap()
    }

    /// Waits until download `id` satisfies `ready`.
    fn wait(&self, id: i64, what: &str, ready: impl Fn(&Download) -> bool) -> Download {
        let started = Instant::now();
        loop {
            let download = self.get(id);
            if ready(&download) {
                return download;
            }
            assert!(
                started.elapsed() < Duration::from_secs(15),
                "download never became {what}: {download:?}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn wait_state(&self, id: i64, state: &str) -> Download {
        self.wait(id, state, |download| download.state == state)
    }

    fn states_seen(&self, id: i64) -> Vec<String> {
        let mut states: Vec<String> = Vec::new();
        for event in self.events.lock().unwrap().iter() {
            if event["id"] == id {
                let state = event["state"].as_str().unwrap().to_string();
                if states.last() != Some(&state) {
                    states.push(state);
                }
            }
        }
        states
    }

    fn set_max_streams(&self, max: u8) {
        sql::get_conn()
            .unwrap()
            .execute(
                "UPDATE sources SET max_streams = ?2 WHERE id = ?1",
                rusqlite::params![self.source_id, max],
            )
            .unwrap();
    }

    fn slot_keys(&self) -> Vec<String> {
        let state = self.state();
        let state = block(state.lock());
        state
            .play_stop
            .get(&self.source_id)
            .map(|slots| slots.keys().cloned().collect())
            .unwrap_or_default()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        // This app's worker must not pick up the next test's downloads.
        block(engine(&self.state())).shut_down();
        let _ = std::fs::remove_dir_all(&self.dir);
        if let Ok(conn) = sql::get_conn() {
            let _ = conn.execute("DELETE FROM downloads", []);
        }
    }
}

fn block<F: std::future::Future>(future: F) -> F::Output {
    tauri::async_runtime::block_on(future)
}

/// An app with a running queue that retries quickly, and an empty library.
fn fixture(tag: &str) -> Fixture {
    sql::get_conn()
        .unwrap()
        .execute("DELETE FROM downloads", [])
        .unwrap();
    let app = mock_builder().build(mock_context(noop_assets())).unwrap();
    let retry_delays = vec![Duration::from_millis(20); 3];
    app.manage(Mutex::new(AppState {
        downloads: Arc::new(Engine::with_retry_delays(retry_delays)),
        ..Default::default()
    }));
    let events = Arc::new(StdMutex::new(Vec::new()));
    let seen = events.clone();
    app.listen(CHANGED_EVENT, move |event| {
        seen.lock()
            .unwrap()
            .push(serde_json::from_str(event.payload()).unwrap());
    });
    let dir = std::env::temp_dir().join(format!("otv-dl-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let source_id = test_source(&format!("downloads-{tag}"));
    let fixture = Fixture {
        app,
        events,
        dir,
        source_id,
    };
    fixture.set_max_streams(1);
    start(fixture.app.handle().clone());
    fixture
}

/// Collects the ids announced by `downloads-removed` from now on.
fn removals(fixture: &Fixture) -> Arc<StdMutex<Vec<i64>>> {
    let removed = Arc::new(StdMutex::new(Vec::new()));
    let seen = removed.clone();
    fixture.app.listen(REMOVED_EVENT, move |event| {
        let payload: Value = serde_json::from_str(event.payload()).unwrap();
        assert_eq!(payload.as_object().unwrap().len(), 1, "{payload}");
        seen.lock().unwrap().push(payload["id"].as_i64().unwrap());
    });
    removed
}

fn part_exists(download: &Download) -> bool {
    download.part_path().exists()
}

#[test]
fn a_film_is_downloaded_to_its_file() {
    let _guard = db_test();
    let fixture = fixture("full");
    let body = film_bytes(300_000);
    let provider = serve(body.clone(), Behaviour::Normal);
    let queued = fixture.enqueue(fixture.film("Full Film", &provider.url), "full.mkv");
    assert_eq!(queued.state, QUEUED);

    let done = fixture.wait_state(queued.id, DONE);
    assert_eq!(std::fs::read(&done.path).unwrap(), body);
    assert!(
        !part_exists(&done),
        "the partial file was renamed, not copied"
    );
    assert_eq!(
        (done.bytes_done, done.bytes_total),
        (300_000, Some(300_000))
    );
    assert!(done.finished_at.is_some() && done.error.is_none());
    assert_eq!(provider.ranges(), [None], "one plain request");
    assert_eq!(
        fixture.states_seen(queued.id),
        ["queued", "downloading", "done"]
    );
    assert!(
        fixture.slot_keys().is_empty(),
        "the stream slot was given back"
    );
    // nothing sent to the interface carries the address
    let events = serde_json::to_string(&*fixture.events.lock().unwrap()).unwrap();
    assert!(
        !events.contains("secretpass") && !events.contains("127.0.0.1"),
        "{events}"
    );
}

#[test]
fn an_interrupted_download_continues_with_a_range_request() {
    let _guard = db_test();
    let fixture = fixture("resume");
    let body = film_bytes(200_000);
    let provider = serve(body.clone(), Behaviour::CutFirst(70_000));
    let queued = fixture.enqueue(fixture.film("Cut Film", &provider.url), "cut.mkv");

    let done = fixture.wait_state(queued.id, DONE);
    assert_eq!(
        std::fs::read(&done.path).unwrap(),
        body,
        "no byte lost or doubled"
    );
    let ranges = provider.ranges();
    assert_eq!(ranges.len(), 2);
    assert_eq!(ranges[0], None);
    let resumed_at: usize = ranges[1]
        .as_deref()
        .and_then(|range| {
            range
                .strip_prefix("bytes=")?
                .strip_suffix('-')?
                .parse()
                .ok()
        })
        .expect("the second request asks for the rest only");
    assert!(resumed_at > 0 && resumed_at <= 70_000, "{resumed_at}");
    assert_eq!(done.bytes_done, 200_000);
}

#[test]
fn a_server_that_ignores_range_is_downloaded_from_the_start_again() {
    let _guard = db_test();
    let fixture = fixture("norange");
    let body = film_bytes(150_000);
    let provider = serve(body.clone(), Behaviour::CutFirstIgnoreRange(60_000));
    let queued = fixture.enqueue(fixture.film("No Range Film", &provider.url), "norange.mkv");

    let done = fixture.wait_state(queued.id, DONE);
    assert_eq!(
        std::fs::read(&done.path).unwrap(),
        body,
        "the first part was not kept twice"
    );
    let ranges = provider.ranges();
    assert_eq!(ranges.len(), 2);
    assert!(
        ranges[1].is_some(),
        "a continuation was asked for, and refused with 200"
    );
    assert_eq!(
        (done.bytes_done, done.bytes_total),
        (150_000, Some(150_000))
    );
}

#[test]
fn a_missing_file_fails_at_once_with_a_readable_error() {
    let _guard = db_test();
    let fixture = fixture("404");
    let provider = serve(Vec::new(), Behaviour::Status(404));
    let queued = fixture.enqueue(fixture.film("Gone Film", &provider.url), "gone.mkv");

    let failed = fixture.wait_state(queued.id, FAILED);
    let error = failed.error.clone().unwrap();
    assert_eq!(error, "The provider no longer has this file (HTTP 404)");
    assert_eq!(provider.ranges().len(), 1, "a 404 is not retried");
    assert!(!std::path::Path::new(&failed.path).exists() && !part_exists(&failed));
    assert_eq!(
        fixture.states_seen(queued.id),
        ["queued", "downloading", "failed"]
    );

    // 403 likewise; 503 is retried, then fails
    let forbidden = provider_and_wait(&fixture, "Forbidden Film", Behaviour::Status(403));
    assert!(
        forbidden
            .0
            .error
            .unwrap()
            .starts_with("The provider refused the download (HTTP 403)")
    );
    assert_eq!(forbidden.1, 1);
    let unavailable = provider_and_wait(&fixture, "Busy Film", Behaviour::Status(503));
    assert_eq!(
        unavailable.0.error.unwrap(),
        "The provider is not answering properly (HTTP 503)"
    );
    assert_eq!(unavailable.1, 4, "the first attempt and three retries");
}

/// Queues a film against a provider with `behaviour`, waits for it to fail,
/// and returns it with the number of requests the provider saw.
fn provider_and_wait(fixture: &Fixture, name: &str, behaviour: Behaviour) -> (Download, usize) {
    let provider = serve(film_bytes(10_000), behaviour);
    let queued = fixture.enqueue(fixture.film(name, &provider.url), &format!("{name}.mkv"));
    let failed = fixture.wait_state(queued.id, FAILED);
    (failed, provider.ranges().len())
}

#[test]
fn errors_never_contain_the_address() {
    let _guard = db_test();
    let fixture = fixture("errors");
    // nobody listens on this port: a connection error
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let dead = format!(
        "http://{}/movie/secretuser/secretpass/9.mkv",
        listener.local_addr().unwrap()
    );
    drop(listener);
    let queued = fixture.enqueue(fixture.film("Unreachable Film", &dead), "dead.mkv");
    let failed = fixture.wait_state(queued.id, FAILED);
    assert_eq!(
        failed.error.as_deref(),
        Some("Could not connect to the provider")
    );

    // a body that always ends early: keeps what it got, then gives up
    let (short, requests) = provider_and_wait(&fixture, "Short Film", Behaviour::AlwaysShort);
    let error = short.error.clone().unwrap();
    assert!(
        error == "The connection to the provider was interrupted"
            || error == "The download was cut off before the end",
        "{error}"
    );
    assert!(requests >= 2);
    for text in [
        failed.error.unwrap(),
        error,
        serde_json::to_string(&*fixture.events.lock().unwrap()).unwrap(),
    ] {
        assert!(
            !text.contains("secret") && !text.contains("http://") && !text.contains("127.0.0.1"),
            "{text}"
        );
    }
    // retrying a failed download keeps the partial file to continue from
    assert!(part_exists(&short));
    let retried = block(retry(&fixture.state(), short.id)).unwrap();
    assert_eq!((retried.state.as_str(), retried.error), (QUEUED, None));
    fixture.wait(short.id, "failed again", |d| d.state == FAILED);
}

#[test]
fn cancelling_removes_the_partial_file_and_the_download() {
    let _guard = db_test();
    let fixture = fixture("cancel");
    let provider = serve(film_bytes(400_000), Behaviour::Slow);
    let queued = fixture.enqueue(fixture.film("Cancelled Film", &provider.url), "cancel.mkv");
    let running = fixture.wait(queued.id, "partly transferred", |d| d.bytes_done > 20_000);
    assert_eq!(running.state, DOWNLOADING);
    assert!(part_exists(&running));
    assert!(block(is_active(&fixture.state(), queued.id)));

    let removed = removals(&fixture);
    block(cancel(&fixture.state(), queued.id)).unwrap();
    assert_eq!(
        *removed.lock().unwrap(),
        [queued.id],
        "announced exactly once"
    );
    assert!(
        !part_exists(&running),
        "the partial file is gone when cancel returns"
    );
    assert!(!std::path::Path::new(&running.path).exists());
    assert!(downloads::list_downloads().unwrap().is_empty());
    assert!(fixture.slot_keys().is_empty());

    // a queued one that never started, and a finished one
    let waiting = fixture.enqueue(fixture.film("Paused Film", &provider.url), "paused.mkv");
    block(pause(&fixture.state(), waiting.id)).unwrap();
    block(cancel(&fixture.state(), waiting.id)).unwrap();
    assert!(downloads::list_downloads().unwrap().is_empty());
    let quick = serve(film_bytes(5_000), Behaviour::Normal);
    let finished = fixture.enqueue(fixture.film("Kept Film", &quick.url), "kept.mkv");
    let finished = fixture.wait_state(finished.id, DONE);
    let refused = block(cancel(&fixture.state(), finished.id))
        .unwrap_err()
        .to_string();
    assert_eq!(refused, "This download is finished. Delete it instead");
    assert!(
        std::path::Path::new(&finished.path).exists(),
        "cancel never deletes a complete file"
    );
    // delete without the file, then with it
    block(delete(&fixture.state(), finished.id, false)).unwrap();
    assert!(std::path::Path::new(&finished.path).exists());
    let again = fixture.enqueue(fixture.film("Deleted Film", &quick.url), "deleted.mkv");
    let again = fixture.wait_state(again.id, DONE);
    block(delete(&fixture.state(), again.id, true)).unwrap();
    let announced = removed.lock().unwrap().clone();
    assert_eq!(announced, [queued.id, waiting.id, finished.id, again.id]);
    assert!(!std::path::Path::new(&again.path).exists());
    assert!(downloads::list_downloads().unwrap().is_empty());
}

#[test]
fn a_paused_download_resumes_where_it_stopped() {
    let _guard = db_test();
    let fixture = fixture("pause");
    let body = film_bytes(300_000);
    let provider = serve(body.clone(), Behaviour::Slow);
    let queued = fixture.enqueue(fixture.film("Paused Film", &provider.url), "pause.mkv");
    fixture.wait(queued.id, "partly transferred", |d| d.bytes_done > 20_000);

    let paused = block(pause(&fixture.state(), queued.id)).unwrap();
    assert_eq!(
        (paused.state.as_str(), paused.paused_reason.as_deref()),
        (PAUSED, Some(REASON_USER))
    );
    assert!(part_exists(&paused) && paused.bytes_done > 20_000);
    assert!(
        fixture.slot_keys().is_empty(),
        "a paused download holds no connection"
    );
    // it stays paused: the queue does not pick it up by itself
    block(engine(&fixture.state())).wake();
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(fixture.get(queued.id).state, PAUSED);
    let on_disk = std::fs::metadata(paused.part_path()).unwrap().len();

    let resumed = block(resume(&fixture.state(), queued.id)).unwrap();
    assert_eq!(resumed.state, QUEUED);
    let done = fixture.wait_state(queued.id, DONE);
    assert_eq!(std::fs::read(&done.path).unwrap(), body);
    assert_eq!(provider.ranges()[1], Some(format!("bytes={on_disk}-")));
}

#[test]
fn a_download_left_running_by_the_last_session_is_resumed_at_start() {
    let _guard = db_test();
    // a first app only creates the row; its queue is told nothing
    let body = film_bytes(120_000);
    let provider = serve(body.clone(), Behaviour::Normal);
    let dir = std::env::temp_dir().join(format!("otv-dl-{}-restart", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    sql::get_conn()
        .unwrap()
        .execute("DELETE FROM downloads", [])
        .unwrap();
    let source_id = test_source("downloads-restart");
    let mut channel = test_channel("Restart Film", &provider.url, source_id, 1);
    channel.stream_id = Some(4242);
    sql::do_tx(|tx| sql::insert_channel(tx, channel)).unwrap();
    let conn = sql::get_conn().unwrap();
    let channel_id: i64 = conn
        .query_row(
            "SELECT id FROM channels WHERE stream_id = 4242 AND source_id = ?1",
            [source_id],
            |r| r.get(0),
        )
        .unwrap();
    let path = dir.join("restart.mkv").to_string_lossy().to_string();
    let row = downloads::enqueue(&conn, channel_id, Some(path.clone()), &dir, 5).unwrap();
    // the app died mid-transfer: 50 000 bytes on disk, state still downloading
    std::fs::write(row.part_path(), &body[..50_000]).unwrap();
    downloads::set_progress(&conn, row.id, 50_000, Some(120_000)).unwrap();
    downloads::set_state(&conn, row.id, DOWNLOADING, None, None).unwrap();
    drop(conn);

    let fixture = fixture_keeping_rows("restart", source_id, dir);
    let done = fixture.wait_state(row.id, DONE);
    assert_eq!(std::fs::read(&path).unwrap(), body);
    assert_eq!(provider.ranges(), [Some("bytes=50000-".to_string())]);
    assert_eq!(done.bytes_done, 120_000);
}

/// Like `fixture`, for a library that already has rows.
fn fixture_keeping_rows(tag: &str, source_id: i64, dir: PathBuf) -> Fixture {
    let app = mock_builder().build(mock_context(noop_assets())).unwrap();
    app.manage(Mutex::new(AppState {
        downloads: Arc::new(Engine::with_retry_delays(vec![
            Duration::from_millis(20);
            3
        ])),
        ..Default::default()
    }));
    let events = Arc::new(StdMutex::new(Vec::new()));
    let seen = events.clone();
    app.listen(CHANGED_EVENT, move |event| {
        seen.lock()
            .unwrap()
            .push(serde_json::from_str(event.payload()).unwrap());
    });
    let _ = tag;
    let fixture = Fixture {
        app,
        events,
        dir,
        source_id,
    };
    start(fixture.app.handle().clone());
    fixture
}

/// What `mpv::play` does to take a stream slot, and to give it back.
fn start_playing(fixture: &Fixture, key: &str) -> (CancellationToken, Vec<String>) {
    let source = sql::get_source_from_id(fixture.source_id).unwrap();
    let token = CancellationToken::new();
    let evicted = block(utils::reserve_play_slot(
        &source,
        key.to_string(),
        token.clone(),
        &fixture.state(),
        |_| {},
    ))
    .unwrap();
    (token, evicted)
}

fn stop_playing(fixture: &Fixture, key: &str) {
    block(utils::release_slot(
        &fixture.state(),
        fixture.source_id,
        key,
    ));
    block(engine(&fixture.state())).wake();
}

#[test]
fn watching_on_a_one_connection_source_pauses_the_download_until_the_player_exits() {
    let _guard = db_test();
    let fixture = fixture("watching");
    let body = film_bytes(300_000);
    let provider = serve(body.clone(), Behaviour::Slow);
    let queued = fixture.enqueue(
        fixture.film("Background Film", &provider.url),
        "watching.mkv",
    );
    fixture.wait(queued.id, "partly transferred", |d| d.bytes_done > 20_000);
    assert_eq!(fixture.slot_keys(), [format!("download:{}", queued.id)]);

    // a play starts: it gets the connection, the download gives way
    let (play, evicted) = start_playing(&fixture, "101");
    assert_eq!(evicted, [format!("download:{}", queued.id)]);
    let paused = fixture.wait_state(queued.id, PAUSED);
    assert_eq!(paused.paused_reason.as_deref(), Some(REASON_WATCHING));
    assert!(!play.is_cancelled(), "the play was not disturbed");
    assert_eq!(fixture.slot_keys(), ["101"]);
    assert!(part_exists(&paused));
    // the queue is nudged while the player still runs: nothing happens
    block(engine(&fixture.state())).wake();
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(fixture.get(queued.id).state, PAUSED);
    assert!(!play.is_cancelled());
    assert_eq!(fixture.slot_keys(), ["101"]);

    // the player exits
    stop_playing(&fixture, "101");
    let done = fixture.wait_state(queued.id, DONE);
    assert_eq!(std::fs::read(&done.path).unwrap(), body);
    assert!(
        provider.ranges()[1].is_some(),
        "it continued, it did not start over"
    );
    assert_eq!(
        fixture.states_seen(queued.id),
        ["queued", "downloading", "paused", "downloading", "done"]
    );
}

#[test]
fn a_download_queued_while_watching_waits_and_never_takes_the_connection() {
    let _guard = db_test();
    let fixture = fixture("waiting");
    let body = film_bytes(50_000);
    let provider = serve(body.clone(), Behaviour::Normal);
    let (play, _) = start_playing(&fixture, "101");

    let queued = fixture.enqueue(fixture.film("Later Film", &provider.url), "waiting.mkv");
    let waiting = fixture.wait_state(queued.id, PAUSED);
    assert_eq!(waiting.paused_reason.as_deref(), Some(REASON_WATCHING));
    assert!(!play.is_cancelled());
    assert!(
        provider.ranges().is_empty(),
        "the provider was not contacted"
    );
    // a download of another source is not held up by it
    let other_source = test_source("downloads-waiting-other");
    let mut other = test_channel("Other Source Film", &provider.url, other_source, 1);
    other.stream_id = Some(77);
    sql::do_tx(|tx| sql::insert_channel(tx, other)).unwrap();
    let other_id: i64 = sql::get_conn()
        .unwrap()
        .query_row(
            "SELECT id FROM channels WHERE source_id = ?1",
            [other_source],
            |r| r.get(0),
        )
        .unwrap();
    let other = fixture.enqueue(other_id, "other.mkv");
    fixture.wait_state(other.id, DONE);
    assert_eq!(fixture.get(queued.id).state, PAUSED);

    stop_playing(&fixture, "101");
    fixture.wait_state(queued.id, DONE);
    assert_eq!(std::fs::read(fixture.path("waiting.mkv")).unwrap(), body);
}

#[test]
fn with_a_connection_to_spare_download_and_playback_run_together() {
    let _guard = db_test();
    let fixture = fixture("spare");
    fixture.set_max_streams(2);
    let body = film_bytes(200_000);
    let provider = serve(body.clone(), Behaviour::Slow);
    let queued = fixture.enqueue(fixture.film("Parallel Film", &provider.url), "spare.mkv");
    fixture.wait(queued.id, "partly transferred", |d| d.bytes_done > 10_000);

    let (play, evicted) = start_playing(&fixture, "101");
    assert!(evicted.is_empty());
    assert_eq!(
        fixture.slot_keys(),
        [format!("download:{}", queued.id), "101".to_string()]
    );
    let done = fixture.wait_state(queued.id, DONE);
    assert!(!play.is_cancelled());
    assert_eq!(provider.ranges().len(), 1, "never interrupted");
    assert_eq!(
        fixture.states_seen(queued.id),
        ["queued", "downloading", "done"]
    );
    assert_eq!(std::fs::read(&done.path).unwrap(), body);
    // a second stream needs the download's connection
    let (_, evicted) = start_playing(&fixture, "102");
    assert!(
        evicted.is_empty() || evicted == ["101"],
        "the finished download holds nothing"
    );
}

#[test]
fn only_one_download_runs_at_a_time_oldest_first() {
    let _guard = db_test();
    let fixture = fixture("serial");
    fixture.set_max_streams(5);
    let provider = serve(film_bytes(120_000), Behaviour::Slow);
    let first = fixture.enqueue(fixture.film("First Film", &provider.url), "first.mkv");
    let second = fixture.enqueue(fixture.film("Second Film!", &provider.url), "second.mkv");
    fixture.wait(first.id, "partly transferred", |d| d.bytes_done > 10_000);
    assert_eq!(
        fixture.get(second.id).state,
        QUEUED,
        "although the source has free connections"
    );
    assert_eq!(provider.ranges().len(), 1);
    fixture.wait_state(first.id, DONE);
    fixture.wait_state(second.id, DONE);
    let first_done = fixture.get(first.id).finished_at.unwrap();
    assert!(first_done <= fixture.get(second.id).finished_at.unwrap());
}

#[test]
fn deleting_a_source_stops_its_transfer_and_keeps_finished_files() {
    let _guard = db_test();
    let fixture = fixture("source");
    let quick = serve(film_bytes(8_000), Behaviour::Normal);
    let slow = serve(film_bytes(400_000), Behaviour::Slow);
    let finished = fixture.enqueue(fixture.film("Finished Film", &quick.url), "finished.mkv");
    let finished = fixture.wait_state(finished.id, DONE);
    let running = fixture.enqueue(fixture.film("Running Film", &slow.url), "running.mkv");
    let running = fixture.wait(running.id, "partly transferred", |d| d.bytes_done > 10_000);

    let waiting = fixture.enqueue(
        fixture.film("Another Waiting Film", &slow.url),
        "waiting.mkv",
    );
    let removed = removals(&fixture);
    block(remove_source(&fixture.state(), fixture.source_id)).unwrap();
    assert!(!part_exists(&running));
    let mut announced = removed.lock().unwrap().clone();
    announced.sort();
    assert_eq!(
        announced,
        [running.id, waiting.id],
        "the kept one is not announced"
    );
    let left = downloads::list_downloads().unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(
        (left[0].id, left[0].state.as_str(), left[0].channel_id),
        (finished.id, DONE, None)
    );
    assert!(std::path::Path::new(&finished.path).exists());

    // it can still be played from the library
    let playing = block(playable(&fixture.state(), finished.id)).unwrap();
    assert_eq!(playing.state, DONE);
    // its file later disappears: playing it says so and marks the row
    std::fs::remove_file(&finished.path).unwrap();
    let error = block(playable(&fixture.state(), finished.id))
        .unwrap_err()
        .to_string();
    assert_eq!(error, "The downloaded file is no longer on this computer");
    assert_eq!(fixture.get(finished.id).state, MISSING);
    assert_eq!(fixture.states_seen(finished.id).last().unwrap(), "missing");
    // the file comes back (a drive is plugged in again)
    std::fs::write(&finished.path, b"back").unwrap();
    let back = block(playable(&fixture.state(), finished.id)).unwrap();
    assert_eq!(back.state, DONE);
    // an unfinished download cannot be played from the library
    let other_source = test_source("downloads-source-other");
    let mut channel = test_channel("Unfinished Film", &slow.url, other_source, 1);
    channel.stream_id = Some(31337);
    sql::do_tx(|tx| sql::insert_channel(tx, channel)).unwrap();
    let channel_id: i64 = sql::get_conn()
        .unwrap()
        .query_row(
            "SELECT id FROM channels WHERE source_id = ?1 AND stream_id = 31337",
            [other_source],
            |row| row.get(0),
        )
        .unwrap();
    let unfinished = fixture.enqueue(channel_id, "unfinished.mkv");
    let error = block(playable(&fixture.state(), unfinished.id))
        .unwrap_err()
        .to_string();
    assert_eq!(error, "This download is not finished yet");
    block(cancel(&fixture.state(), unfinished.id)).unwrap();
}

#[test]
fn response_headers_are_read_correctly() {
    assert_eq!(
        parse_content_range("bytes 100-199/200"),
        Some((100, Some(200)))
    );
    assert_eq!(parse_content_range("bytes 0-0/*"), Some((0, None)));
    assert_eq!(parse_content_range(" bytes 5-9/10 "), Some((5, Some(10))));
    assert_eq!(parse_content_range("items 1-2/3"), None);
    assert_eq!(parse_content_range("bytes */200"), None);
    assert_eq!(refusal(StatusCode::OK), None);
    assert_eq!(refusal(StatusCode::PARTIAL_CONTENT), None);
    for fatal in [400, 401, 403, 404, 410, 451] {
        let status = StatusCode::from_u16(fatal).unwrap();
        assert!(
            matches!(refusal(status), Some(Interrupted::Fatal(_))),
            "{fatal}"
        );
    }
    for retried in [408, 429, 500, 502, 503, 504] {
        let status = StatusCode::from_u16(retried).unwrap();
        assert!(
            matches!(refusal(status), Some(Interrupted::Retry(_))),
            "{retried}"
        );
    }
    assert_eq!(format_bytes(5 * 1024 * 1024), "5 MB");
    assert_eq!(format_bytes(100), "1 MB");
    assert_eq!(format_bytes(3 * 1024 * 1024 * 1024 / 2), "1.5 GB");
}

#[test]
fn the_file_manager_gets_the_path_as_one_argument() {
    use std::ffi::OsString;
    let odd = Path::new("/Films/It's a \"test\"; rm -rf $HOME & co.mkv");
    let args = |os: &str, select: bool| file_manager_command(os, odd, select);
    assert_eq!(
        args("macos", true),
        ("open".to_string(), vec![OsString::from("-R"), odd.into()])
    );
    assert_eq!(args("macos", false), ("open".to_string(), vec![odd.into()]));
    let mut selected = OsString::from("/select,");
    selected.push(odd);
    assert_eq!(
        args("windows", true),
        ("explorer".to_string(), vec![selected])
    );
    assert_eq!(
        args("windows", false),
        ("explorer".to_string(), vec![odd.into()])
    );
    // Linux has no portable "select": the containing folder is opened
    assert_eq!(
        args("linux", true),
        ("xdg-open".to_string(), vec![OsString::from("/Films")])
    );
    assert_eq!(
        args("linux", false),
        ("xdg-open".to_string(), vec![odd.into()])
    );
}

#[test]
fn revealing_shows_the_file_the_partial_file_or_the_folder() {
    let _guard = db_test();
    let fixture = fixture("reveal");
    block(engine(&fixture.state())).shut_down();
    let url = "http://127.0.0.1:9/movie/u/p/1.mkv";
    let queued = fixture.enqueue(fixture.film("Reveal Film", url), "reveal.mkv");
    // nothing on disk yet: the folder
    assert_eq!(
        reveal_target(&queued).unwrap(),
        (fixture.dir.clone(), false)
    );
    std::fs::write(queued.part_path(), b"half").unwrap();
    assert_eq!(reveal_target(&queued).unwrap(), (queued.part_path(), true));
    std::fs::write(&queued.path, b"all").unwrap();
    assert_eq!(
        reveal_target(&queued).unwrap(),
        (PathBuf::from(&queued.path), true)
    );

    LAUNCHED.lock().unwrap().clear();
    block(reveal(queued.id)).unwrap();
    let launched = LAUNCHED.lock().unwrap().clone();
    let expected = file_manager_command(std::env::consts::OS, Path::new(&queued.path), true);
    assert_eq!(launched, [expected]);
    assert!(block(reveal(987_654_321)).is_err());
    // its folder is gone altogether
    let mut lost = queued.clone();
    lost.path = fixture.path("no/such/folder/film.mkv");
    assert!(reveal_target(&lost).is_err());
}
