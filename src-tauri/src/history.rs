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

/// Applies [`MIGRATION`] to `conn`. Only tests need this; the app goes through
/// the migration list in `sql.rs`.
#[cfg(test)]
fn apply_migration(conn: &rusqlite::Connection) -> anyhow::Result<()> {
    conn.execute_batch(MIGRATION)?;
    Ok(())
}

#[cfg(test)]
mod tests;
