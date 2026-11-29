//! Local watch history.
//!
//! Every play appends one row to `watch_events`. Play counts, last watched,
//! total watch time, time-of-day habits and the Home rows are all derived from
//! that log with plain SQL. Nothing here leaves the machine.
//!
//! `channels.id` is reassigned by every source refresh, so an event identifies
//! its item by a stable key instead: `(source_id, kind, item_key)`, where
//! `item_key` is the provider's stream id when there is one and the channel
//! name otherwise. `channel_id` is only a cached pointer; it is rebuilt by
//! [`relink_watch_events`] and never trusted without re-checking the key.

use crate::{log::log, sql};
use anyhow::Result;
use chrono::{DateTime, Datelike, Local, Timelike};
use rusqlite::{Connection, params};

const DAY: i64 = 86_400;
/// Events older than this are deleted at startup.
const KEEP_DAYS: i64 = 365;
/// A play that ended in an error this quickly never really started.
const FAILED_PLAY_MAX_SECS: i64 = 30;

/// Stable key of channel `c`: the provider's stream id, else the name.
const ITEM_KEY: &str = "COALESCE(CAST(c.stream_id AS TEXT), c.name)";
/// Kind of channel `c`: episodes are stored as movies with a `series_id`.
const ITEM_KIND: &str = "CASE WHEN c.series_id IS NOT NULL THEN 3 ELSE c.media_type END";

/// Schema for the watch history, applied as one migration step in `sql.rs`.
///
/// `kind`: 0 live, 1 movie, 3 episode (a series container is never played).
/// `local_slot`: weekday * 24 + hour in local time at the start of the play,
/// 0..=167 with 0 = Sunday. It is stored, not derived, so a later timezone or
/// DST change does not rewrite habits.
/// `position_secs` / `duration_secs` stay NULL until the player reports them.
pub const MIGRATION: &str = r#"
CREATE TABLE IF NOT EXISTS "watch_events" (
  "id"            INTEGER PRIMARY KEY,
  "source_id"     INTEGER NOT NULL,
  "kind"          INTEGER NOT NULL,
  "item_key"      TEXT    NOT NULL,
  "channel_id"    INTEGER,
  "name"          TEXT    NOT NULL,
  "series_id"     INTEGER,
  "season_number" INTEGER,
  "episode_num"   INTEGER,
  "started_at"    INTEGER NOT NULL,
  "local_slot"    INTEGER NOT NULL,
  "watched_secs"  INTEGER NOT NULL DEFAULT 0,
  "position_secs" REAL,
  "duration_secs" REAL
);
CREATE INDEX IF NOT EXISTS index_watch_events_item ON watch_events(source_id, kind, item_key, started_at);
CREATE INDEX IF NOT EXISTS index_watch_events_channel ON watch_events(channel_id);
CREATE INDEX IF NOT EXISTS index_watch_events_started ON watch_events(started_at);
CREATE INDEX IF NOT EXISTS index_channels_series_url ON channels(url) WHERE media_type = 2;
"#;

/// Weekday * 24 + hour of `time`, with 0 = Sunday.
fn local_slot(time: &DateTime<Local>) -> i64 {
    i64::from(time.weekday().num_days_from_sunday() * 24 + time.hour())
}

/// Records that `channel_id` started playing at `now` and returns the event
/// id, or `None` when the channel does not exist.
fn insert_event(
    conn: &Connection,
    channel_id: i64,
    now: i64,
    slot: i64,
) -> Result<Option<i64>> {
    let inserted = conn.execute(
        &format!(
            r#"
            INSERT INTO watch_events
              (source_id, kind, item_key, channel_id, name, series_id, season_number,
               episode_num, started_at, local_slot)
            SELECT c.source_id, {ITEM_KIND}, {ITEM_KEY}, c.id, COALESCE(c.name, ''),
                   c.series_id, s.season_number, c.episode_num, ?2, ?3
            FROM channels c
            LEFT JOIN seasons s ON s.id = c.season_id
            WHERE c.id = ?1 AND c.source_id IS NOT NULL AND {ITEM_KEY} IS NOT NULL
            "#
        ),
        params![channel_id, now, slot],
    )?;
    Ok((inserted == 1).then(|| conn.last_insert_rowid()))
}

/// Stores how long the play lasted. A play that failed within
/// [`FAILED_PLAY_MAX_SECS`] is removed instead, so a dead stream does not
/// count as watched.
fn close_event(conn: &Connection, event_id: i64, watched_secs: i64, failed: bool) -> Result<()> {
    if failed && watched_secs < FAILED_PLAY_MAX_SECS {
        conn.execute("DELETE FROM watch_events WHERE id = ?1", params![event_id])?;
    } else {
        conn.execute(
            "UPDATE watch_events SET watched_secs = ?2 WHERE id = ?1",
            params![event_id, watched_secs],
        )?;
    }
    Ok(())
}

fn prune_events(conn: &Connection, now: i64) -> Result<usize> {
    Ok(conn.execute(
        "DELETE FROM watch_events WHERE started_at < ?1",
        params![now - KEEP_DAYS * DAY],
    )?)
}

fn delete_events_of_source(conn: &Connection, source_id: i64) -> Result<usize> {
    Ok(conn.execute(
        "DELETE FROM watch_events WHERE source_id = ?1",
        params![source_id],
    )?)
}

/// Call right before the player is launched. Never fails the play: a history
/// error is logged and `None` is returned.
pub fn start_event(channel_id: Option<i64>) -> Option<i64> {
    let channel_id = channel_id?;
    let now = Local::now();
    sql::get_conn()
        .and_then(|conn| insert_event(&conn, channel_id, now.timestamp(), local_slot(&now)))
        .unwrap_or_else(|e| {
            log(format!("{:?}", e.context("Failed to record watch event")));
            None
        })
}

/// Call when the player has exited, with the wall-clock seconds it was open.
pub fn finish_event(event_id: Option<i64>, watched_secs: u64, failed: bool) {
    let Some(event_id) = event_id else { return };
    let watched_secs = i64::try_from(watched_secs).unwrap_or(i64::MAX);
    _ = sql::get_conn()
        .and_then(|conn| close_event(&conn, event_id, watched_secs, failed))
        .map_err(|e| log(format!("{:?}", e.context("Failed to close watch event"))));
}

/// Deletes events older than a year. Call once at startup.
pub fn prune() {
    _ = sql::get_conn()
        .and_then(|conn| prune_events(&conn, Local::now().timestamp()))
        .map_err(|e| log(format!("{:?}", e.context("Failed to prune watch events"))));
}

/// Deletes every event of a source that is being deleted.
pub fn delete_source_events(source_id: i64) -> Result<()> {
    delete_events_of_source(&*sql::get_conn()?, source_id)?;
    Ok(())
}

/// Applies [`MIGRATION`] to `conn`. Only tests need this; the app goes through
/// the migration list in `sql.rs`.
#[cfg(test)]
fn apply_migration(conn: &rusqlite::Connection) -> anyhow::Result<()> {
    conn.execute_batch(MIGRATION)?;
    Ok(())
}

#[cfg(test)]
mod tests;
