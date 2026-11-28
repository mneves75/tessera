//! The changeset review's gate (U8): a change that adds a link or raw HTML is flagged, and
//! Aplicar stays disabled until every flagged file has been opened. An agent that read a
//! hostile note could plant a phishing link or a script tag in another one; the flag makes
//! the user look before it lands in the vault.
//!
//! Detection over-flags rather than under-flags: the parser the preview uses (pulldown-cmark,
//! every extension on) finds link and image destinations, decoded; a raw scan of the text
//! adds bare URLs and every tag, code included, since another app opening the vault might
//! render them. HTML always starts with `<` and a letter, `/`, `!` or `?`, so the raw scan
//! covers every HTML construct the parser would report, tag by tag. Each construct is
//! counted, so a second copy of a kept link, or a kept tag with new attributes, still counts
//! as added.

use std::collections::{BTreeMap, BTreeSet};

use pulldown_cmark::{Event, LinkType, Options, Parser, Tag};

/// Why a file is flagged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Flag {
    /// The new text has a link target the old text did not.
    Url,
    /// The new text has an HTML construct the old text did not.
    Html,
}

/// Where a link was seen: a link the preview renders is clickable, the same text in code is
/// not, so the two are counted apart and either one growing flags the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Source {
    Rendered,
    Raw,
}

/// Keys keep the exact text: a path differing only in case is a different link.
type Counts = BTreeMap<(Flag, Source, String), usize>;

fn add(counts: &mut Counts, flag: Flag, source: Source, text: &str) {
    *counts
        .entry((flag, source, text.trim().to_owned()))
        .or_default() += 1;
}

/// Elements whose content the browser does not parse as Markdown or HTML; their content is
/// part of the construct.
const RAW_TEXT: [&str; 8] = [
    "script",
    "style",
    "textarea",
    "title",
    "iframe",
    "noscript",
    "xmp",
    "plaintext",
];

/// The byte just past the construct that opens at `at` in `lower` (ASCII-lowercased, so its
/// indices are the original text's). A construct that never closes runs to the end.
fn construct_end(lower: &str, at: usize) -> usize {
    let rest = &lower[at..];
    let until = |open: usize, close: &str| {
        rest[open..]
            .find(close)
            .map_or(lower.len(), |n| at + open + n + close.len())
    };
    if rest.starts_with("<!--") {
        return until(4, "-->");
    }
    if rest.starts_with("<![cdata[") {
        return until(9, "]]>");
    }
    // A `>` inside a quoted attribute value does not end the tag.
    let mut quote = None;
    let mut end = lower.len();
    for (i, c) in rest.char_indices().skip(1) {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if c == '"' || c == '\'' => quote = Some(c),
            None if c == '>' => {
                end = at + i + 1;
                break;
            }
            None => {}
        }
    }
    let name: String = rest[1..]
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric())
        .collect();
    if RAW_TEXT.contains(&name.as_str()) {
        let close = format!("</{name}");
        end = lower[end..]
            .find(&close)
            .and_then(|n| lower[end + n..].find('>').map(|m| end + n + m + 1))
            .unwrap_or(lower.len());
    }
    end
}

/// Every link and HTML construct in `text`.
fn constructs(text: &str) -> Counts {
    let mut counts = Counts::new();
    for event in Parser::new_ext(text, Options::all()) {
        match event {
            Event::Start(Tag::Link {
                link_type,
                dest_url,
                ..
            }) => {
                // A wikilink to a note name is internal navigation; one naming a scheme is not.
                let internal =
                    matches!(link_type, LinkType::WikiLink { .. }) && !dest_url.contains(':');
                if !internal {
                    add(&mut counts, Flag::Url, Source::Rendered, &dest_url);
                }
            }
            Event::Start(Tag::Image { dest_url, .. }) => {
                add(&mut counts, Flag::Url, Source::Rendered, &dest_url)
            }
            _ => {}
        }
    }
    // Bare URLs with a scheme, as the preview linkifies them, wherever they sit.
    for link in linkify::LinkFinder::new()
        .kinds(&[linkify::LinkKind::Url])
        .links(text)
    {
        add(&mut counts, Flag::Url, Source::Raw, link.as_str());
    }
    // ASCII lowercasing keeps byte offsets, so `lower` finds and `text` names.
    let lower = text.to_ascii_lowercase();
    // `www.` autolinks, which GFM renderers expand without a scheme.
    for (at, _) in lower.match_indices("www.") {
        let end = lower[at..]
            .find(|c: char| c.is_whitespace() || matches!(c, ')' | '>' | ']' | '"' | '\''))
            .map_or(lower.len(), |n| at + n);
        add(&mut counts, Flag::Url, Source::Raw, &text[at..end]);
    }
    // Raw HTML anywhere, code included, compared by its whole text.
    for (at, _) in lower.match_indices('<') {
        let rest = &lower[at + 1..];
        let name_len = rest
            .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-')))
            .unwrap_or(rest.len());
        // `<scheme:...>` is a Markdown autolink, which the URL count already has.
        let autolink = name_len > 0 && rest[name_len..].starts_with(':');
        let opens =
            rest.starts_with(|c: char| c.is_ascii_alphabetic() || matches!(c, '/' | '!' | '?'));
        if opens && !autolink {
            let end = construct_end(&lower, at);
            add(&mut counts, Flag::Html, Source::Raw, &text[at..end]);
        }
    }
    counts
}

/// The flags a change earns: what `new` adds over `old`. A file the agent deleted earns
/// none. Bytes that are not UTF-8 are read lossily, so a hidden tag cannot hide behind one
/// bad byte.
pub fn flags(old: Option<&[u8]>, new: Option<&[u8]>) -> BTreeSet<Flag> {
    let Some(new) = new else {
        return BTreeSet::new();
    };
    let old = old
        .map(|o| constructs(&String::from_utf8_lossy(o)))
        .unwrap_or_default();
    constructs(&String::from_utf8_lossy(new))
        .into_iter()
        .filter(|(key, n)| old.get(key).copied().unwrap_or(0) < *n)
        .map(|((flag, _, _), _)| flag)
        .collect()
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
