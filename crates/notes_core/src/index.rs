use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap};

use crate::search::{SearchSig, fold};
use crate::vault::{Note, Skipped, Vault, VaultError};
use crate::wikilinks::unique_link_targets_lower;

/// The vault's notes, keyed by relative path, with what search and the link graph need.
#[derive(Debug, Default)]
pub struct Index {
    pub(crate) slots: Vec<Option<Entry>>,
    free_slots: Vec<usize>,
    pub(crate) by_path: BTreeMap<String, usize>,
    /// Active `(slot_id, sig)` pairs sorted by `(Reverse(modified), path)`.
    pub(crate) by_modified: Vec<(usize, SearchSig)>,
    pub(crate) by_title: HashMap<String, Vec<usize>>,
    pub(crate) by_link: HashMap<String, Vec<usize>>,
    skipped: Vec<Skipped>,
}

#[derive(Debug)]
pub(crate) struct Entry {
    pub(crate) note: Note,
    pub(crate) folded_title: String,
    pub(crate) folded_body: String,
    pub(crate) sig: SearchSig,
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
        let folded_title = fold(&note.title);
        let folded_body = fold(body);
        let sig = SearchSig::from_folded(&folded_title, &folded_body);
        Entry {
            folded_title,
            folded_body,
            sig,
            title_key: note.title.to_lowercase(),
            links: unique_link_targets_lower(body),
            note,
        }
    }
}

fn insert_sorted(list: &mut Vec<usize>, id: usize) {
    if list.last().is_none_or(|&last| last < id) {
        list.push(id);
    } else if let Err(at) = list.binary_search(&id) {
        list.insert(at, id);
    }
}

fn insert_sorted_map(map: &mut HashMap<String, Vec<usize>>, key: &str, id: usize) {
    if let Some(list) = map.get_mut(key) {
        insert_sorted(list, id);
    } else {
        map.insert(key.to_owned(), vec![id]);
    }
}

fn remove_sorted(map: &mut HashMap<String, Vec<usize>>, key: &str, id: usize) {
    if let Some(list) = map.get_mut(key) {
        if let Ok(at) = list.binary_search(&id) {
            list.remove(at);
        }
        if list.is_empty() {
            map.remove(key);
        }
    }
}

fn cmp_recency(a: &Note, b: &Note) -> std::cmp::Ordering {
    Reverse(a.modified)
        .cmp(&Reverse(b.modified))
        .then_with(|| a.path.cmp(&b.path))
}

impl Index {
    pub fn build(vault: &Vault) -> Result<Index, VaultError> {
        let (index, _) = Self::build_with_extra(vault, |_, _| ())?;
        Ok(index)
    }

    pub fn build_with_extra<M: Send>(
        vault: &Vault,
        extra: impl Fn(&Note, &str) -> M + Sync,
    ) -> Result<(Index, HashMap<String, M>), VaultError> {
        let (mut built, skipped) = vault.scan_map(|note, body| {
            let meta = extra(&note, &body);
            let entry = Entry::new(note, &body);
            (entry, meta)
        })?;
        built.sort_unstable_by(|a, b| a.0.note.path.cmp(&b.0.note.path));
        let count = built.len();
        let mut slots = Vec::with_capacity(count);
        let mut extras = HashMap::with_capacity(count);
        let mut by_path = BTreeMap::new();
        let mut by_title: HashMap<String, Vec<usize>> = HashMap::with_capacity(count);
        let mut by_link: HashMap<String, Vec<usize>> = HashMap::with_capacity(count);
        let mut by_modified = Vec::with_capacity(count);

        for (id, (entry, meta)) in built.into_iter().enumerate() {
            let path = entry.note.path.clone();
            extras.insert(path.clone(), meta);
            by_title
                .entry(entry.title_key.clone())
                .or_default()
                .push(id);
            for link in &entry.links {
                by_link.entry(link.clone()).or_default().push(id);
            }
            by_modified.push((id, entry.sig));
            slots.push(Some(entry));
            by_path.insert(path, id);
        }

        by_modified.sort_unstable_by(|&(a, _), &(b, _)| {
            let na = &slots[a].as_ref().expect("slot populated").note;
            let nb = &slots[b].as_ref().expect("slot populated").note;
            cmp_recency(na, nb)
        });

        Ok((
            Index {
                slots,
                free_slots: Vec::new(),
                by_path,
                by_modified,
                by_title,
                by_link,
                skipped,
            },
            extras,
        ))
    }

    pub(crate) fn entry(&self, id: usize) -> Option<&Entry> {
        self.slots.get(id).and_then(Option::as_ref)
    }

    pub(crate) fn entry_by_path(&self, path: &str) -> Option<&Entry> {
        let &id = self.by_path.get(path)?;
        self.entry(id)
    }

    /// The files the build left out, and why.
    pub fn skipped(&self) -> &[Skipped] {
        &self.skipped
    }

    /// Every note, by path.
    pub fn notes(&self) -> impl Iterator<Item = &Note> {
        self.by_path
            .values()
            .filter_map(|&id| self.entry(id).map(|entry| &entry.note))
    }

