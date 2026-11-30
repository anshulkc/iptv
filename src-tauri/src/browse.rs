//! Commands for the search-first UI: one grouped search call, listings with
//! totals, and title variants. The existing `search` command is untouched.

use std::collections::HashMap;

use anyhow::{Result, bail};
use rusqlite::{Connection, Row, params_from_iter, types::Value};
use serde::{Deserialize, Serialize};

use crate::event_slot::{self, EventState};
use crate::live_prefs::{RankPrefs, Reason, ReasonKind};
use crate::search_text::{self, NameParts, SearchQuery};
use crate::sql::{self, ChannelMatch};
use crate::types::Channel;
use crate::{sort_type, view_type};

/// Items per media type returned by `search_grouped` when the caller does
/// not say.
const DEFAULT_GROUP_LIMIT: u32 = 12;
/// Items per `browse` page when the caller does not say.
const DEFAULT_PAGE_LIMIT: u32 = 60;
/// Upper bound for any caller-supplied page size.
const MAX_LIMIT: u32 = 200;
/// Live, movies, series: the order groups are returned in.
const MEDIA_TYPES: [u8; 3] = [0, 1, 2];

/// Rows the new UI lists: playable, not hidden, and not an episode (episodes
/// are stored as movies with a series id and belong to their series).
const LISTABLE: &str = "url IS NOT NULL AND hidden = 0 AND series_id IS NULL";

/// A channel as shown in a list: the stored row plus its name split into a
/// clean title and decoration (prefix, year, quality, tags).
#[derive(Debug, Clone, Serialize)]
pub struct Item {
    #[serde(flatten)]
    pub channel: Channel,
    #[serde(flatten)]
    pub parts: NameParts,
    /// Prefix, quality and tags in one string (`EN · 4K · MULTI-SUB`), for a
    /// version picker.
    pub variant_label: String,
    /// Visible forms of this title (quality / language versions, or the
    /// feeds of one event), this row included. 1 when it has no variants.
    pub variant_count: u32,
    /// Set for live event slots: what the slot carries and when. For these
    /// rows `title` is the event title and `variant_label` names the feed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub event: Option<EventInfo>,
    /// True for a permanent live channel (always on air), as opposed to an
    /// event slot. Lets a result list tell `NBA TEAMS - GOLDEN STATE
    /// WARRIORS` from tonight's Warriors game.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub always_on: bool,
    /// Set by `list_events` when personal ranking moved the item up: why
    /// (`team`, `family`, `history`, `country`, `big_event`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<ReasonKind>,
    /// The followed or learned name behind `reason` (`Warriors`, `NBA GAME`,
    /// `US`); absent for `big_event`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason_name: Option<String>,
}

/// The event a live event slot carries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EventInfo {
    /// The slot, without country prefix: `NBA GAME 09`. May be empty.
    pub slot: String,
    /// `GOLDEN STATE WARRIORS @ LA CLIPPERS`; empty for an empty slot.
    pub title: String,
    /// Which feed this is (`LA CLIPPERS IN-ARENA`, `Home`, `ESPAÑOL`);
    /// absent for the main feed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Start in unix seconds. Names carry no year, so it is the occurrence
    /// nearest to the last import.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub starts_at: Option<i64>,
    /// ESTIMATED end of the live window (unix seconds): names never say how
    /// long an event lasts, so this is the start plus a default per kind of
    /// event (4 h; 6 h fight cards; 8 h day-long sports). `state` turns from
    /// `live` to `ended` here.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ends_at_estimate: Option<i64>,
    /// True when the name gave a time but no date; the date was taken as
    /// the one nearest to the last import.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub date_inferred: bool,
    /// Where the event is relative to the clock when the request was served.
    pub state: EventState,
}

/// Stored event times of a row: start and estimated end (unix seconds).
type EventTimes = (Option<i64>, Option<i64>);

impl Item {
    fn from_channel(channel: Channel, variant_count: u32, stored: EventTimes) -> Self {
        let mut parts = search_text::name_parts(&channel.name);
        let mut variant_label = parts.label();
        let slot = (channel.media_type == 0 && channel.series_id.is_none())
            .then(|| event_slot::parse(&channel.name))
            .flatten();
        let event = slot.map(|slot| {
            let now = sql::now_unix();
            // Normally stored at import; computed here for rows that predate
            // the columns.
            let starts_at = stored.0.or_else(|| slot.time?.to_unix_near(now));
            let ends_at_estimate = stored.1.or_else(|| {
                Some(starts_at? + event_slot::live_window_secs(&slot.slot, &slot.title))
            });
            let state = if slot.is_empty() {
                EventState::Empty
            } else {
                event_slot::state_at(now, starts_at, ends_at_estimate)
            };
            parts.title = if slot.title.is_empty() {
                slot.slot.clone()
            } else {
                slot.title.clone()
            };
            variant_label = match &slot.note {
                Some(note) if !slot.slot.is_empty() => format!("{} · {note}", slot.slot),
                Some(note) => note.clone(),
                None => slot.slot.clone(),
            };
            EventInfo {
                date_inferred: slot.time.is_some_and(|time| time.date.is_none()),
                starts_at: starts_at.filter(|_| !slot.is_empty()),
                ends_at_estimate: ends_at_estimate.filter(|_| !slot.is_empty()),
                slot: slot.slot,
                title: slot.title,
                note: slot.note,
                state,
            }
        });
        Item {
            always_on: event.is_none()
                && channel.media_type == 0
                && channel.series_id.is_none()
                && search_text::row_kind(&channel.name) == search_text::ROW_KIND_NORMAL,
            variant_label,
            variant_count: variant_count.max(1),
            event,
            channel,
            parts,
            reason: None,
            reason_name: None,
        }
    }

    fn from_row(row: &Row) -> rusqlite::Result<Self> {
        let variant_count = row.get::<_, Option<u32>>("variant_count")?.unwrap_or(1);
        let stored = (row.get("event_start")?, row.get("event_end_estimate")?);
        Ok(Item::from_channel(
            sql::row_to_channel(row)?,
            variant_count,
            stored,
        ))
    }
}

/// Window partition that puts the forms of one title together; rows without
/// a variant key stay on their own.
const VARIANT_PARTITION: &str = "source_id, media_type, COALESCE(variant_key, 'id:' || id)";

/// Event states a result can be narrowed to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EventStateFilter {
    Live,
    Upcoming,
    Ended,
    /// Empty slots (`NBA GAME 11 :`, `NO EVENT`).
    Empty,
}

/// Optional narrowing of a result, shared by `search_grouped` and `browse`.
/// A row must pass every filter that is given; inside one filter any of the
/// listed values is enough.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ItemFilters {
    /// Country / language tags as in `Item.prefix` (`US`, `EN`), any case.
    #[serde(default)]
    pub prefixes: Vec<String>,
    /// Quality markers as in `Item.quality` (`4K`, `FHD`), any case. Matched
    /// as a word anywhere in the name.
    #[serde(default)]
    pub quality: Vec<String>,
    /// Only event slots in one of these states (by the clock right now).
    #[serde(default)]
    pub event_states: Vec<EventStateFilter>,
}

impl ItemFilters {
    fn is_empty(&self) -> bool {
        self.prefixes.is_empty() && self.quality.is_empty() && self.event_states.is_empty()
    }

    /// WHERE terms (to AND with the rest) and the values to bind to them.
    fn conditions(&self) -> (Vec<String>, Vec<Value>) {
        let mut conditions = Vec::new();
        let mut values = Vec::new();
        if !self.prefixes.is_empty() {
            conditions.push(format!(
                "prefix IN ({})",
                sql::generate_placeholders(self.prefixes.len())
            ));
            values.extend(
                self.prefixes
                    .iter()
                    .map(|prefix| Value::Text(prefix.trim().to_uppercase())),
            );
        }
        let quality: Vec<String> = self
            .quality
            .iter()
            .map(|token| search_text::fold(token))
            .filter(|token| !token.is_empty())
            .collect();
        if !quality.is_empty() || !self.quality.is_empty() {
            let terms = vec!["(' ' || search_name || ' ') LIKE '% ' || ? || ' %'"; quality.len()];
            conditions.push(if terms.is_empty() {
                "0".to_string()
            } else {
                format!("({})", terms.join(" OR "))
            });
            values.extend(quality.into_iter().map(Value::Text));
        }
        if !self.event_states.is_empty() {
            let now = sql::now_unix();
            let mut terms = Vec::new();
            for state in &self.event_states {
                match state {
                    EventStateFilter::Live => {
                        terms.push("(event_start IS NOT NULL AND event_start <= ? AND ? < event_end_estimate)");
                        values.extend([Value::Integer(now), Value::Integer(now)]);
                    }
                    EventStateFilter::Upcoming => {
                        terms.push("(event_start > ?)");
                        values.push(Value::Integer(now));
                    }
                    EventStateFilter::Ended => {
                        terms.push("(event_start IS NOT NULL AND event_end_estimate <= ?)");
                        values.push(Value::Integer(now));
                    }
                    EventStateFilter::Empty => terms.push("(media_type = 0 AND row_kind = 1)"),
                }
            }
            conditions.push(format!("({})", terms.join(" OR ")));
        }
        (conditions, values)
    }
}

/// How many of the top values of each facet are returned.
const FACET_LIMIT: usize = 15;

