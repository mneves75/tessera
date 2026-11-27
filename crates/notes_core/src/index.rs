use std::collections::BTreeMap;

use crate::search::fold;
use crate::vault::{Note, Scan, Skipped, Vault, VaultError};
use crate::wikilinks::parse_wikilinks;

/// The vault's notes, keyed by relative path, with what search and the link graph need.
#[derive(Debug, Default)]
pub struct Index {
    pub(crate) entries: BTreeMap<String, Entry>,
    skipped: Vec<Skipped>,
}

#[derive(Debug)]
pub(crate) struct Entry {
    pub(crate) note: Note,
    pub(crate) folded_title: String,
    pub(crate) folded_body: String,
    /// The lowercase title, which wikilinks resolve against.
    pub(crate) title_key: String,
    /// The lowercase targets of the note's wikilinks, without repeats.
    pub(crate) links: Vec<String>,
}

/// What [`Index::refresh`] did with the path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refresh {
    Added,
    Updated,
    Removed,
    /// No note is there, and none was indexed.
    Unchanged,
}

impl Entry {
    fn new(note: Note, body: &str) -> Entry {
        let mut links: Vec<String> = parse_wikilinks(body)
            .into_iter()
            .map(|link| link.target.to_lowercase())
            .collect();
        links.sort_unstable();
        links.dedup();
        Entry {
            folded_title: fold(&note.title),
            folded_body: fold(body),
            title_key: note.title.to_lowercase(),
            links,
            note,
        }
    }
}

impl Index {
    pub fn build(vault: &Vault) -> Result<Index, VaultError> {
        let Scan { notes, skipped } = vault.scan()?;
        let entries = notes
            .into_iter()
            .map(|(note, body)| (note.path.clone(), Entry::new(note, &body)))
            .collect();
        Ok(Index { entries, skipped })
    }

    /// The files the build left out, and why.
    pub fn skipped(&self) -> &[Skipped] {
        &self.skipped
    }

    /// Every note, by path.
    pub fn notes(&self) -> impl Iterator<Item = &Note> {
        self.entries.values().map(|entry| &entry.note)
    }

    pub fn note(&self, path: &str) -> Option<&Note> {
        self.entries.get(path).map(|entry| &entry.note)
    }

    /// Reads `path` again and adds, updates or removes its note. On an error the index is
    /// unchanged.
    pub fn refresh(&mut self, vault: &Vault, path: &str) -> Result<Refresh, VaultError> {
        match vault.read(path)? {
            Some((note, body)) => {
                let entry = Entry::new(note, &body);
                Ok(match self.entries.insert(path.to_owned(), entry) {
                    Some(_) => Refresh::Updated,
                    None => Refresh::Added,
                })
            }
            None => Ok(match self.entries.remove(path) {
                Some(_) => Refresh::Removed,
                None => Refresh::Unchanged,
            }),
        }
    }

    /// Records a rename already made on disk, and returns the notes (at their current paths)
    /// whose wikilinks named the old title, for the app to rewrite with
    /// [`rewrite_links`](crate::rewrite_links). None are returned while another note still has
    /// the old title, since those links still resolve to it.
    pub fn rename(
        &mut self,
        vault: &Vault,
        from: &str,
        to: &str,
    ) -> Result<Vec<String>, VaultError> {
        let old_title = self.entries.get(from).map(|entry| entry.title_key.clone());
        let linkers: Vec<String> = match &old_title {
            Some(title) if !self.has_title_elsewhere(title, from) => self
                .entries
                .values()
                .filter(|entry| entry.links.binary_search(title).is_ok())
                .map(|entry| {
                    if entry.note.path == from {
                        to.to_owned()
                    } else {
                        entry.note.path.clone()
                    }
                })
                .collect(),
            _ => Vec::new(),
        };
        self.refresh(vault, to)?;
        if from != to {
            self.entries.remove(from);
        }
        Ok(linkers)
    }

    fn has_title_elsewhere(&self, title: &str, path: &str) -> bool {
        self.entries
            .values()
            .any(|entry| entry.title_key == title && entry.note.path != path)
    }
}
