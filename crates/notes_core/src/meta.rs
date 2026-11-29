use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use safe_save::{FileBinding, Folder, NodeIdentity, SaveError};

use crate::vault::is_relative;

const META_FOLDER: &str = ".agentnotes";
const AGENT_EXCLUDE: &str = "agent-exclude.json";
const VAULT_LOCK: &str = "vault.lock";
/// A list file larger than this is treated as corrupt.
const LIST_READ_LIMIT: u64 = 4 * 1024 * 1024;

/// A set of note paths kept in a JSON array under `.agentnotes/`: the pins
/// ([`PathList::pins`]) or the notes excluded from agents ([`PathList::agent_exclude`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathList {
    file: &'static str,
    paths: BTreeSet<String>,
    /// What [`PathList::set`] and [`PathList::rename`] did since the last save: each path, listed
    /// or not. A save applies these to the list as it is on disk then, so a change another
    /// writer saved in between is kept.
    changes: BTreeMap<String, bool>,
}

#[derive(thiserror::Error, Debug)]
pub enum MetaError {
    #[error("A pasta “{}” não pôde ser preparada: {reason}", path.display())]
    Folder { path: PathBuf, reason: String },
    #[error("A lista “{}” não pôde ser lida: {reason}", path.display())]
    Unreadable { path: PathBuf, reason: String },
    #[error("O cofre está ocupado com outra operação; tente de novo em instantes.")]
    Busy,
    #[error(transparent)]
    Save(#[from] SaveError),
}

/// The vault's own lock, an OS file lock (`flock`) on `.agentnotes/vault.lock`. Whoever decides
/// what is excluded from agents and acts on it holds it from the reading of the list to the last
/// file that decision covers: a snapshot from loading the exclusions to its last copy, an import
/// from saving the exclusions to its last note, a list save from its re-read to its write. Every
/// process that opens the vault, by any path to it, locks the same file. Dropping it unlocks.
#[derive(Debug)]
pub struct VaultLock {
    meta: Arc<Folder>,
    _file: fs::File,
}

impl VaultLock {
    /// Waits for the vault's lock.
    pub fn acquire(root: &Path) -> Result<VaultLock, MetaError> {
        let (meta, file) = open_lock(root)?;
        match file.try_lock() {
            Ok(()) => {}
            Err(fs::TryLockError::WouldBlock) => {
                #[cfg(any(test, feature = "test-support"))]
                if let Some(hook) = LOCK_WAIT.with(|wait| wait.borrow_mut().take()) {
                    hook();
                }
                file.lock().map_err(|error| lock_failure(&meta, &error))?;
            }
            Err(fs::TryLockError::Error(error)) => return Err(lock_failure(&meta, &error)),
        }
        Ok(VaultLock { meta, _file: file })
    }

