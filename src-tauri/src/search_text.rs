//! Text normalization for channel search.
//!
//! Provider catalogs name channels like `US - ESPN2 HD ◉` or
//! `EN - Birds of Prey [MULTI-SUB] - 1973`. Searching the raw name gives poor
//! results (`espn 2` does not find `ESPN2`, `canal plus` does not find
//! `CANAL+`, accents and non-ASCII case never match), so every channel stores
//! two derived strings:
//!
//! * `search_name`: the whole name, folded. This is what the full-text index
//!   tokenizes.
//! * `name_core`: the folded name without the country prefix, quality markers,
//!   bracket tags and release year. Ranking compares the query against it
//!   ("exact", "starts with", ...).
//!
//! The user's query goes through the same [`fold`], which is what makes both
//! sides comparable.

use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::canonical_combining_class;

/// Ordinary playable row.
pub const ROW_KIND_NORMAL: u8 = 0;
/// Event slot that currently carries nothing (`... : NO EVENT`).
pub const ROW_KIND_PLACEHOLDER: u8 = 1;
/// Provider section header such as `##### ESPN PLUS #####`.
pub const ROW_KIND_SEPARATOR: u8 = 2;

/// Tokens that describe the stream, not the channel.
pub(crate) const QUALITY_TOKENS: [&str; 11] = [
    "sd", "hd", "fhd", "uhd", "4k", "8k", "hevc", "raw", "hdr", "50fps", "60fps",
];

/// Folds text for matching: compatibility-decomposed, diacritics removed,
/// lower-cased, punctuation turned into single spaces, `+`/`&` spelled out and
/// a space inserted where a letter is followed by a digit (`ESPN2` ->
/// `espn 2`). The result only contains alphanumeric characters and single
/// spaces.
pub fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    // What the previous *source* character was, to place word breaks.
    let mut prev_alnum = false;
    let mut prev_letter = false;
    for c in text.nfkd() {
        if canonical_combining_class(c) != 0 {
            // Diacritic belonging to the previous character: drop it.
            continue;
        }
        if c.is_alphanumeric() {
            if prev_letter && c.is_numeric() {
                push_space(&mut out);
            }
            push_lower(&mut out, c);
            prev_alnum = true;
            prev_letter = !c.is_numeric();
            continue;
        }
        match c {
            '+' if prev_alnum => push_word(&mut out, "plus"),
            '&' => push_word(&mut out, "and"),
            _ => push_space(&mut out),
        }
        prev_alnum = false;
        prev_letter = false;
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

fn push_space(out: &mut String) {
    if !out.is_empty() && !out.ends_with(' ') {
        out.push(' ');
    }
}

fn push_word(out: &mut String, word: &str) {
    push_space(out);
    out.push_str(word);
    out.push(' ');
}

fn push_lower(out: &mut String, c: char) {
    match c {
        'ß' | 'ẞ' => out.push_str("ss"),
        // Final sigma is only a positional variant.
        'ς' => out.push('σ'),
        _ => out.extend(c.to_lowercase()),
    }
}

/// The text indexed for full-text search.
pub fn search_name(name: &str) -> String {
    fold(name)
}

/// The name as a person would say it: no country prefix (`US - `), bracket
/// tags (`[4K]`), trailing release year (` - 2019`) or quality markers.
/// Falls back to the fully folded name when nothing would be left.
pub fn name_core(name: &str) -> String {
    let without_prefix = strip_prefix_tag(name);
    let without_brackets = strip_bracket_tags(without_prefix);
    let without_year = strip_trailing_year(&without_brackets);
    let folded = fold(without_year);
    let core = folded
        .split(' ')
        .filter(|token| !QUALITY_TOKENS.contains(token))
        .collect::<Vec<_>>()
        .join(" ");
    if core.is_empty() { fold(name) } else { core }
}

/// Classifies rows that should not compete with real channels in results.
pub fn row_kind(name: &str) -> u8 {
    let trimmed = name.trim_start();
    if trimmed.starts_with("##") || !name.chars().any(char::is_alphanumeric) {
        return ROW_KIND_SEPARATOR;
    }
    let folded = format!(" {} ", fold(name));
    if folded.contains(" no event ") || folded.contains(" no match ") {
        return ROW_KIND_PLACEHOLDER;
    }
    ROW_KIND_NORMAL
}

/// Removes one leading `XX - ` tag (2-6 ASCII letters/digits/`+`).
pub(crate) fn strip_prefix_tag(name: &str) -> &str {
    let trimmed = name.trim_start();
    let tag_len = trimmed
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || *b == b'+')
        .count();
    if !(2..=6).contains(&tag_len) {
        return name;
    }
    let rest = &trimmed[tag_len..];
    let after_space = rest.trim_start();
    if after_space.len() == rest.len() || !after_space.starts_with('-') {
        return name;
    }
    let after_dash = &after_space[1..];
    let remainder = after_dash.trim_start();
    if remainder.len() == after_dash.len() || remainder.is_empty() {
        return name;
    }
    remainder
}

/// Replaces every `[...]` group with a space.
fn strip_bracket_tags(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut rest = name;
    while let Some(open) = rest.find('[') {
        match rest[open..].find(']') {
            Some(close) => {
                out.push_str(&rest[..open]);
                out.push(' ');
                rest = &rest[open + close + 1..];
            }
            None => break,
        }
    }
    out.push_str(rest);
    out
}

