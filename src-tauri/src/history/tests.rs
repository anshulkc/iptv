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
              'index_watch_events_started', 'index_channels_series_url',
              'index_channels_group_count')",
            params![],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(indexes, 5);
}

/// 2026-11-29 12:00:00 UTC, a Sunday.
const NOW: i64 = 1_795_953_600;
const HOUR: i64 = 3_600;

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
        [
            "0|555|-|-|-",
            "1|n:Local file|-|-|-",
            "3|n:Show 77 S02E02|77|2|2"
        ]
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
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
            ))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect();
    conn.execute_batch("DELETE FROM channels; DELETE FROM seasons;")
        .unwrap();
    for (id, name, media_type, stream_id, group_id, favorite) in rows {
        add_channel(
            conn,
            id + id_shift,
            &rename(&name),
            media_type,
            stream_id,
            group_id,
            favorite,
        );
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
    add_channel(
        &conn,
        10,
        "US - ESPN+ 001 : A @ B",
        0,
        Some(555),
        None,
        false,
    );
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

    assert_eq!(
        linked_name(&conn, espn).as_deref(),
        Some("US - ESPN+ 001 : C @ D")
    );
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
    conn.execute("DELETE FROM channels WHERE name = 'Gone soon'", [])
        .unwrap();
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
    conn.execute(
        "INSERT INTO sources (id, name, enabled) VALUES (2, 'other', 1)",
        [],
    )
    .unwrap();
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
    conn.execute(
        "UPDATE channels SET name = 'Episode 1' WHERE episode_num = 1",
        [],
    )
    .unwrap();
    let event = watch(&conn, 200, NOW, 0, 600);
    // Episodes are wiped by a refresh and come back with new ids when the series is reopened.
    conn.execute_batch("DELETE FROM channels; DELETE FROM seasons;")
        .unwrap();
    relink_watch_events(&conn, 1).unwrap();
    assert_eq!(linked_name(&conn, event), None);
    add_season(&conn, 77, 1, 300, 2);
    add_season(&conn, 78, 1, 400, 2);
    conn.execute(
        "UPDATE channels SET name = 'Episode 1' WHERE episode_num = 1",
        [],
    )
    .unwrap();
    relink_watch_events(&conn, 1).unwrap();
    let id: i64 = conn
        .query_row(
            "SELECT channel_id FROM watch_events WHERE id = ?1",
            params![event],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(id, 400);
}

// ---------------------------------------------------------------- home rows

/// Sunday 20:00 local, expressed directly as a slot so tests do not depend on
/// the machine's timezone.
const SUNDAY_20: Clock = Clock {
    now: NOW,
    weekday: 0,
    hour: 20,
};

fn slot(weekday: i64, hour: i64) -> i64 {
    weekday * 24 + hour
}

fn add_group(conn: &Connection, id: i64, name: &str, media_type: u8) {
    conn.execute(
        "INSERT INTO groups (id, name, source_id, media_type, hidden) VALUES (?1, ?2, 1, ?3, 0)",
        params![id, name, media_type],
    )
    .unwrap();
}

/// Three live categories of ten channels each (ids 101..=110, 201.., 301..),
/// five movies (ids 401..=405) and series 77 (container id 500) with two
/// seasons of three episodes (ids 510..=512 and 520..=522).
fn library() -> Connection {
    let conn = db();
    for (group, name) in [(1, "News"), (2, "Sports"), (3, "Kids")] {
        add_group(&conn, group, name, 0);
        for n in 1..=10 {
            let id = group * 100 + n;
            add_channel(
                &conn,
                id,
                &format!("{name} {n:02}"),
                0,
                Some(id + 9_000),
                Some(group),
                false,
            );
        }
    }
    add_group(&conn, 4, "Movies", 1);
    for n in 1..=5 {
        add_channel(
            &conn,
            400 + n,
            &format!("Movie {n}"),
            1,
            Some(9_400 + n),
            Some(4),
            false,
        );
    }
    conn.execute(
        "INSERT INTO channels (id, name, url, media_type, source_id, favorite, hidden)
         VALUES (500, 'Show 77', '77', 2, 1, 0, 0)",
        [],
    )
    .unwrap();
    add_season(&conn, 77, 1, 510, 3);
    add_season(&conn, 77, 2, 520, 3);
    conn
}

/// Watches `channel_id` once a day for `days` days ending yesterday, at
/// `hour` local on whatever weekday that day is, for `secs` each time.
fn watch_daily(conn: &Connection, channel_id: i64, days: i64, hour: i64, secs: i64) {
    for d in 1..=days {
        // NOW is a Sunday (weekday 0), so d days earlier is weekday (7 - d % 7) % 7.
        let weekday = (7 - d % 7) % 7;
        watch(conn, channel_id, NOW - d * DAY, slot(weekday, hour), secs);
    }
}

fn row<'a>(rows: &'a [HomeRow], kind: &str) -> Option<&'a HomeRow> {
    rows.iter().find(|r| r.kind == kind)
}

