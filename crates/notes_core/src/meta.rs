use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::MetadataExt as _;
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
    #[error("“{0}” não pode entrar na lista de exclusões.")]
    NotListable(String),
    /// What an exclusion names could not be looked up, so what it leaves out is unknown. The
    /// path is left out: it may be a note's title.
    #[error("Uma exclusão dos agentes não pôde ser consultada: {0}")]
    Lookup(String),
    #[error(transparent)]
    Save(#[from] SaveError),
}

/// The vault's own lock, an OS file lock (`flock`) on the vault's folder itself. Whoever decides
/// what is excluded from agents and acts on it holds it from the reading of the list to the last
/// file that decision covers: a snapshot from loading the exclusions to its last copy, an import
/// from reading the exclusions and its map to saving the map, a note's move ([`NoteMove`]) from
/// reading the list to its last save, a list save from its re-read to its write. Every
/// process that opens the vault, by any path to it, locks the same folder, and taking the lock
/// writes nothing, so a read-only vault can be locked too. Dropping it unlocks.
#[derive(Debug)]
pub struct VaultLock {
    root: PathBuf,
    _folder: fs::File,
}

impl VaultLock {
    /// Waits for the vault's lock.
    pub fn acquire(root: &Path) -> Result<VaultLock, MetaError> {
        let folder = open_root(root)?;
        match folder.try_lock() {
            Ok(()) => {}
            Err(fs::TryLockError::WouldBlock) => {
                #[cfg(any(test, feature = "test-support"))]
                if let Some(hook) = LOCK_WAIT.with(|wait| wait.borrow_mut().take()) {
                    hook();
                }
                folder.lock().map_err(|error| lock_failure(root, &error))?;
            }
            Err(fs::TryLockError::Error(error)) => return Err(lock_failure(root, &error)),
        }
        Ok(VaultLock {
            root: root.to_path_buf(),
            _folder: folder,
        })
    }

    /// The vault's lock when no one holds it, else [`MetaError::Busy`].
    pub fn try_acquire(root: &Path) -> Result<VaultLock, MetaError> {
        let folder = open_root(root)?;
        match folder.try_lock() {
            Ok(()) => Ok(VaultLock {
                root: root.to_path_buf(),
                _folder: folder,
            }),
            Err(fs::TryLockError::WouldBlock) => Err(MetaError::Busy),
            Err(fs::TryLockError::Error(error)) => Err(lock_failure(root, &error)),
        }
    }
}

/// A move of the note at `from` (vault-relative) under the vault's lock, its exclusion from
/// agents carried along. While a snapshot, an import or a list save holds the lock, [`begin`]
/// is [`MetaError::Busy`] and the move does not happen. For an excluded note, [`cover`] lists the
/// destination before the move, so no snapshot ever finds the note at an unlisted path, and
/// [`finish`] drops the old path after it. A note is excluded as a snapshot sees it
/// ([`PathList::covers`]): listed, in a listed folder, or listed under another spelling.
///
/// [`begin`]: NoteMove::begin
/// [`cover`]: NoteMove::cover
/// [`finish`]: NoteMove::finish
#[derive(Debug)]
pub struct NoteMove {
    lock: VaultLock,
    list: PathList,
    from: String,
    excluded: bool,
}

impl NoteMove {
    /// Takes the vault's lock and reads the exclusion list; a list that cannot be read is an
    /// error, since whether the note is excluded is then unknown.
    pub fn begin(root: &Path, from: &str) -> Result<NoteMove, MetaError> {
        let lock = VaultLock::try_acquire(root)?;
        let list = PathList::agent_exclude_checked(root)?;
        let excluded = list.covers(root, from)?;
        Ok(NoteMove {
            lock,
            list,
            from: from.to_owned(),
            excluded,
        })
    }

    /// When the note is excluded, saves the list with `to` excluded too. Call it before the note
    /// moves to `to`, and leave the note where it is when it fails.
    pub fn cover(&mut self, to: &str) -> Result<(), MetaError> {
        if !self.excluded {
            return Ok(());
        }
        self.exclude(to)
    }

    /// Saves the list with `to` excluded, whether the note is or not: for a move whose note may
    /// have lost its exclusion before, as one coming back from the Trash. Call it before the note
    /// moves to `to`, and leave the note where it is when it fails.
    /// A `to` the list already names, or one in a folder it names, gains no entry of its own,
    /// which would outlive the folder's.
    pub fn exclude(&mut self, to: &str) -> Result<(), MetaError> {
        let folders = to.match_indices('/').map(|(at, _)| &to[..at]);
        if folders.chain([to]).any(|place| self.list.contains(place)) {
            return Ok(());
        }
        self.list.set(to, true);
        if !self.list.contains(to) {
            return Err(MetaError::NotListable(to.to_owned()));
        }
        self.list.save_locked(&self.lock)
    }

