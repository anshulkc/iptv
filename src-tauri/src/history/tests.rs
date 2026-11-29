//! Tests run against an in-memory database. They never open the app's pool,
//! so they cannot touch a real `db.sqlite`.

use super::*;
use rusqlite::{Connection, params};

/// The tables the history code reads, as they look after the app's existing
/// migrations (taken from `sqlite_master` of a migrated database).
const BASE_SCHEMA: &str = r#"
CREATE TABLE "sources" (
  "id" INTEGER PRIMARY KEY, "name" varchar(100), "source_type" integer, "url" varchar(500),
  "username" varchar(100), "password" varchar(100), "enabled" integer DEFAULT 1,
  use_tvg_id integer, user_agent varchar(500), max_streams integer,
  stream_user_agent varchar(500), last_updated integer);
CREATE TABLE "channels" (
  "id" INTEGER PRIMARY KEY, "name" varchar(100), "image" varchar(500), "url" varchar(500),
  "media_type" integer, "source_id" integer, "favorite" integer, "series_id" integer,
  "group_id" integer, stream_id integer, last_watched integer, tv_archive integer,
  season_id INTEGER, episode_num INTEGER, hidden integer DEFAULT 0);
CREATE TABLE "groups" (
  "id" INTEGER PRIMARY KEY, "name" varchar(100), "image" varchar(500), "source_id" integer,
  media_type INTEGER, hidden integer DEFAULT 0);
CREATE TABLE "seasons" (
  "id" INTEGER PRIMARY KEY, "name" VARCHAR(50), "season_number" INTEGER, "series_id" INTEGER,
  "source_id" INTEGER, "image" varchar(200));
CREATE INDEX index_channel_name ON channels(name);
CREATE INDEX index_channel_favorite ON channels(favorite);
CREATE INDEX index_channel_series_id ON channels(series_id);
CREATE INDEX index_channel_group_id ON channels(group_id);
CREATE INDEX index_channel_media_type ON channels(media_type);
CREATE INDEX index_channels_stream_id ON channels(stream_id);
CREATE INDEX index_channels_season_id ON channels(season_id);
CREATE UNIQUE INDEX unique_seasons ON seasons(season_number, series_id, source_id);
"#;

fn db() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(BASE_SCHEMA).unwrap();
    apply_migration(&conn).unwrap();
    conn.execute(
        "INSERT INTO sources (id, name, source_type, enabled) VALUES (1, 'test', 2, 1)",
        [],
    )
    .unwrap();
    conn
}

#[test]
fn migration_applies_and_is_idempotent() {
    let conn = db();
    apply_migration(&conn).unwrap();
    let columns: Vec<String> = conn
        .prepare("SELECT name FROM pragma_table_info('watch_events')")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(columns.len(), 14);
    assert!(columns.contains(&"item_key".to_string()));
    let indexes: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name IN
             ('index_watch_events_item', 'index_watch_events_channel',
              'index_watch_events_started', 'index_channels_series_url')",
            params![],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(indexes, 4);
}

/// 2026-11-29 12:00:00 UTC, a Sunday.
const NOW: i64 = 1_796_040_000;

#[allow(clippy::too_many_arguments)]
fn add_channel(
    conn: &Connection,
    id: i64,
    name: &str,
    media_type: u8,
    stream_id: Option<i64>,
    group_id: Option<i64>,
    favorite: bool,
) {
    conn.execute(
        "INSERT INTO channels (id, name, url, media_type, source_id, favorite, group_id, stream_id, hidden)
         VALUES (?1, ?2, ?3, ?4, 1, ?5, ?6, ?7, 0)",
        params![id, name, format!("test://{id}"), media_type, favorite, group_id, stream_id],
    )
    .unwrap();
}

/// Adds season `season_number` of `series_id` with `episodes` episodes, ids
/// starting at `first_id`. Episodes have no stream id, as the importer stores them.
fn add_season(conn: &Connection, series_id: i64, season_number: i64, first_id: i64, episodes: i64) {
    conn.execute(
        "INSERT INTO seasons (name, season_number, series_id, source_id) VALUES ('s', ?1, ?2, 1)",
        params![season_number, series_id],
    )
    .unwrap();
    let season_id = conn.last_insert_rowid();
    for ep in 1..=episodes {
        conn.execute(
            "INSERT INTO channels (id, name, url, media_type, source_id, favorite, series_id, season_id, episode_num, hidden)
             VALUES (?1, ?2, ?3, 1, 1, 0, ?4, ?5, ?6, 0)",
            params![
                first_id + ep - 1,
                format!("Show {series_id} S{season_number:02}E{ep:02}"),
                format!("test://ep/{series_id}/{season_number}/{ep}"),
                series_id,
                season_id,
                ep
            ],
        )
        .unwrap();
    }
}