    pub fn note(&self, path: &str) -> Option<&Note> {
        self.entry_by_path(path).map(|entry| &entry.note)
    }

    fn find_modified(&self, id: usize, old_note: &Note) -> Option<usize> {
        self.by_modified
            .binary_search_by(|&(other, _)| {
                let other_note = if other == id {
                    old_note
                } else {
                    &self.slots[other].as_ref().expect("slot occupied").note
                };
                cmp_recency(other_note, old_note)
            })
            .ok()
    }

    fn deindex(&mut self, id: usize, old: &Entry) {
        remove_sorted(&mut self.by_title, &old.title_key, id);
        for link in &old.links {
            remove_sorted(&mut self.by_link, link, id);
        }
        if let Some(pos) = self.find_modified(id, &old.note) {
            self.by_modified.remove(pos);
        }
    }

    fn index_slot(&mut self, id: usize) {
        let entry = self.slots[id].as_ref().expect("slot occupied");
        insert_sorted_map(&mut self.by_title, &entry.title_key, id);
        for link in &entry.links {
            insert_sorted_map(&mut self.by_link, link, id);
        }
        let at = self.by_modified.partition_point(|&(other, _)| {
            let other_note = &self.slots[other].as_ref().expect("slot occupied").note;
            cmp_recency(other_note, &entry.note).is_lt()
        });
        self.by_modified.insert(at, (id, entry.sig));
    }

    fn remove_path(&mut self, path: &str) -> bool {
        let Some(id) = self.by_path.remove(path) else {
            return false;
        };
        if let Some(old) = self.slots[id].take() {
            self.deindex(id, &old);
        }
        self.free_slots.push(id);
        true
    }

    /// Reads `path` again and adds, updates or removes its note. On an error the index is
    /// unchanged.
    pub fn refresh(&mut self, vault: &Vault, path: &str) -> Result<Refresh, VaultError> {
        match vault.read(path)? {
            Some((note, body)) => {
                let entry = Entry::new(note, &body);
                if let Some(&id) = self.by_path.get(path) {
                    let old = self.slots[id].replace(entry).expect("slot occupied");
                    let new = self.slots[id].as_ref().expect("slot occupied");
                    if old.title_key != new.title_key {
                        remove_sorted(&mut self.by_title, &old.title_key, id);
                        insert_sorted_map(&mut self.by_title, &new.title_key, id);
                    }
                    if old.links != new.links {
                        for link in &old.links {
                            remove_sorted(&mut self.by_link, link, id);
                        }
                        for link in &new.links {
                            insert_sorted_map(&mut self.by_link, link, id);
                        }
                    }
                    if let Some(pos) = self.find_modified(id, &old.note) {
                        let sig = self.slots[id].as_ref().expect("slot occupied").sig;
                        let new_note = &self.slots[id].as_ref().expect("slot occupied").note;
                        match cmp_recency(new_note, &old.note) {
                            std::cmp::Ordering::Equal => {
                                self.by_modified[pos].1 = sig;
                            }
                            std::cmp::Ordering::Less => {
                                let at = self.by_modified[..pos].partition_point(|&(other, _)| {
                                    let other_note =
                                        &self.slots[other].as_ref().expect("slot occupied").note;
                                    cmp_recency(other_note, new_note).is_lt()
                                });
                                self.by_modified.copy_within(at..pos, at + 1);
                                self.by_modified[at] = (id, sig);
                            }
                            std::cmp::Ordering::Greater => {
                                let rel =
                                    self.by_modified[pos + 1..].partition_point(|&(other, _)| {
                                        let other_note = &self.slots[other]
                                            .as_ref()
                                            .expect("slot occupied")
                                            .note;
                                        cmp_recency(other_note, new_note).is_lt()
                                    });
                                let at = pos + rel;
                                self.by_modified.copy_within(pos + 1..=at, pos);
                                self.by_modified[at] = (id, sig);
                            }
                        }
                    }
                    Ok(Refresh::Updated)
                } else {
                    let id = match self.free_slots.pop() {
                        Some(id) => {
                            self.slots[id] = Some(entry);
                            id
                        }
                        None => {
                            let id = self.slots.len();
                            self.slots.push(Some(entry));
                            id
                        }
                    };
                    self.by_path.insert(path.to_owned(), id);
                    self.index_slot(id);
                    Ok(Refresh::Added)
                }
            }
            None => Ok(if self.remove_path(path) {
                Refresh::Removed
            } else {
                Refresh::Unchanged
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
        let old_title = self
            .entry_by_path(from)
            .map(|entry| entry.title_key.clone());
        let linkers: Vec<String> = match &old_title {
            Some(title) if !self.has_title_elsewhere(title, from) => self
                .by_link
                .get(title)
                .into_iter()
                .flatten()
                .filter_map(|&id| self.entry(id))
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
            self.remove_path(from);
        }
        Ok(linkers)
    }

    fn has_title_elsewhere(&self, title: &str, path: &str) -> bool {
        self.by_title.get(title).is_some_and(|ids| {
            ids.iter()
                .filter_map(|&id| self.entry(id))
                .any(|entry| entry.note.path != path)
        })
    }
}