    /// After the move: drops the old path from the list when it is listed as such (a folder or
    /// another spelling that covered it stays), and returns the list as saved. When the drop
    /// fails, the old path stays excluded, which keeps no note in, and the error comes with the
    /// list as it was.
    pub fn finish(mut self) -> (PathList, Result<(), MetaError>) {
        if !self.list.contains(&self.from) {
            return (self.list, Ok(()));
        }
        let before = self.list.clone();
        self.list.set(&self.from, false);
        match self.list.save_locked(&self.lock) {
            Ok(()) => (self.list, Ok(())),
            Err(error) => (before, Err(error)),
        }
    }

    /// Whether the note was excluded when the move began.
    pub fn excluded(&self) -> bool {
        self.excluded
    }

    /// Ends the move keeping the old path listed; returns the list as saved.
    pub fn keep(self) -> PathList {
        self.list
    }
}

/// The vault's folder, opened read-only to be locked.
fn open_root(root: &Path) -> Result<fs::File, MetaError> {
    let folder = fs::File::open(root).map_err(|error| lock_failure(root, &error))?;
    let found = folder
        .metadata()
        .map_err(|error| lock_failure(root, &error))?;
    if !found.is_dir() {
        return Err(MetaError::Folder {
            path: root.to_path_buf(),
            reason: "não é uma pasta".to_owned(),
        });
    }
    Ok(folder)
}

fn lock_failure(root: &Path, error: &std::io::Error) -> MetaError {
    MetaError::Folder {
        path: root.to_path_buf(),
        reason: format!("o cofre não pôde ser travado: {error}"),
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

    /// Whether a snapshot of the vault at `root` leaves `rel_path` out, by the rule
    /// `run_workspace`'s walk applies (`Excluded::contains` in its snapshot): an entry is
    /// `rel_path` or a folder it lies in, as spelled or as the entry on disk, so on a volume that
    /// ignores case "pasta" in the list covers "Pasta/a.md". Entries are looked up without
    /// following a link there; one that names nothing covers nothing. Any other failed lookup is
    /// an error, as the snapshot refuses it, since what the entry covers is then unknown.
    pub fn covers(&self, root: &Path, rel_path: &str) -> Result<bool, MetaError> {
        let places = || {
            rel_path
                .match_indices('/')
                .map(|(at, _)| &rel_path[..at])
                .chain([rel_path])
        };
        if places().any(|place| self.contains(place)) {
            return Ok(true);
        }
        let entry = |rel: &str| match fs::symlink_metadata(root.join(rel)) {
            Ok(found) => Ok(Some((found.dev(), found.ino()))),
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) =>
            {
                Ok(None)
            }
            Err(error) => Err(MetaError::Lookup(error.to_string())),
        };
        let mut listed = HashSet::new();
        for path in self.paths() {
            listed.extend(entry(path)?);
        }
        if listed.is_empty() {
            return Ok(false);
        }
        for place in places() {
            if entry(place)?.is_some_and(|place| listed.contains(&place)) {
                return Ok(true);
            }
        }
        Ok(false)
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
    /// the one on disk. An exclusion list that is not valid JSON is refused and left as it is:
    /// a snapshot refuses it too, and replacing it would drop what it excluded. The pins, which
    /// only order the list, are replaced.
    pub fn save_locked(&mut self, lock: &VaultLock) -> Result<(), MetaError> {
        let meta = meta_folder_made(&lock.root)?;
        let name = OsStr::new(self.file);
        let (mut paths, binding) = match meta.read_at_most(name, LIST_READ_LIMIT) {
            Ok((bytes, binding)) => match serde_json::from_slice::<Vec<String>>(&bytes) {
                Ok(found) => (
                    found.into_iter().filter(|path| is_relative(path)).collect(),
                    binding,
                ),
                Err(error) if self.file == AGENT_EXCLUDE => {
                    return Err(MetaError::Unreadable {
                        path: meta.path().join(name),
                        reason: format!(
                            "{}; a lista de exclusões está danificada e precisa ser corrigida à \
                             mão antes de qualquer mudança",
                            json_failure(&error)
                        ),
                    });
                }
                Err(_) => (self.paths.clone(), binding),
            },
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
