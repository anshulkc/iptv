//! Offline downloads of single films and episodes.
//!
//! This file is the library: the `downloads` table and everything that reads
//! or changes a row. [`engine`] runs the queue that actually transfers files.
//!
//! `channels.id` is reassigned by every source refresh, and episode rows are
//! deleted by a refresh and only come back when their series is opened again.
//! A download therefore identifies its item the way the watch history does:
//! `(source_id, kind, item_key)`, with `channel_id` as a cached pointer that
//! [`relink_downloads`] and [`relink_series`] rebuild. Everything needed to
//! show, resume and play a download is stored on the row itself, so it keeps
//! working while its channel row is gone.

use crate::{
    media_type,
    settings::{get_default_record_path, get_settings},
    sql,
    types::Channel,
    utils::sanitize,
};
use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::Serialize;
use std::path::{Path, PathBuf};

pub mod engine;

/// A film. Same numbering as `watch_events.kind`.
pub const KIND_FILM: u8 = 1;
/// An episode: a film row with a `series_id`.
pub const KIND_EPISODE: u8 = 3;

pub const QUEUED: &str = "queued";
pub const DOWNLOADING: &str = "downloading";
pub const PAUSED: &str = "paused";
pub const DONE: &str = "done";
pub const FAILED: &str = "failed";
pub const MISSING: &str = "missing";

/// Paused because something is being watched on a source that has no free
/// connection. Lifted automatically when the player exits.
pub const REASON_WATCHING: &str = "watching";
/// Paused by the user. Only `resume_download` lifts it.
pub const REASON_USER: &str = "user";

/// A partial download lives next to its final path under this suffix.
pub const PART_SUFFIX: &str = ".part";
/// Longest file name (without extension) generated for a download.
const MAX_FILE_STEM: usize = 150;
const DEFAULT_EXTENSION: &str = "mp4";

/// Schema, applied as one migration step in `sql.rs`.
///
/// `kind`: 1 film, 3 episode. `item_key`: the stream id as text, or `n:` +
/// name when there is none (see `history.rs`). `url` is what the transfer
/// falls back to while the channel row is gone; it is never sent to the
/// interface. `bytes_total` stays NULL until the server has reported a size.
pub const MIGRATION: &str = r#"
CREATE TABLE IF NOT EXISTS "downloads" (
  "id"            INTEGER PRIMARY KEY,
  "source_id"     INTEGER NOT NULL,
  "kind"          INTEGER NOT NULL,
  "item_key"      TEXT    NOT NULL,
  "channel_id"    INTEGER,
  "title"         TEXT    NOT NULL,
  "series_title"  TEXT,
  "series_id"     INTEGER,
  "season_number" INTEGER,
  "episode_num"   INTEGER,
  "image"         TEXT,
  "url"           TEXT    NOT NULL,
  "path"          TEXT    NOT NULL,
  "bytes_total"   INTEGER,
  "bytes_done"    INTEGER NOT NULL DEFAULT 0,
  "state"         TEXT    NOT NULL,
  "paused_reason" TEXT,
  "error"         TEXT,
  "created_at"    INTEGER NOT NULL,
  "finished_at"   INTEGER
);
CREATE UNIQUE INDEX IF NOT EXISTS index_downloads_item ON downloads(source_id, kind, item_key);
CREATE INDEX IF NOT EXISTS index_downloads_channel ON downloads(channel_id);
CREATE INDEX IF NOT EXISTS index_downloads_state ON downloads(state);
"#;

/// One row of the download library, in the shape the interface receives.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Download {
    pub id: i64,
    /// The current channel row, when the item is in the catalog right now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channel_id: Option<i64>,
    pub source_id: i64,
    pub kind: u8,
    /// Film title or episode name.
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub series_title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub series_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub season_number: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub episode_num: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// Final file path. While downloading, the data is in `path` + `.part`.
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes_total: Option<u64>,
    pub bytes_done: u64,
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paused_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Unix seconds.
    pub created_at: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<i64>,
    /// Stream address. Holds the account's credentials: never serialized,
    /// never put in an error or a log line.
    #[serde(skip)]
    pub(crate) url: String,
    #[serde(skip)]
    pub(crate) item_key: String,
}

impl Download {
    pub(crate) fn part_path(&self) -> PathBuf {
        part_path(&self.path)
    }