/// Removes a trailing ` - 19xx` / ` - 20xx`.
fn strip_trailing_year(name: &str) -> &str {
    let trimmed = name.trim_end();
    let bytes = trimmed.as_bytes();
    if bytes.len() < 7 || !trimmed.is_char_boundary(bytes.len() - 4) {
        return name;
    }
    let (head, year) = trimmed.split_at(bytes.len() - 4);
    if !year.bytes().all(|b| b.is_ascii_digit())
        || !(year.starts_with("19") || year.starts_with("20"))
    {
        return name;
    }
    let before_year = head.trim_end();
    if before_year.len() == head.len() || !before_year.ends_with('-') {
        return name;
    }
    let before_dash = &before_year[..before_year.len() - 1];
    let title = before_dash.trim_end();
    if title.len() == before_dash.len() || title.is_empty() {
        return name;
    }
    title
}

/// A search box query, folded and tokenized.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchQuery {
    /// The folded query, e.g. `espn 2` for `ESPN2 `.
    pub folded: String,
    /// The folded query split on spaces. Never empty.
    pub tokens: Vec<String>,
}

impl SearchQuery {
    /// Returns `None` when the query has no searchable character.
    pub fn parse(input: &str) -> Option<SearchQuery> {
        let folded = fold(input);
        if folded.is_empty() {
            return None;
        }
        let tokens = folded.split(' ').map(str::to_string).collect();
        Some(SearchQuery { folded, tokens })
    }

    /// Number of characters in the folded query.
    pub fn char_len(&self) -> usize {
        self.folded.chars().count()
    }

    /// FTS5 MATCH expression: every word must be present (in any order) and
    /// the last one may be a prefix, so results appear while typing.
    /// Tokens only contain alphanumerics, so quoting them is always safe.
    pub fn fts_match(&self) -> String {
        fts_match_for(&self.tokens)
    }

    /// FTS5 MATCH expression for the trigram index: every word must occur
    /// somewhere inside a name, not necessarily at the start of a word
    /// (`flix` finds `NETFLIX`). `None` when the query is too short for a
    /// meaningful substring search: a trigram needs 3 characters per word,
    /// and 3-letter fragments match far too much.
    pub fn substring_match(&self) -> Option<String> {
        if self.char_len() < 4 || self.tokens.iter().any(|t| t.chars().count() < 3) {
            return None;
        }
        let quoted: Vec<String> = self.tokens.iter().map(|t| format!("\"{t}\"")).collect();
        Some(quoted.join(" "))
    }

    /// The same query with some tokens replaced (typo correction).
    pub fn with_tokens(&self, tokens: Vec<String>) -> SearchQuery {
        SearchQuery {
            folded: tokens.join(" "),
            tokens,
        }
    }
}

fn fts_match_for(tokens: &[String]) -> String {
    let mut expr = String::new();
    for (i, token) in tokens.iter().enumerate() {
        if i > 0 {
            expr.push(' ');
        }
        expr.push('"');
        expr.push_str(token);
        expr.push('"');
        if i == tokens.len() - 1 {
            expr.push('*');
        }
    }
    expr
}

/// Smallest string that sorts after every string starting with `prefix`
/// (binary collation), for index range scans `>= prefix AND < upper_bound`.
pub fn prefix_upper_bound(prefix: &str) -> String {
    format!("{prefix}\u{10FFFF}")
}

/// How many edits a mistyped word of `len` characters may be away from the
/// word that was meant. Short words are not corrected: nearly every 2-3
/// letter string is one edit away from some real word.
pub fn max_typos(len: usize) -> usize {
    match len {
        0..=3 => 0,
        4..=5 => 1,
        _ => 2,
    }
}

/// Optimal-string-alignment distance (insert, delete, substitute, swap two
/// adjacent characters), or `None` when it exceeds `max`.
pub fn bounded_edit_distance(a: &[char], b: &[char], max: usize) -> Option<usize> {
    if a.len().abs_diff(b.len()) > max {
        return None;
    }
    let width = b.len() + 1;
    let mut before_previous: Vec<usize> = vec![0; width];
    let mut previous: Vec<usize> = (0..width).collect();
    let mut current: Vec<usize> = vec![0; width];
    for i in 1..=a.len() {
        current[0] = i;
        let mut row_min = current[0];
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut best = (previous[j] + 1)
                .min(current[j - 1] + 1)
                .min(previous[j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(before_previous[j - 2] + 1);
            }
            current[j] = best;
            row_min = row_min.min(best);
        }
        if row_min > max {
            return None;
        }
        std::mem::swap(&mut before_previous, &mut previous);
        std::mem::swap(&mut previous, &mut current);
    }
    let distance = previous[b.len()];
    (distance <= max).then_some(distance)
}

