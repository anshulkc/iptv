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
