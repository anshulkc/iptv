//! Local watch history.
//!
//! Every play appends one row to `watch_events`. Play counts, last watched,
//! total watch time, time-of-day habits and the Home rows are all derived from
//! that log with plain SQL. Nothing here leaves the machine.
//!
//! `channels.id` is reassigned by every source refresh, so an event identifies
//! its item by a stable key instead: `(source_id, kind, item_key)`, where
//! `item_key` is the provider's stream id when there is one and `n:` followed
//! by the channel name otherwise. `channel_id` is only a cached pointer; it is rebuilt by
//! [`relink_watch_events`] and never trusted without re-checking the key.

use crate::{log::log, sql, types::Channel};
use anyhow::Result;
use chrono::{DateTime, Datelike, Local, Timelike};
use rusqlite::{Connection, OptionalExtension, Row, ToSql, params};
use serde::Serialize;

const DAY: i64 = 86_400;
/// Events older than this are deleted at startup.
const KEEP_DAYS: i64 = 365;
/// A play that ended in an error this quickly never really started.
const FAILED_PLAY_MAX_SECS: i64 = 30;

/// Continue watching looks this far back.
const CONTINUE_DAYS: i64 = 90;
/// "Usually on at this time" looks this far back.
const HABIT_DAYS: i64 = 60;
/// Below this much watch time an item was only sampled, not started.
const RESUME_MIN_SECS: i64 = 120;
/// Without a known duration, a movie watched longer than this in total is
/// treated as finished, and so is an episode watched longer than
/// [`EPISODE_DONE_SECS`]. These are guesses that only apply until the player
/// reports `position_secs` and `duration_secs`.
const MOVIE_DONE_SECS: i64 = 90 * 60;
const EPISODE_DONE_SECS: i64 = 20 * 60;
/// With a known duration, an item is finished past this fraction.
const DONE_FRACTION: f64 = 0.92;
/// Rows with fewer channels than this are left out (Continue watching and
/// Favorites are shown from one item up).
const MIN_ROW_ITEMS: usize = 3;
/// Same as `PAGE_SIZE` in `sql.rs`, so a category row is exactly page 1 of
/// that category and the frontend can keep paging with `search`.
const CATEGORY_PAGE: i64 = 36;
const TOP_CATEGORIES: i64 = 3;

// The app runs ANALYZE right after an import, when no channel is a favorite
// and no episode exists yet. The statistics therefore claim that the
// `favorite`, `series_id` and `season_id` indexes are useless, and the planner
// falls back to scanning all channels (measured: 90 ms instead of under 1 ms).
// The queries below name their index with INDEXED BY for that reason.

/// Channel `c` may be shown: not hidden, playable, from an enabled source.
const VISIBLE: &str = "c.hidden = 0 AND c.url IS NOT NULL \
     AND c.source_id IN (SELECT id FROM sources WHERE enabled = 1)";

/// Stable key of channel `c`: the provider's stream id as text, else the name
/// prefixed with `n:` so a channel called "24" cannot be mistaken for stream 24.
const ITEM_KEY: &str = "COALESCE(CAST(c.stream_id AS TEXT), 'n:' || c.name)";
/// Kind of channel `c`: episodes are stored as movies with a `series_id`.
const ITEM_KIND: &str = "CASE WHEN c.series_id IS NOT NULL THEN 3 ELSE c.media_type END";

/// Schema for the watch history, applied as one migration step in `sql.rs`.
///
/// `kind`: 0 live, 1 movie, 3 episode (a series container is never played).
/// `item_key`: the stream id as text, or `n:` + name when there is none.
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
CREATE INDEX IF NOT EXISTS index_channels_group_count ON channels(group_id, media_type, hidden) WHERE url IS NOT NULL;
"#;

/// Weekday * 24 + hour of `time`, with 0 = Sunday.
fn local_slot(time: &DateTime<Local>) -> i64 {
    i64::from(time.weekday().num_days_from_sunday() * 24 + time.hour())
}