/// Picks the vocabulary word a mistyped `token` most likely stands for: the
/// closest word within [`max_typos`], and among equally close words the one
/// used by the most channels. Numbers are never corrected.
pub fn best_correction<'a>(
    token: &str,
    vocabulary: impl IntoIterator<Item = (&'a str, u32)>,
) -> Option<&'a str> {
    let token_chars: Vec<char> = token.chars().collect();
    let max = max_typos(token_chars.len());
    if max == 0 || token_chars.iter().all(|c| c.is_numeric()) {
        return None;
    }
    let mut best: Option<(usize, u32, &'a str)> = None;
    let mut term_chars: Vec<char> = Vec::new();
    for (term, doc_count) in vocabulary {
        // Byte length bounds char length from above; cheap pre-filter.
        if term.len() + max < token_chars.len() {
            continue;
        }
        term_chars.clear();
        term_chars.extend(term.chars());
        let Some(distance) = bounded_edit_distance(&token_chars, &term_chars, max) else {
            continue;
        };
        if distance == 0 {
            return Some(term);
        }
        let better = match best {
            None => true,
            Some((best_distance, best_count, best_term)) => {
                (distance, std::cmp::Reverse(doc_count), term)
                    < (best_distance, std::cmp::Reverse(best_count), best_term)
            }
        };
        if better {
            best = Some((distance, doc_count, term));
        }
    }
    best.map(|(_, _, term)| term)
}

/// The pieces of a provider channel name, for display.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize)]
pub struct NameParts {
    /// The name without provider decoration, in its original spelling:
    /// `EN - John Wick 4K [MULTI-SUB] - 2014` -> `John Wick`.
    pub title: String,
    /// Leading country / language tag (`US`, `EN`, `VIP`), upper-cased.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prefix: Option<String>,
    /// Release year, when the name ends with ` - YYYY`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub year: Option<u16>,
    /// Quality markers found at the end of the name or in bracket tags,
    /// upper-cased and without duplicates (`FHD`, `4K`, `HEVC`).
    pub quality: Vec<String>,
    /// Other bracket tags, as written (`MULTI-SUB`, `VOSTFR`).
    pub tags: Vec<String>,
}

impl NameParts {
    /// What tells this row apart from its variants, for a version picker:
    /// `EN · 4K · MULTI-SUB`. Empty when the name has no decoration.
    pub fn label(&self) -> String {
        self.prefix
            .iter()
            .chain(self.quality.iter())
            .chain(self.tags.iter())
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(" · ")
    }
}

/// The leading `XX - ` tag of a name, if it has one.
pub fn prefix_tag(name: &str) -> Option<&str> {
    if strip_prefix_tag(name).len() == name.len() {
        return None;
    }
    let trimmed = name.trim_start();
    let tag_len = trimmed
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || *b == b'+')
        .count();
    Some(&trimmed[..tag_len])
}

/// The release year a name ends with (` - 2019`, optionally followed by
/// bracket tags), if any.
pub fn trailing_year(name: &str) -> Option<u16> {
    let without_brackets = strip_bracket_tags(strip_prefix_tag(name));
    let trimmed = without_brackets.trim_end();
    if strip_trailing_year(trimmed).len() == trimmed.len() {
        return None;
    }
    trimmed[trimmed.len() - 4..].parse().ok()
}

/// Key shared by the rows that are the same title in different forms, or
/// `None` for rows that are never merged (episodes, separators, empty event
/// slots). `core` must be `name_core(name)`.
///
/// * Live: country prefix + core name. `US - ESPN HD` and `US - ESPN FHD`
///   share a key; `LAT - ESPN HD` is a different channel and does not.
/// * Movies and series: core name + release year. The prefix is the
///   language there, so `EN - Joker - 2019` and `FR - Joker - 2019` share a
///   key, while `Joker - 1989` does not.
pub fn variant_key(name: &str, core: &str, media_type: u8, is_episode: bool) -> Option<String> {
    if is_episode || row_kind(name) != ROW_KIND_NORMAL {
        return None;
    }
    if media_type == 0 {
        let prefix = prefix_tag(name).map(str::to_lowercase).unwrap_or_default();
        return Some(format!("{prefix}|{core}"));
    }
    Some(match trailing_year(name) {
        Some(year) => format!("{core}|{year}"),
        None => format!("{core}|"),
    })
}

/// Everything stored about a channel that is derived from its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Derived {
    pub search_name: String,
    pub name_core: String,
    pub row_kind: u8,
    pub variant_key: Option<String>,
    /// Start of the event an event slot carries (unix seconds).
    pub event_start: Option<i64>,
    /// `event_start` plus the estimated live window.
    pub event_end_estimate: Option<i64>,
    /// 0 for the main feed of an event, 1 for an alternate feed.
    pub event_feed: u8,
    /// Leading country / language tag, upper-cased (`US`, `EN`).
    pub prefix: Option<String>,
    /// What title sorting orders by: see [`sort_title`].
    pub sort_title: String,
    /// Release year of a movie or series, when the name ends with one.
    pub year: Option<u16>,
}

/// Derives the stored name columns. For live event slots (see
/// `event_slot`) the core name is the event title rather than the whole
/// string with its slot number and times, an empty slot is a placeholder
/// row, and the feeds of one event share a variant key. `reference` (unix
/// seconds, normally the time of the import) anchors dates without a year.
pub fn derive(name: &str, media_type: u8, is_episode: bool, reference: i64) -> Derived {
    let mut derived = derive_columns(name, media_type, is_episode, reference);
    derived.sort_title = sort_title(&derived.name_core, derived.prefix.as_deref());
    derived.year = (media_type != 0).then(|| trailing_year(name)).flatten();
    derived
}