fn ids(channels: &[Channel]) -> Vec<i64> {
    channels.iter().map(|c| c.id.unwrap()).collect()
}

#[test]
fn empty_history_gives_no_rows() {
    let conn = library();
    assert_eq!(home_rows(&conn, SUNDAY_20).unwrap(), vec![]);
}

#[test]
fn most_watched_ranks_recent_plays_above_old_and_ignores_zapping() {
    let conn = library();
    watch_daily(&conn, 101, 3, 20, 1_800); // 3 plays within 4 days: 300
    watch_daily(&conn, 102, 2, 20, 1_800); // 2 plays within 4 days: 200
    for d in 40..46 {
        watch(&conn, 103, NOW - d * DAY, 0, 1_800); // 6 old plays at 30: 180
    }
    for _ in 0..50 {
        watch(&conn, 104, NOW - HOUR, 0, 20); // zapping scores nothing
    }
    watch(&conn, 401, NOW - HOUR, 0, 6_000); // a movie is not a "most watched" channel
    let rows = home_rows(&conn, SUNDAY_20).unwrap();
    assert_eq!(
        ids(&row(&rows, "most_watched").unwrap().channels),
        [101, 102, 103]
    );
}

#[test]
fn most_watched_needs_three_channels() {
    let conn = library();
    watch_daily(&conn, 101, 3, 20, 1_800);
    watch_daily(&conn, 102, 3, 20, 1_800);
    assert!(row(&home_rows(&conn, SUNDAY_20).unwrap(), "most_watched").is_none());
}

#[test]
fn favorites_come_first_by_frecency_then_by_name() {
    let conn = library();
    conn.execute(
        "UPDATE channels SET favorite = 1 WHERE id IN (105, 201, 301, 500)",
        [],
    )
    .unwrap();
    watch_daily(&conn, 301, 2, 9, 1_800);
    watch_daily(&conn, 201, 5, 9, 1_800);
    let rows = home_rows(&conn, SUNDAY_20).unwrap();
    // 201 (most watched), 301, then unwatched ones by name: "News 05" < "Show 77".
    assert_eq!(
        ids(&row(&rows, "favorites").unwrap().channels),
        [201, 301, 105, 500]
    );
}

#[test]
fn usual_row_follows_the_hour_and_needs_two_days() {
    let conn = library();
    for id in [101, 102, 103] {
        watch_daily(&conn, id, 6, 20, 1_800);
    }
    watch_daily(&conn, 104, 6, 8, 1_800); // a morning habit
    watch(&conn, 105, NOW - DAY, slot(6, 20), 1_800); // one evening only
    watch_daily(&conn, 106, 6, 20, 120); // evening, but never for five minutes
    let evening = home_rows(&conn, SUNDAY_20).unwrap();
    let mut usual = ids(&row(&evening, "usual").unwrap().channels);
    usual.sort();
    assert_eq!(usual, [101, 102, 103]);

    let morning = Clock {
        hour: 8,
        ..SUNDAY_20
    };
    assert!(row(&home_rows(&conn, morning).unwrap(), "usual").is_none());
    // An adjacent hour still counts.
    let nine_pm = Clock {
        hour: 21,
        ..SUNDAY_20
    };
    assert!(row(&home_rows(&conn, nine_pm).unwrap(), "usual").is_some());
}

#[test]
fn usual_row_prefers_the_same_weekday() {
    let conn = library();
    // 101: two Sundays. 102: two Wednesdays. 103: two Saturdays (weekend, like Sunday).
    for (id, weekday, offsets) in [(101, 0, [7, 14]), (102, 3, [4, 11]), (103, 6, [1, 8])] {
        for d in offsets {
            watch(&conn, id, NOW - d * DAY, slot(weekday, 20), 1_800);
        }
    }
    let rows = home_rows(&conn, SUNDAY_20).unwrap();
    assert_eq!(ids(&row(&rows, "usual").unwrap().channels), [101, 103, 102]);
}

