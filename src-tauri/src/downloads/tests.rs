//! Library tests run against an in-memory database: they never open the
//! app's pool. The queue itself is tested end to end in `engine_tests.rs`.

use super::*;
use rusqlite::{Connection, params};

fn db() -> Connection {
    let conn = sql::create_test_db();
    conn.execute(
        "INSERT INTO sources (id, name, source_type, enabled) VALUES (1, 'one', 2, 1), (2, 'two', 2, 1)",
        [],
    )
    .unwrap();
    conn
}

fn folder() -> PathBuf {
    std::env::temp_dir().join(format!("otv-dl-lib-{}", std::process::id()))
}

/// Inserts a film (`series_id` None) or an episode and returns its row id.
#[allow(clippy::too_many_arguments)]
fn channel(
    conn: &Connection,
    source_id: i64,
    name: &str,
    url: &str,
    media_type: u8,
    stream_id: Option<i64>,
    series_id: Option<i64>,
    season_id: Option<i64>,
    episode_num: Option<i64>,
) -> i64 {
    conn.execute(
        "INSERT INTO channels (name, url, media_type, source_id, stream_id, series_id, season_id, episode_num, image) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'http://img/x.png')",
        params![name, url, media_type, source_id, stream_id, series_id, season_id, episode_num],
    )
    .unwrap();
    conn.last_insert_rowid()
}

fn film(conn: &Connection, name: &str, stream_id: Option<i64>) -> i64 {
    let url = format!("http://host/movie/user/pass/{}.mkv", stream_id.unwrap_or(0));
    channel(conn, 1, name, &url, 1, stream_id, None, None, None)
}

/// A series (container row), one season, and `count` episodes.
fn series(conn: &Connection, series_id: i64, title: &str, count: i64) -> Vec<i64> {
    channel(
        conn,
        1,
        title,
        &series_id.to_string(),
        2,
        None,
        None,
        None,
        None,
    );
    conn.execute(
        "INSERT OR IGNORE INTO seasons (name, season_number, series_id, source_id) VALUES ('Season 2', 2, ?1, 1)",
        params![series_id],
    )
    .unwrap();
    let season_id: i64 = conn
        .query_row(
            "SELECT id FROM seasons WHERE series_id = ?1",
            params![series_id],
            |r| r.get(0),
        )
        .unwrap();
    (1..=count)
        .map(|n| {
            channel(
                conn,
                1,
                &format!("Episode {n}"),
                &format!("http://host/series/user/pass/{}.mp4", series_id * 100 + n),
                1,
                Some(series_id * 100 + n),
                Some(series_id),
                Some(season_id),
                Some(n),
            )
        })
        .collect()
}

fn add(conn: &Connection, channel_id: i64) -> Download {
    enqueue(conn, channel_id, None, &folder(), 1_000).unwrap()
}

fn file_name(download: &Download) -> String {
    Path::new(&download.path)
        .file_name()
        .unwrap()
        .to_string_lossy()
        .to_string()
}

#[test]
fn a_film_is_queued_with_everything_needed_to_show_and_resume_it() {
    let conn = db();
    let id = film(&conn, "EN - Joker: Folie à Deux? (2024)", Some(77));
    let download = add(&conn, id);
    assert_eq!(download.state, QUEUED);
    assert_eq!(download.kind, KIND_FILM);
    assert_eq!(download.source_id, 1);
    assert_eq!(download.channel_id, Some(id));
    assert_eq!(download.title, "EN - Joker: Folie à Deux? (2024)");
    assert_eq!(download.item_key, "77");
    assert_eq!(download.url, "http://host/movie/user/pass/77.mkv");
    assert_eq!(download.image.as_deref(), Some("http://img/x.png"));
    assert_eq!((download.bytes_done, download.bytes_total), (0, None));
    assert_eq!(download.created_at, 1_000);
    // characters a file system refuses are dropped; the extension is the stream's
    assert_eq!(file_name(&download), "EN - Joker Folie à Deux (2024).mkv");
    assert!(download.path.starts_with(&*folder().to_string_lossy()));
    assert!(download.series_title.is_none() && download.episode_num.is_none());
}

