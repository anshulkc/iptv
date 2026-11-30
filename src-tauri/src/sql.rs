use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use std::vec;
use std::{collections::HashMap, sync::LazyLock};

use crate::log::log;
use crate::search_text::{self, SearchQuery};
use crate::sort_type;
use crate::types::{
    ChannelPreserve, CustomChannel, CustomChannelExtraData, EPGNotify, ExportedGroup, Group,
    IdName, Season,
};
use crate::{
    media_type, source_type,
    types::{Channel, ChannelHttpHeaders, Filters, Source},
    view_type,
};
use anyhow::{Context, Result, anyhow};
#[cfg(not(test))]
use directories::ProjectDirs;
use r2d2::{Pool, PooledConnection};
use r2d2_sqlite::SqliteConnectionManager;
use rusqlite::{
    Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params, params_from_iter,
};
use rusqlite_migration::{M, Migrations};

const PAGE_SIZE: u8 = 36;
pub const DB_NAME: &str = "db.sqlite";
/// Readers never block on the single writer in WAL mode, so a handful of
/// connections is plenty for the UI + one import.
const POOL_SIZE: u32 = 8;
/// How long a caller waits for a free pooled connection before giving up.
const POOL_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a statement waits on a lock held by another connection.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);
static CONN: LazyLock<Pool<SqliteConnectionManager>> = LazyLock::new(create_connection_pool);

pub fn get_conn() -> Result<PooledConnection<SqliteConnectionManager>> {
    CONN.get_timeout(POOL_TIMEOUT)
        .context("No sqlite conns available")
}

fn init_connection(conn: &mut Connection) -> rusqlite::Result<()> {
    conn.busy_timeout(BUSY_TIMEOUT)?;
    // WAL: a source refresh (one long write transaction) no longer locks out
    // searches. synchronous=NORMAL is the recommended pairing: a power loss can
    // drop the last commit but cannot corrupt the database.
    // journal_size_limit: a source refresh grows the WAL to roughly the size
    // of the database; truncate it back to 32 MB at the next checkpoint
    // instead of leaving it on disk forever.
    conn.execute_batch(
        r#"
        PRAGMA journal_mode = WAL;
        PRAGMA synchronous = NORMAL;
        PRAGMA cache_size = -16000;
        PRAGMA temp_store = MEMORY;
        PRAGMA journal_size_limit = 33554432;
        "#,
    )
}

fn create_connection_pool() -> Pool<SqliteConnectionManager> {
    let path = get_and_create_sqlite_db_path();
    remove_orphaned_sidecars(Path::new(&path));
    let manager = SqliteConnectionManager::file(path).with_init(init_connection);
    r2d2::Pool::builder()
        .max_size(POOL_SIZE)
        .min_idle(Some(1))
        .build(manager)
        .unwrap()
}

fn sidecar_paths(db_path: &Path) -> Vec<PathBuf> {
    ["-wal", "-shm", "-journal"]
        .iter()
        .map(|suffix| {
            let mut name = db_path.as_os_str().to_owned();
            name.push(suffix);
            PathBuf::from(name)
        })
        .collect()
}

/// A WAL file left behind by a database that was deleted (e.g. the "nuke"
/// request removes only `db.sqlite`) must never be replayed into a fresh
/// database, so drop the sidecars whenever the main file is gone.
fn remove_orphaned_sidecars(db_path: &Path) {
    if db_path.exists() {
        return;
    }
    for sidecar in sidecar_paths(db_path) {
        if sidecar.exists() {
            let _ = std::fs::remove_file(sidecar);
        }
    }
}

/// Deletes the database together with its WAL/SHM/journal sidecar files.
/// Must only be called while no connection is open (i.e. before the pool is
/// first used).
pub fn remove_db_files() -> Result<()> {
    let path = PathBuf::from(get_and_create_sqlite_db_path());
    for file in std::iter::once(path.clone()).chain(sidecar_paths(&path)) {
        if file.exists() {
            std::fs::remove_file(&file)
                .with_context(|| format!("Failed to delete {}", file.display()))?;
        }
    }
    Ok(())
}

#[cfg(not(test))]
fn get_and_create_sqlite_db_path() -> String {
    let mut path = ProjectDirs::from("dev", "fredol", "open-tv")
        .unwrap()
        .data_dir()
        .to_owned();
    if !path.exists() {
        std::fs::create_dir_all(&path).unwrap();
    }
    path.push(DB_NAME);
    return path.to_string_lossy().to_string();
}

/// Unit tests never touch the user's real database: they get a throwaway
/// database in the OS temp dir, unique per test process.
#[cfg(test)]
fn get_and_create_sqlite_db_path() -> String {
    // Manual verification against a COPY of a real database (never the
    // original: the tests migrate and modify it).
    if let Ok(path) = std::env::var("OPEN_TV_TEST_DB") {
        return path;
    }
    const PREFIX: &str = "open-tv-test-";
    let tmp = std::env::temp_dir();
    // Best-effort cleanup of databases left by test runs older than an hour.
    if let Ok(entries) = std::fs::read_dir(&tmp) {
        for entry in entries.flatten() {
            let stale = entry
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|m| m.elapsed().ok())
                .is_some_and(|age| age > Duration::from_secs(3600));
            if stale && entry.file_name().to_string_lossy().starts_with(PREFIX) {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
    }
    let mut path = tmp;
    path.push(format!("{PREFIX}{}", std::process::id()));
    std::fs::create_dir_all(&path).unwrap();
    path.push(DB_NAME);
    path.to_string_lossy().to_string()
}

fn create_structure() -> Result<()> {
    let sql = get_conn()?;
    sql.execute_batch(
        r#"
CREATE TABLE "sources" (
  "id"          INTEGER PRIMARY KEY,
  "name"        varchar(100),
  "source_type" integer,
  "url"         varchar(500),
  "username"    varchar(100),
  "password"    varchar(100),
  "enabled"     integer DEFAULT 1
);

CREATE TABLE "channels" (
  "id" INTEGER PRIMARY KEY,
  "name" varchar(100),
  "image" varchar(500),
  "url" varchar(500),
  "media_type" integer,
  "source_id" integer,
  "favorite" integer,
  "series_id" integer,
  "group_id" integer,
  FOREIGN KEY (source_id) REFERENCES sources(id)
  FOREIGN KEY (group_id) REFERENCES groups(id)
);

CREATE TABLE "settings" (
  "key" VARCHAR(50) PRIMARY KEY,
  "value" VARCHAR(100)
);

CREATE TABLE "groups" (
  "id" INTEGER PRIMARY KEY,
  "name" varchar(100),
  "image" varchar(500),
  "source_id" integer,
  FOREIGN KEY (source_id) REFERENCES sources(id)
);

CREATE INDEX index_channel_name ON channels(name);
CREATE UNIQUE INDEX channels_unique ON channels(name, url);

CREATE UNIQUE INDEX index_source_name ON sources(name);
CREATE INDEX index_source_enabled ON sources(enabled);

CREATE UNIQUE INDEX index_group_unique ON groups(name, source_id);
CREATE INDEX index_group_name ON groups(name);

CREATE INDEX index_channel_source_id ON channels(source_id);
CREATE INDEX index_channel_favorite ON channels(favorite);
CREATE INDEX index_channel_series_id ON channels(series_id);
CREATE INDEX index_channel_group_id ON channels(group_id);
CREATE INDEX index_channel_media_type ON channels(media_type);

CREATE INDEX index_group_source_id ON groups(source_id);
"#,
    )?;
    Ok(())
}

fn structure_exists() -> Result<bool> {
    let sql = get_conn()?;
    let table_exists: bool = sql
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'channels' LIMIT 1",
            [],
            |row| row.get::<_, u8>(0),
        )
        .optional()?
        .is_some();
    Ok(table_exists)
}

pub fn create_or_initialize_db() -> Result<()> {
    if !structure_exists()? {
        create_structure()?;
    }
    apply_migrations()?;
    Ok(())
}

/// Migration: normalized name columns and the FTS5 word index. Existing rows
/// are filled in by `backfill_search_columns`.
const SEARCH_MIGRATION: &str = r#"
  ALTER TABLE channels ADD COLUMN search_name TEXT;
  ALTER TABLE channels ADD COLUMN name_core TEXT;
  ALTER TABLE channels ADD COLUMN row_kind INTEGER NOT NULL DEFAULT 0;
  CREATE TABLE IF NOT EXISTS "search_state" (
    "key" TEXT PRIMARY KEY,
    "value" INTEGER NOT NULL
  );
  CREATE VIRTUAL TABLE IF NOT EXISTS channels_fts USING fts5(
    search_name,
    content='channels',
    content_rowid='id',
    tokenize="unicode61 remove_diacritics 2",
    prefix='1 2 3'
  );
  CREATE VIRTUAL TABLE IF NOT EXISTS channels_fts_vocab
    USING fts5vocab(channels_fts, 'row');
"#;

/// Created after the backfill (building it once is cheaper than maintaining
/// it through 250k updates).
const NAME_CORE_INDEX: &str =
    "CREATE INDEX IF NOT EXISTS index_channels_name_core ON channels(name_core);";

/// Migration: trigram index for the substring tier of the search.
const TRIGRAM_MIGRATION: &str = r#"
  CREATE VIRTUAL TABLE IF NOT EXISTS channels_tri USING fts5(
    search_name,
    content='channels',
    content_rowid='id',
    tokenize="trigram"
  );
"#;

/// Migration: which rows are the same title in different forms.
///
/// * `variant_key`: see `search_text::variant_key`; NULL for rows that are
///   never merged.
/// * `variant_rep`: 1 on the row that stands for its group in collapsed
///   listings (the first visible member), 1 on every row without a key.
/// * `variant_count`: visible members of the group.
///
/// The last two are maintained by `recompute_variants`.
const VARIANT_MIGRATION: &str = r#"
  ALTER TABLE channels ADD COLUMN variant_key TEXT;
  ALTER TABLE channels ADD COLUMN variant_rep INTEGER NOT NULL DEFAULT 1;
  ALTER TABLE channels ADD COLUMN variant_count INTEGER NOT NULL DEFAULT 1;
"#;

/// Created after the backfill. The two browse indexes are partial covering
/// indexes over exactly the rows the listings show, so paging to a deep
/// offset and counting never touch the (wide) table rows.
const VARIANT_INDEXES: &str = r#"
  CREATE INDEX IF NOT EXISTS index_channels_variant
    ON channels(variant_key, media_type, source_id)
    WHERE variant_key IS NOT NULL;
  CREATE INDEX IF NOT EXISTS index_channels_browse_name
    ON channels(media_type, name, id, source_id, variant_rep)
    WHERE url IS NOT NULL AND hidden = 0 AND series_id IS NULL;
  CREATE INDEX IF NOT EXISTS index_channels_browse_id
    ON channels(media_type, id, source_id, variant_rep)
    WHERE url IS NOT NULL AND hidden = 0 AND series_id IS NULL;
"#;

/// Migration: partial covering index over the rows the listings show, in
/// category order. Counting the items (or, through variant_key, the titles)
/// of all categories reads only this index.
pub(crate) const CATEGORY_INDEX_MIGRATION: &str = r#"
  CREATE INDEX IF NOT EXISTS index_channels_category
    ON channels(group_id, media_type, source_id, variant_key)
    WHERE url IS NOT NULL AND hidden = 0 AND series_id IS NULL;
"#;

/// Migration: start (unix seconds), estimated end and feed rank of the
/// event a live event slot carries; NULL / 0 for every other row. Filled
/// from the name (see `search_text::derive`).
pub(crate) const EVENT_MIGRATION: &str = r#"
  ALTER TABLE channels ADD COLUMN event_start INTEGER;
  ALTER TABLE channels ADD COLUMN event_end_estimate INTEGER;
  ALTER TABLE channels ADD COLUMN event_feed INTEGER NOT NULL DEFAULT 0;
"#;

/// Migration: index over the few thousand rows that are timed events, so
/// listing what is live or about to start does not walk every live channel;
/// and the leading country / language tag of the name (`US`, `EN`) as a
/// column, so results can be filtered and counted by it without taking
/// every name apart in SQL.
pub(crate) const EVENT_INDEX_MIGRATION: &str = r#"
  CREATE INDEX IF NOT EXISTS index_channels_event_start
    ON channels(event_start)
    WHERE event_start IS NOT NULL;
  ALTER TABLE channels ADD COLUMN prefix TEXT;
"#;

/// Migration: the key title sorting orders by (`search_text::sort_title`)
/// and the release year, both taken from the name.
pub(crate) const TITLE_SORT_MIGRATION: &str = r#"
  ALTER TABLE channels ADD COLUMN sort_title TEXT;
  ALTER TABLE channels ADD COLUMN year INTEGER;
"#;

/// Created after the backfill. Partial covering indexes over the rows the
/// listings show:
/// * `_title`: a whole media type in title order (deep offsets, totals and
///   letter offsets without reading table rows; `variant_rep` for collapsed
///   listings).
/// * `_prefix`: the same narrowed to country / language prefixes, in title
///   order per prefix, with `variant_key` so the versions that remain can be
///   folded without reading table rows.
pub(crate) const TITLE_SORT_INDEXES: &str = r#"
  CREATE INDEX IF NOT EXISTS index_channels_browse_title
    ON channels(media_type, sort_title, year, id, source_id, variant_rep)
    WHERE url IS NOT NULL AND hidden = 0 AND series_id IS NULL;
  CREATE INDEX IF NOT EXISTS index_channels_browse_prefix
    ON channels(media_type, prefix, sort_title, year, id, source_id, variant_key)
    WHERE url IS NOT NULL AND hidden = 0 AND series_id IS NULL;
"#;

/// Fills `sort_title` and `year` for every existing channel, then builds
/// the indexes over them. Runs inside the migration transaction.
fn backfill_sort_titles(tx: &Transaction) -> rusqlite::Result<()> {
    type Row = (
        i64,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<u8>,
    );
    let rows: Vec<Row> = tx
        .prepare("SELECT id, name, name_core, prefix, media_type FROM channels")?
        .query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        })?
        .collect::<rusqlite::Result<_>>()?;
    {
        let mut update = tx.prepare("UPDATE channels SET sort_title = ?, year = ? WHERE id = ?")?;
        for (id, name, core, prefix, media_type) in rows {
            let name = name.unwrap_or_default();
            let core = core.unwrap_or_else(|| search_text::name_core(&name));
            let year = (media_type.unwrap_or(0) != 0)
                .then(|| search_text::trailing_year(&name))
                .flatten();
            update.execute(params![
                search_text::sort_title(&core, prefix.as_deref()),
                year,
                id
            ])?;
        }
    }
    tx.execute_batch(TITLE_SORT_INDEXES)
}

/// Fills `prefix` for every existing channel. Runs inside the migration
/// transaction.
fn backfill_prefixes(tx: &Transaction) -> rusqlite::Result<()> {
    let rows: Vec<(i64, Option<String>)> = tx
        .prepare("SELECT id, name FROM channels")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut update = tx.prepare("UPDATE channels SET prefix = ? WHERE id = ?")?;
    for (id, name) in rows {
        if let Some(prefix) = search_text::prefix_tag(&name.unwrap_or_default()) {
            update.execute(params![prefix.to_uppercase(), id])?;
        }
    }
    Ok(())
}

thread_local! {
    /// Fixed clock for tests on this thread; 0 means the real clock.
    static TEST_NOW: std::cell::Cell<i64> = const { std::cell::Cell::new(0) };
}

/// Current time in unix seconds. Event states and the ranking of event
/// slots depend on it.
pub(crate) fn now_unix() -> i64 {
    match TEST_NOW.with(|now| now.get()) {
        0 => chrono::Utc::now().timestamp(),
        fixed => fixed,
    }
}

/// Fixes (or, with 0, releases) the clock for the current thread.
#[cfg(test)]
pub(crate) fn set_test_now(now: i64) {
    TEST_NOW.with(|cell| cell.set(now));
}