#[derive(Debug, Clone, Serialize)]
pub struct PrefixFacet {
    pub prefix: String,
    pub count: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct CategoryFacet {
    pub id: i64,
    pub name: String,
    pub count: u64,
}

/// What a result can be narrowed by, for filter chips. Counts are rows.
#[derive(Debug, Clone, Serialize)]
pub struct Facets {
    /// The most frequent country / language prefixes, largest first.
    pub prefixes: Vec<PrefixFacet>,
    /// The categories holding the most rows, largest first.
    pub categories: Vec<CategoryFacet>,
    /// Whether any row is marked 4K / UHD.
    pub has_4k: bool,
}

/// Facets of the rows selected by `where_sql` (with `values` bound to it).
fn facets(
    conn: &Connection,
    index_hint: &str,
    where_sql: &str,
    values: &[Value],
) -> Result<Facets> {
    let prefixes = conn
        .prepare_cached(&format!(
            "SELECT prefix, COUNT(*) AS n
             FROM channels {index_hint}
             WHERE {where_sql} AND prefix IS NOT NULL
             GROUP BY prefix
             ORDER BY n DESC, prefix LIMIT {FACET_LIMIT}"
        ))?
        .query_map(params_from_iter(values.iter()), |row| {
            Ok(PrefixFacet {
                prefix: row.get(0)?,
                count: row.get(1)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut categories = conn
        .prepare_cached(&format!(
            "SELECT group_id, COUNT(*) AS n
             FROM channels {index_hint}
             WHERE {where_sql} AND group_id IS NOT NULL
             GROUP BY group_id
             ORDER BY n DESC, group_id LIMIT {FACET_LIMIT}"
        ))?
        .query_map(params_from_iter(values.iter()), |row| {
            Ok(CategoryFacet {
                id: row.get(0)?,
                name: String::new(),
                count: row.get(1)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if !categories.is_empty() {
        let ids: Vec<i64> = categories.iter().map(|c| c.id).collect();
        let names = conn
            .prepare_cached(&format!(
                "SELECT id, name FROM groups WHERE id IN ({})",
                sql::generate_placeholders(ids.len())
            ))?
            .query_map(params_from_iter(ids.iter()), |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, Option<String>>(1)?))
            })?
            .collect::<rusqlite::Result<HashMap<_, _>>>()?;
        for category in &mut categories {
            category.name = names
                .get(&category.id)
                .cloned()
                .flatten()
                .unwrap_or_default();
        }
    }
    let has_4k = conn
        .prepare_cached(&format!(
            "SELECT EXISTS(
               SELECT 1 FROM channels {index_hint}
               WHERE {where_sql}
               AND ((' ' || search_name || ' ') LIKE '% 4k %'
                    OR (' ' || search_name || ' ') LIKE '% uhd %'))"
        ))?
        .query_row(params_from_iter(values.iter()), |row| row.get(0))?;
    Ok(Facets {
        prefixes,
        categories,
        has_4k,
    })
}

#[derive(Debug, Clone, Deserialize)]
pub struct GroupedSearchRequest {
    pub query: String,
    pub source_ids: Vec<i64>,
    /// Restrict to one media type (0 live, 1 movie, 2 series).
    #[serde(default)]
    pub scope: Option<u8>,
    /// Items per media type (default 12, at most 200).
    #[serde(default)]
    pub limit: Option<u32>,
    /// Return one item per title: quality / language versions are folded
    /// into the best-ranked one (see `variant_count`, `get_variants`).
    #[serde(default)]
    pub collapse_variants: bool,
    /// Narrow the matches (`prefixes`, `quality`, `event_states`).
    #[serde(flatten)]
    pub filters: ItemFilters,
    /// Also return `facets` for filter chips (extra queries; off by default).
    #[serde(default)]
    pub include_facets: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct MediaGroup {
    pub media_type: u8,
    /// All matches of this media type, not just the returned ones (titles
    /// rather than rows when variants are collapsed).
    pub total: u64,
    pub items: Vec<Item>,
}

/// A category (provider group) whose name matches the query.
#[derive(Debug, Clone, Serialize)]
pub struct CategoryHit {
    pub id: i64,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_type: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    pub source_id: i64,
    /// Visible, playable channels in the category.
    pub item_count: u64,
}

/// How the query text was matched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum MatchMode {
    /// Nothing to search for.
    Empty,
    /// One or two characters: names starting with them.
    Prefix,
    /// Ranked full-text match.
    Words,
    /// Literal substring match (no letters or digits in the query, or the
    /// search index is unavailable).
    Literal,
}

#[derive(Debug, Clone, Serialize)]
pub struct GroupedSearchResult {
    /// The query the results are for: the trimmed input, or its corrected
    /// form when `corrected_from` is set.
    pub query: String,
    /// The text as typed, when typo correction replaced one of its words.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub corrected_from: Option<String>,
    pub mode: MatchMode,
    /// False while the search index is stale and could not be rebuilt; the
    /// results then come from a plain substring match.
    pub index_ready: bool,
    /// The single best match across all media types.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top: Option<Item>,
    /// One entry per media type in scope (live, movies, series), also when it
    /// has no match.
    pub groups: Vec<MediaGroup>,
    pub categories: Vec<CategoryHit>,
    /// With `include_facets`: what the matches (of the scope, before the
    /// `prefixes` / `quality` / `event_states` filters) can be narrowed by.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub facets: Option<Facets>,
}

fn scope_media_types(scope: Option<u8>) -> Result<Vec<u8>> {
    match scope {
        None => Ok(MEDIA_TYPES.to_vec()),
        Some(media_type) if MEDIA_TYPES.contains(&media_type) => Ok(vec![media_type]),
        Some(other) => bail!("Invalid search scope {other}"),
    }
}

fn int_values<T: Copy + Into<i64>>(values: &[T]) -> impl Iterator<Item = Value> + '_ {
    values.iter().map(|v| Value::Integer((*v).into()))
}

/// One search box call: ranked matches grouped by media type with totals,
/// the best overall match, and matching categories.
pub fn search_grouped(request: GroupedSearchRequest) -> Result<GroupedSearchResult> {
    let media_types = scope_media_types(request.scope)?;
    let limit = request
        .limit
        .unwrap_or(DEFAULT_GROUP_LIMIT)
        .clamp(1, MAX_LIMIT);
    let input = request.query.trim();
    let mut conn = sql::get_conn()?;
    let mut result = GroupedSearchResult {
        query: input.to_string(),
        corrected_from: None,
        mode: MatchMode::Empty,
        index_ready: true,
        top: None,
        groups: media_types
            .iter()
            .map(|media_type| MediaGroup {
                media_type: *media_type,
                total: 0,
                items: Vec::new(),
            })
            .collect(),
        categories: Vec::new(),
        facets: None,
    };
    if input.is_empty() || request.source_ids.is_empty() {
        result.index_ready = !sql::search_index_is_dirty(&conn)?;
        return Ok(result);
    }

    let matcher = ChannelMatch::new(&mut conn, input, false, false);
    result.index_ready = !sql::search_index_is_dirty(&conn)?;
    let typed = SearchQuery::parse(input);
    result.mode = match &matcher {
        ChannelMatch::All => MatchMode::Empty,
        ChannelMatch::Like(_) => MatchMode::Literal,
        ChannelMatch::CorePrefix { .. } => MatchMode::Prefix,
        ChannelMatch::Words { .. } => MatchMode::Words,
    };
    if let (Some(used), Some(typed)) = (matcher.search_query(), typed.as_ref())
        && used.folded != typed.folded
    {
        result.corrected_from = Some(input.to_string());
        result.query = used.folded.clone();
    }

    // One pass over the matches: `pos` is the overall relevance position,
    // `rn` the position inside the media type. Only ids are ranked; the full
    // rows are fetched for the few that are returned. Ordering a media type by
    // `pos` is the same as ranking it on its own, because the media type is
    // constant inside the partition.
    let rank = match matcher.rank_order_sql() {
        Some(rank) => format!("{rank}, id"),
        None => "id".to_string(),
    };
    // The matches of the scope; the optional filters narrow them further.
    let base_where = format!(
        "({}) AND media_type IN ({}) AND source_id IN ({}) AND {LISTABLE}",
        matcher.where_sql(),
        sql::generate_placeholders(media_types.len()),
        sql::generate_placeholders(request.source_ids.len()),
    );
    let mut base_values = matcher.where_values();
    base_values.extend(int_values(&media_types));
    base_values.extend(int_values(&request.source_ids));
    let (filter_conditions, filter_values) = request.filters.conditions();
    if request.include_facets {
        result.facets = Some(facets(
            &conn,
            matcher.index_hint(),
            &base_where,
            &base_values,
        )?);
    }
    let statement = format!(
        r#"
        SELECT c.*, t.pos, t.group_total
        FROM (
            SELECT id, pos,
                   ROW_NUMBER() OVER (PARTITION BY media_type ORDER BY pos) AS rn,
                   COUNT(*) OVER (PARTITION BY media_type) AS group_total
            FROM (
                SELECT id, media_type, pos{variant_rank}
                FROM (
                    SELECT id, source_id, media_type, variant_key,
                           ROW_NUMBER() OVER (ORDER BY {rank}) AS pos
                    FROM channels {hint}
                    WHERE {base_where}
                    {narrowed}
                )
            )
            {variant_filter}
        ) t
        JOIN channels c ON c.id = t.id
        WHERE t.rn <= ?
        ORDER BY c.media_type, t.rn"#,
        narrowed = filter_conditions
            .iter()
            .map(|condition| format!("AND {condition}"))
            .collect::<Vec<_>>()
            .join("\n                    "),
        hint = matcher.index_hint(),
        variant_rank = if request.collapse_variants {
            // The best-ranked form of each title stands for it.
            format!(", ROW_NUMBER() OVER (PARTITION BY {VARIANT_PARTITION} ORDER BY pos) AS vrn")
        } else {
            String::new()
        },
        variant_filter = if request.collapse_variants {
            "WHERE vrn = 1"
        } else {
            ""
        },
    );
    let mut params = matcher.rank_order_values();
    params.extend(base_values.iter().cloned());
    params.extend(filter_values);
    params.push(Value::Integer(limit.into()));

    let mut best_pos = i64::MAX;
    {
        let mut stmt = conn.prepare_cached(&statement)?;
        let mut rows = stmt.query(params_from_iter(params))?;
        while let Some(row) = rows.next()? {
            let pos: i64 = row.get("pos")?;
            let total: u64 = row.get("group_total")?;
            let item = Item::from_row(row)?;
            if pos < best_pos {
                best_pos = pos;
                result.top = Some(item.clone());
            }
            if let Some(group) = result
                .groups
                .iter_mut()
                .find(|group| group.media_type == item.channel.media_type)
            {
                group.total = total;
                group.items.push(item);
            }
        }
    }

    // Categories are matched on what was typed; only when that finds nothing
    // is the corrected query tried (a word may exist in category names only).
    let mut queries: Vec<&SearchQuery> = Vec::new();
    if let Some(typed) = typed.as_ref() {
        queries.push(typed);
    }
    if result.corrected_from.is_some()
        && let Some(used) = matcher.search_query()
    {
        queries.push(used);
    }
    for query in queries {
        result.categories = matching_categories(
            &conn,
            query,
            &request.source_ids,
            &media_types,
            limit as usize,
        )?;
        if !result.categories.is_empty() {
            break;
        }
    }
    Ok(result)
}

fn default_true() -> bool {
    true
}

fn default_sort() -> u8 {
    sort_type::PROVIDER
}

#[derive(Debug, Clone, Deserialize)]
pub struct BrowseRequest {
    pub source_ids: Vec<i64>,
    /// Media types to list (0 live, 1 movie, 2 series). One type per list is
    /// the fast path.
    pub media_types: Vec<u8>,
    /// 0 everything (default), 1 favorites, 3 history.
    #[serde(default)]
    pub view: u8,
    /// Only this category.
    #[serde(default)]
    pub group_id: Option<i64>,
    /// Only rows matching this text, ordered by relevance.
    #[serde(default)]
    pub query: Option<String>,
    /// 0 name A-Z, 1 name Z-A, 2 provider order (default), 3 title A-Z, 4
    /// title Z-A. Name is the stored name with its `EN - ` prefix; title is
    /// what `Item.title` shows, without a leading article, numbers first,
    /// then year. Ignored by the history view (most recent first); breaks
    /// ties when `query` is set.
    #[serde(default = "default_sort")]
    pub sort: u8,
    /// Rows to skip (default 0).
    #[serde(default)]
    pub offset: u64,
    /// Rows to return (default 60, at most 200).
    #[serde(default)]
    pub limit: Option<u32>,
    /// Set to false on follow-up pages to skip the count (default true).
    #[serde(default = "default_true")]
    pub include_total: bool,
    /// List one item per title instead of one per quality / language
    /// version. Ignored by the favorites and history views, which list the
    /// exact rows the user marked or watched.
    #[serde(default)]
    pub collapse_variants: bool,
    /// Narrow the listing (`prefixes`, `quality`, `event_states`).
    #[serde(flatten)]
    pub filters: ItemFilters,
    /// Also return `facets` for filter chips (extra queries; off by default).
    #[serde(default)]
    pub include_facets: bool,
    /// Also return `letter_offsets` for an A to Z jump control (one extra
    /// query; off by default). Only name-sorted listings have them.
    #[serde(default)]
    pub include_letter_offsets: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct BrowsePage {
    /// Rows in the whole listing; absent when `include_total` was false.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total: Option<u64>,
    pub offset: u64,
    /// With `query`: the text as typed, when typo correction replaced one of
    /// its words (same rule as `search_grouped`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub corrected_from: Option<String>,
    pub items: Vec<Item>,
    /// With `include_facets`: what the listing (before the `group_id`,
    /// `prefixes`, `quality` and `event_states` filters) can be narrowed by.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub facets: Option<Facets>,
    /// With `include_letter_offsets`, for a listing sorted by name: where
    /// each initial first appears, in list order. Absent when the listing is
    /// not sorted by name (provider order, history, or text matches).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub letter_offsets: Option<Vec<LetterOffset>>,
}

/// Where an initial first appears in a name-sorted listing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LetterOffset {
    /// The initial of the sort key, upper-cased with accents folded (`É` ->
    /// `E`), and `#` for digits, symbols and spaces. For the title sorts the
    /// key is the title without a leading article (`The Matrix` is under
    /// M); for the name sorts it is the stored name as it is, with its
    /// `EN - ` style prefix and no article skipped.
    pub letter: String,
    /// Offset of the first item with that initial, for `browse` with the
    /// same filters, collapse setting and sort direction.
    pub offset: u64,
}

/// The jump-control letter for the first character of a name.
fn initial_letter(first: Option<&str>) -> String {
    search_text::fold(first.unwrap_or_default())
        .chars()
        .next()
        .filter(|c| c.is_alphabetic())
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_else(|| "#".to_string())
}

/// The pieces of one listing statement.
struct Listing {
    /// `INDEXED BY ...` or empty.
    index_hint: &'static str,
    /// WHERE terms, joined with AND.
    conditions: Vec<String>,
    values: Vec<Value>,
    order: String,
    order_values: Vec<Value>,
    /// Page through a covering index and fetch only the returned rows.
    covering: bool,
    /// Fold variants at query time.
    collapse: Option<Collapse>,
    /// The query as typed, when typo correction changed it.
    corrected_from: Option<String>,
    /// When the listing is in name or title order: the column its initials
    /// come from, and whether it is descending.
    letters: Option<(&'static str, bool)>,
}

/// Which form of a title stands for it when a listing is collapsed at query
/// time.
#[derive(Clone, Copy)]
enum Collapse {
    /// The one that comes first in the listing's own order (best match).
    FirstInOrder,
    /// The one with the lowest id (first in the provider's list).
    FirstById,
}

impl Listing {
    fn where_sql(&self) -> String {
        self.conditions.join("\n            AND ")
    }

    fn page(&self, conn: &Connection, offset: u64, limit: u32) -> Result<Vec<Item>> {
        let mut params = Vec::new();
        let statement = if let Some(collapse) = self.collapse {
            // Only ids are ranked. `pos` is the position in the uncollapsed
            // listing, so the surviving rows keep the listing's order.
            let pick = match collapse {
                Collapse::FirstInOrder => "pos",
                Collapse::FirstById => "id",
            };
            params.extend(self.order_values.iter().cloned());
            params.extend(self.values.iter().cloned());
            format!(
                r#"
            SELECT c.* FROM (
                SELECT id, pos FROM (
                    SELECT id, pos,
                           ROW_NUMBER() OVER (PARTITION BY {VARIANT_PARTITION} ORDER BY {pick}) AS vrn
                    FROM (
                        SELECT id, source_id, media_type, variant_key,
                               ROW_NUMBER() OVER (ORDER BY {order}) AS pos
                        FROM channels {hint}
                        WHERE {conditions}
                    )
                )
                WHERE vrn = 1
                ORDER BY pos
                LIMIT ? OFFSET ?
            ) page
            JOIN channels c ON c.id = page.id
            ORDER BY page.pos"#,
                hint = self.index_hint,
                conditions = self.where_sql(),
                order = self.order,
            )
        } else if self.covering {
            // The inner query only reads the index; `c.` qualifies the same
            // ORDER BY for the handful of rows that are returned.
            let outer_order = self
                .order
                .split(", ")
                .map(|term| format!("c.{term}"))
                .collect::<Vec<_>>()
                .join(", ");
            format!(
                r#"
            SELECT c.* FROM (
                SELECT id FROM channels {hint}
                WHERE {conditions}
                ORDER BY {order}
                LIMIT ? OFFSET ?
            ) page
            JOIN channels c ON c.id = page.id
            ORDER BY {outer_order}"#,
                hint = self.index_hint,
                conditions = self.where_sql(),
                order = self.order,
            )
        } else {
            format!(
                r#"
            SELECT * FROM channels {hint}
            WHERE {conditions}
            ORDER BY {order}
            LIMIT ? OFFSET ?"#,
                hint = self.index_hint,
                conditions = self.where_sql(),
                order = self.order,
            )
        };
        if self.collapse.is_none() {
            params.extend(self.values.iter().cloned());
            params.extend(self.order_values.iter().cloned());
        }
        params.push(Value::Integer(limit.into()));
        params.push(Value::Integer(i64::try_from(offset).unwrap_or(i64::MAX)));
        let mut stmt = conn.prepare_cached(&statement)?;
        let items = stmt
            .query_map(params_from_iter(params), Item::from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(items)
    }

    /// For a name-sorted listing: the offset of the first item of each
    /// initial, in list order. One grouped pass over the same rows the
    /// listing pages through (index-only for a whole media type).
    ///
    /// Names are sorted as stored, byte by byte, so the first characters
    /// come out in sort order; several of them can fold to one letter (`E`,
    /// `e`, `É`), and the letter then points at whichever comes first.
    fn letter_offsets(&self, conn: &Connection) -> Result<Option<Vec<LetterOffset>>> {
        let Some((column, descending)) = self.letters else {
            return Ok(None);
        };
        let statement = match self.collapse {
            None => format!(
                "SELECT substr({column}, 1, 1) AS initial, COUNT(*) FROM channels {} WHERE {} GROUP BY initial ORDER BY initial",
                self.index_hint,
                self.where_sql()
            ),
            // Folded at query time: count the rows that stand for a title.
            Some(Collapse::FirstById) => format!(
                "SELECT substr({column}, 1, 1) AS initial, COUNT(*) FROM channels
                 WHERE id IN (SELECT MIN(id) FROM channels {} WHERE {} GROUP BY {VARIANT_PARTITION})
                 GROUP BY initial ORDER BY initial",
                self.index_hint,
                self.where_sql()
            ),
            Some(Collapse::FirstInOrder) => return Ok(None),
        };
        let mut initials = conn
            .prepare_cached(&statement)?
            .query_map(params_from_iter(self.values.iter()), |row| {
                Ok((row.get::<_, Option<String>>(0)?, row.get::<_, u64>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if descending {
            initials.reverse();
        }
        let mut offsets: Vec<LetterOffset> = Vec::new();
        let mut offset = 0;
        for (initial, count) in initials {
            let letter = initial_letter(initial.as_deref());
            if !offsets.iter().any(|known| known.letter == letter) {
                offsets.push(LetterOffset { letter, offset });
            }
            offset += count;
        }
        Ok(Some(offsets))
    }

    fn total(&self, conn: &Connection) -> Result<u64> {
        let statement = if self.collapse.is_some() {
            format!(
                "SELECT COUNT(*) FROM (SELECT 1 FROM channels {} WHERE {} GROUP BY {VARIANT_PARTITION})",
                self.index_hint,
                self.where_sql()
            )
        } else {
            format!(
                "SELECT COUNT(*) FROM channels {} WHERE {}",
                self.index_hint,
                self.where_sql()
            )
        };
        let mut stmt = conn.prepare_cached(&statement)?;
        Ok(stmt.query_row(params_from_iter(self.values.iter()), |row| row.get(0))?)
    }
}

/// The request without the filters a facet list is offered for.
fn unfiltered(request: &BrowseRequest) -> BrowseRequest {
    BrowseRequest {
        group_id: None,
        filters: ItemFilters::default(),
        ..request.clone()
    }
}

fn listing(conn: &mut Connection, request: &BrowseRequest) -> Result<Listing> {
    if request.media_types.is_empty()
        || request
            .media_types
            .iter()
            .any(|media_type| !MEDIA_TYPES.contains(media_type))
    {
        bail!("Invalid media types {:?}", request.media_types);
    }
    let descending = matches!(
        request.sort,
        sort_type::ALPHABETICAL_DESC | sort_type::TITLE_DESC
    );
    let direction = if descending { "DESC" } else { "ASC" };
    let by_title = matches!(request.sort, sort_type::TITLE_ASC | sort_type::TITLE_DESC);
    let by_name = !by_title && request.sort != sort_type::PROVIDER;

    let mut listing = Listing {
        index_hint: "",
        conditions: Vec::new(),
        values: Vec::new(),
        order: if by_title {
            // Same title: by year, then id, so paging is stable.
            format!("sort_title {direction}, year {direction}, id {direction}")
        } else if by_name {
            format!("name {direction}, id {direction}")
        } else {
            "id ASC".to_string()
        },
        order_values: Vec::new(),
        covering: false,
        collapse: None,
        corrected_from: None,
        letters: if by_title {
            Some(("sort_title", descending))
        } else {
            by_name.then_some(("name", descending))
        },
    };
    let collapse = request.collapse_variants && request.view == view_type::ALL;
    // The index hints are needed because the statistics left by an import
    // (no favorites, nothing hidden) make the planner pick full scans.
    match request.view {
        view_type::ALL => {
            listing.conditions.push(LISTABLE.to_string());
            if request.group_id.is_some() {
                listing.index_hint = "INDEXED BY index_channel_group_id";
                if collapse {
                    // First visible form inside the category.
                    listing.collapse = Some(Collapse::FirstById);
                }
            } else {
                listing.covering = true;
                if collapse && request.filters.is_empty() {
                    // Whole media type: the precomputed representative, which
                    // the browse indexes cover.
                    listing.conditions.push("variant_rep = 1".to_string());
                } else if collapse {
                    // Filtered: the representative may have been filtered
                    // out, so fold what is left at query time.
                    listing.collapse = Some(Collapse::FirstById);
                }
                listing.index_hint = if !request.filters.prefixes.is_empty() && !by_name {
                    // Narrowed to prefixes: the index that leads with them
                    // (it has no `name`, so name order keeps its own index).
                    "INDEXED BY index_channels_browse_prefix"
                } else if by_title {
                    "INDEXED BY index_channels_browse_title"
                } else if by_name {
                    "INDEXED BY index_channels_browse_name"
                } else {
                    "INDEXED BY index_channels_browse_id"
                };
            }
        }
        view_type::FAVORITES => {
            listing.index_hint = "INDEXED BY index_channel_favorite";
            listing
                .conditions
                .push("favorite = 1 AND url IS NOT NULL AND hidden = 0".to_string());
        }
        view_type::HISTORY => {
            listing.index_hint = "INDEXED BY index_channels_last_watched";
            listing
                .conditions
                .push("last_watched IS NOT NULL AND url IS NOT NULL AND hidden = 0".to_string());
            listing.order = "last_watched DESC, id DESC".to_string();
            listing.letters = None;
        }
        other => bail!("Invalid view {other}"),
    }
    listing.conditions.push(format!(
        "media_type IN ({})",
        sql::generate_placeholders(request.media_types.len())
    ));
    listing.values.extend(int_values(&request.media_types));
    listing.conditions.push(format!(
        "source_id IN ({})",
        sql::generate_placeholders(request.source_ids.len())
    ));
    listing.values.extend(int_values(&request.source_ids));
    if let Some(group_id) = request.group_id {
        listing.conditions.push("group_id = ?".to_string());
        listing.values.push(Value::Integer(group_id));
    }
    let (filter_conditions, filter_values) = request.filters.conditions();
    listing.conditions.extend(filter_conditions);
    listing.values.extend(filter_values);

    let query = request.query.as_deref().unwrap_or_default().trim();
    if !query.is_empty() {
        let matcher = ChannelMatch::new(conn, query, false, false);
        if let (Some(used), Some(typed)) = (matcher.search_query(), SearchQuery::parse(query))
            && used.folded != typed.folded
        {
            listing.corrected_from = Some(query.to_string());
        }
        listing
            .conditions
            .push(format!("({})", matcher.where_sql()));
        listing.values.extend(matcher.where_values());
        // Text matches are not offered a letter jump: ranked ones are not in
        // name order, and the literal fallback is a degraded mode.
        listing.letters = None;
        if let Some(rank) = matcher.rank_order_sql() {
            // Relevance first; the requested sort only breaks ties.
            listing.order = if by_title {
                format!("{rank}, sort_title {direction}, id ASC")
            } else if by_name {
                format!("{rank}, name {direction}, id ASC")
            } else {
                format!("{rank}, id ASC")
            };
            listing.order_values = matcher.rank_order_values();
        }
        // The text match decides which rows to read, not a listing index.
        listing.covering = false;
        if request.view == view_type::ALL && request.group_id.is_none() {
            listing.index_hint = matcher.index_hint();
            listing.conditions.retain(|c| c != "variant_rep = 1");
        }
        if collapse {
            // The best-ranked form of each matching title stands for it.
            listing.collapse = Some(Collapse::FirstInOrder);
        }
    }
    Ok(listing)
}

/// One window of a listing (a media type, a category, favorites, history or
/// the matches of a text query) addressed by offset, with the size of the
/// whole listing so the UI can draw a real scrollbar.
///
/// With `query` and one media type this is the "show all" continuation of a
/// `search_grouped` group: same matcher, same ranking, same collapsing, so
/// offset N here is item N of that group, with no cap on the offset.
pub fn browse(request: BrowseRequest) -> Result<BrowsePage> {
    let limit = request
        .limit
        .unwrap_or(DEFAULT_PAGE_LIMIT)
        .clamp(1, MAX_LIMIT);
    if request.source_ids.is_empty() {
        return Ok(BrowsePage {
            total: request.include_total.then_some(0),
            offset: request.offset,
            corrected_from: None,
            items: Vec::new(),
            facets: None,
            letter_offsets: None,
        });
    }
    let mut conn = sql::get_conn()?;
    let listing = listing(&mut conn, &request)?;
    let items = listing.page(&conn, request.offset, limit)?;
    let total = match request.include_total {
        true => Some(listing.total(&conn)?),
        false => None,
    };
    let facets = match request.include_facets {
        true => {
            let base = match request.group_id.is_some() || !request.filters.is_empty() {
                true => self::listing(&mut conn, &unfiltered(&request))?,
                false => self::listing(&mut conn, &request)?,
            };
            Some(facets(
                &conn,
                base.index_hint,
                &base.where_sql(),
                &base.values,
            )?)
        }
        false => None,
    };
    let letter_offsets = match request.include_letter_offsets {
        true => listing.letter_offsets(&conn)?,
        false => None,
    };
    Ok(BrowsePage {
        total,
        offset: request.offset,
        corrected_from: listing.corrected_from,
        items,
        facets,
        letter_offsets,
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct Variants {
    pub channel_id: i64,
    /// Every visible form of the title, the requested row included, in
    /// provider order. Tell them apart with `variant_label` (or `prefix`,
    /// `quality`, `tags`).
    pub variants: Vec<Item>,
}

/// The quality / language / duplicate-stream forms of one title, for the
/// version picker. A row without variants is returned on its own.
pub fn get_variants(channel_id: i64) -> Result<Variants> {
    let conn = sql::get_conn()?;
    let mut variants = conn
        .prepare_cached(
            r#"
            SELECT v.*
            FROM channels c
            JOIN channels AS v INDEXED BY index_channels_variant
              ON v.variant_key = c.variant_key
             AND v.media_type IS c.media_type
             AND v.source_id IS c.source_id
            WHERE c.id = ?
            AND v.url IS NOT NULL
            AND v.hidden = 0
            ORDER BY v.id"#,
        )?
        .query_map([channel_id], Item::from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if variants.is_empty() {
        // No variant key (separator, event slot, episode), or the row itself
        // is the only one and hidden: fall back to the row as it is.
        variants = conn
            .prepare_cached("SELECT * FROM channels WHERE id = ?")?
            .query_map([channel_id], Item::from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
    }
    if variants.is_empty() {
        bail!("Channel {channel_id} not found");
    }
    Ok(Variants {
        channel_id,
        variants,
    })
}

#[derive(Debug, Clone, Deserialize)]
pub struct CategoriesRequest {
    pub source_ids: Vec<i64>,
    /// 0 live, 1 movie, 2 series.
    pub media_type: u8,
    /// Count titles instead of rows, like `browse` with the same flag.
    #[serde(default)]
    pub collapse_variants: bool,
}

/// A category of the sidebar.
#[derive(Debug, Clone, Serialize)]
pub struct Category {
    pub id: i64,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    pub source_id: i64,
    /// What `browse` reports as `total` for this category, this media type
    /// and the same `collapse_variants`.
    pub item_count: u64,
}

/// Every visible category of one media type, in provider order, with its
/// item count: one call for a whole sidebar. Categories of that media type
/// are listed even when empty; categories without a media type (custom
/// groups) only when they hold items of it.
pub fn list_categories(request: CategoriesRequest) -> Result<Vec<Category>> {
    if !MEDIA_TYPES.contains(&request.media_type) {
        bail!("Invalid media type {}", request.media_type);
    }
    if request.source_ids.is_empty() {
        return Ok(Vec::new());
    }
    let conn = sql::get_conn()?;
    let sources = sql::generate_placeholders(request.source_ids.len());
    // The same rows `browse` lists for a category, counted for all
    // categories in one pass over a covering index (no table rows read).
    let counted = format!(
        r#"
        FROM channels INDEXED BY index_channels_category
        WHERE {LISTABLE}
        AND media_type = ?
        AND source_id IN ({sources})
        AND group_id IS NOT NULL"#
    );
    let statement = if request.collapse_variants {
        // The index delivers each category's rows ordered by variant key, so
        // grouping needs no sort: one per key, plus every row without a key
        // (those are never folded). Same result as `browse`'s folding.
        format!(
            r#"
        SELECT group_id, SUM(titles) FROM (
            SELECT group_id,
                   CASE WHEN variant_key IS NULL THEN COUNT(*) ELSE 1 END AS titles
            {counted}
            GROUP BY group_id, media_type, source_id, variant_key
        )
        GROUP BY group_id"#
        )
    } else {
        format!("SELECT group_id, COUNT(*) {counted} GROUP BY group_id")
    };
    let mut params = vec![Value::Integer(request.media_type.into())];
    params.extend(int_values(&request.source_ids));
    let counts = conn
        .prepare_cached(&statement)?
        .query_map(params_from_iter(params), |row: &Row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, u64>(1)?))
        })?
        .collect::<rusqlite::Result<HashMap<_, _>>>()?;

    let statement = format!(
        r#"
        SELECT id, name, image, source_id, media_type
        FROM groups
        WHERE source_id IN ({sources})
        AND hidden = 0
        AND (media_type IS NULL OR media_type = ?)
        ORDER BY id"#
    );
    let mut params: Vec<Value> = int_values(&request.source_ids).collect();
    params.push(Value::Integer(request.media_type.into()));
    let mut categories = Vec::new();
    let mut stmt = conn.prepare_cached(&statement)?;
    let mut rows = stmt.query(params_from_iter(params))?;
    while let Some(row) = rows.next()? {
        let id: i64 = row.get("id")?;
        let typed = row.get::<_, Option<u8>>("media_type")?.is_some();
        let item_count = counts.get(&id).copied().unwrap_or(0);
        if !typed && item_count == 0 {
            continue;
        }
        categories.push(Category {
            id,
            name: row.get::<_, Option<String>>("name")?.unwrap_or_default(),
            image: row.get("image")?,
            source_id: row.get("source_id")?,
            item_count,
        });
    }
    Ok(categories)
}

/// A Home row whose channels carry the parsed name and variant fields of
/// [`Item`]; everything else is `history::HomeRow` unchanged.
#[derive(Debug, Clone, Serialize)]
pub struct HomeRowItems {
    pub kind: &'static str,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_type: Option<u8>,
    pub channels: Vec<Item>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub progress: Option<Vec<crate::history::ContinueProgress>>,
}

/// The Home rows exactly as `history::get_home_rows` builds them, with each
/// channel turned into an [`Item`] (clean title, prefix, year, quality, tags,
/// variant label and count). The row logic is not touched; the only extra
/// work is one primary-key lookup of `variant_count` for the shown channels.
pub fn get_home_rows() -> Result<Vec<HomeRowItems>> {
    let rows = crate::history::get_home_rows()?;
    let ids: Vec<i64> = rows
        .iter()
        .flat_map(|row| row.channels.iter().filter_map(|channel| channel.id))
        .collect();
    let mut counts: HashMap<i64, (u32, EventTimes)> = HashMap::new();
    if !ids.is_empty() {
        let conn = sql::get_conn()?;
        // Chunked: a statement takes a limited number of parameters.
        for chunk in ids.chunks(500) {
            let statement = format!(
                "SELECT id, variant_count, event_start, event_end_estimate FROM channels WHERE id IN ({})",
                sql::generate_placeholders(chunk.len())
            );
            let mut stmt = conn.prepare(&statement)?;
            let mut found = stmt.query(params_from_iter(chunk.iter()))?;
            while let Some(row) = found.next()? {
                counts.insert(
                    row.get(0)?,
                    (
                        row.get::<_, Option<u32>>(1)?.unwrap_or(1),
                        (row.get(2)?, row.get(3)?),
                    ),
                );
            }
        }
    }
    Ok(rows
        .into_iter()
        .map(|row| HomeRowItems {
            kind: row.kind,
            title: row.title,
            group_id: row.group_id,
            media_type: row.media_type,
            channels: row
                .channels
                .into_iter()
                .map(|channel| {
                    let (count, stored) = channel
                        .id
                        .and_then(|id| counts.get(&id).copied())
                        .unwrap_or((1, (None, None)));
                    Item::from_channel(channel, count, stored)
                })
                .collect(),
            progress: row.progress,
        })
        .collect())
}

fn default_event_states() -> Vec<EventStateFilter> {
    vec![EventStateFilter::Live, EventStateFilter::Upcoming]
}

/// Upcoming events are listed when they start within this many hours,
/// unless the request says otherwise.
const DEFAULT_UPCOMING_HOURS: u32 = 12;

#[derive(Debug, Clone, Deserialize)]
pub struct EventsRequest {
    pub source_ids: Vec<i64>,
    /// `live` and / or `upcoming` (default: both).
    #[serde(default = "default_event_states")]
    pub states: Vec<EventStateFilter>,
    /// How far ahead upcoming events are listed, in hours (default 12).
    #[serde(default)]
    pub upcoming_hours: Option<u32>,
    /// Only events of this slot family, as named in `families` (`NBA GAME`),
    /// any case.
    #[serde(default)]
    pub family: Option<String>,
    /// Only events in this category.
    #[serde(default)]
    pub group_id: Option<i64>,
    /// Only these country prefixes (`US`, `CA`), any case.
    #[serde(default)]
    pub prefixes: Vec<String>,
    #[serde(default)]
    pub offset: u64,
    /// Events to return (default 60, at most 200).
    #[serde(default)]
    pub limit: Option<u32>,
    /// One item per event, standing for all its feeds (default true).
    #[serde(default = "default_true")]
    pub collapse_variants: bool,
    /// Order events inside "live" and inside "upcoming" by what the user
    /// follows and watches (default true): followed team, followed family,
    /// learned from history, preferred country. See `Item.reason`.
    #[serde(default = "default_true")]
    pub personalise: bool,
    /// Also move up events carried on several feeds or by several services
    /// at once (default true). This is a PROXY for "big event" computed
    /// from the catalog, not popularity data; switch it off to compare.
    #[serde(default = "default_true")]
    pub big_events: bool,
    /// Only events from the preferred prefixes (no effect while none is
    /// preferred).
    #[serde(default)]
    pub only_preferred: bool,
}

/// A slot family with events in the listing, for chips like `NBA GAME · 6
/// live`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EventFamily {
    /// The slot label without its number, as the provider writes it:
    /// `NBA GAME`, `UFC`, `ESPN+`.
    pub name: String,
    pub live: u64,
    pub upcoming: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct EventsPage {
    /// Events (or, uncollapsed, feeds) in the whole listing.
    pub total: u64,
    pub offset: u64,
    pub items: Vec<Item>,
    /// Every slot family in the listing before the `family` filter. Counts
    /// follow `collapse_variants` (events or feeds). Order: with
    /// `personalise`, followed families first, then families carrying an
    /// event of a followed or watched team, then families learned from the
    /// history, then the rest; inside each group (and for everything when
    /// `personalise` is off or nothing is followed or learned) most live
    /// events first, then most upcoming, then by name.
    pub families: Vec<EventFamily>,
}

/// What is on now and what starts soon, across all event slots: live events
/// first, then upcoming events. Inside each, events the user follows or
/// watches come first (`personalise`), then "big" events by a catalog proxy
/// (`big_events`), then the rest: live by most recent start (most of it is
/// still to come), upcoming by soonest start. With both switches off, or
/// with no preferences, no history and no multi-feed events, the order is
/// purely by time. Empty slots, ended events and permanent channels are
/// never listed.
pub fn list_events(request: EventsRequest) -> Result<EventsPage> {
    struct Candidate {
        id: i64,
        key: Option<String>,
        start: i64,
        feed: i64,
        live: bool,
        family: String,
        /// Country prefix + slot family: who carries it.
        service: String,
        /// The fixture (or title) in a form equal across services.
        fixture: String,
        reason: Option<Reason>,
    }
    let limit = request
        .limit
        .unwrap_or(DEFAULT_PAGE_LIMIT)
        .clamp(1, MAX_LIMIT) as usize;
    let mut page = EventsPage {
        total: 0,
        offset: request.offset,
        items: Vec::new(),
        families: Vec::new(),
    };
    let want_live = request.states.contains(&EventStateFilter::Live);
    let want_upcoming = request.states.contains(&EventStateFilter::Upcoming);
    if request
        .states
        .iter()
        .any(|state| !matches!(state, EventStateFilter::Live | EventStateFilter::Upcoming))
    {
        bail!("list_events lists live and upcoming events only");
    }
    if request.source_ids.is_empty() || !(want_live || want_upcoming) {
        return Ok(page);
    }
    let now = sql::now_unix();
    let horizon = now + i64::from(request.upcoming_hours.unwrap_or(DEFAULT_UPCOMING_HOURS)) * 3600;
    let conn = sql::get_conn()?;

    // Every candidate feed, narrow columns only; the few hundred rows are
    // grouped, counted and paged here rather than in SQL because the slot
    // family is derived from the name.
    let prefix_filter = ItemFilters {
        prefixes: request.prefixes.clone(),
        ..ItemFilters::default()
    };
    let (mut conditions, mut values) = prefix_filter.conditions();
    conditions.push(LISTABLE.to_string());
    conditions.push("media_type = 0".to_string());
    conditions.push(format!(
        "source_id IN ({})",
        sql::generate_placeholders(request.source_ids.len())
    ));
    values.extend(int_values(&request.source_ids));
    conditions
        .push("event_start IS NOT NULL AND event_end_estimate > ? AND event_start < ?".to_string());
    values.extend([Value::Integer(now), Value::Integer(horizon)]);
    if let Some(group_id) = request.group_id {
        conditions.push("group_id = ?".to_string());
        values.push(Value::Integer(group_id));
    }
    let statement = format!(
        "SELECT id, name, variant_key, event_start, event_feed, prefix
         FROM channels INDEXED BY index_channels_event_start
         WHERE {}",
        conditions.join(" AND ")
    );
    let prefs = RankPrefs::current(&conn)?;
    let only_prefixes = (request.only_preferred && !prefs.preferred_prefixes().is_empty())
        .then(|| prefs.preferred_prefixes());
    let mut candidates: Vec<Candidate> = Vec::new();
    // Families carrying an event of a followed or watched team (any feed).
    let mut team_families: std::collections::HashSet<String> = std::collections::HashSet::new();
    {
        let mut stmt = conn.prepare_cached(&statement)?;
        let mut rows = stmt.query(params_from_iter(values))?;
        while let Some(row) = rows.next()? {
            let start: i64 = row.get(3)?;
            let live = start <= now;
            if (live && !want_live) || (!live && !want_upcoming) {
                continue;
            }
            let prefix: Option<String> = row.get(5)?;
            if only_prefixes.is_some_and(|only| !prefix.as_ref().is_some_and(|p| only.contains(p)))
            {
                continue;
            }
            let name: String = row.get::<_, Option<String>>(1)?.unwrap_or_default();
            let event = event_slot::parse(&name);
            let (slot, title) = event
                .as_ref()
                .map(|event| (event.slot.as_str(), event.title.as_str()))
                .unwrap_or_default();
            let family = event_slot::family_label(slot);
            let folded_title = search_text::fold(title);
            let mut teams: Vec<String> = event_slot::teams(title)
                .iter()
                .map(|team| search_text::fold(team))
                .collect();
            teams.sort();
            if request.personalise && !family.is_empty() && prefs.names_a_team(&folded_title) {
                team_families.insert(family.clone());
            }
            candidates.push(Candidate {
                id: row.get(0)?,
                key: row.get(2)?,
                start,
                feed: row.get(4)?,
                live,
                reason: match request.personalise {
                    true => prefs.reason(prefix.as_deref(), &family, &folded_title),
                    false => None,
                },
                service: format!("{}|{family}", prefix.unwrap_or_default()),
                fixture: if teams.len() >= 2 {
                    teams.join(" @ ")
                } else {
                    folded_title
                },
                family,
            });
        }
    }
    if request.big_events {
        // Proxy for a big event: several feeds of it, or the same fixture on
        // another service within half an hour.
        let mut feeds: HashMap<&str, usize> = HashMap::new();
        let mut carriers: HashMap<&str, Vec<(i64, &str)>> = HashMap::new();
        for candidate in &candidates {
            if let Some(key) = candidate.key.as_deref() {
                *feeds.entry(key).or_default() += 1;
            }
            if !candidate.fixture.is_empty() {
                carriers
                    .entry(candidate.fixture.as_str())
                    .or_default()
                    .push((candidate.start, candidate.service.as_str()));
            }
        }
        let big: Vec<bool> = candidates
            .iter()
            .map(|c| {
                c.key.as_deref().is_some_and(|key| feeds[key] > 1)
                    || carriers.get(c.fixture.as_str()).is_some_and(|others| {
                        others.iter().any(|(start, service)| {
                            *service != c.service && (start - c.start).abs() <= 1800
                        })
                    })
            })
            .collect();
        for (candidate, big) in candidates.iter_mut().zip(big) {
            if big && candidate.reason.is_none() {
                candidate.reason = Some(Reason {
                    kind: ReasonKind::BigEvent,
                    name: None,
                });
            }
        }
    }
    // The feeds of one event share its strongest reason, so they stay
    // together and the main feed still stands for the event.
    let mut strongest: HashMap<String, Reason> = HashMap::new();
    for candidate in &candidates {
        if let (Some(key), Some(reason)) = (&candidate.key, &candidate.reason)
            && strongest
                .get(key)
                .is_none_or(|best| reason.kind > best.kind)
        {
            strongest.insert(key.clone(), reason.clone());
        }
    }
    for candidate in &mut candidates {
        if let Some(reason) = candidate.key.as_ref().and_then(|key| strongest.get(key)) {
            candidate.reason = Some(reason.clone());
        }
    }
    // Live before upcoming; inside each, the stronger reason first; then
    // live by most recent start and upcoming by soonest start. Inside one
    // event the main feed leads, so it is the one kept when collapsing.
    candidates.sort_by_key(|c| {
        (
            !c.live,
            std::cmp::Reverse(c.reason.as_ref().map(|reason| reason.kind)),
            if c.live { -c.start } else { c.start },
            c.key.clone(),
            c.feed,
            c.id,
        )
    });
    if request.collapse_variants {
        let mut seen = std::collections::HashSet::new();
        candidates.retain(|c| match &c.key {
            Some(key) => seen.insert(key.clone()),
            None => true,
        });
    }
    let mut families: Vec<EventFamily> = Vec::new();
    for candidate in candidates.iter().filter(|c| !c.family.is_empty()) {
        let at = match families.iter().position(|f| f.name == candidate.family) {
            Some(at) => at,
            None => {
                families.push(EventFamily {
                    name: candidate.family.clone(),
                    live: 0,
                    upcoming: 0,
                });
                families.len() - 1
            }
        };
        if candidate.live {
            families[at].live += 1;
        } else {
            families[at].upcoming += 1;
        }
    }
    // Personal order of the chips: followed families, then families with
    // an event of a followed or watched team, then families learned from
    // the history, then the rest; inside each, most live events first, then
    // most upcoming, then by name. With `personalise` off, or with nothing
    // followed or learned, every family is "the rest": busiest first.
    let closeness = |family: &EventFamily| -> u8 {
        if !request.personalise {
            return 0;
        }
        match prefs.family_affinity(&family.name) {
            2 => 3,
            _ if team_families.contains(&family.name) => 2,
            affinity => affinity,
        }
    };
    families.sort_by_key(|family| {
        (
            std::cmp::Reverse(closeness(family)),
            std::cmp::Reverse(family.live),
            std::cmp::Reverse(family.upcoming),
            family.name.clone(),
        )
    });
    page.families = families;
    if let Some(family) = request.family.as_deref() {
        let wanted = search_text::fold(family);
        candidates.retain(|c| search_text::fold(&c.family) == wanted);
    }
    page.total = candidates.len() as u64;

    let ids: Vec<i64> = candidates
        .iter()
        .skip(usize::try_from(request.offset).unwrap_or(usize::MAX))
        .take(limit)
        .map(|c| c.id)
        .collect();
    if ids.is_empty() {
        return Ok(page);
    }
    let mut by_id: HashMap<i64, Item> = conn
        .prepare_cached(&format!(
            "SELECT * FROM channels WHERE id IN ({})",
            sql::generate_placeholders(ids.len())
        ))?
        .query_map(params_from_iter(ids.iter()), Item::from_row)?
        .map(|item| item.map(|item| (item.channel.id.unwrap_or_default(), item)))
        .collect::<rusqlite::Result<_>>()?;
    let reasons: HashMap<i64, &Reason> = candidates
        .iter()
        .filter_map(|c| Some((c.id, c.reason.as_ref()?)))
        .collect();
    page.items = ids
        .iter()
        .filter_map(|id| {
            let mut item = by_id.remove(id)?;
            if let Some(reason) = reasons.get(id) {
                item.reason = Some(reason.kind);
                item.reason_name = reason.name.clone();
            }
            Some(item)
        })
        .collect();
    Ok(page)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum IndexState {
    /// Searches are ranked and typo tolerant.
    Ready,
    /// Channels changed since the index was built. The next search rebuilds
    /// it first (about a second on a large catalog); if it cannot, searches
    /// fall back to a plain substring match and report `index_ready: false`.
    Stale,
    /// A rebuild is running (end of an import, or a search after a change).
    Rebuilding,
}

#[derive(Debug, Clone, Serialize)]
pub struct SearchIndexStatus {
    pub state: IndexState,
}

/// Cheap to call (one indexed read, never triggers a rebuild): lets the UI
/// say that search is being updated instead of looking stuck or degraded.
pub fn search_index_status() -> Result<SearchIndexStatus> {
    let state = if sql::search_index_rebuilding() {
        IndexState::Rebuilding
    } else if sql::search_index_is_dirty(&*sql::get_conn()?)? {
        IndexState::Stale
    } else {
        IndexState::Ready
    };
    Ok(SearchIndexStatus { state })
}

/// How well a folded category name matches the query; lower is better.
fn category_score(name: &str, query: &SearchQuery) -> Option<u8> {
    let q = query.folded.as_str();
    if name == q {
        return Some(0);
    }
    if name.starts_with(q) {
        return Some(1);
    }
    let padded = format!(" {name}");
    if padded.contains(&format!(" {q}")) {
        return Some(2);
    }
    if query
        .tokens
        .iter()
        .all(|token| padded.contains(&format!(" {token}")))
    {
        return Some(3);
    }
    if query
        .tokens
        .iter()
        .all(|token| token.chars().count() >= 3 && name.contains(token.as_str()))
    {
        return Some(4);
    }
    None
}

fn matching_categories(
    conn: &Connection,
    query: &SearchQuery,
    source_ids: &[i64],
    media_types: &[u8],
    limit: usize,
) -> Result<Vec<CategoryHit>> {
    let statement = format!(
        r#"
        SELECT id, name, image, source_id, media_type
        FROM groups
        WHERE source_id IN ({})
        AND hidden = 0
        AND (media_type IS NULL OR media_type IN ({}))"#,
        sql::generate_placeholders(source_ids.len()),
        sql::generate_placeholders(media_types.len()),
    );
    let mut params: Vec<Value> = int_values(source_ids).collect();
    params.extend(int_values(media_types));
    let mut scored: Vec<(u8, usize, CategoryHit)> = Vec::new();
    {
        let mut stmt = conn.prepare_cached(&statement)?;
        let mut rows = stmt.query(params_from_iter(params))?;
        while let Some(row) = rows.next()? {
            let name: Option<String> = row.get("name")?;
            let name = name.unwrap_or_default();
            let folded = search_text::fold(&name);
            if let Some(score) = category_score(&folded, query) {
                scored.push((
                    score,
                    folded.len(),
                    CategoryHit {
                        id: row.get("id")?,
                        name,
                        media_type: row.get("media_type")?,
                        image: row.get("image")?,
                        source_id: row.get("source_id")?,
                        item_count: 0,
                    },
                ));
            }
        }
    }
    scored.sort_by(|a, b| (a.0, a.1, &a.2.name, a.2.id).cmp(&(b.0, b.1, &b.2.name, b.2.id)));
    scored.truncate(limit);
    let mut categories: Vec<CategoryHit> = scored.into_iter().map(|(_, _, hit)| hit).collect();
    if categories.is_empty() {
        return Ok(categories);
    }
    let ids: Vec<i64> = categories.iter().map(|c| c.id).collect();
    let counts = category_counts(conn, &ids)?;
    for category in &mut categories {
        category.item_count = counts.get(&category.id).copied().unwrap_or(0);
    }
    Ok(categories)
}

/// Visible, playable channels per category.
fn category_counts(conn: &Connection, group_ids: &[i64]) -> Result<HashMap<i64, u64>> {
    // INDEXED BY: the statistics left by an import make the planner distrust
    // this index (see the note on index hints in sql::search).
    let statement = format!(
        r#"
        SELECT group_id, COUNT(*)
        FROM channels INDEXED BY index_channel_group_id
        WHERE group_id IN ({})
        AND url IS NOT NULL
        AND hidden = 0
        GROUP BY group_id"#,
        sql::generate_placeholders(group_ids.len()),
    );
    let mut stmt = conn.prepare_cached(&statement)?;
    let counts = stmt
        .query_map(params_from_iter(group_ids.iter()), |row: &Row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, u64>(1)?))
        })?
        .collect::<rusqlite::Result<HashMap<_, _>>>()?;
    Ok(counts)
}

#[cfg(test)]
mod test_browse {
    use super::*;
    use crate::sql::test_sql::{db_test, seed_catalog, seed_variants};
    use rusqlite::params;

    fn request(source_id: i64, query: &str) -> GroupedSearchRequest {
        GroupedSearchRequest {
            query: query.to_string(),
            source_ids: vec![source_id],
            scope: None,
            limit: None,
            collapse_variants: false,
            filters: ItemFilters::default(),
            include_facets: false,
        }
    }

    fn names(items: &[Item]) -> Vec<&str> {
        items.iter().map(|i| i.channel.name.as_str()).collect()
    }

    /// Puts the catalog's channels into three categories.
    fn seed_categories(source_id: i64) -> (i64, i64, i64) {
        let conn = sql::get_conn().unwrap();
        let mut ids = Vec::new();
        for (name, media_type) in [
            ("AM | USA | SPORTS", 0),
            ("VOD | EN - ACTION", 1),
            ("EU | UK | BBC iPLAYER", 0),
        ] {
            conn.execute(
                "INSERT INTO groups (name, source_id, media_type) VALUES (?, ?, ?)",
                params![name, source_id, media_type],
            )
            .unwrap();
            ids.push(conn.last_insert_rowid());
        }
        conn.execute(
            "UPDATE channels SET group_id = ? WHERE source_id = ? AND name LIKE '%ESPN%'",
            params![ids[0], source_id],
        )
        .unwrap();
        conn.execute(
            "UPDATE channels SET group_id = ? WHERE source_id = ? AND media_type = 1",
            params![ids[1], source_id],
        )
        .unwrap();
        conn.execute(
            "UPDATE channels SET group_id = ? WHERE source_id = ? AND name LIKE '%BBC%'",
            params![ids[2], source_id],
        )
        .unwrap();
        (ids[0], ids[1], ids[2])
    }

    #[test]
    fn grouped_search_returns_ranked_groups_totals_and_top() {
        let _guard = db_test();
        let source_id = seed_catalog("grouped");
        let result = search_grouped(GroupedSearchRequest {
            limit: Some(3),
            ..request(source_id, "espn")
        })
        .unwrap();
        assert_eq!(result.query, "espn");
        assert_eq!(result.corrected_from, None);
        assert_eq!(result.mode, MatchMode::Words);
        assert!(result.index_ready);
        assert_eq!(
            result
                .groups
                .iter()
                .map(|g| g.media_type)
                .collect::<Vec<_>>(),
            vec![0, 1, 2]
        );
        let live = &result.groups[0];
        assert_eq!(live.total, 9);
        assert_eq!(
            names(&live.items),
            vec!["US - ESPN HD ◉", "VIP - ESPN 4K", "US - ESPN 2 HD ◉"]
        );
        assert_eq!(result.groups[1].total, 0);
        assert!(result.groups[1].items.is_empty());
        let top = result.top.unwrap();
        assert_eq!(top.channel.name, "US - ESPN HD ◉");
        assert_eq!(top.parts.title, "ESPN");
        assert_eq!(top.parts.prefix.as_deref(), Some("US"));
        assert_eq!(top.parts.quality, vec!["HD"]);
    }

    #[test]
    fn grouped_search_spans_media_types_and_respects_scope() {
        let _guard = db_test();
        let source_id = seed_catalog("grouped-types");
        // "es": a movie called "Es" (exact) and live channels starting with it.
        let result = search_grouped(request(source_id, "es")).unwrap();
        assert_eq!(result.mode, MatchMode::Prefix);
        assert_eq!(result.top.as_ref().unwrap().channel.name, "DE - Es - 2017");
        assert_eq!(result.groups[1].total, 1);
        // Core names starting with "es"; "NCAAF 01 : ESPN" is not one.
        assert_eq!(result.groups[0].total, 8);
        // The separator row is last in its group.
        assert_eq!(
            result.groups[0].items.last().unwrap().channel.name,
            "##### ESPN PLUS #####"
        );

        let movies = search_grouped(GroupedSearchRequest {
            scope: Some(1),
            ..request(source_id, "john wick")
        })
        .unwrap();
        assert_eq!(movies.groups.len(), 1);
        assert_eq!(movies.groups[0].media_type, 1);
        assert_eq!(movies.groups[0].total, 3);
        let top = movies.top.unwrap();
        assert_eq!(top.channel.name, "EAR - John Wick - 2014 [4K]");
        assert_eq!(top.parts.title, "John Wick");
        assert_eq!(top.parts.year, Some(2014));

        let live_only = search_grouped(GroupedSearchRequest {
            scope: Some(0),
            ..request(source_id, "john wick")
        })
        .unwrap();
        assert_eq!(live_only.groups[0].total, 0);
        assert!(live_only.top.is_none());
        assert!(
            search_grouped(GroupedSearchRequest {
                scope: Some(7),
                ..request(source_id, "x")
            })
            .is_err()
        );
    }

    #[test]
    fn grouped_search_reports_typo_correction() {
        let _guard = db_test();
        let source_id = seed_catalog("grouped-typo");
        let result = search_grouped(request(source_id, "  Jonh Wick ")).unwrap();
        assert_eq!(result.query, "john wick");
        assert_eq!(result.corrected_from.as_deref(), Some("Jonh Wick"));
        assert_eq!(result.groups[1].total, 3);
        // Spelling variants are not corrections.
        let result = search_grouped(request(source_id, "ESPN2")).unwrap();
        assert_eq!(result.query, "ESPN2");
        assert_eq!(result.corrected_from, None);
        assert_eq!(result.groups[0].total, 2);
    }

    #[test]
    fn grouped_search_handles_empty_and_literal_queries() {
        let _guard = db_test();
        let source_id = seed_catalog("grouped-edge");
        let empty = search_grouped(request(source_id, "   ")).unwrap();
        assert_eq!(empty.mode, MatchMode::Empty);
        assert!(empty.top.is_none());
        assert_eq!(empty.groups.len(), 3);
        assert!(empty.groups.iter().all(|g| g.total == 0));

        let literal = search_grouped(request(source_id, "%")).unwrap();
        assert_eq!(literal.mode, MatchMode::Literal);
        assert_eq!(names(&literal.groups[0].items), vec!["ES - 100% NEWS"]);
        assert!(literal.categories.is_empty());

        let none = search_grouped(request(source_id, "zzqxw")).unwrap();
        assert!(none.top.is_none());
        assert!(
            none.groups
                .iter()
                .all(|g| g.total == 0 && g.items.is_empty())
        );

        let no_sources = search_grouped(GroupedSearchRequest {
            source_ids: vec![],
            ..request(source_id, "espn")
        })
        .unwrap();
        assert!(no_sources.top.is_none());
    }

    #[test]
    fn grouped_search_excludes_hidden_rows_and_episodes() {
        let _guard = db_test();
        let source_id = seed_catalog("grouped-hidden");
        let conn = sql::get_conn().unwrap();
        conn.execute(
            "UPDATE channels SET hidden = 1 WHERE source_id = ? AND name = 'US - ESPN HD ◉'",
            params![source_id],
        )
        .unwrap();
        conn.execute(
            "UPDATE channels SET series_id = 5 WHERE source_id = ? AND name = 'EAR - John Wick - 2014 [4K]'",
            params![source_id],
        )
        .unwrap();
        drop(conn);
        let result = search_grouped(request(source_id, "espn")).unwrap();
        assert_eq!(result.groups[0].total, 8);
        assert_eq!(result.top.unwrap().channel.name, "VIP - ESPN 4K");
        let result = search_grouped(request(source_id, "john wick")).unwrap();
        assert_eq!(result.groups[1].total, 2);
    }

    #[test]
    fn grouped_search_finds_categories_with_counts() {
        let _guard = db_test();
        let source_id = seed_catalog("grouped-categories");
        let (sports, action, bbc) = seed_categories(source_id);
        let result = search_grouped(request(source_id, "sports")).unwrap();
        assert_eq!(result.categories.len(), 1);
        let hit = &result.categories[0];
        assert_eq!((hit.id, hit.name.as_str()), (sports, "AM | USA | SPORTS"));
        assert_eq!(hit.media_type, Some(0));
        assert_eq!(hit.source_id, source_id);
        assert_eq!(hit.item_count, 9);

        // Word prefix, any order, accents and case ignored.
        let result = search_grouped(request(source_id, "action en")).unwrap();
        assert_eq!(result.categories[0].id, action);
        assert_eq!(result.categories[0].item_count, 5);
        let result = search_grouped(request(source_id, "IPLAY")).unwrap();
        assert_eq!(result.categories[0].id, bbc);
        assert_eq!(result.categories[0].item_count, 2);

        // Scope filters categories by their media type.
        let result = search_grouped(GroupedSearchRequest {
            scope: Some(0),
            ..request(source_id, "action")
        })
        .unwrap();
        assert!(result.categories.is_empty());

        // Hidden categories are not offered.
        sql::get_conn()
            .unwrap()
            .execute("UPDATE groups SET hidden = 1 WHERE id = ?", params![bbc])
            .unwrap();
        let result = search_grouped(request(source_id, "iplayer")).unwrap();
        assert!(result.categories.is_empty());
    }

    #[test]
    fn grouped_search_result_serializes_flat_items() {
        let _guard = db_test();
        let source_id = seed_catalog("grouped-json");
        let result = search_grouped(GroupedSearchRequest {
            limit: Some(1),
            ..request(source_id, "john wick")
        })
        .unwrap();
        let json = serde_json::to_value(&result).unwrap();
        assert_eq!(json["mode"], "words");
        assert_eq!(json["groups"][1]["media_type"], 1);
        assert_eq!(json["groups"][1]["total"], 3);
        let item = &json["groups"][1]["items"][0];
        assert_eq!(item["name"], "EAR - John Wick - 2014 [4K]");
        assert_eq!(item["title"], "John Wick");
        assert_eq!(item["year"], 2014);
        assert_eq!(item["prefix"], "EAR");
        assert_eq!(item["quality"][0], "4K");
        assert!(item["id"].is_i64());
        assert!(json.get("corrected_from").is_none());
        let parsed: GroupedSearchRequest =
            serde_json::from_str(r#"{"query":"x","source_ids":[1]}"#).unwrap();
        assert_eq!((parsed.scope, parsed.limit), (None, None));
    }

    fn median_ms(mut run: impl FnMut()) -> f64 {
        let mut timings: Vec<f64> = (0..9)
            .map(|_| {
                let started = std::time::Instant::now();
                run();
                started.elapsed().as_secs_f64() * 1000.0
            })
            .collect();
        timings.sort_by(|a, b| a.total_cmp(b));
        timings[4]
    }

    fn real_copy_sources() -> Option<Vec<i64>> {
        if std::env::var("OPEN_TV_TEST_DB").is_err() {
            println!("OPEN_TV_TEST_DB not set, nothing to verify");
            return None;
        }
        sql::create_or_initialize_db().unwrap();
        let conn = sql::get_conn().unwrap();
        let ids = conn
            .prepare("SELECT id FROM sources")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        Some(ids)
    }

    /// Manual timing against a COPY of a real database:
    /// `OPEN_TV_TEST_DB=/path/to/COPY.sqlite cargo test verify_grouped_real_copy -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn verify_grouped_real_copy() {
        let Some(source_ids) = real_copy_sources() else {
            return;
        };
        for query in [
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
            "news",
            "action",
            "esnp",
            "jonh wick",
            "netflx",
            "zzqx",
        ] {
            let request = GroupedSearchRequest {
                query: query.to_string(),
                source_ids: source_ids.clone(),
                scope: None,
                limit: None,
                collapse_variants: false,
                filters: ItemFilters::default(),
                include_facets: false,
            };
            let collapsed_request = GroupedSearchRequest {
                collapse_variants: true,
                ..request.clone()
            };
            let mut collapsed = None;
            let collapsed_ms =
                median_ms(|| collapsed = Some(search_grouped(collapsed_request.clone()).unwrap()));
            let collapsed_totals: Vec<u64> =
                collapsed.unwrap().groups.iter().map(|g| g.total).collect();
            let mut result = None;
            let ms = median_ms(|| result = Some(search_grouped(request.clone()).unwrap()));
            let result = result.unwrap();
            let totals: Vec<u64> = result.groups.iter().map(|g| g.total).collect();
            let bytes = serde_json::to_string(&result).unwrap().len();
            println!(
                "{query:?}: {ms:.2} ms, totals {totals:?}; collapsed {collapsed_ms:.2} ms, totals {collapsed_totals:?}; categories {}, top {:?}, used {:?}, corrected_from {:?}, {bytes} bytes json",
                result.categories.len(),
                result.top.as_ref().map(|t| t.channel.name.as_str()),
                result.query,
                result.corrected_from,
            );
        }
    }

    fn browse_request(source_id: i64, media_types: &[u8]) -> BrowseRequest {
        BrowseRequest {
            source_ids: vec![source_id],
            media_types: media_types.to_vec(),
            view: view_type::ALL,
            group_id: None,
            query: None,
            sort: sort_type::PROVIDER,
            offset: 0,
            limit: None,
            include_total: true,
            collapse_variants: false,
            filters: ItemFilters::default(),
            include_facets: false,
            include_letter_offsets: false,
        }
    }

    #[test]
    fn browse_lists_a_media_type_with_total_and_offsets() {
        let _guard = db_test();
        let source_id = seed_catalog("browse-list");
        let live = browse(browse_request(source_id, &[0])).unwrap();
        assert_eq!(live.total, Some(18));
        assert_eq!(live.items.len(), 18);
        assert_eq!(live.offset, 0);
        assert_eq!(live.items[0].channel.name, "##### ESPN PLUS #####");
        assert_eq!(live.items[17].channel.name, "ES - 100% NEWS");

        // A window in the middle, in provider order.
        let window = browse(BrowseRequest {
            offset: 5,
            limit: Some(3),
            include_total: false,
            ..browse_request(source_id, &[0])
        })
        .unwrap();
        assert_eq!(window.total, None);
        assert_eq!(window.offset, 5);
        assert_eq!(names(&window.items), names(&live.items[5..8]),);
        // Past the end.
        let past = browse(BrowseRequest {
            offset: 500,
            ..browse_request(source_id, &[0])
        })
        .unwrap();
        assert_eq!((past.total, past.items.len()), (Some(18), 0));

        // By name, both directions; pages line up with the full list.
        let az = browse(BrowseRequest {
            sort: sort_type::ALPHABETICAL_ASC,
            ..browse_request(source_id, &[1])
        })
        .unwrap();
        assert_eq!(az.total, Some(5));
        let mut expected: Vec<String> = az.items.iter().map(|i| i.channel.name.clone()).collect();
        expected.sort();
        assert_eq!(names(&az.items), expected);
        let za = browse(BrowseRequest {
            sort: sort_type::ALPHABETICAL_DESC,
            offset: 1,
            limit: Some(2),
            ..browse_request(source_id, &[1])
        })
        .unwrap();
        expected.reverse();
        assert_eq!(names(&za.items), expected[1..3]);

        // Several media types at once.
        let all = browse(browse_request(source_id, &[0, 1, 2])).unwrap();
        assert_eq!(all.total, Some(23));
        let ids: Vec<i64> = all.items.iter().map(|i| i.channel.id.unwrap()).collect();
        assert!(ids.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn browse_leaves_out_hidden_rows_and_episodes() {
        let _guard = db_test();
        let source_id = seed_catalog("browse-hidden");
        let conn = sql::get_conn().unwrap();
        conn.execute(
            "UPDATE channels SET hidden = 1 WHERE source_id = ? AND name = 'DE - Es - 2017'",
            params![source_id],
        )
        .unwrap();
        conn.execute(
            "UPDATE channels SET series_id = 5 WHERE source_id = ? AND name = 'EAR - John Wick - 2014 [4K]'",
            params![source_id],
        )
        .unwrap();
        drop(conn);
        let movies = browse(browse_request(source_id, &[1])).unwrap();
        assert_eq!(movies.total, Some(3));
        assert_eq!(movies.items.len(), 3);
        assert!(!names(&movies.items).contains(&"DE - Es - 2017"));
    }

    #[test]
    fn browse_lists_a_category() {
        let _guard = db_test();
        let source_id = seed_catalog("browse-category");
        let (sports, action, _) = seed_categories(source_id);
        let page = browse(BrowseRequest {
            group_id: Some(sports),
            sort: sort_type::ALPHABETICAL_ASC,
            limit: Some(4),
            ..browse_request(source_id, &[0, 1, 2])
        })
        .unwrap();
        assert_eq!(page.total, Some(9));
        assert_eq!(
            names(&page.items),
            vec![
                "##### ESPN PLUS #####",
                "SAF - ESPN2 HD",
                "US - ESPN 2 HD ◉",
                "US - ESPN HD ◉"
            ]
        );
        let page = browse(BrowseRequest {
            group_id: Some(action),
            offset: 3,
            ..browse_request(source_id, &[1])
        })
        .unwrap();
        assert_eq!((page.total, page.items.len()), (Some(5), 2));
        // Wrong media type for the category: nothing.
        let page = browse(BrowseRequest {
            group_id: Some(action),
            ..browse_request(source_id, &[0])
        })
        .unwrap();
        assert_eq!((page.total, page.items.len()), (Some(0), 0));
    }

    #[test]
    fn browse_lists_favorites_and_history() {
        let _guard = db_test();
        let source_id = seed_catalog("browse-views");
        let conn = sql::get_conn().unwrap();
        conn.execute(
            "UPDATE channels SET favorite = 1 WHERE source_id = ? AND name IN ('UK - BBC TWO FHD', 'US - ESPN HD ◉', 'DE - Es - 2017')",
            params![source_id],
        )
        .unwrap();
        conn.execute(
            "UPDATE channels SET last_watched = 100 WHERE source_id = ? AND name = 'US - NETFLIX 4K'",
            params![source_id],
        )
        .unwrap();
        conn.execute(
            "UPDATE channels SET last_watched = 200, series_id = 9 WHERE source_id = ? AND name = 'EAR - John Wick - 2014 [4K]'",
            params![source_id],
        )
        .unwrap();
        drop(conn);
        let favorites = browse(BrowseRequest {
            view: view_type::FAVORITES,
            sort: sort_type::ALPHABETICAL_ASC,
            ..browse_request(source_id, &[0, 1, 2])
        })
        .unwrap();
        assert_eq!(favorites.total, Some(3));
        assert_eq!(
            names(&favorites.items),
            vec!["DE - Es - 2017", "UK - BBC TWO FHD", "US - ESPN HD ◉"]
        );
        let live_favorites = browse(BrowseRequest {
            view: view_type::FAVORITES,
            ..browse_request(source_id, &[0])
        })
        .unwrap();
        assert_eq!(live_favorites.total, Some(2));

        // History: most recent first, and watched episodes are included.
        let history = browse(BrowseRequest {
            view: view_type::HISTORY,
            ..browse_request(source_id, &[0, 1, 2])
        })
        .unwrap();
        assert_eq!(history.total, Some(2));
        assert_eq!(
            names(&history.items),
            vec!["EAR - John Wick - 2014 [4K]", "US - NETFLIX 4K"]
        );
    }

    #[test]
    fn browse_with_a_query_pages_ranked_matches() {
        let _guard = db_test();
        let source_id = seed_catalog("browse-query");
        let request = BrowseRequest {
            query: Some("espn".to_string()),
            ..browse_request(source_id, &[0])
        };
        let all = browse(request.clone()).unwrap();
        assert_eq!(all.total, Some(9));
        assert_eq!(all.items[0].channel.name, "US - ESPN HD ◉");
        assert_eq!(all.items[8].channel.name, "##### ESPN PLUS #####");
        let window = browse(BrowseRequest {
            offset: 2,
            limit: Some(3),
            ..request.clone()
        })
        .unwrap();
        assert_eq!(names(&window.items), names(&all.items[2..5]));
        // Same order as the grouped search shows for that media type.
        let grouped = search_grouped(GroupedSearchRequest {
            scope: Some(0),
            limit: Some(9),
            ..self::request(source_id, "espn")
        })
        .unwrap();
        assert_eq!(names(&grouped.groups[0].items), names(&all.items));
        // Typos and favorites combine with the query.
        let typo = browse(BrowseRequest {
            query: Some("jonh wick".to_string()),
            ..browse_request(source_id, &[1])
        })
        .unwrap();
        assert_eq!(typo.total, Some(3));
        sql::get_conn()
            .unwrap()
            .execute(
                "UPDATE channels SET favorite = 1 WHERE source_id = ? AND name = 'SAF - ESPN2 HD'",
                params![source_id],
            )
            .unwrap();
        let favorite = browse(BrowseRequest {
            view: view_type::FAVORITES,
            ..request
        })
        .unwrap();
        assert_eq!(names(&favorite.items), vec!["SAF - ESPN2 HD"]);
    }

    #[test]
    fn browse_validates_its_input() {
        let _guard = db_test();
        let source_id = seed_catalog("browse-input");
        assert!(browse(browse_request(source_id, &[])).is_err());
        assert!(browse(browse_request(source_id, &[4])).is_err());
        assert!(
            browse(BrowseRequest {
                view: 9,
                ..browse_request(source_id, &[0])
            })
            .is_err()
        );
        let none = browse(BrowseRequest {
            source_ids: vec![],
            ..browse_request(source_id, &[0])
        })
        .unwrap();
        assert_eq!((none.total, none.items.len()), (Some(0), 0));
        // Only the required fields.
        let parsed: BrowseRequest =
            serde_json::from_str(r#"{"source_ids":[1],"media_types":[1]}"#).unwrap();
        assert_eq!(
            (
                parsed.view,
                parsed.sort,
                parsed.offset,
                parsed.limit,
                parsed.include_total
            ),
            (0, sort_type::PROVIDER, 0, None, true)
        );
        let json = serde_json::to_value(browse(browse_request(source_id, &[2])).unwrap()).unwrap();
        assert_eq!(json["total"], 0);
        assert_eq!(json["offset"], 0);
        assert!(json["items"].as_array().unwrap().is_empty());
    }

    /// Manual timing against a COPY of a real database:
    /// `OPEN_TV_TEST_DB=/path/to/COPY.sqlite cargo test verify_browse_real_copy -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn verify_browse_real_copy() {
        let Some(source_ids) = real_copy_sources() else {
            return;
        };
        let base = |media_types: &[u8]| BrowseRequest {
            source_ids: source_ids.clone(),
            ..browse_request(0, media_types)
        };
        let group_id: Option<i64> = sql::get_conn()
            .unwrap()
            .query_row(
                "SELECT group_id FROM channels WHERE group_id IS NOT NULL GROUP BY 1 ORDER BY COUNT(*) DESC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let by_name = |r: BrowseRequest| BrowseRequest {
            sort: sort_type::ALPHABETICAL_ASC,
            ..r
        };
        let at = |r: BrowseRequest, offset: u64| BrowseRequest { offset, ..r };
        let no_total = |r: BrowseRequest| BrowseRequest {
            include_total: false,
            ..r
        };
        let collapsed = |r: BrowseRequest| BrowseRequest {
            collapse_variants: true,
            ..r
        };
        let cases: Vec<(&str, BrowseRequest)> = vec![
            ("live, provider, first page + total", base(&[0])),
            ("movies, provider, first page + total", base(&[1])),
            (
                "movies, provider, offset 160000",
                no_total(at(base(&[1]), 160_000)),
            ),
            ("movies, by name, first page + total", by_name(base(&[1]))),
            (
                "movies, by name, offset 80000",
                no_total(at(by_name(base(&[1])), 80_000)),
            ),
            (
                "movies, by name, offset 160000",
                no_total(at(by_name(base(&[1])), 160_000)),
            ),
            (
                "movies, Z-A, offset 160000",
                no_total(at(
                    BrowseRequest {
                        sort: sort_type::ALPHABETICAL_DESC,
                        ..base(&[1])
                    },
                    160_000,
                )),
            ),
            (
                "series, by name, offset 50000 + total",
                at(by_name(base(&[2])), 50_000),
            ),
            (
                "all types, provider, offset 240000",
                no_total(at(base(&[0, 1, 2]), 240_000)),
            ),
            (
                "all types, by name, offset 240000",
                no_total(at(by_name(base(&[0, 1, 2])), 240_000)),
            ),
            ("all types, total only page 1", base(&[0, 1, 2])),
            (
                "largest category, by name + total",
                by_name(BrowseRequest {
                    group_id,
                    ..base(&[0, 1, 2])
                }),
            ),
            (
                "largest category, by name, offset 7000",
                no_total(at(
                    by_name(BrowseRequest {
                        group_id,
                        ..base(&[0, 1, 2])
                    }),
                    7_000,
                )),
            ),
            (
                "favorites + total",
                BrowseRequest {
                    view: view_type::FAVORITES,
                    ..base(&[0, 1, 2])
                },
            ),
            (
                "history + total",
                BrowseRequest {
                    view: view_type::HISTORY,
                    ..base(&[0, 1, 2])
                },
            ),
            (
                "movies matching 'the' + total",
                BrowseRequest {
                    query: Some("the".to_string()),
                    ..base(&[1])
                },
            ),
            (
                "movies matching 'the', offset 5000",
                no_total(at(
                    BrowseRequest {
                        query: Some("the".to_string()),
                        ..base(&[1])
                    },
                    5_000,
                )),
            ),
            (
                "collapsed movies, by name, first page + total",
                collapsed(by_name(base(&[1]))),
            ),
            (
                "collapsed movies, by name, offset 99000",
                no_total(at(collapsed(by_name(base(&[1]))), 99_000)),
            ),
            (
                "collapsed movies, provider, offset 99000",
                no_total(at(collapsed(base(&[1])), 99_000)),
            ),
            (
                "collapsed live, provider, first page + total",
                collapsed(base(&[0])),
            ),
            (
                "collapsed series, by name, offset 25000 + total",
                at(collapsed(by_name(base(&[2]))), 25_000),
            ),
            (
                "collapsed largest category, by name + total",
                collapsed(by_name(BrowseRequest {
                    group_id,
                    ..base(&[0, 1, 2])
                })),
            ),
            (
                "collapsed largest category, by name, offset 5000",
                no_total(at(
                    collapsed(by_name(BrowseRequest {
                        group_id,
                        ..base(&[0, 1, 2])
                    })),
                    5_000,
                )),
            ),
            (
                "collapsed movies matching 'the' + total",
                collapsed(BrowseRequest {
                    query: Some("the".to_string()),
                    ..base(&[1])
                }),
            ),
            (
                "collapsed movies matching 'john wick' + total",
                collapsed(BrowseRequest {
                    query: Some("john wick".to_string()),
                    ..base(&[1])
                }),
            ),
            (
                "live matching 'sport' + total",
                BrowseRequest {
                    query: Some("sport".to_string()),
                    ..base(&[0])
                },
            ),
        ];
        for (label, request) in cases {
            let mut page = None;
            let ms = median_ms(|| page = Some(browse(request.clone()).unwrap()));
            let page = page.unwrap();
            println!(
                "{label}: {ms:.2} ms, total {:?}, {} items, first {:?}",
                page.total,
                page.items.len(),
                page.items.first().map(|i| i.channel.name.as_str()),
            );
        }
        // Variants of the titles with the most forms.
        let conn = sql::get_conn().unwrap();
        let busiest: Vec<i64> = conn
            .prepare(
                "SELECT id FROM channels WHERE variant_rep = 1 AND variant_key IS NOT NULL ORDER BY variant_count DESC LIMIT 3",
            )
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        drop(conn);
        for id in busiest {
            let mut variants = None;
            let ms = median_ms(|| variants = Some(get_variants(id).unwrap()));
            let variants = variants.unwrap();
            println!(
                "get_variants: {ms:.3} ms, {} forms, labels {:?}",
                variants.variants.len(),
                variants
                    .variants
                    .iter()
                    .take(8)
                    .map(|v| format!("{} [{}]", v.parts.title, v.variant_label))
                    .collect::<Vec<_>>(),
            );
        }
    }

    fn id_of(source_id: i64, name: &str) -> i64 {
        sql::get_conn()
            .unwrap()
            .query_row(
                "SELECT id FROM channels WHERE source_id = ? AND name = ?",
                params![source_id, name],
                |r| r.get(0),
            )
            .unwrap()
    }

    fn names_and_counts(items: &[Item]) -> Vec<(&str, u32)> {
        items
            .iter()
            .map(|i| (i.channel.name.as_str(), i.variant_count))
            .collect()
    }

    #[test]
    fn get_variants_returns_the_forms_of_a_title() {
        let _guard = db_test();
        let source_id = seed_variants("variants-get");
        let espn = get_variants(id_of(source_id, "US - ESPN FHD")).unwrap();
        assert_eq!(espn.channel_id, id_of(source_id, "US - ESPN FHD"));
        assert_eq!(
            names(&espn.variants),
            vec!["US - ESPN HD", "US - ESPN FHD", "US - ESPN 4K"]
        );
        assert_eq!(
            espn.variants
                .iter()
                .map(|v| v.variant_label.as_str())
                .collect::<Vec<_>>(),
            vec!["US · HD", "US · FHD", "US · 4K"]
        );
        assert!(espn.variants.iter().all(|v| v.variant_count == 3));
        assert!(espn.variants.iter().all(|v| v.parts.title == "ESPN"));

        // Another country is another channel; another year another film.
        let lat = get_variants(id_of(source_id, "LAT - ESPN HD")).unwrap();
        assert_eq!(names(&lat.variants), vec!["LAT - ESPN HD"]);
        let joker = get_variants(id_of(source_id, "FR - Joker - 2019 [4K]")).unwrap();
        assert_eq!(
            names_and_counts(&joker.variants),
            vec![("EN - Joker - 2019", 2), ("FR - Joker - 2019 [4K]", 2)]
        );
        assert_eq!(joker.variants[1].variant_label, "FR · 4K");
        assert_eq!(joker.variants[1].parts.year, Some(2019));
        let old = get_variants(id_of(source_id, "EN - Joker - 1989")).unwrap();
        assert_eq!(old.variants.len(), 1);

        // Rows without a variant key come back on their own.
        let separator = get_variants(id_of(source_id, "##### ESPN #####")).unwrap();
        assert_eq!(
            names_and_counts(&separator.variants),
            vec![("##### ESPN #####", 1)]
        );
        assert!(get_variants(-5).is_err());

        // Hidden forms are not offered.
        sql::hide_channel(id_of(source_id, "US - ESPN 4K"), true).unwrap();
        let espn = get_variants(id_of(source_id, "US - ESPN HD")).unwrap();
        assert_eq!(
            names_and_counts(&espn.variants),
            vec![("US - ESPN HD", 2), ("US - ESPN FHD", 2)]
        );
    }

    #[test]
    fn browse_collapses_variants_of_a_media_type() {
        let _guard = db_test();
        let source_id = seed_variants("variants-browse");
        let collapsed = |media_type: u8, sort: u8| {
            browse(BrowseRequest {
                collapse_variants: true,
                sort,
                ..browse_request(source_id, &[media_type])
            })
            .unwrap()
        };
        let live = collapsed(0, sort_type::PROVIDER);
        assert_eq!(live.total, Some(3));
        assert_eq!(
            names_and_counts(&live.items),
            vec![
                ("US - ESPN HD", 3),
                ("LAT - ESPN HD", 1),
                ("##### ESPN #####", 1)
            ]
        );
        let movies = collapsed(1, sort_type::ALPHABETICAL_ASC);
        assert_eq!(movies.total, Some(3));
        assert_eq!(
            names_and_counts(&movies.items),
            vec![
                ("EN - Joker - 1989", 1),
                ("EN - Joker - 2019", 2),
                ("EN - Solo Film - 2001", 1)
            ]
        );
        // Uncollapsed rows still say how many forms they have.
        let all = browse(browse_request(source_id, &[1])).unwrap();
        assert_eq!(all.total, Some(4));
        assert_eq!(all.items[1].variant_count, 2);

        // Hiding the representative promotes the next form.
        sql::hide_channel(id_of(source_id, "US - ESPN HD"), true).unwrap();
        let live = collapsed(0, sort_type::PROVIDER);
        assert_eq!(live.total, Some(3));
        assert_eq!(live.items[0].channel.name, "US - ESPN FHD");
        assert_eq!(live.items[0].variant_count, 2);

        // Favorites and history always list exact rows.
        sql::get_conn()
            .unwrap()
            .execute(
                "UPDATE channels SET favorite = 1 WHERE source_id = ? AND name LIKE '%Joker - 2019%'",
                params![source_id],
            )
            .unwrap();
        let favorites = browse(BrowseRequest {
            view: view_type::FAVORITES,
            collapse_variants: true,
            ..browse_request(source_id, &[1])
        })
        .unwrap();
        assert_eq!(favorites.total, Some(2));
    }

    #[test]
    fn browse_collapses_variants_inside_a_category() {
        let _guard = db_test();
        let source_id = seed_variants("variants-category");
        let conn = sql::get_conn().unwrap();
        let category = |name: &str, pattern: &str| -> i64 {
            conn.execute(
                "INSERT INTO groups (name, source_id, media_type) VALUES (?, ?, 1)",
                params![name, source_id],
            )
            .unwrap();
            let id = conn.last_insert_rowid();
            conn.execute(
                "UPDATE channels SET group_id = ?1 WHERE source_id = ?2 AND name LIKE ?3",
                params![id, source_id, pattern],
            )
            .unwrap();
            id
        };
        let english = category("VOD | EN", "EN - %");
        let french = category("VOD | FR", "FR - %");
        let in_category = |group_id: i64| {
            browse(BrowseRequest {
                group_id: Some(group_id),
                collapse_variants: true,
                sort: sort_type::ALPHABETICAL_ASC,
                ..browse_request(source_id, &[1])
            })
            .unwrap()
        };
        // The French category shows its own form of the film although the
        // overall representative is the English one.
        let page = in_category(french);
        assert_eq!(page.total, Some(1));
        assert_eq!(
            names_and_counts(&page.items),
            vec![("FR - Joker - 2019 [4K]", 2)]
        );
        let page = in_category(english);
        assert_eq!(page.total, Some(3));
        assert_eq!(page.items.len(), 3);

        // Two forms in one category fold into the first.
        conn.execute(
            "UPDATE channels SET group_id = ?1 WHERE source_id = ?2 AND name LIKE 'FR - %'",
            params![english, source_id],
        )
        .unwrap();
        let page = in_category(english);
        assert_eq!(page.total, Some(3));
        assert_eq!(
            names_and_counts(&page.items),
            vec![
                ("EN - Joker - 1989", 1),
                ("EN - Joker - 2019", 2),
                ("EN - Solo Film - 2001", 1)
            ]
        );
        let window = browse(BrowseRequest {
            group_id: Some(english),
            collapse_variants: true,
            sort: sort_type::ALPHABETICAL_ASC,
            offset: 1,
            limit: Some(1),
            include_total: false,
            ..browse_request(source_id, &[1])
        })
        .unwrap();
        assert_eq!(names(&window.items), vec!["EN - Joker - 2019"]);
    }

    #[test]
    fn search_collapses_variants_onto_the_best_ranked_form() {
        let _guard = db_test();
        let source_id = seed_variants("variants-search");
        let grouped = |collapse: bool| {
            search_grouped(GroupedSearchRequest {
                collapse_variants: collapse,
                ..request(source_id, "joker")
            })
            .unwrap()
        };
        let plain = grouped(false);
        assert_eq!(plain.groups[1].total, 3);
        let collapsed = grouped(true);
        assert_eq!(collapsed.groups[1].total, 2);
        assert_eq!(
            names_and_counts(&collapsed.groups[1].items),
            vec![("EN - Joker - 2019", 2), ("EN - Joker - 1989", 1)]
        );
        assert_eq!(collapsed.top.unwrap().channel.name, "EN - Joker - 2019");

        // A favorite form ranks first, so it becomes the one shown.
        sql::get_conn()
            .unwrap()
            .execute(
                "UPDATE channels SET favorite = 1 WHERE source_id = ? AND name = 'FR - Joker - 2019 [4K]'",
                params![source_id],
            )
            .unwrap();
        let collapsed = grouped(true);
        assert_eq!(
            names_and_counts(&collapsed.groups[1].items),
            vec![("FR - Joker - 2019 [4K]", 2), ("EN - Joker - 1989", 1)]
        );

        // Live: three US forms fold, the other country stays, and the
        // separator is still last.
        let espn = search_grouped(GroupedSearchRequest {
            collapse_variants: true,
            ..request(source_id, "espn")
        })
        .unwrap();
        assert_eq!(espn.groups[0].total, 3);
        assert_eq!(
            names_and_counts(&espn.groups[0].items),
            vec![
                ("US - ESPN HD", 3),
                ("LAT - ESPN HD", 1),
                ("##### ESPN #####", 1)
            ]
        );

        // The same folding when the matches are paged through browse.
        let page = browse(BrowseRequest {
            query: Some("joker".to_string()),
            collapse_variants: true,
            ..browse_request(source_id, &[1])
        })
        .unwrap();
        assert_eq!(page.total, Some(2));
        assert_eq!(
            names(&page.items),
            vec!["FR - Joker - 2019 [4K]", "EN - Joker - 1989"]
        );
        let second = browse(BrowseRequest {
            query: Some("joker".to_string()),
            collapse_variants: true,
            offset: 1,
            include_total: false,
            ..browse_request(source_id, &[1])
        })
        .unwrap();
        assert_eq!(names(&second.items), vec!["EN - Joker - 1989"]);
    }

    /// The index state once no rebuild is running. Other tests build
    /// throwaway databases in parallel, and those rebuilds are counted too.
    fn settled_state() -> IndexState {
        for _ in 0..200 {
            let state = search_index_status().unwrap().state;
            if state != IndexState::Rebuilding {
                return state;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        IndexState::Rebuilding
    }

    #[test]
    fn index_status_follows_changes_and_rebuilds() {
        let _guard = db_test();
        let source_id = seed_catalog("index-status");
        assert_eq!(settled_state(), IndexState::Ready);

        // A single-row change leaves the index stale until the next search.
        let custom = crate::types::CustomChannel {
            data: crate::sql::test_sql::test_channel(
                "My Garden Webcam",
                "http://example.invalid/index-status/cam.ts",
                source_id,
                0,
            ),
            headers: None,
        };
        sql::do_tx(|tx| sql::add_custom_channel(tx, custom)).unwrap();
        assert_eq!(settled_state(), IndexState::Stale);
        assert_eq!(settled_state(), IndexState::Stale);
        let result = search_grouped(request(source_id, "garden webcam")).unwrap();
        assert!(result.index_ready);
        assert_eq!(result.groups[0].total, 1);
        assert_eq!(settled_state(), IndexState::Ready);

        {
            let _running = sql::RebuildInProgress::start();
            assert_eq!(search_index_status().unwrap().state, IndexState::Rebuilding);
        }
        assert_eq!(settled_state(), IndexState::Ready);
        assert_eq!(
            serde_json::to_value(SearchIndexStatus {
                state: IndexState::Ready
            })
            .unwrap()["state"],
            "ready"
        );
    }

    #[test]
    fn stale_index_that_cannot_be_rebuilt_is_reported() {
        let _guard = db_test();
        let source_id = seed_catalog("index-fallback");
        let mut writer = sql::get_conn().unwrap();
        writer
            .execute(
                "INSERT OR REPLACE INTO search_state (key, value) VALUES ('fts_dirty', 1)",
                [],
            )
            .unwrap();
        // A writer (an import) holds the lock, so the rebuild is postponed.
        let tx = writer
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .unwrap();
        let result = search_grouped(request(source_id, "ESPN2")).unwrap();
        assert!(!result.index_ready);
        assert_eq!(result.mode, MatchMode::Literal);
        assert_eq!(names(&result.groups[0].items), vec!["SAF - ESPN2 HD"]);
        assert_eq!(settled_state(), IndexState::Stale);
        tx.rollback().unwrap();
        drop(writer);
        let result = search_grouped(request(source_id, "ESPN2")).unwrap();
        assert!(result.index_ready);
        assert_eq!(result.mode, MatchMode::Words);
        assert_eq!(result.groups[0].total, 2);
    }

    fn categories_request(source_id: i64, media_type: u8, collapse: bool) -> CategoriesRequest {
        CategoriesRequest {
            source_ids: vec![source_id],
            media_type,
            collapse_variants: collapse,
        }
    }

    /// Every count must be what `browse` reports as the category's total.
    fn assert_counts_match_browse(source_ids: &[i64], media_type: u8, collapse: bool) -> usize {
        let categories = list_categories(CategoriesRequest {
            source_ids: source_ids.to_vec(),
            media_type,
            collapse_variants: collapse,
        })
        .unwrap();
        for category in &categories {
            let page = browse(BrowseRequest {
                source_ids: source_ids.to_vec(),
                group_id: Some(category.id),
                limit: Some(1),
                collapse_variants: collapse,
                ..browse_request(0, &[media_type])
            })
            .unwrap();
            assert_eq!(
                Some(category.item_count),
                page.total,
                "category {} ({}), media type {media_type}, collapse {collapse}",
                category.id,
                category.name
            );
        }
        categories.len()
    }

    #[test]
    fn list_categories_counts_match_browse_totals() {
        let _guard = db_test();
        let source_id = seed_variants("categories-list");
        let conn = sql::get_conn().unwrap();
        let group = |name: &str, media_type: Option<u8>| -> i64 {
            conn.execute(
                "INSERT INTO groups (name, image, source_id, media_type) VALUES (?, 'http://example.invalid/g.png', ?, ?)",
                params![name, source_id, media_type],
            )
            .unwrap();
            conn.last_insert_rowid()
        };
        let assign = |group_id: i64, pattern: &str| {
            conn.execute(
                "UPDATE channels SET group_id = ?1 WHERE source_id = ?2 AND name LIKE ?3",
                params![group_id, source_id, pattern],
            )
            .unwrap();
        };
        let sports = group("AM | USA | SPORTS", Some(0));
        let movies = group("VOD | ALL", Some(1));
        let empty = group("VOD | EMPTY", Some(1));
        let custom = group("My picks", None);
        let hidden = group("VOD | HIDDEN", Some(1));
        assign(sports, "%ESPN%");
        assign(movies, "%Joker%");
        assign(custom, "%Solo Film%");
        conn.execute("UPDATE groups SET hidden = 1 WHERE id = ?", params![hidden])
            .unwrap();
        drop(conn);

        let live = list_categories(categories_request(source_id, 0, false)).unwrap();
        assert_eq!(
            live.iter()
                .map(|c| (c.id, c.name.as_str(), c.item_count))
                .collect::<Vec<_>>(),
            vec![(sports, "AM | USA | SPORTS", 5)]
        );
        assert_eq!(live[0].source_id, source_id);
        assert_eq!(
            live[0].image.as_deref(),
            Some("http://example.invalid/g.png")
        );
        // Collapsed: three US forms count once.
        let live = list_categories(categories_request(source_id, 0, true)).unwrap();
        assert_eq!(live[0].item_count, 3);

        // Movies: typed categories even when empty, the untyped one because
        // it holds a movie, the hidden one never; provider (id) order.
        let listed = |collapse: bool| -> Vec<(i64, u64)> {
            list_categories(categories_request(source_id, 1, collapse))
                .unwrap()
                .iter()
                .map(|c| (c.id, c.item_count))
                .collect()
        };
        assert_eq!(listed(false), vec![(movies, 3), (empty, 0), (custom, 1)]);
        assert_eq!(listed(true), vec![(movies, 2), (empty, 0), (custom, 1)]);
        // The untyped category holds no series, so it is not a series category.
        assert!(
            list_categories(categories_request(source_id, 2, false))
                .unwrap()
                .is_empty()
        );

        // Hidden channels and episodes do not count.
        sql::hide_channel(id_of(source_id, "EN - Joker - 1989"), true).unwrap();
        sql::get_conn()
            .unwrap()
            .execute(
                "UPDATE channels SET series_id = 4 WHERE source_id = ? AND name = 'FR - Joker - 2019 [4K]'",
                params![source_id],
            )
            .unwrap();
        assert_eq!(listed(false)[0], (movies, 1));

        for media_type in MEDIA_TYPES {
            for collapse in [false, true] {
                assert_counts_match_browse(&[source_id], media_type, collapse);
            }
        }
        assert!(list_categories(categories_request(source_id, 5, false)).is_err());
        assert!(
            list_categories(CategoriesRequest {
                source_ids: vec![],
                media_type: 0,
                collapse_variants: false
            })
            .unwrap()
            .is_empty()
        );
        let json = serde_json::to_value(listed_json(source_id)).unwrap();
        assert_eq!(json[0]["id"], sports);
        assert_eq!(json[0]["item_count"], 5);
        assert_eq!(json[0]["name"], "AM | USA | SPORTS");
    }

    fn listed_json(source_id: i64) -> Vec<Category> {
        list_categories(categories_request(source_id, 0, false)).unwrap()
    }

    #[test]
    fn home_rows_carry_parsed_item_fields() {
        let _guard = db_test();
        let source_id = seed_variants("home-items");
        sql::get_conn()
            .unwrap()
            .execute(
                "UPDATE channels SET favorite = 1 WHERE source_id = ? AND (name LIKE '%Joker%' OR name = 'US - ESPN FHD')",
                params![source_id],
            )
            .unwrap();
        let rows = get_home_rows().unwrap();
        // Same rows, same order, same channels as the history module builds.
        let plain = crate::history::get_home_rows().unwrap();
        assert_eq!(rows.len(), plain.len());
        for (row, plain) in rows.iter().zip(&plain) {
            assert_eq!((row.kind, &row.title), (plain.kind, &plain.title));
            assert_eq!(
                (row.group_id, row.media_type),
                (plain.group_id, plain.media_type)
            );
            assert_eq!(row.progress, plain.progress);
            assert_eq!(
                row.channels.iter().map(|i| &i.channel).collect::<Vec<_>>(),
                plain.channels.iter().collect::<Vec<_>>()
            );
        }
        let favorites = rows.iter().find(|r| r.kind == "favorites").unwrap();
        let joker = favorites
            .channels
            .iter()
            .find(|i| i.channel.id == Some(id_of(source_id, "FR - Joker - 2019 [4K]")))
            .unwrap();
        assert_eq!(joker.parts.title, "Joker");
        assert_eq!(joker.parts.year, Some(2019));
        assert_eq!(joker.parts.prefix.as_deref(), Some("FR"));
        assert_eq!(joker.parts.quality, vec!["4K"]);
        assert_eq!(joker.variant_label, "FR · 4K");
        assert_eq!(joker.variant_count, 2);
        let espn = favorites
            .channels
            .iter()
            .find(|i| i.channel.id == Some(id_of(source_id, "US - ESPN FHD")))
            .unwrap();
        assert_eq!((espn.parts.title.as_str(), espn.variant_count), ("ESPN", 3));

        // Old fields stay where the current frontend reads them.
        let json = serde_json::to_value(favorites).unwrap();
        assert_eq!(json["kind"], "favorites");
        let item = json["channels"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["name"] == "FR - Joker - 2019 [4K]")
            .unwrap();
        assert_eq!(item["favorite"], true);
        assert_eq!(item["media_type"], 1);
        assert!(item["url"].is_string());
        assert_eq!(item["title"], "Joker");
        assert_eq!(item["variant_count"], 2);
    }

    #[test]
    fn browse_continues_a_search_group_in_rank_order() {
        let _guard = db_test();
        let source_id = crate::sql::test_sql::test_source("paging-rank");
        sql::do_tx(|tx| {
            for i in 0..260 {
                // Two forms of 130 titles, in an order unrelated to rank.
                let name = format!("US - RANKED SHOW {} {}", 130 - i / 2, ["HD", "FHD"][i % 2]);
                sql::insert_channel(
                    tx,
                    crate::sql::test_sql::test_channel(
                        &name,
                        &format!("http://example.invalid/paging-rank/{i}.ts"),
                        source_id,
                        0,
                    ),
                )?;
            }
            sql::analyze(tx)
        })
        .unwrap();
        for collapse in [false, true] {
            let grouped = search_grouped(GroupedSearchRequest {
                scope: Some(0),
                limit: Some(200),
                collapse_variants: collapse,
                ..request(source_id, "ranked show")
            })
            .unwrap();
            let group = &grouped.groups[0];
            assert_eq!(group.total, if collapse { 130 } else { 260 });
            // Walk the whole listing in windows of 50, past the 200 cap.
            let mut all: Vec<i64> = Vec::new();
            for offset in (0..group.total).step_by(50) {
                let page = browse(BrowseRequest {
                    query: Some("ranked show".to_string()),
                    offset,
                    limit: Some(50),
                    collapse_variants: collapse,
                    ..browse_request(source_id, &[0])
                })
                .unwrap();
                assert_eq!(page.total, Some(group.total));
                all.extend(page.items.iter().map(|i| i.channel.id.unwrap()));
            }
            let grouped_ids: Vec<i64> = group.items.iter().map(|i| i.channel.id.unwrap()).collect();
            assert_eq!(all.len() as u64, group.total);
            assert_eq!(&all[..grouped_ids.len()], &grouped_ids[..]);
            let mut unique = all.clone();
            unique.sort();
            unique.dedup();
            assert_eq!(unique.len(), all.len(), "a row was returned twice");
        }
        // Typo correction is reported by browse as well.
        let page = browse(BrowseRequest {
            query: Some("rankde show".to_string()),
            ..browse_request(source_id, &[0])
        })
        .unwrap();
        assert_eq!(page.total, Some(260));
        assert_eq!(page.corrected_from.as_deref(), Some("rankde show"));
        let page = browse(BrowseRequest {
            query: Some("ranked show".to_string()),
            ..browse_request(source_id, &[0])
        })
        .unwrap();
        assert_eq!(page.corrected_from, None);
    }

    /// Manual timing against a COPY of a real database:
    /// `OPEN_TV_TEST_DB=/path/to/COPY.sqlite cargo test verify_categories_real_copy -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn verify_categories_real_copy() {
        let Some(source_ids) = real_copy_sources() else {
            return;
        };
        for collapse in [false, true] {
            for media_type in MEDIA_TYPES {
                let request = CategoriesRequest {
                    source_ids: source_ids.clone(),
                    media_type,
                    collapse_variants: collapse,
                };
                let mut categories = Vec::new();
                let ms = median_ms(|| categories = list_categories(request.clone()).unwrap());
                let items: u64 = categories.iter().map(|c| c.item_count).sum();
                let bytes = serde_json::to_string(&categories).unwrap().len();
                let checked = assert_counts_match_browse(&source_ids, media_type, collapse);
                println!(
                    "list_categories media_type {media_type} collapse {collapse}: {ms:.2} ms, {} categories, {items} items, {bytes} bytes json, {checked} counts equal to browse totals",
                    categories.len()
                );
            }
        }
        // Home rows: the plain rows of the history module vs the enriched ones.
        let mut plain = Vec::new();
        let plain_ms = median_ms(|| plain = crate::history::get_home_rows().unwrap());
        let mut rows = Vec::new();
        let ms = median_ms(|| rows = get_home_rows().unwrap());
        println!(
            "get_home_rows: plain {plain_ms:.2} ms, with item fields {ms:.2} ms, rows {:?}",
            rows.iter()
                .map(|r| format!("{} ({})", r.kind, r.channels.len()))
                .collect::<Vec<_>>()
        );
        assert_eq!(plain.len(), rows.len());

        // "Show all": browse continues search_grouped in the same order.
        for (query, media_type) in [
            ("espn", 0u8),
            ("sport", 0),
            ("john wick", 1),
            ("the", 1),
            ("star", 2),
        ] {
            for collapse in [false, true] {
                let grouped = search_grouped(GroupedSearchRequest {
                    query: query.to_string(),
                    source_ids: source_ids.clone(),
                    scope: Some(media_type),
                    limit: Some(200),
                    collapse_variants: collapse,
                    filters: ItemFilters::default(),
                    include_facets: false,
                })
                .unwrap();
                let group = &grouped.groups[0];
                let mut all: Vec<i64> = Vec::new();
                let mut page_ms: Vec<f64> = Vec::new();
                for offset in (0..group.total.min(600)).step_by(200) {
                    let request = BrowseRequest {
                        source_ids: source_ids.clone(),
                        query: Some(query.to_string()),
                        offset,
                        limit: Some(200),
                        include_total: offset == 0,
                        collapse_variants: collapse,
                        ..browse_request(0, &[media_type])
                    };
                    let mut page = None;
                    page_ms.push(median_ms(|| page = Some(browse(request.clone()).unwrap())));
                    let page = page.unwrap();
                    if offset == 0 {
                        assert_eq!(page.total, Some(group.total));
                    }
                    all.extend(page.items.iter().map(|i| i.channel.id.unwrap()));
                }
                let grouped_ids: Vec<i64> =
                    group.items.iter().map(|i| i.channel.id.unwrap()).collect();
                assert_eq!(&all[..grouped_ids.len()], &grouped_ids[..]);
                let mut unique = all.clone();
                unique.sort();
                unique.dedup();
                assert_eq!(unique.len(), all.len());
                println!(
                    "show all {query:?} type {media_type} collapse {collapse}: total {}, {} rows walked in pages of 200, same order as search_grouped, page times {:?} ms",
                    group.total,
                    all.len(),
                    page_ms
                        .iter()
                        .map(|m| format!("{m:.1}"))
                        .collect::<Vec<_>>()
                );
            }
        }
    }

    /// 2026-11-29 9:05 PM ET: the moment of the report behind event ranking.
    const REPORT_TIME: i64 = 1_796_004_300;

    fn tag(item: &Item) -> String {
        let name: String = item.channel.name.chars().take(64).collect();
        match &item.event {
            Some(event) => format!("[{:?}] {name}", event.state),
            None => name,
        }
    }

    /// Manual: prints result lists on a COPY of a real database, with the
    /// clock fixed at `REPORT_TIME`.
    /// `OPEN_TV_TEST_DB=/path/to/COPY.sqlite cargo test verify_events_real_copy -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn verify_events_real_copy() {
        let Some(source_ids) = real_copy_sources() else {
            return;
        };
        sql::set_test_now(REPORT_TIME);
        for query in ["warriors nba", "warriors", "nba", "ufc", "espn", "bbc one"] {
            let filters = crate::types::Filters {
                query: Some(query.to_string()),
                source_ids: source_ids.clone(),
                media_types: Some(vec![0, 1, 2]),
                view_type: view_type::ALL,
                page: 1,
                series_id: None,
                group_id: None,
                use_keywords: false,
                sort: sort_type::PROVIDER,
                season: None,
            };
            let mut rows = Vec::new();
            let search_ms = median_ms(|| rows = sql::search(filters.clone()).unwrap());
            println!(
                "AFTER search {query:?} ({search_ms:.2} ms): {}",
                rows.iter()
                    .take(12)
                    .map(|c| tag(&Item::from_channel(c.clone(), 1, (None, None))))
                    .collect::<Vec<_>>()
                    .join(" || ")
            );
            for collapse in [false, true] {
                let request = GroupedSearchRequest {
                    query: query.to_string(),
                    source_ids: source_ids.clone(),
                    scope: Some(0),
                    limit: Some(10),
                    collapse_variants: collapse,
                    filters: ItemFilters::default(),
                    include_facets: false,
                };
                let mut result = None;
                let ms = median_ms(|| result = Some(search_grouped(request.clone()).unwrap()));
                let result = result.unwrap();
                println!(
                    "AFTER grouped live {query:?} collapse {collapse} ({ms:.2} ms, total {}): {}",
                    result.groups[0].total,
                    result.groups[0]
                        .items
                        .iter()
                        .map(|i| format!("{} x{}", tag(i), i.variant_count))
                        .collect::<Vec<_>>()
                        .join(" || ")
                );
            }
        }
        // Feeds of one event.
        let conn = sql::get_conn().unwrap();
        let (groups, rows, largest): (i64, i64, i64) = conn
            .query_row(
                "SELECT COUNT(*), SUM(n), MAX(n) FROM (SELECT COUNT(*) AS n FROM channels WHERE variant_key LIKE 'ev|%' GROUP BY source_id, variant_key HAVING n > 1)",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        let events: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM channels WHERE event_start IS NOT NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        println!(
            "timed event rows {events}; events with several feeds: {groups} groups covering {rows} rows, largest {largest}"
        );
        let samples: Vec<String> = conn
            .prepare(
                "SELECT group_concat(name, ' ~ ') FROM channels WHERE variant_key IN (SELECT variant_key FROM channels WHERE variant_key LIKE 'ev|%' GROUP BY variant_key HAVING COUNT(*) > 1 ORDER BY COUNT(*) DESC, variant_key LIMIT 400) GROUP BY variant_key",
            )
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        for sample in samples.iter().step_by(samples.len().max(1) / 14 + 1) {
            println!("FEEDS: {}", sample.chars().take(420).collect::<String>());
        }
        let warriors: i64 = conn
            .query_row(
                "SELECT id FROM channels WHERE name LIKE 'US - NBA GAME 17 : WARRIORS @ LA CLIPPERS%'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        drop(conn);
        let variants = get_variants(warriors).unwrap();
        println!(
            "get_variants(NBA GAME 17): {:?}",
            variants
                .variants
                .iter()
                .map(|v| format!(
                    "{} | {} | {:?}",
                    v.parts.title,
                    v.variant_label,
                    v.event.as_ref().map(|e| e.state)
                ))
                .collect::<Vec<_>>()
        );
        sql::set_test_now(0);
    }

    const HOUR: i64 = 3600;
    /// Start of Warriors @ Clippers: NOV 29 8:30 PM ET = 2026-11-30 01:30 UTC.
    const TIP_OFF: i64 = 1_796_002_200;

    /// The names from the report, imported with the clock at `REPORT_TIME`.
    fn seed_events(source_name: &str) -> i64 {
        sql::set_test_now(REPORT_TIME);
        let source_id = crate::sql::test_sql::test_source(source_name);
        let names = [
            "US - NBA TEAMS - GOLDEN STATE WARRIORS FHD",
            "US - NBA GAME 11 :",
            "US - NBA GAME 18 : WARRIORS @ LA CLIPPERS (WARRIORS IN-ARENA) NOV 29 – 8:30 PM ET / NOV 30 – 1:30 AM UK",
            "US - NBA GAME 17 : WARRIORS @ LA CLIPPERS (LA CLIPPERS IN-ARENA) NOV 29 – 8:30 PM ET / NOV 30 – 1:30 AM UK",
            "US - NBA GAME 09 : GOLDEN STATE WARRIORS @ LA CLIPPERS NOV 29 – 8:30 PM ET / 1:30 AM UK (NOV 30)",
            "US - ESPN+ 471 : WARRIORS @ KINGS DEC 1 – 10:00 PM ET / DEC 2 – 3:00 AM UK",
            "US - UFC 11 : CAGE WARRIORS 216 PRELIMS – DEC 05 – 01:00 PM ET / 06:00 PM UK",
            "US - FLO 261 : Ice Hockey - Pelham Panthers vs Stratford Warriors (Home) - 27/11 19:30 ET - 28/11 00:30 UK",
            "SE - DAZN PPV 48 : X-ROADS WARRIORS @ DEVONSHIRE COUGARS NOV 29 – 07:00 PM GMT",
            "CA - PRIME 36 : CLIPPERS @ WARRIORS – NOV 29 – 3:28 PM ET / 8:28 PM UK",
            "US - ESPN HD",
            "US - ESPN 2 HD",
            "US - ESPN+ 100 : HAWKS @ KNICKS NOV 29 – 8:00 PM ET / NOV 30 – 1:00 AM UK",
            "US - ESPN+ 101 : NO EVENT",
            "US - NBA TV HD",
        ];
        sql::do_tx(|tx| {
            for (i, name) in names.iter().enumerate() {
                let url = format!("http://example.invalid/{source_name}/{i}.ts");
                sql::insert_channel(
                    tx,
                    crate::sql::test_sql::test_channel(name, &url, source_id, 0),
                )?;
            }
            sql::analyze(tx)
        })
        .unwrap();
        source_id
    }

    /// Short names for the seeded rows, to keep expected lists readable.
    fn short(items: &[Item]) -> Vec<String> {
        items
            .iter()
            .map(|item| match &item.event {
                Some(event) if !event.slot.is_empty() => event.slot.clone(),
                _ => item.channel.name.clone(),
            })
            .collect()
    }

    fn live_group(source_id: i64, query: &str, collapse: bool) -> MediaGroup {
        search_grouped(GroupedSearchRequest {
            scope: Some(0),
            limit: Some(50),
            collapse_variants: collapse,
            ..request(source_id, query)
        })
        .unwrap()
        .groups
        .remove(0)
    }

    #[test]
    fn event_items_say_what_is_on_and_when() {
        let _guard = db_test();
        let source_id = seed_events("events-items");
        let group = live_group(source_id, "warriors nba", false);
        assert_eq!(
            short(&group.items),
            vec![
                "NBA GAME 09", // live, main feed
                "NBA GAME 18", // live, alternate feeds in provider order
                "NBA GAME 17",
                "US - NBA TEAMS - GOLDEN STATE WARRIORS FHD",
            ]
        );
        let main = &group.items[0];
        assert_eq!(main.parts.title, "GOLDEN STATE WARRIORS @ LA CLIPPERS");
        assert_eq!(main.variant_label, "NBA GAME 09");
        assert_eq!(main.variant_count, 3);
        assert!(!main.always_on);
        assert_eq!(
            main.event,
            Some(EventInfo {
                slot: "NBA GAME 09".to_string(),
                title: "GOLDEN STATE WARRIORS @ LA CLIPPERS".to_string(),
                note: None,
                starts_at: Some(TIP_OFF),
                ends_at_estimate: Some(TIP_OFF + 4 * HOUR),
                date_inferred: false,
                state: EventState::Live,
            })
        );
        let arena = &group.items[2];
        assert_eq!(arena.parts.title, "WARRIORS @ LA CLIPPERS");
        assert_eq!(arena.variant_label, "NBA GAME 17 · LA CLIPPERS IN-ARENA");
        let event = arena.event.as_ref().unwrap();
        assert_eq!(event.note.as_deref(), Some("LA CLIPPERS IN-ARENA"));
        assert_eq!(
            (event.starts_at, event.state),
            (Some(TIP_OFF), EventState::Live)
        );
        // The permanent team channel is flagged as such and has no event.
        let team = &group.items[3];
        assert!(team.always_on);
        assert_eq!(team.event, None);
        assert_eq!(team.parts.title, "NBA TEAMS - GOLDEN STATE WARRIORS");

        // What the frontend receives.
        let json = serde_json::to_value(&group.items).unwrap();
        assert_eq!(json[0]["event"]["state"], "live");
        assert_eq!(json[0]["event"]["slot"], "NBA GAME 09");
        assert_eq!(json[0]["event"]["starts_at"], TIP_OFF);
        assert_eq!(json[0]["event"]["ends_at_estimate"], TIP_OFF + 4 * HOUR);
        assert!(json[0]["event"].get("note").is_none());
        assert!(json[0]["event"].get("date_inferred").is_none());
        assert!(json[0].get("always_on").is_none());
        assert_eq!(json[2]["event"]["note"], "LA CLIPPERS IN-ARENA");
        assert_eq!(json[3]["always_on"], true);
        assert!(json[3].get("event").is_none());

        // An empty slot and a slot without an event.
        let empty = live_group(source_id, "nba game 11", false);
        let event = empty.items[0].event.as_ref().unwrap();
        assert_eq!(
            (event.slot.as_str(), event.title.as_str()),
            ("NBA GAME 11", "")
        );
        assert_eq!((event.state, event.starts_at), (EventState::Empty, None));
        assert_eq!(empty.items[0].parts.title, "NBA GAME 11");
        assert_eq!(
            serde_json::to_value(&empty.items[0]).unwrap()["event"]["state"],
            "empty"
        );
        sql::set_test_now(0);
    }

    #[test]
    fn event_state_follows_the_clock() {
        let _guard = db_test();
        let source_id = seed_events("events-clock");
        let state_at = |now: i64| {
            sql::set_test_now(now);
            let group = live_group(source_id, "golden state warriors clippers", false);
            let item = group
                .items
                .iter()
                .find(|i| i.channel.name.starts_with("US - NBA GAME 09"))
                .unwrap();
            let event = item.event.clone().unwrap();
            // The stored start does not move with the clock.
            assert_eq!(event.starts_at, Some(TIP_OFF));
            event.state
        };
        assert_eq!(state_at(TIP_OFF - 3 * 24 * HOUR), EventState::Upcoming);
        assert_eq!(state_at(TIP_OFF - 1), EventState::Upcoming);
        assert_eq!(state_at(TIP_OFF), EventState::Live);
        assert_eq!(state_at(TIP_OFF + 4 * HOUR - 1), EventState::Live);
        assert_eq!(state_at(TIP_OFF + 4 * HOUR), EventState::Ended);
        assert_eq!(state_at(TIP_OFF + 30 * 24 * HOUR), EventState::Ended);

        // The fight card gets the longer window: live 5 hours in.
        sql::set_test_now(1_796_493_600 + 5 * HOUR); // DEC 05 1:00 PM ET + 5 h
        let ufc = live_group(source_id, "cage warriors", false);
        let event = ufc.items[0].event.clone().unwrap();
        assert_eq!(event.starts_at, Some(1_796_493_600));
        assert_eq!(event.ends_at_estimate, Some(1_796_493_600 + 6 * HOUR));
        assert_eq!(event.state, EventState::Live);
        sql::set_test_now(0);
    }

    #[test]
    fn events_lead_a_search_about_them() {
        let _guard = db_test();
        let source_id = seed_events("events-rank");
        // 9:05 PM ET on NOV 29: Warriors @ Clippers is 35 minutes in.
        let expected = vec![
            "NBA GAME 09", // live: main feed, then the two in-arena feeds
            "NBA GAME 18",
            "NBA GAME 17",
            "ESPN+ 471", // upcoming, soonest first: DEC 1
            "UFC 11",    // DEC 5
            "US - NBA TEAMS - GOLDEN STATE WARRIORS FHD", // permanent
            "PRIME 36",  // ended, most recent first: NOV 29 3:28 PM ET
            "DAZN PPV 48", // NOV 29 7:00 PM GMT
            "FLO 261",   // NOV 27
        ];
        assert_eq!(
            short(&live_group(source_id, "warriors", false).items),
            expected
        );
        // The existing `search` command returns the same order.
        let legacy: Vec<String> = sql::search(crate::types::Filters {
            query: Some("warriors".to_string()),
            source_ids: vec![source_id],
            media_types: Some(vec![0, 1, 2]),
            view_type: view_type::ALL,
            page: 1,
            series_id: None,
            group_id: None,
            use_keywords: false,
            sort: sort_type::PROVIDER,
            season: None,
        })
        .unwrap()
        .into_iter()
        .map(|c| c.name)
        .collect();
        let grouped: Vec<String> = live_group(source_id, "warriors", false)
            .items
            .into_iter()
            .map(|i| i.channel.name)
            .collect();
        assert_eq!(legacy, grouped);
        // So does paging through browse.
        let page = browse(BrowseRequest {
            query: Some("warriors".to_string()),
            ..browse_request(source_id, &[0])
        })
        .unwrap();
        assert_eq!(short(&page.items), expected);

        // Two days later the game is over and the Kings game is on.
        sql::set_test_now(1_796_180_400 + HOUR); // DEC 1 10:00 PM ET + 1 h
        assert_eq!(
            short(&live_group(source_id, "warriors", false).items),
            vec![
                "ESPN+ 471", // live
                "UFC 11",    // upcoming
                "US - NBA TEAMS - GOLDEN STATE WARRIORS FHD",
                "NBA GAME 18", // ended, most recent first
                "NBA GAME 17",
                "NBA GAME 09",
                "PRIME 36",
                "DAZN PPV 48",
                "FLO 261",
            ]
        );
        sql::set_test_now(0);
    }

    #[test]
    fn a_channel_name_still_leads_with_the_channels() {
        let _guard = db_test();
        let source_id = seed_events("events-named");
        // "espn" is the name of a permanent channel: the channels lead; the
        // ESPN+ slot that is live comes right after the exact name; the
        // upcoming one keeps its place by relevance; the empty slot is last.
        assert_eq!(
            short(&live_group(source_id, "espn", false).items),
            vec![
                "US - ESPN HD",
                "ESPN+ 100", // live now
                "US - ESPN 2 HD",
                "ESPN+ 471", // upcoming: not moved
                "ESPN+ 101", // empty slot
            ]
        );
        // Before the game starts nothing is moved at all.
        sql::set_test_now(REPORT_TIME - 6 * HOUR);
        assert_eq!(
            short(&live_group(source_id, "espn", false).items),
            vec![
                "US - ESPN HD",
                "US - ESPN 2 HD",
                "ESPN+ 100",
                "ESPN+ 471",
                "ESPN+ 101"
            ]
        );
        // "nba" is not the exact name of a channel here: games first, then
        // the permanent channels, the empty slot last.
        sql::set_test_now(REPORT_TIME);
        assert_eq!(
            short(&live_group(source_id, "nba", false).items),
            vec![
                "NBA GAME 09",
                "NBA GAME 18",
                "NBA GAME 17",
                "US - NBA TV HD",
                "US - NBA TEAMS - GOLDEN STATE WARRIORS FHD",
                "NBA GAME 11",
            ]
        );
        sql::set_test_now(0);
    }

    #[test]
    fn feeds_of_one_event_collapse_into_one_item() {
        let _guard = db_test();
        let source_id = seed_events("events-feeds");
        let group = live_group(source_id, "warriors", true);
        assert_eq!(group.total, 7);
        assert_eq!(
            short(&group.items),
            vec![
                "NBA GAME 09", // stands for the three feeds
                "ESPN+ 471",
                "UFC 11",
                "US - NBA TEAMS - GOLDEN STATE WARRIORS FHD",
                "PRIME 36",
                "DAZN PPV 48",
                "FLO 261",
            ]
        );
        assert_eq!(group.items[0].variant_count, 3);
        assert_eq!(group.items[1].variant_count, 1);
        // The version picker lists the feeds, main feed first.
        let feeds = get_variants(group.items[0].channel.id.unwrap()).unwrap();
        let mut labels: Vec<&str> = feeds
            .variants
            .iter()
            .map(|v| v.variant_label.as_str())
            .collect();
        labels.sort();
        assert_eq!(
            labels,
            vec![
                "NBA GAME 09",
                "NBA GAME 17 · LA CLIPPERS IN-ARENA",
                "NBA GAME 18 · WARRIORS IN-ARENA"
            ]
        );
        assert!(feeds.variants.iter().all(|v| {
            v.event
                .as_ref()
                .is_some_and(|e| e.state == EventState::Live && e.starts_at == Some(TIP_OFF))
        }));
        // A different fixture at another time is not a feed of it.
        let prime = get_variants(id_of(
            source_id,
            "CA - PRIME 36 : CLIPPERS @ WARRIORS – NOV 29 – 3:28 PM ET / 8:28 PM UK",
        ))
        .unwrap();
        assert_eq!(prime.variants.len(), 1);
        // Browsing live channels collapsed folds the feeds as well.
        let page = browse(BrowseRequest {
            collapse_variants: true,
            ..browse_request(source_id, &[0])
        })
        .unwrap();
        assert_eq!(page.total, Some(13));
        sql::set_test_now(0);
    }

    #[test]
    fn dates_without_a_year_are_read_near_the_import() {
        let _guard = db_test();
        // Imported on 2027-01-01 12:00 UTC.
        let new_year = 1_798_804_800;
        sql::set_test_now(new_year);
        let source_id = crate::sql::test_sql::test_source("events-year");
        sql::do_tx(|tx| {
            for (i, name) in [
                "US - NBA GAME 01 : NETS @ HEAT DEC 31 – 8:00 PM ET / JAN 1 – 1:00 AM UK",
                "US - NBA GAME 02 : BULLS @ SUNS JAN 2 – 8:00 PM ET / JAN 3 – 1:00 AM UK",
                "US - PARAMOUNT 01 : ROMA VS LAZIO – 7:20 AM ET / 12:20 PM UK",
            ]
            .iter()
            .enumerate()
            {
                sql::insert_channel(
                    tx,
                    crate::sql::test_sql::test_channel(
                        name,
                        &format!("http://example.invalid/events-year/{i}.ts"),
                        source_id,
                        0,
                    ),
                )?;
            }
            sql::analyze(tx)
        })
        .unwrap();
        let items = browse(browse_request(source_id, &[0])).unwrap().items;
        let event = |i: usize| items[i].event.clone().unwrap();
        // DEC 31 was yesterday (2026), JAN 2 is tomorrow (2027).
        assert_eq!(event(0).starts_at, Some(1_798_765_200)); // 2027-01-01 01:00 UTC
        assert_eq!(event(0).state, EventState::Ended);
        assert_eq!(event(1).starts_at, Some(1_798_938_000)); // 2027-01-03 01:00 UTC
        assert_eq!(event(1).state, EventState::Upcoming);
        // Time only: today, 12:20 UTC, flagged as inferred.
        assert_eq!(event(2).starts_at, Some(new_year + 20 * 60));
        assert!(event(2).date_inferred);
        assert!(!event(0).date_inferred);
        assert_eq!(event(2).state, EventState::Upcoming);
        sql::set_test_now(0);
    }

    fn events_request(source_id: i64) -> EventsRequest {
        EventsRequest {
            source_ids: vec![source_id],
            states: default_event_states(),
            upcoming_hours: None,
            family: None,
            group_id: None,
            prefixes: Vec::new(),
            offset: 0,
            limit: None,
            collapse_variants: true,
            personalise: true,
            big_events: true,
            only_preferred: false,
        }
    }

    #[test]
    fn list_events_shows_what_is_live_and_what_starts_soon() {
        let _guard = db_test();
        let source_id = seed_events("events-list");
        // 9:05 PM ET: Warriors @ Clippers (8:30) and Hawks @ Knicks (8:00)
        // are on; nothing else starts within 12 hours.
        let page = list_events(events_request(source_id)).unwrap();
        assert_eq!(page.total, 2);
        assert_eq!(short(&page.items), vec!["NBA GAME 09", "ESPN+ 100"]);
        assert_eq!(page.items[0].variant_count, 3);
        assert!(page.items.iter().all(|i| {
            i.event
                .as_ref()
                .is_some_and(|e| e.state == EventState::Live)
        }));
        assert_eq!(
            page.families,
            vec![
                EventFamily {
                    name: "ESPN+".to_string(),
                    live: 1,
                    upcoming: 0
                },
                EventFamily {
                    name: "NBA GAME".to_string(),
                    live: 1,
                    upcoming: 0
                },
            ]
        );

        // Feeds listed one by one: main feed first.
        let feeds = list_events(EventsRequest {
            collapse_variants: false,
            ..events_request(source_id)
        })
        .unwrap();
        assert_eq!(feeds.total, 4);
        assert_eq!(
            short(&feeds.items),
            vec!["NBA GAME 09", "NBA GAME 18", "NBA GAME 17", "ESPN+ 100"]
        );
        assert_eq!(feeds.families[0].name, "NBA GAME");
        assert_eq!(feeds.families[0].live, 3);

        // A wider horizon brings in the Kings game (DEC 1), not the UFC card
        // (DEC 5); live stays on top.
        let wide = list_events(EventsRequest {
            upcoming_hours: Some(72),
            ..events_request(source_id)
        })
        .unwrap();
        assert_eq!(
            short(&wide.items),
            vec!["NBA GAME 09", "ESPN+ 100", "ESPN+ 471"]
        );
        assert_eq!(
            wide.items[2].event.as_ref().unwrap().state,
            EventState::Upcoming
        );
        assert_eq!(
            wide.families[0],
            EventFamily {
                name: "ESPN+".to_string(),
                live: 1,
                upcoming: 1
            }
        );
        let upcoming_only = list_events(EventsRequest {
            states: vec![EventStateFilter::Upcoming],
            upcoming_hours: Some(24 * 7),
            ..events_request(source_id)
        })
        .unwrap();
        assert_eq!(short(&upcoming_only.items), vec!["ESPN+ 471", "UFC 11"]);

        // Narrowing by family keeps the chips of the other families.
        let nba = list_events(EventsRequest {
            family: Some("nba game".to_string()),
            ..events_request(source_id)
        })
        .unwrap();
        assert_eq!(
            (nba.total, short(&nba.items)),
            (1, vec!["NBA GAME 09".to_string()])
        );
        assert_eq!(nba.families.len(), 2);
        // Paging, prefixes, and input checks.
        let second = list_events(EventsRequest {
            offset: 1,
            limit: Some(1),
            ..events_request(source_id)
        })
        .unwrap();
        assert_eq!((second.total, second.offset), (2, 1));
        assert_eq!(short(&second.items), vec!["ESPN+ 100"]);
        let canadian = list_events(EventsRequest {
            prefixes: vec!["ca".to_string()],
            ..events_request(source_id)
        })
        .unwrap();
        assert_eq!(canadian.total, 0);
        assert!(
            list_events(EventsRequest {
                states: vec![EventStateFilter::Ended],
                ..events_request(source_id)
            })
            .is_err()
        );

        // Later that night everything has ended: nothing to list.
        sql::set_test_now(REPORT_TIME + 8 * HOUR);
        let later = list_events(events_request(source_id)).unwrap();
        assert_eq!(
            (later.total, later.items.len(), later.families.len()),
            (0, 0, 0)
        );
        sql::set_test_now(0);

        let parsed: EventsRequest = serde_json::from_str(r#"{"source_ids":[1]}"#).unwrap();
        assert_eq!(parsed.states, default_event_states());
        assert!(parsed.collapse_variants);
        let json = serde_json::to_value(&page).unwrap();
        assert_eq!(json["total"], 2);
        assert_eq!(json["families"][1]["name"], "NBA GAME");
        assert_eq!(json["items"][0]["event"]["state"], "live");
    }

    #[test]
    fn filters_narrow_search_and_browse() {
        let _guard = db_test();
        let source_id = seed_events("events-filters");
        let grouped = |filters: ItemFilters| {
            search_grouped(GroupedSearchRequest {
                scope: Some(0),
                limit: Some(50),
                filters,
                ..request(source_id, "warriors")
            })
            .unwrap()
            .groups
            .remove(0)
        };
        let live = grouped(ItemFilters {
            event_states: vec![EventStateFilter::Live],
            ..ItemFilters::default()
        });
        assert_eq!(live.total, 3);
        assert_eq!(
            short(&live.items),
            vec!["NBA GAME 09", "NBA GAME 18", "NBA GAME 17"]
        );
        let soon_or_over = grouped(ItemFilters {
            event_states: vec![EventStateFilter::Upcoming, EventStateFilter::Ended],
            ..ItemFilters::default()
        });
        assert_eq!(
            short(&soon_or_over.items),
            vec!["ESPN+ 471", "UFC 11", "PRIME 36", "DAZN PPV 48", "FLO 261"]
        );
        let abroad = grouped(ItemFilters {
            prefixes: vec!["se".to_string(), "CA".to_string()],
            ..ItemFilters::default()
        });
        assert_eq!(short(&abroad.items), vec!["PRIME 36", "DAZN PPV 48"]);
        let fhd = grouped(ItemFilters {
            quality: vec!["fhd".to_string()],
            ..ItemFilters::default()
        });
        assert_eq!(
            short(&fhd.items),
            vec!["US - NBA TEAMS - GOLDEN STATE WARRIORS FHD"]
        );
        // Filters combine.
        let none = grouped(ItemFilters {
            prefixes: vec!["SE".to_string()],
            event_states: vec![EventStateFilter::Live],
            ..ItemFilters::default()
        });
        assert_eq!((none.total, none.items.len()), (0, 0));

        // The same filters on a listing; total follows them.
        let page = browse(BrowseRequest {
            filters: ItemFilters {
                event_states: vec![EventStateFilter::Empty],
                ..ItemFilters::default()
            },
            ..browse_request(source_id, &[0])
        })
        .unwrap();
        assert_eq!(page.total, Some(2));
        assert_eq!(short(&page.items), vec!["NBA GAME 11", "ESPN+ 101"]);
        let page = browse(BrowseRequest {
            sort: sort_type::ALPHABETICAL_ASC,
            filters: ItemFilters {
                prefixes: vec!["us".to_string()],
                event_states: vec![EventStateFilter::Live],
                ..ItemFilters::default()
            },
            offset: 1,
            ..browse_request(source_id, &[0])
        })
        .unwrap();
        assert_eq!(page.total, Some(4));
        assert_eq!(page.items.len(), 3);
        sql::set_test_now(0);

        // Collapsed listing with a filter: a title is still listed when the
        // form that normally stands for it is filtered out.
        let source_id = seed_variants("filters-collapse");
        let french = browse(BrowseRequest {
            collapse_variants: true,
            filters: ItemFilters {
                prefixes: vec!["FR".to_string()],
                ..ItemFilters::default()
            },
            ..browse_request(source_id, &[1])
        })
        .unwrap();
        assert_eq!(french.total, Some(1));
        assert_eq!(
            names_and_counts(&french.items),
            vec![("FR - Joker - 2019 [4K]", 2)]
        );
        let four_k = browse(BrowseRequest {
            filters: ItemFilters {
                quality: vec!["4K".to_string()],
                ..ItemFilters::default()
            },
            ..browse_request(source_id, &[0, 1, 2])
        })
        .unwrap();
        assert_eq!(
            names(&four_k.items),
            vec!["US - ESPN 4K", "FR - Joker - 2019 [4K]"]
        );
        // Requests without the new fields still parse.
        let parsed: BrowseRequest =
            serde_json::from_str(r#"{"source_ids":[1],"media_types":[1]}"#).unwrap();
        assert!(parsed.filters.is_empty() && !parsed.include_facets);
        let parsed: GroupedSearchRequest = serde_json::from_str(
            r#"{"query":"x","source_ids":[1],"prefixes":["US"],"quality":["4K"],"event_states":["live","upcoming"],"include_facets":true}"#,
        )
        .unwrap();
        assert_eq!(parsed.filters.prefixes, vec!["US"]);
        assert_eq!(parsed.filters.event_states.len(), 2);
        assert!(parsed.include_facets);
    }

    #[test]
    fn facets_describe_the_unfiltered_result() {
        let _guard = db_test();
        let source_id = seed_variants("facets");
        let conn = sql::get_conn().unwrap();
        conn.execute(
            "INSERT INTO groups (name, source_id, media_type) VALUES ('VOD | EN', ?, 1)",
            params![source_id],
        )
        .unwrap();
        let english = conn.last_insert_rowid();
        conn.execute(
            "UPDATE channels SET group_id = ?1 WHERE source_id = ?2 AND name LIKE 'EN - %'",
            params![english, source_id],
        )
        .unwrap();
        drop(conn);

        let page = browse(BrowseRequest {
            include_facets: true,
            ..browse_request(source_id, &[1])
        })
        .unwrap();
        let facets = page.facets.unwrap();
        assert_eq!(
            facets
                .prefixes
                .iter()
                .map(|p| (p.prefix.as_str(), p.count))
                .collect::<Vec<_>>(),
            vec![("EN", 3), ("FR", 1)]
        );
        assert_eq!(
            facets
                .categories
                .iter()
                .map(|c| (c.id, c.name.as_str(), c.count))
                .collect::<Vec<_>>(),
            vec![(english, "VOD | EN", 3)]
        );
        assert!(facets.has_4k);
        // Off by default.
        assert!(
            browse(browse_request(source_id, &[1]))
                .unwrap()
                .facets
                .is_none()
        );

        // The chips do not shrink when one of them is applied.
        let narrowed = browse(BrowseRequest {
            include_facets: true,
            group_id: Some(english),
            filters: ItemFilters {
                prefixes: vec!["EN".to_string()],
                ..ItemFilters::default()
            },
            ..browse_request(source_id, &[1])
        })
        .unwrap();
        assert_eq!(narrowed.total, Some(3));
        assert_eq!(narrowed.facets.unwrap().prefixes.len(), 2);

        // Live rows of this catalog: US x3, LAT x1; one of them is 4K.
        let live = browse(BrowseRequest {
            include_facets: true,
            ..browse_request(source_id, &[0])
        })
        .unwrap()
        .facets
        .unwrap();
        assert_eq!(
            live.prefixes
                .iter()
                .map(|p| (p.prefix.as_str(), p.count))
                .collect::<Vec<_>>(),
            vec![("US", 3), ("LAT", 1)]
        );
        assert!(live.has_4k && live.categories.is_empty());

        // Search results get them the same way, per scope.
        let result = search_grouped(GroupedSearchRequest {
            include_facets: true,
            scope: Some(1),
            filters: ItemFilters {
                prefixes: vec!["FR".to_string()],
                ..ItemFilters::default()
            },
            ..request(source_id, "joker")
        })
        .unwrap();
        assert_eq!(result.groups[0].total, 1);
        let facets = result.facets.unwrap();
        assert_eq!(
            facets
                .prefixes
                .iter()
                .map(|p| (p.prefix.as_str(), p.count))
                .collect::<Vec<_>>(),
            vec![("EN", 2), ("FR", 1)]
        );
        assert!(facets.has_4k);
        assert_eq!(facets.categories[0].count, 2);
        assert!(
            search_grouped(request(source_id, "joker"))
                .unwrap()
                .facets
                .is_none()
        );
        let json = serde_json::to_value(&facets).unwrap();
        assert_eq!(json["prefixes"][0]["prefix"], "EN");
        assert_eq!(json["categories"][0]["name"], "VOD | EN");
        assert_eq!(json["has_4k"], true);
    }

    /// Manual timing against a COPY of a real database, clock at
    /// `REPORT_TIME`:
    /// `OPEN_TV_TEST_DB=/path/to/COPY.sqlite cargo test verify_live_now_real_copy -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn verify_live_now_real_copy() {
        let Some(source_ids) = real_copy_sources() else {
            return;
        };
        sql::set_test_now(REPORT_TIME);
        let base = EventsRequest {
            source_ids: source_ids.clone(),
            ..events_request(0)
        };
        for (label, request) in [
            ("default (live + 12 h)", base.clone()),
            (
                "live only, feeds",
                EventsRequest {
                    states: vec![EventStateFilter::Live],
                    collapse_variants: false,
                    ..base.clone()
                },
            ),
            (
                "family NBA GAME",
                EventsRequest {
                    family: Some("NBA GAME".to_string()),
                    ..base.clone()
                },
            ),
            (
                "upcoming, 7 days",
                EventsRequest {
                    states: vec![EventStateFilter::Upcoming],
                    upcoming_hours: Some(168),
                    ..base.clone()
                },
            ),
        ] {
            let mut page = None;
            let ms = median_ms(|| page = Some(list_events(request.clone()).unwrap()));
            let page = page.unwrap();
            println!(
                "list_events {label}: {ms:.2} ms, total {}, first {:?}, families {:?}",
                page.total,
                page.items.iter().take(6).map(tag).collect::<Vec<_>>(),
                page.families
                    .iter()
                    .take(8)
                    .map(|f| format!("{} {}/{}", f.name, f.live, f.upcoming))
                    .collect::<Vec<_>>()
            );
        }
        // Facets and filters on search and browse.
        for query in ["warriors", "espn", "the", "sport"] {
            let plain = GroupedSearchRequest {
                query: query.to_string(),
                source_ids: source_ids.clone(),
                scope: None,
                limit: None,
                collapse_variants: true,
                filters: ItemFilters::default(),
                include_facets: false,
            };
            let with_facets = GroupedSearchRequest {
                include_facets: true,
                ..plain.clone()
            };
            let filtered = GroupedSearchRequest {
                filters: ItemFilters {
                    prefixes: vec!["US".to_string()],
                    quality: vec!["4K".to_string(), "FHD".to_string()],
                    event_states: Vec::new(),
                },
                ..plain.clone()
            };
            let plain_ms = median_ms(|| drop(search_grouped(plain.clone()).unwrap()));
            let mut result = None;
            let facets_ms =
                median_ms(|| result = Some(search_grouped(with_facets.clone()).unwrap()));
            let mut narrowed = None;
            let filtered_ms =
                median_ms(|| narrowed = Some(search_grouped(filtered.clone()).unwrap()));
            let facets = result.unwrap().facets.unwrap();
            println!(
                "search_grouped {query:?}: plain {plain_ms:.2} ms, with facets {facets_ms:.2} ms, filtered US+4K/FHD {filtered_ms:.2} ms (totals {:?}); prefixes {:?}, categories {:?}, has_4k {}",
                narrowed
                    .unwrap()
                    .groups
                    .iter()
                    .map(|g| g.total)
                    .collect::<Vec<_>>(),
                facets
                    .prefixes
                    .iter()
                    .take(5)
                    .map(|p| format!("{} {}", p.prefix, p.count))
                    .collect::<Vec<_>>(),
                facets
                    .categories
                    .iter()
                    .take(3)
                    .map(|c| format!("{} {}", c.name, c.count))
                    .collect::<Vec<_>>(),
                facets.has_4k
            );
        }
        for (label, media_type) in [("live", 0u8), ("movies", 1), ("series", 2)] {
            let plain = BrowseRequest {
                source_ids: source_ids.clone(),
                collapse_variants: true,
                ..browse_request(0, &[media_type])
            };
            let with_facets = BrowseRequest {
                include_facets: true,
                ..plain.clone()
            };
            let filtered = BrowseRequest {
                filters: ItemFilters {
                    prefixes: vec!["US".to_string(), "EN".to_string()],
                    ..ItemFilters::default()
                },
                ..plain.clone()
            };
            let live_now = BrowseRequest {
                filters: ItemFilters {
                    event_states: vec![EventStateFilter::Live],
                    ..ItemFilters::default()
                },
                ..plain.clone()
            };
            let plain_ms = median_ms(|| drop(browse(plain.clone()).unwrap()));
            let mut page = None;
            let facets_ms = median_ms(|| page = Some(browse(with_facets.clone()).unwrap()));
            let mut narrowed = None;
            let filtered_ms = median_ms(|| narrowed = Some(browse(filtered.clone()).unwrap()));
            let mut live = None;
            let live_ms = median_ms(|| live = Some(browse(live_now.clone()).unwrap()));
            let facets = page.unwrap().facets.unwrap();
            println!(
                "browse {label} collapsed: plain {plain_ms:.2} ms, with facets {facets_ms:.2} ms, prefix US/EN {filtered_ms:.2} ms (total {:?}), event_states live {live_ms:.2} ms (total {:?}); prefixes {:?}, categories {:?}, has_4k {}",
                narrowed.unwrap().total,
                live.unwrap().total,
                facets
                    .prefixes
                    .iter()
                    .take(5)
                    .map(|p| format!("{} {}", p.prefix, p.count))
                    .collect::<Vec<_>>(),
                facets
                    .categories
                    .iter()
                    .take(3)
                    .map(|c| format!("{} {}", c.name, c.count))
                    .collect::<Vec<_>>(),
                facets.has_4k
            );
        }
        sql::set_test_now(0);
    }

    use crate::live_prefs::{
        self, FollowableRequest, LivePreferences, SuggestRequest, set_live_preferences,
    };

    /// Restores "no preferences, no history" when a test ends, so the shared
    /// test database does not leak personal ranking into other tests.
    struct PersonalState(i64);

    impl Drop for PersonalState {
        fn drop(&mut self) {
            let _ = set_live_preferences(LivePreferences::default());
            if let Ok(conn) = sql::get_conn() {
                let _ = conn.execute(
                    "DELETE FROM watch_events WHERE source_id = ?",
                    params![self.0],
                );
            }
            sql::set_test_now(0);
        }
    }

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|v| v.to_string()).collect()
    }

    /// A Saturday night with several things on, imported at `REPORT_TIME`.
    fn seed_evening(source_name: &str) -> i64 {
        sql::set_test_now(REPORT_TIME);
        let source_id = crate::sql::test_sql::test_source(source_name);
        let names = [
            // Live at 9:05 PM ET.
            "US - NBA GAME 09 : GOLDEN STATE WARRIORS @ LA CLIPPERS NOV 29 – 8:30 PM ET / NOV 30 – 1:30 AM UK",
            "US - NBA GAME 17 : WARRIORS @ LA CLIPPERS (LA CLIPPERS IN-ARENA) NOV 29 – 8:30 PM ET / NOV 30 – 1:30 AM UK",
            "US - ESPN+ 100 : HAWKS @ KNICKS NOV 29 – 8:45 PM ET / NOV 30 – 1:45 AM UK",
            "US - PEACOCK 12 : BULLS @ HEAT NOV 29 – 8:00 PM ET / NOV 30 – 1:00 AM UK",
            "CA - TSN+ 24 : NBA ON TSN: BULLS @ HEAT NOV 29 – 8:00 PM ET / NOV 30 – 1:00 AM UK",
            "SE - DAZN PPV 5 : MALMO @ AIK NOV 30 – 02:00 AM CET",
            // Later tonight and tomorrow morning.
            "US - UFC 03 : BFL 89 – NOV 29 – 11:00 PM ET / NOV 30 – 04:00 AM UK",
            "US - ESPN+ 471 : WARRIORS @ KINGS NOV 30 – 1:00 AM ET / 6:00 AM UK",
            "UK - PDC DARTS 1 : SMITH VS PRICE NOV 30 – 12:00 PM UK",
            // Permanent channels and an empty slot.
            "US - NBA TEAMS - GOLDEN STATE WARRIORS FHD",
            "US - ESPN HD",
            "LAT - ESPN HD",
            "US - NBA GAME 11 :",
        ];
        sql::do_tx(|tx| {
            for (i, name) in names.iter().enumerate() {
                let url = format!("http://example.invalid/{source_name}/{i}.ts");
                sql::insert_channel(
                    tx,
                    crate::sql::test_sql::test_channel(name, &url, source_id, 0),
                )?;
            }
            sql::analyze(tx)
        })
        .unwrap();
        source_id
    }

    fn watched(source_id: i64, name: &str, days_ago: i64, secs: i64, kind: i64) {
        sql::get_conn()
            .unwrap()
            .execute(
                "INSERT INTO watch_events (source_id, kind, item_key, name, started_at, local_slot, watched_secs) VALUES (?1, ?5, 'n:' || ?2, ?2, ?3, 0, ?4)",
                params![source_id, name, REPORT_TIME - days_ago * 24 * HOUR, secs, kind],
            )
            .unwrap();
    }

    fn with_reasons(items: &[Item]) -> Vec<(String, Option<String>)> {
        items
            .iter()
            .map(|item| {
                let slot = item
                    .event
                    .as_ref()
                    .map(|e| e.slot.clone())
                    .unwrap_or_default();
                let reason = item.reason.map(|kind| {
                    let kind = serde_json::to_value(kind).unwrap();
                    match &item.reason_name {
                        Some(name) => format!("{}:{name}", kind.as_str().unwrap()),
                        None => kind.as_str().unwrap().to_string(),
                    }
                });
                (slot, reason)
            })
            .collect()
    }

    fn pairs(list: &[(&str, Option<&str>)]) -> Vec<(String, Option<String>)> {
        list.iter()
            .map(|(slot, reason)| (slot.to_string(), reason.map(str::to_string)))
            .collect()
    }

    #[test]
    fn live_preferences_are_stored_and_read_back() {
        let _guard = db_test();
        let _reset = PersonalState(0);
        assert_eq!(
            live_prefs::get_live_preferences().unwrap(),
            LivePreferences::default()
        );
        let stored = set_live_preferences(LivePreferences {
            preferred_prefixes: strings(&["us", " uk "]),
            followed_families: strings(&["NBA GAME"]),
            followed_teams: strings(&["Knicks", "knicks"]),
        })
        .unwrap();
        assert_eq!(stored.preferred_prefixes, strings(&["US", "UK"]));
        assert_eq!(stored.followed_teams, strings(&["Knicks"]));
        assert_eq!(live_prefs::get_live_preferences().unwrap(), stored);
        // The app settings do not see (or lose) the extra key.
        crate::settings::get_settings().unwrap();
        let json = serde_json::to_value(&stored).unwrap();
        assert_eq!(json["preferred_prefixes"][1], "UK");
        assert_eq!(json["followed_families"][0], "NBA GAME");
    }

    #[test]
    fn list_events_without_preferences_is_ordered_by_time() {
        let _guard = db_test();
        let source_id = seed_evening("personal-none");
        let _reset = PersonalState(source_id);
        // Big-event proxy off: live by most recent start, upcoming by start.
        let plain = list_events(EventsRequest {
            big_events: false,
            ..events_request(source_id)
        })
        .unwrap();
        assert_eq!(
            with_reasons(&plain.items),
            pairs(&[
                ("ESPN+ 100", None),   // 8:45
                ("NBA GAME 09", None), // 8:30
                ("TSN+ 24", None),     // 8:00, by key
                ("DAZN PPV 5", None),
                ("PEACOCK 12", None),
                ("UFC 03", None),      // 11:00 PM
                ("ESPN+ 471", None),   // 1:00 AM
                ("PDC DARTS 1", None), // 7:00 AM ET
            ])
        );
        // Same with personalisation off as well.
        let off = list_events(EventsRequest {
            big_events: false,
            personalise: false,
            ..events_request(source_id)
        })
        .unwrap();
        assert_eq!(with_reasons(&off.items), with_reasons(&plain.items));

        // Proxy on (the default): the game with two feeds and the fixture
        // two services carry move ahead of single-feed events.
        let proxied = list_events(events_request(source_id)).unwrap();
        assert_eq!(
            with_reasons(&proxied.items),
            pairs(&[
                ("NBA GAME 09", Some("big_event")),
                ("TSN+ 24", Some("big_event")),
                ("PEACOCK 12", Some("big_event")),
                ("ESPN+ 100", None),
                ("DAZN PPV 5", None),
                ("UFC 03", None),
                ("ESPN+ 471", None),
                ("PDC DARTS 1", None),
            ])
        );
        assert_eq!(proxied.total, plain.total);
        // Nothing followed or learned: the chips are busiest first even
        // with personalisation on.
        assert_eq!(
            proxied
                .families
                .iter()
                .map(|f| f.name.as_str())
                .collect::<Vec<_>>(),
            vec![
                "ESPN+",
                "DAZN PPV",
                "NBA GAME",
                "PEACOCK",
                "TSN+",
                "PDC DARTS",
                "UFC"
            ]
        );
        assert_eq!(proxied.families, plain.families);
        let json = serde_json::to_value(&proxied.items[0]).unwrap();
        assert_eq!(json["reason"], "big_event");
        assert!(json.get("reason_name").is_none());
        assert!(
            serde_json::to_value(&proxied.items[3])
                .unwrap()
                .get("reason")
                .is_none()
        );
    }

    #[test]
    fn list_events_puts_followed_and_watched_things_first() {
        let _guard = db_test();
        let source_id = seed_evening("personal-follow");
        let _reset = PersonalState(source_id);
        set_live_preferences(LivePreferences {
            preferred_prefixes: strings(&["SE"]),
            followed_families: strings(&["ufc"]),
            followed_teams: strings(&["Knicks"]),
        })
        .unwrap();
        // The user has been watching darts; one play was only zapping and
        // one was a movie.
        watched(
            source_id,
            "UK - PDC DARTS 2 : WRIGHT VS CLAYTON NOV 27 – 7:00 PM UK",
            2,
            3600,
            0,
        );
        watched(
            source_id,
            "CA - TSN+ 9 : CURLING NOV 28 – 7:00 PM ET",
            1,
            20,
            0,
        );
        watched(source_id, "EN - Heat - 1995", 1, 7000, 1);

        let page = list_events(events_request(source_id)).unwrap();
        assert_eq!(
            with_reasons(&page.items),
            pairs(&[
                // Live.
                ("ESPN+ 100", Some("team:Knicks")),
                ("DAZN PPV 5", Some("country:SE")),
                ("NBA GAME 09", Some("big_event")),
                ("TSN+ 24", Some("big_event")),
                ("PEACOCK 12", Some("big_event")),
                // Upcoming: never ahead of live, whatever the reason.
                ("UFC 03", Some("family:ufc")),
                ("PDC DARTS 1", Some("history:PDC DARTS")),
                ("ESPN+ 471", None),
            ])
        );
        assert_eq!(page.total, 8);
        let json = serde_json::to_value(&page.items[0]).unwrap();
        assert_eq!(
            (json["reason"].as_str(), json["reason_name"].as_str()),
            (Some("team"), Some("Knicks"))
        );

        // The chips follow the same preferences: UFC is followed, ESPN+
        // carries the followed team's game, PDC DARTS is learned from the
        // history; the rest by live count, then upcoming, then name.
        let chips = |page: &EventsPage| -> Vec<String> {
            page.families
                .iter()
                .map(|f| format!("{} {}/{}", f.name, f.live, f.upcoming))
                .collect()
        };
        assert_eq!(
            chips(&page),
            vec![
                "UFC 0/1",
                "ESPN+ 1/1",
                "PDC DARTS 0/1",
                "DAZN PPV 1/0",
                "NBA GAME 1/0",
                "PEACOCK 1/0",
                "TSN+ 1/0",
            ]
        );
        // Narrowing to one family does not reorder the chips.
        let narrowed = list_events(EventsRequest {
            family: Some("ESPN+".to_string()),
            ..events_request(source_id)
        })
        .unwrap();
        assert_eq!(chips(&narrowed), chips(&page));

        // Personalisation off: back to proxy + time.
        let off = list_events(EventsRequest {
            personalise: false,
            ..events_request(source_id)
        })
        .unwrap();
        // ... and the chips are simply busiest first.
        assert_eq!(
            chips(&off),
            vec![
                "ESPN+ 1/1",
                "DAZN PPV 1/0",
                "NBA GAME 1/0",
                "PEACOCK 1/0",
                "TSN+ 1/0",
                "PDC DARTS 0/1",
                "UFC 0/1",
            ]
        );
        assert_eq!(off.items[0].event.as_ref().unwrap().slot, "NBA GAME 09");
        assert_eq!(off.items[0].reason, Some(ReasonKind::BigEvent));
        // Only the preferred country.
        let only = list_events(EventsRequest {
            only_preferred: true,
            ..events_request(source_id)
        })
        .unwrap();
        assert_eq!(
            with_reasons(&only.items),
            pairs(&[("DAZN PPV 5", Some("country:SE"))])
        );
        assert_eq!(only.families.len(), 1);

        // What was learned, as shown to the user.
        let learned = live_prefs::learned(&sql::get_conn().unwrap(), REPORT_TIME).unwrap();
        assert_eq!(
            learned
                .families
                .iter()
                .map(|w| (w.name.as_str(), w.score, w.plays))
                .collect::<Vec<_>>(),
            vec![("PDC DARTS", 100, 1)]
        );
        assert_eq!(
            learned
                .teams
                .iter()
                .map(|w| w.name.as_str())
                .collect::<Vec<_>>(),
            vec!["CLAYTON", "WRIGHT"]
        );
        assert_eq!(
            learned
                .prefixes
                .iter()
                .map(|w| w.name.as_str())
                .collect::<Vec<_>>(),
            vec!["UK"]
        );
        // With no preferred country, the watched one stands in.
        set_live_preferences(LivePreferences::default()).unwrap();
        let habits = list_events(EventsRequest {
            states: vec![EventStateFilter::Upcoming],
            ..events_request(source_id)
        })
        .unwrap();
        assert_eq!(
            with_reasons(&habits.items),
            pairs(&[
                ("PDC DARTS 1", Some("history:PDC DARTS")),
                ("UFC 03", None),
                ("ESPN+ 471", None),
            ])
        );
        // An old habit fades: after three months one play is not enough.
        sql::get_conn()
            .unwrap()
            .execute(
                "UPDATE watch_events SET started_at = started_at - 100 * 86400 WHERE source_id = ?",
                params![source_id],
            )
            .unwrap();
        let faded = list_events(EventsRequest {
            states: vec![EventStateFilter::Upcoming],
            ..events_request(source_id)
        })
        .unwrap();
        assert_eq!(faded.items[0].event.as_ref().unwrap().slot, "UFC 03");
        assert!(faded.items.iter().all(|i| i.reason.is_none()));
    }

    #[test]
    fn preferences_break_ties_in_text_search_without_hiding_anything() {
        let _guard = db_test();
        let source_id = seed_evening("personal-search");
        let _reset = PersonalState(source_id);
        let espn = |collapse: bool| live_group(source_id, "espn", collapse);
        // No preferences: provider order among the equally exact names.
        assert_eq!(
            short(&espn(false).items),
            vec!["US - ESPN HD", "LAT - ESPN HD", "ESPN+ 100", "ESPN+ 471"]
        );
        let warriors_before = short(&live_group(source_id, "warriors", false).items);
        assert_eq!(
            warriors_before,
            vec![
                "NBA GAME 09",
                "NBA GAME 17",
                "ESPN+ 471",
                "US - NBA TEAMS - GOLDEN STATE WARRIORS FHD"
            ]
        );

        set_live_preferences(LivePreferences {
            preferred_prefixes: strings(&["LAT"]),
            followed_families: strings(&[]),
            followed_teams: strings(&["Kings"]),
        })
        .unwrap();
        // Equal relevance: the preferred country first. Nothing is hidden
        // and the better matches still lead.
        let after = espn(false);
        assert_eq!(
            short(&after.items),
            vec!["LAT - ESPN HD", "US - ESPN HD", "ESPN+ 100", "ESPN+ 471"]
        );
        assert_eq!(after.total, 4);
        // "warriors": live still first; the followed team does not lift an
        // upcoming game over a live one.
        assert_eq!(
            short(&live_group(source_id, "warriors", false).items),
            warriors_before
        );
        // Events of the same state: the followed team first. "nba game":
        // both upcoming... here both are live, so use a later clock.
        set_live_preferences(LivePreferences {
            preferred_prefixes: strings(&[]),
            followed_families: strings(&[]),
            followed_teams: strings(&["Price"]),
        })
        .unwrap();
        let upcoming = |query: &str| {
            search_grouped(GroupedSearchRequest {
                scope: Some(0),
                limit: Some(50),
                filters: ItemFilters {
                    event_states: vec![EventStateFilter::Upcoming],
                    ..ItemFilters::default()
                },
                ..request(source_id, query)
            })
            .unwrap()
            .groups
            .remove(0)
        };
        // Every upcoming event of the catalog matches "nov": by start time,
        // except that the followed player's match comes first.
        assert_eq!(
            short(&upcoming("nov").items),
            vec!["PDC DARTS 1", "UFC 03", "ESPN+ 471"]
        );
        set_live_preferences(LivePreferences::default()).unwrap();
        assert_eq!(
            short(&upcoming("nov").items),
            vec!["UFC 03", "ESPN+ 471", "PDC DARTS 1"]
        );
        // The existing search command follows the same rule.
        set_live_preferences(LivePreferences {
            preferred_prefixes: strings(&["LAT"]),
            ..LivePreferences::default()
        })
        .unwrap();
        let legacy: Vec<String> = sql::search(crate::types::Filters {
            query: Some("espn".to_string()),
            source_ids: vec![source_id],
            media_types: Some(vec![0]),
            view_type: view_type::ALL,
            page: 1,
            series_id: None,
            group_id: None,
            use_keywords: false,
            sort: sort_type::PROVIDER,
            season: None,
        })
        .unwrap()
        .into_iter()
        .map(|c| c.name)
        .take(2)
        .collect();
        assert_eq!(legacy, vec!["LAT - ESPN HD", "US - ESPN HD"]);
    }

    #[test]
    fn suggestions_and_followables_come_from_the_catalog() {
        let _guard = db_test();
        let source_id = seed_evening("personal-suggest");
        let _reset = PersonalState(source_id);
        let suggestions = live_prefs::suggest_live_preferences(SuggestRequest {
            source_ids: vec![source_id],
            country: Some("en-US".to_string()),
        })
        .unwrap();
        assert_eq!(suggestions.country_prefixes, strings(&["US"]));
        assert_eq!(
            suggestions
                .prefixes
                .iter()
                .map(|p| (p.prefix.as_str(), p.channels, p.events))
                .collect::<Vec<_>>(),
            vec![
                ("US", 9, 5),
                ("CA", 1, 1),
                ("LAT", 1, 0),
                ("SE", 1, 1),
                ("UK", 1, 1)
            ]
        );
        // US families by events in the stored schedule; the two NBA feeds
        // are one event.
        assert_eq!(
            suggestions
                .families
                .iter()
                .map(|f| (f.name.as_str(), f.events, f.live, f.upcoming))
                .collect::<Vec<_>>(),
            vec![
                ("ESPN+", 2, 1, 1),
                ("NBA GAME", 1, 1, 0),
                ("PEACOCK", 1, 1, 0),
                ("UFC", 1, 0, 1)
            ]
        );
        assert!(suggestions.learned.families.is_empty());
        assert_eq!(suggestions.preferences, LivePreferences::default());
        // A country the catalog does not have, and none given: all families.
        for country in [Some("JP".to_string()), None] {
            let all = live_prefs::suggest_live_preferences(SuggestRequest {
                source_ids: vec![source_id],
                country,
            })
            .unwrap();
            assert!(all.country_prefixes.is_empty());
            assert_eq!(all.families.len(), 7);
        }
        // The United Kingdom is spelled UK in the catalog.
        let uk = live_prefs::suggest_live_preferences(SuggestRequest {
            source_ids: vec![source_id],
            country: Some("GB".to_string()),
        })
        .unwrap();
        assert_eq!(uk.country_prefixes, strings(&["UK"]));
        assert_eq!(
            uk.families
                .iter()
                .map(|f| f.name.as_str())
                .collect::<Vec<_>>(),
            vec!["PDC DARTS"]
        );

        let followable = |prefixes: &[&str], query: Option<&str>| {
            live_prefs::list_followable(FollowableRequest {
                source_ids: vec![source_id],
                prefixes: strings(prefixes),
                team_query: query.map(str::to_string),
                limit: None,
            })
            .unwrap()
        };
        let all = followable(&[], None);
        assert_eq!(all.prefixes.len(), 5);
        assert_eq!(all.families.len(), 7);
        let team = |name: &str| all.teams.iter().find(|t| t.name == name).cloned().unwrap();
        // Teams with upcoming events first; the Kings game has not started.
        assert_eq!(all.teams[0].upcoming, 1);
        assert_eq!((team("KINGS").upcoming, team("KINGS").channels), (1, 0));
        assert_eq!((team("WARRIORS").upcoming, team("KNICKS").upcoming), (1, 0));
        assert_eq!(
            (
                team("GOLDEN STATE WARRIORS").upcoming,
                team("GOLDEN STATE WARRIORS").channels
            ),
            (0, 1)
        );
        // Type-ahead: every word starts a word of the name.
        let typed = followable(&[], Some("war"));
        assert_eq!(
            typed
                .teams
                .iter()
                .map(|t| t.name.as_str())
                .collect::<Vec<_>>(),
            vec!["WARRIORS", "GOLDEN STATE WARRIORS"]
        );
        assert_eq!(followable(&[], Some("state gold")).teams.len(), 1);
        assert!(followable(&[], Some("zzq")).teams.is_empty());
        // Narrowed to one country: its families and teams, all prefixes.
        let uk = followable(&["uk"], None);
        assert_eq!(uk.prefixes.len(), 5);
        assert_eq!(
            uk.families
                .iter()
                .map(|f| f.name.as_str())
                .collect::<Vec<_>>(),
            vec!["PDC DARTS"]
        );
        assert_eq!(
            uk.teams.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(),
            vec!["PRICE", "SMITH"]
        );
        let json = serde_json::to_value(&typed).unwrap();
        assert_eq!(json["teams"][0]["name"], "WARRIORS");
        assert_eq!(json["teams"][0]["upcoming"], 1);
        assert!(json["families"][0]["events"].is_u64());
    }

    /// Manual: personal ranking on a COPY of a real database, clock at
    /// `REPORT_TIME`, with a sample preference set and synthetic history.
    /// `OPEN_TV_TEST_DB=/path/to/COPY.sqlite cargo test verify_personal_real_copy -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn verify_personal_real_copy() {
        let Some(source_ids) = real_copy_sources() else {
            return;
        };
        let _reset = PersonalState(source_ids[0]);
        sql::set_test_now(REPORT_TIME);
        let legacy = |query: &str| {
            let filters = crate::types::Filters {
                query: Some(query.to_string()),
                source_ids: source_ids.clone(),
                media_types: Some(vec![0, 1, 2]),
                view_type: view_type::ALL,
                page: 1,
                series_id: None,
                group_id: None,
                use_keywords: false,
                sort: sort_type::PROVIDER,
                season: None,
            };
            let mut rows = Vec::new();
            let ms = median_ms(|| rows = sql::search(filters.clone()).unwrap());
            (
                ms,
                rows.iter()
                    .take(10)
                    .map(|c| tag(&Item::from_channel(c.clone(), 1, (None, None))))
                    .collect::<Vec<_>>(),
            )
        };
        let events = |request: EventsRequest| {
            let mut page = None;
            let ms = median_ms(|| page = Some(list_events(request.clone()).unwrap()));
            let page = page.unwrap();
            (
                ms,
                page.total,
                page.items
                    .iter()
                    .take(10)
                    .map(|i| {
                        format!(
                            "{} <{}{}>",
                            tag(i),
                            i.reason
                                .map(|k| serde_json::to_value(k)
                                    .unwrap()
                                    .as_str()
                                    .unwrap()
                                    .to_string())
                                .unwrap_or_default(),
                            i.reason_name
                                .as_ref()
                                .map(|n| format!(":{n}"))
                                .unwrap_or_default()
                        )
                    })
                    .collect::<Vec<_>>(),
            )
        };
        let base = EventsRequest {
            source_ids: source_ids.clone(),
            ..events_request(0)
        };
        let queries = ["nba", "warriors", "football", "sport"];
        for query in queries {
            let (ms, rows) = legacy(query);
            println!(
                "BEFORE search {query:?} ({ms:.2} ms): {}",
                rows.join(" || ")
            );
        }
        let (ms, total, rows) = events(EventsRequest {
            big_events: false,
            ..base.clone()
        });
        println!(
            "BEFORE list_events, proxy off ({ms:.2} ms, total {total}): {}",
            rows.join(" || ")
        );
        let (ms, total, rows) = events(base.clone());
        println!(
            "BEFORE list_events, proxy on ({ms:.2} ms, total {total}): {}",
            rows.join(" || ")
        );

        // A sample user: follows the NBA and two teams, prefers the US and
        // the UK, and has been watching hockey on ESPN+ and Sky Sports.
        set_live_preferences(LivePreferences {
            preferred_prefixes: strings(&["US", "UK"]),
            followed_families: strings(&["NBA GAME"]),
            followed_teams: strings(&["Warriors", "Arsenal"]),
        })
        .unwrap();
        let conn = sql::get_conn().unwrap();
        let watched_names: Vec<String> = conn
            .prepare(
                "SELECT name FROM channels WHERE media_type = 0 AND (name LIKE 'US - ESPN+ % : HOCKEY%' OR name LIKE 'UK - SKY SPORTS%' OR name LIKE 'US - NHL%') LIMIT 400",
            )
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        for (i, name) in watched_names.iter().enumerate() {
            conn.execute(
                "INSERT INTO watch_events (source_id, kind, item_key, name, started_at, local_slot, watched_secs) VALUES (?1, 0, 'n:' || ?2, ?2, ?3, 0, 1800)",
                params![source_ids[0], name, REPORT_TIME - (i as i64 % 60) * 24 * HOUR - 3600],
            )
            .unwrap();
        }
        // Plus a year of other viewing, to size the history realistically.
        for i in 0..3000_i64 {
            conn.execute(
                "INSERT INTO watch_events (source_id, kind, item_key, name, started_at, local_slot, watched_secs) SELECT ?1, 0, 'n:' || name, name, ?2, 0, 900 FROM channels WHERE id = ?3 AND media_type = 0",
                params![source_ids[0], REPORT_TIME - (i % 360) * 24 * HOUR - 7200, 1 + (i * 7) % 28000],
            )
            .unwrap();
        }
        let history: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM watch_events WHERE kind = 0",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let started = std::time::Instant::now();
        let learned = live_prefs::learned(&conn, REPORT_TIME).unwrap();
        println!(
            "learned from {history} live plays in {:?}: prefixes {:?}; families {:?}; teams {:?}",
            started.elapsed(),
            learned
                .prefixes
                .iter()
                .take(5)
                .map(|w| format!("{} {}", w.name, w.score))
                .collect::<Vec<_>>(),
            learned
                .families
                .iter()
                .take(5)
                .map(|w| format!("{} {}", w.name, w.score))
                .collect::<Vec<_>>(),
            learned
                .teams
                .iter()
                .take(6)
                .map(|w| format!("{} {}", w.name, w.score))
                .collect::<Vec<_>>(),
        );
        drop(conn);
        for query in queries {
            let (ms, rows) = legacy(query);
            println!("AFTER search {query:?} ({ms:.2} ms): {}", rows.join(" || "));
        }
        let (ms, total, rows) = events(base.clone());
        println!(
            "AFTER list_events ({ms:.2} ms, total {total}): {}",
            rows.join(" || ")
        );
        let (ms, total, rows) = events(EventsRequest {
            only_preferred: true,
            states: vec![EventStateFilter::Upcoming],
            ..base.clone()
        });
        println!(
            "AFTER list_events upcoming, only preferred ({ms:.2} ms, total {total}): {}",
            rows.join(" || ")
        );
        let reasons = list_events(EventsRequest {
            limit: Some(200),
            ..base.clone()
        })
        .unwrap();
        let mut counts = std::collections::BTreeMap::<String, usize>::new();
        for item in &reasons.items {
            let key = item
                .reason
                .map(|k| {
                    serde_json::to_value(k)
                        .unwrap()
                        .as_str()
                        .unwrap()
                        .to_string()
                })
                .unwrap_or_else(|| "none".to_string());
            *counts.entry(key).or_default() += 1;
        }
        println!(
            "reasons across the {} listed events: {counts:?}",
            reasons.items.len()
        );

        let suggest = SuggestRequest {
            source_ids: source_ids.clone(),
            country: Some("en-US".to_string()),
        };
        let mut suggestions = None;
        let ms = median_ms(|| {
            suggestions = Some(live_prefs::suggest_live_preferences(suggest.clone()).unwrap())
        });
        let suggestions = suggestions.unwrap();
        println!(
            "suggest_live_preferences en-US ({ms:.2} ms): country_prefixes {:?}; {} prefixes, top {:?}; families {:?}",
            suggestions.country_prefixes,
            suggestions.prefixes.len(),
            suggestions
                .prefixes
                .iter()
                .take(6)
                .map(|p| format!("{} {}/{}", p.prefix, p.channels, p.events))
                .collect::<Vec<_>>(),
            suggestions
                .families
                .iter()
                .take(8)
                .map(|f| format!(
                    "{} {} ({} live, {} upcoming)",
                    f.name, f.events, f.live, f.upcoming
                ))
                .collect::<Vec<_>>(),
        );
        for (label, prefixes, query) in [
            ("all", vec![], None),
            ("US, 'war'", strings(&["US"]), Some("war")),
            ("all, 'man'", vec![], Some("man")),
        ] {
            let request = FollowableRequest {
                source_ids: source_ids.clone(),
                prefixes,
                team_query: query.map(str::to_string),
                limit: None,
            };
            let mut found = None;
            let ms =
                median_ms(|| found = Some(live_prefs::list_followable(request.clone()).unwrap()));
            let found = found.unwrap();
            println!(
                "list_followable {label} ({ms:.2} ms): {} prefixes, {} families, teams {:?}",
                found.prefixes.len(),
                found.families.len(),
                found
                    .teams
                    .iter()
                    .take(8)
                    .map(|t| format!("{} {}/{}", t.name, t.upcoming, t.channels))
                    .collect::<Vec<_>>(),
            );
        }
    }

    fn letters(page: &BrowsePage) -> Vec<(&str, u64)> {
        page.letter_offsets
            .as_ref()
            .unwrap()
            .iter()
            .map(|l| (l.letter.as_str(), l.offset))
            .collect()
    }

    /// Every reported offset must be the first row of its letter: the row
    /// there has that initial and the row before it does not.
    fn assert_offsets_point_at_first_rows(request: &BrowseRequest) -> usize {
        let page = browse(BrowseRequest {
            include_letter_offsets: true,
            limit: Some(1),
            ..request.clone()
        })
        .unwrap();
        let offsets = page.letter_offsets.unwrap();
        let initial_at = |offset: u64| {
            browse(BrowseRequest {
                offset,
                limit: Some(1),
                include_total: false,
                ..request.clone()
            })
            .unwrap()
            .items
            .first()
            .map(|item| {
                initial_letter(
                    item.channel
                        .name
                        .chars()
                        .next()
                        .map(String::from)
                        .as_deref(),
                )
            })
        };
        for entry in &offsets {
            assert_eq!(
                initial_at(entry.offset),
                Some(entry.letter.clone()),
                "{entry:?}"
            );
            if entry.offset > 0 {
                let before = initial_at(entry.offset - 1).unwrap();
                assert_ne!(
                    before, entry.letter,
                    "{entry:?} is not the first row of its letter"
                );
            }
        }
        assert!(
            offsets
                .windows(2)
                .all(|pair| pair[0].offset < pair[1].offset)
        );
        offsets.len()
    }

    #[test]
    fn letter_offsets_follow_the_sort_key() {
        let _guard = db_test();
        let source_id = crate::sql::test_sql::test_source("letters");
        let names = [
            "Zulu",
            "éclair",
            "Alpha",
            "alpha two",
            "9 Lives",
            "#hash",
            "Ärger",
            " leading space",
            "Ωmega",
            "Beta",
            "EN - Prefixed",
        ];
        sql::do_tx(|tx| {
            for (i, name) in names.iter().enumerate() {
                let url = format!("http://example.invalid/letters/{i}.mkv");
                sql::insert_channel(
                    tx,
                    crate::sql::test_sql::test_channel(name, &url, source_id, 1),
                )?;
            }
            sql::analyze(tx)
        })
        .unwrap();
        let by_name = |sort: u8| BrowseRequest {
            sort,
            include_letter_offsets: true,
            ..browse_request(source_id, &[1])
        };
        let page = browse(by_name(sort_type::ALPHABETICAL_ASC)).unwrap();
        // Stored names are sorted byte by byte: space, symbols and digits,
        // then A-Z, then a-z, then accented and non-Latin letters.
        assert_eq!(
            names_of(&page),
            vec![
                " leading space",
                "#hash",
                "9 Lives",
                "Alpha",
                "Beta",
                "EN - Prefixed",
                "Zulu",
                "alpha two",
                "Ärger",
                "éclair",
                "Ωmega"
            ]
        );
        // Each letter points at its first appearance; "a" and "Ä" fold to A,
        // which already appeared, and "é" folds to E.
        assert_eq!(
            letters(&page),
            vec![("#", 0), ("A", 3), ("B", 4), ("E", 5), ("Z", 6), ("Ω", 10)]
        );
        // Z to A: the same list reversed, so offsets count from the other end.
        let reversed = browse(by_name(sort_type::ALPHABETICAL_DESC)).unwrap();
        assert_eq!(names_of(&reversed)[0], "Ωmega");
        assert_eq!(
            letters(&reversed),
            vec![("Ω", 0), ("E", 1), ("A", 2), ("Z", 4), ("B", 6), ("#", 8)]
        );
        for sort in [sort_type::ALPHABETICAL_ASC, sort_type::ALPHABETICAL_DESC] {
            assert_offsets_point_at_first_rows(&by_name(sort));
        }

        // Only with the flag, and only for name-sorted listings.
        assert!(
            browse(BrowseRequest {
                include_letter_offsets: false,
                ..by_name(sort_type::ALPHABETICAL_ASC)
            })
            .unwrap()
            .letter_offsets
            .is_none()
        );
        assert!(
            browse(by_name(sort_type::PROVIDER))
                .unwrap()
                .letter_offsets
                .is_none()
        );
        assert!(
            browse(BrowseRequest {
                query: Some("alpha".to_string()),
                ..by_name(sort_type::ALPHABETICAL_ASC)
            })
            .unwrap()
            .letter_offsets
            .is_none()
        );
        assert!(
            browse(BrowseRequest {
                view: view_type::HISTORY,
                ..by_name(sort_type::ALPHABETICAL_ASC)
            })
            .unwrap()
            .letter_offsets
            .is_none()
        );
        // An empty listing has no letters.
        assert_eq!(
            browse(BrowseRequest {
                include_letter_offsets: true,
                sort: sort_type::ALPHABETICAL_ASC,
                ..browse_request(source_id, &[2])
            })
            .unwrap()
            .letter_offsets,
            Some(Vec::new())
        );
        let json = serde_json::to_value(&page).unwrap();
        assert_eq!(json["letter_offsets"][1]["letter"], "A");
        assert_eq!(json["letter_offsets"][1]["offset"], 3);
        let parsed: BrowseRequest = serde_json::from_str(
            r#"{"source_ids":[1],"media_types":[1],"sort":0,"include_letter_offsets":true}"#,
        )
        .unwrap();
        assert!(parsed.include_letter_offsets);
        assert_eq!(initial_letter(None), "#");
        assert_eq!(initial_letter(Some("ß")), "S");
        assert_eq!(initial_letter(Some("д")), "Д");
    }

    fn names_of(page: &BrowsePage) -> Vec<&str> {
        page.items.iter().map(|i| i.channel.name.as_str()).collect()
    }

    #[test]
    fn letter_offsets_respect_collapse_category_and_filters() {
        let _guard = db_test();
        let source_id = seed_variants("letters-collapse");
        let request = |collapse: bool| BrowseRequest {
            sort: sort_type::ALPHABETICAL_ASC,
            include_letter_offsets: true,
            collapse_variants: collapse,
            ..browse_request(source_id, &[0, 1])
        };
        // All rows: ##### ESPN #####, EN x3, FR x1, LAT x1, US x3.
        assert_eq!(
            letters(&browse(request(false)).unwrap()),
            vec![("#", 0), ("E", 1), ("F", 4), ("L", 5), ("U", 6)]
        );
        // One row per title: the French Joker and two US ESPN forms fold away.
        let collapsed = browse(request(true)).unwrap();
        assert_eq!(collapsed.total, Some(6));
        assert_eq!(
            letters(&collapsed),
            vec![("#", 0), ("E", 1), ("L", 4), ("U", 5)]
        );
        // Filtered and collapsed: folded among the rows that remain.
        let french = BrowseRequest {
            filters: ItemFilters {
                prefixes: vec!["FR".to_string(), "US".to_string()],
                ..ItemFilters::default()
            },
            ..request(true)
        };
        assert_eq!(
            letters(&browse(french.clone()).unwrap()),
            vec![("F", 0), ("U", 1)]
        );
        // Inside a category, collapsed or not.
        let conn = sql::get_conn().unwrap();
        conn.execute(
            "INSERT INTO groups (name, source_id, media_type) VALUES ('MIXED', ?, 1)",
            params![source_id],
        )
        .unwrap();
        let group = conn.last_insert_rowid();
        conn.execute(
            "UPDATE channels SET group_id = ?1 WHERE source_id = ?2 AND (name LIKE '%Joker%' OR name LIKE 'US - %')",
            params![group, source_id],
        )
        .unwrap();
        drop(conn);
        let in_category = |collapse: bool| BrowseRequest {
            group_id: Some(group),
            ..request(collapse)
        };
        assert_eq!(
            letters(&browse(in_category(false)).unwrap()),
            vec![("E", 0), ("F", 2), ("U", 3)]
        );
        assert_eq!(
            letters(&browse(in_category(true)).unwrap()),
            vec![("E", 0), ("U", 2)]
        );
        for candidate in [
            request(false),
            request(true),
            french,
            in_category(false),
            in_category(true),
        ] {
            for sort in [sort_type::ALPHABETICAL_ASC, sort_type::ALPHABETICAL_DESC] {
                assert_offsets_point_at_first_rows(&BrowseRequest {
                    sort,
                    ..candidate.clone()
                });
            }
        }
    }

    /// Manual timing against a COPY of a real database:
    /// `OPEN_TV_TEST_DB=/path/to/COPY.sqlite cargo test verify_letters_real_copy -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn verify_letters_real_copy() {
        let Some(source_ids) = real_copy_sources() else {
            return;
        };
        let group_of = |media_type: u8| -> Option<i64> {
            sql::get_conn()
                .unwrap()
                .query_row(
                    "SELECT group_id FROM channels WHERE group_id IS NOT NULL AND media_type = ? GROUP BY 1 ORDER BY COUNT(*) DESC LIMIT 1",
                    params![media_type],
                    |r| r.get(0),
                )
                .unwrap()
        };
        let base = |media_type: u8, collapse: bool| BrowseRequest {
            source_ids: source_ids.clone(),
            sort: sort_type::ALPHABETICAL_ASC,
            collapse_variants: collapse,
            ..browse_request(0, &[media_type])
        };
        let cases: Vec<(&str, BrowseRequest)> = vec![
            ("films, collapsed", base(1, true)),
            ("films, all rows", base(1, false)),
            (
                "films, collapsed, Z-A",
                BrowseRequest {
                    sort: sort_type::ALPHABETICAL_DESC,
                    ..base(1, true)
                },
            ),
            ("series, collapsed", base(2, true)),
            ("live, collapsed", base(0, true)),
            (
                "largest film category, collapsed",
                BrowseRequest {
                    group_id: group_of(1),
                    ..base(1, true)
                },
            ),
            (
                "largest film category, all rows",
                BrowseRequest {
                    group_id: group_of(1),
                    ..base(1, false)
                },
            ),
            (
                "films, collapsed, prefix EN",
                BrowseRequest {
                    filters: ItemFilters {
                        prefixes: vec!["EN".to_string()],
                        ..ItemFilters::default()
                    },
                    ..base(1, true)
                },
            ),
        ];
        for (label, request) in cases {
            let plain_ms = median_ms(|| drop(browse(request.clone()).unwrap()));
            let with_letters = BrowseRequest {
                include_letter_offsets: true,
                ..request.clone()
            };
            let mut page = None;
            let ms = median_ms(|| page = Some(browse(with_letters.clone()).unwrap()));
            let page = page.unwrap();
            let checked = assert_offsets_point_at_first_rows(&request);
            let shown: Vec<String> = page
                .letter_offsets
                .as_ref()
                .unwrap()
                .iter()
                .map(|l| format!("{}@{}", l.letter, l.offset))
                .collect();
            println!(
                "letters {label}: page + total {plain_ms:.2} ms, with letter offsets {ms:.2} ms (+{:.2}), total {:?}, {checked} letters verified: {}",
                ms - plain_ms,
                page.total,
                shown.join(" ")
            );
        }
    }

    /// Films as a provider lists them, to sort by title.
    fn seed_titles(source_name: &str) -> i64 {
        let source_id = crate::sql::test_sql::test_source(source_name);
        let names = [
            "EN - The Matrix - 1999",
            "FR - The Matrix - 1999 [4K]",
            "EN - Zodiac - 2007",
            "EN - A Quiet Place - 2018",
            "FR - Le Mans 66 - 2019",
            "EN - 12 Angry Men - 1957",
            "EN - Élite - 2020",
            "EN - Dune - 2021",
            "EN - Dune - 1984",
            "DE - Das Boot - 1981",
            "EN - Alien - 1979",
            "FR - Amélie - 2001",
            "EN - #Alive - 2020",
        ];
        sql::do_tx(|tx| {
            for (i, name) in names.iter().enumerate() {
                let url = format!("http://example.invalid/{source_name}/{i}.mkv");
                sql::insert_channel(
                    tx,
                    crate::sql::test_sql::test_channel(name, &url, source_id, 1),
                )?;
            }
            sql::analyze(tx)
        })
        .unwrap();
        source_id
    }

    #[test]
    fn browse_sorts_by_title_with_letter_offsets() {
        let _guard = db_test();
        let source_id = seed_titles("title-sort");
        let by_title = |sort: u8| BrowseRequest {
            sort,
            include_letter_offsets: true,
            ..browse_request(source_id, &[1])
        };
        let page = browse(by_title(sort_type::TITLE_ASC)).unwrap();
        assert_eq!(page.total, Some(13));
        // Numbers first, then A to Z by the title without prefix and
        // article, accents folded; same title by year, then id.
        assert_eq!(
            names_of(&page),
            vec![
                "EN - 12 Angry Men - 1957",
                "EN - Alien - 1979",
                "EN - #Alive - 2020",
                "FR - Amélie - 2001",
                "DE - Das Boot - 1981",
                "EN - Dune - 1984",
                "EN - Dune - 2021",
                "EN - Élite - 2020",
                "FR - Le Mans 66 - 2019",
                "EN - The Matrix - 1999",
                "FR - The Matrix - 1999 [4K]",
                "EN - A Quiet Place - 2018",
                "EN - Zodiac - 2007",
            ]
        );
        assert_eq!(
            letters(&page),
            vec![
                ("#", 0),
                ("A", 1),
                ("B", 4),
                ("D", 5),
                ("E", 7),
                ("M", 8),
                ("Q", 11),
                ("Z", 12)
            ]
        );
        // Z to A is the exact reverse, offsets counted from that end.
        let reversed = browse(by_title(sort_type::TITLE_DESC)).unwrap();
        let mut expected: Vec<&str> = names_of(&page);
        expected.reverse();
        assert_eq!(names_of(&reversed), expected);
        assert_eq!(
            letters(&reversed),
            vec![
                ("Z", 0),
                ("Q", 1),
                ("M", 2),
                ("E", 5),
                ("D", 6),
                ("B", 8),
                ("A", 9),
                ("#", 12)
            ]
        );
        // Windows line up with the whole list.
        let window = browse(BrowseRequest {
            offset: 5,
            limit: Some(3),
            include_total: false,
            ..by_title(sort_type::TITLE_ASC)
        })
        .unwrap();
        assert_eq!(names_of(&window), names_of(&page)[5..8]);

        // Collapsed: the two forms of The Matrix are one title.
        let collapsed = BrowseRequest {
            collapse_variants: true,
            ..by_title(sort_type::TITLE_ASC)
        };
        let folded = browse(collapsed.clone()).unwrap();
        assert_eq!(folded.total, Some(12));
        assert_eq!(folded.items[9].channel.name, "EN - The Matrix - 1999");
        assert_eq!(folded.items[9].variant_count, 2);
        assert_eq!(
            letters(&folded),
            vec![
                ("#", 0),
                ("A", 1),
                ("B", 4),
                ("D", 5),
                ("E", 7),
                ("M", 8),
                ("Q", 10),
                ("Z", 11)
            ]
        );
        // Narrowed to a prefix (the prefix index): French titles only, with
        // the French form standing for The Matrix.
        let french = BrowseRequest {
            filters: ItemFilters {
                prefixes: vec!["FR".to_string()],
                ..ItemFilters::default()
            },
            ..collapsed.clone()
        };
        let page = browse(french.clone()).unwrap();
        assert_eq!(page.total, Some(3));
        assert_eq!(
            names_of(&page),
            vec![
                "FR - Amélie - 2001",
                "FR - Le Mans 66 - 2019",
                "FR - The Matrix - 1999 [4K]"
            ]
        );
        assert_eq!(letters(&page), vec![("A", 0), ("M", 1)]);
        // Two prefixes, a quality filter, and provider order with a prefix.
        let two = browse(BrowseRequest {
            filters: ItemFilters {
                prefixes: vec!["FR".to_string(), "DE".to_string()],
                ..ItemFilters::default()
            },
            ..by_title(sort_type::TITLE_ASC)
        })
        .unwrap();
        assert_eq!(
            names_of(&two),
            vec![
                "FR - Amélie - 2001",
                "DE - Das Boot - 1981",
                "FR - Le Mans 66 - 2019",
                "FR - The Matrix - 1999 [4K]"
            ]
        );
        let four_k = browse(BrowseRequest {
            filters: ItemFilters {
                quality: vec!["4K".to_string()],
                ..ItemFilters::default()
            },
            ..by_title(sort_type::TITLE_ASC)
        })
        .unwrap();
        assert_eq!(names_of(&four_k), vec!["FR - The Matrix - 1999 [4K]"]);
        let provider = browse(BrowseRequest {
            sort: sort_type::PROVIDER,
            filters: ItemFilters {
                prefixes: vec!["FR".to_string()],
                ..ItemFilters::default()
            },
            ..browse_request(source_id, &[1])
        })
        .unwrap();
        assert_eq!(
            names_of(&provider),
            vec![
                "FR - The Matrix - 1999 [4K]",
                "FR - Le Mans 66 - 2019",
                "FR - Amélie - 2001"
            ]
        );

        // Inside a category, collapsed or not.
        let conn = sql::get_conn().unwrap();
        conn.execute(
            "INSERT INTO groups (name, source_id, media_type) VALUES ('PICKS', ?, 1)",
            params![source_id],
        )
        .unwrap();
        let group = conn.last_insert_rowid();
        conn.execute(
            "UPDATE channels SET group_id = ?1 WHERE source_id = ?2 AND (name LIKE '%Matrix%' OR name LIKE '%Dune%' OR name LIKE '%Zodiac%')",
            params![group, source_id],
        )
        .unwrap();
        drop(conn);
        let in_category = |collapse: bool| BrowseRequest {
            group_id: Some(group),
            collapse_variants: collapse,
            ..by_title(sort_type::TITLE_ASC)
        };
        let page = browse(in_category(false)).unwrap();
        assert_eq!(page.total, Some(5));
        assert_eq!(letters(&page), vec![("D", 0), ("M", 2), ("Z", 4)]);
        let page = browse(in_category(true)).unwrap();
        assert_eq!(page.total, Some(4));
        assert_eq!(letters(&page), vec![("D", 0), ("M", 2), ("Z", 3)]);

        for candidate in [
            by_title(sort_type::TITLE_ASC),
            collapsed,
            french,
            in_category(false),
            in_category(true),
        ] {
            for sort in [sort_type::TITLE_ASC, sort_type::TITLE_DESC] {
                assert_title_offsets_point_at_first_rows(&BrowseRequest {
                    sort,
                    ..candidate.clone()
                });
            }
        }
        // Favorites can be sorted by title as well; name sorts are untouched.
        sql::get_conn()
            .unwrap()
            .execute(
                "UPDATE channels SET favorite = 1 WHERE source_id = ? AND (name LIKE '%Zodiac%' OR name LIKE '%Alien%')",
                params![source_id],
            )
            .unwrap();
        let favorites = browse(BrowseRequest {
            view: view_type::FAVORITES,
            ..by_title(sort_type::TITLE_DESC)
        })
        .unwrap();
        assert_eq!(
            names_of(&favorites),
            vec!["EN - Zodiac - 2007", "EN - Alien - 1979"]
        );
        let by_name = browse(BrowseRequest {
            sort: sort_type::ALPHABETICAL_ASC,
            ..by_title(sort_type::TITLE_ASC)
        })
        .unwrap();
        assert_eq!(by_name.items[0].channel.name, "DE - Das Boot - 1981");
        assert_eq!(letters(&by_name), vec![("D", 0), ("E", 1), ("F", 10)]);
    }

    /// Like `assert_offsets_point_at_first_rows`, for the title sorts: the
    /// initial is taken from the stored sort key of the row.
    fn assert_title_offsets_point_at_first_rows(request: &BrowseRequest) -> usize {
        let offsets = browse(BrowseRequest {
            include_letter_offsets: true,
            limit: Some(1),
            ..request.clone()
        })
        .unwrap()
        .letter_offsets
        .unwrap();
        let initial_at = |offset: u64| -> Option<String> {
            let id = browse(BrowseRequest {
                offset,
                limit: Some(1),
                include_total: false,
                ..request.clone()
            })
            .unwrap()
            .items
            .first()?
            .channel
            .id?;
            let key: Option<String> = sql::get_conn()
                .unwrap()
                .query_row(
                    "SELECT substr(sort_title, 1, 1) FROM channels WHERE id = ?",
                    params![id],
                    |r| r.get(0),
                )
                .unwrap();
            Some(initial_letter(key.as_deref()))
        };
        for entry in &offsets {
            assert_eq!(
                initial_at(entry.offset),
                Some(entry.letter.clone()),
                "{entry:?}"
            );
            if entry.offset > 0 {
                assert_ne!(
                    initial_at(entry.offset - 1),
                    Some(entry.letter.clone()),
                    "{entry:?} is not the first row of its letter"
                );
            }
        }
        assert!(
            offsets
                .windows(2)
                .all(|pair| pair[0].offset < pair[1].offset)
        );
        offsets.len()
    }

    /// Manual timing against a COPY of a real database:
    /// `OPEN_TV_TEST_DB=/path/to/COPY.sqlite cargo test verify_title_sort_real_copy -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn verify_title_sort_real_copy() {
        let Some(source_ids) = real_copy_sources() else {
            return;
        };
        let group_of = |media_type: u8| -> Option<i64> {
            sql::get_conn()
                .unwrap()
                .query_row(
                    "SELECT group_id FROM channels WHERE group_id IS NOT NULL AND media_type = ? GROUP BY 1 ORDER BY COUNT(*) DESC LIMIT 1",
                    params![media_type],
                    |r| r.get(0),
                )
                .unwrap()
        };
        let base = |media_type: u8, collapse: bool| BrowseRequest {
            source_ids: source_ids.clone(),
            sort: sort_type::TITLE_ASC,
            collapse_variants: collapse,
            ..browse_request(0, &[media_type])
        };
        let with_prefixes = |request: BrowseRequest, prefixes: &[&str]| BrowseRequest {
            filters: ItemFilters {
                prefixes: prefixes.iter().map(|p| p.to_string()).collect(),
                ..ItemFilters::default()
            },
            ..request
        };
        let cases: Vec<(&str, BrowseRequest, u64)> = vec![
            ("films, collapsed", base(1, true), 90_000),
            ("films, all rows", base(1, false), 150_000),
            (
                "films, collapsed, Z-A",
                BrowseRequest {
                    sort: sort_type::TITLE_DESC,
                    ..base(1, true)
                },
                90_000,
            ),
            ("series, collapsed", base(2, true), 25_000),
            ("live, collapsed", base(0, true), 20_000),
            (
                "largest film category, collapsed",
                BrowseRequest {
                    group_id: group_of(1),
                    ..base(1, true)
                },
                7_000,
            ),
            (
                "largest film category, all rows",
                BrowseRequest {
                    group_id: group_of(1),
                    ..base(1, false)
                },
                7_000,
            ),
            (
                "films, collapsed, prefix EN",
                with_prefixes(base(1, true), &["EN"]),
                20_000,
            ),
            (
                "films, all rows, prefix EN",
                with_prefixes(base(1, false), &["EN"]),
                25_000,
            ),
            (
                "films, collapsed, prefixes EN+FR+DE",
                with_prefixes(base(1, true), &["EN", "FR", "DE"]),
                40_000,
            ),
            (
                "films, collapsed, prefix EN, provider order",
                BrowseRequest {
                    sort: sort_type::PROVIDER,
                    ..with_prefixes(base(1, true), &["EN"])
                },
                20_000,
            ),
            (
                "films, collapsed, prefix EN, name order (old index)",
                BrowseRequest {
                    sort: sort_type::ALPHABETICAL_ASC,
                    ..with_prefixes(base(1, true), &["EN"])
                },
                20_000,
            ),
            (
                "live, collapsed, prefixes US+UK",
                with_prefixes(base(0, true), &["US", "UK"]),
                3_000,
            ),
            (
                "series, collapsed, prefix EN",
                with_prefixes(base(2, true), &["EN"]),
                8_000,
            ),
        ];
        for (label, request, deep) in cases {
            let mut page = None;
            let first_ms = median_ms(|| page = Some(browse(request.clone()).unwrap()));
            let page = page.unwrap();
            let deep_request = BrowseRequest {
                offset: deep,
                include_total: false,
                ..request.clone()
            };
            let mut deep_page = None;
            let deep_ms = median_ms(|| deep_page = Some(browse(deep_request.clone()).unwrap()));
            let lettered = BrowseRequest {
                include_letter_offsets: true,
                ..request.clone()
            };
            let mut with_letters = None;
            let letters_ms = median_ms(|| with_letters = Some(browse(lettered.clone()).unwrap()));
            let offsets = with_letters.unwrap().letter_offsets;
            let checked = if matches!(request.sort, sort_type::TITLE_ASC | sort_type::TITLE_DESC) {
                assert_title_offsets_point_at_first_rows(&request)
            } else {
                0
            };
            println!(
                "title {label}: page 1 + total {first_ms:.2} ms (total {:?}), offset {deep} {deep_ms:.2} ms ({} rows), with letters {letters_ms:.2} ms (+{:.2}), {checked} letters verified; first {:?}; deep {:?}; letters {}",
                page.total,
                deep_page.as_ref().unwrap().items.len(),
                letters_ms - first_ms,
                page.items
                    .iter()
                    .take(3)
                    .map(|i| i.channel.name.chars().take(34).collect::<String>())
                    .collect::<Vec<_>>(),
                deep_page.unwrap().items.first().map(|i| i
                    .channel
                    .name
                    .chars()
                    .take(34)
                    .collect::<String>()),
                offsets
                    .unwrap_or_default()
                    .iter()
                    .map(|l| format!("{}@{}", l.letter, l.offset))
                    .collect::<Vec<_>>()
                    .join(" "),
            );
        }
    }
}
