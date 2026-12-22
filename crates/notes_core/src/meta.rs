use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use safe_save::{FileBinding, Folder, SaveError};

use crate::vault::is_relative;

pub(crate) const META_FOLDER: &str = ".agentnotes";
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
    /// The list is written, but the system did not confirm its folder holds it durably
    /// ([`PathList::save_locked_durably`]): after a power cut it could be the older one.
    #[error(
        "A lista “{}” foi gravada, mas o sistema não confirmou que ela está no disco ({reason}).",
        path.display()
    )]
    Unsynced { path: PathBuf, reason: String },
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

/// Explicit phase of a [`NoteMove`] under [`VaultLock`].
#[derive(Debug)]
enum MoveState {
    /// Vault lock taken and exclusion list read; destination has not been added yet.
    Locked,
    /// Pre-move destination check/update ran; `added` lists only entries this move itself
    /// inserted so [`NoteMove::abort`] can remove them without touching pre-existing entries.
    Covered { added: Vec<String> },
}

/// A move of the note at `from` (vault-relative) under the vault's lock, its exclusion from
/// agents carried along. While a snapshot, an import or a list save holds the lock, [`begin`]
/// is [`MetaError::Busy`] and the move does not happen. For an excluded note, [`cover`] lists the
/// destination before the move, so no snapshot ever finds the note at an unlisted path,
/// [`abort`] rolls back any entry [`cover`] or [`exclude`] added if the move fails, and
/// [`finish`] drops the old path after it. A note is excluded as a snapshot sees it
/// ([`PathList::covers`]): listed, in a listed folder, or listed under another spelling.
///
/// [`begin`]: NoteMove::begin
/// [`cover`]: NoteMove::cover
/// [`abort`]: NoteMove::abort
/// [`finish`]: NoteMove::finish
#[derive(Debug)]
pub struct NoteMove {
    lock: VaultLock,
    list: PathList,
    from: String,
    excluded: bool,
    state: MoveState,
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
            state: MoveState::Locked,
        })
    }

    /// When the note is excluded, saves the list with `to` excluded too. Call it before the note
    /// moves to `to`, and call [`abort`](Self::abort) (or leave the note where it is) when the
    /// filesystem move fails.
    pub fn cover(&mut self, to: &str) -> Result<(), MetaError> {
        if !self.excluded {
            if matches!(self.state, MoveState::Locked) {
                self.state = MoveState::Covered { added: Vec::new() };
            }
            return Ok(());
        }
        self.exclude(to)
    }

    /// Saves the list with `to` excluded, whether the note is or not: for a move whose note may
    /// have lost its exclusion before, as one coming back from the Trash. Call it before the note
    /// moves to `to`, and call [`abort`](Self::abort) when the filesystem move fails.
    /// A `to` the list already names, or one in a folder it names, gains no entry of its own,
    /// which would outlive the folder's; the list is still saved again durably, since the entry
    /// that covers `to` may come from a save the system never confirmed (a plain
    /// [`PathList::save`], or a take-out below that failed), and [`MetaError::Unsynced`] refuses
    /// the move as it does for a new entry. That save changes nothing in the list.
    pub fn exclude(&mut self, to: &str) -> Result<(), MetaError> {
        if path_prefixes(to).any(|place| self.list.contains(place)) {
            self.list.save_locked_durably(&self.lock)?;
            if matches!(self.state, MoveState::Locked) {
                self.state = MoveState::Covered { added: Vec::new() };
            }
            return Ok(());
        }
        let before = self.list.clone();
        self.list.set(to, true);
        if !self.list.contains(to) {
            self.list = before;
            return Err(MetaError::NotListable(to.to_owned()));
        }
        // Durable before the note moves there: the move itself is synced, so a list that might
        // be the older one after a power cut could leave the note excluded nowhere.
        if let Err(error) = self.list.save_locked_durably(&self.lock) {
            if matches!(error, MetaError::Unsynced { .. }) {
                // Written, though: take `to` out again, or a retry would find it listed, skip the
                // save and move the note with nothing confirmed. A take-out that fails too leaves
                // an extra exclusion, which keeps no note in; the refusal stands either way.
                self.list.set(to, false);
                let _ = self.list.save_locked(&self.lock);
            }
            self.list = before;
            return Err(error);
        }
        match &mut self.state {
            MoveState::Locked => {
                self.state = MoveState::Covered {
                    added: vec![to.to_owned()],
                };
            }
            MoveState::Covered { added } => added.push(to.to_owned()),
        }
        Ok(())
    }

    /// Rolls back any destination exclusion entry added by [`cover`](Self::cover) or
    /// [`exclude`](Self::exclude) while still holding the vault's lock, when the move itself did
    /// not happen. Entries that were already present (including covering folder entries) stay
    /// untouched.
    pub fn abort(mut self) -> Result<PathList, MetaError> {
        let added = match std::mem::replace(&mut self.state, MoveState::Locked) {
            MoveState::Locked => Vec::new(),
            MoveState::Covered { added } => added,
        };
        if added.is_empty() {
            return Ok(self.list);
        }
        let before = self.list.clone();
        for path in added {
            self.list.set(&path, false);
        }
        match self.list.save_locked(&self.lock) {
            Ok(()) => Ok(self.list),
            Err(error) => {
                self.list = before;
                Err(error)
            }
        }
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

/// `.agentnotes` at `root`, made when missing; a link or a file there is refused. The vault
/// root is synced when this call made the folder, or always with `sync_root`, so the folder's
/// entry survives a power cut; a failed sync comes back as the second value, the folder made all
/// the same.
pub(crate) fn meta_folder_made(
    root: &Path,
    sync_root: bool,
) -> Result<(Arc<Folder>, Option<String>), MetaError> {
    let folder = root.join(META_FOLDER);
    let refused = |reason: String| MetaError::Folder {
        path: folder.clone(),
        reason,
    };
    let created = match fs::symlink_metadata(&folder) {
        Ok(found) if found.is_dir() => false,
        Ok(_) => return Err(refused("não é uma pasta".to_owned())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            use std::os::unix::fs::DirBuilderExt as _;
            // The metadata folder holds the exclusion list and the pins: another local user
            // must not be able to list it, whatever the umask says.
            match fs::DirBuilder::new().mode(0o700).create(&folder) {
                Ok(()) => true,
                // Another writer made it first.
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => false,
                Err(error) => return Err(refused(error.to_string())),
            }
        }
        Err(error) => return Err(refused(error.to_string())),
    };
    let vault = Folder::open(root).map_err(|error| refused(error.to_string()))?;
    let made = vault
        .real_sub_folder(OsStr::new(META_FOLDER))
        .ok()
        .flatten()
        .ok_or_else(|| refused("não é uma pasta".to_owned()))?;
    // If `.agentnotes` already existed and was writable by another local account (mode or ACL),
    // fail closed instead of stripping write access and erasing evidence that policy files could
    // have been modified or removed.
    if !created {
        made.verify_unwritable_by_others()
            .map_err(|error| refused(error.to_string()))?;
    }
    // Strip any group/other read access (e.g. legacy 0755) or ACL inherited on creation without
    // granting write to a read-only folder, and refuse any folder another account owns.
    made.ensure_private()
        .map_err(|error| refused(error.to_string()))?;
    let unsynced = if created || sync_root {
        use std::os::fd::AsFd as _;
        safe_save::sync_parent(vault.as_fd())
    } else {
        None
    };
    Ok((made, unsynced))
}

/// A file's device and inode: the entry itself, however its path is spelled.
type DiskEntry = (u64, u64);

/// The entry at `rel` under `root`, never following a link there; `None` when nothing is there.
fn entry_on_disk(root: &Path, rel: &str) -> Result<Option<DiskEntry>, String> {
    match fs::symlink_metadata(root.join(rel)) {
        Ok(found) => Ok(Some((found.dev(), found.ino()))),
        Err(error)
            if matches!(
                error.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) =>
        {
            Ok(None)
        }
        Err(error) => Err(error.to_string()),
    }
}

/// What a [`PathList`] covers in one vault ([`PathList::coverage`]).
pub struct Coverage<'a> {
    list: &'a PathList,
    root: &'a Path,
    listed: Result<HashSet<DiskEntry>, String>,
}