/// Articles dropped from the front of a title for sorting, by the language
/// the country / language prefix stands for. English `the` is dropped for
/// every prefix (English titles are listed under all of them); English `a`
/// and `an` are not dropped under the Romance-language prefixes, where a
/// leading `a` is usually a preposition (`À bout de souffle`, `A ciegas`).
const ARTICLES: [Language; 5] = [
    Language {
        prefixes: &["FR", "BE", "QC"],
        articles: &["le", "la", "les", "l", "un", "une"],
        english_a: false,
    },
    Language {
        prefixes: &[
            "ES", "LAT", "LATINO", "MX", "ARG", "COL", "CHL", "PER", "UY",
        ],
        articles: &["el", "la", "los", "las", "un", "una"],
        english_a: false,
    },
    Language {
        prefixes: &["DE", "GE", "AT"],
        articles: &["der", "die", "das", "ein", "eine"],
        english_a: true,
    },
    Language {
        prefixes: &["IT"],
        articles: &["il", "lo", "la", "gli", "le", "l", "un", "uno", "una"],
        english_a: false,
    },
    Language {
        prefixes: &["PT", "BR"],
        articles: &["o", "a", "os", "as", "um", "uma"],
        english_a: false,
    },
];

struct Language {
    prefixes: &'static [&'static str],
    articles: &'static [&'static str],
    /// Whether English `a` / `an` are also dropped under these prefixes.
    english_a: bool,
}

/// The key title sorting orders by: the core name (folded, lower-case,
/// without prefix, quality, tags and year) without a leading article, so
/// `EN - The Matrix - 1999` sorts under M. Digits sort before letters, which
/// puts titles starting with a number first. A title that is only an
/// article keeps it.
pub fn sort_title(core: &str, prefix: Option<&str>) -> String {
    let Some((first, rest)) = core.split_once(' ') else {
        return core.to_string();
    };
    let prefix = prefix.unwrap_or_default().to_uppercase();
    let language = ARTICLES
        .iter()
        .find(|language| language.prefixes.contains(&prefix.as_str()));
    let is_article = first == "the"
        || language.is_some_and(|language| language.articles.contains(&first))
        || (matches!(first, "a" | "an") && language.is_none_or(|language| language.english_a));
    if is_article && !rest.is_empty() {
        rest.to_string()
    } else {
        core.to_string()
    }
}

fn derive_columns(name: &str, media_type: u8, is_episode: bool, reference: i64) -> Derived {
    // A numbered slot with text but no readable time (`NCAAF 01 : ESPN`,
    // a pointer to another channel) is left as an ordinary name: its text is
    // not known to be an event title.
    let event = (media_type == 0 && !is_episode && row_kind(name) != ROW_KIND_SEPARATOR)
        .then(|| crate::event_slot::parse(name))
        .flatten()
        .filter(|event| event.is_empty() || event.time.is_some());
    let Some(event) = event else {
        let name_core = name_core(name);
        return Derived {
            search_name: search_name(name),
            row_kind: row_kind(name),
            variant_key: variant_key(name, &name_core, media_type, is_episode),
            name_core,
            event_start: None,
            event_end_estimate: None,
            event_feed: 0,
            prefix: prefix_tag(name).map(str::to_uppercase),
            sort_title: String::new(),
            year: None,
        };
    };
    let prefix = prefix_tag(name).unwrap_or_default();
    if event.is_empty() {
        let core = fold(&event.slot);
        return Derived {
            search_name: search_name(name),
            name_core: if core.is_empty() { fold(name) } else { core },
            row_kind: ROW_KIND_PLACEHOLDER,
            variant_key: None,
            event_start: None,
            event_end_estimate: None,
            event_feed: 0,
            prefix: prefix_tag(name).map(str::to_uppercase),
            sort_title: String::new(),
            year: None,
        };
    }
    let core = fold(&event.title);
    let name_core = if core.is_empty() { fold(name) } else { core };
    let event_start = event.time.and_then(|time| time.to_unix_near(reference));
    Derived {
        search_name: search_name(name),
        row_kind: ROW_KIND_NORMAL,
        variant_key: Some(match event_start {
            Some(start) => crate::event_slot::feed_group_key(prefix, &event, start),
            None => format!("{}|{name_core}", prefix.to_lowercase()),
        }),
        event_end_estimate: event_start
            .map(|start| start + crate::event_slot::live_window_secs(&event.slot, &event.title)),
        event_start,
        event_feed: u8::from(event.note.is_some()),
        name_core,
        prefix: prefix_tag(name).map(str::to_uppercase),
        sort_title: String::new(),
        year: None,
    }
}

fn is_quality_token(token: &str) -> bool {
    QUALITY_TOKENS.contains(&fold(token).as_str())
}

