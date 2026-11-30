//! Commands for the search-first UI: one grouped search call, listings with
//! totals, and title variants. The existing `search` command is untouched.

use std::collections::HashMap;

use anyhow::{Result, bail};
use rusqlite::{Connection, Row, params_from_iter, types::Value};
use serde::{Deserialize, Serialize};

use crate::search_text::{self, NameParts, SearchQuery};
use crate::sql::{self, ChannelMatch};
use crate::types::Channel;

/// Items per media type returned by `search_grouped` when the caller does
/// not say.
const DEFAULT_GROUP_LIMIT: u32 = 12;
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
}

impl Item {
    fn new(channel: Channel) -> Self {
        let parts = search_text::name_parts(&channel.name);
        Item { channel, parts }
    }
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
}

#[derive(Debug, Clone, Serialize)]
pub struct MediaGroup {
    pub media_type: u8,
    /// All matches of this media type, not just the returned ones.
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
    let statement = format!(
        r#"
        SELECT c.*, t.pos, t.group_total
        FROM (
            SELECT id, pos,
                   ROW_NUMBER() OVER (PARTITION BY media_type ORDER BY pos) AS rn,
                   COUNT(*) OVER (PARTITION BY media_type) AS group_total
            FROM (
                SELECT id, media_type, ROW_NUMBER() OVER (ORDER BY {rank}) AS pos
                FROM channels
                WHERE ({matches})
                AND media_type IN ({media_types})
                AND source_id IN ({sources})
                AND {LISTABLE}
            )
        ) t
        JOIN channels c ON c.id = t.id
        WHERE t.rn <= ?
        ORDER BY c.media_type, t.rn"#,
        matches = matcher.where_sql(),
        media_types = sql::generate_placeholders(media_types.len()),
        sources = sql::generate_placeholders(request.source_ids.len()),
    );
    let mut params = matcher.rank_order_values();
    params.extend(matcher.where_values());
    params.extend(int_values(&media_types));
    params.extend(int_values(&request.source_ids));
    params.push(Value::Integer(limit.into()));

    let mut best_pos = i64::MAX;
    {
        let mut stmt = conn.prepare_cached(&statement)?;
        let mut rows = stmt.query(params_from_iter(params))?;
        while let Some(row) = rows.next()? {
            let channel = sql::row_to_channel(row)?;
            let pos: i64 = row.get("pos")?;
            let total: u64 = row.get("group_total")?;
            let item = Item::new(channel);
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
    use crate::sql::test_sql::{db_test, seed_catalog};
    use rusqlite::params;

    fn request(source_id: i64, query: &str) -> GroupedSearchRequest {
        GroupedSearchRequest {
            query: query.to_string(),
            source_ids: vec![source_id],
            scope: None,
            limit: None,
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
            };
            let mut result = None;
            let ms = median_ms(|| result = Some(search_grouped(request.clone()).unwrap()));
            let result = result.unwrap();
            let totals: Vec<u64> = result.groups.iter().map(|g| g.total).collect();
            let bytes = serde_json::to_string(&result).unwrap().len();
            println!(
                "{query:?}: {ms:.2} ms, totals {totals:?}, categories {}, top {:?}, used {:?}, corrected_from {:?}, {bytes} bytes json",
                result.categories.len(),
                result.top.as_ref().map(|t| t.channel.name.as_str()),
                result.query,
                result.corrected_from,
            );
        }
    }
}