/// Records that `channel_id` started playing at `now` and returns the event
/// id, or `None` when the channel does not exist.
fn insert_event(conn: &Connection, channel_id: i64, now: i64, slot: i64) -> Result<Option<i64>> {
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

/// Points events back at their channel rows. `scope` is an extra SQL
/// condition on `watch_events` that binds `?1`.
///
/// Two passes: by stream id (uses `index_channels_stream_id`), then by name
/// for whatever is still unlinked and has no stream id. Episodes must also
/// belong to the event's series, because episode titles repeat across series.
fn relink(conn: &Connection, scope: &str, param: i64) -> Result<usize> {
    let by_stream_id = conn.execute(
        &format!(
            r#"
            UPDATE watch_events SET channel_id = (
              SELECT c.id FROM channels c
              WHERE c.stream_id = CAST(watch_events.item_key AS INTEGER)
                AND CAST(c.stream_id AS TEXT) = watch_events.item_key
                AND c.source_id = watch_events.source_id
                AND {ITEM_KIND} = watch_events.kind
              LIMIT 1)
            WHERE {scope}
            "#
        ),
        params![param],
    )?;
    conn.execute(
        &format!(
            r#"
            UPDATE watch_events SET channel_id = (
              SELECT c.id FROM channels c
              WHERE c.name = substr(watch_events.item_key, 3)
                AND c.stream_id IS NULL
                AND c.source_id = watch_events.source_id
                AND {ITEM_KIND} = watch_events.kind
                AND (watch_events.kind <> 3 OR c.series_id = watch_events.series_id)
              LIMIT 1)
            WHERE channel_id IS NULL AND item_key LIKE 'n:%' AND {scope}
            "#
        ),
        params![param],
    )?;
    Ok(by_stream_id)
}

/// Re-links every event of `source_id` to the freshly imported channel rows.
///
/// A refresh deletes and re-inserts a source's channels, which reassigns
/// their ids. Call this in the refresh transaction, after the channels are
/// back. Events whose item no longer exists keep a NULL `channel_id` and are
/// linked again if the item returns. Returns the number of events examined.
pub fn relink_watch_events(conn: &Connection, source_id: i64) -> Result<usize> {
    relink(conn, "source_id = ?1", source_id)
}

/// The moment home rows are computed for. Passed in so tests can fix it.
#[derive(Clone, Copy, Debug)]
struct Clock {
    now: i64,
    /// 0 = Sunday.
    weekday: i64,
    hour: i64,
}

impl Clock {
    fn local_now() -> Self {
        let now = Local::now();
        Clock {
            now: now.timestamp(),
            weekday: i64::from(now.weekday().num_days_from_sunday()),
            hour: i64::from(now.hour()),
        }
    }
}

/// What the Continue watching tile at the same index should do.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct ContinueProgress {
    /// `resume`: play the channel again. `next`: the channel is the episode
    /// after the one last watched. `open_series`: the channel is the series
    /// itself, because its episodes are not in the database right now.
    pub action: &'static str,
    /// Name of the movie or episode that was last watched.
    pub last_name: String,
    /// Unix seconds of the last play.
    pub last_watched: i64,
    /// Wall-clock seconds spent on the last-watched item.
    pub watched_secs: i64,
    /// Player position and length of the last play, when known.
    pub position_secs: Option<f64>,
    pub duration_secs: Option<f64>,
}

/// One horizontal row of the Home screen.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct HomeRow {
    /// `continue`, `favorites`, `most_watched`, `usual` or `category`.
    pub kind: &'static str,
    pub title: String,
    /// Set for `category` rows: the group the channels are page 1 of.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_type: Option<u8>,
    pub channels: Vec<Channel>,
    /// Set for the `continue` row, one entry per channel.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub progress: Option<Vec<ContinueProgress>>,
}

impl HomeRow {
    fn new(kind: &'static str, title: &str, channels: Vec<Channel>) -> Self {
        HomeRow {
            kind,
            title: title.to_string(),
            group_id: None,
            media_type: None,
            channels,
            progress: None,
        }
    }
}

/// Same shape as `row_to_channel` in `sql.rs`, plus `series_id`.
fn channel_from_row(row: &Row) -> rusqlite::Result<Channel> {
    Ok(Channel {
        id: row.get("id")?,
        name: row.get("name")?,
        group_id: row.get("group_id")?,
        image: row.get("image")?,
        media_type: row.get("media_type")?,
        source_id: row.get("source_id")?,
        url: row.get("url")?,
        favorite: row.get("favorite")?,
        episode_num: row.get("episode_num")?,
        series_id: row.get("series_id")?,
        group: None,
        stream_id: row.get("stream_id")?,
        tv_archive: row.get("tv_archive")?,
        season_id: row.get("season_id")?,
        hidden: row.get("hidden")?,
        season_number: None,
    })
}

