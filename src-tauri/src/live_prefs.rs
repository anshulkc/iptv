//! Making Live personal, from three local layers:
//!
//! 1. what the user said they like ([`LivePreferences`], stored in the
//!    settings table);
//! 2. what they actually watch ([`Learned`], derived from `watch_events`);
//! 3. when there is neither, defaults read off the catalog itself
//!    ([`suggest_live_preferences`]).
//!
//! Nothing here leaves the machine, and nothing here is popularity data:
//! there is no server and no audience figure. "Big event" is a PROXY computed
//! from the catalog (an event carried on several feeds or by several
//! services at once), and "popular" families are simply the ones with the
//! most events in the stored schedule.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params, params_from_iter, types::Value};
use serde::{Deserialize, Serialize};

use crate::{event_slot, search_text, sql};

/// Key of the preferences in the settings table (one JSON document).
const SETTINGS_KEY: &str = "live_preferences";
/// Upper bound per list, to keep statements and payloads small.
const MAX_ENTRIES: usize = 50;
/// A learned name must reach this frecency to influence ranking: one play in
/// the last four days, or a few older ones (see `play_weight`).
const LEARNED_MIN_SCORE: u32 = 100;
const DAY: i64 = 86_400;

/// What the user chose to see first in Live.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LivePreferences {
    /// Countries / languages, as in `Item.prefix` (`US`, `UK`).
    #[serde(default)]
    pub preferred_prefixes: Vec<String>,
    /// Slot families, as in `list_events.families` (`NBA GAME`, `UFC`).
    #[serde(default)]
    pub followed_families: Vec<String>,
    /// Team / player / show names, matched as whole words against event
    /// titles and channel names, ignoring case and accents.
    #[serde(default)]
    pub followed_teams: Vec<String>,
}

fn tidy(values: &[String], upper: bool) -> Vec<String> {
    let mut seen = Vec::new();
    let mut out = Vec::new();
    for value in values {
        let value = value.split_whitespace().collect::<Vec<_>>().join(" ");
        let key = search_text::fold(&value);
        if key.is_empty() || seen.contains(&key) || out.len() >= MAX_ENTRIES {
            continue;
        }
        seen.push(key);
        out.push(if upper { value.to_uppercase() } else { value });
    }
    out
}

impl LivePreferences {
    /// Trimmed, without duplicates (ignoring case and accents), prefixes
    /// upper-cased.
    fn normalized(&self) -> LivePreferences {
        LivePreferences {
            preferred_prefixes: tidy(&self.preferred_prefixes, true),
            followed_families: tidy(&self.followed_families, false),
            followed_teams: tidy(&self.followed_teams, false),
        }
    }

    fn load(conn: &Connection) -> Result<(LivePreferences, String)> {
        let stored: Option<String> = conn
            .query_row(
                "SELECT value FROM settings WHERE key = ?",
                params![SETTINGS_KEY],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()?
            .flatten();
        let stored = stored.unwrap_or_default();
        // An unreadable document is treated as "no preferences".
        let preferences = serde_json::from_str(&stored).unwrap_or_default();
        Ok((preferences, stored))
    }
}

pub fn get_live_preferences() -> Result<LivePreferences> {
    Ok(LivePreferences::load(&*sql::get_conn()?)?.0)
}

/// Stores the preferences and returns them as stored (normalized).
pub fn set_live_preferences(preferences: LivePreferences) -> Result<LivePreferences> {
    let preferences = preferences.normalized();
    sql::get_conn()?.execute(
        "INSERT INTO settings (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = ?2",
        params![SETTINGS_KEY, serde_json::to_string(&preferences)?],
    )?;
    Ok(preferences)
}

/// A name with how much the user watches it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Weighted {
    pub name: String,
    /// Frecency: each play of a minute or more scores 100 if it was in the
    /// last 4 days, 70 up to 14, 50 up to 31, 30 up to 90, then 10 (the same
    /// steps the Home rows use).
    pub score: u32,
    pub plays: u32,
}

/// What the watch history says the user watches in Live, most watched first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Learned {
    pub prefixes: Vec<Weighted>,
    pub families: Vec<Weighted>,
    pub teams: Vec<Weighted>,
}