#[test]
fn the_interface_never_receives_the_stream_address() {
    let conn = db();
    let download = add(&conn, film(&conn, "Film", Some(5)));
    let json = serde_json::to_value(&download).unwrap();
    let text = json.to_string();
    assert!(
        !text.contains("user/pass") && !text.contains("http://host"),
        "{text}"
    );
    assert!(json.get("url").is_none() && json.get("item_key").is_none());
    // optional fields are left out rather than sent as null
    for absent in [
        "series_title",
        "bytes_total",
        "paused_reason",
        "error",
        "finished_at",
    ] {
        assert!(json.get(absent).is_none(), "{absent}");
    }
    assert_eq!(json["kind"], 1);
    assert_eq!(json["state"], "queued");
    assert_eq!(json["bytes_done"], 0);
}

#[test]
fn an_episode_keeps_its_series_season_and_number() {
    let conn = db();
    let episodes = series(&conn, 42, "The Wire", 3);
    let download = add(&conn, episodes[1]);
    assert_eq!(download.kind, KIND_EPISODE);
    assert_eq!(download.title, "Episode 2");
    assert_eq!(download.series_title.as_deref(), Some("The Wire"));
    assert_eq!(download.series_id, Some(42));
    assert_eq!(download.season_number, Some(2));
    assert_eq!(download.episode_num, Some(2));
    assert_eq!(file_name(&download), "The Wire - S02E02 - Episode 2.mp4");
}

#[test]
fn an_episode_of_an_unnumbered_season_has_no_season_number() {
    let conn = db();
    let episodes = series(&conn, 42, "The Wire", 1);
    conn.execute(
        "UPDATE seasons SET season_number = ?1 WHERE series_id = 42",
        params![sql::UNNUMBERED_SEASON],
    )
    .unwrap();
    let download = add(&conn, episodes[0]);
    assert_eq!(download.season_number, None);
    assert_eq!(
        download.series_id,
        Some(42),
        "the provider's series id, as on the episode row"
    );
    assert_eq!(file_name(&download), "The Wire - E01 - Episode 1.mp4");
}

