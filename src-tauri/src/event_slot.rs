//! Event slots: live channels that carry one event at a stated time.
//!
//! Providers publish numbered slots whose name says what is on and when:
//!
//! ```text
//! US - NBA GAME 17 : WARRIORS @ LA CLIPPERS (LA CLIPPERS IN-ARENA) NOV 29 – 8:30 PM ET / NOV 30 – 1:30 AM UK
//! US - FLO 261 : Ice Hockey - Pelham Panthers vs Stratford Warriors (Home) - 27/11 19:30 ET - 28/11 00:30 UK
//! US - PARAMOUNT 01 : UDINESE VS FIORENTINA – 7:20 AM ET / 12:20 PM UK
//! US - NBA GAME 11 :
//! ```
//!
//! This module splits such a name into the slot label, the event title, an
//! optional feed note and the start time, and turns the start time into an
//! absolute instant. Names carry no year (and sometimes no date), so the
//! instant is the occurrence nearest to a reference time: the moment the
//! catalog was imported.

use std::sync::LazyLock;

use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime};
use regex::Regex;

use crate::search_text::{self, QUALITY_TOKENS};

/// Parts of an event slot name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventSlot {
    /// The slot itself, without country prefix and quality: `NBA GAME 17`.
    /// Empty for event rows that have no slot label.
    pub slot: String,
    /// What is on: `WARRIORS @ LA CLIPPERS`. Empty for an empty slot.
    pub title: String,
    /// Which feed of the event this is (`LA CLIPPERS IN-ARENA`, `Home`,
    /// `ESPAÑOL`); `None` for the main feed.
    pub note: Option<String>,
    /// When it starts, as written.
    pub time: Option<WrittenTime>,
}

impl EventSlot {
    /// A slot that currently carries nothing (`US - NBA GAME 11 :`,
    /// `US - UFC 27 : NO EVENT`).
    pub fn is_empty(&self) -> bool {
        self.title.is_empty()
    }
}

/// A start time as written in a name: local wall-clock time in a named zone,
/// without a year and possibly without a date.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WrittenTime {
    /// Month and day, when the name has them.
    pub date: Option<(u32, u32)>,
    pub hour: u32,
    pub minute: u32,
    pub zone: Zone,
}

/// The time zones providers write. Each is a fixed standard offset plus a
/// daylight-saving rule; a hand-written table is enough for this handful and
/// avoids shipping a time-zone database.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zone {
    /// US Eastern (`ET`, `EST`, `EDT`): UTC-5, UTC-4 in summer.
    Eastern,
    /// US Central (`CT`).
    Central,
    /// US Mountain (`MT`).
    Mountain,
    /// US Pacific (`PT`).
    Pacific,
    /// United Kingdom (`UK`, `BST`): UTC, UTC+1 in summer.
    Uk,
    /// `GMT` / `UTC`: no daylight saving.
    Utc,
    /// Central Europe (`CET`, `CEST`, `FR`): UTC+1, UTC+2 in summer.
    CentralEurope,
    /// Mexico City (`MX`): UTC-6 all year (no daylight saving since 2022).
    Mexico,
}

#[derive(Clone, Copy)]
enum DstRule {
    None,
    /// Second Sunday of March 02:00 to first Sunday of November 02:00, local.
    UnitedStates,
    /// Last Sunday of March 01:00 UTC to last Sunday of October 01:00 UTC.
    Europe,
}

impl Zone {
    fn from_label(label: &str) -> Option<Zone> {
        Some(match label.to_ascii_uppercase().as_str() {
            "ET" | "EST" | "EDT" => Zone::Eastern,
            "CT" => Zone::Central,
            "MT" => Zone::Mountain,
            "PT" => Zone::Pacific,
            "UK" | "BST" => Zone::Uk,
            "GMT" | "UTC" => Zone::Utc,
            "CET" | "CEST" | "FR" => Zone::CentralEurope,
            "MX" => Zone::Mexico,
            _ => return None,
        })
    }

    /// Standard-time offset from UTC in hours, and the daylight-saving rule.
    fn rule(self) -> (i64, DstRule) {
        match self {
            Zone::Eastern => (-5, DstRule::UnitedStates),
            Zone::Central => (-6, DstRule::UnitedStates),
            Zone::Mountain => (-7, DstRule::UnitedStates),
            Zone::Pacific => (-8, DstRule::UnitedStates),
            Zone::Uk => (0, DstRule::Europe),
            Zone::Utc => (0, DstRule::None),
            Zone::CentralEurope => (1, DstRule::Europe),
            Zone::Mexico => (-6, DstRule::None),
        }
    }

    /// Unix seconds of a wall-clock time in this zone. A time inside the
    /// hour skipped in spring is read as if the clocks had not moved yet; a
    /// time inside the hour repeated in autumn as the first (summer) pass.
    pub fn to_unix(self, local: NaiveDateTime) -> i64 {
        let (standard, rule) = self.rule();
        let summer = match rule {
            DstRule::None => false,
            DstRule::UnitedStates => {
                let year = local.date().year();
                let start = nth_sunday(year, 3, 2).and_hms_opt(2, 0, 0);
                let end = nth_sunday(year, 11, 1).and_hms_opt(2, 0, 0);
                matches!((start, end), (Some(start), Some(end)) if local >= start && local < end)
            }
            DstRule::Europe => {
                // The change happens at 01:00 UTC everywhere in Europe.
                let as_standard_utc = local - Duration::hours(standard);
                let year = as_standard_utc.date().year();
                let start = last_sunday(year, 3).and_hms_opt(1, 0, 0);
                let end = last_sunday(year, 10).and_hms_opt(1, 0, 0);
                matches!((start, end), (Some(start), Some(end))
                    if as_standard_utc >= start && as_standard_utc < end)
            }
        };
        let offset = standard + i64::from(summer);
        local.and_utc().timestamp() - offset * 3600
    }
}