/// Re-derives the name columns of every live channel that is an event slot
/// (core name, placeholder flag, variant key, event times), then groups the
/// feeds of each event. Dates without a year are read relative to the last
/// refresh of the channel's source. Runs inside the migration transaction.
fn backfill_events(tx: &Transaction) -> rusqlite::Result<()> {
    let now = now_unix();
    let rows: Vec<(i64, Option<String>, i64)> = tx
        .prepare(
            "SELECT c.id, c.name, COALESCE(s.last_updated, ?1)
             FROM channels c LEFT JOIN sources s ON s.id = c.source_id
             WHERE c.media_type = 0 AND c.series_id IS NULL",
        )?
        .query_map(params![now], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    {
        let mut update = tx.prepare(
            "UPDATE channels
             SET name_core = ?, row_kind = ?, variant_key = ?, variant_rep = 1, variant_count = 1,
                 event_start = ?, event_end_estimate = ?, event_feed = ?
             WHERE id = ?",
        )?;
        for (id, name, reference) in rows {
            let name = name.unwrap_or_default();
            let derived = search_text::derive(&name, 0, false, reference);
            // Only event slots change; ordinary channels keep their columns.
            if derived.event_start.is_none()
                && derived.row_kind != search_text::ROW_KIND_PLACEHOLDER
            {
                continue;
            }
            update.execute(params![
                derived.name_core,
                derived.row_kind,
                derived.variant_key,
                derived.event_start,
                derived.event_end_estimate,
                derived.event_feed,
                id
            ])?;
        }
    }
    regroup_event_feeds(tx)?;
    recompute_variants(tx, VariantScope::All)?;
    Ok(())
}

/// Gives the feeds of one event the same variant key, so they collapse into
/// one item and show up together in `get_variants`.
///
/// Feeds with the same title already share a key (`search_text::derive`).
/// This pass also joins titles that name the same fixture differently
/// (`WARRIORS @ LA CLIPPERS` / `GOLDEN STATE WARRIORS @ LA CLIPPERS`): same
/// source, same country prefix, same slot family, same start, and
/// `event_slot::same_event_title`. The longest title names the group.
/// Returns the number of rows whose key changed.
pub(crate) fn regroup_event_feeds(conn: &Connection) -> rusqlite::Result<usize> {
    struct Feed {
        id: i64,
        key: String,
        title: String,
    }
    let mut buckets: HashMap<(i64, String, String, i64), Vec<Feed>> = HashMap::new();
    {
        let mut stmt = conn.prepare(
            "SELECT id, name, source_id, event_start, variant_key
             FROM channels
             WHERE event_start IS NOT NULL AND variant_key LIKE 'ev|%'",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let name: String = row.get::<_, Option<String>>(1)?.unwrap_or_default();
            let Some(event) = crate::event_slot::parse(&name) else {
                continue;
            };
            let prefix = search_text::prefix_tag(&name)
                .unwrap_or_default()
                .to_lowercase();
            let start: i64 = row.get(3)?;
            buckets
                .entry((
                    row.get::<_, Option<i64>>(2)?.unwrap_or(0),
                    prefix,
                    crate::event_slot::slot_family(&event.slot),
                    start,
                ))
                .or_default()
                .push(Feed {
                    id: row.get(0)?,
                    key: row.get(4)?,
                    title: event.title,
                });
        }
    }
    let mut update = conn.prepare("UPDATE channels SET variant_key = ? WHERE id = ?")?;
    let mut changed = 0;
    for ((_, prefix, family, start), mut feeds) in buckets {
        if feeds.len() < 2 {
            continue;
        }
        // Longest title first: it becomes the name of its group, and shorter
        // spellings of the same fixture join it.
        feeds.sort_by(|a, b| {
            (std::cmp::Reverse(a.title.len()), a.id).cmp(&(std::cmp::Reverse(b.title.len()), b.id))
        });
        let mut groups: Vec<(String, String)> = Vec::new(); // (title, key)
        for feed in &feeds {
            let key = match groups
                .iter()
                .find(|(title, _)| crate::event_slot::same_event_title(title, &feed.title))
            {
                Some((_, key)) => key.clone(),
                None => {
                    let key = format!(
                        "ev|{prefix}|{family}|{start}|{}",
                        search_text::fold(&feed.title)
                    );
                    groups.push((feed.title.clone(), key.clone()));
                    key
                }
            };
            if key != feed.key {
                changed += update.execute(params![key, feed.id])?;
            }
        }
    }
    Ok(changed)
}

fn apply_migrations() -> Result<()> {
    let mut sql = get_conn()?;
    let migrations = Migrations::new(vec![
        M::up(
            r#"
                DROP INDEX IF EXISTS channels_unique;
                CREATE UNIQUE INDEX channels_unique ON channels(name, url, source_id);
                CREATE TABLE IF NOT EXISTS "channel_http_headers" (
                    "id" INTEGER PRIMARY KEY,
                    "channel_id" integer,
                    "referrer" varchar(500),
                    "user_agent" varchar(500),
                    "http_origin" varchar(500),
                    "ignore_ssl" integer DEFAULT 0,
                    FOREIGN KEY (channel_id) REFERENCES channels(id) ON DELETE CASCADE
                );
                CREATE UNIQUE INDEX IF NOT EXISTS index_channel_http_headers_channel_id ON channel_http_headers(channel_id);
                ALTER TABLE sources ADD COLUMN use_tvg_id integer;
                UPDATE sources SET use_tvg_id = 1 WHERE source_type in (0,1);
            "#,
        ),
        M::up(
            r#"
                ALTER TABLE channels ADD COLUMN stream_id integer;
                CREATE INDEX IF NOT EXISTS index_channels_stream_id on channels(stream_id);
                CREATE TABLE IF NOT EXISTS "epg" (
                  "id" INTEGER PRIMARY KEY,
                  "epg_id" varchar(25),
                  "channel_name" varchar(100),
                  "title" varchar(100),
                  "start_timestamp" INTEGER
                );
                CREATE UNIQUE INDEX IF NOT EXISTS index_epg_epg_id on epg(epg_id);
            "#,
        ),
        M::up(
            r#"
              ALTER TABLE channels ADD COLUMN last_watched integer;
              CREATE INDEX index_channels_last_watched on channels(last_watched);

              DROP INDEX IF EXISTS channels_unique;
              DELETE FROM channels
              WHERE ROWID NOT IN (
                  SELECT MIN(ROWID)
                  FROM channels
                  GROUP BY name, source_id
              );
              CREATE UNIQUE INDEX channels_unique ON channels(name, source_id);
            "#,
        ),
        M::up(
            r#"
              ALTER TABLE channels ADD COLUMN tv_archive integer;
              CREATE INDEX index_channels_tv_archive on channels(tv_archive);
            "#,
        ),
        M::up(
            r#"
              ALTER TABLE groups
              ADD COLUMN media_type INTEGER;
              CREATE INDEX index_groups_media_type ON groups(media_type);

              ALTER TABLE channels
              ADD COLUMN season_id INTEGER;
              CREATE INDEX index_channels_season_id ON channels(season_id);

              ALTER TABLE channels
              ADD COLUMN episode_num INTEGER;
              CREATE INDEX index_channels_episode_num on channels(episode_num);

              CREATE TABLE IF NOT EXISTS "seasons" (
                "id" INTEGER PRIMARY KEY,
                "name" VARCHAR(50),
                "season_number" INTEGER,
                "series_id" INTEGER,
                "source_id" INTEGER,
                "image" varchar(200),
                FOREIGN KEY (source_id) REFERENCES sources(id) ON DELETE CASCADE
              );
              CREATE INDEX index_seasons_name ON seasons(name);
              CREATE UNIQUE INDEX unique_seasons ON seasons(season_number, series_id, source_id);
            "#,
        ),
        M::up(
            r#"
              DROP INDEX IF EXISTS channels_unique;
              CREATE UNIQUE INDEX channels_unique ON channels(name, source_id, url, series_id, season_id);
        "#,
        ),
        M::up(
            r#"
              ALTER TABLE sources ADD COLUMN user_agent varchar(500);
              ALTER TABLE sources ADD COLUMN max_streams integer;
              ALTER TABLE sources ADD COLUMN stream_user_agent varchar(500);
              ALTER TABLE channels ADD COLUMN hidden integer DEFAULT 0;
              ALTER TABLE groups ADD COLUMN hidden integer DEFAULT 0;
              CREATE INDEX index_channels_hidden ON channels(hidden);
              CREATE INDEX index_groups_hidden ON groups(hidden);
              ANALYZE;
            "#,
        ),
        M::up(
            r#"
              ALTER TABLE sources ADD COLUMN last_updated integer;
              ANALYZE;
            "#,
        ),
        M::up(crate::history::MIGRATION),
        // Ranked full-text search: normalized name columns (filled by the
        // hook, see search_text.rs), an FTS5 word index over search_name and
        // its vocabulary (used for typo correction).
        M::up_with_hook(SEARCH_MIGRATION, |tx: &Transaction| {
            backfill_search_columns(tx)?;
            Ok(())
        }),
        // Substring tier of the search ("flix" finds NETFLIX): a trigram
        // index over the same normalized name.
        M::up_with_hook(TRIGRAM_MIGRATION, |tx: &Transaction| {
            tx.execute(
                "INSERT INTO channels_tri(channels_tri) VALUES('rebuild')",
                [],
            )?;
            Ok(())
        }),
        // Title variants (one title in several qualities / languages) and
        // the covering indexes behind the offset-based listings.
        M::up_with_hook(VARIANT_MIGRATION, |tx: &Transaction| {
            backfill_variant_keys(tx)?;
            Ok(())
        }),
        // Category sidebar: item counts for every category in one index pass.
        M::up(CATEGORY_INDEX_MIGRATION),
        // Event slots: when the event a slot carries starts, and which feed
        // of it the slot is.
        M::up_with_hook(EVENT_MIGRATION, |tx: &Transaction| {
            backfill_events(tx)?;
            Ok(())
        }),
        // "Live now" and filter chips: an index over timed events, and the
        // country / language prefix as a column.
        M::up_with_hook(EVENT_INDEX_MIGRATION, |tx: &Transaction| {
            backfill_prefixes(tx)?;
            Ok(())
        }),
        // Title sorting and prefix-filtered listings.
        M::up_with_hook(TITLE_SORT_MIGRATION, |tx: &Transaction| {
            backfill_sort_titles(tx)?;
            Ok(())
        }),
        // Offline downloads of films and episodes.
        M::up(crate::downloads::MIGRATION),
    ]);
    migrations.to_latest(&mut sql)?;
    Ok(())
}

pub fn drop_db() -> Result<()> {
    let sql = get_conn()?;
    sql.execute_batch(
        "DROP TABLE IF EXISTS channels_fts_vocab; DROP TABLE IF EXISTS channels_fts; DROP TABLE IF EXISTS channels_tri; DROP TABLE channels; DROP TABLE groups; DROP TABLE sources; DROP TABLE settings;",
    )?;
    Ok(())
}

/// Fills search_name / name_core / row_kind for every existing channel, then
/// builds the name_core index and the full-text index. Runs inside the
/// migration transaction.
fn backfill_search_columns(tx: &Transaction) -> rusqlite::Result<()> {
    let rows: Vec<(i64, Option<String>)> = tx
        .prepare("SELECT id, name FROM channels")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    {
        let mut update = tx.prepare(
            "UPDATE channels SET search_name = ?, name_core = ?, row_kind = ? WHERE id = ?",
        )?;
        for (id, name) in rows {
            let name = name.unwrap_or_default();
            update.execute(params![
                search_text::search_name(&name),
                search_text::name_core(&name),
                search_text::row_kind(&name),
                id
            ])?;
        }
    }
    tx.execute_batch(NAME_CORE_INDEX)?;
    rebuild_search_index(tx)
}

/// Fills variant_key for every existing channel, builds the variant and
/// browse indexes and picks the representatives. Runs inside the migration
/// transaction.
fn backfill_variant_keys(tx: &Transaction) -> rusqlite::Result<()> {
    type Row = (i64, Option<String>, Option<String>, u8, Option<i64>);
    let rows: Vec<Row> = tx
        .prepare("SELECT id, name, name_core, media_type, series_id FROM channels")?
        .query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get::<_, Option<u8>>(3)?.unwrap_or(0),
                row.get(4)?,
            ))
        })?
        .collect::<rusqlite::Result<_>>()?;
    {
        let mut update = tx.prepare("UPDATE channels SET variant_key = ? WHERE id = ?")?;
        for (id, name, core, media_type, series_id) in rows {
            let name = name.unwrap_or_default();
            let core = core.unwrap_or_else(|| search_text::name_core(&name));
            let key = search_text::variant_key(&name, &core, media_type, series_id.is_some());
            if key.is_some() {
                update.execute(params![key, id])?;
            }
        }
    }
    tx.execute_batch(VARIANT_INDEXES)?;
    recompute_variants(tx, VariantScope::All)?;
    Ok(())
}

/// Which variant groups `recompute_variants` looks at.
#[derive(Debug, Clone, Copy)]
pub(crate) enum VariantScope {
    /// Every group (after an import or a bulk change): ~0.5-1 s for 250k
    /// channels.
    All,
    /// The groups of one source.
    Source(i64),
    /// The group the given channel belongs to.
    GroupOf(i64),
}

/// Brings `variant_rep` / `variant_count` in line with the rows: the
/// representative of a group is its first (lowest id) visible, playable
/// member, the count is the number of such members. Must run after anything
/// that adds, removes, renames, hides or unhides channels; only rows whose
/// values change are written.
pub(crate) fn recompute_variants(
    conn: &Connection,
    scope: VariantScope,
) -> rusqlite::Result<usize> {
    let (filter, param): (&str, Option<i64>) = match scope {
        VariantScope::All => ("", None),
        VariantScope::Source(source_id) => ("AND source_id = ?1", Some(source_id)),
        VariantScope::GroupOf(channel_id) => (
            "AND variant_key = (SELECT variant_key FROM channels WHERE id = ?1)
             AND source_id IS (SELECT source_id FROM channels WHERE id = ?1)
             AND media_type IS (SELECT media_type FROM channels WHERE id = ?1)",
            Some(channel_id),
        ),
    };
    let statement = format!(
        r#"
        UPDATE channels
        SET variant_rep = COALESCE(channels.id = g.rep, 0), variant_count = g.n
        FROM (
            SELECT source_id AS s, media_type AS m, variant_key AS k,
                   MIN(CASE WHEN hidden = 0 AND url IS NOT NULL THEN id END) AS rep,
                   SUM(hidden = 0 AND url IS NOT NULL) AS n
            FROM channels
            WHERE variant_key IS NOT NULL {filter}
            GROUP BY source_id, media_type, variant_key
        ) g
        WHERE channels.variant_key = g.k
        AND channels.media_type IS g.m
        AND channels.source_id IS g.s
        AND (channels.variant_rep IS NOT COALESCE(channels.id = g.rep, 0)
             OR channels.variant_count IS NOT g.n)"#
    );
    match param {
        Some(param) => conn.execute(&statement, params![param]),
        None => conn.execute(&statement, []),
    }
}

/// Number of full-text index rebuilds running in this process right now.
static INDEX_REBUILDS: AtomicUsize = AtomicUsize::new(0);

/// Marks a rebuild as running for as long as it is alive.
pub(crate) struct RebuildInProgress;

impl RebuildInProgress {
    pub(crate) fn start() -> Self {
        INDEX_REBUILDS.fetch_add(1, Ordering::SeqCst);
        RebuildInProgress
    }
}

