//! The changeset review's gate (U8): a change that adds a link or raw HTML is flagged, and
//! Aplicar stays disabled until every flagged file has been opened. An agent that read a
//! hostile note could plant a phishing link or a script tag in another one; the flag makes
//! the user look before it lands in the vault.
//!
//! Detection over-flags rather than under-flags: the parser the preview uses (pulldown-cmark,
//! every extension on) finds link and image destinations, decoded; a raw scan of the text
//! adds bare URLs and every tag, code included, since another app opening the vault might
//! render them. HTML always starts with `<` and a letter, `/`, `!` or `?`, so the raw scan
//! sees every HTML construct the parser would report. Each construct is counted, so a second
//! copy of a kept link, or a kept tag with new attributes, still counts as added.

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

/// Keys keep the exact text, whitespace included: a path differing only in case is a
/// different link, and four leading spaces make a tag inert code.
type Counts = BTreeMap<(Flag, Source, String), usize>;

fn add(counts: &mut Counts, flag: Flag, source: Source, text: &str) {
    *counts.entry((flag, source, text.to_owned())).or_default() += 1;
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
    // Raw HTML anywhere, code included. Finding where a tag ends means following the HTML
    // tokenizer (quotes, comments, script bodies), and every shortcut there is a way to hide
    // an attribute; so each tag is keyed with all the text up to the next one, and any edit
    // after a tag flags the file. Whether a tag is live depends on what comes before it (a
    // comment, a `<textarea>`, a code fence), so the key also starts at the previous tag, or
    // at the top of the file: deleting a wrapper changes the key of the tag it held.
    let openers: Vec<usize> = lower
        .match_indices('<')
        .map(|(at, _)| at)
        .filter(|&at| {
            let rest = &lower[at + 1..];
            let name_len = rest
                .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-')))
                .unwrap_or(rest.len());
            // `<scheme:...>` is a Markdown autolink, which the URL count already has.
            let autolink = name_len > 0 && rest[name_len..].starts_with(':');
            let opens =
                rest.starts_with(|c: char| c.is_ascii_alphabetic() || matches!(c, '/' | '!' | '?'));
            opens && !autolink
        })
        .collect();
    for (i, _) in openers.iter().enumerate() {
        let start = if i == 0 { 0 } else { openers[i - 1] };
        let end = openers.get(i + 1).copied().unwrap_or(text.len());
        add(&mut counts, Flag::Html, Source::Raw, &text[start..end]);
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
