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
    #[error("A lista “{}” não pôde ser lida: {reason}", path.display())]
    Unreadable { path: PathBuf, reason: String },
    #[error(transparent)]
    Save(#[from] SaveError),
}

impl PathList {
    pub fn agent_exclude(root: &Path) -> PathList {
        PathList::load(root, AGENT_EXCLUDE)
    }

    /// The excluded notes for a decision that must not fail open, such as what goes to an
    /// agent: a missing list is empty, but one that cannot be read, is too large, is not a JSON
    /// array of paths, or sits behind a link is an error instead of "nothing excluded".
    pub fn agent_exclude_checked(root: &Path) -> Result<PathList, MetaError> {
        PathList::read(root, AGENT_EXCLUDE)
    }

    /// The list in `file`, or an empty one whenever [`PathList::read`] fails: for display.
    pub(crate) fn load(root: &Path, file: &'static str) -> PathList {
        PathList::read(root, file).unwrap_or(PathList {
            file,
            paths: BTreeSet::new(),
        })
    }

    /// The list in `file`; missing folder or file is an empty list. A link at `.agentnotes` or
    /// at the file is never followed and is an error. Entries that are not relative paths are
    /// dropped.
    fn read(root: &Path, file: &'static str) -> Result<PathList, MetaError> {
        let empty = PathList {
            file,
            paths: BTreeSet::new(),
        };
        let folder = root.join(META_FOLDER);
        if is_missing(&folder) {
            return Ok(empty);
        }
        let unreadable = |reason: String| MetaError::Unreadable {
            path: folder.join(file),
            reason,
        };
        let meta = Folder::open(root)?
            .real_sub_folder(OsStr::new(META_FOLDER))?
            .ok_or_else(|| unreadable("“.agentnotes” é um link".to_owned()))?;
        let name = OsStr::new(file);
        let bytes = match meta.read_at_most(name, LIST_READ_LIMIT) {
            Ok((bytes, _)) => bytes,
            Err(_) if is_missing(&meta.path().join(name)) => return Ok(empty),
            Err(error) => return Err(error.into()),
        };
        let paths = serde_json::from_slice::<Vec<String>>(&bytes)
            .map_err(|error| unreadable(json_failure(&error)))?
            .into_iter()
            .filter(|path| is_relative(path))
            .collect();
        Ok(PathList { file, paths })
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
        let mut bytes = serde_json::to_vec_pretty(&self.paths)
            .map_err(|error| refused(json_failure(&error)))?;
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
/// A JSON error as it may be shown: what failed and where, never the value it met.
pub(crate) fn json_failure(error: &serde_json::Error) -> String {
    let what = match error.classify() {
        serde_json::error::Category::Io => "erro de leitura",
        serde_json::error::Category::Syntax => "JSON malformado",
        serde_json::error::Category::Data => "valor de tipo ou campo inesperado",
        serde_json::error::Category::Eof => "JSON incompleto",
    };
    format!(
        "{what} na linha {}, coluna {}",
        error.line(),
        error.column()
    )
}

fn meta_folder(root: &Path) -> Option<Arc<Folder>> {
    Folder::open(root)
        .ok()?
        .real_sub_folder(OsStr::new(META_FOLDER))
        .ok()
        .flatten()
}

#[cfg(any(test, feature = "test-support"))]
thread_local! {
    static LOCK_WAIT: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        std::cell::RefCell::new(None);
}

/// Test seam: `hook` runs once, on this thread, when its next vault lock finds the lock held
/// and is about to wait for it.
#[cfg(any(test, feature = "test-support"))]
pub fn on_vault_lock_wait(hook: impl FnOnce() + 'static) {
    LOCK_WAIT.with(|wait| *wait.borrow_mut() = Some(Box::new(hook)));
}

fn is_missing(path: &Path) -> bool {
    matches!(fs::symlink_metadata(path), Err(error) if error.kind() == std::io::ErrorKind::NotFound)
}