#[test]
fn category_rows_are_page_one_of_the_most_watched_groups() {
    let conn = library();
    watch_daily(&conn, 205, 5, 20, 1_800); // Sports
    watch_daily(&conn, 103, 2, 20, 1_800); // News
    conn.execute("UPDATE channels SET hidden = 1 WHERE id = 202", [])
        .unwrap();
    let rows = home_rows(&conn, SUNDAY_20).unwrap();
    let categories: Vec<&HomeRow> = rows.iter().filter(|r| r.kind == "category").collect();
    assert_eq!(categories.len(), 2);
    assert_eq!(categories[0].title, "Sports");
    assert_eq!(categories[0].group_id, Some(2));
    assert_eq!(categories[0].media_type, Some(0));
    assert_eq!(
        ids(&categories[0].channels),
        [201, 203, 204, 205, 206, 207, 208, 209, 210]
    );
    assert_eq!(categories[1].title, "News");
}

#[test]
fn hidden_groups_get_no_category_row() {
    let conn = library();
    watch_daily(&conn, 205, 5, 20, 1_800);
    conn.execute("UPDATE groups SET hidden = 1 WHERE id = 2", [])
        .unwrap();
    assert!(row(&home_rows(&conn, SUNDAY_20).unwrap(), "category").is_none());
}

fn continue_row(conn: &Connection) -> Vec<(i64, &'static str)> {
    let rows = home_rows(conn, SUNDAY_20).unwrap();
    match row(&rows, "continue") {
        None => vec![],
        Some(r) => {
            let progress = r.progress.as_ref().unwrap();
            assert_eq!(progress.len(), r.channels.len());
            ids(&r.channels)
                .into_iter()
                .zip(progress.iter().map(|p| p.action))
                .collect()
        }
    }
}

#[test]
fn continue_offers_unfinished_movies_newest_first() {
    let conn = library();
    watch(&conn, 401, NOW - 3 * DAY, 0, 1_500); // 25 minutes in
    watch(&conn, 402, NOW - 2 * DAY, 0, 7_000); // watched to the end
    watch(&conn, 403, NOW - DAY, 0, 40); // sampled
    watch(&conn, 404, NOW - HOUR, 0, 900);
    watch(&conn, 405, NOW - 200 * DAY, 0, 900); // too long ago
    assert_eq!(continue_row(&conn), [(404, "resume"), (401, "resume")]);
}

#[test]
fn continue_adds_up_a_movie_watched_in_two_sittings() {
    let conn = library();
    watch(&conn, 401, NOW - 2 * DAY, 0, 3_000);
    watch(&conn, 401, NOW - DAY, 0, 3_000);
    // 100 minutes in total: treated as finished.
    assert_eq!(continue_row(&conn), []);
}

#[test]
fn continue_uses_player_position_when_known() {
    let conn = library();
    let done = watch(&conn, 401, NOW - DAY, 0, 300);
    let underway = watch(&conn, 402, NOW - HOUR, 0, 9_000);
    conn.execute(
        "UPDATE watch_events SET position_secs = 5800, duration_secs = 6000 WHERE id = ?1",
        params![done],
    )
    .unwrap();
    conn.execute(
        "UPDATE watch_events SET position_secs = 1200, duration_secs = 6000 WHERE id = ?1",
        params![underway],
    )
    .unwrap();
    assert_eq!(continue_row(&conn), [(402, "resume")]);
    let rows = home_rows(&conn, SUNDAY_20).unwrap();
    let progress = &row(&rows, "continue").unwrap().progress.as_ref().unwrap()[0];
    assert_eq!(progress.last_name, "Movie 2");
    assert_eq!(progress.position_secs, Some(1200.0));
    assert_eq!(progress.duration_secs, Some(6000.0));
    assert_eq!(progress.last_watched, NOW - HOUR);
}

