//! Relative paths a run may name, and the set of paths a snapshot leaves out.

use std::collections::{BTreeSet, HashSet};
use std::fmt;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;

use crate::{Error, io_error};

/// The vault folder deleted notes move into. Nothing under it enters a snapshot or is written.
pub(crate) const TRASH: &str = "Trash";

/// Whether a root entry named `name` may be the Trash: a volume that ignores case or Unicode
/// normalization opens `trash/` as `Trash/`, so every spelling that folds to it is reserved.
pub(crate) fn is_trash(name: &str) -> bool {
    name.nfc()
        .flat_map(char::to_uppercase)
        .flat_map(char::to_lowercase)
        .eq("trash".chars())
}

/// Why a relative path was refused.
#[derive(thiserror::Error, Clone, Debug, PartialEq, Eq)]
pub enum PathError {
    #[error("the path is empty")]
    Empty,
    #[error("the path is absolute")]
    Absolute,
    #[error("the path holds a NUL byte")]
    Nul,
    #[error("the path holds `..`")]
    Parent,
    #[error("the path holds an empty or `.` component")]
    EmptyComponent,
    #[error("the path names a hidden entry")]
    Hidden,
    #[error("the path is under Trash/")]
    Trash,
    #[error("the path is not in Unicode NFC")]
    NotNfc,
    #[error("the path holds the disallowed character U+{0:04X}")]
    Disallowed(u32),
}

/// A validated path relative to a vault or snapshot root: `/`-separated, NFC, with no `..`, `.`,
/// hidden component, `Trash/` prefix, control, bidi or slash/dot lookalike character.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct RelPath(String);

impl RelPath {
    pub fn new(path: &str) -> Result<RelPath, PathError> {
        if path.is_empty() {
            return Err(PathError::Empty);
        }
        if path.contains('\0') {
            return Err(PathError::Nul);
        }
        if path.starts_with('/') {
            return Err(PathError::Absolute);
        }
        if let Some(bad) = path.chars().find(|&c| is_disallowed(c)) {
            return Err(PathError::Disallowed(u32::from(bad)));
        }
        if path.nfc().ne(path.chars()) {
            return Err(PathError::NotNfc);
        }
        for (index, component) in path.split('/').enumerate() {
            match component {
                "" | "." => return Err(PathError::EmptyComponent),
                ".." => return Err(PathError::Parent),
                hidden if hidden.starts_with('.') => return Err(PathError::Hidden),
                trash if index == 0 && is_trash(trash) => return Err(PathError::Trash),
                _ => {}
            }
        }
        Ok(RelPath(path.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The last component.
    pub fn file_name(&self) -> &str {
        self.0.rsplit('/').next().unwrap_or(&self.0)
    }

    /// Whether `self` is `folder` or lies under it.
    pub fn is_within(&self, folder: &RelPath) -> bool {
        self.0 == folder.0
            || self
                .0
                .strip_prefix(&folder.0)
                .is_some_and(|rest| rest.starts_with('/'))
    }
}

impl fmt::Display for RelPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl TryFrom<String> for RelPath {
    type Error = PathError;

    fn try_from(path: String) -> Result<Self, Self::Error> {
        RelPath::new(&path)
    }
}

impl From<RelPath> for String {
    fn from(path: RelPath) -> String {
        path.0
    }
}

/// Characters no path component may hold: controls, bidi and zero-width marks (which reorder or
/// hide what a reviewer sees), and lookalikes of `/`, `\` and `.`.
pub(crate) fn is_disallowed(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\\'
            | '\u{061C}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2069}'
            | '\u{FEFF}'
            | '\u{2024}'
            | '\u{2044}'
            | '\u{2215}'
            | '\u{29F8}'
            | '\u{FE52}'
            | '\u{FF0E}'
            | '\u{FF0F}'
            | '\u{FF3C}'
        )
}

/// Notes and folders a snapshot leaves out. A folder excludes everything under it.
#[derive(Clone, Debug, Default)]
pub struct ExcludeSet(BTreeSet<RelPath>);

impl ExcludeSet {
    pub fn new(paths: impl IntoIterator<Item = RelPath>) -> ExcludeSet {
        ExcludeSet(paths.into_iter().collect())
    }

    /// Whether `path` is an excluded path, or lies under one, as spelled.
    pub fn contains(&self, path: &RelPath) -> bool {
        self.0.iter().any(|excluded| path.is_within(excluded))
    }

    /// The entries the excluded paths name under `root`, by device and inode. A volume that
    /// ignores case or Unicode normalization opens one entry under several spellings, and a walk
    /// reports the entry's own: matching by entry keeps "trabalho/a.md" excluding
    /// "Trabalho/a.md" there. A path naming nothing adds nothing.
    pub(crate) fn entries_in(&self, root: &Path) -> Result<HashSet<NodeId>, Error> {
        let mut entries = HashSet::new();
        for excluded in &self.0 {
            let path = root.join(excluded.as_str());
            match path.symlink_metadata() {
                Ok(found) => {
                    entries.insert(NodeId::of(&found));
                }
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                    ) => {}
                Err(error) => return Err(io_error(&path)(error)),
            }
        }
        Ok(entries)
    }
}

/// A file system entry's device and inode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct NodeId {
    pub(crate) device: u64,
    pub(crate) inode: u64,
}