    /// The vault's lock when no one holds it, else [`MetaError::Busy`].
    pub fn try_acquire(root: &Path) -> Result<VaultLock, MetaError> {
        let (meta, file) = open_lock(root)?;
        match file.try_lock() {
            Ok(()) => Ok(VaultLock { meta, _file: file }),
            Err(fs::TryLockError::WouldBlock) => Err(MetaError::Busy),
            Err(fs::TryLockError::Error(error)) => Err(lock_failure(&meta, &error)),
        }
    }
}

/// `.agentnotes` at `root`, made when missing and never through a link, and its lock file, made
/// the same way and opened only when it is the regular file that folder holds.
fn open_lock(root: &Path) -> Result<(Arc<Folder>, fs::File), MetaError> {
    let meta = meta_folder_made(root)?;
    let name = OsStr::new(VAULT_LOCK);
    let absent = FileBinding::Absent {
        folder: Some(meta.identity()),
        previous: None,
    };
    match meta.write(name, b"", &absent) {
        Ok(_)
        | Err(
            SaveError::NotDurable { .. }
            | SaveError::FileChangedOnDisk { .. }
            | SaveError::NameTaken { .. },
        ) => {}
        Err(error) => return Err(error.into()),
    }
    let path = meta.path().join(name);
    let refused = |reason: &str| MetaError::Folder {
        path: path.clone(),
        reason: reason.to_owned(),
    };
    let file = fs::File::open(&path).map_err(|error| refused(&error.to_string()))?;
    let opened = file
        .metadata()
        .map_err(|error| refused(&error.to_string()))?;
    let entry = fs::symlink_metadata(&path).map_err(|error| refused(&error.to_string()))?;
    let identity = |found: &fs::Metadata| Some(NodeIdentity::of_metadata(found));
    if !entry.is_file()
        || !opened.is_file()
        || identity(&opened) != identity(&entry)
        || identity(&opened) != meta.file_identity(name)
    {
        return Err(refused("não é um arquivo comum da pasta do cofre"));
    }
    Ok((meta, file))
}

fn lock_failure(meta: &Folder, error: &std::io::Error) -> MetaError {
    MetaError::Folder {
        path: meta.path().join(VAULT_LOCK),
        reason: error.to_string(),
    }
}

/// `.agentnotes` at `root`, made when missing; a link or a file there is refused.
fn meta_folder_made(root: &Path) -> Result<Arc<Folder>, MetaError> {
    let folder = root.join(META_FOLDER);
    let refused = |reason: String| MetaError::Folder {
        path: folder.clone(),
        reason,
    };
    match fs::symlink_metadata(&folder) {
        Ok(found) if found.is_dir() => {}
        Ok(_) => return Err(refused("não é uma pasta".to_owned())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            match fs::create_dir(&folder) {
                Ok(()) => {}
                // Another writer made it first.
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(refused(error.to_string())),
            }
        }
        Err(error) => return Err(refused(error.to_string())),
    }
    meta_folder(root).ok_or_else(|| refused("não é uma pasta".to_owned()))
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
            changes: BTreeMap::new(),
        })
    }

    /// The list in `file`; missing folder or file is an empty list. A link at `.agentnotes` or
    /// at the file is never followed and is an error. Entries that are not relative paths are
    /// dropped.
    fn read(root: &Path, file: &'static str) -> Result<PathList, MetaError> {
        let empty = PathList {
            file,
            paths: BTreeSet::new(),
            changes: BTreeMap::new(),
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
        Ok(PathList {
            file,
            paths,
            changes: BTreeMap::new(),
        })
    }

    pub fn contains(&self, path: &str) -> bool {
        self.paths.contains(path)
    }

    /// Adds or removes `path`; returns whether the list changed.
    pub fn set(&mut self, path: &str, listed: bool) -> bool {
        if listed && !is_relative(path) {
            return false;
        }
        self.changes.insert(path.to_owned(), listed);
        if listed {
            self.paths.insert(path.to_owned())
        } else {
            self.paths.remove(path)
        }
    }

    /// Follows a note's rename; returns whether the list changed.
    pub fn rename(&mut self, from: &str, to: &str) -> bool {
        let moved = self.contains(from);
        if moved {
            self.set(from, false);
            self.set(to, true);
        }
        moved
    }

    /// Whether [`PathList::set`] or [`PathList::rename`] ran since the last save.
    pub fn has_changes(&self) -> bool {
        !self.changes.is_empty()
    }

    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.paths.iter().map(String::as_str)
    }

    /// Writes the list through `safe_save`, creating `.agentnotes/` when needed, under the
    /// vault's lock ([`MetaError::Busy`] while another holds it). A link at `.agentnotes` or at
    /// the file is refused, never written through: a vault can come from anyone, and a link there
    /// could name any file of the user's.
    pub fn save(&mut self, root: &Path) -> Result<(), MetaError> {
        let lock = VaultLock::try_acquire(root)?;
        self.save_locked(&lock)
    }

    /// [`PathList::save`] by the holder of the vault's `lock`. The list is read again first and
    /// this list's changes applied to it, so another writer's are kept; afterwards this list is
    /// the one on disk. A list that is not valid JSON is replaced, as no one could read it.
    pub fn save_locked(&mut self, lock: &VaultLock) -> Result<(), MetaError> {
        let meta = &lock.meta;
        let name = OsStr::new(self.file);
        let (mut paths, binding) = match meta.read_at_most(name, LIST_READ_LIMIT) {
            Ok((bytes, binding)) => {
                let paths = serde_json::from_slice::<Vec<String>>(&bytes)
                    .map(|found| found.into_iter().filter(|path| is_relative(path)).collect())
                    .unwrap_or_else(|_| self.paths.clone());
                (paths, binding)
            }
            Err(_) if is_missing(&meta.path().join(name)) => (
                BTreeSet::new(),
                FileBinding::Absent {
                    folder: Some(meta.identity()),
                    previous: None,
                },
            ),
            Err(error) => return Err(error.into()),
        };
        for (path, &listed) in &self.changes {
            if listed {
                paths.insert(path.clone());
            } else {
                paths.remove(path);
            }
        }
        let mut bytes = serde_json::to_vec_pretty(&paths).map_err(|error| MetaError::Folder {
            path: meta.path().to_path_buf(),
            reason: json_failure(&error),
        })?;
        bytes.push(b'\n');
        meta.write(name, &bytes, &binding)?;
        self.paths = paths;
        self.changes.clear();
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