/// Splits a provider name into a display title and its decoration.
pub fn name_parts(name: &str) -> NameParts {
    let prefix = prefix_tag(name).map(str::to_uppercase);
    let mut quality: Vec<String> = Vec::new();
    let mut add_quality = |token: &str| {
        let token = fold(token).to_uppercase();
        if !quality.contains(&token) {
            quality.push(token);
        }
    };
    // Bracket tags.
    let mut tags = Vec::new();
    let mut rest = strip_prefix_tag(name);
    let mut without_brackets = String::with_capacity(rest.len());
    while let Some(open) = rest.find('[') {
        let Some(close) = rest[open..].find(']') else {
            break;
        };
        without_brackets.push_str(&rest[..open]);
        without_brackets.push(' ');
        let tag = rest[open + 1..open + close].trim();
        if is_quality_token(tag) {
            add_quality(tag);
        } else if !tag.is_empty() {
            tags.push(tag.to_string());
        }
        rest = &rest[open + close + 1..];
    }
    without_brackets.push_str(rest);
    let year = trailing_year(name);
    let without_year = strip_trailing_year(&without_brackets);
    // Trailing quality markers and symbols ("HD ◉") are decoration.
    let mut words: Vec<&str> = without_year.split_whitespace().collect();
    let mut trailing_quality = Vec::new();
    while let Some(last) = words.last() {
        if is_quality_token(last) {
            trailing_quality.push(*last);
        } else if last.chars().any(char::is_alphanumeric) {
            break;
        }
        words.pop();
    }
    for token in trailing_quality.iter().rev() {
        add_quality(token);
    }
    let mut title = words.join(" ");
    if title.is_empty() {
        title = name.trim().to_string();
    }
    NameParts {
        title,
        prefix,
        year,
        quality,
        tags,
    }
}

#[cfg(test)]
mod test_search_text {
    use super::*;

    #[test]
    fn fold_makes_spelling_variants_equal() {
        assert_eq!(fold("US - ESPN2 HD ◉"), "us espn 2 hd");
        assert_eq!(fold("espn 2"), fold("ESPN2"));
        assert_eq!(fold("FR - CANAL+ GRAND ECRAN"), "fr canal plus grand ecran");
        assert_eq!(fold("canal plus"), fold("Canal+"));
        assert_eq!(fold("A&E"), "a and e");
        assert_eq!(fold("Pokémon"), "pokemon");
        assert_eq!(
            fold("Pięćdziesiąt twarzy Greya"),
            "piecdziesiat twarzy greya"
        );
        assert_eq!(fold("Κρήτη TV"), "κρητη tv");
        assert_eq!(fold("κρήτη"), fold("ΚΡΉΤΗ"));
        assert_eq!(fold("Straße"), "strasse");
        assert_eq!(fold("ΟΔΟΣ"), fold("οδός"));
        assert_eq!(fold("FR - CANAL+ FHD ²"), "fr canal plus fhd 2");
    }

    #[test]
    fn fold_output_is_alphanumerics_and_single_spaces() {
        for input in [
            "  ##### ESPN   PLUS #####  ",
            "a__b%c\"d'e",
            "24/7 | NETFLIX: TV",
            "+ & +",
            "TF1",
            "4K",
            "باب الحارة 8",
        ] {
            let folded = fold(input);
            assert!(
                !folded.starts_with(' ') && !folded.ends_with(' '),
                "{folded:?}"
            );
            assert!(!folded.contains("  "), "{folded:?}");
            assert!(
                folded.chars().all(|c| c.is_alphanumeric() || c == ' '),
                "{folded:?}"
            );
        }
        assert_eq!(fold("TF1"), "tf 1");
        assert_eq!(fold("4K"), "4k");
        assert_eq!(fold("+"), "");
        assert_eq!(fold(""), "");
        assert_eq!(fold("a__b%c"), "a b c");
    }

    #[test]
    fn name_core_strips_provider_decoration() {
        assert_eq!(name_core("US - ESPN2 HD ◉"), "espn 2");
        assert_eq!(name_core("VIP - ESPN 4K"), "espn");
        assert_eq!(
            name_core("FR - CANAL+ GRAND ECRAN HEVC"),
            "canal plus grand ecran"
        );
        assert_eq!(
            name_core("EN - Birds of Prey [MULTI-SUB] - 1973"),
            "birds of prey"
        );
        assert_eq!(name_core("EAR - John Wick - 2014 [4K]"), "john wick");
        assert_eq!(
            name_core("EN - John Wick 4K [MULTI-SUB] - 2014"),
            "john wick"
        );
        assert_eq!(name_core("##### ESPN PLUS #####"), "espn plus");
        assert_eq!(name_core("UK - BBC ONE LONDON FHD"), "bbc one london");
        // Only one prefix tag is removed; the language tag stays searchable.
        assert_eq!(
            name_core("IN - TAMIL - Love Oh Love - 2026"),
            "tamil love oh love"
        );
        // Not a prefix tag: too long, or no " - " separator.
        assert_eq!(name_core("Discovery - Science"), "discovery science");
        assert_eq!(name_core("F1-TV"), "f 1 tv");
        // A year that is the whole title is kept.
        assert_eq!(name_core("EN - 1917 - 2019"), "1917");
        assert_eq!(name_core("1984"), "1984");
        // Never empty when the name has content.
        assert_eq!(name_core("HD"), "hd");
        assert_eq!(name_core("US - HD"), "us hd");
    }

    #[test]
    fn row_kind_detects_separators_and_placeholders() {
        assert_eq!(row_kind("##### ESPN PLUS #####"), ROW_KIND_SEPARATOR);
        assert_eq!(row_kind("  ### CAMBODIA ###"), ROW_KIND_SEPARATOR);
        assert_eq!(row_kind("-----"), ROW_KIND_SEPARATOR);
        assert_eq!(
            row_kind("SE - DAZN PPV 81 : NO EVENT STREAMING"),
            ROW_KIND_PLACEHOLDER
        );
        assert_eq!(row_kind("US - BTN+ 60 HD : no match"), ROW_KIND_PLACEHOLDER);
        assert_eq!(row_kind("US - ESPN HD"), ROW_KIND_NORMAL);
        assert_eq!(row_kind("EN - Casino Eventful"), ROW_KIND_NORMAL);
        assert_eq!(row_kind("#1 Hits"), ROW_KIND_NORMAL);
    }