fn nth_sunday(year: i32, month: u32, n: u32) -> NaiveDate {
    let first = NaiveDate::from_ymd_opt(year, month, 1).unwrap_or_default();
    let to_sunday = (7 - first.weekday().num_days_from_sunday()) % 7;
    first + Duration::days(i64::from(to_sunday) + 7 * i64::from(n - 1))
}

fn last_sunday(year: i32, month: u32) -> NaiveDate {
    let (next_year, next_month) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    let last =
        NaiveDate::from_ymd_opt(next_year, next_month, 1).unwrap_or_default() - Duration::days(1);
    last - Duration::days(i64::from(last.weekday().num_days_from_sunday()))
}

impl WrittenTime {
    /// The absolute start, as the occurrence nearest to `reference` (unix
    /// seconds): names have no year, and some have no date either. A date in
    /// late December read in early January therefore lands in the previous
    /// year, and the other way round.
    pub fn to_unix_near(&self, reference: i64) -> Option<i64> {
        let reference_date = chrono::DateTime::from_timestamp(reference, 0)?.date_naive();
        let candidates: Vec<NaiveDate> = match self.date {
            Some((month, day)) => (-1..=1)
                .filter_map(|delta| {
                    NaiveDate::from_ymd_opt(reference_date.year() + delta, month, day)
                })
                .collect(),
            None => (-1..=1)
                .map(|delta| reference_date + Duration::days(delta))
                .collect(),
        };
        candidates
            .into_iter()
            .filter_map(|date| date.and_hms_opt(self.hour, self.minute, 0))
            .map(|local| self.zone.to_unix(local))
            .min_by_key(|instant| (instant - reference).abs())
    }
}

/// `[date] time zone`, the first of which ends the event title. Dates are
/// `NOV 29` (month name, any length) or `27/11` (day/month); the time is 12h
/// with AM/PM or 24h.
static WHEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?ix)
        (?:
            \b(?P<mon>JAN(?:UARY)?|FEB(?:RUARY)?|MAR(?:CH)?|APR(?:IL)?|MAY|JUNE?|JULY?|AUG(?:UST)?
                 |SEP(?:T(?:EMBER)?)?|OCT(?:OBER)?|NOV(?:EMBER)?|DEC(?:EMBER)?)
            \.?\s+(?P<mday>\d{1,2})\s*[–—-]?\s*
          | \b(?P<day>\d{1,2})/(?P<month>\d{1,2})\s+
        )?
        \b(?P<hour>\d{1,2}):(?P<minute>\d{2})\s*(?P<ampm>AM|PM)?\s*
        (?P<zone>ET|EST|EDT|CT|MT|PT|UK|BST|GMT|UTC|CET|CEST|FR|MX)\b",
    )
    .expect("valid regex")
});

/// Parentheses that say which feed of an event a slot carries, as opposed to
/// ones that belong to the event itself (`(W)`, `(MAT 3)`, `(TX)`, `(FINAL)`).
static FEED_NOTE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\b(IN-ARENA|BROADCAST|HOME|AWAY|SPANISH|ESPA[ÑN]OL|FRENCH|CASTELLANO|PRODUCED|FEED|ALTERNATE|MULTIVIEW)\b",
    )
    .expect("valid regex")
});

static NO_EVENT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^\W*NO\s+(EVENT|MATCH)\b").expect("valid regex"));

const MONTHS: [&str; 12] = [
    "JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC",
];

fn written_time(captures: &regex::Captures) -> Option<WrittenTime> {
    let number = |name: &str| {
        captures
            .name(name)
            .and_then(|m| m.as_str().parse::<u32>().ok())
    };
    let date = match (
        captures.name("mon"),
        number("mday"),
        number("day"),
        number("month"),
    ) {
        (Some(mon), Some(day), _, _) => {
            let mon = mon.as_str().to_ascii_uppercase();
            let month = MONTHS.iter().position(|m| mon.starts_with(m))? as u32 + 1;
            Some((month, day))
        }
        (None, _, Some(day), Some(month)) => Some((month, day)),
        _ => None,
    };
    if let Some((month, day)) = date
        && !((1..=12).contains(&month) && (1..=31).contains(&day))
    {
        return None;
    }
    let mut hour = number("hour")?;
    let minute = number("minute")?;
    match captures
        .name("ampm")
        .map(|m| m.as_str().to_ascii_uppercase())
    {
        Some(half) => {
            if !(1..=12).contains(&hour) {
                return None;
            }
            hour %= 12;
            if half == "PM" {
                hour += 12;
            }
        }
        None if hour > 23 => return None,
        None => {}
    }
    if minute > 59 {
        return None;
    }
    Some(WrittenTime {
        date,
        hour,
        minute,
        zone: Zone::from_label(captures.name("zone")?.as_str())?,
    })
}

/// The slot label without trailing quality markers, and whether it ends in a
/// number (`ESPN+ 471`, `BTN+ 60 HD`): that is what tells a numbered event
/// slot from a permanent channel whose name merely contains a colon
/// (`MLB TEAMS : CLEVELAND GUARDIANS`).
fn slot_label(label: &str) -> (String, bool) {
    let mut words: Vec<&str> = label.split_whitespace().collect();
    while let Some(last) = words.last() {
        if QUALITY_TOKENS.contains(&search_text::fold(last).as_str()) {
            words.pop();
        } else {
            break;
        }
    }
    let numbered = words
        .last()
        .is_some_and(|last| last.chars().all(|c| c.is_ascii_digit()));
    (words.join(" "), numbered)
}