    fn is_finished(&self) -> bool {
        self.state == DONE || self.state == MISSING
    }
}

/// Where the data of an unfinished download to `path` is kept.
pub(crate) fn part_path(path: &str) -> PathBuf {
    PathBuf::from(format!("{path}{PART_SUFFIX}"))
}

/// What the Downloads page shows above the list.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Summary {
    /// Bytes on disk of every download, finished or partial.
    pub used_bytes: u64,
    /// Free space in `folder`, when the system reports it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub free_bytes: Option<u64>,
    /// Where downloads go when the user does not choose a file.
    pub folder: String,
}

const COLUMNS: &str = "id, source_id, kind, item_key, channel_id, title, series_title, series_id, \
     season_number, episode_num, image, url, path, bytes_total, bytes_done, state, \
     paused_reason, error, created_at, finished_at";

fn row_to_download(row: &Row) -> rusqlite::Result<Download> {
    Ok(Download {
        id: row.get("id")?,
        channel_id: row.get("channel_id")?,
        source_id: row.get("source_id")?,
        kind: row.get("kind")?,
        title: row.get("title")?,
        series_title: row.get("series_title")?,
        series_id: row.get("series_id")?,
        season_number: row.get("season_number")?,
        episode_num: row.get("episode_num")?,
        image: row.get("image")?,
        path: row.get("path")?,
        bytes_total: row
            .get::<_, Option<i64>>("bytes_total")?
            .map(|n| n.max(0) as u64),
        bytes_done: row.get::<_, i64>("bytes_done")?.max(0) as u64,
        state: row.get("state")?,
        paused_reason: row.get("paused_reason")?,
        error: row.get("error")?,
        created_at: row.get("created_at")?,
        finished_at: row.get("finished_at")?,
        url: row.get("url")?,
        item_key: row.get("item_key")?,
    })
}

pub(crate) fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// Stable identity of a channel, as `(kind, item_key)`. Mirrors `ITEM_KIND`
/// and `ITEM_KEY` in `history.rs`.
pub(crate) fn item_identity(channel: &Channel) -> (u8, String) {
    let kind = if channel.series_id.is_some() {
        KIND_EPISODE
    } else {
        channel.media_type
    };
    let key = match channel.stream_id {
        Some(stream_id) => stream_id.to_string(),
        None => format!("n:{}", channel.name),
    };
    (kind, key)
}

pub(crate) fn get(conn: &Connection, id: i64) -> Result<Download> {
    conn.query_row(
        &format!("SELECT {COLUMNS} FROM downloads WHERE id = ?1"),
        params![id],
        row_to_download,
    )
    .optional()?
    .context("This download no longer exists")
}

/// Every download, newest first.
pub(crate) fn list(conn: &Connection) -> Result<Vec<Download>> {
    let downloads = conn
        .prepare(&format!(
            "SELECT {COLUMNS} FROM downloads ORDER BY created_at DESC, id DESC"
        ))?
        .query_map([], row_to_download)?
        .collect::<rusqlite::Result<_>>()?;
    Ok(downloads)
}

fn find_by_item(
    conn: &Connection,
    source_id: i64,
    kind: u8,
    item_key: &str,
) -> Result<Option<Download>> {
    Ok(conn
        .query_row(
            &format!(
                "SELECT {COLUMNS} FROM downloads WHERE source_id = ?1 AND kind = ?2 AND item_key = ?3"
            ),
            params![source_id, kind, item_key],
            row_to_download,
        )
        .optional()?)
}

/// What `enqueue` reads from the catalog about the item to download.
struct Item {
    source_id: i64,
    kind: u8,
    item_key: String,
    title: String,
    series_title: Option<String>,
    series_id: Option<i64>,
    season_number: Option<i64>,
    episode_num: Option<i64>,
    image: Option<String>,
    url: String,
}