impl Coverage<'_> {
    /// [`PathList::covers`], from the entries already looked up.
    pub fn covers(&self, rel_path: &str) -> Result<bool, MetaError> {
        if self.list.names(rel_path) {
            return Ok(true);
        }
        let listed = self
            .listed
            .as_ref()
            .map_err(|reason| MetaError::Lookup(reason.clone()))?;
        if listed.is_empty() {
            return Ok(false);
        }
        for place in path_prefixes(rel_path) {
            let place = entry_on_disk(self.root, place).map_err(MetaError::Lookup)?;
            if place.is_some_and(|place| listed.contains(&place)) {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

impl PathList {
    pub fn agent_exclude(root: &Path) -> PathList {
        PathList::load(root, AGENT_EXCLUDE)
    }

    /// The excluded notes for a decision that must not fail open, such as what goes to an
    /// agent: a missing list is empty only when another local user cannot rename `.agentnotes`
    /// out of the vault root; a list that cannot be read, is too large, is not a JSON array of
    /// paths, sits behind a link, or could be written by another local account is an error
    /// instead of "nothing excluded".
    pub fn agent_exclude_checked(root: &Path) -> Result<PathList, MetaError> {
        Self::agent_exclude_checked_with(root, true)
    }

    /// Read-only variant of [`PathList::agent_exclude_checked`] for previews and dry runs:
    /// enforces every ownership, parent-directory, and file-permission check without mutating
    /// `.agentnotes` permissions on disk.
    pub(crate) fn agent_exclude_checked_readonly(root: &Path) -> Result<PathList, MetaError> {
        Self::agent_exclude_checked_with(root, false)
    }

    fn agent_exclude_checked_with(root: &Path, narrow_dir: bool) -> Result<PathList, MetaError> {
        let vault_folder = Folder::open(root)?;
        vault_folder
            .verify_unshared_parent()
            .map_err(|error| MetaError::Unreadable {
                path: root.join(META_FOLDER),
                reason: error.to_string(),
            })?;
        let paths = read_meta_json_in_vault::<Vec<String>>(
            &vault_folder,
            AGENT_EXCLUDE,
            LIST_READ_LIMIT,
            narrow_dir,
            true,
        )?
        .unwrap_or_default()
        .into_iter()
        .filter(|path| is_relative(path))
        .collect();
        Ok(PathList {
            file: AGENT_EXCLUDE,
            paths,
            changes: BTreeMap::new(),
        })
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
        let paths = read_meta_json_with::<Vec<String>>(root, file, LIST_READ_LIMIT, true, false)?
            .unwrap_or_default()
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
        if self.names(rel_path) {
            return Ok(true);
        }
        self.coverage(root).covers(rel_path)
    }

    /// Whether an entry is `rel_path` or a folder it lies in, as spelled.
    fn names(&self, rel_path: &str) -> bool {
        path_prefixes(rel_path).any(|place| self.contains(place))
    }

    /// [`PathList::covers`] for many paths: what the entries name on disk is looked up here,
    /// once, not again for every path.
    pub fn coverage<'a>(&'a self, root: &'a Path) -> Coverage<'a> {
        let listed = self
            .paths()
            .filter_map(|path| entry_on_disk(root, path).transpose())
            .collect();
        Coverage {
            list: self,
            root,
            listed,
        }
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
        self.write_locked(lock, false).map(drop)
    }

    /// [`PathList::save_locked`], refused with [`MetaError::Unsynced`] when the list is written
    /// but its folder's `fsync` failed: whoever writes a file this list must cover first waits
    /// for the list to be durable, or a power cut could leave the file without its exclusion.
    /// The vault root is synced too, so `.agentnotes` itself is confirmed, even when an earlier
    /// save made it without confirming it. After that refusal this list is the one on disk, as
    /// after a save.
    pub fn save_locked_durably(&mut self, lock: &VaultLock) -> Result<(), MetaError> {
        let (path, saved) = self.write_locked(lock, true)?;
        match saved.unsynced {
            None => Ok(()),
            Some(reason) => Err(MetaError::Unsynced { path, reason }),
        }
    }

    /// Writes the list as [`PathList::save_locked`] says; returns its path and the write, whose
    /// `unsynced` also holds a failed sync of the vault root ([`meta_folder_made`]).
    fn write_locked(
        &mut self,
        lock: &VaultLock,
        sync_root: bool,
    ) -> Result<(PathBuf, safe_save::Saved), MetaError> {
        let (meta, root_unsynced) = meta_folder_made(&lock.root, sync_root)?;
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
                    previous: Some(safe_save::FilePermissions::owner_only()),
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
        let mut saved = meta.write(name, &bytes, &binding)?;
        saved.unsynced = saved.unsynced.or(root_unsynced);
        self.paths = paths;
        self.changes.clear();
        Ok((meta.path().join(name), saved))
    }
}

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

pub(crate) fn path_prefixes(rel_path: &str) -> impl Iterator<Item = &str> {
    rel_path
        .match_indices('/')
        .map(|(at, _)| &rel_path[..at])
        .chain([rel_path])
}

/// Reads JSON from `.agentnotes/<file>` up to `limit` bytes without mutating `.agentnotes`
/// permissions (refusing symlinks, foreign ownership, and ownership-ignoring mounts). Used by
/// dry runs and read-only scans.
pub(crate) fn read_meta_json_readonly<T: serde::de::DeserializeOwned>(
    root: &Path,
    file: &str,
    limit: u64,
) -> Result<Option<T>, MetaError> {
    read_meta_json_with(root, file, limit, false, false)
}

/// Reads JSON from `.agentnotes/<file>` up to `limit` bytes, narrowing `.agentnotes` to owner-only
/// first and refusing symlinks or foreign ownership. Returns `Ok(None)` when `.agentnotes` or
/// `<file>` is missing.
pub(crate) fn read_meta_json<T: serde::de::DeserializeOwned>(
    root: &Path,
    file: &str,
    limit: u64,
) -> Result<Option<T>, MetaError> {
    read_meta_json_with(root, file, limit, true, false)
}

fn read_meta_json_with<T: serde::de::DeserializeOwned>(
    root: &Path,
    file: &str,
    limit: u64,
    narrow_dir: bool,
    strict_file: bool,
) -> Result<Option<T>, MetaError> {
    let vault_folder = Folder::open(root)?;
    read_meta_json_in_vault(&vault_folder, file, limit, narrow_dir, strict_file)
}

fn read_meta_json_in_vault<T: serde::de::DeserializeOwned>(
    vault_folder: &std::sync::Arc<Folder>,
    file: &str,
    limit: u64,
    narrow_dir: bool,
    strict_file: bool,
) -> Result<Option<T>, MetaError> {
    let folder_path = vault_folder.path().join(META_FOLDER);
    if !vault_folder.has_entry(OsStr::new(META_FOLDER))? {
        return Ok(None);
    }
    let unreadable = |reason: String| MetaError::Unreadable {
        path: folder_path.join(file),
        reason,
    };
    let meta = vault_folder
        .real_sub_folder(OsStr::new(META_FOLDER))?
        .ok_or_else(|| unreadable("“.agentnotes” é um link".to_owned()))?;
    // Refuse any group/world-writable or ACL-writable `.agentnotes` BEFORE narrowing read bits,
    // so neither `pins` nor `import-map` can erase write-tampering evidence before
    // `agent_exclude_checked` runs.
    meta.verify_unwritable_by_others()
        .map_err(|error| unreadable(error.to_string()))?;
    let dir_check = if narrow_dir {
        meta.ensure_private()
    } else {
        meta.verify_owner()
    };
    dir_check.map_err(|error| unreadable(error.to_string()))?;
    let name = OsStr::new(file);
    if !meta.has_entry(name)? {
        return Ok(None);
    }
    let read_result = if strict_file {
        meta.read_private_at_most(name, limit)
    } else {
        meta.read_at_most(name, limit)
    };
    let bytes = match read_result {
        Ok((bytes, _)) => bytes,
        Err(error) => return Err(error.into()),
    };
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|error| unreadable(json_failure(&error)))
}

pub(crate) fn is_missing(path: &Path) -> bool {
    matches!(fs::symlink_metadata(path), Err(error) if error.kind() == std::io::ErrorKind::NotFound)
}