/// Removes `(...)` groups that are feed notes and returns them.
fn take_feed_notes(title: &str) -> (String, Option<String>) {
    let mut kept = String::with_capacity(title.len());
    let mut notes: Vec<&str> = Vec::new();
    let mut rest = title;
    while let Some(open) = rest.find('(') {
        let Some(close) = rest[open..].find(')') else {
            break;
        };
        let inner = rest[open + 1..open + close].trim();
        kept.push_str(&rest[..open]);
        if FEED_NOTE.is_match(inner) {
            notes.push(inner);
            kept.push(' ');
        } else {
            kept.push_str(&rest[open..open + close + 1]);
        }
        rest = &rest[open + close + 1..];
    }
    kept.push_str(rest);
    let note = (!notes.is_empty()).then(|| notes.join(", "));
    (kept, note)
}

fn tidy_title(title: &str) -> String {
    let collapsed = title.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed
        .trim_matches(|c: char| c.is_whitespace() || matches!(c, '–' | '—' | '-' | '|' | '/' | ':'))
        .to_string()
}

/// Parses a live channel name as an event slot. Returns `None` for ordinary
/// (permanent) channels.
pub fn parse(name: &str) -> Option<EventSlot> {
    let body = search_text::strip_prefix_tag(name);
    let (label, rest) = match body.find(" : ") {
        Some(at) => (Some(&body[..at]), &body[at + 3..]),
        None => match body.trim_end().strip_suffix(" :") {
            Some(label) => (Some(label), ""),
            None => (None, body),
        },
    };
    let (slot, numbered) = label.map(slot_label).unwrap_or_default();
    let when = WHEN
        .captures_iter(rest)
        .find_map(|captures| Some((captures.get(0)?.start(), written_time(&captures)?)));
    if label.is_none() {
        // Without a slot label only a trailing kick-off time makes an event:
        // `FR - EVERTON VS LIVERPOOL 12:00 UK`.
        let (start, time) = when?;
        let title = tidy_title(&rest[..start]);
        if title.is_empty() {
            return None;
        }
        return Some(EventSlot {
            slot: String::new(),
            title,
            note: None,
            time: Some(time),
        });
    }
    if when.is_none() && !numbered {
        return None;
    }
    let described = match &when {
        Some((start, _)) => &rest[..*start],
        None => rest,
    };
    if NO_EVENT.is_match(described) {
        return Some(EventSlot {
            slot,
            title: String::new(),
            note: None,
            time: None,
        });
    }
    let (without_notes, note) = take_feed_notes(described);
    let title = tidy_title(&without_notes);
    Some(EventSlot {
        slot,
        // A slot whose text is only a feed note or a time has no event.
        time: when.map(|(_, time)| time).filter(|_| !title.is_empty()),
        note: note.filter(|_| !title.is_empty()),
        title,
    })
}

/// How long after its start an event is still treated as live.
///
/// Names give a start but never an end, so this is an ESTIMATE, chosen to
/// err on the long side: showing a finished game as live for a while costs
/// less than hiding one that went to overtime.
///
/// * 4 hours by default: covers the usual team-sport broadcast (2 to 3.5
///   hours for basketball, football, hockey, baseball, soccer) plus overtime.
/// * 6 hours for fight cards (prelims and main card run back to back).
/// * 8 hours for sports played in sessions or over a day (cricket, golf,
///   tennis, darts, snooker, cycling, motorsport, sevens tournaments).
pub fn live_window_secs(slot: &str, title: &str) -> i64 {
    static ALL_DAY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)\b(cricket|golf|pga|tennis|atp|wta|darts|snooker|cycling|bmx|motocross|rally|nascar|motogp|formula|sevens|svns|day\s+\d+|session)\b",
        )
        .expect("valid regex")
    });
    static FIGHT_CARD: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\b(ufc|mma|boxing|prelims|main\s+card|fight\s+night|bellator|pfl)\b")
            .expect("valid regex")
    });
    let text = format!("{slot} {title}");
    if ALL_DAY.is_match(&text) {
        8 * 3600
    } else if FIGHT_CARD.is_match(&text) {
        6 * 3600
    } else {
        4 * 3600
    }
}

/// Where an event is relative to the clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum EventState {
    /// Started, and inside the estimated live window.
    Live,
    Upcoming,
    /// Past the estimated live window.
    Ended,
    /// The start time is missing or could not be read.
    Unknown,
    /// The slot carries no event right now.
    Empty,
}

/// State of an event with the given start and estimated end (unix seconds).
pub fn state_at(now: i64, starts_at: Option<i64>, ends_at_estimate: Option<i64>) -> EventState {
    match (starts_at, ends_at_estimate) {
        (Some(start), _) if now < start => EventState::Upcoming,
        (Some(_), Some(end)) if now < end => EventState::Live,
        (Some(_), _) => EventState::Ended,
        (None, _) => EventState::Unknown,
    }
}

/// The two sides of a fixture (`A @ B`, `A vs B`), folded, or the whole
/// folded title when it is not a fixture.
fn sides(title: &str) -> Vec<Vec<String>> {
    static VERSUS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\s+(?:@|vs\.?|v\.?)\s+").expect("valid regex"));
    VERSUS
        .split(title)
        .map(|side| {
            search_text::fold(side)
                .split(' ')
                .filter(|word| !word.is_empty())
                .map(str::to_string)
                .collect()
        })
        .collect()
}