fn read_item(conn: &Connection, channel_id: i64) -> Result<Item> {
    let (media_type, url, item): (u8, Option<String>, Item) = conn
        .query_row(
            r#"
            SELECT c.media_type, c.url, c.source_id,
                   CASE WHEN c.series_id IS NOT NULL THEN 3 ELSE c.media_type END,
                   COALESCE(CAST(c.stream_id AS TEXT), 'n:' || c.name),
                   COALESCE(c.name, ''),
                   (SELECT sc.name FROM channels sc
                     WHERE sc.media_type = 2 AND sc.url = CAST(c.series_id AS TEXT)
                       AND sc.source_id = c.source_id LIMIT 1),
                   c.series_id, NULLIF(s.season_number, ?2), c.episode_num, c.image
            FROM channels c
            LEFT JOIN seasons s ON s.id = c.season_id
            WHERE c.id = ?1 AND c.source_id IS NOT NULL
            "#,
            params![channel_id, sql::UNNUMBERED_SEASON],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    Item {
                        source_id: row.get(2)?,
                        kind: row.get(3)?,
                        item_key: row.get(4)?,
                        title: row.get(5)?,
                        series_title: row.get(6)?,
                        series_id: row.get(7)?,
                        season_number: row.get(8)?,
                        episode_num: row.get(9)?,
                        image: row.get(10)?,
                        url: String::new(),
                    },
                ))
            },
        )
        .optional()?
        .context("This title is no longer in the catalog")?;
    if media_type == media_type::LIVESTREAM {
        bail!("Live channels cannot be downloaded");
    }
    if media_type != media_type::MOVIE {
        bail!("Only single films and episodes can be downloaded");
    }
    let url = url
        .filter(|url| !url.is_empty())
        .context("This title has no stream address")?;
    Ok(Item { url, ..item })
}

/// Container formats a download keeps as its file extension.
const MEDIA_EXTENSIONS: [&str; 13] = [
    "mkv", "mp4", "avi", "mov", "m4v", "ts", "m2ts", "webm", "flv", "wmv", "mpg", "mpeg", "ogv",
];

/// File extension taken from a stream address, when it names a video format.
fn extension_of(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let last = path.rsplit('/').next().unwrap_or(path);
    last.rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase())
        .filter(|extension| MEDIA_EXTENSIONS.contains(&extension.as_str()))
        .unwrap_or_else(|| DEFAULT_EXTENSION.to_string())
}

/// A readable, file-system safe name: `Film.mkv`, or
/// `Series - S01E02 - Episode.mkv` for an episode.
fn file_stem(item: &Item) -> String {
    let title = sanitize(item.title.clone());
    let numbered = match (item.season_number, item.episode_num) {
        (Some(season), Some(episode)) if season >= 0 => Some(format!("S{season:02}E{episode:02}")),
        (_, Some(episode)) => Some(format!("E{episode:02}")),
        _ => None,
    };
    let series = item
        .series_title
        .clone()
        .map(sanitize)
        .filter(|s| !s.trim().is_empty());
    let mut parts: Vec<String> = Vec::new();
    if item.kind == KIND_EPISODE {
        parts.extend(series);
        parts.extend(numbered);
    }
    // An episode is often just called "Episode 3" or repeats the series name.
    if !title.trim().is_empty() && !parts.iter().any(|part| part == title.trim()) {
        parts.push(title.trim().to_string());
    }
    let stem = parts.join(" - ");
    let stem: String = stem
        .trim()
        .trim_matches('.')
        .chars()
        .take(MAX_FILE_STEM)
        .collect();
    if stem.is_empty() {
        "download".to_string()
    } else {
        stem
    }
}

