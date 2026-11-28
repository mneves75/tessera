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
/// anything a linkifier would pick up, code included.
fn has_link(text: &str) -> bool {
    let parsed = Parser::new_ext(text, Options::all()).any(|event| match event {
        Event::Start(Tag::Link {
            link_type,
            dest_url,
            ..
        }) => !matches!(link_type, LinkType::WikiLink { .. }) || dest_url.contains(':'),
        Event::Start(Tag::Image { .. }) => true,
        _ => false,
    });
    parsed
        || linkify::LinkFinder::new().links(text).next().is_some()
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
/// UTF-8 are read lossily, so a hidden tag cannot hide behind one bad byte.
pub fn flags(old: Option<&[u8]>, new: Option<&[u8]>) -> BTreeSet<Flag> {
    let mut flags = BTreeSet::new();
    let Some(new) = new else {
        return flags;
    };
    if old == Some(new) {
        return flags;
    }
    let new = String::from_utf8_lossy(new);
    if has_link(&new) {
        flags.insert(Flag::Url);
    }
    if has_tag(&new) {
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

    /// The user opened `path`'s diff.
    pub fn open(&mut self, path: &RelPath) {
        self.gate.open(path.as_str());
    }

    /// Nothing to apply, or a flagged file not yet opened, keeps Aplicar disabled.
    pub fn can_apply(&self) -> bool {
        !self.files.is_empty() && self.gate.can_apply()
    }
}