#[test]
fn continue_moves_through_a_series() {
    let conn = library();
    watch(&conn, 510, NOW - 3 * DAY, 0, 2_600);
    assert_eq!(continue_row(&conn), [(511, "next")]);
    watch(&conn, 511, NOW - 2 * DAY, 0, 600); // ten minutes into episode 2
    assert_eq!(continue_row(&conn), [(511, "resume")]);
    watch(&conn, 511, NOW - 2 * DAY + HOUR, 0, 2_000);
    watch(&conn, 512, NOW - DAY, 0, 2_600); // last episode of season 1
    assert_eq!(continue_row(&conn), [(520, "next")]);
    watch(&conn, 522, NOW - HOUR, 0, 2_600); // last episode of the series
    assert_eq!(continue_row(&conn), []);
}

#[test]
fn continue_falls_back_to_the_series_when_episodes_were_wiped() {
    let conn = library();
    watch(&conn, 511, NOW - DAY, 0, 2_600);
    conn.execute_batch("DELETE FROM channels WHERE series_id IS NOT NULL; DELETE FROM seasons;")
        .unwrap();
    relink_watch_events(&conn, 1).unwrap();
    assert_eq!(continue_row(&conn), [(500, "open_series")]);

    // The series is opened again: episodes return with new ids.
    add_season(&conn, 77, 1, 610, 3);
    add_season(&conn, 77, 2, 620, 3);
    relink(
        &conn,
        "kind = 3 AND channel_id IS NULL AND started_at >= ?1",
        0,
    )
    .unwrap();
    assert_eq!(continue_row(&conn), [(612, "next")]);
}

#[test]
fn dangling_pointers_never_show_another_channel() {
    let conn = library();
    for id in [101, 102, 103] {
        watch_daily(&conn, id, 6, 20, 1_800);
    }
    watch(&conn, 401, NOW - HOUR, 0, 900);
    // A refresh that shifts every id by one, with no relink afterwards: the
    // cached pointers now land on neighbouring channels.
    refresh(&conn, 1, |name| name.to_string());
    assert_eq!(home_rows(&conn, SUNDAY_20).unwrap(), vec![]);

    relink_watch_events(&conn, 1).unwrap();
    let rows = home_rows(&conn, SUNDAY_20).unwrap();
    assert_eq!(ids(&row(&rows, "most_watched").unwrap().channels).len(), 3);
    assert!(
        ids(&row(&rows, "most_watched").unwrap().channels)
            .iter()
            .all(|id| [102, 103, 104].contains(id))
    );
    assert_eq!(continue_row(&conn), [(402, "resume")]);
}

#[test]
fn hidden_channels_and_disabled_sources_are_left_out() {
    let conn = library();
    for id in [101, 102, 103, 104] {
        watch_daily(&conn, id, 6, 20, 1_800);
    }
    watch(&conn, 401, NOW - HOUR, 0, 900);
    conn.execute("UPDATE channels SET hidden = 1 WHERE id = 101", [])
        .unwrap();
    let rows = home_rows(&conn, SUNDAY_20).unwrap();
    assert!(!ids(&row(&rows, "most_watched").unwrap().channels).contains(&101));
    assert!(!ids(&row(&rows, "usual").unwrap().channels).contains(&101));

    conn.execute("UPDATE sources SET enabled = 0", []).unwrap();
    assert_eq!(home_rows(&conn, SUNDAY_20).unwrap(), vec![]);
}

#[test]
fn rows_come_in_display_order_and_serialize_for_the_frontend() {
    let conn = library();
    conn.execute("UPDATE channels SET favorite = 1 WHERE id = 301", [])
        .unwrap();
    for id in [101, 102, 103] {
        watch_daily(&conn, id, 6, 20, 1_800);
    }
    watch(&conn, 401, NOW - HOUR, 0, 900);
    let rows = home_rows(&conn, SUNDAY_20).unwrap();
    let kinds: Vec<&str> = rows.iter().map(|r| r.kind).collect();
    assert_eq!(
        kinds,
        [
            "continue",
            "favorites",
            "usual",
            "most_watched",
            "category",
            "category"
        ]
    );

    let json = serde_json::to_value(&rows).unwrap();
    assert_eq!(json[0]["progress"][0]["action"], "resume");
    assert_eq!(json[0]["channels"][0]["name"], "Movie 1");
    assert!(json[1].get("progress").is_none());
    assert!(json[1].get("group_id").is_none());
    assert_eq!(json[4]["group_id"], 1);
    assert_eq!(json[4]["title"], "News");
}

// ---------------------------------------------------------------- category counts

fn counts(conn: &Connection) -> Vec<(i64, u8, i64)> {
    category_counts(conn)
        .unwrap()
        .into_iter()
        .map(|c| (c.group_id, c.media_type, c.count))
        .collect()
}