fn play_weight(age_secs: i64) -> u32 {
    match age_secs / DAY {
        i64::MIN..=3 => 100,
        4..=13 => 70,
        14..=30 => 50,
        31..=89 => 30,
        _ => 10,
    }
}

/// The team a permanent "teams" channel is about:
/// `US - NBA TEAMS - GOLDEN STATE WARRIORS FHD` -> `GOLDEN STATE WARRIORS`.
fn team_channel(name: &str) -> Option<String> {
    let title = search_text::name_parts(name).title;
    let upper = title.to_uppercase();
    let at = upper.find("TEAMS")?;
    let rest = title.get(at + "TEAMS".len()..)?;
    let team = rest
        .trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '-' | '–' | ':' | '|'))
        .trim();
    (rest.len() != team.len() && team.chars().any(char::is_alphabetic)).then(|| team.to_string())
}

/// Adds `weight` to `name` in a tally keyed by the folded name; the first
/// spelling seen is kept for display.
fn tally(into: &mut HashMap<String, Weighted>, name: &str, weight: u32) {
    let key = search_text::fold(name);
    if key.is_empty() {
        return;
    }
    let entry = into.entry(key).or_insert_with(|| Weighted {
        name: name.to_string(),
        score: 0,
        plays: 0,
    });
    entry.score += weight;
    entry.plays += 1;
}

fn ranked(tally: HashMap<String, Weighted>) -> Vec<Weighted> {
    let mut list: Vec<Weighted> = tally.into_values().collect();
    list.sort_by(|a, b| {
        (std::cmp::Reverse(a.score), &a.name).cmp(&(std::cmp::Reverse(b.score), &b.name))
    });
    list.truncate(MAX_ENTRIES);
    list
}

/// Reads the live plays of a minute or more from the watch history and
/// tallies their country prefixes, slot families and teams. The names stored
/// with the plays are used, so this works for events that are long gone from
/// the catalog.
pub fn learned(conn: &Connection, now: i64) -> Result<Learned> {
    let mut prefixes = HashMap::new();
    let mut families = HashMap::new();
    let mut teams = HashMap::new();
    let mut stmt = conn.prepare_cached(
        "SELECT name, started_at FROM watch_events WHERE kind = 0 AND watched_secs >= 60",
    )?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let name: String = row.get(0)?;
        let weight = play_weight(now - row.get::<_, i64>(1)?);
        if let Some(prefix) = search_text::prefix_tag(&name) {
            tally(&mut prefixes, &prefix.to_uppercase(), weight);
        }
        match event_slot::parse(&name) {
            Some(event) => {
                tally(
                    &mut families,
                    &event_slot::family_label(&event.slot),
                    weight,
                );
                for team in event_slot::teams(&event.title) {
                    tally(&mut teams, &team, weight);
                }
            }
            None => {
                if let Some(team) = team_channel(&name) {
                    tally(&mut teams, &team, weight);
                }
            }
        }
    }
    Ok(Learned {
        prefixes: ranked(prefixes),
        families: ranked(families),
        teams: ranked(teams),
    })
}

/// Why an item was moved up, strongest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReasonKind {
    /// Carried on several feeds or by several services at once (a proxy for
    /// a big event; not popularity data).
    BigEvent,
    /// From a preferred country (or, with none set, one the user watches).
    Country,
    /// A team or family the user watches, learned from the history.
    History,
    /// A followed slot family.
    Family,
    /// A followed team.
    Team,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reason {
    pub kind: ReasonKind,
    /// The followed / learned name that matched (absent for `BigEvent`).
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Named {
    display: String,
    folded: String,
}

fn named(names: impl IntoIterator<Item = String>) -> Vec<Named> {
    names
        .into_iter()
        .map(|display| Named {
            folded: search_text::fold(&display),
            display,
        })
        .filter(|named| !named.folded.is_empty())
        .collect()
}

/// Preferences and habits in the form ranking uses.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RankPrefs {
    teams: Vec<Named>,
    families: Vec<Named>,
    learned_teams: Vec<Named>,
    learned_families: Vec<Named>,
    prefixes: Vec<String>,
    /// Used for the country tier only while no prefix is preferred.
    learned_prefixes: Vec<String>,
}

/// How many learned names of each kind take part in ranking.
const LEARNED_TEAMS: usize = 5;
const LEARNED_FAMILIES: usize = 3;
const LEARNED_PREFIXES: usize = 2;

