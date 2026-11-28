use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use safe_save::{FileBinding, Folder, SaveError};

use crate::vault::is_relative;

const META_FOLDER: &str = ".agentnotes";
const AGENT_EXCLUDE: &str = "agent-exclude.json";
/// A list file larger than this is treated as corrupt.
const LIST_READ_LIMIT: u64 = 4 * 1024 * 1024;

/// A set of note paths kept in a JSON array under `.agentnotes/`: the pins
/// ([`PathList::pins`]) or the notes excluded from agents ([`PathList::agent_exclude`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathList {
    file: &'static str,
    paths: BTreeSet<String>,
}

#[derive(thiserror::Error, Debug)]
pub enum MetaError {
    #[error("A pasta “{}” não pôde ser preparada: {reason}", path.display())]
    Folder { path: PathBuf, reason: String },
    #[error(transparent)]
    Save(#[from] SaveError),
}

impl PathList {
    pub fn agent_exclude(root: &Path) -> PathList {
        PathList::load(root, AGENT_EXCLUDE)
    }

    /// The list in `file`. A missing, unreadable or corrupt file is an empty list, and so is a link
    /// at `.agentnotes` or at the file, which is never followed. Entries that are not relative
    /// paths are dropped.
    pub(crate) fn load(root: &Path, file: &'static str) -> PathList {
        let paths = meta_folder(root)
            .and_then(|folder| folder.read_at_most(OsStr::new(file), LIST_READ_LIMIT).ok())
            .and_then(|(bytes, _)| serde_json::from_slice::<Vec<String>>(&bytes).ok())
            .unwrap_or_default()
            .into_iter()
            .filter(|path| is_relative(path))
            .collect();
        PathList { file, paths }
    }

    pub fn contains(&self, path: &str) -> bool {
        self.paths.contains(path)
    }

    /// Adds or removes `path`; returns whether the list changed.
    pub fn set(&mut self, path: &str, listed: bool) -> bool {
        if listed {
            is_relative(path) && self.paths.insert(path.to_owned())
        } else {
            self.paths.remove(path)
        }
    }

    /// Follows a note's rename; returns whether the list changed.
    pub fn rename(&mut self, from: &str, to: &str) -> bool {
        let moved = self.paths.remove(from);
        if moved {
            self.set(to, true);
        }
        moved
    }

    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.paths.iter().map(String::as_str)
    }

    /// Writes the list through `safe_save`, creating `.agentnotes/` when needed. A link at
    /// `.agentnotes` or at the file is refused, never written through: a vault can come from
    /// anyone, and a link there could name any file of the user's.
    pub fn save(&self, root: &Path) -> Result<(), MetaError> {
        let folder = root.join(META_FOLDER);
        let refused = |reason: String| MetaError::Folder {
            path: folder.clone(),
            reason,
        };
        match fs::symlink_metadata(&folder) {
            Ok(found) if found.is_dir() => {}
            Ok(_) => return Err(refused("não é uma pasta".to_owned())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir(&folder).map_err(|error| refused(error.to_string()))?;
            }
            Err(error) => return Err(refused(error.to_string())),
        }
        let mut bytes =
            serde_json::to_vec_pretty(&self.paths).map_err(|error| refused(error.to_string()))?;
        bytes.push(b'\n');
        let meta = meta_folder(root).ok_or_else(|| refused("não é uma pasta".to_owned()))?;
        let name = OsStr::new(self.file);
        let binding = match meta.read_at_most(name, LIST_READ_LIMIT) {
            Ok((_, binding)) => binding,
            Err(_) if is_missing(&meta.path().join(name)) => FileBinding::Absent {
                folder: Some(meta.identity()),
                previous: None,
            },
            Err(error) => return Err(error.into()),
        };
        meta.write(name, &bytes, &binding)?;
        Ok(())
    }
}

/// `.agentnotes` in the vault at `root`, opened without following a link there.
fn meta_folder(root: &Path) -> Option<Arc<Folder>> {
    Folder::open(root)
        .ok()?
        .real_sub_folder(OsStr::new(META_FOLDER))
        .ok()
        .flatten()
}

fn is_missing(path: &Path) -> bool {
    matches!(fs::symlink_metadata(path), Err(error) if error.kind() == std::io::ErrorKind::NotFound)
}