fn path_is_taken(conn: &Connection, path: &str) -> Result<bool> {
    if Path::new(path).exists() || part_path(path).exists() {
        return Ok(true);
    }
    Ok(conn
        .query_row(
            "SELECT 1 FROM downloads WHERE path = ?1 LIMIT 1",
            params![path],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// A path in `folder` for `item` that no file and no other download uses.
fn unused_path(conn: &Connection, folder: &Path, item: &Item) -> Result<String> {
    let stem = file_stem(item);
    let extension = extension_of(&item.url);
    for attempt in 1..1000 {
        let name = if attempt == 1 {
            format!("{stem}.{extension}")
        } else {
            format!("{stem} ({attempt}).{extension}")
        };
        let path = folder.join(name).to_string_lossy().to_string();
        if !path_is_taken(conn, &path)? {
            return Ok(path);
        }
    }
    bail!("Could not find a free file name for this download")
}

/// The folder downloads go to when the user does not pick a file: the
/// recordings folder from the settings, else the default one.
pub(crate) fn default_folder() -> Result<PathBuf> {
    let folder = match get_settings()?
        .recording_path
        .filter(|path| !path.trim().is_empty())
    {
        Some(path) => path,
        None => get_default_record_path()?,
    };
    Ok(PathBuf::from(folder))
}

/// Adds `channel_id` to the queue, or returns the download that already
/// exists for that item. A download that failed or whose file went missing is
/// queued again. `path` is the file the user chose; without one a name is
/// made up in `folder`.
pub(crate) fn enqueue(
    conn: &Connection,
    channel_id: i64,
    path: Option<String>,
    folder: &Path,
    now: i64,
) -> Result<Download> {
    let item = read_item(conn, channel_id)?;
    if let Some(existing) = find_by_item(conn, item.source_id, item.kind, &item.item_key)? {
        conn.execute(
            "UPDATE downloads SET channel_id = ?2, url = ?3 WHERE id = ?1",
            params![existing.id, channel_id, item.url],
        )?;
        return match existing.state.as_str() {
            FAILED | MISSING => retry(conn, existing.id),
            _ => get(conn, existing.id),
        };
    }
    let path = match path.filter(|path| !path.trim().is_empty()) {
        Some(path) => {
            let taken: Option<i64> = conn
                .query_row(
                    "SELECT id FROM downloads WHERE path = ?1 LIMIT 1",
                    params![path],
                    |row| row.get(0),
                )
                .optional()?;
            if taken.is_some() {
                bail!("Another download already uses this file");
            }
            path
        }
        None => unused_path(conn, folder, &item)?,
    };
    conn.execute(
        r#"
        INSERT INTO downloads
          (source_id, kind, item_key, channel_id, title, series_title, series_id,
           season_number, episode_num, image, url, path, state, created_at)
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
        "#,
        params![
            item.source_id,
            item.kind,
            item.item_key,
            channel_id,
            item.title,
            item.series_title,
            item.series_id,
            item.season_number,
            item.episode_num,
            item.image,
            item.url,
            path,
            QUEUED,
            now
        ],
    )?;
    get(conn, conn.last_insert_rowid())
}

/// Moves a download to `state`. `reason` only means something for `paused`,
/// `error` for `failed`.
pub(crate) fn set_state(
    conn: &Connection,
    id: i64,
    state: &str,
    reason: Option<&str>,
    error: Option<&str>,
) -> Result<Download> {
    conn.execute(
        "UPDATE downloads SET state = ?2, paused_reason = ?3, error = ?4 WHERE id = ?1",
        params![id, state, reason, error],
    )?;
    get(conn, id)
}

pub(crate) fn set_progress(
    conn: &Connection,
    id: i64,
    bytes_done: u64,
    bytes_total: Option<u64>,
) -> Result<()> {
    conn.execute(
        "UPDATE downloads SET bytes_done = ?2, bytes_total = COALESCE(?3, bytes_total) WHERE id = ?1",
        params![id, bytes_done as i64, bytes_total.map(|n| n as i64)],
    )?;
    Ok(())
}

pub(crate) fn mark_done(conn: &Connection, id: i64, bytes: u64, now: i64) -> Result<Download> {
    conn.execute(
        r#"
        UPDATE downloads
        SET state = ?2, paused_reason = NULL, error = NULL, bytes_done = ?3, bytes_total = ?3,
            finished_at = ?4
        WHERE id = ?1
        "#,
        params![id, DONE, bytes as i64, now],
    )?;
    get(conn, id)
}

/// The user pauses a download that is not running. Returns it unchanged when
/// it is already finished or failed.
pub(crate) fn pause(conn: &Connection, id: i64) -> Result<Download> {
    let download = get(conn, id)?;
    match download.state.as_str() {
        QUEUED | DOWNLOADING | PAUSED => set_state(conn, id, PAUSED, Some(REASON_USER), None),
        _ => Ok(download),
    }
}

/// Puts a paused download back in the queue.
pub(crate) fn resume(conn: &Connection, id: i64) -> Result<Download> {
    let download = get(conn, id)?;
    match download.state.as_str() {
        PAUSED => set_state(conn, id, QUEUED, None, None),
        _ => Ok(download),
    }
}

/// Queues a failed download again, keeping what was already transferred, or
/// starts over for one whose file went missing.
pub(crate) fn retry(conn: &Connection, id: i64) -> Result<Download> {
    let download = get(conn, id)?;
    match download.state.as_str() {
        FAILED => set_state(conn, id, QUEUED, None, None),
        MISSING => {
            conn.execute(
                "UPDATE downloads SET bytes_done = 0, finished_at = NULL WHERE id = ?1",
                params![id],
            )?;
            set_state(conn, id, QUEUED, None, None)
        }
        _ => Ok(download),
    }
}

/// Deletes the row. Returns whether there was one, so that a removal is
/// announced exactly once.
pub(crate) fn delete_row(conn: &Connection, id: i64) -> Result<bool> {
    Ok(conn.execute("DELETE FROM downloads WHERE id = ?1", params![id])? == 1)
}

/// What is left to transfer, oldest first: queued downloads and those that
/// are only waiting for a playback to end.
pub(crate) fn runnable(conn: &Connection) -> Result<Vec<Download>> {
    let downloads = conn
        .prepare(&format!(
            "SELECT {COLUMNS} FROM downloads \
             WHERE state = ?1 OR (state = ?2 AND paused_reason = ?3) \
             ORDER BY created_at, id"
        ))?
        .query_map(params![QUEUED, PAUSED, REASON_WATCHING], row_to_download)?
        .collect::<rusqlite::Result<_>>()?;
    Ok(downloads)
}

/// At start-up nothing is transferring and nothing is being watched: what a
/// previous run left `downloading` or waiting for a player goes back in the
/// queue. Returns how many rows that were.
pub(crate) fn requeue_interrupted(conn: &Connection) -> Result<usize> {
    Ok(conn.execute(
        "UPDATE downloads SET state = ?1, paused_reason = NULL \
         WHERE state = ?2 OR (state = ?3 AND paused_reason = ?4)",
        params![QUEUED, DOWNLOADING, PAUSED, REASON_WATCHING],
    )?)
}

/// The stream address and channel row to transfer `download` from: the
/// catalog's current row when the item is still there (its address may have
/// changed, for instance after a password change), else what the download
/// remembered.
pub(crate) fn current_address(
    conn: &Connection,
    download: &Download,
) -> Result<(String, Option<i64>)> {
    let linked: Option<(i64, Option<String>)> = match download.channel_id {
        Some(channel_id) => conn
            .query_row(
                r#"
                SELECT c.id, c.url FROM channels c
                WHERE c.id = ?1 AND c.source_id = ?2
                  AND COALESCE(CAST(c.stream_id AS TEXT), 'n:' || c.name) = ?3
                "#,
                params![channel_id, download.source_id, download.item_key],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?,
        None => None,
    };
    Ok(match linked {
        Some((channel_id, Some(url))) if !url.is_empty() => (url, Some(channel_id)),
        _ => (download.url.clone(), None),
    })
}

/// Points downloads back at their channel rows. `scope` is an extra SQL
/// condition on `downloads` that binds `?1` and `?2`. Same two passes as the
/// watch history: by stream id, then by name for items without one.
fn relink(conn: &Connection, scope: &str, first: i64, second: i64) -> Result<usize> {
    let examined = conn.execute(
        &format!(
            r#"
            UPDATE downloads SET channel_id = (
              SELECT c.id FROM channels c
              WHERE c.stream_id = CAST(downloads.item_key AS INTEGER)
                AND CAST(c.stream_id AS TEXT) = downloads.item_key
                AND c.source_id = downloads.source_id
                AND (CASE WHEN c.series_id IS NOT NULL THEN 3 ELSE c.media_type END) = downloads.kind
              LIMIT 1)
            WHERE {scope}
            "#
        ),
        params![first, second],
    )?;
    conn.execute(
        &format!(
            r#"
            UPDATE downloads SET channel_id = (
              SELECT c.id FROM channels c
              WHERE c.name = substr(downloads.item_key, 3)
                AND c.stream_id IS NULL
                AND c.source_id = downloads.source_id
                AND (CASE WHEN c.series_id IS NOT NULL THEN 3 ELSE c.media_type END) = downloads.kind
                AND (downloads.kind <> 3 OR c.series_id = downloads.series_id)
              LIMIT 1)
            WHERE channel_id IS NULL AND item_key LIKE 'n:%' AND {scope}
            "#
        ),
        params![first, second],
    )?;
    Ok(examined)
}

/// Re-links every download of `source_id` after a refresh re-created the
/// source's channels. Call it in the refresh transaction. Downloads whose
/// item is not in the catalog (every episode, right after a refresh) keep a
/// NULL `channel_id` and stay fully usable.
pub fn relink_downloads(conn: &Connection, source_id: i64) -> Result<usize> {
    relink(conn, "source_id = ?1 AND ?2 = ?2", source_id, 0)
}

/// Re-links the episode downloads of one series, after its episodes were
/// fetched again.
pub fn relink_series(conn: &Connection, source_id: i64, series_id: i64) -> Result<usize> {
    relink(
        conn,
        "source_id = ?1 AND kind = 3 AND series_id = ?2",
        source_id,
        series_id,
    )
}

/// A source is being deleted. Finished downloads stay: their files are still
/// playable (with `play_download`), under a negative `source_id` that says
/// the source is gone. Unfinished ones are removed and returned, so the
/// caller can delete their partial files.
pub(crate) fn remove_source(conn: &Connection, source_id: i64) -> Result<Vec<Download>> {
    let unfinished: Vec<Download> = conn
        .prepare(&format!(
            "SELECT {COLUMNS} FROM downloads WHERE source_id = ?1 AND state NOT IN (?2, ?3)"
        ))?
        .query_map(params![source_id, DONE, MISSING], row_to_download)?
        .collect::<rusqlite::Result<_>>()?;
    conn.execute(
        "DELETE FROM downloads WHERE source_id = ?1 AND state NOT IN (?2, ?3)",
        params![source_id, DONE, MISSING],
    )?;
    // The kept rows must not be mistaken for items of a later source that is
    // given the same id (SQLite reuses the highest one): move them to a
    // source id no source can have. `-id` keeps the item index unique.
    conn.execute(
        "UPDATE downloads SET channel_id = NULL, source_id = -id WHERE source_id = ?1",
        params![source_id],
    )?;
    Ok(unfinished)
}

/// Stable identity of the catalog row `channel_id`, as
/// `(source_id, kind, item_key)`.
fn row_identity(conn: &Connection, channel_id: i64) -> Result<Option<(i64, u8, String)>> {
    Ok(conn
        .query_row(
            r#"
            SELECT c.source_id,
                   CASE WHEN c.series_id IS NOT NULL THEN 3 ELSE c.media_type END,
                   COALESCE(CAST(c.stream_id AS TEXT), 'n:' || c.name)
            FROM channels c
            WHERE c.id = ?1 AND c.source_id IS NOT NULL
            "#,
            params![channel_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?)
}

/// The finished download of `channel`, if there is one. Looked up by the
/// item's stable identity, never by the cached `channel_id`. The identity is
/// read from the catalog row: the rows the interface holds do not say
/// whether they are an episode (`search` leaves `series_id` out).
pub(crate) fn finished_for(conn: &Connection, channel: &Channel) -> Result<Option<Download>> {
    let from_row = match channel.id {
        Some(id) => row_identity(conn, id)?,
        None => None,
    };
    let (source_id, kind, item_key) = match from_row {
        Some(identity) => identity,
        None => {
            let Some(source_id) = channel.source_id else {
                return Ok(None);
            };
            let (kind, item_key) = item_identity(channel);
            (source_id, kind, item_key)
        }
    };
    Ok(find_by_item(conn, source_id, kind, &item_key)?.filter(|download| download.state == DONE))
}

/// The local file to play instead of streaming `download`, or None after
/// marking it `missing` because the file is gone. A file that was missing
/// and is back (an external drive plugged in again) counts as done again.
pub(crate) fn local_file(conn: &Connection, download: &Download) -> Result<Option<String>> {
    if Path::new(&download.path).is_file() {
        if download.state == MISSING {
            set_state(conn, download.id, DONE, None, None)?;
        }
        return Ok(Some(download.path.clone()));
    }
    set_state(conn, download.id, MISSING, None, None)?;
    Ok(None)
}

/// The episodes that follow `channel` in its season, in order, as
/// `(stream address, finished download)`.
pub(crate) fn episodes_after(
    conn: &Connection,
    channel: &Channel,
) -> Result<Vec<(String, Option<Download>)>> {
    let rows: Vec<(String, Option<i64>)> = conn
        .prepare(
            r#"
            SELECT c.url,
                   (SELECT d.id FROM downloads d
                     WHERE d.source_id = c.source_id AND d.kind = 3 AND d.state = ?3
                       AND d.item_key = COALESCE(CAST(c.stream_id AS TEXT), 'n:' || c.name)
                     LIMIT 1)
            FROM channels c
            WHERE c.season_id = ?1 AND c.episode_num > ?2 AND c.url IS NOT NULL
            ORDER BY c.episode_num
            "#,
        )?
        .query_map(
            params![channel.season_id, channel.episode_num, DONE],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?
        .collect::<rusqlite::Result<_>>()?;
    rows.into_iter()
        .map(|(url, download_id)| {
            let download = download_id.map(|id| get(conn, id)).transpose()?;
            Ok((url, download))
        })
        .collect()
}

/// What of a play can come from downloaded files.
#[derive(Debug, Default, PartialEq)]
pub struct Offline {
    /// The downloaded file of the channel itself.
    pub file: Option<String>,
    /// The episodes that follow, each as its downloaded file when there is
    /// one and as its stream address otherwise. None: not looked up.
    pub next_episodes: Option<Vec<String>>,
    /// Nothing in this play is streamed.
    pub all_local: bool,
}

fn offline(conn: &Connection, channel: &Channel, changed: &mut Vec<Download>) -> Result<Offline> {
    let mut resolve = |download: Option<Download>| -> Result<Option<String>> {
        let Some(download) = download else {
            return Ok(None);
        };
        let file = local_file(conn, &download)?;
        if file.is_none() {
            changed.push(get(conn, download.id)?);
        }
        Ok(file)
    };
    let file = resolve(finished_for(conn, channel)?)?;
    let mut all_local = file.is_some();
    let next_episodes = if channel.episode_num.is_some() {
        let mut next = Vec::new();
        for (url, download) in episodes_after(conn, channel)? {
            match resolve(download)? {
                Some(file) => next.push(file),
                None => {
                    all_local = false;
                    next.push(url);
                }
            }
        }
        Some(next)
    } else {
        None
    };
    Ok(Offline {
        file,
        next_episodes,
        all_local,
    })
}

/// Looks up which parts of playing `channel` are available offline. A
/// download whose file has disappeared is marked `missing` on the way, and
/// that part is streamed. Never fails a play: on any error everything is
/// streamed.
pub fn offline_for(channel: &Channel, engine: Option<&engine::Engine>) -> Offline {
    let mut changed = Vec::new();
    let found = sql::get_conn().and_then(|conn| offline(&conn, channel, &mut changed));
    if let Some(engine) = engine {
        for download in &changed {
            engine.changed(download);
        }
    }
    found.unwrap_or_else(|e| {
        crate::log::log(format!("downloads: {e:#}"));
        Offline::default()
    })
}

/// Bytes on disk of every download, finished or partial.
pub(crate) fn used_bytes(conn: &Connection) -> Result<u64> {
    let used: i64 = conn.query_row(
        "SELECT COALESCE(SUM(bytes_done), 0) FROM downloads WHERE state <> ?1",
        params![MISSING],
        |row| row.get(0),
    )?;
    Ok(used.max(0) as u64)
}

/// Free bytes on the volume that holds `path` (or its nearest existing
/// parent), when the system can tell.
pub(crate) fn free_bytes(path: &Path) -> Option<u64> {
    let existing = path.ancestors().find(|ancestor| ancestor.exists())?;
    free_bytes_at(existing)
}

#[cfg(unix)]
fn free_bytes_at(path: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut stats = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: `path` is a valid NUL-terminated string and `stats` points to
    // writable memory of the right size; statvfs fills it on success.
    let stats = unsafe {
        if libc::statvfs(path.as_ptr(), stats.as_mut_ptr()) != 0 {
            return None;
        }
        stats.assume_init()
    };
    #[allow(clippy::unnecessary_cast)]
    Some((stats.f_bavail as u64).saturating_mul(stats.f_frsize as u64))
}

/// Not implemented for this platform: the space check is skipped.
#[cfg(not(unix))]
fn free_bytes_at(_path: &Path) -> Option<u64> {
    None
}

/// Pool-backed entry points for callers that have no connection of their own.
pub fn list_downloads() -> Result<Vec<Download>> {
    list(&*sql::get_conn()?)
}

pub fn downloads_summary() -> Result<Summary> {
    let folder = default_folder()?;
    Ok(Summary {
        used_bytes: used_bytes(&*sql::get_conn()?)?,
        free_bytes: free_bytes(&folder),
        folder: folder.to_string_lossy().to_string(),
    })
}

#[cfg(test)]
mod tests;