impl RankPrefs {
    pub fn new(preferences: &LivePreferences, learned: &Learned) -> RankPrefs {
        let preferences = preferences.normalized();
        let teams = named(preferences.followed_teams);
        let families = named(preferences.followed_families);
        let strong = |list: &[Weighted], take: usize, followed: &[Named]| {
            named(
                list.iter()
                    .filter(|w| w.score >= LEARNED_MIN_SCORE)
                    .map(|w| w.name.clone()),
            )
            .into_iter()
            .filter(|n| !followed.iter().any(|f| f.folded == n.folded))
            .take(take)
            .collect::<Vec<_>>()
        };
        RankPrefs {
            learned_teams: strong(&learned.teams, LEARNED_TEAMS, &teams),
            learned_families: strong(&learned.families, LEARNED_FAMILIES, &families),
            learned_prefixes: learned
                .prefixes
                .iter()
                .filter(|w| w.score >= LEARNED_MIN_SCORE)
                .take(LEARNED_PREFIXES)
                .map(|w| w.name.clone())
                .collect(),
            prefixes: preferences.preferred_prefixes,
            teams,
            families,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.teams.is_empty()
            && self.families.is_empty()
            && self.learned_teams.is_empty()
            && self.learned_families.is_empty()
            && self.country_prefixes().is_empty()
    }

    /// The preferred prefixes, or the ones learned from history while none
    /// is preferred.
    fn country_prefixes(&self) -> &[String] {
        if self.prefixes.is_empty() {
            &self.learned_prefixes
        } else {
            &self.prefixes
        }
    }

    pub fn preferred_prefixes(&self) -> &[String] {
        &self.prefixes
    }

    /// Whether `text` (a folded event title) names a followed team, or one
    /// the user watches.
    pub fn names_a_team(&self, text: &str) -> bool {
        let padded = format!(" {text} ");
        self.teams
            .iter()
            .chain(&self.learned_teams)
            .any(|team| padded.contains(&format!(" {} ", team.folded)))
    }

    /// How close a slot family is to the user: 2 followed, 1 learned from
    /// the watch history, 0 neither.
    pub fn family_affinity(&self, family: &str) -> u8 {
        let family = search_text::fold(family);
        if self.families.iter().any(|f| f.folded == family) {
            2
        } else if self.learned_families.iter().any(|f| f.folded == family) {
            1
        } else {
            0
        }
    }

    /// The current preferences and habits. Cached until the stored
    /// preferences or the set of counted plays change (and per day, as
    /// frecency decays).
    pub fn current(conn: &Connection) -> Result<Arc<RankPrefs>> {
        type Stamp = (String, i64, i64, i64, i64);
        static CACHE: Mutex<Option<(Stamp, Arc<RankPrefs>)>> = Mutex::new(None);
        let now = sql::now_unix();
        let (preferences, stored) = LivePreferences::load(conn)?;
        let (plays, last, starts): (i64, i64, i64) = conn
            .prepare_cached(
                "SELECT COUNT(*), COALESCE(MAX(id), 0), COALESCE(SUM(started_at), 0) FROM watch_events
                 WHERE kind = 0 AND watched_secs >= 60",
            )?
            .query_row([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
        let stamp: Stamp = (stored, plays, last, starts, now / DAY);
        let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((cached_stamp, prefs)) = cache.as_ref()
            && *cached_stamp == stamp
        {
            return Ok(prefs.clone());
        }
        let prefs = Arc::new(RankPrefs::new(&preferences, &learned(conn, now)?));
        *cache = Some((stamp, prefs.clone()));
        Ok(prefs)
    }

    /// Why a row would be moved up. `text` is its folded name (for an event:
    /// the folded title), `family` its slot family label, `prefix` its
    /// country prefix. Teams and families match as whole words.
    pub fn reason(&self, prefix: Option<&str>, family: &str, text: &str) -> Option<Reason> {
        let padded = format!(" {text} ");
        let family = search_text::fold(family);
        let find_team = |list: &[Named]| {
            list.iter()
                .find(|team| padded.contains(&format!(" {} ", team.folded)))
                .map(|team| team.display.clone())
        };
        let find_family = |list: &[Named]| {
            list.iter()
                .find(|f| !family.is_empty() && f.folded == family)
                .map(|f| f.display.clone())
        };
        let reason = |kind, name| Some(Reason { kind, name });
        if let Some(name) = find_team(&self.teams) {
            return reason(ReasonKind::Team, Some(name));
        }
        if let Some(name) = find_family(&self.families) {
            return reason(ReasonKind::Family, Some(name));
        }
        if let Some(name) =
            find_team(&self.learned_teams).or_else(|| find_family(&self.learned_families))
        {
            return reason(ReasonKind::History, Some(name));
        }
        let prefix = prefix?.to_uppercase();
        if self.country_prefixes().contains(&prefix) {
            return reason(ReasonKind::Country, Some(prefix));
        }
        None
    }

    /// SQL expression scoring a `channels` row the same way (4 team, 3
    /// family, 2 history, 1 country, 0 nothing) with the values to bind, or
    /// `None` when there is nothing to prefer.
    pub fn score_sql(&self) -> Option<(String, Vec<Value>)> {
        if self.is_empty() {
            return None;
        }
        const WORDS: &str = "(' ' || search_name || ' ') LIKE '% ' || ? || ' %'";
        const SLOT: &str = "(event_start IS NOT NULL OR row_kind = 1)";
        let mut values = Vec::new();
        let any_of = |list: &[Named], values: &mut Vec<Value>| -> String {
            if list.is_empty() {
                return "0".to_string();
            }
            values.extend(list.iter().map(|n| Value::Text(n.folded.clone())));
            format!("({})", vec![WORDS; list.len()].join(" OR "))
        };
        let teams = any_of(&self.teams, &mut values);
        let families = any_of(&self.families, &mut values);
        let learned_teams = any_of(&self.learned_teams, &mut values);
        let learned_families = any_of(&self.learned_families, &mut values);
        let country = match self.country_prefixes() {
            [] => "0".to_string(),
            prefixes => {
                values.extend(prefixes.iter().map(|p| Value::Text(p.clone())));
                format!("prefix IN ({})", sql::generate_placeholders(prefixes.len()))
            }
        };
        Some((
            format!(
                "CASE WHEN {teams} THEN 4
                      WHEN {SLOT} AND {families} THEN 3
                      WHEN {learned_teams} OR ({SLOT} AND {learned_families}) THEN 2
                      WHEN {country} THEN 1
                      ELSE 0 END"
            ),
            values,
        ))
    }
}

/// Catalog prefixes that stand for a country. The ISO code itself is always
/// tried first; these are the other spellings providers use.
const COUNTRY_PREFIXES: [(&str, &[&str]); 34] = [
    ("GB", &["UK", "EN"]),
    ("IE", &["IE", "IRE", "UK"]),
    ("US", &["US", "USA"]),
    ("CA", &["CA", "CAN"]),
    ("MX", &["MX", "LAT", "LATINO"]),
    ("AR", &["ARG", "LAT", "LATINO"]),
    ("CO", &["COL", "LAT", "LATINO"]),
    ("CL", &["CHL", "LAT", "LATINO"]),
    ("PE", &["PER", "LAT", "LATINO"]),
    ("UY", &["UY", "LAT", "LATINO"]),
    ("BR", &["BR", "BRA"]),
    ("DE", &["DE", "GE"]),
    ("AT", &["AT", "AU", "DE"]),
    ("CH", &["CH", "SWISS", "DE", "FR"]),
    ("FR", &["FR"]),
    ("BE", &["BE", "FR", "NL"]),
    ("NL", &["NL"]),
    ("ES", &["ES"]),
    ("PT", &["PT"]),
    ("IT", &["IT"]),
    ("GR", &["GR"]),
    ("SE", &["SE", "SW"]),
    ("AL", &["ALB", "AL"]),
    ("RS", &["EXYU", "RS", "SRB"]),
    ("HR", &["EXYU", "HR"]),
    ("BA", &["EXYU", "BA"]),
    ("SI", &["EXYU", "SI"]),
    ("UA", &["UA", "UKR"]),
    ("ZA", &["SAF", "ZA"]),
    ("IN", &["IN", "HINDI"]),
    ("TR", &["TR"]),
    ("AE", &["AR", "UAE"]),
    ("SA", &["AR", "KSA"]),
    ("EG", &["AR", "EG"]),
];

/// The country code inside `US`, `en-US`, `en_US` or `us`.
fn country_code(input: &str) -> Option<String> {
    let code = input
        .trim()
        .rsplit(['-', '_'])
        .next()
        .unwrap_or_default()
        .to_uppercase();
    (code.len() == 2 && code.chars().all(|c| c.is_ascii_alphabetic())).then_some(code)
}

/// Prefix spellings to look for in the catalog for a country code.
fn prefixes_for_country(code: &str) -> Vec<String> {
    let mut candidates = vec![code.to_string()];
    if let Some((_, others)) = COUNTRY_PREFIXES.iter().find(|(c, _)| *c == code) {
        for other in *others {
            if !candidates.iter().any(|c| c == other) {
                candidates.push(other.to_string());
            }
        }
    }
    candidates
}

/// A country / language prefix of the catalog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PrefixCount {
    pub prefix: String,
    /// Live rows with this prefix (channels and event slots).
    pub channels: u64,
    /// Events in the stored schedule (feeds of one event counted once).
    pub events: u64,
}

/// A slot family of the catalog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FamilyCount {
    /// As in `list_events.families`: `NBA GAME`.
    pub name: String,
    /// Events in the stored schedule, past ones included (feeds of one
    /// event counted once). This is the stand-in for "popular": it says how
    /// much the provider schedules, not how many people watch.
    pub events: u64,
    pub live: u64,
    pub upcoming: u64,
}

/// A team (or player) found in event titles or "teams" channels.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TeamCount {
    /// In the provider's spelling; follow it as written.
    pub name: String,
    /// Events that have not started yet (feeds of one event counted once).
    pub upcoming: u64,
    /// Permanent channels dedicated to the team.
    pub channels: u64,
}

