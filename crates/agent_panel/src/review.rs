//! The changeset review's gate (U8): a change that adds a link or raw HTML is flagged, and
//! Aplicar stays disabled until every flagged file has been opened. An agent that read a
//! hostile note could plant a phishing link or a script tag in another one; the flag makes
//! the user look before it lands in the vault.
//!
//! Detection over-flags rather than under-flags:
//! - **HTML.** A changed file whose new text has any tag opener (`<` and a letter, `/`, `!`
//!   or `?`, code included) is flagged. Whether a tag is live hangs on the HTML tokenizer and
//!   on everything around it (quotes, comments, `<textarea>`, fences, indents); every
//!   narrower rule tried let an edit or a deletion revive a tag unseen.
//! - **Links.** Link and image destinations from the parser the preview uses (pulldown-cmark,
//!   every extension on), decoded, plus bare URLs and `www.` tokens, each counted with where
//!   it sits: in code, or anywhere else. A count that grows flags the file, so a second copy
//!   of a kept link, or a URL moved out of a code fence, counts as added.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use pulldown_cmark::{Event, LinkType, Options, Parser, Tag};

/// Why a file is flagged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Flag {
    /// The new text has a link target the old text did not.
    Url,
    /// The file changed and its new text has HTML.
    Html,
}

/// Where a link sits. Only code is sure to stay inert; anything else may be rendered or
/// linkified, by the preview or by another app opening the vault.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Place {
    Live,
    Code,
}

/// Keys keep the exact text: a path differing only in case is a different link.
type Counts = BTreeMap<(Place, String), usize>;

/// Every link target in `text`, counted by place.
fn links(text: &str) -> Counts {
    let mut counts = Counts::new();
    let mut add = |place, link: &str| *counts.entry((place, link.to_owned())).or_default() += 1;
    let mut code: Vec<Range<usize>> = Vec::new();
    for (event, range) in Parser::new_ext(text, Options::all()).into_offset_iter() {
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
                    add(Place::Live, &dest_url);
                }
            }
            Event::Start(Tag::Image { dest_url, .. }) => add(Place::Live, &dest_url),
            // A code block's start event spans the whole block.
            Event::Start(Tag::CodeBlock(_)) | Event::Code(_) => code.push(range),
            _ => {}
        }
    }
    let place = |at: usize| {
        if code.iter().any(|r| r.contains(&at)) {
            Place::Code
        } else {
            Place::Live
        }
    };
    // Bare URLs with a scheme, as the preview linkifies them.
    for link in linkify::LinkFinder::new()
        .kinds(&[linkify::LinkKind::Url])
        .links(text)
    {
        add(place(link.start()), link.as_str());
    }
    // `www.` autolinks, which GFM renderers expand without a scheme. ASCII lowercasing
    // keeps byte offsets, so `lower` finds and `text` names.
    let lower = text.to_ascii_lowercase();
    for (at, _) in lower.match_indices("www.") {
        let end = lower[at..]
            .find(|c: char| c.is_whitespace() || matches!(c, ')' | '>' | ']' | '"' | '\''))
            .map_or(lower.len(), |n| at + n);
        add(place(at), &text[at..end]);
    }
    counts
}

/// Whether `text` has a raw HTML opener anywhere, code included.
fn has_tag(text: &str) -> bool {
    text.match_indices('<').any(|(at, _)| {
        let rest = &text[at + 1..];
        let name_len = rest
            .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-')))
            .unwrap_or(rest.len());
        // `<scheme:...>` is a Markdown autolink, which the link count already has.
        let autolink = name_len > 0 && rest[name_len..].starts_with(':');
        let opens =
            rest.starts_with(|c: char| c.is_ascii_alphabetic() || matches!(c, '/' | '!' | '?'));
        opens && !autolink
    })
}

/// The flags a change earns. A file the agent deleted earns none. Bytes that are not
/// UTF-8 are read lossily, so a hidden tag cannot hide behind one bad byte.
pub fn flags(old: Option<&[u8]>, new: Option<&[u8]>) -> BTreeSet<Flag> {
    let Some(new) = new else {
        return BTreeSet::new();
    };
    let new = String::from_utf8_lossy(new);
    let old = old.map(String::from_utf8_lossy);
    let mut flags = BTreeSet::new();
    let old_links = old.as_deref().map(links).unwrap_or_default();
    if links(&new)
        .iter()
        .any(|(key, n)| old_links.get(key).copied().unwrap_or(0) < *n)
    {
        flags.insert(Flag::Url);
    }
    if old.as_deref() != Some(&*new) && has_tag(&new) {
        flags.insert(Flag::Html);
    }
    flags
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