#[test]
fn category_counts_are_per_group_and_media_type() {
    let conn = library();
    assert_eq!(
        counts(&conn),
        [(1, 0, 10), (2, 0, 10), (3, 0, 10), (4, 1, 5)]
    );
    // A group that mixes media types (an M3U playlist can) gets one entry per type.
    add_channel(&conn, 901, "A film in News", 1, None, Some(1), false);
    add_channel(&conn, 902, "Another", 1, None, Some(1), false);
    assert_eq!(counts(&conn)[..2], [(1, 0, 10), (1, 1, 2)]);
}

#[test]
fn category_counts_skip_hidden_unplayable_and_disabled() {
    let conn = library();
    conn.execute("UPDATE channels SET hidden = 1 WHERE id IN (101, 102)", [])
        .unwrap();
    conn.execute("UPDATE channels SET url = NULL WHERE id = 103", [])
        .unwrap();
    conn.execute("UPDATE channels SET hidden = 1 WHERE group_id = 3", [])
        .unwrap();
    conn.execute("UPDATE groups SET hidden = 1 WHERE id = 2", [])
        .unwrap();
    assert_eq!(counts(&conn), [(1, 0, 7), (4, 1, 5)]);
    // Episodes belong to no group and are never counted.
    assert_eq!(
        count(
            &conn,
            "SELECT COUNT(*) FROM channels WHERE series_id IS NOT NULL"
        ),
        6
    );

    conn.execute("UPDATE sources SET enabled = 0", []).unwrap();
    assert_eq!(counts(&conn), []);
}

#[test]
fn category_counts_serialize_for_the_frontend() {
    let conn = library();
    let json = serde_json::to_value(category_counts(&conn).unwrap()).unwrap();
    assert_eq!(
        json[3],
        serde_json::json!({ "group_id": 4, "media_type": 1, "count": 5 })
    );
}

// ---------------------------------------------------------------- privacy

#[test]
fn clearing_history_removes_every_event() {
    let conn = library();
    watch_daily(&conn, 101, 5, 20, 1_800);
    watch(&conn, 401, NOW - HOUR, 0, 900);
    assert_eq!(delete_all_events(&conn).unwrap(), 6);
    assert_eq!(home_rows(&conn, SUNDAY_20).unwrap(), vec![]);
}

#[test]
fn removing_a_channel_removes_only_its_events() {
    let conn = library();
    for id in [101, 102, 103, 104] {
        watch_daily(&conn, id, 6, 20, 1_800);
    }
    watch(&conn, 401, NOW - HOUR, 0, 900);
    watch(&conn, 402, NOW - 2 * HOUR, 0, 900);
    assert_eq!(delete_events_of_channel(&conn, 101).unwrap(), 6);
    assert_eq!(delete_events_of_channel(&conn, 401).unwrap(), 1);
    assert_eq!(delete_events_of_channel(&conn, 999).unwrap(), 0);

    let rows = home_rows(&conn, SUNDAY_20).unwrap();
    assert_eq!(ids(&row(&rows, "most_watched").unwrap().channels).len(), 3);
    assert!(!ids(&row(&rows, "most_watched").unwrap().channels).contains(&101));
    assert_eq!(continue_row(&conn), [(402, "resume")]);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM watch_events"), 19);
}

#[test]
fn removing_works_after_a_refresh_without_relink() {
    let conn = library();
    watch(&conn, 401, NOW - HOUR, 0, 900);
    refresh(&conn, 50, |name| name.to_string());
    // The event's cached pointer is stale; the stable key still finds it.
    assert_eq!(delete_events_of_channel(&conn, 451).unwrap(), 1);
}

#[test]
fn removing_an_episode_or_its_series_forgets_the_whole_series() {
    let conn = library();
    watch(&conn, 510, NOW - 2 * DAY, 0, 2_600);
    watch(&conn, 511, NOW - DAY, 0, 2_600);
    watch(&conn, 401, NOW - HOUR, 0, 900);
    // Continue watching shows episode 3, which was never played itself.
    assert_eq!(continue_row(&conn), [(401, "resume"), (512, "next")]);
    assert_eq!(delete_events_of_channel(&conn, 512).unwrap(), 2);
    assert_eq!(continue_row(&conn), [(401, "resume")]);

    watch(&conn, 510, NOW - DAY, 0, 2_600);
    // Through the series tile, as shown when the episodes are not loaded.
    assert_eq!(delete_events_of_channel(&conn, 500).unwrap(), 1);
    assert_eq!(continue_row(&conn), [(401, "resume")]);
}