/// Records one finished play of `channel_id` and returns the event id.
fn watch(conn: &Connection, channel_id: i64, started_at: i64, slot: i64, secs: i64) -> i64 {
    let id = insert_event(conn, channel_id, started_at, slot)
        .unwrap()
        .expect("channel exists");
    close_event(conn, id, secs, false).unwrap();
    id
}

fn count(conn: &Connection, sql: &str) -> i64 {
    conn.query_row(sql, params![], |r| r.get(0)).unwrap()
}

#[test]
fn event_uses_stream_id_then_name_as_key() {
    let conn = db();
    add_channel(&conn, 10, "US - ESPN HD", 0, Some(555), None, false);
    add_channel(&conn, 11, "Local file", 1, None, None, false);
    add_season(&conn, 77, 2, 20, 3);
    watch(&conn, 10, NOW, 12, 600);
    watch(&conn, 11, NOW, 12, 600);
    watch(&conn, 21, NOW, 12, 600);
    let keys: Vec<String> = conn
        .prepare(
            "SELECT kind || '|' || item_key || '|' || COALESCE(series_id, '-') || '|' ||
                    COALESCE(season_number, '-') || '|' || COALESCE(episode_num, '-')
             FROM watch_events ORDER BY id",
        )
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        keys,
        ["0|555|-|-|-", "1|n:Local file|-|-|-", "3|n:Show 77 S02E02|77|2|2"]
    );
}

#[test]
fn unknown_channel_records_nothing() {
    let conn = db();
    assert_eq!(insert_event(&conn, 999, NOW, 0).unwrap(), None);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM watch_events"), 0);
}

#[test]
fn quick_failure_is_dropped_but_long_failure_is_kept() {
    let conn = db();
    add_channel(&conn, 10, "A", 0, Some(1), None, false);
    let quick = insert_event(&conn, 10, NOW, 0).unwrap().unwrap();
    close_event(&conn, quick, 3, true).unwrap();
    let long = insert_event(&conn, 10, NOW, 0).unwrap().unwrap();
    close_event(&conn, long, 3_000, true).unwrap();
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM watch_events"), 1);
    assert_eq!(count(&conn, "SELECT watched_secs FROM watch_events"), 3_000);
}

#[test]
fn prune_and_source_delete_remove_the_right_events() {
    let conn = db();
    add_channel(&conn, 10, "A", 0, Some(1), None, false);
    watch(&conn, 10, NOW - 400 * DAY, 0, 600);
    watch(&conn, 10, NOW - 10 * DAY, 0, 600);
    assert_eq!(prune_events(&conn, NOW).unwrap(), 1);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM watch_events"), 1);
    assert_eq!(delete_events_of_source(&conn, 2).unwrap(), 0);
    assert_eq!(delete_events_of_source(&conn, 1).unwrap(), 1);
}

#[test]
fn local_slot_is_weekday_times_24_plus_hour() {
    use chrono::TimeZone;
    // 2026-11-29 is a Sunday, 2026-12-05 a Saturday.
    let sunday = Local.with_ymd_and_hms(2026, 11, 29, 0, 30, 0).unwrap();
    let saturday = Local.with_ymd_and_hms(2026, 12, 5, 23, 59, 0).unwrap();
    assert_eq!(local_slot(&sunday), 0);
    assert_eq!(local_slot(&saturday), 167);
}

type ChannelRow = (i64, String, u8, Option<i64>, Option<i64>, bool);

/// What a refresh does to a source: every channel row is deleted and
/// re-inserted, so ids change. `rename` lets a test change names on the way.
fn refresh(conn: &Connection, id_shift: i64, rename: impl Fn(&str) -> String) {
    let rows: Vec<ChannelRow> = conn
        .prepare(
            "SELECT id, name, media_type, stream_id, group_id, favorite FROM channels
             WHERE series_id IS NULL ORDER BY id",
        )
        .unwrap()
        .query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect();
    conn.execute_batch("DELETE FROM channels; DELETE FROM seasons;").unwrap();
    for (id, name, media_type, stream_id, group_id, favorite) in rows {
        add_channel(conn, id + id_shift, &rename(&name), media_type, stream_id, group_id, favorite);
    }
}

fn linked_name(conn: &Connection, event_id: i64) -> Option<String> {
    conn.query_row(
        "SELECT c.name FROM watch_events e LEFT JOIN channels c ON c.id = e.channel_id WHERE e.id = ?1",
        params![event_id],
        |r| r.get(0),
    )
    .unwrap()
}