impl Drop for RebuildInProgress {
    fn drop(&mut self) {
        INDEX_REBUILDS.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Whether the full-text index is being rebuilt (end of an import, or the
/// first search after a single-row change).
pub(crate) fn search_index_rebuilding() -> bool {
    INDEX_REBUILDS.load(Ordering::SeqCst) > 0
}

const SEARCH_INDEX_DIRTY_KEY: &str = "fts_dirty";
const SEARCH_INDEX_GENERATION_KEY: &str = "fts_generation";

/// Rebuilds the full-text index from the channels table and marks it as up
/// to date. ~0.8 s for 250k channels; run it once per bulk change rather than
/// once per row.
fn rebuild_search_index(conn: &Connection) -> rusqlite::Result<()> {
    let _rebuilding = RebuildInProgress::start();
    conn.execute(
        "INSERT INTO channels_fts(channels_fts) VALUES('rebuild')",
        [],
    )?;
    // The trigram index is created by a later migration than the word index.
    let has_trigram_index = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'channels_tri'",
            [],
            |_| Ok(()),
        )
        .optional()?
        .is_some();
    if has_trigram_index {
        conn.execute(
            "INSERT INTO channels_tri(channels_tri) VALUES('rebuild')",
            [],
        )?;
    }
    conn.execute(
        "INSERT OR REPLACE INTO search_state (key, value) VALUES (?, 0)",
        params![SEARCH_INDEX_DIRTY_KEY],
    )?;
    // Lets every connection notice that its cached vocabulary is outdated.
    conn.execute(
        "INSERT INTO search_state (key, value) VALUES (?, 1)
         ON CONFLICT(key) DO UPDATE SET value = value + 1",
        params![SEARCH_INDEX_GENERATION_KEY],
    )?;
    Ok(())
}

/// The distinct words of all channel names with the number of channels
/// using each, as of one rebuild of the full-text index.
struct Vocabulary {
    generation: i64,
    terms: Vec<(String, u32)>,
}

static VOCABULARY: Mutex<Option<Arc<Vocabulary>>> = Mutex::new(None);

/// Returns the vocabulary of the current index, loading it on first use and
/// again after every rebuild (~80k words for a 250k-channel catalog).
fn vocabulary(conn: &Connection) -> rusqlite::Result<Arc<Vocabulary>> {
    let generation = conn
        .query_row(
            "SELECT value FROM search_state WHERE key = ?",
            params![SEARCH_INDEX_GENERATION_KEY],
            |row| row.get::<_, i64>(0),
        )
        .optional()?
        .unwrap_or(0);
    let mut cached = VOCABULARY.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(vocabulary) = cached.as_ref()
        && vocabulary.generation == generation
    {
        return Ok(vocabulary.clone());
    }
    // Words too short to be a correction target are never needed.
    let terms = conn
        .prepare("SELECT term, doc FROM channels_fts_vocab WHERE length(term) >= 3")?
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, u32>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let vocabulary = Arc::new(Vocabulary { generation, terms });
    *cached = Some(vocabulary.clone());
    Ok(vocabulary)
}

/// Whether any channel name contains `token` as a word (or, for the word
/// still being typed, as the start of a word).
fn token_is_known(conn: &Connection, token: &str, as_prefix: bool) -> rusqlite::Result<bool> {
    let fts_match = if as_prefix {
        format!("\"{token}\"*")
    } else {
        format!("\"{token}\"")
    };
    Ok(conn
        .prepare_cached("SELECT 1 FROM channels_fts WHERE channels_fts MATCH ? LIMIT 1")?
        .query_row(params![fts_match], |_| Ok(()))
        .optional()?
        .is_some())
}

/// Whether `token` occurs anywhere inside a channel name (substring tier).
fn token_is_substring(conn: &Connection, token: &str) -> rusqlite::Result<bool> {
    Ok(conn
        .prepare_cached("SELECT 1 FROM channels_tri WHERE channels_tri MATCH ? LIMIT 1")?
        .query_row(params![format!("\"{token}\"")], |_| Ok(()))
        .optional()?
        .is_some())
}

/// Typo tolerance: a query word that occurs in no channel name at all can
/// only produce an empty result, so it is replaced by the closest word of
/// the catalog ("esnp" -> "espn", "netflx" -> "netflix"). Words that do
/// occur are never touched. Returns `None` when nothing was corrected.
///
/// The decision only depends on the query and the catalog, not on the page
/// or the active filters, so paging and bulk actions stay consistent.
fn correct_typos(conn: &Connection, query: &SearchQuery) -> rusqlite::Result<Option<SearchQuery>> {
    let last = query.tokens.len() - 1;
    let mut corrected: Option<Vec<String>> = None;
    for (i, token) in query.tokens.iter().enumerate() {
        if search_text::max_typos(token.chars().count()) == 0
            || token_is_known(conn, token, i == last)?
            || token_is_substring(conn, token)?
        {
            continue;
        }
        let vocabulary = vocabulary(conn)?;
        let candidates = vocabulary
            .terms
            .iter()
            .map(|(term, count)| (term.as_str(), *count));
        if let Some(replacement) = search_text::best_correction(token, candidates) {
            corrected.get_or_insert_with(|| query.tokens.clone())[i] = replacement.to_string();
        }
    }
    Ok(corrected.map(|tokens| query.with_tokens(tokens)))
}

/// Records, in the caller's transaction, that channels were added, renamed or
/// removed without the full-text index being updated. The next search (or
/// `analyze`) rebuilds it; until then searches fall back to LIKE.
fn mark_search_index_dirty(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO search_state (key, value) VALUES (?, 1)",
        params![SEARCH_INDEX_DIRTY_KEY],
    )?;
    Ok(())
}

pub(crate) fn search_index_is_dirty(conn: &Connection) -> rusqlite::Result<bool> {
    let clean = conn
        .query_row(
            "SELECT value FROM search_state WHERE key = ?",
            params![SEARCH_INDEX_DIRTY_KEY],
            |row| row.get::<_, i64>(0),
        )
        .optional()?
        == Some(0);
    Ok(!clean)
}

/// Makes sure the full-text index reflects the channels table, rebuilding it
/// if a single-row change left it stale. Returns false when it cannot be used
/// right now (e.g. an import holds the write lock): callers then search with
/// LIKE instead of waiting.
fn ensure_search_index(conn: &mut Connection) -> bool {
    match search_index_is_dirty(conn) {
        Ok(false) => return true,
        Ok(true) => {}
        Err(e) => {
            log(format!("search index state unavailable: {e:?}"));
            return false;
        }
    }
    // Do not make the user wait on a long-running writer.
    let _ = conn.busy_timeout(Duration::from_millis(250));
    let rebuilt = (|| -> rusqlite::Result<()> {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if search_index_is_dirty(&tx)? {
            rebuild_search_index(&tx)?;
        }
        tx.commit()
    })();
    let _ = conn.busy_timeout(BUSY_TIMEOUT);
    match rebuilt {
        Ok(()) => true,
        Err(e) => {
            log(format!("search index rebuild postponed: {e:?}"));
            false
        }
    }
}

pub fn create_or_find_source_by_name(tx: &Transaction, source: &Source) -> Result<i64> {
    let id: Option<i64> = tx
        .query_row(
            "SELECT id FROM sources WHERE name = ?1",
            params![source.name],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(id) = id {
        return Ok(id);
    }
    tx.execute(
    "INSERT INTO sources (name, source_type, url, username, password, use_tvg_id, user_agent, max_streams, last_updated) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
    params![source.name, source.source_type.clone() as u8, source.url, source.username, source.password, source.use_tvg_id, source.user_agent, source.max_streams, chrono::Utc::now().timestamp()],
    )?;
    Ok(tx.last_insert_rowid())
}

pub fn insert_season(tx: &Transaction, season: Season) -> Result<i64> {
    tx.execute(
        r#"
        INSERT INTO seasons (name, image, series_id, season_number, source_id)
        VALUES (?, ?, ?, ?, ?)
        ON CONFLICT (series_id, season_number, source_id)
        DO UPDATE SET
          image = excluded.image,
          name = excluded.name
        "#,
        params![
            season.name,
            season.image,
            season.series_id,
            season.season_number,
            season.source_id,
        ],
    )?;
    Ok(tx.query_row(
        r#"
        SELECT id
        FROM seasons
        WHERE series_id = ?
        AND season_number = ?
        AND source_id = ?
      "#,
        params![season.series_id, season.season_number, season.source_id],
        |r| r.get(0),
    )?)
}

pub fn insert_channel(tx: &Transaction, channel: Channel) -> Result<()> {
    // Called once per channel during an import (hundreds of thousands of
    // times in one transaction): reuse the compiled statement.
    // variant_rep / variant_count keep their defaults here and are settled by
    // `recompute_variants` (in `analyze`, or by single-row callers).
    let derived = search_text::derive(
        &channel.name,
        channel.media_type,
        channel.series_id.is_some(),
        now_unix(),
    );
    // The full-text index is NOT updated here (per-row FTS writes make a bulk
    // import several times slower): bulk imports end with `analyze`, which
    // rebuilds it, and single-row callers mark it dirty.
    tx.prepare_cached(
        r#"
INSERT INTO channels (name, group_id, image, url, source_id, media_type, series_id, favorite, stream_id, tv_archive, season_id, episode_num, search_name, name_core, row_kind, variant_key, event_start, event_end_estimate, event_feed, prefix, sort_title, year)
VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
ON CONFLICT (name, source_id, url, series_id, season_id)
DO UPDATE SET
    url = excluded.url,
    media_type = excluded.media_type,
    stream_id = excluded.stream_id,
    image = excluded.image,
    series_id = excluded.series_id,
    tv_archive = excluded.tv_archive,
    season_id = excluded.season_id,
    search_name = excluded.search_name,
    name_core = excluded.name_core,
    row_kind = excluded.row_kind,
    variant_key = excluded.variant_key,
    event_start = excluded.event_start,
    event_end_estimate = excluded.event_end_estimate,
    event_feed = excluded.event_feed,
    prefix = excluded.prefix,
    sort_title = excluded.sort_title,
    year = excluded.year;
"#,
    )?
    .execute(params![
        channel.name,
        channel.group_id,
        channel.image,
        channel.url,
        channel.source_id,
        channel.media_type as u8,
        channel.series_id,
        channel.favorite,
        channel.stream_id,
        channel.tv_archive,
        channel.season_id,
        channel.episode_num,
        derived.search_name,
        derived.name_core,
        derived.row_kind,
        derived.variant_key,
        derived.event_start,
        derived.event_end_estimate,
        derived.event_feed,
        derived.prefix,
        derived.sort_title,
        derived.year,
    ])?;
    Ok(())
}

pub fn insert_channel_headers(tx: &Transaction, headers: ChannelHttpHeaders) -> Result<()> {
    tx.execute(
        r#"
INSERT OR IGNORE INTO channel_http_headers (channel_id, referrer, user_agent, http_origin, ignore_ssl)
VALUES (?, ?, ?, ?, ?);
"#,
        params![
            headers.channel_id,
            headers.referrer,
            headers.user_agent,
            headers.http_origin,
            headers.ignore_ssl
        ],
    )?;
    Ok(())
}

fn get_or_insert_group(
    tx: &Transaction,
    group: &str,
    image: &Option<String>,
    source_id: &i64,
    media_type: u8,
) -> Result<i64> {
    let rows_changed = tx.execute(
        r#"
        INSERT OR IGNORE INTO groups (name, image, source_id, media_type)
        VALUES (?, ?, ?, ?);
        "#,
        params![group, &image, source_id, media_type],
    )?;
    if rows_changed == 0 {
        return Ok(tx.query_row(
            "SELECT id FROM groups WHERE name = ? and source_id = ?",
            params![group, source_id],
            |row| row.get::<_, i64>("id"),
        )?);
    }
    Ok(tx.last_insert_rowid())
}

pub fn set_channel_group_id(
    groups: &mut HashMap<String, i64>,
    channel: &mut Channel,
    tx: &Transaction,
    source_id: &i64,
) -> Result<()> {
    if channel.group.is_none() {
        return Ok(());
    }
    if !groups.contains_key(channel.group.as_ref().unwrap()) {
        let id = get_or_insert_group(
            tx,
            channel.group.as_ref().unwrap(),
            &channel.image,
            source_id,
            channel.media_type,
        )?;
        groups.insert(channel.group.clone().unwrap(), id);
        channel.group_id = Some(id);
    } else {
        channel.group_id = groups
            .get(channel.group.as_ref().unwrap())
            .map(|x| x.to_owned());
    }
    Ok(())
}

pub fn get_channel_headers_by_id(id: i64) -> Result<Option<ChannelHttpHeaders>> {
    let sql = get_conn()?;
    let headers = sql
        .query_row(
            "SELECT * FROM channel_http_headers WHERE channel_id = ?",
            params![id],
            row_to_channel_headers,
        )
        .optional()?;
    Ok(headers)
}

fn row_to_channel_headers(row: &Row) -> Result<ChannelHttpHeaders, rusqlite::Error> {
    Ok(ChannelHttpHeaders {
        id: row.get("id")?,
        channel_id: row.get("channel_id")?,
        http_origin: row.get("http_origin")?,
        referrer: row.get("referrer")?,
        user_agent: row.get("user_agent")?,
        ignore_ssl: row.get("ignore_ssl")?,
    })
}

pub fn get_settings() -> Result<HashMap<String, String>> {
    let sql = get_conn()?;
    let map = sql
        .prepare("SELECT key, value FROM Settings")?
        .query_map([], |row| {
            let key: String = row.get(0)?;
            let value: String = row.get(1)?;
            Ok((key, value))
        })?
        .filter_map(Result::ok)
        .collect();
    Ok(map)
}

pub fn update_settings(map: HashMap<String, Option<String>>) -> Result<()> {
    let mut sql: PooledConnection<SqliteConnectionManager> = get_conn()?;
    let tx = sql.transaction()?;
    for (key, value) in map {
        tx.execute(
            r#"
            INSERT INTO Settings (key, value)
            VALUES (?1, ?2)
            ON CONFLICT(key) DO UPDATE SET value = ?2
            "#,
            params![key, value],
        )?;
    }
    tx.commit()?;
    Ok(())
}

/// How the text typed in the search box selects channels. `search` and
/// `bulk_update` build the same matcher, so a bulk action always applies to
/// exactly the rows the search shows.
#[derive(Debug, PartialEq)]
pub(crate) enum ChannelMatch {
    /// No text: every channel of the current view.
    All,
    /// Literal substring match on the raw name. Used inside a series (a few
    /// dozen episodes), for queries without any letter or digit, and as the
    /// fallback while the full-text index is unavailable.
    Like(Vec<String>),
    /// One or two characters: channels whose core name starts with them.
    CorePrefix {
        query: SearchQuery,
        upper_bound: String,
    },
    /// Three or more characters: every word present (any order, last word may
    /// be a prefix), via the full-text index. With `substring_match`, names
    /// that merely contain every word somewhere ("flix" in NETFLIX) are
    /// included as the lowest-ranked tier.
    Words {
        query: SearchQuery,
        fts_match: String,
        substring_match: Option<String>,
        /// The query is not the name of a permanent live channel, so live
        /// and upcoming events lead the results (see `rank_order`).
        events_first: bool,
        /// What the user follows and watches: breaks ties between equally
        /// relevant rows and orders events of the same state.
        prefs: Arc<crate::live_prefs::RankPrefs>,
    },
}

impl ChannelMatch {
    pub(crate) fn new(
        conn: &mut Connection,
        query: &str,
        use_keywords: bool,
        in_series: bool,
    ) -> Self {
        let query = query.trim();
        if query.is_empty() {
            return ChannelMatch::All;
        }
        let like = || ChannelMatch::Like(like_keywords(query, use_keywords));
        if in_series {
            return like();
        }
        let Some(parsed) = SearchQuery::parse(query) else {
            return like();
        };
        if !ensure_search_index(conn) {
            return like();
        }
        if parsed.char_len() <= 2 {
            return ChannelMatch::CorePrefix {
                upper_bound: search_text::prefix_upper_bound(&parsed.folded),
                query: parsed,
            };
        }
        // A word that exists nowhere in the catalog is most likely a typo.
        let parsed = match correct_typos(conn, &parsed) {
            Ok(Some(corrected)) => corrected,
            Ok(None) => parsed,
            Err(e) => {
                log(format!("typo correction skipped: {e:?}"));
                parsed
            }
        };
        let events_first = match names_a_permanent_channel(conn, &parsed.folded) {
            Ok(named) => !named,
            Err(e) => {
                log(format!("event ranking check skipped: {e:?}"));
                false
            }
        };
        ChannelMatch::Words {
            fts_match: parsed.fts_match(),
            substring_match: parsed.substring_match(),
            query: parsed,
            events_first,
            prefs: crate::live_prefs::RankPrefs::current(conn).unwrap_or_else(|e| {
                log(format!("live preferences skipped: {e:?}"));
                Arc::default()
            }),
        }
    }

    /// The folded (and possibly typo-corrected) query, when the text is
    /// matched through the search index rather than literally.
    pub(crate) fn search_query(&self) -> Option<&SearchQuery> {
        match self {
            ChannelMatch::CorePrefix { query, .. } | ChannelMatch::Words { query, .. } => {
                Some(query)
            }
            ChannelMatch::All | ChannelMatch::Like(_) => None,
        }
    }

    /// `INDEXED BY ...` for statements that also filter on the columns of
    /// the partial browse indexes: without it the planner walks one of those
    /// (every listable row) instead of the short name_core range.
    pub(crate) fn index_hint(&self) -> &'static str {
        match self {
            ChannelMatch::CorePrefix { .. } => "INDEXED BY index_channels_name_core",
            _ => "",
        }
    }

    /// `params()` as owned values, for statements assembled from parts.
    pub(crate) fn where_values(&self) -> Vec<rusqlite::types::Value> {
        owned_values(&self.params())
    }

    /// The WHERE fragment (bind `params()` to it, in order).
    pub(crate) fn where_sql(&self) -> String {
        match self {
            ChannelMatch::All => "1 = 1".to_string(),
            ChannelMatch::Like(keywords) => get_keywords_sql(keywords.len()),
            ChannelMatch::CorePrefix { .. } => "name_core >= ? AND name_core < ?".to_string(),
            ChannelMatch::Words {
                substring_match: None,
                ..
            } => "id IN (SELECT rowid FROM channels_fts WHERE channels_fts MATCH ?)".to_string(),
            ChannelMatch::Words {
                substring_match: Some(_),
                ..
            } => "id IN (SELECT rowid FROM channels_fts WHERE channels_fts MATCH ? \
                  UNION SELECT rowid FROM channels_tri WHERE channels_tri MATCH ?)"
                .to_string(),
        }
    }

    fn params(&self) -> Vec<&dyn rusqlite::ToSql> {
        match self {
            ChannelMatch::All => Vec::new(),
            ChannelMatch::Like(keywords) => to_to_sql(keywords),
            ChannelMatch::CorePrefix { query, upper_bound } => vec![&query.folded, upper_bound],
            ChannelMatch::Words {
                fts_match,
                substring_match,
                ..
            } => {
                let mut params: Vec<&dyn rusqlite::ToSql> = vec![fts_match];
                if let Some(substring_match) = substring_match {
                    params.push(substring_match);
                }
                params
            }
        }
    }

    /// ORDER BY terms ranking the matched rows by relevance, with the values
    /// to bind to them, or `None` when the rows are not ranked.
    ///
    /// 1. Provider separator rows (`##### X #####`) always last.
    /// 2. Event slots by what the clock says (`now_unix`):
    ///    live now, then upcoming (soonest first), then everything without a
    ///    schedule, then ended events (most recent first), then empty slots.
    ///    Events are only moved to the front like this when the query is not
    ///    the name of a permanent live channel (`events_first`): `warriors`,
    ///    `ufc` and `warriors nba` lead with the events.
    ///    When the query IS the name of a channel (`espn`), the channels
    ///    keep leading and the events on similarly labelled slots
    ///    (`ESPN+ 471`) stay in the normal order, except that one that is
    ///    live now comes right after the exact-name channels (tier 0.6
    ///    below).
    ///    Ended events and empty slots go to the back for every query.
    ///    Events in the same state are ordered by what the user follows
    ///    (`live_prefs::RankPrefs`) before time.
    /// 3. Match tier on the core name (for an event slot: the event title):
    ///    exact (0), an event that is live now (0.6), followed by more words
    ///    (1), prefix of a longer word (2),
    ///    phrase starting at any word of the full name (3), all words in any
    ///    order (4), words only found inside other words (5). Favorites and
    ///    recently watched channels get a boost that is deliberately smaller
    ///    than one tier, so an exact match always outranks a boosted weaker
    ///    match.
    /// 4. Rows of equal relevance: what the user follows first (preferences
    ///    never remove a row and never outrank a better match).
    /// 5. Among live events the main feed before alternate feeds; then live
    ///    channels before movies before series, shorter names first.
    fn rank_order(&self) -> Option<(String, Vec<rusqlite::types::Value>)> {
        use rusqlite::types::Value;
        let (query, in_word_index, events_first, preference) = match self {
            // One or two letters say nothing about an event.
            ChannelMatch::CorePrefix { query, .. } => (query, None, None, None),
            ChannelMatch::Words {
                query,
                fts_match,
                substring_match,
                events_first,
                prefs,
            } => (
                query,
                substring_match.as_ref().map(|_| fts_match),
                Some(*events_first),
                prefs.score_sql(),
            ),
            ChannelMatch::All | ChannelMatch::Like(_) => return None,
        };
        // Whether event rows may be moved to the front.
        let about_event = if events_first == Some(true) { "1" } else { "0" };
        // The preference score is 0..4, higher = closer to what the user
        // follows. Without preferences both terms are left out, so the
        // statement is exactly what it was.
        let personal = preference.is_some();
        let (preference, preference_values) = preference.unwrap_or_default();
        let (event_preference, tie_preference) = match personal {
            true => (
                format!(
                    "CASE WHEN event_start IS NOT NULL AND (? >= event_end_estimate OR ({about_event}))
             THEN -({preference}) ELSE 0 END,"
                ),
                format!("-({preference}),"),
            ),
            false => (String::new(), String::new()),
        };
        let text = |value: &str| Value::Text(value.to_string());
        let last_tier = match in_word_index {
            None => "ELSE 4",
            Some(_) => {
                "WHEN id IN (SELECT rowid FROM channels_fts WHERE channels_fts MATCH ?) THEN 4
            ELSE 5"
            }
        };
        let sql = format!(
            r#"(row_kind = 2),
        CASE
            WHEN event_start IS NULL THEN CASE WHEN row_kind = 1 THEN 4 ELSE 2 END
            WHEN ? >= event_end_estimate THEN 3
            WHEN NOT ({about_event}) THEN 2
            WHEN ? >= event_start THEN 0
            ELSE 1
        END,
        {event_preference}
        CASE WHEN event_start IS NULL THEN 0
             WHEN ? >= event_end_estimate THEN -event_start
             WHEN ? < event_start AND ({about_event}) THEN event_start
             ELSE 0 END,
        CASE
            WHEN name_core = ? THEN 0
            WHEN event_start IS NOT NULL AND ? >= event_start AND ? < event_end_estimate THEN 0.6
            WHEN name_core LIKE ? || ' %' THEN 1
            WHEN name_core LIKE ? || '%' THEN 2
            WHEN (' ' || search_name) LIKE '% ' || ? || '%' THEN 3
            {last_tier}
        END
        - (CASE WHEN favorite = 1 THEN 0.5 ELSE 0 END)
        - (CASE WHEN last_watched IS NOT NULL THEN 0.3 ELSE 0 END),
        {tie_preference}
        CASE WHEN event_start IS NOT NULL AND ? >= event_start AND ? < event_end_estimate
             THEN event_feed ELSE 0 END,
        (row_kind = 1),
        media_type,
        length(name_core)"#
        );
        // In the order the placeholders appear above.
        let now = Value::Integer(now_unix());
        let mut values = vec![now.clone(); 2];
        if personal {
            values.push(now.clone());
            values.extend(preference_values.iter().cloned());
        }
        values.extend([now.clone(), now.clone()]);
        values.push(text(&query.folded));
        values.extend([now.clone(), now.clone()]);
        values.extend(vec![text(&query.folded); 3]);
        if let Some(fts_match) = in_word_index {
            values.push(text(fts_match));
        }
        values.extend(preference_values);
        values.extend([now.clone(), now]);
        Some((sql, values))
    }

    /// The ORDER BY terms of `rank_order`.
    pub(crate) fn rank_order_sql(&self) -> Option<String> {
        self.rank_order().map(|(sql, _)| sql)
    }

    /// The values to bind to `rank_order_sql`, in order.
    pub(crate) fn rank_order_values(&self) -> Vec<rusqlite::types::Value> {
        self.rank_order()
            .map(|(_, values)| values)
            .unwrap_or_default()
    }
}

/// Whether some permanent live channel is called exactly `query` (folded):
/// then the user most likely wants that channel, not an event that merely
/// runs on a slot with a similar label.
fn names_a_permanent_channel(conn: &Connection, query: &str) -> rusqlite::Result<bool> {
    Ok(conn
        .prepare_cached(
            "SELECT 1 FROM channels INDEXED BY index_channels_name_core
             WHERE name_core = ? AND media_type = 0 AND row_kind = 0
             AND event_start IS NULL AND url IS NOT NULL AND hidden = 0
             LIMIT 1",
        )?
        .query_row(params![query], |_| Ok(()))
        .optional()?
        .is_some())
}

pub fn search(filters: Filters) -> Result<Vec<Channel>> {
    if filters.view_type == view_type::CATEGORIES
        && filters.group_id.is_none()
        && filters.series_id.is_none()
    {
        return search_group(filters);
    }
    if filters.view_type == view_type::HIDDEN {
        return search_hidden(filters);
    }
    if filters.series_id.is_some() && filters.season.is_none() {
        return search_series(filters);
    }
    let mut sql = get_conn()?;
    let offset = page_offset(filters.page);
    let media_types = match filters.series_id.is_some() {
        true => vec![1],
        false => filters.media_types.clone().context("no media types")?,
    };
    let matcher = ChannelMatch::new(
        &mut sql,
        filters.query.as_deref().unwrap_or_default(),
        filters.use_keywords,
        filters.series_id.is_some(),
    );
    // ANALYZE runs right after an import, when no channel is a favorite and
    // no episode exists, so the statistics call these indexes useless and
    // the planner scans the whole table instead (measured: 30-40 ms instead
    // of well under 1 ms). Name the index for the two affected views.
    let index_hint = if filters.season.is_some() {
        "INDEXED BY index_channels_season_id"
    } else if filters.view_type == view_type::FAVORITES && filters.series_id.is_none() {
        "INDEXED BY index_channel_favorite"
    } else {
        ""
    };
    // Episodes of a season also carry that season's number.
    let season_column = if filters.season.is_some() {
        ", (SELECT s.season_number FROM seasons s WHERE s.id = CHANNELS.season_id) AS season_number"
    } else {
        ""
    };
    let mut sql_query = format!(
        r#"
        SELECT *{season_column} FROM CHANNELS {index_hint}
        WHERE ({})
        AND media_type IN ({})
        AND source_id IN ({})
        AND url IS NOT NULL
        AND hidden = 0"#,
        matcher.where_sql(),
        generate_placeholders(media_types.len()),
        generate_placeholders(filters.source_ids.len()),
    );
    if filters.view_type == view_type::FAVORITES && filters.series_id.is_none() {
        sql_query += "\nAND favorite = 1";
    }

    if filters.series_id.is_some() {
        sql_query += "\nAND series_id = ?";
    } else if filters.group_id.is_some() {
        sql_query += "\nAND group_id = ?";
    }
    if filters.season.is_some() {
        sql_query += "\nAND season_id = ?";
    }
    if filters.view_type == view_type::HISTORY {
        sql_query += "\nAND last_watched IS NOT NULL";
    }
    let order = match filters.sort {
        sort_type::ALPHABETICAL_DESC => "DESC",
        _ => "ASC",
    };
    // Every branch ends on the primary key so that LIMIT/OFFSET paging is
    // deterministic; "provider" order is the insertion (id) order.
    let rank_order = matcher.rank_order_sql();
    if let Some(ref rank_order) = rank_order {
        // A text search is ordered by relevance; the chosen sort only breaks
        // ties between equally relevant rows.
        sql_query += "\nORDER BY ";
        sql_query += rank_order;
        if filters.sort != sort_type::PROVIDER {
            sql_query += &format!(", name {order}");
        }
        sql_query += ", id ASC";
    } else if filters.view_type == view_type::HISTORY {
        sql_query += "\nORDER BY last_watched DESC, id DESC";
    } else if filters.season.is_some() {
        sql_query += &format!("\nORDER BY episode_num {0}, name {0}, id {0}", order)
    } else if filters.sort != sort_type::PROVIDER {
        sql_query += &format!("\nORDER BY name {0}, id {0}", order);
    } else {
        sql_query += "\nORDER BY id ASC";
    }
    sql_query += "\nLIMIT ?, ?";
    let mut params: Vec<&dyn rusqlite::ToSql> = matcher.params();
    params.extend(to_to_sql(&media_types));
    params.extend(to_to_sql(&filters.source_ids));
    if let Some(ref series_id) = filters.series_id {
        params.push(series_id);
    } else if let Some(ref group) = filters.group_id {
        params.push(group);
    }
    if let Some(ref season) = filters.season {
        params.push(season);
    }
    let rank_values = matcher.rank_order_values();
    params.extend(
        rank_values
            .iter()
            .map(|value| value as &dyn rusqlite::ToSql),
    );
    params.push(&offset);
    params.push(&PAGE_SIZE);
    let mut stmt = sql.prepare_cached(&sql_query)?;
    let rows = stmt.query_map(params_from_iter(params), row_to_channel)?;
    collect_rows(rows)
}

fn search_series(filters: Filters) -> Result<Vec<Channel>> {
    let sql = get_conn()?;
    let offset = page_offset(filters.page);
    let query = filters.query.unwrap_or_default();
    let keywords = like_keywords(&query, filters.use_keywords);
    let mut sql_query = format!(
        r#"
      SELECT *
      FROM seasons
      WHERE ({})
      AND source_id = ?
      AND series_id = ?
      "#,
        get_keywords_sql(keywords.len()),
    );
    let order = match filters.sort {
        sort_type::ALPHABETICAL_DESC => "DESC",
        _ => "ASC",
    };
    sql_query += &format!("\nORDER BY season_number {0}, id {0}", order);
    sql_query += "\nLIMIT ?, ?";
    let mut params: Vec<&dyn rusqlite::ToSql> =
        Vec::with_capacity(2 + filters.source_ids.len() + keywords.len());
    params.extend(to_to_sql(&keywords));
    params.push(filters.source_ids.first().context("no source ids")?);
    params.push(filters.series_id.as_ref().context("no series id")?);
    params.push(&offset);
    params.push(&PAGE_SIZE);
    let mut stmt = sql.prepare(&sql_query)?;
    let rows = stmt.query_map(params_from_iter(params), season_row_to_channel)?;
    collect_rows(rows)
}

fn season_row_to_channel(row: &Row) -> std::result::Result<Channel, rusqlite::Error> {
    Ok(Channel {
        id: row.get("id")?,
        image: row.get("image")?,
        favorite: false,
        group: None,
        group_id: None,
        media_type: media_type::SEASON,
        name: row.get("name")?,
        series_id: row.get("series_id")?,
        season_id: None,
        source_id: None,
        stream_id: None,
        tv_archive: None,
        url: None,
        episode_num: None,
        hidden: Some(false),
        season_number: known_season_number(row.get("season_number")?),
    })
}

/// A season the provider gave no number is stored under this placeholder
/// (`NO_SEASON_NUMBER` in xtream.rs).
pub(crate) const UNNUMBERED_SEASON: i64 = -9999;

/// The season number to show, None for the placeholder.
fn known_season_number(season_number: Option<i64>) -> Option<i64> {
    season_number.filter(|number| *number != UNNUMBERED_SEASON)
}

use crate::bulk_action_type;

fn get_action_params(action: u8) -> Result<(&'static str, u8)> {
    match action {
        bulk_action_type::HIDE => Ok((bulk_action_type::FIELD_HIDDEN, 1)),
        bulk_action_type::UNHIDE => Ok((bulk_action_type::FIELD_HIDDEN, 0)),
        bulk_action_type::FAVORITE => Ok((bulk_action_type::FIELD_FAVORITE, 1)),
        bulk_action_type::UNFAVORITE => Ok((bulk_action_type::FIELD_FAVORITE, 0)),
        _ => Err(anyhow!("Invalid action")),
    }
}

pub fn bulk_update(filters: Filters, action: u8) -> Result<()> {
    if filters.series_id.is_some() && filters.season.is_none() {
        return Ok(());
    }

    let (field, value) = get_action_params(action)?;

    let query = filters.query.as_deref().unwrap_or("");
    let keywords = like_keywords(query, filters.use_keywords);

    if filters.view_type == view_type::CATEGORIES
        && filters.group_id.is_none()
        && filters.series_id.is_none()
    {
        return apply_bulk_categories(&filters, field, value, &keywords);
    }

    if filters.view_type == view_type::HIDDEN {
        apply_bulk_hidden(&filters, field, value, &keywords)?;
    } else {
        apply_bulk_channels(&filters, field, value, query)?;
    }
    if field == bulk_action_type::FIELD_HIDDEN {
        let conn = get_conn()?;
        recompute_variants(&conn, VariantScope::All)?;
    }
    Ok(())
}

fn apply_bulk_categories(
    filters: &Filters,
    field: &str,
    value: u8,
    keywords: &[String],
) -> Result<()> {
    if field == bulk_action_type::FIELD_FAVORITE {
        return Ok(());
    }

    let sql = get_conn()?;
    let media_types = filters
        .media_types
        .as_ref()
        .context("media types not found")?;

    let mut sql_query = format!(
        r#"
        UPDATE groups
        SET {} = {}
        WHERE ({})
        AND source_id in ({})
        AND (media_type IS NULL OR media_type in ({}))
        "#,
        field,
        value,
        get_keywords_sql(keywords.len()),
        generate_placeholders(filters.source_ids.len()),
        generate_placeholders(media_types.len())
    );

    sql_query += "\nAND hidden = 0";

    let mut params: Vec<&dyn rusqlite::ToSql> =
        Vec::with_capacity(keywords.len() + filters.source_ids.len() + media_types.len());
    params.extend(to_to_sql(keywords));
    params.extend(to_to_sql(&filters.source_ids));
    params.extend(to_to_sql(media_types));

    sql.execute(&sql_query, params_from_iter(params))?;
    Ok(())
}

fn apply_bulk_hidden(filters: &Filters, field: &str, value: u8, keywords: &[String]) -> Result<()> {
    let sql = get_conn()?;
    let media_types = match filters.series_id.is_some() {
        true => vec![1],
        false => filters
            .media_types
            .clone()
            .context("media types not found")?,
    };

    let mut params: Vec<&dyn rusqlite::ToSql> = Vec::new();

    let sql_query_channels = format!(
        r#"
        UPDATE channels
        SET {} = {}
        WHERE ({})
        AND media_type IN ({})
        AND source_id IN ({})
        AND url IS NOT NULL
        AND hidden = 1
        "#,
        field,
        value,
        get_keywords_sql(keywords.len()),
        generate_placeholders(media_types.len()),
        generate_placeholders(filters.source_ids.len())
    );
    params.extend(to_to_sql(keywords));
    params.extend(to_to_sql(&media_types));
    params.extend(to_to_sql(&filters.source_ids));

    sql.execute(&sql_query_channels, params_from_iter(params))?;

    if field != bulk_action_type::FIELD_FAVORITE {
        let mut params_groups: Vec<&dyn rusqlite::ToSql> = Vec::new();
        let sql_query_groups = format!(
            r#"
            UPDATE groups
            SET {} = {}
            WHERE ({})
            AND source_id IN ({})
            AND (media_type IS NULL OR media_type IN ({}))
            AND hidden = 1
            "#,
            field,
            value,
            get_keywords_sql(keywords.len()),
            generate_placeholders(filters.source_ids.len()),
            generate_placeholders(media_types.len())
        );
        params_groups.extend(to_to_sql(keywords));
        params_groups.extend(to_to_sql(&filters.source_ids));
        params_groups.extend(to_to_sql(&media_types));
        sql.execute(&sql_query_groups, params_from_iter(params_groups))?;
    }
    Ok(())
}

fn apply_bulk_channels(filters: &Filters, field: &str, value: u8, query: &str) -> Result<()> {
    let mut sql = get_conn()?;
    let media_types = match filters.series_id.is_some() {
        true => vec![1],
        false => filters
            .media_types
            .clone()
            .context("media types not found")?,
    };

    // Same matcher as `search`, so the action hits exactly the listed rows.
    let matcher = ChannelMatch::new(
        &mut sql,
        query,
        filters.use_keywords,
        filters.series_id.is_some(),
    );

    let mut sql_query = format!(
        r#"
        UPDATE channels
        SET {} = {}
        WHERE ({})
        AND media_type IN ({})
        AND source_id IN ({})
        AND url IS NOT NULL
        AND hidden = 0"#,
        field,
        value,
        matcher.where_sql(),
        generate_placeholders(media_types.len()),
        generate_placeholders(filters.source_ids.len()),
    );

    if filters.view_type == view_type::FAVORITES && filters.series_id.is_none() {
        sql_query += "\nAND favorite = 1";
    }

    if filters.series_id.is_some() {
        sql_query += "\nAND series_id = ?";
    } else if filters.group_id.is_some() {
        sql_query += "\nAND group_id = ?";
    }
    if filters.season.is_some() {
        sql_query += "\nAND season_id = ?";
    }

    if filters.view_type == view_type::HISTORY {
        sql_query += "\nAND last_watched IS NOT NULL";
    }

    let mut params: Vec<&dyn rusqlite::ToSql> = matcher.params();
    params.extend(to_to_sql(&media_types));
    params.extend(to_to_sql(&filters.source_ids));
    if let Some(ref series_id) = filters.series_id {
        params.push(series_id);
    } else if let Some(ref group) = filters.group_id {
        params.push(group);
    }
    if let Some(ref season) = filters.season {
        params.push(season);
    }

    sql.execute(&sql_query, params_from_iter(params))?;
    Ok(())
}

fn search_hidden(filters: Filters) -> Result<Vec<Channel>> {
    let sql = get_conn()?;
    let offset = page_offset(filters.page);

    let media_types = match filters.series_id.is_some() {
        true => vec![1],
        false => filters.media_types.clone().context("no media types")?,
    };

    let query = filters.query.unwrap_or_default();
    let keywords = like_keywords(&query, filters.use_keywords);

    let keywords_sql = get_keywords_sql(keywords.len());
    let media_placeholders = generate_placeholders(media_types.len());
    let source_placeholders = generate_placeholders(filters.source_ids.len());

    let sql_query = format!(
        r#"
        SELECT id, image, name, series_id, source_id, stream_id, tv_archive, url, episode_num, hidden, media_type, NULL as group_id, NULL as season_id, favorite
        FROM channels
        WHERE ({})
        AND media_type IN ({})
        AND source_id IN ({})
        AND hidden = 1
        UNION ALL
        SELECT id, image, name, NULL as series_id, source_id, NULL as stream_id, NULL as tv_archive, NULL as url, NULL as episode_num, hidden, 3 as media_type, NULL as group_id, NULL as season_id, 0 as favorite
        FROM groups
        WHERE ({})
        AND source_id IN ({})
        AND (media_type IS NULL OR media_type IN ({}))
        AND hidden = 1
        ORDER BY name ASC, media_type ASC, id ASC
        LIMIT ?, ?
        "#,
        keywords_sql,
        media_placeholders,
        source_placeholders,
        keywords_sql,
        source_placeholders,
        media_placeholders
    );

    let mut params: Vec<&dyn rusqlite::ToSql> = Vec::new();

    // Channels params
    params.extend(to_to_sql(&keywords));
    params.extend(to_to_sql(&media_types));
    params.extend(to_to_sql(&filters.source_ids));

    // Groups params
    params.extend(to_to_sql(&keywords));
    params.extend(to_to_sql(&filters.source_ids));
    params.extend(to_to_sql(&media_types));

    params.push(&offset);
    params.push(&PAGE_SIZE);

    let mut stmt = sql.prepare(&sql_query)?;
    let rows = stmt.query_map(params_from_iter(params), row_to_channel)?;
    collect_rows(rows)
}

/// Copies bound parameters into owned values (all of them are text here).
fn owned_values(params: &[&dyn rusqlite::ToSql]) -> Vec<rusqlite::types::Value> {
    params
        .iter()
        .map(|param| match param.to_sql() {
            Ok(value) => match value {
                rusqlite::types::ToSqlOutput::Borrowed(value) => value.into(),
                rusqlite::types::ToSqlOutput::Owned(value) => value,
                _ => rusqlite::types::Value::Null,
            },
            Err(_) => rusqlite::types::Value::Null,
        })
        .collect()
}

fn to_to_sql<T: rusqlite::ToSql>(values: &[T]) -> Vec<&dyn rusqlite::ToSql> {
    values.iter().map(|x| x as &dyn rusqlite::ToSql).collect()
}

/// Offset of the first row of a 1-based page. Page 0 is treated as page 1 and
/// the arithmetic cannot overflow for any `u32` page.
fn page_offset(page: u32) -> i64 {
    (i64::from(page.max(1)) - 1) * i64::from(PAGE_SIZE)
}

/// Escapes the LIKE wildcards so user input is always matched literally.
/// Patterns built from this must be used with `ESCAPE '\'`.
fn escape_like(term: &str) -> String {
    let mut escaped = String::with_capacity(term.len());
    for c in term.chars() {
        if matches!(c, '\\' | '%' | '_') {
            escaped.push('\\');
        }
        escaped.push(c);
    }
    escaped
}

/// Turns the raw search box content into LIKE patterns. Surrounding
/// whitespace is ignored; an empty query yields no pattern at all (which
/// `get_keywords_sql` turns into "match everything").
fn like_keywords(query: &str, use_keywords: bool) -> Vec<String> {
    let query = query.trim();
    if query.is_empty() {
        return Vec::new();
    }
    match use_keywords {
        true => query
            .split_whitespace()
            .map(|f| format!("%{}%", escape_like(f)))
            .collect(),
        false => vec![format!("%{}%", escape_like(query))],
    }
}

fn get_keywords_sql(size: usize) -> String {
    if size == 0 {
        return "1 = 1".to_string();
    }
    std::iter::repeat(r"name LIKE ? ESCAPE '\'")
        .take(size)
        .collect::<Vec<_>>()
        .join(" AND ")
}

/// Collects mapped rows, surfacing the first row that fails to map instead of
/// silently dropping it (a dropped row shortens the page, which the frontend
/// reads as "no more results").
fn collect_rows<T>(rows: impl Iterator<Item = rusqlite::Result<T>>) -> Result<Vec<T>> {
    rows.collect::<rusqlite::Result<Vec<T>>>()
        .context("Failed to read a result row")
}

pub(crate) fn generate_placeholders(size: usize) -> String {
    std::iter::repeat("?")
        .take(size)
        .collect::<Vec<_>>()
        .join(",")
}

pub fn series_has_episodes(series_id: u64, source_id: i64) -> Result<bool> {
    let sql = get_conn()?;
    // INDEXED BY: see the note on index hints in `search`.
    let series_exists = sql
        .query_row(
            r#"
      SELECT 1
      FROM channels INDEXED BY index_channel_series_id
      WHERE series_id = ? AND source_id = ?
      LIMIT 1
    "#,
            params![series_id, source_id],
            |row| row.get::<_, u8>(0),
        )
        .optional()?
        .is_some();
    Ok(series_exists)
}

fn to_sql_like(query: Option<String>) -> String {
    query.map(|x| format!("%{x}%")).unwrap_or("%".to_string())
}

pub fn search_group(filters: Filters) -> Result<Vec<Channel>> {
    let sql = get_conn()?;
    let offset = page_offset(filters.page);
    let query = filters.query.unwrap_or_default();
    let media_types = filters.media_types.context("no media types")?;
    let keywords = like_keywords(&query, filters.use_keywords);
    let mut params: Vec<&dyn rusqlite::ToSql> = Vec::with_capacity(2 + filters.source_ids.len());
    let mut sql_query = format!(
        r#"
        SELECT *
        FROM groups
        WHERE ({})
        AND source_id in ({})
        AND (media_type IS NULL OR media_type in ({}))
    "#,
        get_keywords_sql(keywords.len()),
        generate_placeholders(filters.source_ids.len()),
        generate_placeholders(media_types.len())
    );
    sql_query += "\nAND hidden = 0";
    if filters.sort != sort_type::PROVIDER {
        let order = match filters.sort {
            sort_type::ALPHABETICAL_ASC => "ASC",
            sort_type::ALPHABETICAL_DESC => "DESC",
            _ => "ASC",
        };
        sql_query += &format!("\nORDER BY name {0}, id {0}", order);
    } else {
        sql_query += "\nORDER BY id ASC";
    }
    sql_query += "\nLIMIT ?, ?";
    params.extend(to_to_sql(&keywords));
    params.extend(to_to_sql(&filters.source_ids));
    params.extend(to_to_sql(&media_types));
    params.push(&offset);
    params.push(&PAGE_SIZE);
    let mut stmt = sql.prepare(&sql_query)?;
    let rows = stmt.query_map(params_from_iter(params), row_to_group)?;
    collect_rows(rows)
}

fn row_to_group(row: &Row) -> std::result::Result<Channel, rusqlite::Error> {
    let channel = Channel {
        id: row.get("id")?,
        name: row.get("name")?,
        group: None,
        image: row.get("image")?,
        media_type: media_type::GROUP,
        url: None,
        series_id: None,
        group_id: None,
        favorite: false,
        source_id: row.get("source_id")?,
        stream_id: None,
        tv_archive: None,
        season_id: None,
        episode_num: None,
        hidden: row.get("hidden")?,
        season_number: None,
    };
    Ok(channel)
}

pub(crate) fn row_to_channel(row: &Row) -> std::result::Result<Channel, rusqlite::Error> {
    let channel = Channel {
        id: row.get("id")?,
        name: row.get("name")?,
        group_id: row.get("group_id")?,
        image: row.get("image")?,
        media_type: row.get("media_type")?,
        source_id: row.get("source_id")?,
        url: row.get("url")?,
        favorite: row.get::<_, Option<bool>>("favorite")?.unwrap_or(false),
        episode_num: row.get("episode_num")?,
        series_id: None,
        group: None,
        stream_id: row.get("stream_id")?,
        tv_archive: row.get("tv_archive")?,
        season_id: row.get("season_id")?,
        hidden: row.get("hidden")?,
        // Only the episode listing of a season selects this column.
        season_number: known_season_number(
            row.get::<_, Option<i64>>("season_number").ok().flatten(),
        ),
    };
    Ok(channel)
}

pub fn delete_channels_by_source(tx: &Transaction, source_id: i64) -> Result<()> {
    mark_search_index_dirty(tx)?;
    tx.execute(
        r#"
        DELETE FROM channels
        WHERE source_id = ?
    "#,
        params![source_id.to_string()],
    )?;
    Ok(())
}

pub fn delete_seasons_by_source(tx: &Transaction, source_id: i64) -> Result<()> {
    tx.execute(
        r#"
        DELETE FROM seasons
        WHERE source_id = ?
    "#,
        params![source_id],
    )?;
    Ok(())
}

pub fn delete_groups_by_source(tx: &Transaction, source_id: i64) -> Result<()> {
    tx.execute(
        r#"
        DELETE FROM groups
        WHERE source_id = ?
    "#,
        params!(source_id),
    )?;
    Ok(())
}

pub fn delete_source(id: i64) -> Result<()> {
    with_bulk_conn(|conn| {
        let tx = conn.transaction()?;
        delete_source_tx(&tx, id)?;
        tx.commit()?;
        Ok(())
    })
}

/// Deletes a source and everything that belongs to it. Runs inside one
/// transaction so that a failure cannot leave a half-deleted source behind.
fn delete_source_tx(tx: &Transaction, id: i64) -> Result<()> {
    delete_channels_by_source(tx, id)?;
    delete_groups_by_source(tx, id)?;
    delete_seasons_by_source(tx, id)?;
    let count = tx.execute(
        r#"
        DELETE FROM sources
        WHERE id = ?;
    "#,
        params![id],
    )?;
    if count != 1 {
        return Err(anyhow!("No sources were deleted"));
    }
    analyze(tx)?;
    Ok(())
}

pub fn get_channel_count_by_source(id: i64) -> Result<u64> {
    let sql = get_conn()?;
    let count = sql.query_row(
        "SELECT COUNT(*) FROM channels WHERE source_id = ?",
        params![id],
        |row| row.get::<_, u64>(0),
    )?;
    Ok(count)
}

pub fn source_name_exists(name: &str) -> Result<bool> {
    let sql = get_conn()?;
    Ok(sql
        .query_row(
            r#"
    SELECT 1
    FROM sources
    WHERE name = ?1
    "#,
            [name],
            |row| row.get::<_, u8>(0),
        )
        .optional()?
        .is_some())
}

pub fn favorite_channel(channel_id: i64, favorite: bool) -> Result<()> {
    let sql = get_conn()?;
    sql.execute(
        r#"
        UPDATE channels
        SET favorite = ?1
        WHERE id = ?2
    "#,
        params![favorite, channel_id],
    )?;
    Ok(())
}

pub fn hide_channel(channel_id: i64, hidden: bool) -> Result<()> {
    let sql = get_conn()?;
    sql.execute(
        r#"
        UPDATE channels
        SET hidden = ?1
        WHERE id = ?2
    "#,
        params![hidden, channel_id],
    )?;
    // Another member may now have to stand for the group.
    recompute_variants(&sql, VariantScope::GroupOf(channel_id))?;
    Ok(())
}

pub fn hide_group(group_id: i64, hidden: bool) -> Result<()> {
    let sql = get_conn()?;
    sql.execute(
        r#"
        UPDATE groups
        SET hidden = ?1
        WHERE id = ?2
    "#,
        params![hidden, group_id],
    )?;
    Ok(())
}

pub fn remove_last_watched(channel_id: i64) -> Result<()> {
    let sql = get_conn()?;
    sql.execute(
        r#"
        UPDATE channels
        SET last_watched = NULL
        WHERE id = ?1
    "#,
        params![channel_id],
    )?;
    Ok(())
}

pub fn get_sources() -> Result<Vec<Source>> {
    let sql = get_conn()?;
    let sources: Vec<Source> = sql
        .prepare("SELECT * FROM sources")?
        .query_map([], row_to_source)?
        .filter_map(Result::ok)
        .collect();
    Ok(sources)
}

pub fn get_sources_by_type(source_type: u8) -> Result<Vec<Source>> {
    let sql = get_conn()?;
    let sources: Vec<Source> = sql
        .prepare("SELECT * FROM sources WHERE source_type = ?")?
        .query_map([source_type], row_to_source)?
        .filter_map(Result::ok)
        .collect();
    Ok(sources)
}

pub fn get_enabled_sources() -> Result<Vec<Source>> {
    let sql = get_conn()?;
    let sources: Vec<Source> = sql
        .prepare("SELECT * FROM sources WHERE enabled = 1")?
        .query_map([], row_to_source)?
        .filter_map(Result::ok)
        .collect();
    Ok(sources)
}

fn row_to_source(row: &Row) -> std::result::Result<Source, rusqlite::Error> {
    Ok(Source {
        id: row.get("id")?,
        name: row.get("name")?,
        username: row.get("username")?,
        password: row.get("password")?,
        url: row.get("url")?,
        source_type: row.get("source_type")?,
        url_origin: None,
        enabled: row.get("enabled")?,
        use_tvg_id: row.get("use_tvg_id")?,
        user_agent: row.get("user_agent")?,
        max_streams: row.get("max_streams")?,
        stream_user_agent: row.get("stream_user_agent")?,
        last_updated: row.get("last_updated")?,
    })
}

pub fn get_source_from_id(source_id: i64) -> Result<Source> {
    let sql = get_conn()?;
    Ok(sql.query_row(
        r#"
    SELECT * FROM sources where id = ?"#,
        [source_id],
        row_to_source,
    )?)
}

pub fn set_source_enabled(value: bool, source_id: i64) -> Result<()> {
    let sql = get_conn()?;
    sql.execute(
        r#"
        UPDATE sources
        SET enabled = ?
        WHERE id = ?
    "#,
        params![value, source_id],
    )?;
    Ok(())
}

pub fn add_custom_channel(tx: &Transaction, channel: CustomChannel) -> Result<()> {
    let source_id = channel.data.source_id;
    insert_channel(tx, channel.data)?;
    // Read now: the statements below insert rows of their own, after which
    // `last_insert_rowid` no longer names the channel.
    let channel_id = tx.last_insert_rowid();
    mark_search_index_dirty(tx)?;
    if let Some(source_id) = source_id {
        recompute_variants(tx, VariantScope::Source(source_id))?;
    }
    if let Some(mut headers) = channel.headers {
        if channel_headers_empty(&headers) {
            return Ok(());
        }
        headers.channel_id = Some(channel_id);
        insert_channel_headers(tx, headers)?;
    }
    Ok(())
}

fn channel_headers_empty(headers: &ChannelHttpHeaders) -> bool {
    return headers.ignore_ssl.is_none()
        && headers.http_origin.is_none()
        && headers.referrer.is_none()
        && headers.user_agent.is_none();
}

pub fn get_custom_source(name: String) -> Source {
    Source {
        id: None,
        name: name.to_string(),
        enabled: true,
        username: None,
        password: None,
        source_type: source_type::CUSTOM,
        url: None,
        url_origin: None,
        use_tvg_id: None,
        user_agent: None,
        max_streams: None,
        stream_user_agent: None,
        last_updated: None,
    }
}

pub fn edit_custom_channel(channel: CustomChannel) -> Result<()> {
    let mut sql = get_conn()?;
    let tx = sql.transaction()?;
    match edit_custom_channel_tx(channel, &tx) {
        Ok(_) => {
            tx.commit()?;
            Ok(())
        }
        Err(e) => {
            tx.rollback().unwrap_or_else(|e| log(format!("{:?}", e)));
            return Err(e);
        }
    }
}

fn edit_custom_channel_tx(channel: CustomChannel, tx: &Transaction) -> Result<()> {
    let derived = search_text::derive(
        &channel.data.name,
        channel.data.media_type,
        channel.data.series_id.is_some(),
        now_unix(),
    );
    tx.execute(
        r#"
        UPDATE channels
        SET name = ?, image = ?, url = ?, media_type = ?, group_id = ?,
            search_name = ?, name_core = ?, row_kind = ?,
            variant_key = ?, variant_rep = 1, variant_count = 1,
            event_start = ?, event_end_estimate = ?, event_feed = ?, prefix = ?,
            sort_title = ?, year = ?
        WHERE id = ?
    "#,
        params![
            channel.data.name,
            channel.data.image,
            channel.data.url,
            channel.data.media_type,
            channel.data.group_id,
            derived.search_name,
            derived.name_core,
            derived.row_kind,
            derived.variant_key,
            derived.event_start,
            derived.event_end_estimate,
            derived.event_feed,
            derived.prefix,
            derived.sort_title,
            derived.year,
            channel.data.id
        ],
    )?;
    mark_search_index_dirty(tx)?;
    // The old and the new variant group of the channel both changed.
    let source_id: Option<i64> = tx
        .query_row(
            "SELECT source_id FROM channels WHERE id = ?",
            params![channel.data.id],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    if let Some(source_id) = source_id {
        recompute_variants(tx, VariantScope::Source(source_id))?;
    }
    if let Some(mut headers) = channel.headers {
        headers.channel_id = channel.data.id;
        tx.execute(
            r#"
            INSERT INTO channel_http_headers (referrer, user_agent, http_origin, ignore_ssl, channel_id)
            VALUES (?1, ?2, ?3, ?4, ?5)
            ON CONFLICT(channel_id) DO UPDATE SET
                referrer = ?1,
                user_agent = ?2,
                http_origin = ?3,
                ignore_ssl = ?4
        "#,
            params![
                headers.referrer,
                headers.user_agent,
                headers.http_origin,
                headers.ignore_ssl,
                headers.channel_id
            ],
        )?;
    } else {
        tx.execute(
            "DELETE FROM channel_http_headers WHERE channel_id = ?",
            params![channel.data.id],
        )?;
    }
    Ok(())
}

pub fn delete_custom_channel(id: i64) -> Result<()> {
    do_tx(|tx| {
        let source_id: Option<i64> = tx
            .query_row(
                "SELECT source_id FROM channels WHERE id = ?",
                params![id],
                |row| row.get(0),
            )
            .optional()?
            .flatten();
        tx.execute("DELETE FROM channels WHERE id = ?", params![id])?;
        mark_search_index_dirty(tx)?;
        if let Some(source_id) = source_id {
            recompute_variants(tx, VariantScope::Source(source_id))?;
        }
        Ok(())
    })
}

pub fn group_exists(name: &str, source_id: i64) -> Result<bool> {
    let sql = get_conn()?;
    Ok(sql
        .query_row(
            r#"
            SELECT 1
            FROM groups
            WHERE name = ? AND source_id = ?
        "#,
            params![name, source_id],
            |row| row.get::<_, u8>(0),
        )
        .optional()?
        .is_some())
}

pub fn channel_exists(name: &str, url: &str, source_id: i64) -> Result<bool> {
    let sql = get_conn()?;
    Ok(sql
        .query_row(
            r#"
            SELECT 1
            FROM channels
            WHERE name = ? AND source_id = ? AND url = ?
        "#,
            params![name, source_id, url],
            |row| row.get::<_, u8>(0),
        )
        .optional()?
        .is_some())
}

pub fn add_custom_group(tx: &Transaction, group: Group) -> Result<i64> {
    tx.execute(
        r#"
        INSERT INTO groups (name, image, source_id)
        VALUES (?, ?, ?)
    "#,
        params!(group.name, group.image, group.source_id),
    )?;
    Ok(tx.last_insert_rowid())
}

pub fn group_auto_complete(query: Option<String>, source_id: i64) -> Result<Vec<IdName>> {
    let sql = get_conn()?;
    let groups = sql
        .prepare(
            r#"
        SELECT id, name
        FROM groups
        WHERE name LIKE ?
        AND source_id = ?
    "#,
        )?
        .query_map(params![to_sql_like(query), source_id], row_to_id_name)?
        .filter_map(Result::ok)
        .collect();
    Ok(groups)
}

fn row_to_id_name(row: &Row) -> Result<IdName, rusqlite::Error> {
    Ok(IdName {
        id: row.get("id")?,
        name: row.get("name")?,
    })
}

pub fn edit_custom_group(group: Group) -> Result<()> {
    let sql = get_conn()?;
    sql.execute(
        r#"
        UPDATE groups
        SET name = ?, image = ?
        WHERE id = ?
    "#,
        params![group.name, group.image, group.id],
    )?;
    Ok(())
}

fn get_group_by_id(id: i64) -> Result<Option<Group>> {
    let sql = get_conn()?;
    let group: Option<Group> = sql
        .query_row(
            "SELECT * FROM groups WHERE id = ?",
            params![id],
            row_to_custom_group,
        )
        .optional()?;
    Ok(group)
}

fn row_to_custom_group(row: &Row) -> Result<Group, rusqlite::Error> {
    Ok(Group {
        id: row.get("id")?,
        name: row.get("name")?,
        image: row.get("image")?,
        source_id: row.get("source_id")?,
        hidden: row.get("hidden")?,
    })
}

pub fn get_custom_channel_extra_data(
    id: i64,
    group_id: Option<i64>,
) -> Result<CustomChannelExtraData> {
    Ok(CustomChannelExtraData {
        headers: get_channel_headers_by_id(id)?,
        group: match group_id {
            None => None,
            Some(group) => get_group_by_id(group)?,
        },
    })
}

pub fn delete_custom_group(id: i64, new_id: Option<i64>, do_channels_update: bool) -> Result<()> {
    let sql = get_conn()?;
    if do_channels_update {
        sql.execute(
            r#"
        UPDATE channels
        SET group_id = ?
        WHERE group_id = ?
    "#,
            params![new_id, id],
        )?;
    }
    sql.execute(
        r#"
        DELETE FROM groups
        WHERE id = ?
    "#,
        params![id],
    )?;
    Ok(())
}

pub fn group_not_empty(id: i64) -> Result<bool> {
    let sql = get_conn()?;
    Ok(sql
        .query_row(
            r#"
                SELECT 1
                FROM channels
                WHERE group_id = ?
            "#,
            params![id],
            |row| row.get::<_, u8>(0),
        )
        .optional()?
        .is_some())
}

pub fn get_custom_channels(group_id: Option<i64>, source_id: i64) -> Result<Vec<CustomChannel>> {
    let sql = get_conn()?;
    let mut sql_query = r#"
        SELECT c.name, c.image, c.url, c.media_type, ch.referrer, ch.user_agent, ch.http_origin, ch.ignore_ssl
        FROM channels c
        LEFT JOIN channel_http_headers ch on ch.channel_id = c.id
        WHERE source_id = ?
    "#.to_string();
    let mut params: Vec<i64> = Vec::with_capacity(2);
    params.push(source_id);
    if let Some(id) = group_id {
        sql_query.push_str("\nAND group_id = ?");
        params.push(id);
    } else {
        sql_query.push_str("\nAND group_id IS NULL");
    }
    let result = sql
        .prepare(&sql_query)?
        .query_map(params_from_iter(params), row_to_custom_channel)?
        .filter_map(Result::ok)
        .collect();
    Ok(result)
}

fn row_to_custom_channel(row: &Row) -> Result<CustomChannel, rusqlite::Error> {
    Ok(CustomChannel {
        data: Channel {
            name: row.get("name")?,
            image: row.get("image")?,
            url: row.get("url")?,
            media_type: row.get("media_type")?,
            favorite: false,
            group_id: None,
            group: None,
            id: None,
            series_id: None,
            source_id: None,
            stream_id: None,
            tv_archive: None,
            season_id: None,
            episode_num: None,
            hidden: Some(false),
            season_number: None,
        },
        headers: Some(ChannelHttpHeaders {
            http_origin: row.get("http_origin")?,
            ignore_ssl: row.get("ignore_ssl")?,
            referrer: row.get("referrer")?,
            user_agent: row.get("user_agent")?,
            channel_id: None,
            id: None,
        }),
    })
}

fn get_groups_by_source_id(id: i64) -> Result<Vec<Group>> {
    let sql = get_conn()?;
    let result = sql
        .prepare(
            r#"
        SELECT *
        FROM groups
        WHERE source_id = ?
    "#,
        )?
        .query_map(params![id], row_to_custom_group)?
        .filter_map(Result::ok)
        .collect();
    Ok(result)
}

pub fn get_custom_groups(source_id: i64) -> Result<Vec<ExportedGroup>> {
    let groups = get_groups_by_source_id(source_id)?;
    let mut export: Vec<ExportedGroup> = Vec::new();
    for group in groups {
        export.push(ExportedGroup {
            group: Group {
                name: group.name,
                image: group.image,
                source_id: None,
                id: None,
                hidden: Some(false),
            },
            channels: get_custom_channels(group.id, source_id)?,
        });
    }
    Ok(export)
}

pub fn do_tx<F, T>(f: F) -> Result<T>
where
    F: FnOnce(&Transaction) -> Result<T>,
{
    let mut sql = get_conn()?;
    // IMMEDIATE: take the write lock up front (waiting up to the busy
    // timeout). A deferred transaction that reads first and writes later
    // fails at once with "database is locked" if another connection
    // committed in between.
    let tx = sql.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let result = f(&tx)?;
    tx.commit()?;
    Ok(result)
}

pub fn update_source(source: Source) -> Result<()> {
    let sql = get_conn()?;
    sql.execute(
        r#"
        UPDATE sources
        SET username = ?, password = ?, url = ?, use_tvg_id = ?, user_agent = ?, max_streams = ?, stream_user_agent = ?
        WHERE id = ?"#,
        params![
            source.username,
            source.password,
            source.url,
            source.use_tvg_id,
            source.user_agent,
            source.max_streams,
            source.stream_user_agent,
            source.id
        ],
    )?;
    Ok(())
}

pub fn wipe(tx: &Transaction, id: i64) -> Result<()> {
    delete_seasons_by_source(tx, id)?;
    delete_channels_by_source(tx, id)?;
    delete_groups_by_source(tx, id)?;
    Ok(())
}

/// Deletes one category (live, movies or series) of a source, leaving the
/// others untouched. Used by refresh so that a category whose request failed
/// keeps its existing rows.
///
/// Episodes are stored as movies with a `series_id`, so they belong to the
/// series category together with the seasons.
pub fn wipe_media_type(tx: &Transaction, source_id: i64, media_type: u8) -> Result<()> {
    if media_type == media_type::SERIE {
        delete_seasons_by_source(tx, source_id)?;
        tx.execute(
            r#"
            DELETE FROM channels
            WHERE source_id = ?
            AND (media_type = ? OR series_id IS NOT NULL)
        "#,
            params![source_id, media_type],
        )?;
    } else {
        tx.execute(
            r#"
            DELETE FROM channels
            WHERE source_id = ?
            AND media_type = ?
            AND series_id IS NULL
        "#,
            params![source_id, media_type],
        )?;
    }
    Ok(())
}

/// Number of top-level rows (episodes excluded) a source has in one category.
pub fn count_channels_by_media_type(
    tx: &Transaction,
    source_id: i64,
    media_type: u8,
) -> Result<u64> {
    Ok(tx.query_row(
        r#"
        SELECT COUNT(*)
        FROM channels
        WHERE source_id = ?
        AND media_type = ?
        AND series_id IS NULL
    "#,
        params![source_id, media_type],
        |r| r.get(0),
    )?)
}

/// Removes the groups of a source that no channel points to any more.
pub fn delete_orphan_groups(tx: &Transaction, source_id: i64) -> Result<()> {
    tx.execute(
        r#"
        DELETE FROM groups
        WHERE source_id = ?1
        AND id NOT IN (
            SELECT group_id
            FROM channels
            WHERE source_id = ?1
            AND group_id IS NOT NULL
        )
    "#,
        params![source_id],
    )?;
    Ok(())
}

/// Page cache given to a connection while it bulk loads, in KiB.
const BULK_CACHE_KIB: i64 = 256 * 1024;
/// Below this many rows an import is not worth rebuilding indexes for.
const BULK_MIN_ROWS: u64 = 5_000;

/// Connection settings that were in place before `tune_for_bulk_load`.
pub struct BulkLoadSettings {
    cache_size: i64,
    temp_store: i64,
}

/// Gives the connection a large page cache and in-memory temp storage.
/// Must be called outside of a transaction. Undo with `restore_after_bulk_load`.
pub fn tune_for_bulk_load(conn: &rusqlite::Connection) -> Result<BulkLoadSettings> {
    let previous = BulkLoadSettings {
        cache_size: conn.query_row("PRAGMA cache_size", [], |r| r.get(0))?,
        temp_store: conn.query_row("PRAGMA temp_store", [], |r| r.get(0))?,
    };
    conn.execute_batch(&format!(
        "PRAGMA cache_size = -{BULK_CACHE_KIB}; PRAGMA temp_store = MEMORY;"
    ))?;
    Ok(previous)
}

/// Puts back the settings saved by `tune_for_bulk_load` and releases the
/// memory the large cache was holding, so the pooled connection goes back to
/// its normal footprint.
pub fn restore_after_bulk_load(conn: &rusqlite::Connection, previous: BulkLoadSettings) {
    conn.execute_batch(&format!(
        "PRAGMA cache_size = {}; PRAGMA temp_store = {}; PRAGMA shrink_memory;",
        previous.cache_size, previous.temp_store
    ))
    .unwrap_or_else(|e| log(format!("Failed to restore connection settings: {:?}", e)));
}

/// Runs `f` on a pooled connection tuned for a bulk load. The connection
/// settings are restored whether `f` succeeds or not.
pub fn with_bulk_conn<F, T>(f: F) -> Result<T>
where
    F: FnOnce(&mut rusqlite::Connection) -> Result<T>,
{
    let mut conn = get_conn()?;
    let previous = tune_for_bulk_load(&conn)?;
    let result = f(&mut conn);
    restore_after_bulk_load(&conn, previous);
    result
}

/// Whether an import of `incoming` rows into `source_id` should drop the
/// secondary channel indexes and rebuild them afterwards.
///
/// Rebuilding costs time proportional to the whole table, so it only pays off
/// when the importing source accounts for most of the rows, and when there
/// are enough rows for it to matter.
pub fn should_bulk_load(tx: &Transaction, source_id: i64, incoming: u64) -> Result<bool> {
    let (own, others): (u64, u64) = tx.query_row(
        r#"
        SELECT
            COALESCE(SUM(source_id IS ?1), 0),
            COALESCE(SUM(source_id IS NOT ?1), 0)
        FROM channels
    "#,
        params![source_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let rewritten = incoming.max(own);
    Ok(rewritten >= BULK_MIN_ROWS && rewritten >= others)
}

/// Drops every non-unique index on `channels` and returns the statements that
/// recreate them. Unique indexes stay, the upsert in `insert_channel` needs
/// its conflict target.
///
/// The definitions are read from the database rather than listed here, so
/// this keeps working when migrations add or remove indexes.
///
/// Index changes are transactional: if the import fails and `tx` is rolled
/// back, the indexes come back with it. On the success path the caller must
/// call `recreate_indexes` before committing.
pub fn drop_secondary_channel_indexes(tx: &Transaction) -> Result<Vec<String>> {
    let indexes: Vec<(String, String)> = tx
        .prepare(
            r#"
            SELECT name, sql
            FROM sqlite_master
            WHERE type = 'index'
            AND tbl_name = 'channels'
            AND sql IS NOT NULL
        "#,
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<std::result::Result<_, _>>()?;
    let mut dropped = Vec::new();
    for (name, sql) in indexes {
        let is_unique = sql
            .split_whitespace()
            .nth(1)
            .is_some_and(|word| word.eq_ignore_ascii_case("UNIQUE"));
        if is_unique {
            continue;
        }
        tx.execute_batch(&format!("DROP INDEX \"{}\";", name.replace('"', "\"\"")))?;
        dropped.push(sql);
    }
    Ok(dropped)
}

/// Recreates the indexes dropped by `drop_secondary_channel_indexes`.
pub fn recreate_indexes(tx: &Transaction, definitions: &[String]) -> Result<()> {
    for sql in definitions {
        tx.execute_batch(sql)
            .with_context(|| format!("Failed to recreate index: {sql}"))?;
    }
    Ok(())
}

/// Final schema (all migrations applied) for tests that need a database but
/// must never touch the user's real one.
#[cfg(test)]
pub(crate) fn create_test_db() -> rusqlite::Connection {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    conn.execute_batch(TEST_SCHEMA).unwrap();
    conn.execute_batch(crate::history::MIGRATION).unwrap();
    conn.execute_batch(SEARCH_MIGRATION).unwrap();
    conn.execute_batch(NAME_CORE_INDEX).unwrap();
    conn.execute_batch(TRIGRAM_MIGRATION).unwrap();
    conn.execute_batch(VARIANT_MIGRATION).unwrap();
    conn.execute_batch(VARIANT_INDEXES).unwrap();
    conn.execute_batch(CATEGORY_INDEX_MIGRATION).unwrap();
    conn.execute_batch(EVENT_MIGRATION).unwrap();
    conn.execute_batch(EVENT_INDEX_MIGRATION).unwrap();
    conn.execute_batch(TITLE_SORT_MIGRATION).unwrap();
    conn.execute_batch(TITLE_SORT_INDEXES).unwrap();
    conn.execute_batch(crate::downloads::MIGRATION).unwrap();
    rebuild_search_index(&conn).unwrap();
    conn
}

#[cfg(test)]
const TEST_SCHEMA: &str = r#"
CREATE TABLE "sources" (
  "id"          INTEGER PRIMARY KEY,
  "name"        varchar(100),
  "source_type" integer,
  "url"         varchar(500),
  "username"    varchar(100),
  "password"    varchar(100),
  "enabled"     integer DEFAULT 1
, use_tvg_id integer, user_agent varchar(500), max_streams integer, stream_user_agent varchar(500), last_updated integer);
CREATE TABLE "channels" (
  "id" INTEGER PRIMARY KEY,
  "name" varchar(100),
  "image" varchar(500),
  "url" varchar(500),
  "media_type" integer,
  "source_id" integer,
  "favorite" integer,
  "series_id" integer,
  "group_id" integer, stream_id integer, last_watched integer, tv_archive integer, season_id INTEGER, episode_num INTEGER, hidden integer DEFAULT 0,
  FOREIGN KEY (source_id) REFERENCES sources(id)
  FOREIGN KEY (group_id) REFERENCES groups(id)
);
CREATE TABLE "settings" (
  "key" VARCHAR(50) PRIMARY KEY,
  "value" VARCHAR(100)
);
CREATE TABLE "groups" (
  "id" INTEGER PRIMARY KEY,
  "name" varchar(100),
  "image" varchar(500),
  "source_id" integer, media_type INTEGER, hidden integer DEFAULT 0,
  FOREIGN KEY (source_id) REFERENCES sources(id)
);
CREATE TABLE "channel_http_headers" (
                    "id" INTEGER PRIMARY KEY,
                    "channel_id" integer,
                    "referrer" varchar(500),
                    "user_agent" varchar(500),
                    "http_origin" varchar(500),
                    "ignore_ssl" integer DEFAULT 0,
                    FOREIGN KEY (channel_id) REFERENCES channels(id) ON DELETE CASCADE
                );
CREATE TABLE "epg" (
                  "id" INTEGER PRIMARY KEY,
                  "epg_id" varchar(25),
                  "channel_name" varchar(100),
                  "title" varchar(100),
                  "start_timestamp" INTEGER
                );
CREATE TABLE "seasons" (
                "id" INTEGER PRIMARY KEY,
                "name" VARCHAR(50),
                "season_number" INTEGER,
                "series_id" INTEGER,
                "source_id" INTEGER,
                "image" varchar(200),
                FOREIGN KEY (source_id) REFERENCES sources(id) ON DELETE CASCADE
              );
CREATE INDEX index_channel_name ON channels(name);
CREATE UNIQUE INDEX index_source_name ON sources(name);
CREATE INDEX index_source_enabled ON sources(enabled);
CREATE UNIQUE INDEX index_group_unique ON groups(name, source_id);
CREATE INDEX index_group_name ON groups(name);
CREATE INDEX index_channel_source_id ON channels(source_id);
CREATE INDEX index_channel_favorite ON channels(favorite);
CREATE INDEX index_channel_series_id ON channels(series_id);
CREATE INDEX index_channel_group_id ON channels(group_id);
CREATE INDEX index_channel_media_type ON channels(media_type);
CREATE INDEX index_group_source_id ON groups(source_id);
CREATE UNIQUE INDEX index_channel_http_headers_channel_id ON channel_http_headers(channel_id);
CREATE INDEX index_channels_stream_id on channels(stream_id);
CREATE UNIQUE INDEX index_epg_epg_id on epg(epg_id);
CREATE INDEX index_channels_last_watched on channels(last_watched);
CREATE INDEX index_channels_tv_archive on channels(tv_archive);
CREATE INDEX index_groups_media_type ON groups(media_type);
CREATE INDEX index_channels_season_id ON channels(season_id);
CREATE INDEX index_channels_episode_num on channels(episode_num);
CREATE INDEX index_seasons_name ON seasons(name);
CREATE UNIQUE INDEX unique_seasons ON seasons(season_number, series_id, source_id);
CREATE UNIQUE INDEX channels_unique ON channels(name, source_id, url, series_id, season_id);
CREATE INDEX index_channels_hidden ON channels(hidden);
CREATE INDEX index_groups_hidden ON groups(hidden);
"#;

pub fn clean_epgs() -> Result<()> {
    let sql = get_conn()?;
    sql.execute_batch(
        r#"
          DELETE FROM epg
          WHERE start_timestamp < strftime('%s', 'now')
        "#,
    )?;
    Ok(())
}

pub fn add_epg(epg: EPGNotify) -> Result<()> {
    let sql = get_conn()?;
    sql.execute(
        "INSERT INTO epg (epg_id, channel_name, title, start_timestamp) VALUES (?,?,?,?)",
        params![epg.epg_id, epg.channel_name, epg.title, epg.start_timestamp],
    )?;
    Ok(())
}

pub fn remove_epg(epg_id: String) -> Result<()> {
    let sql = get_conn()?;
    sql.execute("DELETE FROM epg WHERE epg_id = ?", params![epg_id])?;
    Ok(())
}

pub fn get_epgs() -> Result<Vec<EPGNotify>> {
    let sql = get_conn()?;
    let epgs = sql
        .prepare("SELECT * FROM epg")?
        .query_map(params![], row_to_epg)?
        .filter_map(Result::ok)
        .collect();
    Ok(epgs)
}

pub fn get_epg_ids() -> Result<Vec<String>> {
    let sql = get_conn()?;
    let epgs = sql
        .prepare("SELECT epg_id FROM epg")?
        .query_map(params![], |row| row.get::<_, String>(0))?
        .filter_map(Result::ok)
        .collect();
    Ok(epgs)
}

fn row_to_epg(row: &Row) -> Result<EPGNotify, rusqlite::Error> {
    Ok(EPGNotify {
        epg_id: row.get("epg_id")?,
        channel_name: row.get("channel_name")?,
        start_timestamp: row.get("start_timestamp")?,
        title: row.get("title")?,
    })
}

pub fn get_preserve(tx: &Transaction, source_id: i64) -> Result<Vec<ChannelPreserve>> {
    let mut channels: Vec<ChannelPreserve> = tx
        .prepare(
            r#"
              SELECT name, favorite, last_watched, hidden
              FROM channels
              WHERE (favorite = 1 OR last_watched IS NOT NULL OR hidden = 1)
              AND series_id IS NULL
              AND source_id = ?
            "#,
        )?
        .query_map(params![source_id], row_to_channel_preserve)?
        .filter_map(Result::ok)
        .collect();

    let groups: Vec<ChannelPreserve> = tx
        .prepare(
            r#"
              SELECT name, hidden
              FROM groups
              WHERE hidden = 1
              AND source_id = ?
            "#,
        )?
        .query_map(params![source_id], row_to_group_preserve)?
        .filter_map(Result::ok)
        .collect();

    channels.extend(groups);
    Ok(channels)
}

fn row_to_channel_preserve(row: &Row) -> Result<ChannelPreserve, rusqlite::Error> {
    Ok(ChannelPreserve {
        name: row.get("name")?,
        favorite: row.get("favorite")?,
        last_watched: row.get("last_watched")?,
        hidden: row.get("hidden")?,
        is_group: false,
    })
}

fn row_to_group_preserve(row: &Row) -> Result<ChannelPreserve, rusqlite::Error> {
    Ok(ChannelPreserve {
        name: row.get("name")?,
        hidden: row.get("hidden")?,
        favorite: false,
        last_watched: None,
        is_group: true,
    })
}

pub fn restore_preserve(
    tx: &Transaction,
    source_id: i64,
    preserve: Vec<ChannelPreserve>,
) -> Result<()> {
    for item in preserve {
        if item.is_group {
            tx.execute(
                r#"
                  UPDATE groups
                  SET hidden = ?
                  WHERE name = ?
                  AND source_id = ?
                "#,
                params![item.hidden, item.name, source_id],
            )?;
        } else {
            tx.execute(
                r#"
                  UPDATE channels
                  SET favorite = ?, last_watched = ?, hidden = ?
                  WHERE name = ?
                  AND source_id = ?
                "#,
                params![
                    item.favorite,
                    item.last_watched,
                    item.hidden,
                    item.name,
                    source_id
                ],
            )?;
        }
    }
    Ok(())
}

/// Remembers, for the duration of a refresh, which channels of a source are
/// favorites, hidden or in the history, and which groups are hidden. The
/// snapshot lives in temp tables on the connection of `tx`; apply it with
/// `restore_preserve_snapshot` once the source has been re-imported.
pub fn snapshot_preserve(tx: &Transaction, source_id: i64) -> Result<()> {
    tx.execute_batch(
        r#"
        DROP TABLE IF EXISTS temp.refresh_preserve_channels;
        DROP TABLE IF EXISTS temp.refresh_preserve_groups;
        "#,
    )?;
    tx.execute(
        r#"
        CREATE TEMP TABLE refresh_preserve_channels AS
        SELECT name, media_type, stream_id, favorite, last_watched, hidden
        FROM channels
        WHERE (favorite = 1 OR last_watched IS NOT NULL OR hidden = 1)
        AND series_id IS NULL
        AND source_id = ?
        "#,
        params![source_id],
    )?;
    tx.execute(
        r#"
        CREATE TEMP TABLE refresh_preserve_groups AS
        SELECT name
        FROM groups
        WHERE hidden = 1
        AND source_id = ?
        "#,
        params![source_id],
    )?;
    Ok(())
}

/// Applies the snapshot taken by `snapshot_preserve` to the re-imported rows
/// of the source, then discards it.
///
/// Channels are matched on their provider id (`stream_id`, within the same
/// media type), which survives renames and does not confuse channels that
/// share a name. Only rows without a `stream_id` on both sides (M3U
/// playlists, Xtream series) fall back to matching by name.
pub fn restore_preserve_snapshot(tx: &Transaction, source_id: i64) -> Result<()> {
    tx.execute(
        r#"
        UPDATE channels
        SET favorite = p.favorite, last_watched = p.last_watched, hidden = p.hidden
        FROM temp.refresh_preserve_channels AS p
        WHERE channels.source_id = ?
        AND channels.series_id IS NULL
        AND channels.stream_id = p.stream_id
        AND channels.media_type = p.media_type
        "#,
        params![source_id],
    )?;
    tx.execute(
        r#"
        UPDATE channels
        SET favorite = p.favorite, last_watched = p.last_watched, hidden = p.hidden
        FROM temp.refresh_preserve_channels AS p
        WHERE channels.source_id = ?
        AND channels.series_id IS NULL
        AND channels.stream_id IS NULL
        AND p.stream_id IS NULL
        AND channels.name = p.name
        "#,
        params![source_id],
    )?;
    tx.execute(
        r#"
        UPDATE groups
        SET hidden = 1
        WHERE source_id = ?
        AND name IN (SELECT name FROM temp.refresh_preserve_groups)
        "#,
        params![source_id],
    )?;
    tx.execute_batch(
        r#"
        DROP TABLE temp.refresh_preserve_channels;
        DROP TABLE temp.refresh_preserve_groups;
        "#,
    )?;
    Ok(())
}

/// Called at the end of every bulk import (after any dropped indexes have
/// been recreated): brings the full-text indexes and the variant groups in
/// line with the freshly written channels, then refreshes the planner
/// statistics.
pub fn analyze(tx: &Transaction) -> Result<()> {
    rebuild_search_index(tx)?;
    regroup_event_feeds(tx)?;
    recompute_variants(tx, VariantScope::All)?;
    tx.execute("ANALYZE;", params![])?;
    Ok(())
}

pub fn add_last_watched(id: i64) -> Result<()> {
    let sql = get_conn()?;
    sql.execute(
        r#"
          UPDATE channels
          SET last_watched = strftime('%s', 'now')
          WHERE id = ?
        "#,
        params![id],
    )?;
    sql.execute(
        r#"
		  UPDATE channels
          SET last_watched = NULL
          WHERE last_watched IS NOT NULL
		  AND id NOT IN (
				SELECT id
				FROM channels
				WHERE last_watched IS NOT NULL
				ORDER BY last_watched DESC
				LIMIT 36
		  )
        "#,
        params![],
    )?;
    Ok(())
}

pub fn clear_history() -> Result<()> {
    let sql = get_conn()?;
    sql.execute(
        r#"
          UPDATE channels
          SET last_watched = NULL
          WHERE last_watched IS NOT NULL
        "#,
        params![],
    )?;
    Ok(())
}

pub fn find_all_episodes_after(channel: &Channel) -> Result<Vec<String>> {
    let sql = get_conn()?;
    Ok(sql
        .prepare(
            r#"
        SELECT url FROM channels
        WHERE season_id = ?
        AND episode_num > ?
        ORDER BY episode_num
      "#,
        )?
        .query_map(params![channel.season_id, channel.episode_num], |row| {
            row.get::<_, String>(0)
        })?
        .filter_map(Result::ok)
        .collect())
}

pub fn update_source_last_updated(source_id: i64) -> Result<()> {
    let sql = get_conn()?;
    sql.execute(
        "UPDATE sources SET last_updated = ? WHERE id = ?",
        params![chrono::Utc::now().timestamp(), source_id],
    )?;
    Ok(())
}

#[cfg(test)]
pub(crate) mod test_sql {
    use super::*;
    use std::sync::{Mutex, MutexGuard, Once};

    static INIT: Once = Once::new();
    static DB_LOCK: Mutex<()> = Mutex::new(());

    /// Creates the schema of the throwaway test database exactly once.
    pub(super) fn init_test_db() {
        INIT.call_once(|| create_or_initialize_db().unwrap());
    }

    /// Tests that write share one database file: run them one at a time.
    pub(crate) fn db_test() -> MutexGuard<'static, ()> {
        init_test_db();
        DB_LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    #[test]
    fn connections_use_wal_and_normal_sync() {
        let _guard = db_test();
        let conn = get_conn().unwrap();
        let mode: String = conn
            .query_row("PRAGMA journal_mode", [], |r| r.get(0))
            .unwrap();
        assert_eq!(mode.to_lowercase(), "wal");
        let sync: i64 = conn
            .query_row("PRAGMA synchronous", [], |r| r.get(0))
            .unwrap();
        assert_eq!(sync, 1);
        let busy: i64 = conn
            .query_row("PRAGMA busy_timeout", [], |r| r.get(0))
            .unwrap();
        assert_eq!(busy, BUSY_TIMEOUT.as_millis() as i64);
        let wal_limit: i64 = conn
            .query_row("PRAGMA journal_size_limit", [], |r| r.get(0))
            .unwrap();
        assert_eq!(wal_limit, 32 * 1024 * 1024);
    }

    #[test]
    fn readers_are_not_blocked_by_an_open_write_transaction() {
        let _guard = db_test();
        let mut writer = get_conn().unwrap();
        let tx = writer.transaction().unwrap();
        tx.execute(
            "INSERT INTO settings (key, value) VALUES ('wal_test', '1')",
            [],
        )
        .unwrap();
        let reader = get_conn().unwrap();
        let count: i64 = reader
            .query_row(
                "SELECT COUNT(*) FROM settings WHERE key = 'wal_test'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(count, 0, "uncommitted row must be invisible, not blocking");
        tx.rollback().unwrap();
    }

    #[test]
    fn orphaned_sidecars_are_removed_only_when_db_is_missing() {
        let dir = std::env::temp_dir().join(format!("open-tv-sidecar-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("x.sqlite");
        let wal = dir.join("x.sqlite-wal");
        std::fs::write(&wal, b"stale").unwrap();
        remove_orphaned_sidecars(&db);
        assert!(!wal.exists());

        std::fs::write(&db, b"").unwrap();
        std::fs::write(&wal, b"live").unwrap();
        remove_orphaned_sidecars(&db);
        assert!(wal.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn page_offset_is_safe_for_any_page() {
        assert_eq!(page_offset(0), 0);
        assert_eq!(page_offset(1), 0);
        assert_eq!(page_offset(2), 36);
        assert_eq!(page_offset(256), 255 * 36);
        assert_eq!(page_offset(1821), 1820 * 36);
        assert_eq!(page_offset(u32::MAX), (i64::from(u32::MAX) - 1) * 36);
    }

    #[test]
    fn like_keywords_trim_split_and_escape() {
        assert!(like_keywords("", false).is_empty());
        assert!(like_keywords("   ", true).is_empty());
        assert_eq!(like_keywords(" espn ", false), vec!["%espn%"]);
        assert_eq!(like_keywords("bbc  one ", true), vec!["%bbc%", "%one%"]);
        assert_eq!(like_keywords("bbc one", false), vec!["%bbc one%"]);
        assert_eq!(like_keywords("100%_a\\b", false), vec!["%100\\%\\_a\\\\b%"]);
        assert_eq!(get_keywords_sql(0), "1 = 1");
        assert_eq!(
            get_keywords_sql(2),
            "name LIKE ? ESCAPE '\\' AND name LIKE ? ESCAPE '\\'"
        );
    }

    #[test]
    fn filters_accept_pages_beyond_255() {
        let filters: Filters = serde_json::from_str(
            r#"{"source_ids":[1],"media_types":[0],"view_type":0,"page":300,
                "use_keywords":false,"sort":2}"#,
        )
        .unwrap();
        assert_eq!(filters.page, 300);
    }

    pub(crate) fn test_channel(name: &str, url: &str, source_id: i64, media_type: u8) -> Channel {
        Channel {
            id: None,
            name: name.to_string(),
            url: Some(url.to_string()),
            group: None,
            image: None,
            media_type,
            source_id: Some(source_id),
            series_id: None,
            group_id: None,
            favorite: false,
            stream_id: None,
            tv_archive: None,
            season_id: None,
            episode_num: None,
            hidden: Some(false),
            season_number: None,
        }
    }

    pub(crate) fn test_source(name: &str) -> i64 {
        do_tx(|tx| create_or_find_source_by_name(tx, &get_custom_source(name.to_string()))).unwrap()
    }

    /// Manual benchmark: `cargo test bench_insert_channels -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn bench_insert_channels() {
        let _guard = db_test();
        let source_id = test_source("bench-insert");
        let started = std::time::Instant::now();
        do_tx(|tx| {
            for i in 0..100_000 {
                insert_channel(
                    tx,
                    test_channel(
                        &format!("US - BENCH CHANNEL {i} HD"),
                        &format!("http://example.invalid/{i}.ts"),
                        source_id,
                        0,
                    ),
                )?;
            }
            Ok(())
        })
        .unwrap();
        println!("inserted 100000 channels in {:?}", started.elapsed());
        do_tx(|tx| delete_channels_by_source(tx, source_id)).unwrap();
    }

    fn filters(source_id: i64, query: &str) -> Filters {
        Filters {
            query: Some(query.to_string()),
            source_ids: vec![source_id],
            media_types: Some(vec![0, 1, 2]),
            view_type: view_type::ALL,
            page: 1,
            series_id: None,
            group_id: None,
            use_keywords: false,
            sort: sort_type::PROVIDER,
            season: None,
        }
    }

    #[test]
    fn season_and_episode_rows_carry_the_season_number() {
        let _guard = db_test();
        let source_id = test_source("season-number");
        let series_id = 7_001_u64;
        let season = |number: i64, name: &str| Season {
            id: None,
            name: name.to_string(),
            season_number: number,
            image: None,
            series_id,
            source_id,
        };
        // The second season is called something a parser could not read; the
        // third was given no number by the provider.
        let (first, second, unnumbered) = do_tx(|tx| {
            tx.execute(
                "DELETE FROM channels WHERE source_id = ?1",
                params![source_id],
            )?;
            tx.execute(
                "DELETE FROM seasons WHERE source_id = ?1",
                params![source_id],
            )?;
            let first = insert_season(tx, season(1, "Season 1"))?;
            let second = insert_season(tx, season(2, "Deuxième saison"))?;
            let unnumbered = insert_season(tx, season(UNNUMBERED_SEASON, "Uncategorized"))?;
            for (season_id, count) in [(first, 1), (second, 2), (unnumbered, 1)] {
                for number in 1..=count {
                    let mut episode = test_channel(
                        &format!("S{season_id} Episode {number}"),
                        &format!("http://example.invalid/series/{season_id}/{number}.mkv"),
                        source_id,
                        1,
                    );
                    episode.series_id = Some(series_id);
                    episode.season_id = Some(season_id);
                    episode.episode_num = Some(number);
                    insert_channel(tx, episode)?;
                }
            }
            insert_channel(
                tx,
                test_channel(
                    "A plain film",
                    "http://example.invalid/film.mkv",
                    source_id,
                    1,
                ),
            )?;
            Ok((first, second, unnumbered))
        })
        .unwrap();

        // seasons of a series: `search` with series_id and no season
        let mut listing = filters(source_id, "");
        listing.series_id = Some(series_id as i64);
        let seasons = search(listing.clone()).unwrap();
        let numbered: Vec<(i64, Option<i64>)> = seasons
            .iter()
            .map(|season| (season.id.unwrap(), season.season_number))
            .collect();
        // order unchanged: by the stored number, the placeholder first
        assert_eq!(
            numbered,
            [(unnumbered, None), (first, Some(1)), (second, Some(2))]
        );
        let json = serde_json::to_value(&seasons[2]).unwrap();
        assert_eq!(json["season_number"], 2);
        assert_eq!(json["name"], "Deuxième saison");
        assert!(
            serde_json::to_value(&seasons[0])
                .unwrap()
                .get("season_number")
                .is_none()
        );

        // episodes of a season: `search` with series_id and season
        listing.season = Some(second);
        let episodes = search(listing.clone()).unwrap();
        assert_eq!(episodes.len(), 2);
        assert!(
            episodes
                .iter()
                .all(|episode| episode.season_number == Some(2))
        );
        assert_eq!(
            episodes.iter().map(|e| e.episode_num).collect::<Vec<_>>(),
            [Some(1), Some(2)]
        );
        let json = serde_json::to_value(&episodes[0]).unwrap();
        assert_eq!(json["season_number"], 2);
        assert_eq!(json["season_id"], second);
        // unchanged: an episode row from `search` has no series_id
        assert!(json.get("series_id").is_none());
        listing.season = Some(unnumbered);
        let episodes = search(listing).unwrap();
        assert_eq!(episodes.len(), 1);
        assert_eq!(episodes[0].season_number, None);

        // every other listing is as before: the field is absent
        let everything = search(filters(source_id, "")).unwrap();
        assert!(!everything.is_empty());
        for row in everything {
            assert_eq!(row.season_number, None);
            assert!(
                serde_json::to_value(&row)
                    .unwrap()
                    .get("season_number")
                    .is_none()
            );
        }
        // and a row the interface sends back without the field still parses
        let parsed: Channel = serde_json::from_str(
            r#"{"id":1,"name":"x","url":null,"group":null,"image":null,"media_type":1,"favorite":false,"hidden":false}"#,
        )
        .unwrap();
        assert_eq!(parsed.season_number, None);
        do_tx(|tx| {
            tx.execute(
                "DELETE FROM channels WHERE source_id = ?1",
                params![source_id],
            )?;
            tx.execute(
                "DELETE FROM seasons WHERE source_id = ?1",
                params![source_id],
            )?;
            Ok(())
        })
        .unwrap();
    }

    fn names(filters: Filters) -> Vec<String> {
        search(filters)
            .unwrap()
            .into_iter()
            .map(|c| c.name)
            .collect()
    }

    /// A small catalog with the shapes found in real provider lists.
    pub(crate) fn seed_catalog(source_name: &str) -> i64 {
        let source_id = test_source(source_name);
        let live = [
            "##### ESPN PLUS #####",
            "US - NCAAF 01 : ESPN",
            "US - ESPN NEWS HD ◉",
            "US - ESPN 2 HD ◉",
            "SAF - ESPN2 HD",
            "US - ESPN HD ◉",
            "VIP - ESPN 4K",
            "US - ESPN+ 345 : NO EVENT",
            "US - ESPNU COLLEGE SPORTS HD",
            "FR - CANAL+ GRAND ECRAN HEVC",
            "FR - CANAL+ FHD ◉",
            "UK - BBC ONE LONDON FHD",
            "UK - BBC TWO FHD",
            "US - NETFLIX 4K",
            "GR - Κρήτη TV [Kriti TV] FHD",
            "US - DISCOVERY CHANNEL HD",
            "DE - EUROSPORT 1 HD",
            "ES - 100% NEWS",
        ];
        let movies = [
            "EN - Pokémon Detective Pikachu - 2019",
            "EAR - John Wick - 2014 [4K]",
            "EN - John Wick: Chapter 4 - 2023 [4K]",
            "DE - Ballerina - From the World of John Wick - 2025",
            "DE - Es - 2017",
        ];
        do_tx(|tx| {
            for (i, name) in live.iter().enumerate() {
                let url = format!("http://example.invalid/{source_name}/live/{i}.ts");
                insert_channel(tx, test_channel(name, &url, source_id, 0))?;
            }
            for (i, name) in movies.iter().enumerate() {
                let url = format!("http://example.invalid/{source_name}/movie/{i}.mkv");
                insert_channel(tx, test_channel(name, &url, source_id, 1))?;
            }
            analyze(tx)
        })
        .unwrap();
        source_id
    }

    #[test]
    fn insert_fills_normalized_columns() {
        let _guard = db_test();
        let source_id = seed_catalog("norm-cols");
        let conn = get_conn().unwrap();
        let (search_name, core, kind): (String, String, u8) = conn
            .query_row(
                "SELECT search_name, name_core, row_kind FROM channels WHERE source_id = ? AND name = 'SAF - ESPN2 HD'",
                params![source_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(search_name, "saf espn 2 hd");
        assert_eq!(core, "espn 2");
        assert_eq!(kind, search_text::ROW_KIND_NORMAL);
        let separators: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM channels WHERE source_id = ? AND row_kind = 2",
                params![source_id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(separators, 1);
    }

    #[test]
    fn search_ranks_exact_then_prefix_then_words_and_separators_last() {
        let _guard = db_test();
        let source_id = seed_catalog("ranking");
        let results = names(filters(source_id, "espn"));
        assert_eq!(
            results,
            vec![
                "US - ESPN HD ◉",   // exact core, provider order
                "VIP - ESPN 4K",    // exact core
                "US - ESPN 2 HD ◉", // core starts with "espn "
                "SAF - ESPN2 HD",   // same after normalization
                "US - ESPN NEWS HD ◉",
                "US - ESPNU COLLEGE SPORTS HD", // prefix of a longer word
                "US - NCAAF 01 : ESPN",         // word somewhere in the name
                "US - ESPN+ 345 : NO EVENT",    // empty event slot: after every real row
                "##### ESPN PLUS #####",        // separator: always last
            ]
        );
    }

    #[test]
    fn favorite_boost_never_outranks_an_exact_match() {
        let _guard = db_test();
        let source_id = seed_catalog("boost");
        let conn = get_conn().unwrap();
        conn.execute(
            "UPDATE channels SET favorite = 1 WHERE source_id = ? AND name = 'US - ESPN NEWS HD ◉'",
            params![source_id],
        )
        .unwrap();
        conn.execute(
            "UPDATE channels SET last_watched = 1 WHERE source_id = ? AND name = 'US - NCAAF 01 : ESPN'",
            params![source_id],
        )
        .unwrap();
        drop(conn);
        let results = names(filters(source_id, "espn"));
        assert_eq!(
            &results[..4],
            [
                "US - ESPN HD ◉",      // exact, not favorite
                "VIP - ESPN 4K",       // exact, not favorite
                "US - ESPN NEWS HD ◉", // favorite: first of its tier
                "US - ESPN 2 HD ◉",
            ]
        );
        // Recently watched: ahead of its own tier, behind every better tier.
        let ncaaf = results.iter().position(|n| n == "US - NCAAF 01 : ESPN");
        let espnu = results
            .iter()
            .position(|n| n == "US - ESPNU COLLEGE SPORTS HD");
        assert!(ncaaf > espnu);
    }

    #[test]
    fn search_matches_spelling_variants() {
        let _guard = db_test();
        let source_id = seed_catalog("variants");
        let espn2 = names(filters(source_id, "espn2"));
        assert_eq!(espn2, names(filters(source_id, " ESPN 2 ")));
        assert_eq!(&espn2[..2], ["US - ESPN 2 HD ◉", "SAF - ESPN2 HD"]);
        assert_eq!(
            names(filters(source_id, "canal plus")),
            vec!["FR - CANAL+ FHD ◉", "FR - CANAL+ GRAND ECRAN HEVC"]
        );
        assert_eq!(
            names(filters(source_id, "canal+")),
            names(filters(source_id, "canal plus"))
        );
        assert_eq!(
            names(filters(source_id, "pokemon")),
            vec!["EN - Pokémon Detective Pikachu - 2019"]
        );
        assert_eq!(
            names(filters(source_id, "ΚΡΗΤΗ")),
            vec!["GR - Κρήτη TV [Kriti TV] FHD"]
        );
        // Words in any order, last one may be incomplete.
        assert_eq!(
            names(filters(source_id, "london bbc o")),
            vec!["UK - BBC ONE LONDON FHD"]
        );
        // Live before movies inside a tier; the title itself before sequels.
        assert_eq!(
            names(filters(source_id, "john wick")),
            vec![
                "EAR - John Wick - 2014 [4K]",
                "EN - John Wick: Chapter 4 - 2023 [4K]",
                "DE - Ballerina - From the World of John Wick - 2025",
            ]
        );
        assert!(names(filters(source_id, "zzqx")).is_empty());
        // FTS syntax in the query is plain text.
        assert!(names(filters(source_id, "\"espn\" OR bbc*")).is_empty());
    }

    #[test]
    fn short_queries_match_the_start_of_the_core_name() {
        let _guard = db_test();
        let source_id = seed_catalog("short");
        let results = names(filters(source_id, "es"));
        assert_eq!(results[0], "DE - Es - 2017"); // exact
        assert!(results.contains(&"US - ESPN HD ◉".to_string()));
        assert!(!results.contains(&"DE - EUROSPORT 1 HD".to_string()));
        assert!(!results.contains(&"ES - 100% NEWS".to_string())); // prefix tag is not the name
        assert_eq!(results.last().unwrap(), "##### ESPN PLUS #####");
        assert_eq!(
            names(filters(source_id, "n")),
            vec!["US - NETFLIX 4K", "US - NCAAF 01 : ESPN"]
        );
    }

    #[test]
    fn queries_without_letters_or_digits_match_literally() {
        let _guard = db_test();
        let source_id = seed_catalog("literal");
        assert_eq!(names(filters(source_id, "%")), vec!["ES - 100% NEWS"]);
        assert!(names(filters(source_id, "_")).is_empty());
        assert_eq!(names(filters(source_id, "   ")).len(), 23);
    }

    #[test]
    fn search_respects_view_filters_sort_and_paging() {
        let _guard = db_test();
        let source_id = seed_catalog("views");
        let mut live_only = filters(source_id, "john wick");
        live_only.media_types = Some(vec![0]);
        assert!(names(live_only).is_empty());

        let conn = get_conn().unwrap();
        conn.execute(
            "UPDATE channels SET favorite = 1 WHERE source_id = ? AND name = 'SAF - ESPN2 HD'",
            params![source_id],
        )
        .unwrap();
        drop(conn);
        let mut favorites = filters(source_id, "espn");
        favorites.view_type = view_type::FAVORITES;
        assert_eq!(names(favorites), vec!["SAF - ESPN2 HD"]);

        // No text: plain provider order, deterministic pages.
        let page1 = names(filters(source_id, ""));
        assert_eq!(page1.len(), 23);
        assert_eq!(page1[0], "##### ESPN PLUS #####");
        let mut page2 = filters(source_id, "");
        page2.page = 2;
        assert!(names(page2).is_empty());
        let mut by_name = filters(source_id, "");
        by_name.sort = sort_type::ALPHABETICAL_DESC;
        assert_eq!(names(by_name)[0], "VIP - ESPN 4K");
    }

    #[test]
    fn ranked_pages_do_not_overlap() {
        let _guard = db_test();
        let source_id = test_source("paging");
        do_tx(|tx| {
            for i in 0..100 {
                insert_channel(
                    tx,
                    test_channel(
                        &format!("US - PAGED CHANNEL {i} HD"),
                        &format!("http://example.invalid/paging/{i}.ts"),
                        source_id,
                        0,
                    ),
                )?;
            }
            analyze(tx)
        })
        .unwrap();
        let mut seen = std::collections::HashSet::new();
        for page in 1..=4 {
            let mut f = filters(source_id, "paged channel");
            f.page = page;
            let rows = names(f);
            assert_eq!(
                rows.len(),
                if page < 3 {
                    36
                } else if page == 3 {
                    28
                } else {
                    0
                }
            );
            for name in rows {
                assert!(seen.insert(name), "row returned on two pages");
            }
        }
        assert_eq!(seen.len(), 100);
    }

    #[test]
    fn bulk_update_targets_the_rows_the_search_shows() {
        let _guard = db_test();
        let source_id = seed_catalog("bulk");
        let shown = names(filters(source_id, "espn2"));
        assert!(!shown.is_empty());
        bulk_update(filters(source_id, "espn2"), bulk_action_type::HIDE).unwrap();
        let conn = get_conn().unwrap();
        let mut hidden: Vec<String> = conn
            .prepare("SELECT name FROM channels WHERE source_id = ? AND hidden = 1")
            .unwrap()
            .query_map(params![source_id], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        let mut expected = shown;
        hidden.sort();
        expected.sort();
        assert_eq!(hidden, expected);
        drop(conn);
        assert!(names(filters(source_id, "espn2")).is_empty());
    }

    #[test]
    fn custom_channel_changes_reach_the_search_index() {
        let _guard = db_test();
        let source_id = seed_catalog("custom");
        let custom = |name: &str, id: Option<i64>| CustomChannel {
            data: Channel {
                id,
                ..test_channel(name, "http://example.invalid/custom/1.ts", source_id, 0)
            },
            headers: None,
        };
        do_tx(|tx| add_custom_channel(tx, custom("My Garden Webcam", None))).unwrap();
        assert!(search_index_is_dirty(&get_conn().unwrap()).unwrap());
        let found = search(filters(source_id, "garden webcam")).unwrap();
        assert_eq!(found.len(), 1);
        assert!(!search_index_is_dirty(&get_conn().unwrap()).unwrap());
        let id = found[0].id;

        edit_custom_channel(custom("Backyard Stream", id)).unwrap();
        assert!(names(filters(source_id, "garden webcam")).is_empty());
        assert_eq!(
            names(filters(source_id, "backyard")),
            vec!["Backyard Stream"]
        );

        delete_custom_channel(id.unwrap()).unwrap();
        assert!(names(filters(source_id, "backyard")).is_empty());
    }

    #[test]
    fn stale_index_falls_back_to_like_when_it_cannot_be_rebuilt() {
        let _guard = db_test();
        let source_id = seed_catalog("fallback");
        let mut writer = get_conn().unwrap();
        // An "import" holds the write lock and has left the index dirty.
        mark_search_index_dirty(&writer).unwrap();
        let tx = writer
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .unwrap();
        let started = std::time::Instant::now();
        let results = names(filters(source_id, "ESPN2"));
        assert!(started.elapsed() < Duration::from_secs(3));
        // LIKE semantics: literal substring of the raw name, provider order.
        assert_eq!(results, vec!["SAF - ESPN2 HD"]);
        tx.rollback().unwrap();
        drop(writer);
        // Lock released: the index is rebuilt and ranked search is back.
        assert_eq!(names(filters(source_id, "ESPN2")).len(), 2);
    }

    #[test]
    fn migration_backfills_existing_rows() {
        let _guard = db_test();
        let source_id = test_source("backfill");
        do_tx(|tx| {
            // A row as written by an older version: no derived columns.
            tx.execute(
                "INSERT INTO channels (name, url, media_type, source_id, favorite, hidden) VALUES ('US - LEGACY ROW² HD', 'http://example.invalid/legacy.ts', 0, ?, 0, 0)",
                params![source_id],
            )?;
            backfill_search_columns(tx)?;
            Ok(())
        })
        .unwrap();
        assert_eq!(
            names(filters(source_id, "legacy row 2")),
            vec!["US - LEGACY ROW² HD"]
        );
        let conn = get_conn().unwrap();
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, 17);
        conn.query_row("SELECT COUNT(*) FROM channels_fts_vocab", [], |r| {
            r.get::<_, i64>(0)
        })
        .unwrap();
    }

    /// Manual check against a copy of a real database:
    /// `OPEN_TV_TEST_DB=/path/to/COPY.sqlite cargo test verify_real_copy -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn verify_real_copy() {
        if std::env::var("OPEN_TV_TEST_DB").is_err() {
            println!("OPEN_TV_TEST_DB not set, nothing to verify");
            return;
        }
        let started = std::time::Instant::now();
        create_or_initialize_db().unwrap();
        println!("open + migrate: {:?}", started.elapsed());
        let conn = get_conn().unwrap();
        let (channels, indexed, missing): (i64, i64, i64) = conn
            .query_row(
                "SELECT (SELECT COUNT(*) FROM channels), (SELECT COUNT(*) FROM channels_fts), (SELECT COUNT(*) FROM channels WHERE search_name IS NULL OR name_core IS NULL)",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        println!("channels {channels}, indexed {indexed}, rows without derived columns {missing}");
        assert_eq!(channels, indexed);
        assert_eq!(missing, 0);
        conn.execute(
            "INSERT INTO channels_fts(channels_fts) VALUES('integrity-check')",
            [],
        )
        .unwrap();
        let source_ids: Vec<i64> = conn
            .prepare("SELECT id FROM sources")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        drop(conn);
        for query in [
            "",
            "e",
            "es",
            "th",
            "esp",
            "espn",
            "espn 2",
            "espn2",
            "bbc one",
            "john wick",
            "the matrix",
            "café",
            "canal plus",
            "flix",
            "sport",
            "esnp",
            "jonh wick",
            "eurosprt",
            "netflx",
            "discovry channel",
            "zzqx",
        ] {
            let mut f = filters(0, query);
            f.source_ids = source_ids.clone();
            let mut timings = Vec::new();
            let mut rows = Vec::new();
            for _ in 0..9 {
                let t = std::time::Instant::now();
                rows = search(f.clone()).unwrap();
                timings.push(t.elapsed());
            }
            timings.sort();
            let top: Vec<&str> = rows.iter().take(5).map(|c| c.name.as_str()).collect();
            println!(
                "{query:?}: median {:?}, {} rows, top {top:?}",
                timings[4],
                rows.len()
            );
        }

        // Lookups whose indexes the post-import statistics call useless.
        let time = |label: &str, f: &dyn Fn() -> usize| {
            let mut timings = Vec::new();
            let mut n = 0;
            for _ in 0..9 {
                let t = std::time::Instant::now();
                n = f();
                timings.push(t.elapsed());
            }
            timings.sort();
            println!("{label}: median {:?}, {n} rows", timings[4]);
        };
        let source = source_ids[0];
        time("series_has_episodes(missing)", &|| {
            usize::from(series_has_episodes(987_654_321, source).unwrap())
        });
        time("episodes of a season (none)", &|| {
            let mut f = filters(0, "");
            f.source_ids = source_ids.clone();
            f.series_id = Some(987_654_321);
            f.season = Some(987_654_321);
            search(f).unwrap().len()
        });
        time("episodes of a season + text", &|| {
            let mut f = filters(0, "pilot");
            f.source_ids = source_ids.clone();
            f.series_id = Some(987_654_321);
            f.season = Some(987_654_321);
            search(f).unwrap().len()
        });
        time("find_all_episodes_after", &|| {
            let mut c = test_channel("x", "x", source, 1);
            c.season_id = Some(987_654_321);
            c.episode_num = Some(1);
            find_all_episodes_after(&c).unwrap().len()
        });
        for (label, view, query) in [
            ("favorites", view_type::FAVORITES, ""),
            ("favorites + espn", view_type::FAVORITES, "espn"),
            ("history", view_type::HISTORY, ""),
            ("history + espn", view_type::HISTORY, "espn"),
        ] {
            time(label, &|| {
                let mut f = filters(0, query);
                f.source_ids = source_ids.clone();
                f.view_type = view;
                search(f).unwrap().len()
            });
        }
        let mut group = filters(0, "");
        group.source_ids = source_ids.clone();
        group.group_id = get_conn()
            .unwrap()
            .query_row(
                "SELECT group_id FROM channels WHERE group_id IS NOT NULL GROUP BY 1 ORDER BY COUNT(*) DESC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        for (label, query, sort) in [
            ("largest group", "", sort_type::PROVIDER),
            ("largest group by name", "", sort_type::ALPHABETICAL_ASC),
            ("largest group + text", "news", sort_type::PROVIDER),
        ] {
            time(label, &|| {
                let mut f = group.clone();
                f.query = Some(query.to_string());
                f.sort = sort;
                search(f).unwrap().len()
            });
        }
    }

    #[test]
    fn typos_in_unknown_words_are_corrected() {
        let _guard = db_test();
        let source_id = seed_catalog("typos");
        // Transposition, missing letter, and a typo next to a correct word.
        assert_eq!(
            names(filters(source_id, "esnp")),
            names(filters(source_id, "espn"))
        );
        assert_eq!(names(filters(source_id, "netflx")), vec!["US - NETFLIX 4K"]);
        assert_eq!(
            names(filters(source_id, "discovry chanel")),
            vec!["US - DISCOVERY CHANNEL HD"]
        );
        assert_eq!(
            names(filters(source_id, "jonh wick")),
            names(filters(source_id, "john wick"))
        );
        // Nothing close: still no results, and no error.
        assert!(names(filters(source_id, "zzqxw")).is_empty());
        // Known words are never "corrected": both exist, just not together.
        assert!(names(filters(source_id, "netflix london")).is_empty());
        // A word still being typed counts as known if it starts a real word.
        assert_eq!(
            names(filters(source_id, "eurosp")),
            vec!["DE - EUROSPORT 1 HD"]
        );
        // Bulk actions follow the corrected query too.
        bulk_update(filters(source_id, "netflx"), bulk_action_type::FAVORITE).unwrap();
        let mut favorites = filters(source_id, "");
        favorites.view_type = view_type::FAVORITES;
        assert_eq!(names(favorites), vec!["US - NETFLIX 4K"]);
    }

    #[test]
    fn vocabulary_follows_index_rebuilds() {
        let _guard = db_test();
        let source_id = seed_catalog("vocab");
        assert!(names(filters(source_id, "xylophne")).is_empty());
        do_tx(|tx| {
            insert_channel(
                tx,
                test_channel(
                    "US - XYLOPHONE TV",
                    "http://example.invalid/vocab/x.ts",
                    source_id,
                    0,
                ),
            )?;
            analyze(tx)
        })
        .unwrap();
        assert_eq!(
            names(filters(source_id, "xylophne")),
            vec!["US - XYLOPHONE TV"]
        );
    }

    #[test]
    fn substring_matches_rank_below_word_matches() {
        let _guard = db_test();
        let source_id = seed_catalog("substring");
        do_tx(|tx| {
            for (i, name) in ["HINDI - B-FLIX MOVIES", "US - PUREFLIX TV FHD"]
                .iter()
                .enumerate()
            {
                let url = format!("http://example.invalid/substring/extra/{i}.ts");
                insert_channel(tx, test_channel(name, &url, source_id, 0))?;
            }
            analyze(tx)
        })
        .unwrap();
        assert_eq!(
            names(filters(source_id, "flix")),
            vec![
                "HINDI - B-FLIX MOVIES", // a word of the name
                "US - NETFLIX 4K",       // inside a word, shorter name first
                "US - PUREFLIX TV FHD",
            ]
        );
        // "sport" starts a word of one name and sits inside EUROSPORT.
        assert_eq!(
            names(filters(source_id, "sport")),
            vec!["US - ESPNU COLLEGE SPORTS HD", "DE - EUROSPORT 1 HD"]
        );
        // Every word must be found; short words are not substring-searched.
        assert_eq!(
            names(filters(source_id, "flix pure")),
            vec!["US - PUREFLIX TV FHD"]
        );
        assert!(names(filters(source_id, "flix zzqx")).is_empty());
        assert!(names(filters(source_id, "spn")).is_empty());
        // A fragment that exists is not treated as a typo of another word.
        assert_eq!(names(filters(source_id, "etflix")), vec!["US - NETFLIX 4K"]);
        // Bulk actions include the substring tier.
        bulk_update(filters(source_id, "flix"), bulk_action_type::HIDE).unwrap();
        assert!(names(filters(source_id, "flix")).is_empty());
    }

    #[test]
    fn bulk_load_index_swap_keeps_search_working() {
        let _guard = db_test();
        let source_id = test_source("bulk-swap");
        do_tx(|tx| {
            let dropped = drop_secondary_channel_indexes(tx)?;
            assert!(
                dropped
                    .iter()
                    .any(|sql| sql.contains("index_channels_name_core"))
            );
            for (i, name) in ["US - SWAPPED ONE HD", "US - SWAPPED TWO HD"]
                .iter()
                .enumerate()
            {
                let url = format!("http://example.invalid/bulk-swap/{i}.ts");
                insert_channel(tx, test_channel(name, &url, source_id, 0))?;
            }
            recreate_indexes(tx, &dropped)?;
            analyze(tx)
        })
        .unwrap();
        assert_eq!(names(filters(source_id, "swapped")).len(), 2); // word index
        assert_eq!(names(filters(source_id, "wapped")).len(), 2); // trigram index
        assert_eq!(names(filters(source_id, "sw")).len(), 2); // name_core index
        let conn = get_conn().unwrap();
        let indexes: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = 'index_channels_name_core'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(indexes, 1);
    }

    #[test]
    fn season_and_favorite_views_use_their_indexes() {
        let _guard = db_test();
        let source_id = seed_catalog("hints");
        let conn = get_conn().unwrap();
        conn.execute(
            "UPDATE channels SET favorite = 1 WHERE source_id = ? AND name IN ('US - ESPN HD ◉', 'UK - BBC TWO FHD')",
            params![source_id],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO channels (name, url, media_type, source_id, favorite, hidden, series_id, season_id, episode_num, search_name, name_core) VALUES ('Pilot', 'http://example.invalid/hints/e1.mkv', 1, ?1, 0, 0, 77, 700, 1, 'pilot', 'pilot'), ('The Second One', 'http://example.invalid/hints/e2.mkv', 1, ?1, 0, 0, 77, 700, 2, 'the second one', 'the second one')",
            params![source_id],
        )
        .unwrap();
        drop(conn);
        assert!(series_has_episodes(77, source_id).unwrap());
        assert!(!series_has_episodes(78, source_id).unwrap());

        let mut favorites = filters(source_id, "");
        favorites.view_type = view_type::FAVORITES;
        assert_eq!(
            names(favorites.clone()),
            vec!["US - ESPN HD ◉", "UK - BBC TWO FHD"]
        );
        favorites.sort = sort_type::ALPHABETICAL_ASC;
        assert_eq!(
            names(favorites.clone()),
            vec!["UK - BBC TWO FHD", "US - ESPN HD ◉"]
        );
        favorites.query = Some("bbc".to_string());
        assert_eq!(names(favorites.clone()), vec!["UK - BBC TWO FHD"]);
        favorites.query = Some("b".to_string());
        assert_eq!(names(favorites), vec!["UK - BBC TWO FHD"]);

        let mut episodes = filters(source_id, "");
        episodes.series_id = Some(77);
        episodes.season = Some(700);
        assert_eq!(names(episodes.clone()), vec!["Pilot", "The Second One"]);
        episodes.query = Some("second".to_string());
        assert_eq!(names(episodes), vec!["The Second One"]);
    }

    fn variant_state(source_id: i64) -> Vec<(String, Option<String>, i64, i64)> {
        get_conn()
            .unwrap()
            .prepare(
                "SELECT name, variant_key, variant_rep, variant_count FROM channels WHERE source_id = ? ORDER BY id",
            )
            .unwrap()
            .query_map(params![source_id], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    pub(crate) fn seed_variants(source_name: &str) -> i64 {
        let source_id = test_source(source_name);
        let rows: [(&str, u8); 9] = [
            ("US - ESPN HD", 0),
            ("US - ESPN FHD", 0),
            ("US - ESPN 4K", 0),
            ("LAT - ESPN HD", 0),
            ("##### ESPN #####", 0),
            ("EN - Joker - 2019", 1),
            ("FR - Joker - 2019 [4K]", 1),
            ("EN - Joker - 1989", 1),
            ("EN - Solo Film - 2001", 1),
        ];
        do_tx(|tx| {
            for (i, (name, media_type)) in rows.iter().enumerate() {
                let url = format!("http://example.invalid/{source_name}/{i}.ts");
                insert_channel(tx, test_channel(name, &url, source_id, *media_type))?;
            }
            analyze(tx)
        })
        .unwrap();
        source_id
    }

    #[test]
    fn import_assigns_variant_keys_representatives_and_counts() {
        let _guard = db_test();
        let source_id = seed_variants("variants-import");
        let state = variant_state(source_id);
        let expect = |name: &str, key: Option<&str>, rep: i64, count: i64| {
            let row = state.iter().find(|r| r.0 == name).unwrap();
            assert_eq!(
                (row.1.as_deref(), row.2, row.3),
                (key, rep, count),
                "{name}"
            );
        };
        expect("US - ESPN HD", Some("us|espn"), 1, 3);
        expect("US - ESPN FHD", Some("us|espn"), 0, 3);
        expect("US - ESPN 4K", Some("us|espn"), 0, 3);
        expect("LAT - ESPN HD", Some("lat|espn"), 1, 1);
        expect("##### ESPN #####", None, 1, 1);
        expect("EN - Joker - 2019", Some("joker|2019"), 1, 2);
        expect("FR - Joker - 2019 [4K]", Some("joker|2019"), 0, 2);
        expect("EN - Joker - 1989", Some("joker|1989"), 1, 1);
        expect("EN - Solo Film - 2001", Some("solo film|2001"), 1, 1);
        // Nothing left to change.
        assert_eq!(
            recompute_variants(&get_conn().unwrap(), VariantScope::Source(source_id)).unwrap(),
            0
        );
    }

    #[test]
    fn hiding_moves_the_representative() {
        let _guard = db_test();
        let source_id = seed_variants("variants-hide");
        let id_of = |name: &str| -> i64 {
            get_conn()
                .unwrap()
                .query_row(
                    "SELECT id FROM channels WHERE source_id = ? AND name = ?",
                    params![source_id, name],
                    |r| r.get(0),
                )
                .unwrap()
        };
        let rep_and_count = |name: &str| {
            let state = variant_state(source_id);
            let row = state.iter().find(|r| r.0 == name).unwrap();
            (row.2, row.3)
        };
        hide_channel(id_of("US - ESPN HD"), true).unwrap();
        assert_eq!(rep_and_count("US - ESPN HD"), (0, 2));
        assert_eq!(rep_and_count("US - ESPN FHD"), (1, 2));
        assert_eq!(rep_and_count("LAT - ESPN HD"), (1, 1)); // other groups untouched
        hide_channel(id_of("US - ESPN HD"), false).unwrap();
        assert_eq!(rep_and_count("US - ESPN HD"), (1, 3));
        assert_eq!(rep_and_count("US - ESPN FHD"), (0, 3));

        // Bulk hide of everything matching "joker", then unhide from the
        // hidden view.
        let mut joker = filters(source_id, "joker");
        bulk_update(joker.clone(), bulk_action_type::HIDE).unwrap();
        assert_eq!(rep_and_count("EN - Joker - 2019"), (0, 0));
        assert_eq!(rep_and_count("FR - Joker - 2019 [4K]"), (0, 0));
        joker.view_type = view_type::HIDDEN;
        bulk_update(joker, bulk_action_type::UNHIDE).unwrap();
        assert_eq!(rep_and_count("EN - Joker - 2019"), (1, 2));
        assert_eq!(rep_and_count("FR - Joker - 2019 [4K]"), (0, 2));
    }

    #[test]
    fn custom_channel_changes_update_variant_groups() {
        let _guard = db_test();
        let source_id = seed_variants("variants-custom");
        let custom = |name: &str, id: Option<i64>| CustomChannel {
            data: Channel {
                id,
                ..test_channel(
                    name,
                    "http://example.invalid/variants-custom/x.ts",
                    source_id,
                    0,
                )
            },
            headers: None,
        };
        let row = |name: &str| {
            variant_state(source_id)
                .into_iter()
                .find(|r| r.0 == name)
                .unwrap()
        };
        do_tx(|tx| add_custom_channel(tx, custom("US - ESPN UHD", None))).unwrap();
        assert_eq!(
            row("US - ESPN UHD"),
            ("US - ESPN UHD".into(), Some("us|espn".into()), 0, 4)
        );
        assert_eq!(row("US - ESPN HD").3, 4);
        let id: i64 = get_conn()
            .unwrap()
            .query_row(
                "SELECT id FROM channels WHERE source_id = ? AND name = 'US - ESPN UHD'",
                params![source_id],
                |r| r.get(0),
            )
            .unwrap();
        edit_custom_channel(custom("LAT - ESPN FHD", Some(id))).unwrap();
        assert_eq!(row("US - ESPN HD").3, 3);
        assert_eq!(
            row("LAT - ESPN FHD"),
            ("LAT - ESPN FHD".into(), Some("lat|espn".into()), 0, 2)
        );
        assert_eq!(
            row("LAT - ESPN HD"),
            ("LAT - ESPN HD".into(), Some("lat|espn".into()), 1, 2)
        );
        delete_custom_channel(id).unwrap();
        assert_eq!(row("LAT - ESPN HD").3, 1);
    }

    #[test]
    fn event_migration_backfills_existing_rows() {
        let _guard = db_test();
        let source_id = test_source("events-backfill");
        // 2026-11-30 02:05 UTC; the source was last refreshed then.
        let refreshed = 1_796_004_300_i64;
        get_conn()
            .unwrap()
            .execute(
                "UPDATE sources SET last_updated = ? WHERE id = ?",
                params![refreshed, source_id],
            )
            .unwrap();
        do_tx(|tx| {
            // Rows as migrations 10-13 left them: derived as ordinary names.
            for (i, name) in [
                "US - NBA GAME 09 : GOLDEN STATE WARRIORS @ LA CLIPPERS NOV 29 – 8:30 PM ET / 1:30 AM UK (NOV 30)",
                "US - NBA GAME 17 : WARRIORS @ LA CLIPPERS (LA CLIPPERS IN-ARENA) NOV 29 – 8:30 PM ET / NOV 30 – 1:30 AM UK",
                "US - NBA GAME 11 :",
                "US - NBA TV HD",
            ]
            .iter()
            .enumerate()
            {
                let core = search_text::name_core(name);
                tx.execute(
                    "INSERT INTO channels (name, url, media_type, source_id, favorite, hidden, search_name, name_core, row_kind, variant_key) VALUES (?1, ?2, 0, ?3, 0, 0, ?4, ?5, 0, ?6)",
                    params![
                        name,
                        format!("http://example.invalid/events-backfill/{i}.ts"),
                        source_id,
                        search_text::search_name(name),
                        core,
                        search_text::variant_key(name, &core, 0, false),
                    ],
                )?;
            }
            backfill_events(tx)?;
            Ok(())
        })
        .unwrap();
        type Row = (
            String,
            String,
            u8,
            Option<String>,
            Option<i64>,
            Option<i64>,
            u8,
            i64,
            i64,
        );
        let rows: Vec<Row> = get_conn()
            .unwrap()
            .prepare(
                "SELECT name, name_core, row_kind, variant_key, event_start, event_end_estimate, event_feed, variant_rep, variant_count FROM channels WHERE source_id = ? ORDER BY id",
            )
            .unwrap()
            .query_map(params![source_id], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                    r.get(8)?,
                ))
            })
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        let start = 1_796_002_200; // 2026-11-30 01:30 UTC
        let key = "ev|us|nba game|1796002200|golden state warriors la clippers";
        assert_eq!(rows[0].1, "golden state warriors la clippers");
        assert_eq!(
            (
                rows[0].3.as_deref(),
                rows[0].4,
                rows[0].5,
                rows[0].6,
                rows[0].7,
                rows[0].8
            ),
            (Some(key), Some(start), Some(start + 4 * 3600), 0, 1, 2)
        );
        // The shorter spelling of the same fixture joined the main feed.
        assert_eq!(rows[1].1, "warriors la clippers");
        assert_eq!(
            (
                rows[1].3.as_deref(),
                rows[1].4,
                rows[1].6,
                rows[1].7,
                rows[1].8
            ),
            (Some(key), Some(start), 1, 0, 2)
        );
        // Empty slot: placeholder, never grouped.
        assert_eq!(
            (
                rows[2].1.as_str(),
                rows[2].2,
                rows[2].3.as_deref(),
                rows[2].4
            ),
            ("nba game 11", search_text::ROW_KIND_PLACEHOLDER, None, None)
        );
        // Ordinary channel: untouched.
        assert_eq!(
            (
                rows[3].1.as_str(),
                rows[3].2,
                rows[3].3.as_deref(),
                rows[3].4
            ),
            ("nba tv", 0, Some("us|nba tv"), None)
        );
    }

    #[test]
    fn variant_migration_backfills_existing_rows() {
        let _guard = db_test();
        let source_id = test_source("variants-backfill");
        do_tx(|tx| {
            for (i, name) in ["UK - OLD ROW HD", "UK - OLD ROW FHD"].iter().enumerate() {
                tx.execute(
                    "INSERT INTO channels (name, url, media_type, source_id, favorite, hidden, name_core) VALUES (?1, ?2, 0, ?3, 0, 0, 'old row')",
                    params![name, format!("http://example.invalid/variants-backfill/{i}.ts"), source_id],
                )?;
            }
            backfill_variant_keys(tx)?;
            Ok(())
        })
        .unwrap();
        assert_eq!(
            variant_state(source_id),
            vec![
                (
                    "UK - OLD ROW HD".to_string(),
                    Some("uk|old row".to_string()),
                    1,
                    2
                ),
                (
                    "UK - OLD ROW FHD".to_string(),
                    Some("uk|old row".to_string()),
                    0,
                    2
                ),
            ]
        );
        let indexes: i64 = get_conn()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name IN ('index_channels_variant', 'index_channels_browse_name', 'index_channels_browse_id')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(indexes, 3);
    }
}

#[cfg(test)]
mod test_bulk_load {
    use super::*;
    use rusqlite::Connection;

    fn channel_indexes(conn: &Connection) -> Vec<(String, String)> {
        conn.prepare(
            "SELECT name, sql FROM sqlite_master WHERE type = 'index' AND tbl_name = 'channels' ORDER BY name",
        )
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(|r| r.unwrap())
        .collect()
    }

    fn add_channels(conn: &Connection, source_id: i64, count: u64) {
        conn.execute(
            "INSERT OR IGNORE INTO sources (id, name) VALUES (?1, 'source ' || ?1)",
            params![source_id],
        )
        .unwrap();
        conn.execute(
            r#"
            WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < ?2)
            INSERT INTO channels (name, source_id, media_type, url)
            SELECT 'channel ' || i, ?1, 0, 'u' || i FROM n
            "#,
            params![source_id, count],
        )
        .unwrap();
    }

    #[test]
    fn indexes_are_dropped_and_recreated_identically() {
        let mut conn = create_test_db();
        let before = channel_indexes(&conn);
        let tx = conn.transaction().unwrap();
        let dropped = drop_secondary_channel_indexes(&tx).unwrap();
        assert!(!dropped.is_empty());
        let remaining = channel_indexes(&tx);
        assert!(!remaining.is_empty(), "unique indexes must stay");
        assert!(remaining.iter().all(|(_, sql)| sql.contains("UNIQUE")));
        assert_eq!(remaining.len() + dropped.len(), before.len());
        recreate_indexes(&tx, &dropped).unwrap();
        tx.commit().unwrap();
        assert_eq!(channel_indexes(&conn), before);
    }

    #[test]
    fn rollback_restores_dropped_indexes() {
        let mut conn = create_test_db();
        let before = channel_indexes(&conn);
        {
            let tx = conn.transaction().unwrap();
            drop_secondary_channel_indexes(&tx).unwrap();
            // dropped without commit, as a failed import does
        }
        assert_eq!(channel_indexes(&conn), before);
    }

    #[test]
    fn bulk_load_only_when_the_source_owns_most_rows() {
        let mut conn = create_test_db();
        add_channels(&conn, 1, BULK_MIN_ROWS);
        add_channels(&conn, 2, 10);
        let tx = conn.transaction().unwrap();
        // refresh of the big source, and first import of a big one
        assert!(should_bulk_load(&tx, 1, BULK_MIN_ROWS).unwrap());
        assert!(should_bulk_load(&tx, 3, 2 * BULK_MIN_ROWS).unwrap());
        // the small source must not trigger a rebuild of everybody's indexes
        assert!(!should_bulk_load(&tx, 2, 20).unwrap());
        assert!(!should_bulk_load(&tx, 3, BULK_MIN_ROWS - 1).unwrap());
        // too small to matter, even when alone
        assert!(!should_bulk_load(&tx, 2, 0).unwrap());
    }

    #[test]
    fn connection_settings_are_restored() {
        let conn = create_test_db();
        let cache_size = |conn: &Connection| -> i64 {
            conn.query_row("PRAGMA cache_size", [], |r| r.get(0))
                .unwrap()
        };
        let before = cache_size(&conn);
        let previous = tune_for_bulk_load(&conn).unwrap();
        assert_eq!(cache_size(&conn), -BULK_CACHE_KIB);
        restore_after_bulk_load(&conn, previous);
        assert_eq!(cache_size(&conn), before);
    }
}

#[cfg(test)]
mod test_preserve {
    use super::*;
    use rusqlite::Connection;

    const SOURCE: i64 = 1;

    fn insert(conn: &Connection, name: &str, media_type: u8, stream_id: Option<u64>) {
        conn.execute(
            "INSERT INTO channels (name, source_id, media_type, stream_id, url, favorite, hidden) VALUES (?, ?, ?, ?, ?, 0, 0)",
            params![name, SOURCE, media_type, stream_id, format!("{name}/{media_type}/{stream_id:?}")],
        )
        .unwrap();
    }

    fn db() -> Connection {
        let conn = create_test_db();
        conn.execute(
            "INSERT INTO sources (id, name) VALUES (?, 'test')",
            [SOURCE],
        )
        .unwrap();
        conn
    }

    /// (stream_id, name) of the favorite channels, in a stable order
    fn favorites(conn: &Connection) -> Vec<(Option<u64>, String)> {
        conn.prepare("SELECT stream_id, name FROM channels WHERE favorite = 1 ORDER BY media_type, stream_id, name")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(|r| r.unwrap())
            .collect()
    }

    /// Simulates a refresh: snapshot, delete everything, run `reimport`, restore.
    fn refresh(conn: &mut Connection, reimport: impl FnOnce(&Connection)) {
        let tx = conn.transaction().unwrap();
        snapshot_preserve(&tx, SOURCE).unwrap();
        delete_channels_by_source(&tx, SOURCE).unwrap();
        delete_groups_by_source(&tx, SOURCE).unwrap();
        reimport(&tx);
        restore_preserve_snapshot(&tx, SOURCE).unwrap();
        tx.commit().unwrap();
    }

    #[test]
    fn favorite_does_not_spread_to_channels_sharing_a_name() {
        let mut conn = db();
        insert(&conn, "News", media_type::LIVESTREAM, Some(1));
        insert(&conn, "News", media_type::LIVESTREAM, Some(2));
        conn.execute("UPDATE channels SET favorite = 1 WHERE stream_id = 2", [])
            .unwrap();
        refresh(&mut conn, |tx| {
            insert(tx, "News", media_type::LIVESTREAM, Some(1));
            insert(tx, "News", media_type::LIVESTREAM, Some(2));
        });
        assert_eq!(favorites(&conn), [(Some(2), "News".to_string())]);
    }

    #[test]
    fn state_follows_the_stream_id_through_a_rename() {
        let mut conn = db();
        insert(&conn, "Old name", media_type::LIVESTREAM, Some(7));
        conn.execute(
            "UPDATE channels SET favorite = 1, hidden = 1, last_watched = 123",
            [],
        )
        .unwrap();
        refresh(&mut conn, |tx| {
            insert(tx, "New name", media_type::LIVESTREAM, Some(7));
            insert(tx, "Old name", media_type::LIVESTREAM, Some(8));
        });
        let rows: Vec<(u64, bool, bool, Option<i64>)> = conn
            .prepare(
                "SELECT stream_id, favorite, hidden, last_watched FROM channels ORDER BY stream_id",
            )
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        assert_eq!(rows, [(7, true, true, Some(123)), (8, false, false, None)]);
    }

    #[test]
    fn same_stream_id_in_another_media_type_is_not_matched() {
        let mut conn = db();
        insert(&conn, "Live", media_type::LIVESTREAM, Some(5));
        insert(&conn, "Movie", media_type::MOVIE, Some(5));
        conn.execute("UPDATE channels SET favorite = 1 WHERE name = 'Movie'", [])
            .unwrap();
        refresh(&mut conn, |tx| {
            insert(tx, "Live", media_type::LIVESTREAM, Some(5));
            insert(tx, "Movie", media_type::MOVIE, Some(5));
        });
        assert_eq!(favorites(&conn), [(Some(5), "Movie".to_string())]);
    }

    #[test]
    fn rows_without_stream_id_fall_back_to_name() {
        let mut conn = db();
        insert(&conn, "Playlist channel", media_type::LIVESTREAM, None);
        insert(&conn, "Other", media_type::LIVESTREAM, None);
        conn.execute(
            "UPDATE channels SET favorite = 1 WHERE name = 'Playlist channel'",
            [],
        )
        .unwrap();
        refresh(&mut conn, |tx| {
            insert(tx, "Playlist channel", media_type::LIVESTREAM, None);
            insert(tx, "Other", media_type::LIVESTREAM, None);
            // a name match must not override the provider id
            insert(tx, "Playlist channel", media_type::LIVESTREAM, Some(9));
        });
        assert_eq!(favorites(&conn), [(None, "Playlist channel".to_string())]);
    }

    #[test]
    fn hidden_groups_stay_hidden_and_snapshot_is_discarded() {
        let mut conn = db();
        let add_groups = |conn: &Connection| {
            conn.execute_batch(
                "INSERT INTO groups (name, source_id) VALUES ('Hidden', 1), ('Shown', 1);",
            )
            .unwrap();
        };
        add_groups(&conn);
        conn.execute("UPDATE groups SET hidden = 1 WHERE name = 'Hidden'", [])
            .unwrap();
        refresh(&mut conn, |tx| add_groups(tx));
        let hidden: Vec<String> = conn
            .prepare("SELECT name FROM groups WHERE hidden = 1")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        assert_eq!(hidden, ["Hidden"]);
        let leftovers: i64 = conn
            .query_row("SELECT COUNT(*) FROM temp.sqlite_master", [], |r| r.get(0))
            .unwrap();
        assert_eq!(leftovers, 0);
    }
}

#[cfg(test)]
mod test_delete_source {
    use super::*;

    fn count(conn: &rusqlite::Connection, table: &str) -> i64 {
        conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    }

    fn db() -> rusqlite::Connection {
        let conn = create_test_db();
        conn.execute_batch(
            r#"
            INSERT INTO sources (id, name) VALUES (1, 'doomed'), (2, 'kept');
            INSERT INTO groups (id, name, source_id) VALUES (1, 'g', 1), (2, 'g', 2);
            INSERT INTO channels (name, source_id, group_id, url) VALUES ('a', 1, 1, 'u1'), ('b', 2, 2, 'u2');
            INSERT INTO seasons (name, season_number, series_id, source_id) VALUES ('s', 1, 1, 1);
            "#,
        )
        .unwrap();
        conn
    }

    #[test]
    fn deletes_only_the_given_source() {
        let mut conn = db();
        let tx = conn.transaction().unwrap();
        delete_source_tx(&tx, 1).unwrap();
        tx.commit().unwrap();
        for table in ["sources", "groups", "channels"] {
            assert_eq!(count(&conn, table), 1, "{table}");
        }
        assert_eq!(count(&conn, "seasons"), 0);
        assert_eq!(count(&conn, "channels WHERE source_id = 2"), 1);
    }

    #[test]
    fn unknown_source_is_an_error_and_changes_nothing() {
        let mut conn = db();
        {
            let tx = conn.transaction().unwrap();
            assert!(delete_source_tx(&tx, 99).is_err());
        }
        assert_eq!(count(&conn, "sources"), 2);
        assert_eq!(count(&conn, "channels"), 2);
    }
}