/// What the catalog offers to follow.
struct Catalog {
    prefixes: Vec<PrefixCount>,
    families: Vec<FamilyCount>,
    teams: Vec<TeamCount>,
}

/// One pass over the live rows of the sources: prefixes with counts; and,
/// restricted to `only_prefixes` when given, families and teams.
fn catalog(
    conn: &Connection,
    source_ids: &[i64],
    only_prefixes: &[String],
    now: i64,
) -> Result<Catalog> {
    let mut prefixes: HashMap<String, PrefixCount> = HashMap::new();
    let mut families: HashMap<String, FamilyCount> = HashMap::new();
    let mut teams: HashMap<String, TeamCount> = HashMap::new();
    if source_ids.is_empty() {
        return Ok(Catalog {
            prefixes: Vec::new(),
            families: Vec::new(),
            teams: Vec::new(),
        });
    }
    let sources = sql::generate_placeholders(source_ids.len());
    let wanted = |prefix: &Option<String>| {
        only_prefixes.is_empty()
            || prefix
                .as_ref()
                .is_some_and(|p| only_prefixes.iter().any(|o| o.eq_ignore_ascii_case(p)))
    };

    // Channels per prefix: counted by SQLite.
    {
        let mut stmt = conn.prepare_cached(&format!(
            "SELECT prefix, COUNT(*) FROM channels INDEXED BY index_channels_browse_id
             WHERE url IS NOT NULL AND hidden = 0 AND series_id IS NULL
             AND media_type = 0 AND source_id IN ({sources}) AND prefix IS NOT NULL
             GROUP BY prefix"
        ))?;
        let mut rows = stmt.query(params_from_iter(source_ids.iter()))?;
        while let Some(row) = rows.next()? {
            let prefix: String = row.get(0)?;
            prefixes.insert(
                prefix.clone(),
                PrefixCount {
                    prefix,
                    channels: row.get(1)?,
                    events: 0,
                },
            );
        }
    }
    // Timed events: families, teams, events per prefix. One event is counted
    // once however many feeds it has (they share a variant key).
    {
        let mut seen = std::collections::HashSet::new();
        let mut stmt = conn.prepare_cached(&format!(
            "SELECT name, prefix, event_start, event_end_estimate, variant_key
             FROM channels INDEXED BY index_channels_event_start
             WHERE event_start IS NOT NULL
             AND url IS NOT NULL AND hidden = 0 AND series_id IS NULL
             AND media_type = 0 AND source_id IN ({sources})"
        ))?;
        let mut rows = stmt.query(params_from_iter(source_ids.iter()))?;
        while let Some(row) = rows.next()? {
            let key: Option<String> = row.get(4)?;
            if let Some(key) = key
                && !seen.insert(key)
            {
                continue;
            }
            let prefix: Option<String> = row.get(1)?;
            if let Some(count) = prefix.as_ref().and_then(|p| prefixes.get_mut(p)) {
                count.events += 1;
            }
            if !wanted(&prefix) {
                continue;
            }
            let name: String = row.get::<_, Option<String>>(0)?.unwrap_or_default();
            let Some(event) = event_slot::parse(&name) else {
                continue;
            };
            let start: i64 = row.get(2)?;
            let end: i64 = row.get::<_, Option<i64>>(3)?.unwrap_or(start);
            let (live, upcoming) = (start <= now && now < end, now < start);
            let family = event_slot::family_label(&event.slot);
            if !family.is_empty() {
                let entry = families.entry(family.clone()).or_insert(FamilyCount {
                    name: family,
                    events: 0,
                    live: 0,
                    upcoming: 0,
                });
                entry.events += 1;
                entry.live += u64::from(live);
                entry.upcoming += u64::from(upcoming);
            }
            for team in event_slot::teams(&event.title) {
                let entry = teams.entry(search_text::fold(&team)).or_insert(TeamCount {
                    name: team,
                    upcoming: 0,
                    channels: 0,
                });
                entry.upcoming += u64::from(upcoming);
            }
        }
    }
    // Permanent "teams" channels, found through the word index.
    {
        let mut stmt = conn.prepare_cached(&format!(
            "SELECT name, prefix FROM channels
             WHERE id IN (SELECT rowid FROM channels_fts WHERE channels_fts MATCH '\"teams\"')
             AND event_start IS NULL AND row_kind = 0
             AND url IS NOT NULL AND hidden = 0 AND series_id IS NULL
             AND media_type = 0 AND source_id IN ({sources})"
        ))?;
        let mut rows = stmt.query(params_from_iter(source_ids.iter()))?;
        while let Some(row) = rows.next()? {
            if !wanted(&row.get::<_, Option<String>>(1)?) {
                continue;
            }
            let name: String = row.get::<_, Option<String>>(0)?.unwrap_or_default();
            if let Some(team) = team_channel(&name) {
                let entry = teams.entry(search_text::fold(&team)).or_insert(TeamCount {
                    name: team,
                    upcoming: 0,
                    channels: 0,
                });
                entry.channels += 1;
            }
        }
    }
    let mut prefixes: Vec<PrefixCount> = prefixes.into_values().collect();
    prefixes.sort_by(|a, b| {
        (std::cmp::Reverse(a.channels), &a.prefix).cmp(&(std::cmp::Reverse(b.channels), &b.prefix))
    });
    let mut families: Vec<FamilyCount> = families.into_values().collect();
    families.sort_by(|a, b| {
        (std::cmp::Reverse(a.events), &a.name).cmp(&(std::cmp::Reverse(b.events), &b.name))
    });
    let mut teams: Vec<TeamCount> = teams.into_values().collect();
    teams.sort_by(|a, b| {
        (
            std::cmp::Reverse(a.upcoming),
            std::cmp::Reverse(a.channels),
            &a.name,
        )
            .cmp(&(
                std::cmp::Reverse(b.upcoming),
                std::cmp::Reverse(b.channels),
                &b.name,
            ))
    });
    Ok(Catalog {
        prefixes,
        families,
        teams,
    })
}