impl NodeId {
    pub(crate) fn of(found: &std::fs::Metadata) -> NodeId {
        NodeId {
            device: found.dev(),
            inode: found.ino(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_plain_paths() {
        for path in [
            "a.md",
            "pasta/nota.md",
            "i/foto 1.png",
            "ônibus.md",
            "a..b.md",
        ] {
            assert!(RelPath::new(path).is_ok(), "{path}");
        }
    }

    #[test]
    fn rejects_escapes_and_lookalikes() {
        let cases = [
            ("../a.md", PathError::Parent),
            ("a/../../b.md", PathError::Parent),
            ("/etc/passwd", PathError::Absolute),
            ("", PathError::Empty),
            ("a//b.md", PathError::EmptyComponent),
            ("./a.md", PathError::EmptyComponent),
            ("a/", PathError::EmptyComponent),
            ("a\0b", PathError::Nul),
            (".ssh/id", PathError::Hidden),
            ("pasta/.git/config", PathError::Hidden),
            ("Trash/a.md", PathError::Trash),
            ("Trash", PathError::Trash),
            // "o" + combining circumflex: NFD of "ô".
            ("o\u{0302}nibus.md", PathError::NotNfc),
            ("a\u{FF0F}..\u{FF0F}b.md", PathError::Disallowed(0xFF0F)),
            ("\u{FF0E}\u{FF0E}/b.md", PathError::Disallowed(0xFF0E)),
            ("a\u{2215}b.md", PathError::Disallowed(0x2215)),
            ("nota\u{202E}dm.exe", PathError::Disallowed(0x202E)),
            ("a\u{2066}b.md", PathError::Disallowed(0x2066)),
            ("a\u{200B}.md", PathError::Disallowed(0x200B)),
            ("a\\..\\b.md", PathError::Disallowed(0x5C)),
            ("a\nb.md", PathError::Disallowed(0x0A)),
        ];
        for (path, expected) in cases {
            assert_eq!(RelPath::new(path), Err(expected), "{path:?}");
        }
    }

    #[test]
    fn trash_is_only_refused_at_the_root() {
        assert!(RelPath::new("pasta/Trash/a.md").is_ok());
        assert!(RelPath::new("Trashy.md").is_ok());
    }

    #[test]
    fn every_spelling_a_volume_may_fold_to_trash_is_refused() {
        // U+017F (long s) folds to "s" under Unicode case folding.
        for path in ["trash/a.md", "TRASH", "tRaSh/x/y.md", "Tra\u{17F}h/a.md"] {
            assert_eq!(RelPath::new(path), Err(PathError::Trash), "{path:?}");
        }
    }

    #[test]
    fn exclusion_covers_folders_but_not_prefixes() {
        let set = ExcludeSet::new(
            [
                RelPath::new("segredo.md").ok(),
                RelPath::new("privado").ok(),
            ]
            .into_iter()
            .flatten(),
        );
        let check = |path: &str| RelPath::new(path).is_ok_and(|path| set.contains(&path));
        assert!(check("segredo.md"));
        assert!(check("privado/a.md"));
        assert!(!check("privados/a.md"));
        assert!(!check("segredo.md.bak"));
    }
}