fn query_channels(conn: &Connection, sql: &str, params: &[&dyn ToSql]) -> Result<Vec<Channel>> {
    let mut statement = conn.prepare(sql)?;
    let channels = statement
        .query_map(params, channel_from_row)?
        .collect::<rusqlite::Result<Vec<Channel>>>()?;
    Ok(channels)
}

/// Frecency of the events in scope, with `?1` bound to now. A play shorter
/// than a minute is zapping and scores nothing; otherwise it scores by age:
/// 100 up to 4 days, 70 up to 14, 50 up to 31, 30 up to 90, then 10.
/// (The bundled SQLite has no `exp()`, so decay is a step function.)
fn score_sql(events: &str) -> String {
    format!(
        "SUM(CASE WHEN {events}.watched_secs < 60 THEN 0
                  WHEN {events}.started_at >= ?1 - 4 * {DAY} THEN 100
                  WHEN {events}.started_at >= ?1 - 14 * {DAY} THEN 70
                  WHEN {events}.started_at >= ?1 - 31 * {DAY} THEN 50
                  WHEN {events}.started_at >= ?1 - 90 * {DAY} THEN 30
                  ELSE 10 END)"
    )
}

/// One row per watched item, with its frecency. `?1` is now.
fn stats_cte() -> String {
    format!(
        "stats AS (
           SELECT w.source_id, w.kind, w.item_key, MAX(w.channel_id) AS channel_id,
                  MAX(w.started_at) AS last_at, {score} AS score
           FROM watch_events w
           GROUP BY w.source_id, w.kind, w.item_key)",
        score = score_sql("w")
    )
}

/// Join condition between event-like alias `e` and channel `c`. The cached
/// `channel_id` is only accepted when the channel still has the event's key,
/// so a pointer left dangling by a refresh can never show the wrong channel.
fn linked() -> String {
    format!("c.id = e.channel_id AND c.source_id = e.source_id AND {ITEM_KEY} = e.item_key")
}

fn favorites(conn: &Connection, clock: Clock) -> Result<Vec<Channel>> {
    query_channels(
        conn,
        &format!(
            "WITH {stats}
             SELECT c.* FROM channels c INDEXED BY index_channel_favorite
             LEFT JOIN stats e ON {linked}
             WHERE c.favorite = 1 AND {VISIBLE}
             ORDER BY COALESCE(e.score, 0) DESC, c.name
             LIMIT 36",
            stats = stats_cte(),
            linked = linked()
        ),
        &[&clock.now],
    )
}

/// Live channels by frecency.
fn most_watched(conn: &Connection, clock: Clock) -> Result<Vec<Channel>> {
    query_channels(
        conn,
        &format!(
            "WITH {stats}
             SELECT c.* FROM stats e
             JOIN channels c ON {linked}
             WHERE e.kind = 0 AND e.score > 0 AND {VISIBLE}
             ORDER BY e.score DESC, e.last_at DESC
             LIMIT 20",
            stats = stats_cte(),
            linked = linked()
        ),
        &[&clock.now],
    )
}

/// Live channels watched for at least five minutes, within an hour of the
/// current local hour, on at least two different days of the last
/// [`HABIT_DAYS`]. Each such play scores day weight x hour weight x recency:
/// day 1.0 same weekday, 0.6 same weekday/weekend class, 0.3 otherwise;
/// hour 1.0 same hour, 0.5 adjacent; recency 1.0 within 14 days, 0.5 older.
fn usually_on_now(conn: &Connection, clock: Clock) -> Result<Vec<Channel>> {
    query_channels(
        conn,
        &format!(
            "SELECT c.*,
                    SUM( (CASE WHEN e.local_slot / 24 = ?2 THEN 1.0
                               WHEN (e.local_slot / 24 IN (0, 6)) = (?2 IN (0, 6)) THEN 0.6
                               ELSE 0.3 END)
                       * (CASE WHEN e.local_slot % 24 = ?3 THEN 1.0 ELSE 0.5 END)
                       * (CASE WHEN e.started_at >= ?1 - 14 * {DAY} THEN 1.0 ELSE 0.5 END) ) AS habit
             FROM watch_events e
             JOIN channels c ON {linked}
             WHERE e.kind = 0 AND e.watched_secs >= 300
               AND e.started_at >= ?1 - {HABIT_DAYS} * {DAY}
               AND (e.local_slot % 24 - ?3 + 25) % 24 <= 2
               AND {VISIBLE}
             GROUP BY c.id
             HAVING COUNT(DISTINCT e.started_at / {DAY}) >= 2
             ORDER BY habit DESC, MAX(e.started_at) DESC
             LIMIT 12",
            linked = linked()
        ),
        &[&clock.now, &clock.weekday, &clock.hour],
    )
}