#[derive(Debug, Clone, Deserialize)]
pub struct SuggestRequest {
    pub source_ids: Vec<i64>,
    /// The user's country as the frontend sees it: an ISO 3166 code or a
    /// locale (`US`, `en-GB`). Not detected here.
    #[serde(default)]
    pub country: Option<String>,
}

/// Starting points for Live when the user has set nothing yet.
#[derive(Debug, Clone, Serialize)]
pub struct Suggestions {
    /// Prefixes of this catalog that stand for the given country, most
    /// channels first; empty when the country is unknown or absent.
    pub country_prefixes: Vec<String>,
    /// Every prefix of the catalog with its counts, most channels first.
    pub prefixes: Vec<PrefixCount>,
    /// Slot families for `country_prefixes` (for the whole catalog when
    /// that is empty), by number of events in the stored schedule. A
    /// stand-in for "popular": it reflects what the provider schedules.
    pub families: Vec<FamilyCount>,
    /// What the watch history already shows, for "you often watch ..."
    /// suggestions. Empty on a new install.
    pub learned: Learned,
    /// The preferences as currently stored.
    pub preferences: LivePreferences,
}

pub fn suggest_live_preferences(request: SuggestRequest) -> Result<Suggestions> {
    let conn = sql::get_conn()?;
    let now = sql::now_unix();
    let all = catalog(&conn, &request.source_ids, &[], now)?;
    let country_prefixes: Vec<String> = request
        .country
        .as_deref()
        .and_then(country_code)
        .map(|code| prefixes_for_country(&code))
        .unwrap_or_default()
        .into_iter()
        .filter(|candidate| all.prefixes.iter().any(|p| p.prefix == *candidate))
        .collect();
    let families = if country_prefixes.is_empty() {
        all.families
    } else {
        catalog(&conn, &request.source_ids, &country_prefixes, now)?.families
    };
    Ok(Suggestions {
        country_prefixes,
        prefixes: all.prefixes,
        families,
        learned: learned(&conn, now)?,
        preferences: LivePreferences::load(&conn)?.0,
    })
}

