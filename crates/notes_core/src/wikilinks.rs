use std::ops::Range;

use crate::index::Index;
use crate::vault::Note;

/// A `[[Target]]`, `[[Target#heading]]`, `[[Target|alias]]` or `[[Target#heading|alias]]` link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WikiLink {
    pub target: String,
    pub heading: Option<String>,
    pub alias: Option<String>,
}

/// Each link's inner text and the byte range of its target in `body`. A link stays on one line
/// and holds no `[` or `]`.
fn links_in(body: &str) -> impl Iterator<Item = (&str, Range<usize>)> {
    let mut from = 0;
    std::iter::from_fn(move || {
        while let Some(open) = body[from..].find("[[") {
            let start = from + open + 2;
            let Some(stop) = body[start..].find(['[', ']', '\n']) else {
                from = body.len();
                return None;
            };
            // The next link can start no earlier than here, so no byte is searched twice.
            from = start + stop;
            if !body[from..].starts_with("]]") {
                continue;
            }
            let inner = &body[start..from];
            from += 2;
            let end = inner.find(['#', '|']).unwrap_or(inner.len());
            let raw = &inner[..end];
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            let lead = raw.len() - raw.trim_start().len();
            let target = start + lead..start + lead + trimmed.len();
            return Some((inner, target));
        }
        None
    })
}

pub fn parse_wikilinks(body: &str) -> Vec<WikiLink> {
    links_in(body)
        .map(|(inner, target)| {
            let (left, alias) = match inner.split_once('|') {
                Some((left, alias)) => (left, Some(alias.trim().to_owned())),
                None => (inner, None),
            };
            let heading = left
                .split_once('#')
                .map(|(_, heading)| heading.trim().to_owned());
            WikiLink {
                target: body[target].to_owned(),
                heading,
                alias,
            }
        })
        .collect()
}

/// Unique lowercase wikilink targets in `body`, sorted for deduplication.
pub(crate) fn unique_link_targets_lower(body: &str) -> Vec<String> {
    let mut links: Vec<String> = links_in(body)
        .map(|(_, target)| body[target].to_lowercase())
        .collect();
    links.sort_unstable();
    links.dedup();
    links
}

/// `body` with every link to `old_title` (any case) pointing at `new_title`, headings and aliases
/// kept; `None` when no link changed.
pub fn rewrite_links(body: &str, old_title: &str, new_title: &str) -> Option<String> {
    let old = old_title.to_lowercase();
    let mut out = String::with_capacity(body.len());
    let mut copied = 0;
    let mut changed = false;
    for (_, target) in links_in(body) {
        if body[target.clone()].to_lowercase() == old {
            out.push_str(&body[copied..target.start]);
            out.push_str(new_title);
            copied = target.end;
            changed = true;
        }
    }
    if !changed {
        return None;
    }
    out.push_str(&body[copied..]);
    Some(out)
}

impl Index {
    /// The note a link target names, by title, ignoring case; with several, the first by path.
    pub fn resolve(&self, target: &str) -> Option<&Note> {
        let key = target.trim().to_lowercase();
        let ids = self.by_title.get(&key)?;
        ids.iter()
            .filter_map(|&id| self.entry(id).map(|entry| &entry.note))
            .min_by(|a, b| a.path.cmp(&b.path))
    }

    /// The notes that link to the note at `path`, by path.
    pub fn backlinks(&self, path: &str) -> Vec<&Note> {
        let Some(title) = self.entry_by_path(path).map(|entry| &entry.title_key) else {
            return Vec::new();
        };
        let Some(ids) = self.by_link.get(title) else {
            return Vec::new();
        };
        let mut notes: Vec<&Note> = ids
            .iter()
            .filter_map(|&id| self.entry(id).map(|entry| &entry.note))
            .collect();
        notes.sort_unstable_by(|a, b| a.path.cmp(&b.path));
        notes
    }
}