// ---------------------------------------------------------------- timings

/// Timings on a real-sized library. Ignored by default: point
/// `OTV_HISTORY_BENCH_DB` at a throwaway COPY of a `db.sqlite` (the file is
/// modified) and run
/// `cargo test --release history::tests::bench -- --ignored --nocapture`.
/// `OTV_HISTORY_BENCH_DAYS` (default 180) and `OTV_HISTORY_BENCH_SCALE`
/// (default 1) size the synthetic history. Prints counts and times only.
#[test]
#[ignore]
fn bench_on_a_database_copy() {
    use std::time::Instant;
    let Ok(path) = std::env::var("OTV_HISTORY_BENCH_DB") else {
        eprintln!("OTV_HISTORY_BENCH_DB not set, skipping");
        return;
    };
    let var = |name: &str, default: i64| {
        std::env::var(name)
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(default)
    };
    let (days, scale) = (
        var("OTV_HISTORY_BENCH_DAYS", 180),
        var("OTV_HISTORY_BENCH_SCALE", 1),
    );
    let conn = Connection::open(&path).unwrap();
    let sqlite: String = conn
        .query_row("SELECT sqlite_version()", [], |r| r.get(0))
        .unwrap();
    let channels = count(&conn, "SELECT COUNT(*) FROM channels");

    let t = Instant::now();
    apply_migration(&conn).unwrap();
    eprintln!(
        "sqlite {sqlite}, {channels} channels; migration {:.1} ms",
        t.elapsed().as_secs_f64() * 1e3
    );

    let pick = |sql: &str| -> Vec<i64> {
        conn.prepare(sql)
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    let source: i64 = conn
        .query_row(
            "SELECT source_id FROM channels GROUP BY 1 ORDER BY COUNT(*) DESC LIMIT 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let live = pick(&format!(
        "SELECT id FROM channels WHERE media_type = 0 AND source_id = {source} AND name NOT LIKE '#%' AND id % 97 = 3 LIMIT 150"
    ));
    let movies = pick(&format!(
        "SELECT id FROM channels WHERE media_type = 1 AND series_id IS NULL AND source_id = {source} AND id % 997 = 5 LIMIT 80"
    ));
    let series = pick(&format!(
        "SELECT CAST(url AS INTEGER) FROM channels WHERE media_type = 2 AND source_id = {source} AND id % 4001 = 9 LIMIT 4"
    ));
    assert!(
        live.len() >= 30 && movies.len() >= 10,
        "library too small for the benchmark"
    );

    // Deterministic pseudo-random numbers; no extra crate needed.
    let mut seed: u64 = 7;
    let mut rnd = move |n: i64| -> i64 {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((seed >> 33) % n as u64) as i64
    };
    let now = NOW;
    conn.execute_batch("BEGIN").unwrap();
    conn.execute("DELETE FROM watch_events", []).unwrap();
    conn.execute("UPDATE channels SET favorite = 0", [])
        .unwrap();
    let mut episodes = Vec::new();
    for (i, series_id) in series.iter().enumerate() {
        for season in 1..=2 {
            conn.execute(
                "DELETE FROM seasons WHERE series_id = ?1 AND season_number = ?2",
                params![series_id, season],
            )
            .unwrap();
            conn.execute("INSERT INTO seasons (name, season_number, series_id, source_id) VALUES ('bench', ?1, ?2, ?3)", params![season, series_id, source]).unwrap();
            let season_id = conn.last_insert_rowid();
            for ep in 1..=8 {
                conn.execute(
                    "INSERT INTO channels (name, url, media_type, source_id, favorite, series_id, season_id, episode_num, hidden)
                     VALUES (?1, ?2, 1, ?3, 0, ?4, ?5, ?6, 0)",
                    params![format!("bench {i} S{season}E{ep}"), format!("bench://{series_id}/{season}/{ep}"), source, series_id, season_id, ep],
                ).unwrap();
                episodes.push(conn.last_insert_rowid());
            }
        }
    }
    for id in live.iter().take(15).chain(movies.iter().take(10)) {
        conn.execute(
            "UPDATE channels SET favorite = 1 WHERE id = ?1",
            params![id],
        )
        .unwrap();
    }
    let habit: Vec<(i64, i64)> = live
        .iter()
        .take(25)
        .map(|id| (*id, [7, 8, 12, 18, 19, 20, 21, 22][rnd(8) as usize]))
        .collect();
    let mut next_episode = 0;
    for d in (1..=days).rev() {
        let weekday = (7 - d % 7) % 7;
        for (id, hour) in &habit {
            if rnd(100) < 18 * scale {
                let hour = hour + rnd(3) - 1;
                watch(
                    &conn,
                    *id,
                    now - d * DAY + hour * HOUR,
                    slot(weekday, hour),
                    300 + rnd(6_900),
                );
            }
        }
        for _ in 0..rnd(3 * scale + 1) {
            watch(
                &conn,
                live[25 + rnd(live.len() as i64 - 25) as usize],
                now - d * DAY + rnd(DAY),
                slot(weekday, rnd(24)),
                5 + rnd(900),
            );
        }
        if rnd(100) < 30 * scale {
            watch(
                &conn,
                movies[rnd(movies.len() as i64) as usize],
                now - d * DAY + rnd(DAY),
                slot(weekday, 21),
                600 + rnd(7_000),
            );
        }
        if rnd(100) < 40 && next_episode < episodes.len() {
            watch(
                &conn,
                episodes[next_episode],
                now - d * DAY + rnd(DAY),
                slot(weekday, 22),
                2_600,
            );
            next_episode += 1;
        }
    }
    // No ANALYZE here on purpose: after the migration the app's statistics
    // are stale too, and the queries must stay fast in that state.
    conn.execute_batch("COMMIT").unwrap();
    let events = count(&conn, "SELECT COUNT(*) FROM watch_events");
    let items = count(
        &conn,
        "SELECT COUNT(*) FROM (SELECT DISTINCT source_id, kind, item_key FROM watch_events)",
    );
    eprintln!("{events} events over {days} days, {items} distinct items");

    drop(conn);
    let conn = Connection::open(&path).unwrap();
    let clock = Clock {
        now,
        weekday: 0,
        hour: 20,
    };
    let median = |f: &dyn Fn() -> usize| -> (f64, usize) {
        let mut times = Vec::new();
        let mut n = 0;
        for _ in 0..31 {
            let t = Instant::now();
            n = f();
            times.push(t.elapsed().as_secs_f64() * 1e3);
        }
        times.sort_by(|a, b| a.partial_cmp(b).unwrap());
        (times[15], n)
    };
    let report =
        |name: &str, (ms, n): (f64, usize)| eprintln!("{name:<34} median {ms:>8.3} ms   {n} items");
    report(
        "continue watching",
        median(&|| continue_watching(&conn, clock).unwrap().0.len()),
    );
    report(
        "favorites by frecency",
        median(&|| favorites(&conn, clock).unwrap().len()),
    );
    report(
        "usually on at this time",
        median(&|| usually_on_now(&conn, clock).unwrap().len()),
    );
    report(
        "most watched",
        median(&|| most_watched(&conn, clock).unwrap().len()),
    );
    report(
        "top categories + page 1 each",
        median(&|| {
            top_categories(&conn, clock)
                .unwrap()
                .iter()
                .map(|r| r.channels.len())
                .sum()
        }),
    );
    report(
        "home_rows (everything)",
        median(&|| home_rows(&conn, clock).unwrap().len()),
    );
    report(
        "relink unlinked episodes (no-op)",
        median(&|| {
            relink(
                &conn,
                "kind = 3 AND channel_id IS NULL AND started_at >= ?1",
                now - CONTINUE_DAYS * DAY,
            )
            .unwrap()
        }),
    );
    report(
        "category_counts",
        median(&|| category_counts(&conn).unwrap().len()),
    );
    let kinds: Vec<&str> = home_rows(&conn, clock)
        .unwrap()
        .iter()
        .map(|r| r.kind)
        .collect();
    eprintln!("rows returned: {kinds:?}");

    let t = Instant::now();
    let relinked = relink_watch_events(&conn, source).unwrap();
    eprintln!(
        "relink_watch_events: {relinked} events in {:.1} ms",
        t.elapsed().as_secs_f64() * 1e3
    );
    let unlinked = count(
        &conn,
        "SELECT COUNT(*) FROM watch_events WHERE channel_id IS NULL",
    );
    eprintln!("unlinked after relink: {unlinked}");
}