#[derive(Debug, Clone, Deserialize)]
pub struct FollowableRequest {
    pub source_ids: Vec<i64>,
    /// Limit families and teams to these prefixes (default: all).
    #[serde(default)]
    pub prefixes: Vec<String>,
    /// Type-ahead text for teams; every word must start a word of the name.
    #[serde(default)]
    pub team_query: Option<String>,
    /// Teams to return (default 20, at most 200).
    #[serde(default)]
    pub limit: Option<u32>,
}

/// What can be followed, for onboarding and the preference editor.
#[derive(Debug, Clone, Serialize)]
pub struct Followable {
    /// Every prefix of the catalog, most channels first.
    pub prefixes: Vec<PrefixCount>,
    /// Families for the chosen prefixes, most events first.
    pub families: Vec<FamilyCount>,
    /// Teams for the chosen prefixes matching `team_query`, the ones with
    /// the most upcoming events first.
    pub teams: Vec<TeamCount>,
}

pub fn list_followable(request: FollowableRequest) -> Result<Followable> {
    let conn = sql::get_conn()?;
    let now = sql::now_unix();
    let mut found = catalog(&conn, &request.source_ids, &request.prefixes, now)?;
    let query = search_text::fold(request.team_query.as_deref().unwrap_or_default());
    if !query.is_empty() {
        let words: Vec<&str> = query.split(' ').collect();
        found.teams.retain(|team| {
            let name = format!(" {}", search_text::fold(&team.name));
            words.iter().all(|word| name.contains(&format!(" {word}")))
        });
    }
    found
        .teams
        .truncate(request.limit.unwrap_or(20).clamp(1, 200) as usize);
    let prefixes = if request.prefixes.is_empty() {
        found.prefixes
    } else {
        catalog(&conn, &request.source_ids, &[], now)?.prefixes
    };
    Ok(Followable {
        prefixes,
        families: found.families,
        teams: found.teams,
    })
}