#[test]
fn relink_follows_stream_id_through_rename_and_new_ids() {
    let conn = db();
    add_channel(&conn, 10, "US - ESPN+ 001 : A @ B", 0, Some(555), None, false);
    add_channel(&conn, 11, "US - CNN HD", 0, Some(556), None, false);
    // Same stream id in another media type must not be confused with the live one.
    add_channel(&conn, 12, "Some movie", 1, Some(555), None, false);
    let espn = watch(&conn, 10, NOW, 0, 600);
    let cnn = watch(&conn, 11, NOW, 0, 600);
    let movie = watch(&conn, 12, NOW, 0, 600);

    refresh(&conn, 1_000, |name| name.replace("A @ B", "C @ D"));
    // Before relinking every cached pointer is dangling.
    assert_eq!(linked_name(&conn, espn), None);
    assert_eq!(relink_watch_events(&conn, 1).unwrap(), 3);

    assert_eq!(linked_name(&conn, espn).as_deref(), Some("US - ESPN+ 001 : C @ D"));
    assert_eq!(linked_name(&conn, cnn).as_deref(), Some("US - CNN HD"));
    assert_eq!(linked_name(&conn, movie).as_deref(), Some("Some movie"));
}

#[test]
fn relink_falls_back_to_name_and_clears_missing_items() {
    let conn = db();
    add_channel(&conn, 10, "M3U channel", 0, None, None, false);
    add_channel(&conn, 11, "Gone soon", 0, None, None, false);
    // A channel whose name is all digits must not match another row's stream id.
    add_channel(&conn, 12, "24", 0, None, None, false);
    add_channel(&conn, 13, "Other", 0, Some(24), None, false);
    let kept = watch(&conn, 10, NOW, 0, 600);
    let gone = watch(&conn, 11, NOW, 0, 600);
    let digits = watch(&conn, 12, NOW, 0, 600);

    refresh(&conn, 500, |name| name.to_string());
    conn.execute("DELETE FROM channels WHERE name = 'Gone soon'", []).unwrap();
    relink_watch_events(&conn, 1).unwrap();

    assert_eq!(linked_name(&conn, kept).as_deref(), Some("M3U channel"));
    assert_eq!(linked_name(&conn, gone), None);
    assert_eq!(linked_name(&conn, digits).as_deref(), Some("24"));
    // The event itself survives, so it links again if the item comes back.
    add_channel(&conn, 900, "Gone soon", 0, None, None, false);
    relink_watch_events(&conn, 1).unwrap();
    assert_eq!(linked_name(&conn, gone).as_deref(), Some("Gone soon"));
}

#[test]
fn relink_only_touches_the_given_source() {
    let conn = db();
    conn.execute("INSERT INTO sources (id, name, enabled) VALUES (2, 'other', 1)", []).unwrap();
    add_channel(&conn, 10, "A", 0, Some(1), None, false);
    conn.execute(
        "INSERT INTO channels (id, name, url, media_type, source_id, favorite, stream_id, hidden)
         VALUES (20, 'B', 'test://20', 0, 2, 0, 1, 0)",
        [],
    )
    .unwrap();
    let a = watch(&conn, 10, NOW, 0, 600);
    let b = watch(&conn, 20, NOW, 0, 600);
    assert_eq!(relink_watch_events(&conn, 2).unwrap(), 1);
    assert_eq!(linked_name(&conn, a).as_deref(), Some("A"));
    assert_eq!(linked_name(&conn, b).as_deref(), Some("B"));
}

#[test]
fn episodes_relink_by_name_within_their_series() {
    let conn = db();
    add_season(&conn, 77, 1, 100, 2);
    add_season(&conn, 78, 1, 200, 2);
    conn.execute("UPDATE channels SET name = 'Episode 1' WHERE episode_num = 1", []).unwrap();
    let event = watch(&conn, 200, NOW, 0, 600);
    // Episodes are wiped by a refresh and come back with new ids when the series is reopened.
    conn.execute_batch("DELETE FROM channels; DELETE FROM seasons;").unwrap();
    relink_watch_events(&conn, 1).unwrap();
    assert_eq!(linked_name(&conn, event), None);
    add_season(&conn, 77, 1, 300, 2);
    add_season(&conn, 78, 1, 400, 2);
    conn.execute("UPDATE channels SET name = 'Episode 1' WHERE episode_num = 1", []).unwrap();
    relink_watch_events(&conn, 1).unwrap();
    let id: i64 = conn
        .query_row("SELECT channel_id FROM watch_events WHERE id = ?1", params![event], |r| r.get(0))
        .unwrap();
    assert_eq!(id, 400);
}