#[test]
fn a_download_is_found_from_the_row_the_interface_holds() {
    let conn = db();
    let dir = folder().join("identity");
    let episodes = series(&conn, 42, "The Wire", 1);
    let path = finish_with_file(&conn, &add(&conn, episodes[0]), &dir);
    // `search` does not put series_id on an episode row
    let mut held = as_channel(&conn, episodes[0]);
    held.series_id = None;
    let mut changed = Vec::new();
    assert_eq!(
        offline(&conn, &held, &mut changed).unwrap().file,
        Some(path)
    );
    // a film with the same stream id is a different item
    let film_id = channel(
        &conn,
        1,
        "Film",
        "http://host/movie/u/p/4201.mkv",
        1,
        Some(4201),
        None,
        None,
        None,
    );
    assert_eq!(
        offline(&conn, &as_channel(&conn, film_id), &mut changed)
            .unwrap()
            .file,
        None
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn live_channels_and_containers_are_refused() {
    let conn = db();
    let live = channel(
        &conn,
        1,
        "US - ESPN",
        "http://host/live/u/p/1.ts",
        0,
        Some(1),
        None,
        None,
        None,
    );
    let container = channel(&conn, 1, "Some Series", "99", 2, None, None, None, None);
    let error = enqueue(&conn, live, None, &folder(), 0)
        .unwrap_err()
        .to_string();
    assert_eq!(error, "Live channels cannot be downloaded");
    assert!(enqueue(&conn, container, None, &folder(), 0).is_err());
    assert!(enqueue(&conn, 987_654, None, &folder(), 0).is_err());
    assert!(list(&conn).unwrap().is_empty());
}

#[test]
fn the_same_item_is_only_downloaded_once() {
    let conn = db();
    let id = film(&conn, "Film", Some(5));
    let first = add(&conn, id);
    assert_eq!(add(&conn, id).id, first.id);
    mark_done(&conn, first.id, 10, 2_000).unwrap();
    assert_eq!(
        add(&conn, id).state,
        DONE,
        "a finished download is returned as it is"
    );
    // a failed one is queued again by asking for it again
    set_state(&conn, first.id, FAILED, None, Some("boom")).unwrap();
    let again = add(&conn, id);
    assert_eq!((again.state.as_str(), again.error), (QUEUED, None));
    assert_eq!(list(&conn).unwrap().len(), 1);
}

#[test]
fn two_items_with_the_same_title_get_different_files() {
    let conn = db();
    let first = add(&conn, film(&conn, "Dune", Some(1)));
    let second = add(&conn, film(&conn, "Dune", Some(2)));
    assert_eq!(file_name(&first), "Dune.mkv");
    assert_eq!(file_name(&second), "Dune (2).mkv");
    // a file the user chose is used as it is, unless another download has it
    let third = film(&conn, "Dune", Some(3));
    let chosen = folder().join("my choice.mkv").to_string_lossy().to_string();
    assert_eq!(
        enqueue(&conn, third, Some(chosen.clone()), &folder(), 0)
            .unwrap()
            .path,
        chosen
    );
    let fourth = film(&conn, "Other", Some(4));
    assert!(enqueue(&conn, fourth, Some(chosen), &folder(), 0).is_err());
}

#[test]
fn file_names_survive_odd_titles_and_addresses() {
    assert_eq!(extension_of("http://h/movie/u/p/1.mkv"), "mkv");
    assert_eq!(extension_of("http://h/movie/u/p/1.mp4?token=a.b/c"), "mp4");
    assert_eq!(extension_of("http://h/get.php?id=1"), "mp4");
    assert_eq!(extension_of("http://h/movie/u/p/1.MKV"), "mkv");
    assert_eq!(extension_of("http://h/stream/1"), "mp4");
    assert_eq!(extension_of("http://h.example.com/stream"), "mp4");
    let item = |kind, title: &str, series: Option<&str>, season, episode| Item {
        source_id: 1,
        kind,
        item_key: "1".into(),
        title: title.into(),
        series_title: series.map(str::to_string),
        series_id: None,
        season_number: season,
        episode_num: episode,
        image: None,
        url: String::new(),
    };
    assert_eq!(file_stem(&item(1, "  ???  ", None, None, None)), "download");
    assert_eq!(file_stem(&item(1, "A/B: C", None, None, None)), "AB C");
    assert_eq!(
        file_stem(&item(3, "Pilot", Some("Lost"), Some(1), Some(1))),
        "Lost - S01E01 - Pilot"
    );
    assert_eq!(
        file_stem(&item(3, "Pilot", None, None, Some(7))),
        "E07 - Pilot"
    );
    assert_eq!(
        file_stem(&item(3, "Lost", Some("Lost"), Some(1), Some(2))),
        "Lost - S01E02"
    );
    assert_eq!(
        file_stem(&item(1, &"x".repeat(400), None, None, None)).len(),
        MAX_FILE_STEM
    );
}

#[test]
fn state_changes_follow_the_rules() {
    let conn = db();
    let id = add(&conn, film(&conn, "Film", Some(5))).id;
    let state = |conn: &Connection| {
        let d = get(conn, id).unwrap();
        (d.state, d.paused_reason, d.error)
    };
    // pause and resume
    assert_eq!(
        pause(&conn, id).unwrap().paused_reason.as_deref(),
        Some(REASON_USER)
    );
    assert!(
        runnable(&conn).unwrap().is_empty(),
        "a user pause is never lifted by the queue"
    );
    resume(&conn, id).unwrap();
    assert_eq!(state(&conn), (QUEUED.into(), None, None));
    // waiting for a playback is still runnable, and a user pause overrides it
    set_state(&conn, id, PAUSED, Some(REASON_WATCHING), None).unwrap();
    assert_eq!(runnable(&conn).unwrap().len(), 1);
    assert_eq!(
        pause(&conn, id).unwrap().paused_reason.as_deref(),
        Some(REASON_USER)
    );
    resume(&conn, id).unwrap();
    // failure and retry keep what was transferred
    set_progress(&conn, id, 500, Some(2_000)).unwrap();
    set_state(
        &conn,
        id,
        FAILED,
        None,
        Some("The provider stopped responding"),
    )
    .unwrap();
    assert_eq!(
        resume(&conn, id).unwrap().state,
        FAILED,
        "resume is only for paused downloads"
    );
    assert_eq!(pause(&conn, id).unwrap().state, FAILED);
    let retried = retry(&conn, id).unwrap();
    assert_eq!(
        (retried.state.as_str(), retried.error, retried.bytes_done),
        (QUEUED, None, 500)
    );
    // done
    let done = mark_done(&conn, id, 2_000, 3_000).unwrap();
    assert_eq!(
        (done.bytes_done, done.bytes_total, done.finished_at),
        (2_000, Some(2_000), Some(3_000))
    );
    assert_eq!(retry(&conn, id).unwrap().state, DONE);
    assert_eq!(pause(&conn, id).unwrap().state, DONE);
    // a missing file starts over
    set_state(&conn, id, MISSING, None, None).unwrap();
    let restarted = retry(&conn, id).unwrap();
    assert_eq!(
        (
            restarted.state.as_str(),
            restarted.bytes_done,
            restarted.finished_at
        ),
        (QUEUED, 0, None)
    );
    assert!(get(&conn, 999).is_err());
}

#[test]
fn the_queue_is_oldest_first_and_restored_after_a_restart() {
    let conn = db();
    let a = enqueue(&conn, film(&conn, "A", Some(1)), None, &folder(), 30)
        .unwrap()
        .id;
    let b = enqueue(&conn, film(&conn, "B", Some(2)), None, &folder(), 10)
        .unwrap()
        .id;
    let c = enqueue(&conn, film(&conn, "C", Some(3)), None, &folder(), 20)
        .unwrap()
        .id;
    let d = enqueue(&conn, film(&conn, "D", Some(4)), None, &folder(), 40)
        .unwrap()
        .id;
    let ids = |downloads: Vec<Download>| downloads.iter().map(|d| d.id).collect::<Vec<_>>();
    assert_eq!(ids(runnable(&conn).unwrap()), [b, c, a, d]);
    assert_eq!(
        ids(list(&conn).unwrap()),
        [d, a, c, b],
        "the list is newest first"
    );
    // what a previous run left behind
    set_state(&conn, a, DOWNLOADING, None, None).unwrap();
    set_state(&conn, b, PAUSED, Some(REASON_WATCHING), None).unwrap();
    set_state(&conn, c, PAUSED, Some(REASON_USER), None).unwrap();
    set_state(&conn, d, FAILED, None, Some("x")).unwrap();
    assert_eq!(requeue_interrupted(&conn).unwrap(), 2);
    let states: Vec<String> = [a, b, c, d]
        .iter()
        .map(|id| get(&conn, *id).unwrap().state)
        .collect();
    assert_eq!(states, [QUEUED, QUEUED, PAUSED, FAILED]);
    assert_eq!(
        get(&conn, c).unwrap().paused_reason.as_deref(),
        Some(REASON_USER)
    );
}

/// What a source refresh does: every channel row is deleted and re-created
/// with a new id. Episodes do not come back until their series is opened.
fn refresh(conn: &Connection, keep: &[(&str, Option<i64>)]) {
    conn.execute("DELETE FROM channels WHERE source_id = 1", [])
        .unwrap();
    // burn some ids so the new rows cannot reuse the old ones by accident
    for _ in 0..5 {
        film(conn, "filler", None);
    }
    conn.execute("DELETE FROM channels WHERE name = 'filler'", [])
        .unwrap();
    for (name, stream_id) in keep {
        film(conn, name, *stream_id);
    }
}

#[test]
fn downloads_follow_their_item_across_a_refresh() {
    let conn = db();
    let by_id = add(&conn, film(&conn, "Heat", Some(10)));
    let by_name = add(&conn, film(&conn, "Ronin", None));
    let gone = add(&conn, film(&conn, "Removed", Some(11)));
    let other_source = channel(
        &conn,
        2,
        "Heat",
        "http://b/movie/u/p/10.mkv",
        1,
        Some(10),
        None,
        None,
        None,
    );
    let other = enqueue(&conn, other_source, None, &folder(), 0).unwrap();
    assert_eq!(by_name.item_key, "n:Ronin");

    // the provider renamed "Heat"; its stream id is what identifies it
    refresh(
        &conn,
        &[("Heat (1995)", Some(10)), ("Ronin", None), ("24", Some(24))],
    );
    assert_eq!(relink_downloads(&conn, 1).unwrap(), 3);
    let new_id = |name: &str| -> i64 {
        conn.query_row(
            "SELECT id FROM channels WHERE name = ?1 AND source_id = 1",
            params![name],
            |r| r.get(0),
        )
        .unwrap()
    };
    assert_eq!(
        get(&conn, by_id.id).unwrap().channel_id,
        Some(new_id("Heat (1995)"))
    );
    assert_ne!(get(&conn, by_id.id).unwrap().channel_id, by_id.channel_id);
    assert_eq!(
        get(&conn, by_name.id).unwrap().channel_id,
        Some(new_id("Ronin"))
    );
    assert_eq!(get(&conn, gone.id).unwrap().channel_id, None);
    assert_eq!(
        get(&conn, gone.id).unwrap().title,
        "Removed",
        "the row stays usable"
    );
    // another source's download is not touched
    assert_eq!(get(&conn, other.id).unwrap().channel_id, Some(other_source));

    // the address to transfer from: the catalog's when linked, else the stored one
    conn.execute("UPDATE channels SET url = 'http://host/movie/user/NEWPASS/10.mkv' WHERE stream_id = 10 AND source_id = 1", []).unwrap();
    let linked = get(&conn, by_id.id).unwrap();
    assert_eq!(
        current_address(&conn, &linked).unwrap(),
        (
            "http://host/movie/user/NEWPASS/10.mkv".to_string(),
            linked.channel_id
        )
    );
    let unlinked = get(&conn, gone.id).unwrap();
    assert_eq!(
        current_address(&conn, &unlinked).unwrap(),
        (unlinked.url.clone(), None)
    );
    // a stale pointer at a row that now is something else is not trusted
    conn.execute(
        "UPDATE downloads SET channel_id = ?2 WHERE id = ?1",
        params![gone.id, new_id("24")],
    )
    .unwrap();
    let stale = get(&conn, gone.id).unwrap();
    assert_eq!(
        current_address(&conn, &stale).unwrap(),
        (stale.url.clone(), None)
    );
}

#[test]
fn an_episode_download_survives_until_its_series_is_fetched_again() {
    let conn = db();
    let episodes = series(&conn, 42, "The Wire", 3);
    let download = add(&conn, episodes[2]);
    let named = series(&conn, 43, "Other Show", 1);
    conn.execute(
        "UPDATE channels SET stream_id = NULL WHERE id = ?1",
        params![named[0]],
    )
    .unwrap();
    let by_name = add(&conn, named[0]);
    assert_eq!(by_name.item_key, "n:Episode 1");

    // refresh: the episodes are gone, the series containers are back
    refresh(&conn, &[]);
    relink_downloads(&conn, 1).unwrap();
    let kept = get(&conn, download.id).unwrap();
    assert_eq!(kept.channel_id, None);
    assert_eq!(
        (
            kept.series_title.as_deref(),
            kept.season_number,
            kept.episode_num,
            kept.title.as_str()
        ),
        (Some("The Wire"), Some(2), Some(3), "Episode 3")
    );
    assert!(!kept.url.is_empty(), "it can still be resumed and retried");

    // the user opens the series again: get_episodes re-creates the rows
    let again = series(&conn, 42, "The Wire", 3);
    relink_series(&conn, 1, 42).unwrap();
    assert_eq!(get(&conn, download.id).unwrap().channel_id, Some(again[2]));
    assert_eq!(
        get(&conn, by_name.id).unwrap().channel_id,
        None,
        "another series is left alone"
    );

    // an episode without a stream id is matched by name within its own series
    let other = series(&conn, 43, "Other Show", 1);
    conn.execute(
        "UPDATE channels SET stream_id = NULL WHERE id = ?1",
        params![other[0]],
    )
    .unwrap();
    relink_series(&conn, 1, 43).unwrap();
    assert_eq!(get(&conn, by_name.id).unwrap().channel_id, Some(other[0]));
    // and asking for it again finds the same download
    assert_eq!(add(&conn, again[2]).id, download.id);
}

#[test]
fn deleting_a_source_keeps_finished_downloads_only() {
    let conn = db();
    let done = add(&conn, film(&conn, "Done", Some(1)));
    let missing = add(&conn, film(&conn, "Missing", Some(2)));
    let queued = add(&conn, film(&conn, "Queued", Some(3)));
    let failed = add(&conn, film(&conn, "Failed", Some(4)));
    let other = channel(
        &conn,
        2,
        "Other",
        "http://b/1.mkv",
        1,
        Some(1),
        None,
        None,
        None,
    );
    let other = enqueue(&conn, other, None, &folder(), 0).unwrap();
    mark_done(&conn, done.id, 10, 1).unwrap();
    set_state(&conn, missing.id, MISSING, None, None).unwrap();
    set_state(&conn, failed.id, FAILED, None, Some("x")).unwrap();

    let removed: Vec<i64> = remove_source(&conn, 1)
        .unwrap()
        .iter()
        .map(|d| d.id)
        .collect();
    assert_eq!(removed, [queued.id, failed.id]);
    // kept rows leave the source: a new source given id 1 must not inherit them
    assert_eq!(get(&conn, done.id).unwrap().source_id, -done.id);
    assert_eq!(get(&conn, other.id).unwrap().source_id, 2);
    let left: Vec<(i64, Option<i64>)> = list(&conn)
        .unwrap()
        .iter()
        .map(|d| (d.id, d.channel_id))
        .collect();
    assert!(left.contains(&(done.id, None)) && left.contains(&(missing.id, None)));
    assert!(left.contains(&(other.id, other.channel_id)));
    assert_eq!(left.len(), 3);
}

fn as_channel(conn: &Connection, id: i64) -> Channel {
    conn.query_row(
        "SELECT id, name, url, media_type, source_id, stream_id, series_id, season_id, episode_num FROM channels WHERE id = ?1",
        params![id],
        |row| {
            Ok(Channel {
                id: row.get(0)?,
                name: row.get(1)?,
                url: row.get(2)?,
                group: None,
                image: None,
                media_type: row.get(3)?,
                source_id: row.get(4)?,
                series_id: row.get(6)?,
                group_id: None,
                favorite: false,
                stream_id: row.get(5)?,
                tv_archive: None,
                season_id: row.get(7)?,
                episode_num: row.get(8)?,
                hidden: Some(false),
                season_number: None,
            })
        },
    )
    .unwrap()
}

/// Marks `download` done with a real file behind it.
fn finish_with_file(conn: &Connection, download: &Download, dir: &Path) -> String {
    std::fs::create_dir_all(dir).unwrap();
    let path = dir
        .join(format!("{}.bin", download.id))
        .to_string_lossy()
        .to_string();
    std::fs::write(&path, b"video").unwrap();
    conn.execute(
        "UPDATE downloads SET path = ?2 WHERE id = ?1",
        params![download.id, path],
    )
    .unwrap();
    mark_done(conn, download.id, 5, 1).unwrap();
    path
}

#[test]
fn a_finished_download_is_played_from_its_file_until_the_file_is_gone() {
    let conn = db();
    let dir = folder().join("play");
    let id = film(&conn, "Heat", Some(10));
    let download = add(&conn, id);
    let mut changed = Vec::new();
    // not finished: streamed
    assert_eq!(
        offline(&conn, &as_channel(&conn, id), &mut changed).unwrap(),
        Offline::default()
    );
    let path = finish_with_file(&conn, &download, &dir);
    let found = offline(&conn, &as_channel(&conn, id), &mut changed).unwrap();
    assert_eq!(
        found,
        Offline {
            file: Some(path.clone()),
            next_episodes: None,
            all_local: true
        }
    );
    // found by identity: the channel row id changed in a refresh
    refresh(&conn, &[("Heat", Some(10))]);
    let new_id: i64 = conn
        .query_row("SELECT id FROM channels WHERE stream_id = 10", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(
        offline(&conn, &as_channel(&conn, new_id), &mut changed)
            .unwrap()
            .file,
        Some(path.clone())
    );
    assert!(changed.is_empty());

    // the user deleted the file behind our back
    std::fs::remove_file(&path).unwrap();
    assert_eq!(
        offline(&conn, &as_channel(&conn, new_id), &mut changed).unwrap(),
        Offline::default()
    );
    assert_eq!(get(&conn, download.id).unwrap().state, MISSING);
    assert_eq!(changed.len(), 1, "the interface is told");
    assert_eq!(changed[0].state, MISSING);
    // missing is not offered again
    changed.clear();
    assert_eq!(
        offline(&conn, &as_channel(&conn, new_id), &mut changed)
            .unwrap()
            .file,
        None
    );
    assert!(changed.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_episode_queue_mixes_local_files_and_streams() {
    let conn = db();
    let dir = folder().join("queue");
    let episodes = series(&conn, 42, "The Wire", 4);
    let first = finish_with_file(&conn, &add(&conn, episodes[0]), &dir);
    let third = finish_with_file(&conn, &add(&conn, episodes[2]), &dir);
    add(&conn, episodes[3]); // queued, not finished
    let mut changed = Vec::new();

    let found = offline(&conn, &as_channel(&conn, episodes[0]), &mut changed).unwrap();
    assert_eq!(found.file, Some(first));
    assert_eq!(
        found.next_episodes,
        Some(vec![
            "http://host/series/user/pass/4202.mp4".to_string(),
            third.clone(),
            "http://host/series/user/pass/4204.mp4".to_string(),
        ])
    );
    assert!(
        !found.all_local,
        "something is streamed, so a connection is needed"
    );

    // started from a streamed episode: later local ones are still used
    let from_second = offline(&conn, &as_channel(&conn, episodes[1]), &mut changed).unwrap();
    assert_eq!(from_second.file, None);
    assert_eq!(from_second.next_episodes.unwrap()[0], third);

    // the last downloaded episode with nothing streamed after it
    let fourth = finish_with_file(
        &conn,
        &get(&conn, add(&conn, episodes[3]).id).unwrap(),
        &dir,
    );
    let from_third = offline(&conn, &as_channel(&conn, episodes[2]), &mut changed).unwrap();
    assert_eq!(from_third.next_episodes, Some(vec![fourth]));
    assert!(from_third.all_local);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn used_space_counts_partial_and_finished_downloads() {
    let conn = db();
    let a = add(&conn, film(&conn, "A", Some(1)));
    let b = add(&conn, film(&conn, "B", Some(2)));
    let c = add(&conn, film(&conn, "C", Some(3)));
    assert_eq!(used_bytes(&conn).unwrap(), 0);
    mark_done(&conn, a.id, 1_000, 1).unwrap();
    set_progress(&conn, b.id, 250, Some(4_000)).unwrap();
    mark_done(&conn, c.id, 9_999, 1).unwrap();
    set_state(&conn, c.id, MISSING, None, None).unwrap();
    assert_eq!(used_bytes(&conn).unwrap(), 1_250);
    #[cfg(unix)]
    assert!(free_bytes(&std::env::temp_dir().join("does/not/exist/yet")).unwrap() > 0);
}

#[test]
fn migration_is_idempotent() {
    let conn = db();
    conn.execute_batch(MIGRATION).unwrap();
    let columns: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM pragma_table_info('downloads')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(columns, 20);
}