#[cfg(test)]
mod test_live_prefs {
    use super::*;

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|v| v.to_string()).collect()
    }

    #[test]
    fn preferences_are_normalized() {
        let preferences = LivePreferences {
            preferred_prefixes: strings(&[" us ", "US", "uk", ""]),
            followed_families: strings(&["NBA  GAME", "nba game", "UFC"]),
            followed_teams: strings(&[
                "Golden State Warriors",
                "golden state warriors",
                " Pokémon ",
            ]),
        }
        .normalized();
        assert_eq!(preferences.preferred_prefixes, strings(&["US", "UK"]));
        assert_eq!(preferences.followed_families, strings(&["NBA GAME", "UFC"]));
        assert_eq!(
            preferences.followed_teams,
            strings(&["Golden State Warriors", "Pokémon"])
        );
        // Missing lists parse as empty.
        let parsed: LivePreferences =
            serde_json::from_str(r#"{"preferred_prefixes":["US"]}"#).unwrap();
        assert_eq!(parsed.followed_teams, Vec::<String>::new());
    }

    #[test]
    fn reasons_follow_the_documented_order() {
        let preferences = LivePreferences {
            preferred_prefixes: strings(&["US"]),
            followed_families: strings(&["NBA GAME"]),
            followed_teams: strings(&["Warriors"]),
        };
        let learned = Learned {
            prefixes: vec![Weighted {
                name: "CA".into(),
                score: 300,
                plays: 3,
            }],
            families: vec![
                Weighted {
                    name: "UFC".into(),
                    score: 200,
                    plays: 2,
                },
                Weighted {
                    name: "FLO".into(),
                    score: 50,
                    plays: 1,
                }, // too weak
            ],
            teams: vec![Weighted {
                name: "KNICKS".into(),
                score: 170,
                plays: 2,
            }],
        };
        let prefs = RankPrefs::new(&preferences, &learned);
        let why = |prefix: &str, family: &str, title: &str| {
            prefs
                .reason(Some(prefix), family, &search_text::fold(title))
                .map(|r| (r.kind, r.name))
        };
        assert_eq!(
            why("US", "NBA GAME", "GOLDEN STATE WARRIORS @ LA CLIPPERS"),
            Some((ReasonKind::Team, Some("Warriors".into())))
        );
        assert_eq!(
            why("US", "NBA GAME", "HAWKS @ KNICKS"),
            Some((ReasonKind::Family, Some("NBA GAME".into())))
        );
        assert_eq!(
            why("CA", "TSN+", "NBA ON TSN: HAWKS @ KNICKS"),
            Some((ReasonKind::History, Some("KNICKS".into())))
        );
        assert_eq!(
            why("CA", "UFC", "BFL 89"),
            Some((ReasonKind::History, Some("UFC".into())))
        );
        assert_eq!(
            why("US", "FLO", "Cricket - A vs B"),
            Some((ReasonKind::Country, Some("US".into())))
        );
        // A weak habit, another country, and whole-word matching.
        assert_eq!(why("SE", "FLO", "Cricket - A vs B"), None);
        assert_eq!(why("SE", "DAZN PPV", "ROAD WARRIORSHIP @ X"), None);
        // The learned country only counts while none is preferred.
        assert_eq!(why("CA", "FLO", "A vs B"), None);
        let habits_only = RankPrefs::new(&LivePreferences::default(), &learned);
        assert_eq!(
            habits_only.reason(Some("ca"), "FLO", "a b").map(|r| r.kind),
            Some(ReasonKind::Country)
        );
        assert!(RankPrefs::default().is_empty());
        assert!(RankPrefs::default().score_sql().is_none());
        assert!(ReasonKind::Team > ReasonKind::Family);
        assert!(ReasonKind::Family > ReasonKind::History);
        assert!(ReasonKind::History > ReasonKind::Country);
        assert!(ReasonKind::Country > ReasonKind::BigEvent);
    }

    #[test]
    fn countries_map_to_catalog_spellings() {
        assert_eq!(country_code("en-GB").as_deref(), Some("GB"));
        assert_eq!(country_code("us").as_deref(), Some("US"));
        assert_eq!(country_code("pt_BR").as_deref(), Some("BR"));
        assert_eq!(country_code("America/New_York"), None);
        assert_eq!(country_code(""), None);
        assert_eq!(prefixes_for_country("GB"), strings(&["GB", "UK", "EN"]));
        assert_eq!(
            prefixes_for_country("MX"),
            strings(&["MX", "LAT", "LATINO"])
        );
        assert_eq!(prefixes_for_country("JP"), strings(&["JP"]));
    }

    #[test]
    fn teams_channels_and_weights() {
        assert_eq!(
            team_channel("US - NBA TEAMS - GOLDEN STATE WARRIORS FHD").as_deref(),
            Some("GOLDEN STATE WARRIORS")
        );
        assert_eq!(
            team_channel("US - MLB TEAMS : CLEVELAND GUARDIANS").as_deref(),
            Some("CLEVELAND GUARDIANS")
        );
        assert_eq!(team_channel("US - NBA TV HD"), None);
        assert_eq!(team_channel("US - TEAMSTERS TV"), None);
        assert_eq!(play_weight(0), 100);
        assert_eq!(play_weight(3 * DAY + 5), 100);
        assert_eq!(play_weight(4 * DAY), 70);
        assert_eq!(play_weight(20 * DAY), 50);
        assert_eq!(play_weight(60 * DAY), 30);
        assert_eq!(play_weight(200 * DAY), 10);
    }
}