    #[test]
    fn query_is_parsed_into_a_safe_match_expression() {
        assert_eq!(SearchQuery::parse("   "), None);
        assert_eq!(SearchQuery::parse("\"*+"), None);
        let q = SearchQuery::parse(" ESPN2 ").unwrap();
        assert_eq!(q.folded, "espn 2");
        assert_eq!(q.tokens, vec!["espn", "2"]);
        assert_eq!(q.fts_match(), r#""espn" "2"*"#);
        assert_eq!(q.char_len(), 6);
        let q = SearchQuery::parse("john").unwrap();
        assert_eq!(q.fts_match(), r#""john"*"#);
        // FTS syntax typed by the user is neutralized.
        let q = SearchQuery::parse(r#"bbc" OR NEAR(one) -two col:x*"#).unwrap();
        assert_eq!(q.fts_match(), r#""bbc" "or" "near" "one" "two" "col" "x"*"#);
        assert_eq!(q.substring_match(), None); // "x" is too short
        let q = SearchQuery::parse("flix").unwrap();
        assert_eq!(q.substring_match().as_deref(), Some(r#""flix""#));
        let q = SearchQuery::parse("Sky Sports").unwrap();
        assert_eq!(q.substring_match().as_deref(), Some(r#""sky" "sports""#));
        assert_eq!(SearchQuery::parse("bbc").unwrap().substring_match(), None);
        assert_eq!(
            SearchQuery::parse("espn 2").unwrap().substring_match(),
            None
        );
        let q = SearchQuery::parse("café").unwrap();
        assert_eq!(q.fts_match(), r#""cafe"*"#);
        assert_eq!(
            q.with_tokens(vec!["coffee".into()]).fts_match(),
            r#""coffee"*"#
        );
    }

    #[test]
    fn prefix_upper_bound_brackets_the_prefix() {
        let upper = prefix_upper_bound("es");
        assert!("es" < upper.as_str());
        assert!("espn" < upper.as_str());
        assert!("es\u{FFFD}zz" < upper.as_str());
        assert!("et" > upper.as_str());
    }

    fn distance(a: &str, b: &str, max: usize) -> Option<usize> {
        let a: Vec<char> = a.chars().collect();
        let b: Vec<char> = b.chars().collect();
        bounded_edit_distance(&a, &b, max)
    }

    #[test]
    fn edit_distance_counts_single_edits_and_swaps() {
        assert_eq!(distance("espn", "espn", 2), Some(0));
        assert_eq!(distance("esnp", "espn", 2), Some(1)); // swap
        assert_eq!(distance("netflx", "netflix", 2), Some(1)); // missing letter
        assert_eq!(distance("netfflix", "netflix", 2), Some(1)); // extra letter
        assert_eq!(distance("netflox", "netflix", 2), Some(1)); // wrong letter
        assert_eq!(distance("discovry", "discovery", 1), Some(1));
        assert_eq!(distance("kitten", "sitting", 3), Some(3));
        assert_eq!(distance("kitten", "sitting", 2), None);
        assert_eq!(distance("", "abc", 3), Some(3));
        assert_eq!(distance("abc", "", 2), None);
        assert_eq!(distance("ab", "ba", 1), Some(1));
        assert_eq!(distance("κρητη", "κριτη", 1), Some(1));
        // Symmetric.
        for (a, b) in [("esnp", "espn"), ("sprots", "sports"), ("abcd", "badc")] {
            assert_eq!(distance(a, b, 4), distance(b, a, 4));
        }
    }

    #[test]
    fn correction_prefers_closest_then_most_common() {
        let vocabulary = [
            ("espn", 723),
            ("esne", 1),
            ("esp", 8),
            ("john", 268),
            ("josh", 18),
            ("jon", 16),
            ("eurosport", 157),
            ("netflix", 190),
            ("sports", 838),
            ("sport", 1014),
            ("spots", 31),
            ("2049", 5),
        ];
        let correct = |token: &str| best_correction(token, vocabulary.iter().copied());
        assert_eq!(correct("esnp"), Some("espn"));
        assert_eq!(correct("jonh"), Some("john"));
        assert_eq!(correct("eurosprt"), Some("eurosport"));
        assert_eq!(correct("netflx"), Some("netflix"));
        // Distance 1 ("sports") beats the more common distance-2 "sport".
        assert_eq!(correct("sprots"), Some("sports"));
        // Too short to guess, numbers, and words with nothing close.
        assert_eq!(correct("esn"), None);
        assert_eq!(correct("2048"), None);
        assert_eq!(correct("zzqxw"), None);
        assert_eq!(max_typos(3), 0);
        assert_eq!(max_typos(4), 1);
        assert_eq!(max_typos(6), 2);
    }

    #[test]
    fn name_parts_split_title_and_decoration() {
        let p = name_parts("EN - John Wick 4K [MULTI-SUB] - 2014");
        assert_eq!(p.title, "John Wick");
        assert_eq!(p.prefix.as_deref(), Some("EN"));
        assert_eq!(p.year, Some(2014));
        assert_eq!(p.quality, vec!["4K"]);
        assert_eq!(p.tags, vec!["MULTI-SUB"]);
        assert_eq!(p.label(), "EN · 4K · MULTI-SUB");
        assert_eq!(name_parts("Pokémon").label(), "");

        let p = name_parts("EAR - John Wick - 2014 [4K]");
        assert_eq!((p.title.as_str(), p.year), ("John Wick", Some(2014)));
        assert_eq!(p.quality, vec!["4K"]);
        assert!(p.tags.is_empty());

        let p = name_parts("US - ESPN 2 HD ◉");
        assert_eq!(p.title, "ESPN 2");
        assert_eq!(p.prefix.as_deref(), Some("US"));
        assert_eq!(p.quality, vec!["HD"]);
        assert_eq!(p.year, None);

        let p = name_parts("FR - TF1 4K HDR");
        assert_eq!(p.title, "TF1");
        assert_eq!(p.quality, vec!["4K", "HDR"]);

        // A quality word in the middle belongs to the title.
        let p = name_parts("IT - DAZN SERIE A 1 HD JUVENTUS");
        assert_eq!(p.title, "DAZN SERIE A 1 HD JUVENTUS");
        assert!(p.quality.is_empty());

        let p = name_parts("Pokémon");
        assert_eq!(p.title, "Pokémon");
        assert_eq!(p.prefix, None);

        // Never an empty title.
        assert_eq!(name_parts("US - HD").title, "US - HD");
        assert_eq!(name_parts("##### ESPN PLUS #####").title, "##### ESPN PLUS");
        assert_eq!(name_parts("EN - 1917 - 2019").title, "1917");
        assert_eq!(name_parts("EN - 1917 - 2019").year, Some(2019));
        assert_eq!(trailing_year("1984"), None);
        assert_eq!(prefix_tag("Discovery - Science"), None);
        assert_eq!(prefix_tag("  uk - BBC ONE"), Some("uk"));
    }

    #[test]
    fn variant_key_groups_forms_of_one_title() {
        let key =
            |name: &str, media_type: u8| variant_key(name, &name_core(name), media_type, false);
        // Live: same country, different quality.
        assert_eq!(key("US - ESPN HD ◉", 0), Some("us|espn".to_string()));
        assert_eq!(key("US - ESPN HD ◉", 0), key("US - ESPN FHD", 0));
        assert_eq!(key("US - ESPN2 HD", 0), key("US - ESPN 2 4K", 0));
        assert_ne!(key("US - ESPN HD", 0), key("LAT - ESPN HD", 0));
        assert_ne!(key("US - ESPN HD", 0), key("US - ESPN 2 HD", 0));
        assert_eq!(key("ESPN", 0), Some("|espn".to_string()));
        // Movies: language and quality differ, title and year do not.
        assert_eq!(key("EN - Joker - 2019", 1), Some("joker|2019".to_string()));
        assert_eq!(
            key("EN - Joker - 2019", 1),
            key("FR - Joker [MULTI-SUB] - 2019", 1)
        );
        assert_eq!(
            key("EN - Joker - 2019", 1),
            key("EAR - Joker - 2019 [4K]", 1)
        );
        assert_ne!(key("EN - Joker - 2019", 1), key("EN - Joker - 1989", 1));
        assert_ne!(key("EN - Joker - 2019", 1), key("EN - Joker", 1));
        assert_eq!(key("EN - Doctor Who", 2), Some("doctor who|".to_string()));
        // Never merged.
        assert_eq!(key("##### ESPN PLUS #####", 0), None);
        assert_eq!(key("US - ESPN+ 345 : NO EVENT", 0), None);
        assert_eq!(variant_key("S01E01", "s 01e 01", 1, true), None);
    }

    #[test]
    fn derive_treats_event_slots_specially() {
        // 2026-11-30 02:05 UTC.
        let reference = 1_796_004_300;
        let main = derive(
            "US - NBA GAME 09 : GOLDEN STATE WARRIORS @ LA CLIPPERS NOV 29 – 8:30 PM ET / 1:30 AM UK (NOV 30)",
            0,
            false,
            reference,
        );
        assert_eq!(main.name_core, "golden state warriors la clippers");
        assert!(
            main.search_name
                .starts_with("us nba game 09 golden state warriors")
        );
        assert_eq!(main.row_kind, ROW_KIND_NORMAL);
        assert_eq!(main.event_start, Some(1_796_002_200)); // 2026-11-30 01:30 UTC
        assert_eq!(main.event_end_estimate, Some(1_796_002_200 + 4 * 3600));
        assert_eq!(main.event_feed, 0);
        assert_eq!(
            main.variant_key.as_deref(),
            Some("ev|us|nba game|1796002200|golden state warriors la clippers")
        );
        let arena = derive(
            "US - NBA GAME 17 : WARRIORS @ LA CLIPPERS (LA CLIPPERS IN-ARENA) NOV 29 – 8:30 PM ET / NOV 30 – 1:30 AM UK",
            0,
            false,
            reference,
        );
        assert_eq!(arena.name_core, "warriors la clippers");
        assert_eq!(arena.event_feed, 1);
        assert_eq!(arena.event_start, main.event_start);

        let empty = derive("US - NBA GAME 11 :", 0, false, reference);
        assert_eq!(empty.name_core, "nba game 11");
        assert_eq!(empty.row_kind, ROW_KIND_PLACEHOLDER);
        assert_eq!((empty.variant_key, empty.event_start), (None, None));
        let no_event = derive("US - UFC 27 : NO EVENT", 0, false, reference);
        assert_eq!(
            (no_event.row_kind, no_event.name_core.as_str()),
            (ROW_KIND_PLACEHOLDER, "ufc 27")
        );

        // Ordinary channels, movies and separators are untouched.
        let team = derive(
            "US - NBA TEAMS - GOLDEN STATE WARRIORS FHD",
            0,
            false,
            reference,
        );
        assert_eq!(team.name_core, "nba teams golden state warriors");
        assert_eq!(
            team.variant_key.as_deref(),
            Some("us|nba teams golden state warriors")
        );
        assert_eq!((team.event_start, team.event_feed), (None, 0));
        assert_eq!(team.prefix.as_deref(), Some("US"));
        assert_eq!(main.prefix.as_deref(), Some("US"));
        assert_eq!(empty.prefix.as_deref(), Some("US"));
        assert_eq!(
            derive("  uk - BBC ONE", 0, false, reference)
                .prefix
                .as_deref(),
            Some("UK")
        );
        assert_eq!(
            derive("Discovery - Science", 0, false, reference).prefix,
            None
        );
        let movie = derive("EN - The 15:17 to Paris - 2018", 1, false, reference);
        assert_eq!(movie.event_start, None);
        assert_eq!(
            movie.variant_key.as_deref(),
            Some("the 15 17 to paris|2018")
        );
        // A numbered slot without a time stays an ordinary name.
        let pointer = derive("US - NCAAF 01 : ESPN", 0, false, reference);
        assert_eq!(pointer.name_core, "ncaaf 01 espn");
        assert_eq!(
            (pointer.row_kind, pointer.event_start),
            (ROW_KIND_NORMAL, None)
        );
        assert_eq!(pointer.variant_key.as_deref(), Some("us|ncaaf 01 espn"));
        let separator = derive(
            "##### NBA GAME 01 : X NOV 29 – 8:30 PM ET #####",
            0,
            false,
            reference,
        );
        assert_eq!(
            (separator.row_kind, separator.event_start),
            (ROW_KIND_SEPARATOR, None)
        );
    }

    #[test]
    fn sort_title_drops_a_leading_article_by_language() {
        let key = |name: &str| {
            let derived = derive(name, 1, false, 0);
            derived.sort_title
        };
        assert_eq!(key("EN - The Matrix - 1999"), "matrix");
        assert_eq!(key("EN - A Quiet Place - 2018"), "quiet place");
        assert_eq!(key("EN - An Education - 2009"), "education");
        assert_eq!(key("EAR - The Hateful Eight - 2015 [4K]"), "hateful eight");
        // English titles under other prefixes still lose "the".
        assert_eq!(
            key("DE - The Last Days on Mars - 2013"),
            "last days on mars"
        );
        assert_eq!(key("FR - The Artist - 2011"), "artist");
        // Each language's own articles, only under its own prefix.
        assert_eq!(
            key("FR - Le Fabuleux Destin d'Amélie Poulain - 2001"),
            "fabuleux destin d amelie poulain"
        );
        assert_eq!(key("FR - L'Auberge espagnole - 2002"), "auberge espagnole");
        assert_eq!(
            key("ES - El Laberinto del Fauno - 2006"),
            "laberinto del fauno"
        );
        assert_eq!(key("DE - Das Boot - 1981"), "boot");
        assert_eq!(key("IT - La Vita è Bella - 1997"), "vita e bella");
        assert_eq!(
            key("PT - O Auto da Compadecida - 2000"),
            "auto da compadecida"
        );
        assert_eq!(key("EN - Die Hard - 1988"), "die hard");
        assert_eq!(key("EN - La La Land - 2016"), "la la land");
        assert_eq!(key("EN - El Camino - 2019"), "el camino");
        // "A" is not an article in French or Spanish titles.
        assert_eq!(key("FR - À bout de souffle - 1960"), "a bout de souffle");
        assert_eq!(key("ES - A Ciegas - 2018"), "a ciegas");
        assert_eq!(key("DE - A Beautiful Mind - 2001"), "beautiful mind");
        // Only one article, never the whole title, and nothing else.
        assert_eq!(key("EN - The A-Team - 2010"), "a team");
        assert_eq!(key("EN - The - 2020"), "the");
        assert_eq!(key("EN - Them - 1954"), "them");
        assert_eq!(key("EN - 12 Angry Men - 1957"), "12 angry men");
        assert_eq!(key("Pokémon"), "pokemon");
        // The year is kept on its own, for movies and series only.
        assert_eq!(
            derive("EN - The Matrix - 1999", 1, false, 0).year,
            Some(1999)
        );
        assert_eq!(derive("EN - Doctor Who", 2, false, 0).year, None);
        assert_eq!(derive("US - ESPN 2 HD", 0, false, 0).year, None);
        // Live channels and events sort by their title too.
        assert_eq!(
            derive("US - THE WEATHER CHANNEL HD", 0, false, 0).sort_title,
            "weather channel"
        );
        assert_eq!(
            derive(
                "US - NBA GAME 09 : GOLDEN STATE WARRIORS @ LA CLIPPERS NOV 29 – 8:30 PM ET",
                0,
                false,
                0
            )
            .sort_title,
            "golden state warriors la clippers"
        );
    }
}
