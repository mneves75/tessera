//! The changeset review's gate (U8): a change that adds a link or raw HTML is flagged, and
//! Aplicar stays disabled until every flagged file has been opened. An agent that read a
//! hostile note could plant a phishing link or a script tag in another one; the flag makes
//! the user look before it lands in the vault.

use std::collections::BTreeSet;

/// Why a file is flagged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Flag {
    /// The new text has a link target the old text did not.
    Url,
    /// The new text has an HTML tag, comment or entity-encoded tag the old text did not.
    Html,
}

/// URL schemes and prefixes counted as links. `www.` covers autolinks that renderers expand.
const URL_MARKERS: [&str; 7] = [
    "http://",
    "https://",
    "www.",
    "file:",
    "javascript:",
    "data:",
    "mailto:",
];

/// The link tokens in `text`, lowercased, each from its marker to the next space or
/// closing bracket.
fn urls(text: &str) -> BTreeSet<String> {
    let lower = text.to_lowercase();
    let mut found = BTreeSet::new();
    for marker in URL_MARKERS {
        let mut from = 0;
        while let Some(at) = lower[from..].find(marker) {
            let start = from + at;
            let end = lower[start..]
                .find(|c: char| c.is_whitespace() || matches!(c, ')' | '>' | ']' | '"' | '\''))
                .map_or(lower.len(), |n| start + n);
            found.insert(lower[start..end].to_owned());
            from = end.max(start + marker.len());
        }
    }
    found
}

/// The HTML tag names (and `!--` for comments) in `text`, lowercased. `<` followed by a
/// letter, `/`, or `!` opens one; so does its entity spelling `&lt;`, which some
/// renderers decode.
fn tags(text: &str) -> BTreeSet<String> {
    let lower = text.to_lowercase().replace("&lt;", "<");
    let mut found = BTreeSet::new();
    for (i, _) in lower.match_indices('<') {
        let rest = &lower[i + 1..];
        if rest.starts_with("!--") {
            found.insert("!--".to_owned());
            continue;
        }
        let rest = rest.trim_start_matches('/');
        let name: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '-')
            .collect();
        // `<scheme:...>` is a Markdown autolink, which the URL flag covers.
        let autolink = rest[name.len()..].starts_with(':');
        if name.starts_with(|c: char| c.is_ascii_alphabetic()) && !autolink {
            found.insert(name);
        }
    }
    found
}

/// The flags a change earns: what `new` adds over `old`. A file the agent deleted earns
/// none. Bytes that are not UTF-8 are read lossily, so a hidden tag cannot hide behind one
/// bad byte.
pub fn flags(old: Option<&[u8]>, new: Option<&[u8]>) -> BTreeSet<Flag> {
    let Some(new) = new else {
        return BTreeSet::new();
    };
    let new = String::from_utf8_lossy(new);
    let old = old.map(String::from_utf8_lossy).unwrap_or_default();
    let mut out = BTreeSet::new();
    if !urls(&new).is_subset(&urls(&old)) {
        out.insert(Flag::Url);
    }
    if !tags(&new).is_subset(&tags(&old)) {
        out.insert(Flag::Html);
    }
    out
}

/// Which flagged files the user has opened. Paths are the changeset's, as strings.
#[derive(Debug, Default, Clone)]
pub struct ReviewGate {
    flagged: BTreeSet<String>,
    opened: BTreeSet<String>,
}

impl ReviewGate {
    pub fn new(flagged: impl IntoIterator<Item = String>) -> Self {
        Self {
            flagged: flagged.into_iter().collect(),
            opened: BTreeSet::new(),
        }
    }

    pub fn is_flagged(&self, path: &str) -> bool {
        self.flagged.contains(path)
    }

    /// The user opened `path`'s diff.
    pub fn open(&mut self, path: &str) {
        if self.flagged.contains(path) {
            self.opened.insert(path.to_owned());
        }
    }

    /// Aplicar is enabled only once every flagged file has been opened.
    pub fn can_apply(&self) -> bool {
        self.flagged.is_subset(&self.opened)
    }
}
