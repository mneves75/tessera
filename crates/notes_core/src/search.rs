use unicode_normalization::char::{decompose_canonical, is_combining_mark};

use crate::index::Index;
use crate::meta::PathList;
use crate::vault::Note;

/// Lowercase text with its diacritics removed (NFD, then the combining marks dropped), so
/// "Ação" and "acao" compare equal.
pub fn fold(text: &str) -> String {
    if text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    // Per-character decomposition is NFD without its reordering of combining marks, which are
    // dropped anyway.
    let mut folded = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_ascii() {
            folded.push(c.to_ascii_lowercase());
            continue;
        }
        decompose_canonical(c, |part| {
            for lower in part.to_lowercase() {
                if !is_combining_mark(lower) {
                    folded.push(lower);
                }
            }
        });
    }
    folded
}

fn in_folder(folder: &str, scope: Option<&str>) -> bool {
    let Some(scope) = scope.map(|scope| scope.trim_matches('/')) else {
        return true;
    };
    scope.is_empty()
        || folder == scope
        || folder
            .strip_prefix(scope)
            .is_some_and(|rest| rest.starts_with('/'))
}

impl Index {
    /// The notes whose title or text holds every word of `query`, ignoring case and diacritics,
    /// within `folder` and its subfolders when given. Pinned notes come first, then the most
    /// recently modified. An empty query lists every note in scope.
    pub fn search(&self, query: &str, folder: Option<&str>, pins: &PathList) -> Vec<&Note> {
        let folded = fold(query);
        let words: Vec<&str> = folded.split_whitespace().collect();
        let mut hits: Vec<(bool, &Note)> = self
            .entries
            .values()
            .filter(|entry| in_folder(&entry.note.folder, folder))
            .filter(|entry| {
                words.iter().all(|word| {
                    entry.folded_title.contains(word) || entry.folded_body.contains(word)
                })
            })
            .map(|entry| (pins.contains(&entry.note.path), &entry.note))
            .collect();
        hits.sort_by(|(a_pinned, a), (b_pinned, b)| {
            b_pinned
                .cmp(a_pinned)
                .then(b.modified.cmp(&a.modified))
                .then(a.path.cmp(&b.path))
        });
        hits.into_iter().map(|(_, note)| note).collect()
    }
}
