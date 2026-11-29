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
const QUALITY_TOKENS: [&str; 11] = [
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
fn strip_prefix_tag(name: &str) -> &str {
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
}