/// The most watched categories, each with page 1 of its channels in the same
/// order the category view shows them.
fn top_categories(conn: &Connection, clock: Clock) -> Result<Vec<HomeRow>> {
    let groups: Vec<(i64, String, Option<u8>)> = conn
        .prepare(&format!(
            "SELECT g.id, g.name, g.media_type, {score} AS score
             FROM watch_events e
             JOIN channels c ON {linked}
             JOIN groups g ON g.id = c.group_id
             WHERE g.hidden = 0 AND {VISIBLE}
             GROUP BY g.id
             HAVING score > 0
             ORDER BY score DESC, g.id
             LIMIT {TOP_CATEGORIES}",
            score = score_sql("e"),
            linked = linked()
        ))?
        .query_map(params![clock.now], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut rows = Vec::with_capacity(groups.len());
    for (group_id, name, media_type) in groups {
        let channels = query_channels(
            conn,
            &format!(
                "SELECT c.* FROM channels c INDEXED BY index_channel_group_id
                 WHERE c.group_id = ?1 AND {VISIBLE}
                 ORDER BY c.id
                 LIMIT {CATEGORY_PAGE}"
            ),
            &[&group_id],
        )?;
        if channels.len() >= MIN_ROW_ITEMS {
            rows.push(HomeRow {
                group_id: Some(group_id),
                media_type,
                ..HomeRow::new("category", &name, channels)
            });
        }
    }
    Ok(rows)
}

/// The last thing watched of one movie, or of one series.
struct LastWatched {
    source_id: i64,
    kind: i64,
    item_key: String,
    channel_id: Option<i64>,
    name: String,
    series_id: Option<i64>,
    season_number: Option<i64>,
    episode_num: Option<i64>,
    started_at: i64,
    position_secs: Option<f64>,
    duration_secs: Option<f64>,
    /// Watch time summed over every recent play of this item.
    total_secs: i64,
}

#[derive(PartialEq)]
enum Progress {
    Sampled,
    Underway,
    Finished,
}

impl LastWatched {
    fn progress(&self) -> Progress {
        if let (Some(position), Some(duration)) = (self.position_secs, self.duration_secs)
            && duration > 0.0
        {
            return if position / duration >= DONE_FRACTION {
                Progress::Finished
            } else if position >= 60.0 {
                Progress::Underway
            } else {
                Progress::Sampled
            };
        }
        let done = if self.kind == 3 {
            EPISODE_DONE_SECS
        } else {
            MOVIE_DONE_SECS
        };
        if self.total_secs < RESUME_MIN_SECS {
            Progress::Sampled
        } else if self.total_secs < done {
            Progress::Underway
        } else {
            Progress::Finished
        }
    }
}

fn one_channel(conn: &Connection, sql: &str, params: &[&dyn ToSql]) -> Result<Option<Channel>> {
    Ok(conn.query_row(sql, params, channel_from_row).optional()?)
}

/// The channel an event points at, if the pointer is still valid.
fn linked_channel(conn: &Connection, last: &LastWatched) -> Result<Option<Channel>> {
    one_channel(
        conn,
        &format!(
            "SELECT c.* FROM channels c
             WHERE c.id = ?1 AND c.source_id = ?2 AND {ITEM_KEY} = ?3 AND {VISIBLE}"
        ),
        &[&last.channel_id, &last.source_id, &last.item_key],
    )
}

fn next_episode(conn: &Connection, last: &LastWatched) -> Result<Option<Channel>> {
    one_channel(
        conn,
        &format!(
            "SELECT c.* FROM channels c INDEXED BY index_channel_series_id
             JOIN seasons s ON s.id = c.season_id
             WHERE c.source_id = ?1 AND c.series_id = ?2 AND {VISIBLE}
               AND (s.season_number, c.episode_num) > (?3, ?4)
             ORDER BY s.season_number, c.episode_num
             LIMIT 1"
        ),
        &[
            &last.source_id,
            &last.series_id,
            &last.season_number,
            &last.episode_num,
        ],
    )
}

fn series_has_episodes(conn: &Connection, last: &LastWatched) -> Result<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM channels INDEXED BY index_channel_series_id
             WHERE series_id = ?1 AND source_id = ?2 LIMIT 1",
            params![last.series_id, last.source_id],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// The series an episode belongs to. Series are stored with the provider's
/// series id in `url` (found through `index_channels_series_url`).
fn series_container(conn: &Connection, last: &LastWatched) -> Result<Option<Channel>> {
    one_channel(
        conn,
        &format!(
            "SELECT c.* FROM channels c INDEXED BY index_channels_series_url
             WHERE c.media_type = 2 AND c.url = CAST(?1 AS TEXT) AND c.source_id = ?2
               AND {VISIBLE}
             LIMIT 1"
        ),
        &[&last.series_id, &last.source_id],
    )
}

/// Movies and series the user is in the middle of, newest first.
///
/// For each movie, and for each series, only the most recent play counts.
/// - Underway: offer the same item again (`resume`).
/// - Finished episode: offer the episode after it (`next`); nothing when it
///   was the last one.
/// - Episode rows missing (a refresh wipes them until the series is opened
///   again): offer the series itself (`open_series`).
fn continue_watching(
    conn: &Connection,
    clock: Clock,
) -> Result<(Vec<Channel>, Vec<ContinueProgress>)> {
    let candidates: Vec<LastWatched> = conn
        .prepare(
            "WITH recent AS (
               SELECT e.*,
                      ROW_NUMBER() OVER (
                        PARTITION BY e.source_id,
                                     CASE WHEN e.kind = 3 AND e.series_id IS NOT NULL
                                          THEN 's' || e.series_id ELSE 'i' || e.kind || e.item_key END
                        ORDER BY e.started_at DESC, e.id DESC) AS rn,
                      SUM(e.watched_secs) OVER (
                        PARTITION BY e.source_id, e.kind, e.item_key) AS total_secs
               FROM watch_events e
               WHERE e.kind IN (1, 3) AND e.started_at >= ?1
                 AND e.source_id IN (SELECT id FROM sources WHERE enabled = 1))
             SELECT source_id, kind, item_key, channel_id, name, series_id, season_number,
                    episode_num, started_at, position_secs, duration_secs, total_secs
             FROM recent WHERE rn = 1
             ORDER BY started_at DESC, id DESC
             LIMIT 40",
        )?
        .query_map(params![clock.now - CONTINUE_DAYS * DAY], |row| {
            Ok(LastWatched {
                source_id: row.get(0)?,
                kind: row.get(1)?,
                item_key: row.get(2)?,
                channel_id: row.get(3)?,
                name: row.get(4)?,
                series_id: row.get(5)?,
                season_number: row.get(6)?,
                episode_num: row.get(7)?,
                started_at: row.get(8)?,
                position_secs: row.get(9)?,
                duration_secs: row.get(10)?,
                total_secs: row.get(11)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;

    let mut channels = Vec::new();
    let mut progress = Vec::new();
    for last in candidates {
        let state = last.progress();
        if state == Progress::Sampled {
            continue;
        }
        let is_episode = last.kind == 3 && last.series_id.is_some();
        let found = if !is_episode {
            match state {
                Progress::Underway => linked_channel(conn, &last)?.map(|c| ("resume", c)),
                _ => None,
            }
        } else if !series_has_episodes(conn, &last)? {
            series_container(conn, &last)?.map(|c| ("open_series", c))
        } else if state == Progress::Underway {
            linked_channel(conn, &last)?.map(|c| ("resume", c))
        } else {
            next_episode(conn, &last)?.map(|c| ("next", c))
        };
        if let Some((action, channel)) = found {
            channels.push(channel);
            progress.push(ContinueProgress {
                action,
                last_name: last.name,
                last_watched: last.started_at,
                watched_secs: last.total_secs,
                position_secs: last.position_secs,
                duration_secs: last.duration_secs,
            });
            if channels.len() == 20 {
                break;
            }
        }
    }
    Ok((channels, progress))
}

fn home_rows(conn: &Connection, clock: Clock) -> Result<Vec<HomeRow>> {
    let mut rows = Vec::new();
    let (channels, progress) = continue_watching(conn, clock)?;
    if !channels.is_empty() {
        rows.push(HomeRow {
            progress: Some(progress),
            ..HomeRow::new("continue", "Continue watching", channels)
        });
    }
    let channels = favorites(conn, clock)?;
    if !channels.is_empty() {
        rows.push(HomeRow::new("favorites", "Favorites", channels));
    }
    let channels = usually_on_now(conn, clock)?;
    if channels.len() >= MIN_ROW_ITEMS {
        rows.push(HomeRow::new("usual", "Usually on at this time", channels));
    }
    let channels = most_watched(conn, clock)?;
    if channels.len() >= MIN_ROW_ITEMS {
        rows.push(HomeRow::new("most_watched", "Most watched", channels));
    }
    rows.extend(top_categories(conn, clock)?);
    Ok(rows)
}

/// Every Home row in display order, in one call. Rows with too little to
/// show are left out, so a new install gets an empty list.
pub fn get_home_rows() -> Result<Vec<HomeRow>> {
    let conn = sql::get_conn()?;
    let clock = Clock::local_now();
    // Episodes come back with new ids when a series is reopened after a
    // refresh; pick those up so their events can be resumed again.
    relink(
        &conn,
        "kind = 3 AND channel_id IS NULL AND started_at >= ?1",
        clock.now - CONTINUE_DAYS * DAY,
    )?;
    home_rows(&conn, clock)
}

/// How many visible channels of one media type a category holds.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct CategoryCount {
    pub group_id: i64,
    /// 0 live, 1 movie, 2 series.
    pub media_type: u8,
    pub count: i64,
}

/// Counts for every visible category of the enabled sources. A category that
/// mixes media types gets one entry per type; an empty or fully hidden one
/// gets none. Ordered by group, then media type. Walks
/// `index_channels_group_count` in order, so there is no sort and no pass
/// over the channel rows.
fn category_counts(conn: &Connection) -> Result<Vec<CategoryCount>> {
    let mut statement = conn.prepare(
        "SELECT c.group_id, c.media_type, COUNT(*)
         FROM channels c INDEXED BY index_channels_group_count
         WHERE c.group_id IN (
                 SELECT g.id FROM groups g
                 WHERE g.hidden = 0
                   AND g.source_id IN (SELECT id FROM sources WHERE enabled = 1))
           AND c.hidden = 0 AND c.url IS NOT NULL
         GROUP BY c.group_id, c.media_type
         ORDER BY c.group_id, c.media_type",
    )?;
    let counts = statement
        .query_map([], |row| {
            Ok(CategoryCount {
                group_id: row.get(0)?,
                media_type: row.get(1)?,
                count: row.get(2)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(counts)
}

pub fn get_category_counts() -> Result<Vec<CategoryCount>> {
    category_counts(&*sql::get_conn()?)
}

fn delete_all_events(conn: &Connection) -> Result<usize> {
    Ok(conn.execute("DELETE FROM watch_events", [])?)
}

/// Forgets everything watched of `channel_id`'s item. For an episode, or for
/// a series, that is every episode of the series: Continue watching tracks a
/// series as a whole, and its tile may show an episode not watched yet.
fn delete_events_of_channel(conn: &Connection, channel_id: i64) -> Result<usize> {
    let item = conn.execute(
        &format!(
            "DELETE FROM watch_events
             WHERE (source_id, kind, item_key) IN (
               SELECT c.source_id, {ITEM_KIND}, {ITEM_KEY} FROM channels c WHERE c.id = ?1)"
        ),
        params![channel_id],
    )?;
    let series = conn.execute(
        "DELETE FROM watch_events
         WHERE kind = 3 AND (source_id, series_id) IN (
           SELECT c.source_id,
                  CASE WHEN c.media_type = 2 THEN CAST(c.url AS INTEGER) ELSE c.series_id END
           FROM channels c
           WHERE c.id = ?1 AND (c.media_type = 2 OR c.series_id IS NOT NULL))",
        params![channel_id],
    )?;
    Ok(item + series)
}

/// Deletes the whole watch history, resume positions included.
pub fn clear_events() -> Result<()> {
    delete_all_events(&*sql::get_conn()?)?;
    Ok(())
}

/// Deletes the watch history of one channel (of its whole series, for an
/// episode or a series).
pub fn remove_channel_events(channel_id: i64) -> Result<()> {
    delete_events_of_channel(&*sql::get_conn()?, channel_id)?;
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
