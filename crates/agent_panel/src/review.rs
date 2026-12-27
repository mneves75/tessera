//! The changeset review's gate (U8): a change that touches a file with a link or raw HTML
//! is flagged, and Aplicar stays disabled until every flagged file has been opened. An agent
//! that read a hostile note could plant a phishing link or a script tag in another one; the
//! flag makes the user look before it lands in the vault.
//!
//! The rule is deliberately coarse: a changed file whose new text has any link is flagged
//! Url, and one with any tag opener is flagged Html. Whether a link or a tag is live, and
//! what it says, hangs on its surroundings (code fences, comments, `<textarea>`, attributes,
//! anchor text); every rule that compared old and new constructs let an edit or a deletion
//! revive or rewrite one unseen, so nothing is compared but the bytes.

use std::collections::BTreeSet;

use pulldown_cmark::{Event, LinkType, Options, Parser, Tag};
use run_workspace::{Changeset, FileChange, RelPath};

/// Why a file is flagged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Flag {
    /// The file changed and its new text has a link.
    Url,
    /// The file changed and its new text has HTML.
    Html,
}

/// Whether `text` has a link anything might follow: a link or image the preview's parser
/// (pulldown-cmark, every extension on) reports, other than a wikilink to a note name, or
/// anything a linkifier would pick up, code included, in the raw bytes or in the parser's
/// text (where `&#58;` and `\:` have become `:`, as the preview linkifies them).
fn has_link(text: &str) -> bool {
    let finder = linkify::LinkFinder::new();
    let mut merged = String::new();
    let mut found = false;
    for event in Parser::new_ext(text, Options::all()) {
        match event {
            Event::Text(t) => {
                merged.push_str(&t);
                continue;
            }
            Event::Start(Tag::Link {
                link_type,
                dest_url,
                ..
            }) => {
                found |= !matches!(link_type, LinkType::WikiLink { .. }) || dest_url.contains(':')
            }
            Event::Start(Tag::Image { .. }) => found = true,
            _ => {}
        }
        found |= finder.links(&merged).next().is_some();
        merged.clear();
    }
    found
        || finder.links(&merged).next().is_some()
        || finder.links(text).next().is_some()
        || text.to_ascii_lowercase().contains("www.")
}

/// Whether `text` has a raw HTML opener (`<` and a letter, `/`, `!` or `?`), code included.
fn has_tag(text: &str) -> bool {
    text.match_indices('<').any(|(at, _)| {
        text[at + 1..]
            .starts_with(|c: char| c.is_ascii_alphabetic() || matches!(c, '/' | '!' | '?'))
    })
}

/// The flags a change earns. A file the agent deleted earns none. Bytes that are not
/// UTF-8 are read lossily, so a hidden tag cannot hide behind one bad byte, and a UTF-16
/// BOM adds a UTF-16 reading.
pub fn flags(old: Option<&[u8]>, new: Option<&[u8]>) -> BTreeSet<Flag> {
    let mut flags = BTreeSet::new();
    let Some(new) = new else {
        return flags;
    };
    if old == Some(new) {
        return flags;
    }
    // Read as UTF-8 and, when a BOM says so, as UTF-16 too: an editor that honours the
    // BOM shows the UTF-16 text.
    let mut readings = vec![String::from_utf8_lossy(new).into_owned()];
    let utf16 = |be: bool| {
        let units = new[2..].as_chunks::<2>().0.iter().map(|c| {
            if be {
                u16::from_be_bytes([c[0], c[1]])
            } else {
                u16::from_le_bytes([c[0], c[1]])
            }
        });
        char::decode_utf16(units)
            .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect::<String>()
    };
    match new {
        [0xFF, 0xFE, ..] => readings.push(utf16(false)),
        [0xFE, 0xFF, ..] => readings.push(utf16(true)),
        _ => {}
    }
    for text in &readings {
        if has_link(text) {
            flags.insert(Flag::Url);
        }
        if has_tag(text) {
            flags.insert(Flag::Html);
        }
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

/// A changeset as the review shows it: each file with its flags, and the gate.
#[derive(Debug, Clone)]
pub struct Review {
    files: Vec<(FileChange, BTreeSet<Flag>)>,
    gate: ReviewGate,
}

impl Review {
    pub fn new(changeset: Changeset) -> Self {
        let files: Vec<_> = changeset
            .changes
            .into_iter()
            .map(|change| {
                let flags = flags(change.old.as_deref(), change.new.as_deref());
                (change, flags)
            })
            .collect();
        let gate = ReviewGate::new(
            files
                .iter()
                .filter(|(_, flags)| !flags.is_empty())
                .map(|(change, _)| change.path.as_str().to_owned()),
        );
        Self { files, gate }
    }

    /// The changed files in path order, each with its flags.
    pub fn files(&self) -> &[(FileChange, BTreeSet<Flag>)] {
        &self.files
    }

    pub fn gate(&self) -> &ReviewGate {
        &self.gate
    }

    /// The changeset this review was built from, exactly: what Aplicar applies.
    pub fn changeset(&self) -> Changeset {
        Changeset {
            changes: self
                .files
                .iter()
                .map(|(change, _)| change.clone())
                .collect(),
        }
    }

    /// The user opened `path`'s diff.
    pub fn open(&mut self, path: &RelPath) {
        self.gate.open(path.as_str());
    }

    /// Nothing to apply, or a flagged file not yet opened, keeps Aplicar disabled.
    pub fn can_apply(&self) -> bool {
        !self.files.is_empty() && self.gate.can_apply()
    }
}