/// Whether two event titles name the same event: equal after folding, or the
/// same fixture with one of them using shorter team names (`WARRIORS @ LA
/// CLIPPERS` and `GOLDEN STATE WARRIORS @ LA CLIPPERS`). A short name must be
/// the END of the long one, so `MICHIGAN STATE` and `IOWA STATE` stay apart.
pub fn same_event_title(a: &str, b: &str) -> bool {
    let (a, b) = (sides(a), sides(b));
    if a.len() != b.len() || a.iter().chain(&b).any(Vec::is_empty) {
        return false;
    }
    if a.len() < 2 {
        // Not a fixture: only the very same title is the same event
        // (`FINAL` is not `WOMEN'S FINAL`).
        return a == b;
    }
    a.iter()
        .zip(&b)
        .all(|(x, y)| x.ends_with(y) || y.ends_with(x))
}

/// The slot label without its number: slots of one family (`NBA GAME 09`,
/// `NBA GAME 17`) can carry feeds of the same event.
pub fn slot_family(slot: &str) -> String {
    let folded = search_text::fold(slot);
    folded
        .split(' ')
        .filter(|word| !word.chars().all(|c| c.is_ascii_digit()))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The slot label without its number, in the provider's spelling:
/// `NBA GAME 09` -> `NBA GAME`. This is the family name shown to the user.
pub fn family_label(slot: &str) -> String {
    slot.split_whitespace()
        .filter(|word| !word.chars().all(|c| c.is_ascii_digit()))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The teams (or players) of a fixture title, in the provider's spelling,
/// without the competition in front, rankings and round notes:
/// `FÚTBOL MASCULINO NCAA - NC STATE @ #6 OREGON STATE (THIRD ROUND)` ->
/// `NC STATE`, `OREGON STATE`. Empty when the title is not a fixture.
pub fn teams(title: &str) -> Vec<String> {
    static VERSUS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\s+(?:@|vs\.?|v\.?)\s+").expect("valid regex"));
    static LEAD_IN: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^.*(?:\s[-–—]\s|:\s)").expect("valid regex"));
    static TRAIL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?:\s[-–—]\s|\s\(|:\s).*$").expect("valid regex"));
    static RANKING: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^\s*(?:#|NO\.\s*)\d+\s+").expect("valid regex"));
    let sides: Vec<&str> = VERSUS.split(title).collect();
    if sides.len() < 2 {
        return Vec::new();
    }
    let last = sides.len() - 1;
    sides
        .iter()
        .enumerate()
        .filter_map(|(i, side)| {
            let side = if i == 0 {
                LEAD_IN.replace(side, "")
            } else {
                std::borrow::Cow::Borrowed(*side)
            };
            let side = if i == last || i > 0 {
                TRAIL.replace(&side, "").into_owned()
            } else {
                side.into_owned()
            };
            let side = RANKING.replace(&side, "");
            let team = side.split_whitespace().collect::<Vec<_>>().join(" ");
            let words = team.split(' ').count();
            (team.chars().any(char::is_alphabetic) && words <= 5).then_some(team)
        })
        .collect()
}

/// Variant key shared by the feeds of one event: same country prefix, same
/// slot family, same start, same title. Titles that only differ in how the
/// teams are written are merged afterwards (see `same_event_title`).
pub fn feed_group_key(prefix: &str, slot: &EventSlot, starts_at: i64) -> String {
    format!(
        "ev|{}|{}|{starts_at}|{}",
        prefix.to_lowercase(),
        slot_family(&slot.slot),
        search_text::fold(&slot.title)
    )
}

#[cfg(test)]
mod test_event_slot {
    use super::*;

    fn unix(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> i64 {
        NaiveDate::from_ymd_opt(year, month, day)
            .unwrap()
            .and_hms_opt(hour, minute, 0)
            .unwrap()
            .and_utc()
            .timestamp()
    }

    /// 2026-11-29 21:05 ET, the moment of the report that prompted this.
    fn reference() -> i64 {
        unix(2026, 11, 30, 2, 5)
    }

    fn start(name: &str) -> Option<i64> {
        parse(name)?.time?.to_unix_near(reference())
    }

    #[test]
    fn parses_the_reported_names() {
        let main = parse(
            "US - NBA GAME 09 : GOLDEN STATE WARRIORS @ LA CLIPPERS NOV 29 – 8:30 PM ET / 1:30 AM UK (NOV 30)",
        )
        .unwrap();
        assert_eq!(main.slot, "NBA GAME 09");
        assert_eq!(main.title, "GOLDEN STATE WARRIORS @ LA CLIPPERS");
        assert_eq!(main.note, None);
        assert_eq!(
            main.time,
            Some(WrittenTime {
                date: Some((11, 29)),
                hour: 20,
                minute: 30,
                zone: Zone::Eastern
            })
        );
        // 8:30 PM EST is 01:30 UTC the next day.
        assert_eq!(
            main.time.unwrap().to_unix_near(reference()),
            Some(unix(2026, 11, 30, 1, 30))
        );

        let arena = parse(
            "US - NBA GAME 17 : WARRIORS @ LA CLIPPERS (LA CLIPPERS IN-ARENA) NOV 29 – 8:30 PM ET / NOV 30 – 1:30 AM UK",
        )
        .unwrap();
        assert_eq!(arena.slot, "NBA GAME 17");
        assert_eq!(arena.title, "WARRIORS @ LA CLIPPERS");
        assert_eq!(arena.note.as_deref(), Some("LA CLIPPERS IN-ARENA"));
        assert_eq!(arena.time, main.time);

        let espn =
            parse("US - ESPN+ 471 : WARRIORS @ KINGS DEC 1 – 10:00 PM ET / DEC 2 – 3:00 AM UK")
                .unwrap();
        assert_eq!(
            (espn.slot.as_str(), espn.title.as_str()),
            ("ESPN+ 471", "WARRIORS @ KINGS")
        );
        assert_eq!(
            start("US - ESPN+ 471 : WARRIORS @ KINGS DEC 1 – 10:00 PM ET / DEC 2 – 3:00 AM UK"),
            Some(unix(2026, 12, 2, 3, 0))
        );

        let ufc =
            parse("US - UFC 11 : CAGE WARRIORS 216 PRELIMS – DEC 05 – 01:00 PM ET / 06:00 PM UK")
                .unwrap();
        assert_eq!(
            (ufc.slot.as_str(), ufc.title.as_str()),
            ("UFC 11", "CAGE WARRIORS 216 PRELIMS")
        );
        assert_eq!(
            ufc.time.unwrap().to_unix_near(reference()),
            Some(unix(2026, 12, 5, 18, 0))
        );

        let flo = parse(
            "US - FLO 261 : Ice Hockey - Pelham Panthers vs Stratford Warriors (Home) - 27/11 19:30 ET - 28/11 00:30 UK",
        )
        .unwrap();
        assert_eq!(flo.slot, "FLO 261");
        assert_eq!(
            flo.title,
            "Ice Hockey - Pelham Panthers vs Stratford Warriors"
        );
        assert_eq!(flo.note.as_deref(), Some("Home"));
        assert_eq!(
            flo.time.unwrap().to_unix_near(reference()),
            Some(unix(2026, 11, 28, 0, 30))
        );

        let dazn =
            parse("SE - DAZN PPV 48 : X-ROADS WARRIORS @ DEVONSHIRE COUGARS NOV 29 – 07:00 PM GMT")
                .unwrap();
        assert_eq!(dazn.title, "X-ROADS WARRIORS @ DEVONSHIRE COUGARS");
        assert_eq!(
            dazn.time.unwrap().to_unix_near(reference()),
            Some(unix(2026, 11, 29, 19, 0))
        );

        let prime = parse("CA - PRIME 36 : CLIPPERS @ WARRIORS – NOV 29 – 3:28 PM ET / 8:28 PM UK")
            .unwrap();
        assert_eq!(prime.title, "CLIPPERS @ WARRIORS");
        assert_eq!(
            prime.time.unwrap().to_unix_near(reference()),
            Some(unix(2026, 11, 29, 20, 28))
        );
    }

    #[test]
    fn empty_slots_and_ordinary_channels() {
        for name in [
            "US - NBA GAME 11 :",
            "PPV - UFC 00 :",
            "US - UFC 27 : NO EVENT",
            "US - ESPN+ 501 : NO EVENT SCHEDULED",
            "SE - INNEBANDY PPV 79 : NO EVENT STREAMING",
            "US - BTN+ 60 HD : NO EVENT",
        ] {
            let slot = parse(name).unwrap();
            assert!(slot.is_empty(), "{name}");
            assert_eq!(slot.time, None);
            assert_eq!(slot.note, None);
        }
        assert_eq!(parse("US - NBA GAME 11 :").unwrap().slot, "NBA GAME 11");
        assert_eq!(parse("US - BTN+ 60 HD : NO EVENT").unwrap().slot, "BTN+ 60");
        // Permanent channels, with or without a colon.
        for name in [
            "US - NBA TEAMS - GOLDEN STATE WARRIORS FHD",
            "US - MLB TEAMS : CLEVELAND GUARDIANS",
            "US - COURT TV : LEGENDARY TRIALS HD",
            "US - ESPN 2 HD ◉",
            "US - CSI: CRIME SCENE INVESTIGATION FHD",
            "US - 9-1-1: NASHVILLE FHD",
            "UK - GOLD TV 24/7 | SHE-RA: PRINCESS OF POWER HD",
            "##### NBA GAMES #####",
        ] {
            assert_eq!(parse(name), None, "{name}");
        }
        // A numbered slot without a readable time is still an event slot.
        let untimed = parse("US - ESPN+ 12 : COLLEGE BASKETBALL TBD").unwrap();
        assert_eq!(untimed.title, "COLLEGE BASKETBALL TBD");
        assert_eq!(untimed.time, None);
    }

    #[test]
    fn other_written_forms() {
        // Time only: the date is the one nearest to the reference.
        let paramount =
            parse("US - PARAMOUNT 01 : UDINESE VS FIORENTINA – 7:20 AM ET / 12:20 PM UK").unwrap();
        assert_eq!(paramount.title, "UDINESE VS FIORENTINA");
        assert_eq!(paramount.time.unwrap().date, None);
        assert_eq!(
            paramount
                .time
                .unwrap()
                .to_unix_near(unix(2026, 11, 29, 15, 0)),
            Some(unix(2026, 11, 29, 12, 20))
        );
        // No slot label at all.
        let bare = parse("FR - EVERTON VS LIVERPOOL 12:00 UK").unwrap();
        assert_eq!(
            (bare.slot.as_str(), bare.title.as_str()),
            ("", "EVERTON VS LIVERPOOL")
        );
        assert_eq!(bare.time.unwrap().zone, Zone::Uk);
        let bare = parse("EN - CELTA DE VIGO - VILLARREAL 17:30 CET").unwrap();
        assert_eq!(bare.title, "CELTA DE VIGO - VILLARREAL");
        assert_eq!(
            parse("AR - OLYMPIQUE LYONNAIS VS MONACO 20:45 FR")
                .unwrap()
                .time
                .unwrap()
                .zone,
            Zone::CentralEurope
        );
        // 24h with a month name, CET; a note in front; event text with a colon.
        let se =
            parse("SE - TV4 PLAY PPV 2 : STUDIO: VÄSTERÅS SK - HAMMARBY IF NOV 29 – 02:00 PM CET")
                .unwrap();
        assert_eq!(se.title, "STUDIO: VÄSTERÅS SK - HAMMARBY IF");
        assert_eq!(
            se.time.unwrap().to_unix_near(reference()),
            Some(unix(2026, 11, 29, 13, 0))
        );
        let spanish = parse("US - UFC 02 : (ESPAÑOL) UFC BJJ 14: TACKETT VS WOJCIK – DEC 03 – 08:00 PM ET / DEC 04 – 01:00 AM UK").unwrap();
        assert_eq!(spanish.title, "UFC BJJ 14: TACKETT VS WOJCIK");
        assert_eq!(spanish.note.as_deref(), Some("ESPAÑOL"));
        // Parentheses that belong to the event stay in the title.
        let mat =
            parse("US - FLO 300 : Wrestling - Ohio Open (MAT 3) - 27/11 09:00 ET - 27/11 14:00 UK")
                .unwrap();
        assert_eq!(mat.title, "Wrestling - Ohio Open (MAT 3)");
        assert_eq!(mat.note, None);
        // 12 AM / 12 PM.
        assert_eq!(
            parse("US - UFC 05 : X – DEC 04 – 12:00 AM ET")
                .unwrap()
                .time
                .unwrap()
                .hour,
            0
        );
        assert_eq!(
            parse("US - UFC 05 : X – DEC 04 – 12:30 PM ET")
                .unwrap()
                .time
                .unwrap()
                .hour,
            12
        );
        // Nonsense times are not times.
        assert_eq!(
            parse("US - UFC 05 : X – DEC 04 – 13:00 PM ET")
                .unwrap()
                .time,
            None
        );
        assert_eq!(
            parse("US - UFC 05 : X – 31/13 10:00 ET").unwrap().time,
            None
        );
    }

    #[test]
    fn zones_follow_daylight_saving() {
        let at = |zone: Zone, y, m, d, h, min| {
            zone.to_unix(
                NaiveDate::from_ymd_opt(y, m, d)
                    .unwrap()
                    .and_hms_opt(h, min, 0)
                    .unwrap(),
            )
        };
        // US: summer time from the second Sunday of March (2026-03-08) to the
        // first Sunday of November (2026-11-01), switching at 02:00 local.
        assert_eq!(at(Zone::Eastern, 2026, 3, 7, 20, 0), unix(2026, 3, 8, 1, 0)); // EST
        assert_eq!(
            at(Zone::Eastern, 2026, 3, 8, 1, 59),
            unix(2026, 3, 8, 6, 59)
        ); // EST
        assert_eq!(at(Zone::Eastern, 2026, 3, 8, 3, 0), unix(2026, 3, 8, 7, 0)); // EDT
        assert_eq!(at(Zone::Eastern, 2026, 7, 4, 20, 0), unix(2026, 7, 5, 0, 0)); // EDT
        assert_eq!(
            at(Zone::Eastern, 2026, 10, 31, 20, 0),
            unix(2026, 11, 1, 0, 0)
        ); // EDT
        assert_eq!(
            at(Zone::Eastern, 2026, 11, 1, 3, 0),
            unix(2026, 11, 1, 8, 0)
        ); // EST
        assert_eq!(at(Zone::Pacific, 2026, 7, 4, 19, 0), unix(2026, 7, 5, 2, 0));
        assert_eq!(
            at(Zone::Central, 2026, 1, 10, 19, 0),
            unix(2026, 1, 11, 1, 0)
        );
        // Europe: last Sunday of March (2026-03-29) to last Sunday of October
        // (2026-10-25), switching at 01:00 UTC.
        assert_eq!(at(Zone::Uk, 2026, 3, 29, 0, 30), unix(2026, 3, 29, 0, 30)); // GMT
        assert_eq!(at(Zone::Uk, 2026, 3, 29, 2, 30), unix(2026, 3, 29, 1, 30)); // BST
        assert_eq!(at(Zone::Uk, 2026, 10, 24, 20, 0), unix(2026, 10, 24, 19, 0)); // BST
        assert_eq!(at(Zone::Uk, 2026, 10, 25, 20, 0), unix(2026, 10, 25, 20, 0)); // GMT
        assert_eq!(
            at(Zone::CentralEurope, 2026, 3, 28, 20, 0),
            unix(2026, 3, 28, 19, 0)
        ); // CET
        assert_eq!(
            at(Zone::CentralEurope, 2026, 3, 29, 3, 30),
            unix(2026, 3, 29, 1, 30)
        ); // CEST
        assert_eq!(
            at(Zone::CentralEurope, 2026, 8, 1, 20, 45),
            unix(2026, 8, 1, 18, 45)
        );
        assert_eq!(
            at(Zone::CentralEurope, 2026, 10, 25, 20, 45),
            unix(2026, 10, 25, 19, 45)
        ); // CET
        // No daylight saving.
        assert_eq!(at(Zone::Utc, 2026, 7, 1, 12, 0), unix(2026, 7, 1, 12, 0));
        assert_eq!(at(Zone::Mexico, 2026, 7, 1, 12, 0), unix(2026, 7, 1, 18, 0));

        // The weeks when the US has changed and Europe has not: ET and UK
        // are 4 hours apart in mid-March and after the last October Sunday.
        let gap = |y, m, d| at(Zone::Eastern, y, m, d, 12, 0) - at(Zone::Uk, y, m, d, 12, 0);
        assert_eq!(gap(2026, 3, 15), 4 * 3600);
        assert_eq!(gap(2026, 4, 15), 5 * 3600);
        assert_eq!(gap(2026, 10, 28), 4 * 3600);
        assert_eq!(gap(2026, 11, 15), 5 * 3600);
        // Other years: 2027 changes on March 14 / November 7 and March 28 /
        // October 31.
        assert_eq!(
            at(Zone::Eastern, 2027, 3, 14, 12, 0),
            unix(2027, 3, 14, 16, 0)
        );
        assert_eq!(
            at(Zone::Eastern, 2027, 11, 7, 12, 0),
            unix(2027, 11, 7, 17, 0)
        );
        assert_eq!(at(Zone::Uk, 2027, 3, 28, 12, 0), unix(2027, 3, 28, 11, 0));
        assert_eq!(at(Zone::Uk, 2027, 10, 31, 12, 0), unix(2027, 10, 31, 12, 0));
    }

    #[test]
    fn year_is_the_nearest_occurrence() {
        let dec_31 = WrittenTime {
            date: Some((12, 31)),
            hour: 20,
            minute: 0,
            zone: Zone::Eastern,
        };
        let jan_2 = WrittenTime {
            date: Some((1, 2)),
            ..dec_31
        };
        // Read on January 1: December 31 was yesterday, January 2 is tomorrow.
        let new_year = unix(2027, 1, 1, 12, 0);
        assert_eq!(dec_31.to_unix_near(new_year), Some(unix(2027, 1, 1, 1, 0)));
        assert_eq!(jan_2.to_unix_near(new_year), Some(unix(2027, 1, 3, 1, 0)));
        // Read on December 30: both are days away, in different years.
        let late_december = unix(2026, 12, 30, 12, 0);
        assert_eq!(
            dec_31.to_unix_near(late_december),
            Some(unix(2027, 1, 1, 1, 0))
        );
        assert_eq!(
            jan_2.to_unix_near(late_december),
            Some(unix(2027, 1, 3, 1, 0))
        );
        // February 29 only exists in a leap year.
        let leap = WrittenTime {
            date: Some((2, 29)),
            hour: 12,
            minute: 0,
            zone: Zone::Utc,
        };
        assert_eq!(
            leap.to_unix_near(unix(2027, 3, 1, 0, 0)),
            Some(unix(2028, 2, 29, 12, 0))
        );
        // Time only, read late at night: 01:00 means the coming night.
        let one_am = WrittenTime {
            date: None,
            hour: 1,
            minute: 0,
            zone: Zone::Utc,
        };
        assert_eq!(
            one_am.to_unix_near(unix(2026, 11, 29, 23, 0)),
            Some(unix(2026, 11, 30, 1, 0))
        );
        assert_eq!(
            one_am.to_unix_near(unix(2026, 11, 29, 3, 0)),
            Some(unix(2026, 11, 29, 1, 0))
        );
    }

    #[test]
    fn states_and_live_windows() {
        let start = 1_000_000;
        let end = start + live_window_secs("NBA GAME 09", "WARRIORS @ CLIPPERS");
        assert_eq!(end - start, 4 * 3600);
        assert_eq!(
            state_at(start - 1, Some(start), Some(end)),
            EventState::Upcoming
        );
        assert_eq!(state_at(start, Some(start), Some(end)), EventState::Live);
        assert_eq!(state_at(end - 1, Some(start), Some(end)), EventState::Live);
        assert_eq!(state_at(end, Some(start), Some(end)), EventState::Ended);
        assert_eq!(state_at(start, None, None), EventState::Unknown);
        assert_eq!(state_at(start + 10, Some(start), None), EventState::Ended);
        assert_eq!(
            live_window_secs("UFC 11", "CAGE WARRIORS 216 PRELIMS"),
            6 * 3600
        );
        assert_eq!(
            live_window_secs("FLO 001", "Cricket - England vs Australia"),
            8 * 3600
        );
        assert_eq!(
            live_window_secs("TSN+ 1", "HSBC RUGBY SVNS DUBAI: DAY 2"),
            8 * 3600
        );
        assert_eq!(
            live_window_secs("ESPN+ 187", "FOOTBALL – GOOD MORNING FOOTBALL"),
            4 * 3600
        );
    }

    #[test]
    fn feeds_of_one_event_are_recognized() {
        assert!(same_event_title(
            "WARRIORS @ LA CLIPPERS",
            "GOLDEN STATE WARRIORS @ LA CLIPPERS"
        ));
        assert!(same_event_title(
            "warriors @ la clippers",
            "WARRIORS @ LA CLIPPERS"
        ));
        assert!(same_event_title(
            "Pelham Panthers vs Stratford Warriors",
            "Pelham Panthers vs. Stratford Warriors"
        ));
        assert!(same_event_title("BFL 89", "BFL 89"));
        // Different fixtures at the same time.
        assert!(!same_event_title(
            "WARRIORS @ LA CLIPPERS",
            "CLIPPERS @ WARRIORS"
        ));
        assert!(!same_event_title(
            "WARRIORS @ LA CLIPPERS",
            "WARRIORS @ KINGS"
        ));
        assert!(!same_event_title(
            "MICHIGAN STATE @ OHIO STATE",
            "IOWA STATE @ KANSAS STATE"
        ));
        assert!(!same_event_title("BFL 89", "BFL 90"));
        assert!(!same_event_title("WARRIORS", "WARRIORS @ KINGS"));
        assert_eq!(slot_family("NBA GAME 09"), "nba game");
        assert_eq!(slot_family("ESPN+ 471"), "espn plus");
        assert_eq!(slot_family("TV4 PLAY PPV 2"), "tv play ppv");
        assert!(!same_event_title("FINAL", "WOMEN'S FINAL"));
        assert_eq!(slot_family(""), "");
        assert_eq!(family_label("NBA GAME 09"), "NBA GAME");
        assert_eq!(family_label("ESPN+ 471"), "ESPN+");
        assert_eq!(family_label("TV4 PLAY PPV 2"), "TV4 PLAY PPV");
    }

    #[test]
    fn teams_are_taken_from_fixture_titles() {
        assert_eq!(
            teams("GOLDEN STATE WARRIORS @ LA CLIPPERS"),
            vec!["GOLDEN STATE WARRIORS", "LA CLIPPERS"]
        );
        assert_eq!(
            teams("FÚTBOL MASCULINO NCAA - NC STATE @ #6 OREGON STATE (THIRD ROUND)"),
            vec!["NC STATE", "OREGON STATE"]
        );
        assert_eq!(teams("NBA ON TSN: HAWKS @ KNICKS"), vec!["HAWKS", "KNICKS"]);
        assert_eq!(
            teams("Ice Hockey - Pelham Panthers vs Stratford Warriors"),
            vec!["Pelham Panthers", "Stratford Warriors"]
        );
        assert_eq!(
            teams("RAIDERS @ BROWNS - NFL GAME PASS"),
            vec!["RAIDERS", "BROWNS"]
        );
        assert_eq!(
            teams("UDINESE VS FIORENTINA"),
            vec!["UDINESE", "FIORENTINA"]
        );
        assert_eq!(
            teams("UFC BJJ 14: TACKETT VS WOJCIK"),
            vec!["TACKETT", "WOJCIK"]
        );
        // Not fixtures.
        assert!(teams("CAGE WARRIORS 216 PRELIMS").is_empty());
        assert!(teams("NFL LIVE").is_empty());
        assert!(teams("").is_empty());
    }

    /// Manual survey of a real catalog (read-only; any copy will do):
    /// `OPEN_TV_EVENT_DB=/path/to/db.sqlite cargo test survey_real_names -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn survey_real_names() {
        let Ok(path) = std::env::var("OPEN_TV_EVENT_DB") else {
            println!("OPEN_TV_EVENT_DB not set");
            return;
        };
        let conn =
            rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                .unwrap();
        let reference: i64 = conn
            .query_row(
                "SELECT COALESCE(MAX(last_updated), 0) FROM sources",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let names: Vec<String> = conn
            .prepare("SELECT name FROM channels WHERE media_type = 0")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        let started = std::time::Instant::now();
        let parsed: Vec<(&String, Option<EventSlot>)> =
            names.iter().map(|name| (name, parse(name))).collect();
        println!(
            "parsed {} live names in {:?}, reference {reference}",
            names.len(),
            started.elapsed()
        );
        let mut counts = std::collections::BTreeMap::<&str, usize>::new();
        let mut examples = std::collections::BTreeMap::<&str, Vec<&str>>::new();
        let mut zones = std::collections::BTreeMap::<String, usize>::new();
        let mut notes = std::collections::BTreeMap::<String, usize>::new();
        for (name, slot) in &parsed {
            let colon = name.contains(" : ");
            let class = match slot {
                None if colon => "colon name, not an event",
                None if name.trim_end().ends_with(" :") => "trailing colon, not an event",
                None => continue,
                Some(slot) if slot.is_empty() => "empty slot",
                Some(slot) => match slot.time {
                    Some(time) => {
                        *zones.entry(format!("{:?}", time.zone)).or_default() += 1;
                        if let Some(note) = &slot.note {
                            *notes.entry(note.to_uppercase()).or_default() += 1;
                        }
                        assert!(time.to_unix_near(reference).is_some(), "{name}");
                        match (time.date.is_some(), colon) {
                            (true, _) => "full: title + date + time",
                            (false, true) => "time only (date inferred), slot",
                            (false, false) => "time only (date inferred), no slot",
                        }
                    }
                    None => "title but no readable time",
                },
            };
            *counts.entry(class).or_default() += 1;
            let list = examples.entry(class).or_default();
            if list.len() < 12 {
                list.push(name);
            }
        }
        let with_colon = names.iter().filter(|n| n.contains(" : ")).count();
        println!("live names containing ' : ': {with_colon}");
        for (class, count) in &counts {
            println!("{count:>6}  {class}");
        }
        for class in [
            "title but no readable time",
            "colon name, not an event",
            "trailing colon, not an event",
        ] {
            println!(
                "examples of '{class}': {:?}",
                examples.get(class).unwrap_or(&Vec::new())
            );
        }
        println!("zones: {zones:?}");
        let mut notes: Vec<_> = notes.into_iter().collect();
        notes.sort_by_key(|note| std::cmp::Reverse(note.1));
        println!(
            "feed notes ({} distinct): {:?}",
            notes.len(),
            &notes[..notes.len().min(25)]
        );
    }
}
