//! The save writer of ENC-SAVE-1 (docs/spec/05-encodings.md) and VIEW-EXT-1's safety addition
//! (docs/spec/03-editing.md), ported from the archived Swift `DocumentIO` (hardening K1, K2, K7,
//! K7.1, K7.2, K8, K9 and K10 in docs/specs/hardening/spec.md).
//!
//! Notepad++ truncates the target and writes in place. Tessera never does: the bytes are staged in
//! a private directory beside the file and swapped in, and every save is bound to the file that was
//! opened (or last written), so a path that names another file by now is refused, not written.
//!
//! The writer receives the final bytes; encoding conversion happens before it.

#[cfg(any(test, feature = "fault"))]
#[doc(hidden)]
pub mod fault;
#[cfg(test)]
mod properties;
#[cfg(target_os = "macos")]
pub mod settings;
#[cfg(all(test, target_os = "macos"))]
mod settings_checker;
mod sys;
#[cfg(test)]
mod tests;
pub mod within;

use std::ffi::{CStr, CString, OsStr, OsString, c_int};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use libc::{gid_t, mode_t, uid_t};

use sys::{Fd, check, errno, strerror};

/// Characters no path component may hold: controls, bidi and zero-width marks (which reorder or
/// hide what a reviewer sees), and lookalikes of `/`, `\` and `.`. The vault's `RelPath` and the
/// Apple Notes import sanitizers share this one set, so they cannot drift apart: a path the
/// import writes into `agent-exclude.json` must be one a snapshot accepts.
pub fn is_disallowed_path_char(c: char) -> bool {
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

/// A file or folder as the file system names it: device and inode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NodeIdentity {
    pub dev: u64,
    pub ino: u64,
}

impl NodeIdentity {
    #[allow(
        clippy::unnecessary_cast,
        reason = "`dev_t` is `i32` on macOS and already `u64` on Linux"
    )]
    fn of(info: &libc::stat) -> NodeIdentity {
        NodeIdentity::from_raw(info.st_dev as u64, info.st_ino)
    }

    /// As `std::fs::Metadata` reports it.
    pub fn of_metadata(found: &std::fs::Metadata) -> NodeIdentity {
        use std::os::unix::fs::MetadataExt as _;
        NodeIdentity::from_raw(found.dev(), found.ino())
    }

    /// Every device number goes through here. `dev_t` is a signed 32-bit number on macOS: its low
    /// 32 bits are the identity, whether the caller widened it with its sign or without. Linux's
    /// is an unsigned 64-bit number, kept whole.
    pub(crate) fn from_raw(dev: u64, ino: u64) -> NodeIdentity {
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        let dev = u64::from(dev as u32);
        NodeIdentity { dev, ino }
    }
}

/// A file's permission bits, owner and group, taken from the same `fstat` as its identity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilePermissions {
    /// The `0o777` bits.
    pub mode: mode_t,
    pub uid: uid_t,
    pub gid: gid_t,
}

impl FilePermissions {
    fn of(info: &libc::stat) -> FilePermissions {
        FilePermissions {
            mode: info.st_mode & 0o777,
            uid: info.st_uid,
            gid: info.st_gid,
        }
    }

    /// Owner-only (`0600`) permissions for the effective user and group, for newly created private
    /// state files written through [`FileBinding::Absent`].
    pub fn owner_only() -> FilePermissions {
        // SAFETY: `geteuid` takes no arguments and cannot fail.
        let uid = unsafe { libc::geteuid() };
        // SAFETY: `getegid` takes no arguments and cannot fail.
        let gid = unsafe { libc::getegid() };
        FilePermissions {
            mode: 0o600,
            uid,
            gid,
        }
    }
}

/// The last-write time of one observed file with the file system's full precision.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileRevision {
    seconds: libc::time_t,
    nanoseconds: libc::c_long,
}

impl FileRevision {
    fn of(info: &libc::stat) -> Self {
        Self {
            seconds: info.st_mtime,
            nanoseconds: info.st_mtime_nsec,
        }
    }

    /// The accepted modification time, if the fields form a representable system timestamp.
    pub fn system_time(self) -> Option<std::time::SystemTime> {
        use std::time::{Duration, UNIX_EPOCH};

        let nanos = u32::try_from(self.nanoseconds).ok()?;
        if nanos >= 1_000_000_000 {
            return None;
        }
        let seconds = self.seconds.unsigned_abs();
        if self.seconds < 0 {
            // A timespec adds its fractional part to the signed whole second.
            let distance =
                Duration::from_secs(seconds).checked_sub(Duration::from_nanos(u64::from(nanos)))?;
            UNIX_EPOCH.checked_sub(distance)
        } else {
            UNIX_EPOCH.checked_add(Duration::new(seconds, nanos))
        }
    }
}

#[cfg(target_vendor = "apple")]
fn fd_created_time(_fd: c_int, info: &libc::stat) -> Option<std::time::SystemTime> {
    FileRevision {
        seconds: info.st_birthtime,
        nanoseconds: info.st_birthtime_nsec,
    }
    .system_time()
}

#[cfg(not(target_vendor = "apple"))]
fn fd_created_time(fd: c_int, _info: &libc::stat) -> Option<std::time::SystemTime> {
    use std::os::fd::FromRawFd;
    // SAFETY: `fd` is an open file descriptor owned by the caller for the duration of this call;
    // `ManuallyDrop` ensures we never close it.
    let borrowed = std::mem::ManuallyDrop::new(unsafe { std::fs::File::from_raw_fd(fd) });
    borrowed
        .metadata()
        .ok()
        .and_then(|meta| meta.created().ok())
}

/// The file a save is bound to (VIEW-EXT-1's safety addition; hardening K7, K7.1, K7.2, K8).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileBinding {
    /// No file was read and no path was named (tests). The writer then takes whatever it finds.
    Unknown,
    /// No file at the name. `folder` is `None` when the folder could not be looked up either: any
    /// folder found later is then a change. `previous` holds the permissions of the file that was
    /// found deleted, whose owner's bits a save recreates it with (K9); `None` for a genuinely new
    /// file, which gets `0666 & !umask`.
    Absent {
        folder: Option<NodeIdentity>,
        previous: Option<FilePermissions>,
    },
    /// `name` is the final name resolution gave (a link at the path followed), as the file system's
    /// bytes: another name in the same folder, a hard link to the same file included, is not this
    /// binding (K7.2, N1), and neither is a canonically equivalent spelling (K8, N5).
    File {
        folder: NodeIdentity,
        file: NodeIdentity,
        name: OsString,
        permissions: FilePermissions,
        revision: FileRevision,
    },
}

impl FileBinding {
    /// The modification time accepted for this binding.
    pub fn revision(&self) -> Option<FileRevision> {
        match self {
            Self::File { revision, .. } => Some(*revision),
            _ => None,
        }
    }

    fn folder(&self) -> Option<NodeIdentity> {
        match self {
            FileBinding::Unknown => None,
            FileBinding::Absent { folder, .. } => *folder,
            FileBinding::File { folder, .. } => Some(*folder),
        }
    }

    /// The destination a Save As panel approved, taken the moment the panel returns: the file the
    /// path names (a link there is followed, as Save follows one, ENC-SAVE-1) in its real folder, or
    /// no file in that folder. Only "no such file" at the final name reads as absent; any other
    /// failure refuses the destination rather than leaving it unchecked (hardening K7.1, F4).
    pub fn destination(path: &Path) -> Result<FileBinding, SaveError> {
        let refused = |code| write_failed(path, code);
        let folder = open_folder(path, true, &mut Seams::default()).map_err(refused)?;
        let name = sys::c_bytes(folder.name.as_bytes()).map_err(refused)?;
        match sys::lstat_at(folder.fd.raw(), &name) {
            Err(libc::ENOENT) => Ok(FileBinding::Absent {
                folder: Some(folder.identity),
                previous: None,
            }),
            Err(code) => Err(refused(code)),
            // Resolution follows a link that leads somewhere; one still here leads nowhere.
            Ok(info) if info.st_mode & libc::S_IFMT == libc::S_IFLNK => Err(refused(libc::ELOOP)),
            Ok(info) => Ok(FileBinding::File {
                folder: folder.identity,
                file: NodeIdentity::of(&info),
                name: folder.name,
                permissions: FilePermissions::of(&info),
                revision: FileRevision::of(&info),
            }),
        }
    }

    /// What the binding becomes once its file is found deleted: no file, in the same folder, to be
    /// recreated owner-only from the permissions the file last had (K9).
    pub fn after_deletion(&self) -> FileBinding {
        match self {
            FileBinding::Unknown => FileBinding::Absent {
                folder: None,
                previous: None,
            },
            FileBinding::Absent { .. } => self.clone(),
            FileBinding::File {
                folder,
                permissions,
                ..
            } => FileBinding::Absent {
                folder: Some(*folder),
                previous: Some(permissions.clone()),
            },
        }
    }
}

/// File-level failures. Every one of them leaves the original file untouched.
#[derive(thiserror::Error, Clone, Debug, PartialEq, Eq)]
pub enum SaveError {
    #[error("“{}” could not be read: {reason}", path.display())]
    NotReadable { path: PathBuf, reason: String },
    /// The file exists and its permissions refuse a write. Notepad++'s words
    /// (`ReadOnlyFileCannotBeSaved`, `english.xml:1639-1641`).
    #[error(
        "“{}”\nThe file is read-only and cannot be saved.\nPlease remove read-only then save your file.",
        path.display()
    )]
    NotWritable { path: PathBuf },
    /// The volume's free space is below the bytes to write (ENC-SAVE-1).
    #[error("“{}” cannot be saved: {needed} bytes are needed and {available} are free.", path.display())]
    NotEnoughRoom {
        path: PathBuf,
        needed: u64,
        available: u64,
    },
    /// The staging directory could not be created beside the document, named by `path`, so two
    /// refused documents in one folder are told apart; the app offers Save As.
    #[error("“{}” cannot be saved: its folder does not allow a temporary file.", path.display())]
    DirectoryNotWritable { path: PathBuf },
    #[error("“{}” could not be written: {reason}", path.display())]
    WriteFailed { path: PathBuf, reason: String },
    /// The path no longer names the file the save is bound to, or names one where none was bound
    /// (VIEW-EXT-1's safety addition, hardening K7): nothing was written.
    #[error("“{}” was replaced on disk after it was opened. It was not saved.", path.display())]
    FileChangedOnDisk { path: PathBuf },
    /// An existing file changed in place after the revision approved for this save.
    #[error("“{}” was modified on disk. It was not saved. Save again to review the current revision.", path.display())]
    FileModifiedOnDisk { path: PathBuf },
    /// The path changed during the save and the swap could not be cleanly undone: the undo took out
    /// a file that is not the save's own, or the undo itself failed. The file another program put
    /// at the path is kept at `kept_at`, inside the staging directory, for the user to recover
    /// (hardening K7.1). When the undo failed, the path may hold the save's new bytes (finding S4),
    /// so the message does not claim either way.
    /// On a volume without the swap, a backup save also returns it when the prior backup, moved
    /// into the staging directory, turned out not to be the expected file and its name was taken
    /// before it could go back: `kept_at` is then that moved entry and `path` the backup's.
    #[error(
        "“{0}” changed on disk while it was being saved. The file found at its place is kept at “{1}”. Check “{0}” before saving again.",
        path.display(),
        kept_at.display()
    )]
    FileChangedOnDiskKeptAside { path: PathBuf, kept_at: PathBuf },
    /// A move to the Trash took an entry that is not the bound file and could not put it back: its
    /// name was taken by then. The entry is kept at `kept_at`, in the Trash ([`trash_bound`]).
    /// Also a backup on a volume without the swap whose prior backup, moved into the staging
    /// directory, could not be put back after the new one failed: it is kept at `kept_at` there.
    #[error(
        "“{}” could not be put back after {reason}. It is kept at “{}”.",
        path.display(),
        kept_at.display()
    )]
    NotPutBack {
        path: PathBuf,
        kept_at: PathBuf,
        reason: String,
    },
    /// A rename's new name is taken; nothing is replaced ([`rename_bound`]).
    #[error("“{}” already exists.", path.display())]
    NameTaken { path: PathBuf },
    /// A [`Folder`] met a link: at the file's name, or as the folder a write goes to.
    #[error("“{}” is reached through a link.", path.display())]
    ThroughLink { path: PathBuf },
}

impl SaveError {
    /// For a failed move ([`rename_bound`], [`trash_bound_into`]): whether every entry is where
    /// it was, the move refused before its rename. A changed file can also be found after the
    /// rename (and the entry renamed back), a file not put back stays moved, and `WriteFailed`
    /// also carries the rename's own errno, which a file system can return after changing both
    /// folders (ext4 on a metadata error), so those may have changed the vault.
    pub fn left_in_place(&self) -> bool {
        matches!(
            self,
            SaveError::NameTaken { .. }
                | SaveError::NotReadable { .. }
                | SaveError::NotWritable { .. }
                | SaveError::DirectoryNotWritable { .. }
                | SaveError::NotEnoughRoom { .. }
        )
    }
}

/// A save that published its bytes: nothing after the rename fails it (finding S1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Saved {
    /// The published file's binding, for the next save.
    pub binding: FileBinding,
    /// The error of the first `fsync` of a folder a rename changed (the file's, then the staging
    /// directory's, then a backup's) that failed: the save is in place, but a power cut could
    /// still undo it. `None` says each `fsync` returned 0, or `EINVAL` from a file system that
    /// cannot sync a directory, so there was nothing to sync there; 0 is no `F_FULLFSYNC`, and an
    /// SMB client reports success without sending anything.
    pub unsynced: Option<String>,
}

fn write_failed(path: &Path, code: c_int) -> SaveError {
    SaveError::WriteFailed {
        path: path.to_path_buf(),
        reason: strerror(code),
    }
}

fn write_failed_because(path: &Path, reason: &str) -> SaveError {
    SaveError::WriteFailed {
        path: path.to_path_buf(),
        reason: reason.to_owned(),
    }
}

// MARK: - The test seam

/// The points of a load or a save where a test plays another program (hardening K7). An errno a
/// hook returns stands in, at the steps that say so, for that step's system call failing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// A load passed the size check and is about to read the bytes.
    Sized,
    /// A load read the bytes and took their binding.
    Read,
    /// A save is about to resolve the path.
    Resolving,
    /// The path is resolved and its folder is about to be opened without following any link; an
    /// errno stands in for the open's.
    FolderResolved,
    /// The path is resolved and its folder opened; nothing has been compared yet.
    Resolved,
    /// The volume is asked whether it enforces ownership; ENOTSUP stands in for a volume that
    /// ignores it (`MNT_IGNORE_OWNERSHIP`).
    Volume,
    /// The staging directory was created by name and is about to be opened.
    StagingCreated,
    /// The staged file was created and is about to lose any ACL it was given.
    StagedFileCreated,
    /// The bytes are written and about to be fsynced; an errno stands in for `fsync`'s.
    Syncing,
    /// The bytes are durable in the staging directory, before the original's metadata is copied.
    Staged,
    /// Immediately before the original's group is given to the staged file; an errno stands in for
    /// `fchown`'s.
    Group,
    /// The original's metadata is on the staged file, which is about to be fsynced again; an errno
    /// stands in for `fsync`'s.
    MetadataSyncing,
    /// Immediately before the swap, or the exclusive rename of a new file; an errno stands in for
    /// the rename's, and the rename is then not made.
    Swap,
    /// The swap took out another file and is about to be undone.
    Undoing,
    /// The file is in place and the folder is about to be fsynced; an errno stands in for its
    /// `fsync`'s, and the save still succeeds, with [`Saved::unsynced`]. A rename, a move to the
    /// Trash and a restore from it reach this step before each folder they changed is fsynced
    /// ([`sync_folders`]), and still succeed.
    FolderSyncing,
    /// A folder that holds a new entry is about to be fsynced ([`sync_parent`]); an errno stands
    /// in for its `fsync`'s, and the entry stays made.
    ParentSyncing,
    /// The folder's sync is done and the staging directory is about to be fsynced; an errno stands
    /// in for its `fsync`'s, and the save still succeeds, with [`Saved::unsynced`].
    StagingSyncing,
    /// On a volume without the swap, a backup's prior file was moved into the staging directory
    /// and the staged file is about to be renamed to the name; an errno is ignored.
    Publishing,
    /// On a volume without the swap, the new backup is at the name and the prior file is about to
    /// be renamed to the staging directory's `doc`; an errno stands in for the rename's, and the
    /// rename is then not made.
    Parking,
    /// The file is in place; the staging directory is removed right after. An errno stands in for
    /// the published file's `fstat`, and the save still succeeds.
    Written,
    /// A move to the Trash is about to rename the checked entry into the Trash; an errno stands
    /// in for the exclusive rename's, and the rename is then not made.
    TrashMove,
    /// The entry is in the Trash and not checked yet; an errno is ignored.
    Trashed,
}

/// What a test may supply in place of the system: a hook at each step, the volume's free space,
/// its facts ([`sys::Volume`]), the owner the staging directory must have (a test cannot give a
/// directory away), and a folder standing in for the Trash. `Default` is the real system.
#[derive(Default)]
pub(crate) struct Seams<'a> {
    pub(crate) step: Option<&'a mut dyn FnMut(Step) -> Result<(), c_int>>,
    pub(crate) free_space: Option<FreeSpace>,
    pub(crate) volume: Option<sys::Volume>,
    pub(crate) staging_owner: Option<uid_t>,
    pub(crate) trash: Option<PathBuf>,
}

impl Seams<'_> {
    fn at(&mut self, step: Step) -> Result<(), c_int> {
        #[cfg(any(test, feature = "fault"))]
        fault::at(step)?;
        match self.step.as_mut() {
            Some(hook) => hook(step),
            None => Ok(()),
        }
    }
}

// MARK: - Free space

/// What the volume says about free space. `Unknown` means it did not answer, and then there is no
/// check: `Buffer.cpp:1546-1557` only refuses when the query itself succeeded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FreeSpace {
    Reported(u64),
    Unknown,
}

/// The volume's free space from the two values macOS reports.
///
/// `volumeAvailableCapacityForImportantUsage` is 0, not absent, on volumes that do not report it
/// (NFS and autofs mounts), so a 0 there means "no answer" and `volumeAvailableCapacity` decides;
/// when neither value exists there is no check, as when `getDiskFreeSpaceWithTimeout` fails in
/// Notepad++ (`Buffer.cpp:1540-1560`).
pub(crate) fn free_space(important_usage: Option<i64>, plain: Option<i64>) -> FreeSpace {
    if let Some(important) = important_usage
        && important > 0
    {
        return FreeSpace::Reported(important.unsigned_abs());
    }
    match plain {
        Some(plain) => FreeSpace::Reported(u64::try_from(plain).unwrap_or(0)),
        None => FreeSpace::Unknown,
    }
}

fn volume_free_space(directory: &Path) -> FreeSpace {
    let (important, plain) = sys::volume_capacity(directory);
    free_space(important, plain)
}

// MARK: - Load

/// Reads a file and returns its bytes with the binding of the very file read (same descriptor), so
/// a later save can tell whether the path still names that file (K1; K7 finding 4; K7.1 F1).
pub fn read_bound(path: &Path) -> Result<(Vec<u8>, FileBinding), SaveError> {
    read_bound_with(path, &mut Seams::default())
}

/// [`read_bound`], refusing a file larger than `limit` bytes before reading it, or once more
/// than `limit` bytes have come (a file that grows while it is read).
pub fn read_bound_at_most(path: &Path, limit: u64) -> Result<(Vec<u8>, FileBinding), SaveError> {
    read_bound_limited(path, limit, &mut Seams::default())
}

// MARK: - A bound folder

/// A folder opened once and kept open, for a walk that must stay inside it (Replace in Files,
/// SRCH-FIF-1). Everything under it is reached by name from a held descriptor, never by path, so
/// a folder or a link put at a path after the walk opened it changes nothing the walk reads or
/// writes. A Save As that makes folders uses [`within::FolderMaker`], whose rules differ.
#[derive(Debug)]
pub struct Folder {
    fd: Fd,
    identity: NodeIdentity,
    /// What the system called it when it was opened: for messages only.
    path: PathBuf,
    /// The folder it was opened from and its name there; `None` for the root.
    place: Option<(Arc<Folder>, OsString)>,
    /// Reached through a link, its own or one above it: read, never written.
    linked: bool,
}

/// One entry of a [`Folder`], as the entry itself says (a link's own flags, not its target's).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderEntry {
    pub name: OsString,
    /// The folder's identity when the entry is one or is a link that leads to one.
    pub folder: Option<NodeIdentity>,
    pub link: bool,
    /// True when the entry itself is a regular file (never true for a link).
    pub regular: bool,
    /// Byte size from `lstatat` when `regular` is true; 0 otherwise.
    pub size: u64,
    /// Non-`ENOENT` `lstatat` failure (such as `EIO`) so callers can report unreadable entries
    /// instead of silently dropping them.
    pub stat_error: Option<String>,
    /// `st_flags` (`UF_HIDDEN` and the rest).
    pub flags: u32,
}

/// Why a [`Folder`] refuses a name that is not one entry of the folder itself.
const NOT_A_NAME: &str = "it is not a single name in its folder";

/// `name` as one entry of a folder, for the `*at` calls: not empty, `.` or `..`, and without a `/`
/// (an absolute or nested path would leave the folder) or a NUL.
fn entry_name(name: &OsStr) -> Result<CString, &'static str> {
    let bytes = name.as_bytes();
    if matches!(bytes, b"" | b"." | b"..") || bytes.contains(&b'/') {
        return Err(NOT_A_NAME);
    }
    sys::c_bytes(bytes).map_err(|_| NOT_A_NAME)
}

impl std::os::fd::AsFd for Folder {
    fn as_fd(&self) -> std::os::fd::BorrowedFd<'_> {
        // SAFETY: the folder owns the descriptor and keeps it open for as long as this borrow lives.
        unsafe { std::os::fd::BorrowedFd::borrow_raw(self.fd.raw()) }
    }
}

impl Folder {
    /// Opens the folder at `path`, following any link in it, once: the walk never resolves a path
    /// again.
    pub fn open(path: &Path) -> Result<Arc<Folder>, SaveError> {
        let failure = |code| SaveError::NotReadable {
            path: path.to_path_buf(),
            reason: strerror(code),
        };
        let fd = Fd::open(
            &sys::c_path(path).map_err(failure)?,
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
        )
        .map_err(failure)?;
        let identity = NodeIdentity::of(&sys::fstat(fd.raw()).map_err(failure)?);
        let path = sys::descriptor_path(fd.raw()).unwrap_or_else(|_| path.to_path_buf());
        Ok(Arc::new(Folder {
            fd,
            identity,
            path,
            place: None,
            linked: false,
        }))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Refuses a folder another account owns or on a volume that ignores ownership, without
    /// mutating its mode or ACL: for read-only previews and dry runs.
    pub fn verify_owner(&self) -> Result<(), SaveError> {
        let volume = sys::volume(self.fd.raw()).map_err(|code| write_failed(&self.path, code))?;
        if sys::ignores_ownership(volume) {
            return Err(write_failed_because(
                &self.path,
                "the volume ignores file ownership",
            ));
        }
        self.refuse_foreign_owner()
    }

    /// Refuses a folder—or any ancestor up to `/`—that another local account can rename entries
    /// out of: one owned by another non-root account, on an ownership-ignoring volume,
    /// group/other-writable without the sticky bit, or carrying an allowing ACL. Walks parent
    /// directories strictly via `openat("..")` on open descriptors so no pathname race occurs.
    pub fn verify_unshared_parent(&self) -> Result<(), SaveError> {
        let check_dir = |fd: c_int| -> Result<NodeIdentity, SaveError> {
            let volume = sys::volume(fd).map_err(|code| write_failed(&self.path, code))?;
            if sys::ignores_ownership(volume) {
                return Err(write_failed_because(
                    &self.path,
                    "the volume ignores file ownership",
                ));
            }
            let info = sys::fstat(fd).map_err(|code| write_failed(&self.path, code))?;
            // SAFETY: `geteuid` takes no arguments and cannot fail.
            let euid = unsafe { libc::geteuid() };
            if info.st_uid != euid && info.st_uid != 0 {
                return Err(write_failed_because(
                    &self.path,
                    "the folder belongs to another account",
                ));
            }
            let sticky = info.st_mode & libc::S_ISVTX != 0;
            if !sticky && info.st_mode & 0o022 != 0 {
                return Err(write_failed_because(
                    &self.path,
                    "another local account can rename entries in this folder",
                ));
            }
            if sys::has_allow_acl(fd).map_err(|code| write_failed(&self.path, code))? {
                return Err(write_failed_because(
                    &self.path,
                    "the folder carries a granting ACL",
                ));
            }
            Ok(NodeIdentity::of(&info))
        };

        let mut cur_id = check_dir(self.fd.raw())?;
        let mut owned_cur: Option<Fd> = None;
        for _ in 0..256 {
            let cur_fd = owned_cur.as_ref().map_or(self.fd.raw(), Fd::raw);
            let parent = Fd::open_at(cur_fd, c"..", sys::O_ANCESTOR | libc::O_CLOEXEC, 0)
                .map_err(|code| write_failed(&self.path, code))?;
            let parent_id = check_dir(parent.raw())?;
            if parent_id == cur_id {
                return Ok(());
            }
            cur_id = parent_id;
            owned_cur = Some(parent);
        }
        Err(write_failed_because(
            &self.path,
            "ancestor chain exceeded depth limit",
        ))
    }

    /// Refuses a folder that another local account can write to: one owned by another account,
    /// on an ownership-ignoring volume, group/other-writable (`mode & 0o022`), or carrying an
    /// allowing ACL. Does not mutate permissions on disk.
    pub fn verify_unwritable_by_others(&self) -> Result<(), SaveError> {
        self.verify_owner()?;
        let info = sys::fstat(self.fd.raw()).map_err(|code| write_failed(&self.path, code))?;
        if info.st_mode & 0o022 != 0 {
            return Err(write_failed_because(
                &self.path,
                "another local account can write this folder",
            ));
        }
        if sys::has_allow_acl(self.fd.raw()).map_err(|code| write_failed(&self.path, code))? {
            return Err(write_failed_because(
                &self.path,
                "the folder carries a granting ACL",
            ));
        }
        Ok(())
    }

    /// Whether an entry `name` exists directly in this folder (`fstatat` with `AT_SYMLINK_NOFOLLOW`).
    pub fn has_entry(&self, name: &OsStr) -> Result<bool, SaveError> {
        let path = self.path.join(name);
        let c_name = entry_name(name).map_err(|reason| SaveError::NotReadable {
            path: path.clone(),
            reason: reason.to_owned(),
        })?;
        match sys::lstat_at(self.fd.raw(), &c_name) {
            Ok(_) => Ok(true),
            Err(libc::ENOENT) => Ok(false),
            Err(code) => Err(SaveError::NotReadable {
                path,
                reason: strerror(code),
            }),
        }
    }

    /// Whether `name` in this folder is a regular file (never following symlinks).
    pub fn is_regular_file(&self, name: &OsStr) -> Result<bool, SaveError> {
        let path = self.path.join(name);
        let c_name = entry_name(name).map_err(|reason| SaveError::NotReadable {
            path: path.clone(),
            reason: reason.to_owned(),
        })?;
        let info =
            sys::lstat_at(self.fd.raw(), &c_name).map_err(|code| SaveError::NotReadable {
                path,
                reason: strerror(code),
            })?;
        Ok(info.st_mode & libc::S_IFMT == libc::S_IFREG)
    }

    /// Names of regular files directly in this folder, listed strictly from this folder's open
    /// descriptor without following symlinks.
    pub fn regular_file_names(&self) -> Result<Vec<OsString>, SaveError> {
        let failure = |code| SaveError::NotReadable {
            path: self.path.clone(),
            reason: strerror(code),
        };
        let names = sys::names_in(self.fd.raw()).map_err(failure)?;
        Ok(names
            .into_iter()
            .filter(|name| {
                let Ok(c_name) = sys::c_bytes(name.as_bytes()) else {
                    return false;
                };
                sys::lstat_at(self.fd.raw(), &c_name)
                    .is_ok_and(|info| info.st_mode & libc::S_IFMT == libc::S_IFREG)
            })
            .collect())
    }

    /// Refuses a folder another account owns (or on an ownership-ignoring volume) and narrows it
    /// to its owner alone: strips group and other bits (`mode & 0o700`, preserving whether the
    /// owner kept it read-only) and removes any granting ACL. A folder already owner-only with no
    /// granting ACL is left untouched so read-only volumes and read-only owner directories still
    /// work.
    pub fn ensure_private(&self) -> Result<(), SaveError> {
        self.verify_owner()?;
        let info = sys::fstat(self.fd.raw()).map_err(|code| write_failed(&self.path, code))?;
        let has_acl =
            sys::has_allow_acl(self.fd.raw()).map_err(|code| write_failed(&self.path, code))?;
        if info.st_mode & 0o077 == 0 && !has_acl {
            return Ok(());
        }
        sys::make_private(self.fd.raw(), info.st_mode & 0o700)
            .map_err(|code| write_failed(&self.path, code))
    }

    fn refuse_foreign_owner(&self) -> Result<(), SaveError> {
        let info = sys::fstat(self.fd.raw()).map_err(|code| write_failed(&self.path, code))?;
        // SAFETY: `geteuid` takes no arguments and cannot fail.
        if info.st_uid != unsafe { libc::geteuid() } {
            return Err(write_failed_because(
                &self.path,
                "the folder belongs to another account",
            ));
        }
        Ok(())
    }

    pub fn identity(&self) -> NodeIdentity {
        self.identity
    }

    /// Whether a link was followed to reach it: [`Folder::write`] refuses it.
    pub fn linked(&self) -> bool {
        self.linked
    }

    /// The entries, in the order the file system lists them.
    pub fn entries(&self) -> Result<Vec<FolderEntry>, SaveError> {
        self.list(true)
    }

    /// [`Folder::entries`] without looking through links: a link's `folder` is always `None`,
    /// so nothing outside is ever stat'ed.
    pub fn entries_no_follow(&self) -> Result<Vec<FolderEntry>, SaveError> {
        self.list(false)
    }

    fn list(&self, follow: bool) -> Result<Vec<FolderEntry>, SaveError> {
        let failure = |code| SaveError::NotReadable {
            path: self.path.clone(),
            reason: strerror(code),
        };
        let names = sys::names_in(self.fd.raw()).map_err(failure)?;
        Ok(names
            .into_iter()
            .filter_map(|name| {
                let c_name = sys::c_bytes(name.as_bytes()).ok()?;
                let info = match sys::lstat_at(self.fd.raw(), &c_name) {
                    Ok(info) => info,
                    Err(libc::ENOENT) => return None,
                    Err(code) => {
                        return Some(FolderEntry {
                            name,
                            folder: None,
                            link: false,
                            regular: false,
                            size: 0,
                            stat_error: Some(strerror(code)),
                            flags: 0,
                        });
                    }
                };
                let link = info.st_mode & libc::S_IFMT == libc::S_IFLNK;
                let target = if link && !follow {
                    None
                } else if link {
                    sys::stat_at(self.fd.raw(), &c_name).ok()
                } else {
                    Some(info)
                };
                let folder = target
                    .filter(|found| found.st_mode & libc::S_IFMT == libc::S_IFDIR)
                    .map(|found| NodeIdentity::of(&found));
                let regular = !link && info.st_mode & libc::S_IFMT == libc::S_IFREG;
                let size = if regular {
                    u64::try_from(info.st_size).unwrap_or(0)
                } else {
                    0
                };
                Some(FolderEntry {
                    name,
                    folder,
                    link,
                    regular,
                    size,
                    stat_error: None,
                    flags: sys::file_flags(&info),
                })
            })
            .collect())
    }

    /// The folder `name` in this one, opened from this descriptor. A link there is followed, and
    /// the folder it leads to is [`Folder::linked`].
    pub fn sub_folder(self: &Arc<Self>, name: &OsStr) -> Result<Arc<Folder>, SaveError> {
        self.open_sub(name, true)
            .map(|found| found.expect("a followed link is opened"))
    }

    /// The folder `name` in this one, opened with `O_NOFOLLOW`; `None` when a link is there,
    /// including one swapped in after a listing. A link is never followed.
    pub fn real_sub_folder(
        self: &Arc<Self>,
        name: &OsStr,
    ) -> Result<Option<Arc<Folder>>, SaveError> {
        self.open_sub(name, false)
    }

    fn open_sub(
        self: &Arc<Self>,
        name: &OsStr,
        follow: bool,
    ) -> Result<Option<Arc<Folder>>, SaveError> {
        let path = self.path.join(name);
        let failure = |code| SaveError::NotReadable {
            path: path.clone(),
            reason: strerror(code),
        };
        let c_name = entry_name(name).map_err(|reason| SaveError::NotReadable {
            path: path.clone(),
            reason: reason.to_owned(),
        })?;
        let is_link = || {
            sys::lstat_at(self.fd.raw(), &c_name)
                .map(|info| info.st_mode & libc::S_IFMT == libc::S_IFLNK)
        };
        let link = is_link().map_err(failure)?;
        if link && !follow {
            return Ok(None);
        }
        let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC;
        let flags = if link {
            flags
        } else {
            flags | libc::O_NOFOLLOW
        };
        let fd = match Fd::open_at(self.fd.raw(), &c_name, flags, 0) {
            Ok(fd) => fd,
            // Swapped for a link since the lstat: O_NOFOLLOW refused it.
            Err(_) if !follow && is_link().unwrap_or(false) => return Ok(None),
            Err(code) => return Err(failure(code)),
        };
        let identity = NodeIdentity::of(&sys::fstat(fd.raw()).map_err(failure)?);
        Ok(Some(Arc::new(Folder {
            fd,
            identity,
            path,
            place: Some((Arc::clone(self), name.to_os_string())),
            linked: self.linked || link,
        })))
    }

    /// The file `name` here leads to, a link there followed: what an open document is matched by.
    pub fn file_identity(&self, name: &OsStr) -> Option<NodeIdentity> {
        let c_name = entry_name(name).ok()?;
        sys::stat_at(self.fd.raw(), &c_name)
            .ok()
            .map(|info| NodeIdentity::of(&info))
    }

    /// This folder as [`read_in`] and [`write_into`] take it: a descriptor of its own on the same
    /// folder, and the file's name.
    fn opened(&self, name: &OsStr) -> Result<OpenedFolder, c_int> {
        let fd = Fd::open_at(
            self.fd.raw(),
            c".",
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
            0,
        )?;
        Ok(OpenedFolder {
            identity: NodeIdentity::of(&sys::fstat(fd.raw())?),
            path: sys::descriptor_path(fd.raw()).unwrap_or_else(|_| self.path.clone()),
            fd,
            name: name.to_os_string(),
        })
    }

    /// Reads the regular file `name` here, never following a link at it
    /// ([`SaveError::ThroughLink`]), and binds the bytes to this folder and that file.
    pub fn read(&self, name: &OsStr) -> Result<(Vec<u8>, FileBinding), SaveError> {
        self.read_at_most(name, u64::MAX)
    }

    /// [`Folder::read`], refusing a file larger than `limit` bytes before reading it, or once
    /// more than `limit` bytes have come (a file that grows while it is read).
    pub fn read_at_most(
        &self,
        name: &OsStr,
        limit: u64,
    ) -> Result<(Vec<u8>, FileBinding), SaveError> {
        self.read_with(name, libc::O_NOFOLLOW, limit, &mut Seams::default())
    }

    /// [`Folder::read_at_most`] also returning the opened file's creation timestamp from the same
    /// descriptor's `fstat` (when the platform exposes `st_birthtime`).
    pub fn read_at_most_with_created(
        &self,
        name: &OsStr,
        limit: u64,
    ) -> Result<(Vec<u8>, FileBinding, Option<std::time::SystemTime>), SaveError> {
        let path = self.path.join(name);
        let failure = |code| {
            if code == libc::ELOOP {
                SaveError::ThroughLink { path: path.clone() }
            } else {
                SaveError::NotReadable {
                    path: path.clone(),
                    reason: strerror(code),
                }
            }
        };
        entry_name(name).map_err(|reason| SaveError::NotReadable {
            path: path.clone(),
            reason: reason.to_owned(),
        })?;
        let (bytes, binding, _fd, created) = read_in(
            &path,
            self.fd.raw(),
            self.identity,
            name.to_os_string(),
            libc::O_NOFOLLOW,
            limit,
            failure,
            &mut Seams::default(),
        )?;
        Ok((bytes, binding, created))
    }

    /// [`Folder::read_at_most`] for security-relevant policy files: refuses any entry not owned
    /// by this user, hard-linked (`st_nlink != 1`), writable by group or others (`mode & 0o022`),
    /// or carrying a granting ACL, checked on the opened descriptor itself.
    pub fn read_private_at_most(
        &self,
        name: &OsStr,
        limit: u64,
    ) -> Result<(Vec<u8>, FileBinding), SaveError> {
        let path = self.path.join(name);
        let failure = |code| {
            if code == libc::ELOOP {
                SaveError::ThroughLink { path: path.clone() }
            } else {
                SaveError::NotReadable {
                    path: path.clone(),
                    reason: strerror(code),
                }
            }
        };
        entry_name(name).map_err(|reason| SaveError::NotReadable {
            path: path.clone(),
            reason: reason.to_owned(),
        })?;
        let (bytes, binding, fd, _created) = read_in(
            &path,
            self.fd.raw(),
            self.identity,
            name.to_os_string(),
            libc::O_NOFOLLOW,
            limit,
            failure,
            &mut Seams::default(),
        )?;
        let info = sys::fstat(fd.raw()).map_err(failure)?;
        // SAFETY: `geteuid` takes no arguments and cannot fail.
        let euid = unsafe { libc::geteuid() };
        if info.st_uid != euid {
            return Err(SaveError::NotReadable {
                path,
                reason: "the file belongs to another account".to_owned(),
            });
        }
        if info.st_nlink != 1 {
            return Err(SaveError::NotReadable {
                path,
                reason: "the file is hard-linked".to_owned(),
            });
        }
        if info.st_mode & 0o022 != 0 {
            return Err(SaveError::NotReadable {
                path,
                reason: "another local account could write the file".to_owned(),
            });
        }
        if sys::has_allow_acl(fd.raw()).map_err(failure)? {
            return Err(SaveError::NotReadable {
                path,
                reason: "the file carries a granting ACL".to_owned(),
            });
        }
        Ok((bytes, binding))
    }

    #[cfg(test)]
    pub(crate) fn read_at_most_with(
        &self,
        name: &OsStr,
        limit: u64,
        seams: &mut Seams<'_>,
    ) -> Result<(Vec<u8>, FileBinding), SaveError> {
        self.read_with(name, libc::O_NOFOLLOW, limit, seams)
    }

    /// [`Folder::read`], a link at `name` followed: for a search, which never writes. A write
    /// through its binding meets the link and is refused.
    pub fn read_followed(&self, name: &OsStr) -> Result<(Vec<u8>, FileBinding), SaveError> {
        self.read_followed_at_most(name, u64::MAX)
    }

    /// A followed search read, capped before and during the read.
    pub fn read_followed_at_most(
        &self,
        name: &OsStr,
        limit: u64,
    ) -> Result<(Vec<u8>, FileBinding), SaveError> {
        self.read_with(name, 0, limit, &mut Seams::default())
    }

    fn read_with(
        &self,
        name: &OsStr,
        nofollow: c_int,
        limit: u64,
        seams: &mut Seams<'_>,
    ) -> Result<(Vec<u8>, FileBinding), SaveError> {
        let path = self.path.join(name);
        let failure = |code| {
            if code == libc::ELOOP {
                SaveError::ThroughLink { path: path.clone() }
            } else {
                SaveError::NotReadable {
                    path: path.clone(),
                    reason: strerror(code),
                }
            }
        };
        entry_name(name).map_err(|reason| SaveError::NotReadable {
            path: path.clone(),
            reason: reason.to_owned(),
        })?;
        read_in(
            &path,
            self.fd.raw(),
            self.identity,
            name.to_os_string(),
            nofollow,
            limit,
            failure,
            seams,
        )
        .map(|(bytes, binding, _, _)| (bytes, binding))
    }

    /// [`write_atomically`] of `name` here, through this descriptor. Refused with
    /// [`SaveError::ThroughLink`] when the folder was reached through a link, and with
    /// [`SaveError::FileChangedOnDisk`] when it is no longer where it was opened: every folder
    /// between it and the root must still be the entry, not a link, of its name in the one above.
    pub fn write(
        &self,
        name: &OsStr,
        bytes: &[u8],
        binding: &FileBinding,
    ) -> Result<Saved, SaveError> {
        self.publish(name, bytes, binding, Publish::Save)
    }

    /// [`write_atomically_checking_revision`] of `name` here, through this descriptor.
    pub fn write_checking_revision(
        &self,
        name: &OsStr,
        bytes: &[u8],
        binding: &FileBinding,
        expected: Option<FileRevision>,
    ) -> Result<Saved, SaveError> {
        self.publish_checked(name, bytes, binding, expected, Publish::Save)
    }

    /// [`Folder::write`] of a new file at `name`, which never replaces an entry: one there is
    /// refused as [`Folder::write`] refuses it against [`FileBinding::Absent`], and a volume without
    /// an exclusive rename with [`NO_EXCLUSIVE_CREATE`], since its fallback could replace an entry
    /// made after the check.
    pub fn create(&self, name: &OsStr, bytes: &[u8]) -> Result<Saved, SaveError> {
        let absent = FileBinding::Absent {
            folder: Some(self.identity),
            previous: None,
        };
        self.publish(name, bytes, &absent, Publish::Create)
    }

    /// [`Folder::create`] carrying the permissions of `source` (captured from its opened
    /// descriptor) so a copy is never more readable than the file it came from.
    pub fn create_like(
        &self,
        name: &OsStr,
        bytes: &[u8],
        source: &FileBinding,
    ) -> Result<Saved, SaveError> {
        let previous = match source {
            FileBinding::File { permissions, .. } => Some(permissions.clone()),
            FileBinding::Absent { previous, .. } => previous.clone(),
            FileBinding::Unknown => None,
        };
        let absent = FileBinding::Absent {
            folder: Some(self.identity),
            previous,
        };
        self.publish(name, bytes, &absent, Publish::Create)
    }

    fn publish(
        &self,
        name: &OsStr,
        bytes: &[u8],
        binding: &FileBinding,
        publish: Publish,
    ) -> Result<Saved, SaveError> {
        self.publish_checked(name, bytes, binding, None, publish)
    }

    fn publish_checked(
        &self,
        name: &OsStr,
        bytes: &[u8],
        binding: &FileBinding,
        expected: Option<FileRevision>,
        publish: Publish,
    ) -> Result<Saved, SaveError> {
        let path = self.path.join(name);
        entry_name(name).map_err(|reason| write_failed_because(&path, reason))?;
        if self.linked {
            return Err(SaveError::ThroughLink { path });
        }
        if !self.in_place() {
            return Err(SaveError::FileChangedOnDisk { path });
        }
        let folder = self
            .opened(name)
            .map_err(|code| write_failed(&path, code))?;
        write_into(
            &path,
            &folder,
            bytes,
            binding,
            expected,
            publish,
            &mut Seams::default(),
        )
    }

    fn in_place(&self) -> bool {
        let mut at = self;
        while let Some((parent, name)) = &at.place {
            let Ok(c_name) = sys::c_bytes(name.as_bytes()) else {
                return false;
            };
            match sys::lstat_at(parent.fd.raw(), &c_name) {
                Ok(info)
                    if info.st_mode & libc::S_IFMT == libc::S_IFDIR
                        && NodeIdentity::of(&info) == at.identity => {}
                _ => return false,
            }
            at = parent;
        }
        true
    }
}

pub(crate) fn read_bound_with(
    path: &Path,
    seams: &mut Seams<'_>,
) -> Result<(Vec<u8>, FileBinding), SaveError> {
    read_bound_limited(path, u64::MAX, seams)
}

fn read_bound_limited(
    path: &Path,
    limit: u64,
    seams: &mut Seams<'_>,
) -> Result<(Vec<u8>, FileBinding), SaveError> {
    let failure = |code| SaveError::NotReadable {
        path: path.to_path_buf(),
        reason: strerror(code),
    };
    let folder = open_folder(path, true, &mut Seams::default()).map_err(failure)?;
    read_in(
        path,
        folder.fd.raw(),
        folder.identity,
        folder.name,
        libc::O_NOFOLLOW,
        limit,
        failure,
        seams,
    )
    .map(|(bytes, binding, _, _)| (bytes, binding))
}

/// Initial buffer capacity for [`read_fd_into_vec`]: reserves one extra probe byte beyond
/// `st_size` (including at exactly 64 MiB) so an unchanged regular file completes in one `read`
/// plus one 0-byte EOF `read` without doubling capacity.
fn initial_read_capacity(st_size: libc::off_t, limit: u64) -> usize {
    const MAX_INITIAL_CAPACITY: usize = 64 << 20;
    const MIN_GROW: usize = 4096;
    let max_total = limit.saturating_add(1);
    let cap_bound = usize::try_from(max_total)
        .unwrap_or(MAX_INITIAL_CAPACITY + 1)
        .min(MAX_INITIAL_CAPACITY + 1);
    let initial = usize::try_from(st_size)
        .unwrap_or(MAX_INITIAL_CAPACITY)
        .min(MAX_INITIAL_CAPACITY);
    if initial == 0 {
        MIN_GROW.min(cap_bound)
    } else {
        initial.saturating_add(1).min(cap_bound)
    }
}

/// Reads at most `limit` bytes directly into a `Vec<u8>` from `fd` without an intermediate
/// bounce buffer, pre-sizing from `st_size` (capped by `limit` and 64 MiB).
fn read_fd_into_vec(
    fd: c_int,
    st_size: libc::off_t,
    path: &Path,
    limit: u64,
    failure: impl Fn(c_int) -> SaveError,
) -> Result<Vec<u8>, SaveError> {
    let too_large = || SaveError::NotReadable {
        path: path.to_path_buf(),
        reason: format!("it is larger than {limit} bytes"),
    };
    const MAX_READ_CHUNK: usize = 1 << 20;
    const MIN_GROW: usize = 4096;
    let max_total = limit.saturating_add(1);
    let mut bytes = Vec::with_capacity(initial_read_capacity(st_size, limit));
    loop {
        let remaining = max_total.saturating_sub(bytes.len() as u64);
        let want = usize::try_from(remaining)
            .unwrap_or(MAX_READ_CHUNK)
            .clamp(1, MAX_READ_CHUNK);
        if bytes.len() == bytes.capacity() {
            let grow = bytes.len().clamp(MIN_GROW, MAX_READ_CHUNK).min(want);
            bytes.reserve(grow);
        }
        let spare = bytes.spare_capacity_mut();
        let to_read = spare.len().min(want);
        // SAFETY: `spare` is valid writable memory owned by `bytes` for `spare.len() >= to_read`
        // bytes; `libc::read` initializes the first `count` bytes on success.
        let count = unsafe { libc::read(fd, spare.as_mut_ptr().cast(), to_read) };
        if count < 0 {
            let code = errno();
            if code == libc::EINTR {
                continue;
            }
            return Err(failure(code));
        }
        if count == 0 {
            break;
        }
        let read = count.unsigned_abs();
        // SAFETY: `libc::read` initialized `read <= to_read <= spare.len()` bytes starting at
        // `bytes.len()`.
        unsafe { bytes.set_len(bytes.len() + read) };
        if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > limit {
            return Err(too_large());
        }
    }
    Ok(bytes)
}

/// Reads the regular file `folder_name` in `folder_fd`, a link there followed only when
/// `nofollow` is 0, and binds the bytes to it; a file larger than `limit` bytes is refused. The
/// file's descriptor comes back still open.
#[allow(clippy::too_many_arguments)]
fn read_in(
    path: &Path,
    folder_fd: c_int,
    folder_identity: NodeIdentity,
    folder_name: OsString,
    nofollow: c_int,
    limit: u64,
    failure: impl Fn(c_int) -> SaveError,
    seams: &mut Seams<'_>,
) -> Result<(Vec<u8>, FileBinding, Fd, Option<std::time::SystemTime>), SaveError> {
    let too_large = || SaveError::NotReadable {
        path: path.to_path_buf(),
        reason: format!("it is larger than {limit} bytes"),
    };
    let name = sys::c_bytes(folder_name.as_bytes()).map_err(&failure)?;
    // O_NONBLOCK: a FIFO at the path must not hang the caller; it is refused below.
    let file = Fd::open_at(
        folder_fd,
        &name,
        libc::O_RDONLY | libc::O_NONBLOCK | nofollow | libc::O_CLOEXEC,
        0,
    )
    .map_err(&failure)?;
    let info = sys::fstat(file.raw()).map_err(&failure)?;
    if info.st_mode & libc::S_IFMT != libc::S_IFREG {
        return Err(SaveError::NotReadable {
            path: path.to_path_buf(),
            reason: "it is not a regular file".to_owned(),
        });
    }
    // O_NONBLOCK also applies to every later read; a regular file reads blocking, so a file the
    // system has to bring back first (an evicted iCloud file) is read whole.
    // SAFETY: `file` is the descriptor opened above, owned by it until it drops at the end of
    // this function; `F_GETFL` takes no third argument and returns the flags as an int.
    let flags = unsafe { libc::fcntl(file.raw(), libc::F_GETFL) };
    if flags < 0 {
        return Err(failure(errno()));
    }
    // SAFETY: the same open, owned descriptor; `F_SETFL` takes the new flags as a plain int.
    if unsafe { libc::fcntl(file.raw(), libc::F_SETFL, flags & !libc::O_NONBLOCK) } != 0 {
        return Err(failure(errno()));
    }

    if u64::try_from(info.st_size).unwrap_or(0) > limit {
        return Err(too_large());
    }
    seams.at(Step::Sized).map_err(&failure)?;
    let bytes = read_fd_into_vec(file.raw(), info.st_size, path, limit, &failure)?;
    seams.at(Step::Read).map_err(&failure)?;
    let created = fd_created_time(file.raw(), &info);
    Ok((
        bytes,
        FileBinding::File {
            folder: folder_identity,
            file: NodeIdentity::of(&info),
            name: folder_name,
            permissions: FilePermissions::of(&info),
            revision: FileRevision::of(&info),
        },
        file,
        created,
    ))
}

// MARK: - Save

/// ENC-SAVE-1 steps 1–6. Returns the binding of the file now on disk.
///
/// 1. The path is resolved once, to a real folder and a final name (a link at the name is
///    followed; for a kept deletion the name is taken as written). The folder is opened with
///    `O_NOFOLLOW_ANY` and must be the bound folder, and the name the bound name; everything after
///    goes through its descriptor.
/// 2. The entry at the name is opened without following and must be the bound file (`Unknown`:
///    whatever is there, checked again at the swap); a mismatch is `FileChangedOnDisk`. Read-only
///    and free-space refusals come next, before anything is created.
/// 3. The bytes go into `doc` inside a private staging directory (0700, this user's, empty when
///    opened, ACL cleared before anything is created in it), with the original's ACL set before
///    any byte (K10), and are fsynced; then the file gets the original's group, mode, extended
///    attributes, flags and creation date, and it is fsynced again.
/// 4. `renameatx_np(RENAME_SWAP)` swaps it in; the entry swapped out must be the bound file, or the
///    swap is undone and nothing the racer put there is lost. A new file goes in with
///    `RENAME_EXCL`. A volume without either (ENOTSUP), or one that ignores ownership, gets one
///    more check, then `renameat`. Nothing after it fails the save. The folder and the staging
///    directory are then fsynced; a failure there is [`Saved::unsynced`].
/// 5. Cleanup removes `doc` only when it is the entry the save expects there. Anything else stays,
///    with the staging directory, and the error names it.
pub fn write_atomically(
    path: &Path,
    bytes: &[u8],
    binding: &FileBinding,
) -> Result<Saved, SaveError> {
    write_atomically_with(path, bytes, binding, &mut Seams::default())
}

/// The bound document writer, optionally refusing an in-place change to the file it replaces.
/// A revision check adds to the identity checks rather than authorizing another file.
pub fn write_atomically_checking_revision(
    path: &Path,
    bytes: &[u8],
    binding: &FileBinding,
    revision: Option<FileRevision>,
) -> Result<Saved, SaveError> {
    let publish = Publish::Save;
    resolve_and_write(
        path,
        bytes,
        binding,
        revision,
        publish,
        &mut Seams::default(),
    )
}

/// Writes `bytes` as a new file bound by `binding` to no file, and never over another: refused
/// ([`NO_EXCLUSIVE_CREATE`]) on a volume where [`write_atomically`] would check and then rename.
pub fn create_atomically(
    path: &Path,
    bytes: &[u8],
    binding: &FileBinding,
) -> Result<Saved, SaveError> {
    if !matches!(binding, FileBinding::Absent { .. }) {
        return Err(SaveError::FileChangedOnDisk {
            path: path.to_path_buf(),
        });
    }
    let publish = Publish::Create;
    resolve_and_write(path, bytes, binding, None, publish, &mut Seams::default())
}

/// Where a backup copy goes relative to the validated source folder, or in a custom directory.
/// Every backup component refuses symlinks (`O_NOFOLLOW` / `O_NOFOLLOW_ANY`).
#[derive(Clone, Debug)]
pub enum BackupDestination {
    /// Simple backup next to the source file (`<source_folder>/<name>`).
    Sibling { name: OsString },
    /// Verbose backup under a direct child folder of the source folder (`<source_folder>/<subdir>/<name>`).
    Subdir { subdir: OsString, name: OsString },
    /// Custom backup directory (`<dir>/<name>`).
    Custom { dir: PathBuf, name: OsString },
}

impl BackupDestination {
    fn path_in(&self, source_folder: &Path) -> PathBuf {
        match self {
            Self::Sibling { name } => source_folder.join(name),
            Self::Subdir { subdir, name } => source_folder.join(subdir).join(name),
            Self::Custom { dir, name } => dir.join(name),
        }
    }
}

/// Failure from [`write_atomically_with_backup`]: distinguishes a backup error (after the save
/// itself was validated, before the source file was touched) from a save error.
#[derive(Debug)]
pub enum WriteWithBackupError {
    Save(SaveError),
    Backup(SaveError),
    /// The document save failed and restoring the replaced prior backup also failed, so the prior
    /// backup was preserved intact in its staging directory at `kept_at`.
    SaveWithKeptBackup {
        save: SaveError,
        backup_path: PathBuf,
        kept_at: PathBuf,
    },
}

/// Reads at most `limit` bytes from an already-opened regular file descriptor `file` (clearing
/// `O_NONBLOCK` first so evicted files read whole) with initial capacity capped at 64 MiB.
fn read_open_regular(
    file: &Fd,
    info: &libc::stat,
    path: &Path,
    limit: u64,
) -> Result<Vec<u8>, SaveError> {
    let failure = |code| SaveError::NotReadable {
        path: path.to_path_buf(),
        reason: strerror(code),
    };
    let too_large = || SaveError::NotReadable {
        path: path.to_path_buf(),
        reason: format!("it is larger than {limit} bytes"),
    };
    // SAFETY: `file` is an open descriptor borrowed for this call; `F_GETFL` takes no third arg.
    let flags = unsafe { libc::fcntl(file.raw(), libc::F_GETFL) };
    if flags < 0 {
        return Err(failure(errno()));
    }
    // SAFETY: same open descriptor; `F_SETFL` clears `O_NONBLOCK` for blocking regular-file reads.
    if unsafe { libc::fcntl(file.raw(), libc::F_SETFL, flags & !libc::O_NONBLOCK) } != 0 {
        return Err(failure(errno()));
    }
    if u64::try_from(info.st_size).unwrap_or(0) > limit {
        return Err(too_large());
    }
    read_fd_into_vec(file.raw(), info.st_size, path, limit, failure)
}

/// Opens or creates a child directory `name` inside `parent` with `0700`, refusing symlinks.
fn open_or_create_dir_nofollow(parent: &Fd, name: &OsStr, path: &Path) -> Result<Fd, SaveError> {
    let flags = sys::O_SEARCH | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    let c_name = sys::c_bytes(name.as_bytes()).map_err(|code| write_failed(path, code))?;
    match Fd::open_at(parent.raw(), &c_name, flags, 0) {
        Ok(fd) => Ok(fd),
        Err(libc::ENOENT) => {
            // SAFETY: `parent` is open and owned for this call; `c_name` is NUL-terminated.
            match check(unsafe { libc::mkdirat(parent.raw(), c_name.as_ptr(), 0o700) }) {
                Ok(()) | Err(libc::EEXIST) => {}
                Err(code) => return Err(write_failed(path, code)),
            }
            Fd::open_at(parent.raw(), &c_name, flags, 0).map_err(|code| {
                if matches!(code, libc::ELOOP | libc::ENOTDIR) {
                    SaveError::ThroughLink {
                        path: path.to_path_buf(),
                    }
                } else {
                    write_failed(path, code)
                }
            })
        }
        Err(libc::ELOOP | libc::ENOTDIR) => {
            if sys::lstat_at(parent.raw(), &c_name)
                .is_ok_and(|info| info.st_mode & libc::S_IFMT == libc::S_IFLNK)
            {
                Err(SaveError::ThroughLink {
                    path: path.to_path_buf(),
                })
            } else {
                Err(write_failed(path, libc::ENOTDIR))
            }
        }
        Err(code) => Err(write_failed(path, code)),
    }
}

/// Opens a backup destination folder without following symlinks at any backup component.
fn open_backup_folder(
    source_folder: &OpenedFolder,
    destination: &BackupDestination,
) -> Result<(OpenedFolder, PathBuf), SaveError> {
    let target_path = destination.path_in(&source_folder.path);
    match destination {
        BackupDestination::Sibling { name } => {
            let fd = Fd::open_at(
                source_folder.fd.raw(),
                c".",
                sys::O_SEARCH | libc::O_DIRECTORY | libc::O_CLOEXEC,
                0,
            )
            .map_err(|code| write_failed(&target_path, code))?;
            Ok((
                OpenedFolder {
                    fd,
                    identity: source_folder.identity,
                    path: source_folder.path.clone(),
                    name: name.clone(),
                },
                target_path,
            ))
        }
        BackupDestination::Subdir { subdir, name } => {
            let dir_path = source_folder.path.join(subdir);
            let fd = open_or_create_dir_nofollow(&source_folder.fd, subdir, &dir_path)?;
            let identity = NodeIdentity::of(
                &sys::fstat(fd.raw()).map_err(|code| write_failed(&dir_path, code))?,
            );
            Ok((
                OpenedFolder {
                    fd,
                    identity,
                    path: dir_path,
                    name: name.clone(),
                },
                target_path,
            ))
        }
        BackupDestination::Custom { dir, name } => {
            use std::path::Component;
            let mut parts = dir.components();
            if parts.next() != Some(Component::RootDir) {
                return Err(write_failed_because(
                    &target_path,
                    "backup directory must be an absolute path",
                ));
            }
            let mut fd = Fd::open(
                c"/",
                sys::O_SEARCH | libc::O_DIRECTORY | sys::O_NOFOLLOW_ANY | libc::O_CLOEXEC,
            )
            .map_err(|code| write_failed(&target_path, code))?;
            let mut walked = PathBuf::from("/");
            for part in parts {
                let Component::Normal(segment) = part else {
                    return Err(write_failed_because(
                        &target_path,
                        "backup directory contains an invalid path component",
                    ));
                };
                walked.push(segment);
                fd = open_or_create_dir_nofollow(&fd, segment, &walked)?;
            }
            let identity = NodeIdentity::of(
                &sys::fstat(fd.raw()).map_err(|code| write_failed(&target_path, code))?,
            );
            Ok((
                OpenedFolder {
                    fd,
                    identity,
                    path: walked,
                    name: name.clone(),
                },
                target_path,
            ))
        }
    }
}

/// A published backup that keeps its staging directory alive until the document swap finishes,
/// so an existing backup replaced by `RENAME_SWAP` or the non-swap rename fallback can be
/// restored if the document swap fails.
struct BackupCommit<'b> {
    folder: &'b OpenedFolder,
    name: CString,
    stage_name: String,
    published_identity: NodeIdentity,
    stage: Option<Stage<'b>>,
    replaced_identity: Option<NodeIdentity>,
    used_fallback_rename: bool,
    /// The backup's own `Saved::unsynced`, carried into the save's.
    unsynced: Option<String>,
}

impl BackupCommit<'_> {
    /// Attempts to restore the replaced prior backup. Returns `Some((backup_path, kept_at))` if
    /// restoration did not succeed and the prior backup was kept intact in its staging directory.
    fn restore(mut self) -> Option<(PathBuf, PathBuf)> {
        let mut stage = self.stage.take()?;
        if let Some(kept) = stage.kept {
            // `swap_staged` could not park the prior backup for the undo (finding S3).
            return Some((
                self.folder.path.join(&self.folder.name),
                self.folder.path.join(&self.stage_name).join(kept),
            ));
        }
        let replaced = self.replaced_identity?;
        let mut restored = false;
        if identity_at(self.folder.fd.raw(), &self.name) == Some(self.published_identity) {
            let swap_code = if self.used_fallback_rename {
                libc::ENOTSUP
            } else {
                sys::renameatx(
                    stage.fd.raw(),
                    c"doc",
                    self.folder.fd.raw(),
                    &self.name,
                    sys::RENAME_SWAP,
                )
            };
            match swap_code {
                0 if identity_at(self.folder.fd.raw(), &self.name) == Some(replaced) => {
                    stage.removable = Some(self.published_identity);
                    restored = true;
                }
                libc::ENOTSUP
                    if identity_at(self.folder.fd.raw(), &self.name)
                        == Some(self.published_identity) =>
                {
                    // SAFETY: `stage.fd` and `self.folder.fd` remain open for the duration of
                    // the call, and both `c"doc"` and `self.name` are NUL-terminated.
                    let rc = unsafe {
                        libc::renameat(
                            stage.fd.raw(),
                            c"doc".as_ptr(),
                            self.folder.fd.raw(),
                            self.name.as_ptr(),
                        )
                    };
                    if rc == 0 && identity_at(self.folder.fd.raw(), &self.name) == Some(replaced) {
                        stage.removable = None;
                        restored = true;
                    }
                }
                _ => {}
            }
        }
        if !restored && identity_at(stage.fd.raw(), c"doc") == Some(replaced) {
            // Never delete a parked prior backup when rollback fails or the destination changed:
            // keep the staging directory intact and report its exact recovery path to the caller.
            stage.removable = None;
            stage.kept = Some("doc");
            return Some((
                self.folder.path.join(&self.folder.name),
                self.folder.path.join(&self.stage_name).join("doc"),
            ));
        }
        None
    }
}

/// Backs up an already-validated open source file into an already-opened `backup_folder` without
/// following symlinks.
#[allow(clippy::too_many_arguments)]
fn write_backup_from_open<'b>(
    source_path: &Path,
    source_fd: &Fd,
    source_info: &libc::stat,
    backup_folder: &'b OpenedFolder,
    target_path: &Path,
    read_limit: u64,
    check_target: impl FnOnce(&Path) -> Result<(), String>,
    seams: &mut Seams<'_>,
) -> Result<BackupCommit<'b>, SaveError> {
    if let Err(reason) = check_target(target_path) {
        return Err(write_failed_because(target_path, &reason));
    }
    let c_name = sys::c_bytes(backup_folder.name.as_bytes())
        .map_err(|code| write_failed(target_path, code))?;
    let binding = match sys::lstat_at(backup_folder.fd.raw(), &c_name) {
        Err(libc::ENOENT) => FileBinding::Absent {
            folder: Some(backup_folder.identity),
            previous: None,
        },
        Err(code) => return Err(write_failed(target_path, code)),
        Ok(info) if info.st_mode & libc::S_IFMT == libc::S_IFLNK => {
            return Err(SaveError::ThroughLink {
                path: target_path.to_path_buf(),
            });
        }
        Ok(info) if info.st_mode & libc::S_IFMT != libc::S_IFREG => {
            return Err(SaveError::NotWritable {
                path: target_path.to_path_buf(),
            });
        }
        Ok(info) => FileBinding::File {
            folder: backup_folder.identity,
            file: NodeIdentity::of(&info),
            name: backup_folder.name.clone(),
            permissions: FilePermissions::of(&info),
            revision: FileRevision::of(&info),
        },
    };
    let backup_bytes = read_open_regular(source_fd, source_info, source_path, read_limit)?;
    let validated = validate_write_target(
        target_path,
        backup_folder,
        &backup_bytes,
        &binding,
        None,
        seams,
    )?;
    let staged = stage_write(
        target_path,
        backup_folder,
        &backup_bytes,
        &binding,
        Some(source_fd),
        None,
        validated,
        seams,
    )?;
    let stage_name = staged.stage_name.clone();
    let (published, stage, replaced_identity, used_fallback_rename) = swap_staged(
        target_path,
        backup_folder,
        None,
        staged,
        Publish::Backup,
        seams,
    )?;
    let published_identity = match published.binding {
        FileBinding::File { file, .. } => file,
        FileBinding::Absent { .. } | FileBinding::Unknown => {
            unreachable!("backup publication always yields a file")
        }
    };
    Ok(BackupCommit {
        folder: backup_folder,
        name: c_name,
        stage_name,
        published_identity,
        stage,
        replaced_identity,
        used_fallback_rename,
        unsynced: published.unsynced,
    })
}

/// Validates `path` against `binding`, `revision`, writability, and free space, stages `bytes`
/// first so staging failures never disturb an existing backup, publishes the optional
/// symlink-safe backup from the verified open source descriptor, and atomically swaps `bytes`
/// into place (restoring a replaced backup if the document swap fails).
#[allow(clippy::too_many_arguments)]
pub fn write_atomically_with_backup(
    path: &Path,
    bytes: &[u8],
    binding: &FileBinding,
    revision: Option<FileRevision>,
    backup: Option<&BackupDestination>,
    backup_read_limit: u64,
    check_backup_target: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<Saved, WriteWithBackupError> {
    let mut doc_seams = Seams::default();
    let mut backup_seams = Seams::default();
    write_atomically_with_backup_with(
        path,
        bytes,
        binding,
        revision,
        backup,
        backup_read_limit,
        check_backup_target,
        &mut doc_seams,
        &mut backup_seams,
    )
}

#[allow(clippy::too_many_arguments)]
fn write_atomically_with_backup_with(
    path: &Path,
    bytes: &[u8],
    binding: &FileBinding,
    revision: Option<FileRevision>,
    backup: Option<&BackupDestination>,
    backup_read_limit: u64,
    check_backup_target: impl FnOnce(&Path) -> Result<(), String>,
    doc_seams: &mut Seams<'_>,
    backup_seams: &mut Seams<'_>,
) -> Result<Saved, WriteWithBackupError> {
    let following = !matches!(binding, FileBinding::Absent { .. });
    let folder = open_folder(path, following, doc_seams).map_err(|code| {
        WriteWithBackupError::Save(if code == libc::ELOOP {
            SaveError::FileChangedOnDisk {
                path: path.to_path_buf(),
            }
        } else {
            write_failed(path, code)
        })
    })?;
    let validated = validate_write_target(path, &folder, bytes, binding, revision, doc_seams)
        .map_err(WriteWithBackupError::Save)?;
    // Stage the document completely before touching any existing backup.
    let staged = stage_write(
        path, &folder, bytes, binding, None, revision, validated, doc_seams,
    )
    .map_err(WriteWithBackupError::Save)?;
    let backup_target = if let (Some(destination), Some(_)) = (backup, &staged.original) {
        Some(open_backup_folder(&folder, destination).map_err(WriteWithBackupError::Backup)?)
    } else {
        None
    };
    let backup_commit =
        if let (Some((backup_folder, target_path)), Some((source_fd, source_info))) =
            (&backup_target, &staged.original)
        {
            Some(
                write_backup_from_open(
                    path,
                    source_fd,
                    source_info,
                    backup_folder,
                    target_path,
                    backup_read_limit,
                    check_backup_target,
                    backup_seams,
                )
                .map_err(WriteWithBackupError::Backup)?,
            )
        } else {
            None
        };
    match swap_staged(path, &folder, revision, staged, Publish::Save, doc_seams) {
        Ok((written, _stage, _replaced, _fallback)) => Ok(Saved {
            unsynced: written
                .unsynced
                .or_else(|| backup_commit.and_then(|commit| commit.unsynced.clone())),
            ..written
        }),
        Err(error) => {
            if let Some(commit) = backup_commit
                && let Some((backup_path, kept_at)) = commit.restore()
            {
                return Err(WriteWithBackupError::SaveWithKeptBackup {
                    save: error,
                    backup_path,
                    kept_at,
                });
            }
            Err(WriteWithBackupError::Save(error))
        }
    }
}

pub(crate) fn write_atomically_with(
    path: &Path,
    bytes: &[u8],
    binding: &FileBinding,
    seams: &mut Seams<'_>,
) -> Result<Saved, SaveError> {
    resolve_and_write(path, bytes, binding, None, Publish::Save, seams)
}

fn resolve_and_write(
    path: &Path,
    bytes: &[u8],
    binding: &FileBinding,
    revision: Option<FileRevision>,
    publish: Publish,
    seams: &mut Seams<'_>,
) -> Result<Saved, SaveError> {
    seams
        .at(Step::Resolving)
        .map_err(|code| write_failed(path, code))?;
    let following = !matches!(binding, FileBinding::Absent { .. });
    // ELOOP: a link appeared in the resolved path after resolution.
    let folder = open_folder(path, following, seams).map_err(|code| {
        if code == libc::ELOOP {
            SaveError::FileChangedOnDisk {
                path: path.to_path_buf(),
            }
        } else {
            write_failed(path, code)
        }
    })?;
    write_into(path, &folder, bytes, binding, revision, publish, seams)
}

struct ValidatedTarget {
    name: CString,
    original: Option<(Fd, libc::stat)>,
    expected: Option<NodeIdentity>,
}

/// Validates K1 folder/name/inode identity, expected revision, writability, and volume free space
/// before staging or writing anything.
fn validate_write_target(
    path: &Path,
    folder: &OpenedFolder,
    bytes: &[u8],
    binding: &FileBinding,
    revision: Option<FileRevision>,
    seams: &mut Seams<'_>,
) -> Result<ValidatedTarget, SaveError> {
    let changed = || SaveError::FileChangedOnDisk {
        path: path.to_path_buf(),
    };
    let modified = || SaveError::FileModifiedOnDisk {
        path: path.to_path_buf(),
    };
    let failure = |code| write_failed(path, code);
    seams.at(Step::Resolved).map_err(failure)?;
    // The folder before anything else: a hard link to the bound file in another folder has the
    // file's identity, but not the folder's (K7.1, F1).
    if *binding != FileBinding::Unknown && binding.folder() != Some(folder.identity) {
        return Err(changed());
    }
    // Then the name, byte for byte (K7.2 N1; K8 N5).
    if let FileBinding::File { name, .. } = binding
        && *name != folder.name
    {
        return Err(changed());
    }
    let name = sys::c_bytes(folder.name.as_bytes()).map_err(failure)?;

    // The entry at the name, never followed: a link here is not the one resolution followed.
    let original = match Fd::open_at(
        folder.fd.raw(),
        &name,
        libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
        0,
    ) {
        Ok(descriptor) => {
            let info = sys::fstat(descriptor.raw()).map_err(failure)?;
            Some((descriptor, info))
        }
        Err(libc::ENOENT) => None,
        // ELOOP: a link that resolution did not follow (dangling, or planted after it).
        Err(libc::ELOOP) => return Err(changed()),
        Err(code) => return Err(failure(code)),
    };

    // The file the swap must take out; `None` when no file may be at the name.
    let expected = match (binding, &original) {
        (FileBinding::Absent { .. } | FileBinding::Unknown, None) => None,
        (FileBinding::Unknown, Some((_, info))) => Some(NodeIdentity::of(info)),
        (FileBinding::File { file, .. }, Some((_, info))) if *file == NodeIdentity::of(info) => {
            Some(*file)
        }
        _ => return Err(changed()),
    };
    if let Some(revision) = revision
        && original
            .as_ref()
            .is_none_or(|(_, info)| FileRevision::of(info) != revision)
    {
        return Err(modified());
    }

    if let Some((_, info)) = &original {
        // A directory would be swapped for the file and lost; nothing else is a document either.
        // SAFETY: `name` is NUL-terminated; `faccessat` only reads it.
        let writable =
            unsafe { libc::faccessat(folder.fd.raw(), name.as_ptr(), libc::W_OK, 0) } == 0;
        if info.st_mode & libc::S_IFMT != libc::S_IFREG || !writable {
            return Err(SaveError::NotWritable {
                path: path.to_path_buf(),
            });
        }
    }
    let needed = bytes.len() as u64;
    if let FreeSpace::Reported(available) = seams
        .free_space
        .unwrap_or_else(|| volume_free_space(&folder.path))
        && available < needed
    {
        return Err(SaveError::NotEnoughRoom {
            path: path.to_path_buf(),
            needed,
            available,
        });
    }
    Ok(ValidatedTarget {
        name,
        original,
        expected,
    })
}

/// The writer from the opened folder on: `folder` is where `path`'s final name is, opened by
/// [`open_folder`] or reached by [`within::within`]'s walk, and nothing is looked up by path again.
fn write_into(
    path: &Path,
    folder: &OpenedFolder,
    bytes: &[u8],
    binding: &FileBinding,
    revision: Option<FileRevision>,
    publish: Publish,
    seams: &mut Seams<'_>,
) -> Result<Saved, SaveError> {
    let validated = validate_write_target(path, folder, bytes, binding, revision, seams)?;
    let staged = stage_write(
        path, folder, bytes, binding, None, revision, validated, seams,
    )?;
    let (written, _stage, _replaced, _fallback) =
        swap_staged(path, folder, revision, staged, publish, seams)?;
    Ok(written)
}

struct StagedWrite<'f> {
    name: CString,
    original: Option<(Fd, libc::stat)>,
    expected: Option<NodeIdentity>,
    ignores_ownership: bool,
    stage_name: String,
    stage: Stage<'f>,
    staged: Fd,
    written: NodeIdentity,
    written_info: libc::stat,
}

/// Stages `bytes`. `like`, when given, is the open file whose ACL, mode and group the written
/// file takes: a backup is staged owner-only, with its source's ACL before any byte (K10).
#[allow(clippy::too_many_arguments)]
fn stage_write<'f>(
    path: &Path,
    folder: &'f OpenedFolder,
    bytes: &[u8],
    binding: &FileBinding,
    like: Option<&Fd>,
    revision: Option<FileRevision>,
    validated: ValidatedTarget,
    seams: &mut Seams<'_>,
) -> Result<StagedWrite<'f>, SaveError> {
    let ValidatedTarget {
        name,
        original,
        expected,
    } = validated;
    let modified = || SaveError::FileModifiedOnDisk {
        path: path.to_path_buf(),
    };
    let failure = |code| write_failed(path, code);

    // A volume that ignores ownership treats every user as the owner of every file, so the staging
    // directory isolates nothing: such a volume saves as one without the swap (K7.2, N4).
    let ignores_ownership = match seams.at(Step::Volume) {
        Err(libc::ENOTSUP) => true,
        Err(code) => return Err(failure(code)),
        Ok(()) => {
            let volume = match seams.volume {
                Some(volume) => volume,
                None => sys::volume(folder.fd.raw()).map_err(failure)?,
            };
            sys::ignores_ownership(volume)
        }
    };

    let stage_name = format!(".tessera-{}", sys::random_uuid().map_err(failure)?);
    let mut stage = make_staging_directory(&folder.fd, &stage_name, path, seams)?;

    // A kept deletion comes back owner-only: the owner's bits of the mode its file last had, the
    // folder's group, no ACL (hardening K9, G1, G2).
    let previous = match binding {
        FileBinding::Absent { previous, .. } => previous.as_ref(),
        _ => None,
    };
    // A genuinely new file is created 0666 so the umask applies as a plain create would; the
    // staging directory, not the mode, keeps it private until it is in place. Any other gets its
    // bits by `fchmod` below, which the umask does not narrow.
    let mode = if original.is_some() || previous.is_some() || like.is_some() {
        0o600
    } else {
        0o666
    };
    let (staged, staged_identity) = create_staged_file(&stage.fd, mode, path)?;
    stage.removable = Some(staged_identity);
    seams.at(Step::StagedFileCreated).map_err(failure)?;
    clear_inherited_acl(staged.raw(), path, &sys::set_acl_fd)?;
    // The copied file's ACL, else the original's, goes on before any byte (hardening K10, N4): on
    // a volume that ignores ownership it is all that keeps another user out of the staged file.
    let copied = match like.or(original.as_ref().map(|(original, _)| original)) {
        Some(from) => sys::copy_acl(from.raw(), staged.raw()).map_err(failure)?,
        None => Default::default(),
    };
    write_all(staged.raw(), bytes, path)?;
    match seams.at(Step::Syncing) {
        Err(code) => return Err(failure(code)),
        // SAFETY: `staged` is the staged file's descriptor, open and owned until it drops at
        // the end of this function; `fsync` takes no pointer.
        Ok(()) => check(unsafe { libc::fsync(staged.raw()) }).map_err(failure)?,
    }
    // A volume that numbers files by their first cluster (FAT) gives the file its identity only
    // once it holds bytes, and another one once it is renamed: it is read again here and after
    // publication.
    let written = NodeIdentity::of(&sys::fstat(staged.raw()).map_err(failure)?);
    stage.removable = Some(written);
    seams.at(Step::Staged).map_err(failure)?;
    let source = if let Some(like) = like {
        let info = sys::fstat(like.raw()).map_err(failure)?;
        keep_permissions(&FilePermissions::of(&info), staged.raw(), path, seams)?;
        Some((like, info))
    } else if let Some((original, info)) = &original {
        copy_metadata(original.raw(), info, staged.raw(), path, seams)?;
        Some((original, *info))
    } else {
        if let Some(previous) = previous {
            // SAFETY: `staged` is open and owned until it drops at the end of this function;
            // `fchmod` takes no pointer.
            check(unsafe { libc::fchmod(staged.raw(), previous.mode & 0o700) }).map_err(failure)?;
        }
        None
    };
    // Detect an in-place change while staging. The swap checks the entry again after moving it.
    if let Some(revision) = revision
        && let Some((descriptor, _)) = &original
        && FileRevision::of(&sys::fstat(descriptor.raw()).map_err(failure)?) != revision
    {
        return Err(modified());
    }
    // The mode, owner and ACL the staged file took were read at different times; its source must
    // still hold them all, or the save could publish a combination the source never had.
    if let Some((from, used)) = source
        && !sys::still_holds(from.raw(), &used, &copied).map_err(failure)?
    {
        return Err(modified());
    }
    // The group, mode, extended attributes and flags went on after the bytes were synced: the
    // staged file is synced again, so a crash after publication cannot bring back its old metadata.
    match seams.at(Step::MetadataSyncing) {
        Err(code) => return Err(failure(code)),
        // SAFETY: `staged` is the staged file's descriptor, open and owned until it drops at
        // the end of this function; `fsync` takes no pointer.
        Ok(()) => check(unsafe { libc::fsync(staged.raw()) }).map_err(failure)?,
    }
    // Read before publication: nothing after the rename may fail (finding S1). A later edit to
    // the published entry must not advance the saved revision.
    let written_info = sys::fstat(staged.raw()).map_err(failure)?;
    Ok(StagedWrite {
        name,
        original,
        expected,
        ignores_ownership,
        stage_name,
        stage,
        staged,
        written,
        written_info,
    })
}

/// How a write may publish its staged file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Publish {
    /// Over the bound file, or as a new file. A volume without the swap or the exclusive rename
    /// checks the name once more, then renames over it.
    Save,
    /// As [`Publish::Save`], and a backup replaced on a volume without the swap is kept until the
    /// new one is in place.
    Backup,
    /// Only as a new file: refused on a volume without the exclusive rename, whose fallback could
    /// replace an entry made after the check.
    Create,
}

/// What a create-only write ([`Folder::create`]) says on a volume without `RENAME_EXCL`.
pub const NO_EXCLUSIVE_CREATE: &str =
    "its volume cannot create it without risking another file there (no exclusive rename)";

fn swap_staged<'f>(
    path: &Path,
    folder: &'f OpenedFolder,
    revision: Option<FileRevision>,
    staged_write: StagedWrite<'f>,
    publish: Publish,
    seams: &mut Seams<'_>,
) -> Result<(Saved, Option<Stage<'f>>, Option<NodeIdentity>, bool), SaveError> {
    let StagedWrite {
        name,
        original: _,
        expected,
        ignores_ownership,
        stage_name,
        mut stage,
        staged,
        written,
        written_info,
    } = staged_write;
    let changed = || SaveError::FileChangedOnDisk {
        path: path.to_path_buf(),
    };
    let modified = || SaveError::FileModifiedOnDisk {
        path: path.to_path_buf(),
    };
    let failure = |code| write_failed(path, code);

    let doc = c"doc";
    let prior = c"prior";
    let stage_fd = stage.fd.raw();
    // The swap step's errno: the hook's stand-in when it returns one, the system call's otherwise;
    // ENOTSUP, without the call, on a volume that ignores ownership.
    let rename = |flags: libc::c_uint, seams: &mut Seams<'_>| -> c_int {
        if let Err(code) = seams.at(Step::Swap) {
            return code;
        }
        if ignores_ownership {
            return libc::ENOTSUP;
        }
        sys::renameatx(stage_fd, doc, folder.fd.raw(), &name, flags)
    };
    let verify_target = || -> Result<(), SaveError> {
        match (sys::lstat_at(folder.fd.raw(), &name), expected) {
            (Ok(info), Some(expected)) if NodeIdentity::of(&info) == expected => {
                if revision.is_some_and(|expected| FileRevision::of(&info) != expected) {
                    return Err(modified());
                }
            }
            (Err(libc::ENOENT), None) => {}
            _ => return Err(changed()),
        }
        Ok(())
    };
    // A volume without the swap: the name is checked once more through the folder's descriptor,
    // then renamed over. The window between the two calls is the one VIEW-EXT-1's limits name.
    let checked_rename = || -> Result<(), SaveError> {
        verify_target()?;
        // SAFETY: the stage's and the folder's descriptors stay open while this closure runs,
        // both borrowed from values that outlive it; `doc` is static and `name` outlives the
        // call, both NUL-terminated, and `renameat` only reads them.
        check(unsafe { libc::renameat(stage_fd, doc.as_ptr(), folder.fd.raw(), name.as_ptr()) })
            .map_err(failure)
    };

    let mut swapped_old = None;
    let mut used_fallback_rename = false;
    if let Some(expected) = expected {
        match rename(sys::RENAME_SWAP, seams) {
            0 => {
                let replaced = sys::lstat_at(stage_fd, doc).ok();
                let problem = match replaced {
                    Some(info) if NodeIdentity::of(&info) == expected => revision
                        .filter(|revision| FileRevision::of(&info) != *revision)
                        .map(|_| modified()),
                    _ => Some(changed()),
                };
                if let Some(problem) = problem {
                    // Put back the unapproved entry. Only the save's own file coming back
                    // proves that the undo exchanged the expected entries (K7.1, F3).
                    seams.at(Step::Undoing).map_err(failure)?;
                    let undone =
                        sys::renameatx(stage_fd, doc, folder.fd.raw(), &name, sys::RENAME_SWAP)
                            == 0;
                    if undone && identity_at(stage_fd, doc) == Some(written) {
                        return Err(problem);
                    }
                    stage.kept = Some("doc");
                    return Err(SaveError::FileChangedOnDiskKeptAside {
                        path: path.to_path_buf(),
                        kept_at: folder.path.join(&stage_name).join("doc"),
                    });
                }
                stage.removable = Some(expected);
                swapped_old = Some(expected);
            }
            libc::ENOTSUP if publish == Publish::Backup => {
                verify_target()?;
                // Preserve the existing backup inside the private staging directory before
                // publishing the new backup so BackupCommit::restore can put it back if the
                // subsequent document swap fails on a non-RENAME_SWAP volume.
                // SAFETY: `folder.fd` and `stage_fd` stay open; `name`, `prior`, and `doc` are
                // NUL-terminated and outlive each `renameat` call.
                check(unsafe {
                    libc::renameat(folder.fd.raw(), name.as_ptr(), stage_fd, prior.as_ptr())
                })
                .map_err(failure)?;
                // Verify the moved entry is the exact expected backup BEFORE publishing `doc`,
                // so a concurrent replacement or an inode-changing filesystem never strands an
                // unrelated entry while reporting success.
                if identity_at(stage_fd, prior) != Some(expected) {
                    let put_back = matches!(sys::lstat_at(folder.fd.raw(), &name), Err(libc::ENOENT))
                        // SAFETY: both descriptors remain open and both names are NUL-terminated.
                        && unsafe {
                            libc::renameat(stage_fd, prior.as_ptr(), folder.fd.raw(), name.as_ptr())
                        } == 0;
                    if !put_back {
                        stage.kept = Some("prior");
                        return Err(SaveError::FileChangedOnDiskKeptAside {
                            path: path.to_path_buf(),
                            kept_at: folder.path.join(&stage_name).join("prior"),
                        });
                    }
                    return Err(changed());
                }
                let _ = seams.at(Step::Publishing);
                // SAFETY: `stage_fd` and `folder.fd` remain open; `doc` and `name` are NUL-terminated.
                if let Err(code) = check(unsafe {
                    libc::renameat(stage_fd, doc.as_ptr(), folder.fd.raw(), name.as_ptr())
                }) {
                    // SAFETY: `stage_fd` and `folder.fd` remain open; `prior` and `name` are NUL-terminated.
                    let restored = unsafe {
                        libc::renameat(stage_fd, prior.as_ptr(), folder.fd.raw(), name.as_ptr())
                    } == 0;
                    if !restored {
                        stage.kept = Some("prior");
                        return Err(SaveError::NotPutBack {
                            path: path.to_path_buf(),
                            kept_at: folder.path.join(&stage_name).join("prior"),
                            reason: format!("its replacement failed ({})", strerror(code)),
                        });
                    }
                    return Err(failure(code));
                }
                // SAFETY: `stage_fd` remains open; `prior` and `doc` are static NUL-terminated strings.
                let parked = seams.at(Step::Parking).is_ok()
                    && unsafe { libc::renameat(stage_fd, prior.as_ptr(), stage_fd, doc.as_ptr()) }
                        == 0;
                if parked && identity_at(stage_fd, doc) == Some(expected) {
                    stage.removable = Some(expected);
                    swapped_old = Some(expected);
                } else {
                    // Where the prior backup is: renamed to `doc` but not recognized there (a
                    // volume that renumbers a renamed file), or still `prior`.
                    stage.kept = Some(if parked { "doc" } else { "prior" });
                }
                used_fallback_rename = true;
            }
            libc::ENOTSUP => {
                checked_rename()?;
                used_fallback_rename = true;
            }
            code => return Err(failure(code)),
        }
    } else {
        match rename(sys::RENAME_EXCL, seams) {
            0 => {}
            libc::EEXIST => return Err(changed()),
            libc::ENOTSUP if publish == Publish::Create => {
                return Err(write_failed_because(path, NO_EXCLUSIVE_CREATE));
            }
            libc::ENOTSUP => {
                checked_rename()?;
                used_fallback_rename = true;
            }
            code => return Err(failure(code)),
        }
    }
    // The bytes are published: from here on nothing fails the save, or the stage would remove
    // the old file and `BackupCommit::restore` the backup holding its bytes (finding S1).
    // A rename is durable only once the directories it changed are synced: the folder, and the
    // staging directory it came from, each one tried. From here the file is in place and the
    // original is gone, so a failure is `Saved::unsynced`, never a failed save. A file system that
    // cannot sync a directory answers EINVAL (as PostgreSQL's `fsync_fname` takes it): there is
    // nothing more to do for that one, and the other is still synced.
    let mut unsynced = None;
    for (step, directory) in [
        (Step::FolderSyncing, folder.fd.raw()),
        (Step::StagingSyncing, stage_fd),
    ] {
        let synced = seams.at(step).and_then(|()| {
            // SAFETY: both descriptors stay open while this runs, borrowed from `folder` and
            // `stage`, which outlive it; `fsync` takes no pointer.
            check(unsafe { libc::fsync(directory) })
        });
        match synced {
            Ok(()) | Err(libc::EINVAL) => {}
            Err(code) => {
                unsynced.get_or_insert(code);
            }
        }
    }
    // A FAT volume renumbers a renamed file, so the published file is read again; the staged
    // file's stat stands in when it cannot be, and a next save then refuses as a change.
    let published = seams
        .at(Step::Written)
        .ok()
        .and_then(|()| sys::fstat(staged.raw()).ok())
        .unwrap_or(written_info);
    let binding = FileBinding::File {
        folder: folder.identity,
        file: NodeIdentity::of(&published),
        name: folder.name.clone(),
        permissions: FilePermissions::of(&published),
        revision: FileRevision::of(&written_info),
    };
    let saved = Saved {
        binding,
        unsynced: unsynced.map(strerror),
    };
    Ok((saved, Some(stage), swapped_old, used_fallback_rename))
}

/// A folder resolved once and opened: its descriptor (search only, so a folder that can be searched
/// but not listed still works), its identity and real path, and the final name in it.
#[derive(Debug)]
struct OpenedFolder {
    fd: Fd,
    identity: NodeIdentity,
    path: PathBuf,
    name: OsString,
}

// MARK: - Move to the Trash

/// The Trash folder of a file's volume, opened by descriptor with every link refused: on macOS
/// `~/.Trash` on the home folder's volume, `<mount point>/.Trashes/<uid>` on any other (created
/// 0700 if missing), always a folder this user owns on the file's own volume. `seams.trash` stands
/// in for it in tests and for [`trash_bound_into`]'s folder. There is no fallback to a path-based
/// Trash.
struct OpenedTrash {
    fd: Fd,
    path: PathBuf,
}

const NO_TRASH: &str = "the Trash of its volume could not be opened";
/// What a move to or from the Trash says on a volume without `RENAME_EXCL`.
pub const NO_EXCLUSIVE_RENAME: &str =
    "its volume cannot move it without risking another file there (no exclusive rename)";

fn open_trash(folder: &Fd, seams: &Seams<'_>) -> Result<OpenedTrash, &'static str> {
    let volume = sys::fstat(folder.raw())
        .map(|info| NodeIdentity::of(&info).dev)
        .map_err(|_| NO_TRASH)?;
    // SAFETY: `geteuid` takes no arguments, touches no memory and cannot fail.
    let uid = unsafe { libc::geteuid() };
    let owned = |fd: Fd, path: PathBuf| {
        let info = sys::fstat(fd.raw()).ok()?;
        (info.st_mode & libc::S_IFMT == libc::S_IFDIR
            && info.st_uid == uid
            && NodeIdentity::of(&info).dev == volume)
            .then_some(OpenedTrash { fd, path })
    };
    // The folder holding the Trash is resolved once and opened with every link refused; the
    // Trash itself is opened from that descriptor without following, so a link at its name, or
    // anywhere in the resolved path afterwards, is refused, never followed.
    let open = |trash: &Path| {
        let (Some(parent), Some(name)) = (trash.parent(), trash.file_name()) else {
            return None;
        };
        let parent = real(parent).ok()?;
        let parent_fd = Fd::open(
            &sys::c_path(&parent).ok()?,
            sys::O_SEARCH | sys::O_NOFOLLOW_ANY | libc::O_CLOEXEC,
        )
        .ok()?;
        let fd = Fd::open_at(
            parent_fd.raw(),
            &sys::c_bytes(name.as_bytes()).ok()?,
            sys::O_SEARCH | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            0,
        )
        .ok()?;
        owned(fd, parent.join(name))
    };
    if let Some(stand_in) = &seams.trash {
        return open(stand_in).ok_or(NO_TRASH);
    }
    system_trash(folder, uid, &open, &owned)
}

/// Linux has no Trash this writer moves into: the freedesktop one wants an info file beside each
/// entry. A caller names its own folder ([`trash_bound_into`]).
#[cfg(not(any(target_os = "macos", target_os = "ios")))]
fn system_trash(
    _folder: &Fd,
    _uid: uid_t,
    _open: &dyn Fn(&Path) -> Option<OpenedTrash>,
    _owned: &dyn Fn(Fd, PathBuf) -> Option<OpenedTrash>,
) -> Result<OpenedTrash, &'static str> {
    Err(NO_TRASH)
}

/// `~/.Trash` when it is on the file's volume, else `<mount point>/.Trashes/<uid>`; `open` and
/// `owned` are [`open_trash`]'s checks.
#[cfg(any(target_os = "macos", target_os = "ios"))]
fn system_trash(
    folder: &Fd,
    uid: uid_t,
    open: &dyn Fn(&Path) -> Option<OpenedTrash>,
    owned: &dyn Fn(Fd, PathBuf) -> Option<OpenedTrash>,
) -> Result<OpenedTrash, &'static str> {
    if let Some(home) = std::env::home_dir()
        && let Some(trash) = open(&home.join(".Trash"))
    {
        return Ok(trash);
    }
    let mount = sys::fstatfs(folder.raw()).map_err(|_| NO_TRASH)?;
    // SAFETY: `mount` is the `statfs` `fstatfs` filled, alive for this borrow, and the kernel
    // NUL-terminates `f_mntonname` within its `MAXPATHLEN` bytes.
    let mount = unsafe { CStr::from_ptr(mount.f_mntonname.as_ptr()) };
    let trashes = Path::new(std::ffi::OsStr::from_bytes(mount.to_bytes())).join(".Trashes");
    let trashes_fd = Fd::open(
        &sys::c_path(&trashes).map_err(|_| NO_TRASH)?,
        sys::O_SEARCH | sys::O_NOFOLLOW_ANY | libc::O_CLOEXEC,
    )
    .map_err(|_| NO_TRASH)?;
    let name = sys::c_bytes(uid.to_string().as_bytes()).map_err(|_| NO_TRASH)?;
    let flags = sys::O_SEARCH | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    let fd = match Fd::open_at(trashes_fd.raw(), &name, flags, 0) {
        Err(libc::ENOENT) => {
            // SAFETY: `trashes_fd` is open and owned until it drops at the end of this function,
            // and `name` is a NUL-terminated string that outlives the call.
            check(unsafe { libc::mkdirat(trashes_fd.raw(), name.as_ptr(), 0o700) })
                .map_err(|_| NO_TRASH)?;
            Fd::open_at(trashes_fd.raw(), &name, flags, 0)
        }
        other => other,
    }
    .map_err(|_| NO_TRASH)?;
    owned(fd, trashes.join(uid.to_string())).ok_or(NO_TRASH)
}

/// The name a Trash entry gets on its `attempt`th try, as Finder names it: the name itself, then
/// "a 2.txt", "a 3.txt"… A stem too long for the suffix within `NAME_MAX` (255 bytes) is cut,
/// at a character boundary when it is UTF-8. Public so a caller can tell beforehand which name
/// a move into a Trash it holds locked will take: the first one free there.
pub fn trash_name(name: &OsStr, attempt: u32) -> OsString {
    const NAME_MAX: usize = 255;
    if attempt == 1 {
        return name.to_os_string();
    }
    let path = Path::new(name);
    let stem = path.file_stem().unwrap_or(name).as_bytes();
    let suffix = format!(" {attempt}");
    let tail = path.extension().map_or(0, |extension| extension.len() + 1);
    let mut room = NAME_MAX.saturating_sub(suffix.len() + tail).min(stem.len());
    if let Ok(text) = std::str::from_utf8(stem) {
        while !text.is_char_boundary(room) {
            room -= 1;
        }
    }
    let mut unique = std::ffi::OsStr::from_bytes(&stem[..room]).to_os_string();
    unique.push(suffix);
    if let Some(extension) = path.extension() {
        unique.push(".");
        unique.push(extension);
    }
    unique
}

/// Syncs each folder a rename changed, so a power cut cannot undo it, and returns the error of the
/// first `fsync` that failed. The rename is already made, so this never fails it: the caller
/// reports the error as [`Saved::unsynced`] does. EINVAL, from a file system that cannot sync a
/// directory, is nothing to sync (as in [`write_into`]).
fn sync_folders(folders: &[c_int], seams: &mut Seams<'_>) -> Option<String> {
    sync_at(Step::FolderSyncing, folders, seams)
}

/// Syncs `folder` so an entry made in it survives a power cut: the folder just created there, or
/// one whose contents a caller is about to rely on. Returns the error of a failed `fsync`, which
/// the caller reports, as [`Saved::unsynced`] does; the entry is made all the same. EINVAL, from a
/// file system that cannot sync a directory, is nothing to sync.
pub fn sync_parent(folder: std::os::fd::BorrowedFd<'_>) -> Option<String> {
    use std::os::fd::AsRawFd as _;
    sync_at(
        Step::ParentSyncing,
        &[folder.as_raw_fd()],
        &mut Seams::default(),
    )
}

/// Each of `folders` fsynced at `step`, each one tried; the first failure, EINVAL aside.
fn sync_at(step: Step, folders: &[c_int], seams: &mut Seams<'_>) -> Option<String> {
    let mut unsynced = None;
    for &folder in folders {
        let synced = seams.at(step).and_then(|()| {
            // SAFETY: every descriptor is borrowed from a folder the caller holds open while this
            // runs; `fsync` takes no pointer.
            check(unsafe { libc::fsync(folder) })
        });
        match synced {
            Ok(()) | Err(libc::EINVAL) => {}
            Err(code) => {
                unsynced.get_or_insert(code);
            }
        }
    }
    unsynced.map(strerror)
}

/// Renames `from` in one folder to `to` in another only while `to` is free (`RENAME_EXCL`).
/// There is no plain-rename fallback: on a volume without it (ENOTSUP) a check then a rename
/// could replace an entry made at `to` in between, so the errno is the answer. `injected` stands
/// in for the exclusive rename's errno. Returns the errno.
fn rename_exclusive(
    from_directory: c_int,
    from: &CStr,
    to_directory: c_int,
    to: &CStr,
    injected: Option<c_int>,
) -> Result<(), c_int> {
    let code = injected.unwrap_or_else(|| {
        sys::renameatx(from_directory, from, to_directory, to, sys::RENAME_EXCL)
    });
    if code == 0 { Ok(()) } else { Err(code) }
}

/// Why a rename is refused when its folder's path names another folder than the one picked.
const FOLDER_REPLACED: &str = "its folder was replaced on disk after it was chosen";

/// The folder File › Rename's panel picked and the new name in it, opened by descriptor in the
/// turn the panel returns: [`rename_bound`] moves the file into this folder and no other.
#[derive(Debug)]
pub struct RenameTarget {
    folder: OpenedFolder,
    path: PathBuf,
}

impl RenameTarget {
    /// Opens the folder `to` names (its links followed now, once, and never again) and keeps
    /// `to`'s last name; a link at that name is not followed.
    pub fn open(to: &Path) -> Result<RenameTarget, SaveError> {
        let folder =
            open_folder(to, false, &mut Seams::default()).map_err(|code| write_failed(to, code))?;
        Ok(RenameTarget {
            folder,
            path: to.to_path_buf(),
        })
    }

    /// The path the panel returned, for messages and claims.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// Renames the file `path` names to `to`, only if it is the file `binding` records, and only
/// while `to` is free (File › Rename, `NppIO.cpp:2097-2133`; K1 for a move). Returns the binding
/// of the file at its new name.
///
/// Both folders are held by descriptor: `to`'s since its panel returned ([`RenameTarget::open`]),
/// so the file moves into the folder the user picked, never one put at its path since, and the
/// path naming another folder (or a link) by then refuses the move (`WriteFailed` for `to`). The
/// entry at the name, a link not followed, must be the bound file in the bound folder (a link is
/// refused: renaming it would leave its target where it is). It is renamed with `RENAME_EXCL`,
/// so a name that exists is never replaced (`NameTaken`), and the entry that arrived is checked
/// against the one checked: one another program swapped in meanwhile is renamed back and the
/// move refused (`FileChangedOnDisk`), or left at `to` and named when its old name was taken by
/// then (`NotPutBack`).
///
/// Once the file is at `to`, both folders are fsynced (one, when they are the same folder); a
/// failure there is [`Saved::unsynced`], never a failed rename.
pub fn rename_bound(
    path: &Path,
    binding: &FileBinding,
    target: &RenameTarget,
) -> Result<Saved, SaveError> {
    let changed = || SaveError::FileChangedOnDisk {
        path: path.to_path_buf(),
    };
    let failure = |code| write_failed(path, code);
    let FileBinding::File {
        folder: bound_folder,
        file: bound_file,
        permissions,
        revision,
        ..
    } = binding
    else {
        return Err(changed());
    };
    let seams = &mut Seams::default();
    let folder = open_folder(path, false, seams).map_err(failure)?;
    let name = sys::c_bytes(folder.name.as_bytes()).map_err(failure)?;
    match sys::lstat_at(folder.fd.raw(), &name) {
        Err(libc::ENOENT) => return Err(changed()),
        Err(code) => return Err(failure(code)),
        Ok(info)
            if info.st_mode & libc::S_IFMT == libc::S_IFLNK
                || folder.identity != *bound_folder
                || NodeIdentity::of(&info) != *bound_file =>
        {
            return Err(changed());
        }
        Ok(_) => {}
    }
    let to = target.path.as_path();
    // The picked folder must still be at its path: a folder or a link put there since is not
    // entered, and the move is refused before anything changes.
    match open_folder(to, false, seams) {
        Ok(found) if found.identity == target.folder.identity => {}
        Ok(_) | Err(libc::ENOENT | libc::ELOOP | libc::ENOTDIR) => {
            return Err(write_failed_because(to, FOLDER_REPLACED));
        }
        Err(code) => return Err(write_failed(to, code)),
    }
    let target = &target.folder;
    let target_name =
        sys::c_bytes(target.name.as_bytes()).map_err(|code| write_failed(to, code))?;
    match rename_exclusive(folder.fd.raw(), &name, target.fd.raw(), &target_name, None) {
        Ok(()) => {}
        Err(libc::EEXIST) => {
            return Err(SaveError::NameTaken {
                path: to.to_path_buf(),
            });
        }
        Err(libc::ENOENT) => return Err(changed()),
        Err(libc::ENOTSUP) => return Err(write_failed_because(path, NO_EXCLUSIVE_RENAME)),
        Err(code) => return Err(failure(code)),
    }
    match identity_at(target.fd.raw(), &target_name) {
        Some(moved) if moved == *bound_file => {
            let unsynced = if target.identity == folder.identity {
                sync_folders(&[target.fd.raw()], seams)
            } else {
                sync_folders(&[target.fd.raw(), folder.fd.raw()], seams)
            };
            Ok(Saved {
                binding: FileBinding::File {
                    folder: target.identity,
                    file: moved,
                    name: target.name.clone(),
                    permissions: permissions.clone(),
                    revision: *revision,
                },
                unsynced,
            })
        }
        None => Err(changed()),
        Some(_) => Err(
            match rename_exclusive(target.fd.raw(), &target_name, folder.fd.raw(), &name, None) {
                Ok(()) => changed(),
                Err(_) => SaveError::NotPutBack {
                    path: path.to_path_buf(),
                    kept_at: to.to_path_buf(),
                    reason: "it was found replaced".to_owned(),
                },
            },
        ),
    }
}

/// Moves the entry `path` names to the Trash of its volume, only if it is the file `binding`
/// records (File › Move to Recycle Bin; K1 for a removal), and returns where it is there.
///
/// Every step goes through descriptors, and no path is looked up again after the move. The entry
/// at the name, a link not followed, is checked in its opened folder: a regular file must be the
/// bound file in the bound folder; a link must lead to the bound file, and the link is what goes.
/// It is then renamed into the Trash folder ([`open_trash`]) with `RENAME_EXCL` under the first
/// free Finder-style name ([`trash_name`]), and the entry that arrived is checked by `fstatat`
/// without following against the entry checked: a file another program swapped in meanwhile is
/// renamed back to the name (`RENAME_EXCL`) and the move is refused (`FileChangedOnDisk`), or,
/// when the name was taken by then, left in the Trash and named (`NotPutBack`). A crash at any
/// point leaves the entry at its name or in the Trash. macOS only; elsewhere a caller names its
/// Trash folder ([`trash_bound_into`]).
#[cfg(any(target_os = "macos", target_os = "ios"))]
pub fn trash_bound(path: &Path, binding: &FileBinding) -> Result<Trashed, SaveError> {
    trash_bound_with(path, binding, &mut Seams::default())
}

/// [`trash_bound`] into `trash`, a folder this user owns on the file's own volume, in place of
/// the volume's Trash: a caller's tests move files there, never into the user's Trash.
pub fn trash_bound_into(
    path: &Path,
    binding: &FileBinding,
    trash: &Path,
) -> Result<Trashed, SaveError> {
    let mut seams = Seams {
        trash: Some(trash.to_path_buf()),
        ..Seams::default()
    };
    trash_bound_with(path, binding, &mut seams)
}

/// Edit › Read-Only Attribute in Windows on macOS (EDIT-RO-2): flips the owner write bit
/// (`chmod u±w`) of the file `binding` names and returns whether it is now read-only, i.e. the
/// bit is clear. The path is resolved as a save resolves it (a link at the name followed); the
/// folder, the name and the entry, opened without following, must be the bound ones, and the
/// mode is read and changed on that descriptor (`fstat`, `fchmod`), so no path is looked up after
/// the check. Refused with [`SaveError::FileChangedOnDisk`] for any other file and for a binding
/// that names none.
pub fn toggle_owner_write_bound(path: &Path, binding: &FileBinding) -> Result<bool, SaveError> {
    let changed = || SaveError::FileChangedOnDisk {
        path: path.to_path_buf(),
    };
    let failure = |code| write_failed(path, code);
    let FileBinding::File {
        folder: bound_folder,
        file: bound_file,
        name: bound_name,
        ..
    } = binding
    else {
        return Err(changed());
    };
    let folder = open_folder(path, true, &mut Seams::default()).map_err(failure)?;
    if folder.identity != *bound_folder || folder.name != *bound_name {
        return Err(changed());
    }
    let name = sys::c_bytes(folder.name.as_bytes()).map_err(failure)?;
    let file = match Fd::open_at(
        folder.fd.raw(),
        &name,
        libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
        0,
    ) {
        Ok(file) => file,
        Err(libc::ENOENT | libc::ELOOP) => return Err(changed()),
        Err(code) => return Err(failure(code)),
    };
    let info = sys::fstat(file.raw()).map_err(failure)?;
    if NodeIdentity::of(&info) != *bound_file || info.st_mode & libc::S_IFMT != libc::S_IFREG {
        return Err(changed());
    }
    let mode = info.st_mode & 0o7777;
    let read_only = mode & libc::S_IWUSR != 0;
    let mode = if read_only {
        mode & !libc::S_IWUSR
    } else {
        mode | libc::S_IWUSR
    };
    // SAFETY: `file` is the descriptor opened above, owned until it drops at the end of this
    // function; `fchmod` takes no pointer.
    check(unsafe { libc::fchmod(file.raw(), mode) }).map_err(failure)?;
    Ok(read_only)
}

/// What [`trash_bound`] moved: where it is in the Trash, the entry itself (never followed: the
/// file, or the link that went) and the folder it left, which [`restore_trashed`] checks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trashed {
    pub at: PathBuf,
    pub entry: NodeIdentity,
    pub folder: NodeIdentity,
    /// The error of the first `fsync` of the Trash or the folder the entry left that failed, as
    /// [`Saved::unsynced`]: the entry is in the Trash, but a power cut could still undo it.
    pub unsynced: Option<String>,
}

pub(crate) fn trash_bound_with(
    path: &Path,
    binding: &FileBinding,
    seams: &mut Seams<'_>,
) -> Result<Trashed, SaveError> {
    let changed = || SaveError::FileChangedOnDisk {
        path: path.to_path_buf(),
    };
    let failure = |code| write_failed(path, code);
    let FileBinding::File {
        folder: bound_folder,
        file: bound_file,
        ..
    } = binding
    else {
        return Err(changed());
    };
    let folder = open_folder(path, false, seams).map_err(failure)?;
    let name = sys::c_bytes(folder.name.as_bytes()).map_err(failure)?;
    let entry = match sys::lstat_at(folder.fd.raw(), &name) {
        Err(libc::ENOENT) => return Err(changed()),
        Err(code) => return Err(failure(code)),
        // A link's target is fixed for its inode, so the link checked here leads to the bound file
        // wherever it is moved: nothing is resolved after the move.
        Ok(info) if info.st_mode & libc::S_IFMT == libc::S_IFLNK => {
            if !sys::stat_at(folder.fd.raw(), &name)
                .is_ok_and(|target| NodeIdentity::of(&target) == *bound_file)
            {
                return Err(changed());
            }
            NodeIdentity::of(&info)
        }
        Ok(info) => {
            if folder.identity != *bound_folder || NodeIdentity::of(&info) != *bound_file {
                return Err(changed());
            }
            *bound_file
        }
    };
    let trash =
        open_trash(&folder.fd, seams).map_err(|reason| write_failed_because(path, reason))?;
    let mut attempt = 1;
    let (unique, c_unique) = loop {
        let unique = trash_name(&folder.name, attempt);
        let c_unique = sys::c_bytes(unique.as_bytes()).map_err(failure)?;
        let injected = seams.at(Step::TrashMove).err();
        match rename_exclusive(folder.fd.raw(), &name, trash.fd.raw(), &c_unique, injected) {
            Ok(()) => break (unique, c_unique),
            Err(libc::EEXIST) if attempt < 10_000 => attempt += 1,
            Err(libc::ENOENT) => return Err(changed()),
            Err(libc::ENOTSUP) => return Err(write_failed_because(path, NO_EXCLUSIVE_RENAME)),
            Err(code) => return Err(failure(code)),
        }
    };
    let at = trash.path.join(&unique);
    // A crash or another program here: the entry is in the Trash, under `unique`.
    let _ = seams.at(Step::Trashed);
    match identity_at(trash.fd.raw(), &c_unique) {
        Some(moved) if moved == entry => Ok(Trashed {
            at,
            entry,
            folder: folder.identity,
            unsynced: sync_folders(&[trash.fd.raw(), folder.fd.raw()], seams),
        }),
        None => Err(changed()),
        Some(_) => Err(
            match rename_exclusive(trash.fd.raw(), &c_unique, folder.fd.raw(), &name, None) {
                Ok(()) => changed(),
                Err(_) => SaveError::NotPutBack {
                    path: path.to_path_buf(),
                    kept_at: at,
                    reason: "it was found replaced".to_owned(),
                },
            },
        ),
    }
}

/// Puts an entry [`trash_bound`] moved back at `to`, only while it is still that entry, `to`'s
/// folder is still the folder it left, both checked by descriptor, and `to` is free
/// (`RENAME_EXCL`). An entry swapped in at its Trash name between the check and the move is
/// moved back into the Trash. Returns the errno: ESTALE when the entry or the folder is another
/// by now, EEXIST when `to` is taken, ENOTSUP on a volume without `RENAME_EXCL`. Once the entry
/// is back, both folders are fsynced; `Ok` holds the first failure there, as
/// [`Saved::unsynced`] does, and the restore still succeeds.
pub fn restore_trashed(trashed: &Trashed, to: &Path) -> Result<Option<String>, c_int> {
    let (Some(trash_folder), Some(trash_name), Some(to_folder), Some(to_name)) = (
        trashed.at.parent(),
        trashed.at.file_name(),
        to.parent(),
        to.file_name(),
    ) else {
        return Err(libc::EINVAL);
    };
    let open = |folder: &Path| {
        Fd::open(
            &sys::c_path(&real(folder)?)?,
            sys::O_SEARCH | sys::O_NOFOLLOW_ANY | libc::O_CLOEXEC,
        )
    };
    let trash_fd = open(trash_folder)?;
    let to_fd = open(to_folder)?;
    let trash_name = sys::c_bytes(trash_name.as_bytes())?;
    let to_name = sys::c_bytes(to_name.as_bytes())?;
    if NodeIdentity::of(&sys::fstat(to_fd.raw())?) != trashed.folder
        || identity_at(trash_fd.raw(), &trash_name) != Some(trashed.entry)
    {
        return Err(libc::ESTALE);
    }
    rename_exclusive(trash_fd.raw(), &trash_name, to_fd.raw(), &to_name, None)?;
    if identity_at(to_fd.raw(), &to_name) != Some(trashed.entry) {
        // Best effort: it goes back where it was taken from, never over anything.
        let _ = rename_exclusive(to_fd.raw(), &to_name, trash_fd.raw(), &trash_name, None);
        return Err(libc::ESTALE);
    }
    Ok(sync_folders(
        &[to_fd.raw(), trash_fd.raw()],
        &mut Seams::default(),
    ))
}

/// Resolves `path` once to a real folder and a final name, and opens the folder with
/// `O_NOFOLLOW_ANY`: the resolved path holds no link, so a link put anywhere in it afterwards fails
/// the open (ELOOP) instead of being followed. `following` is false for a kept deletion: the name
/// is then taken as written, so an entry planted there is a change, never a link to follow. A name
/// that resolves to nothing is taken as written too.
/// The file a save to `path` writes, as the writer resolves it: the path's real target when it
/// leads somewhere (a link followed), otherwise its real folder plus its name. Two spellings name
/// the same file exactly when they resolve alike. `None` when the folder cannot be resolved.
pub fn resolved(path: &Path) -> Option<PathBuf> {
    let (folder, name) = resolve(path, true).ok()?;
    Some(folder.join(name))
}

/// Which file a path names, for telling whether two paths are one file: the file's device and
/// inode while it exists, and the place a save to it writes ([`resolved`]), case-folded on a
/// volume that ignores case. Every save swaps a new inode in (`write_atomically`), and so do other
/// editors, so a kept id is its file by inode only while that inode exists, and by place.
#[derive(Debug, Clone)]
pub struct FileId {
    node: Option<NodeIdentity>,
    place: PathBuf,
    location: PathBuf,
    folder: bool,
}

impl FileId {
    /// `None` when even the nearest existing ancestor cannot be resolved.
    pub fn of(path: &Path) -> Option<Self> {
        let place = identity_path(path)?;
        let metadata = std::fs::metadata(&place).ok();
        Some(Self {
            node: metadata.as_ref().map(NodeIdentity::of_metadata),
            folder: metadata.is_some_and(|found| found.is_dir()),
            place: folded(place.clone()),
            location: place,
        })
    }

    /// The file a bound read of `path` read: its inode from the read itself, so a rename after
    /// the read cannot make this name another file, and the place `path` resolves to now (its
    /// spelling when it no longer resolves). Without a file read, what `path` names now.
    pub fn bound(path: &Path, binding: &FileBinding) -> Option<Self> {
        let FileBinding::File { file, .. } = binding else {
            return Self::of(path);
        };
        let place = identity_path(path).unwrap_or_else(|| path.to_path_buf());
        Some(Self {
            node: Some(*file),
            folder: false,
            place: folded(place.clone()),
            location: place,
        })
    }

    /// One file: the same inode (a hard link, another spelling), or the same place (a name
    /// whose file is gone, spelled in another case where the volume ignores case).
    pub fn is(&self, other: &Self) -> bool {
        self.node.is_some() && self.node == other.node || self.place == other.place
    }

    /// One file by identity alone: the same device and inode, both known. No name, folded name
    /// or place stands in for it. A write decides on this, never on [`FileId::is`] (ADR 0018,
    /// Claims: the one rule).
    pub fn same_file(&self, other: &Self) -> bool {
        self.node.is_some() && self.node == other.node
    }

    /// Whether `other` lies inside this folder: one of the folders it is in is this one.
    pub fn holds(&self, other: &Self) -> bool {
        let Some(node) = self.node.filter(|_| self.folder) else {
            return false;
        };
        other.location.ancestors().skip(1).any(|folder| {
            std::fs::metadata(folder).is_ok_and(|found| NodeIdentity::of_metadata(&found) == node)
        })
    }
}

/// Resolve existing ancestors, including links, even after a document's parent was deleted.
/// This is for identity and raw-write confinement, never a replacement for the save binding.
pub fn identity_path(path: &Path) -> Option<PathBuf> {
    use std::path::Component;
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().ok()?.join(path)
    };
    // Resolve components in order: lexical `..` before resolving a link could escape a root.
    let mut place = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::ParentDir => {
                place.pop();
            }
            Component::CurDir => {}
            other => {
                place.push(other.as_os_str());
                match std::fs::canonicalize(&place) {
                    Ok(real) => place = real,
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        // A dangling link is not an absent name: its destination is unknown.
                        if std::fs::symlink_metadata(&place).is_ok() {
                            return None;
                        }
                    }
                    Err(_) => return None,
                }
            }
        }
    }
    Some(place)
}

/// The path as the volume compares names: Unicode in NFC where the system ignores normalization
/// ([`sys::NAMES_IGNORE_NORMALIZATION`]), and case folded only on a volume that ignores case.
/// Probe the closest existing ancestor so deleting a parent cannot change the comparison rule.
fn folded(place: PathBuf) -> PathBuf {
    use unicode_normalization::UnicodeNormalization as _;
    let ignores_case = place
        .ancestors()
        .find_map(|folder| sys::ignores_case(&sys::c_path(folder).ok()?))
        .unwrap_or(false);
    let Some(text) = place.to_str() else {
        return place;
    };
    let normal = |text: String| match sys::NAMES_IGNORE_NORMALIZATION {
        true => text.nfc().collect(),
        false => text,
    };
    let normalized = normal(text.to_owned());
    if ignores_case {
        PathBuf::from(normal(unicase::UniCase::new(normalized).to_folded_case()))
    } else {
        PathBuf::from(normalized)
    }
}

/// The real folder and final name a save to `path` goes to; links are followed only when asked.
fn resolve(path: &Path, following: bool) -> Result<(PathBuf, OsString), c_int> {
    let target = if following { real(path).ok() } else { None };
    match target {
        Some(target) => {
            let (Some(folder), Some(name)) = (target.parent(), target.file_name()) else {
                return Err(libc::EINVAL);
            };
            Ok((folder.to_path_buf(), name.to_os_string()))
        }
        None => {
            let Some(name) = path.file_name() else {
                return Err(libc::EINVAL);
            };
            let parent = match path.parent() {
                Some(parent) if !parent.as_os_str().is_empty() => parent,
                _ => Path::new("."),
            };
            Ok((real(parent)?, name.to_os_string()))
        }
    }
}

fn open_folder(path: &Path, following: bool, seams: &mut Seams<'_>) -> Result<OpenedFolder, c_int> {
    let (folder_path, name) = resolve(path, following)?;
    seams.at(Step::FolderResolved)?;
    let fd = Fd::open(
        &sys::c_path(&folder_path)?,
        sys::O_SEARCH | sys::O_NOFOLLOW_ANY | libc::O_CLOEXEC,
    )?;
    let identity = NodeIdentity::of(&sys::fstat(fd.raw())?);
    Ok(OpenedFolder {
        fd,
        identity,
        path: folder_path,
        name,
    })
}

/// `realpath(3)`, with its errno: `std::fs::canonicalize` calls it, with a NULL buffer.
fn real(path: &Path) -> Result<PathBuf, c_int> {
    std::fs::canonicalize(path).map_err(|error| error.raw_os_error().unwrap_or(libc::EINVAL))
}

/// The identity of the entry `name` in `directory`, never followed; `None` when it cannot be read.
fn identity_at(directory: c_int, name: &CStr) -> Option<NodeIdentity> {
    sys::lstat_at(directory, name)
        .ok()
        .map(|info| NodeIdentity::of(&info))
}

// MARK: - The staging directory

/// The save's private directory. Dropped, it removes the entry cleanup may remove (the one the save
/// expects in it) and then itself, by name, only while the name is still this directory; unless
/// it keeps an entry, named by `kept`, that is not the save's own.
struct Stage<'f> {
    fd: Fd,
    folder: &'f Fd,
    name: CString,
    removable: Option<NodeIdentity>,
    kept: Option<&'static str>,
}

impl Drop for Stage<'_> {
    fn drop(&mut self) {
        if self.kept.is_some() {
            return;
        }
        if let Some(removable) = self.removable
            && identity_at(self.fd.raw(), c"doc") == Some(removable)
        {
            // SAFETY: `self.fd` is the stage's descriptor, open for `self`'s lifetime, and
            // `c"doc"` is a static NUL-terminated string.
            unsafe { libc::unlinkat(self.fd.raw(), c"doc".as_ptr(), 0) };
        }
        remove_staging_directory(&self.fd, self.folder, &self.name);
    }
}

/// Removes the staging directory by name only while the name is still this directory. A racer's
/// entry at that name is left alone.
fn remove_staging_directory(stage: &Fd, folder: &Fd, name: &CStr) {
    let own = sys::fstat(stage.raw())
        .ok()
        .map(|info| NodeIdentity::of(&info));
    if own.is_some() && identity_at(folder.raw(), name) == own {
        // SAFETY: `folder` is an open descriptor borrowed for the call, and `name` is a
        // NUL-terminated string that outlives it.
        unsafe { libc::unlinkat(folder.raw(), name.as_ptr(), libc::AT_REMOVEDIR) };
    }
}

/// Creates the save's private directory in `folder`.
///
/// `mkdirat` never follows and fails on any existing entry, a planted link included. The directory
/// is opened `O_NOFOLLOW`, must be a directory this user owns and must be empty (not another
/// directory swapped in between the two calls, whose contents the save would otherwise clean up;
/// K7.1, F2), and loses any ACL it inherited before anything is created inside it (K2). From then
/// on nobody else can look a name up in it (hardening K7, findings 2 and 3).
fn make_staging_directory<'f>(
    folder: &'f Fd,
    name: &str,
    document: &Path,
    seams: &mut Seams<'_>,
) -> Result<Stage<'f>, SaveError> {
    let path = document.parent().unwrap_or(Path::new("")).join(name);
    let c_name = sys::c_bytes(name.as_bytes()).map_err(|code| write_failed(&path, code))?;
    // SAFETY: `folder` is an open descriptor borrowed for the call, and `c_name` is a
    // NUL-terminated string owned by this function.
    if let Err(code) = check(unsafe { libc::mkdirat(folder.raw(), c_name.as_ptr(), 0o700) }) {
        if code == libc::EEXIST {
            return Err(write_failed_because(&path, "the name is already taken"));
        }
        return Err(SaveError::DirectoryNotWritable {
            path: document.to_path_buf(),
        });
    }
    seams
        .at(Step::StagingCreated)
        .map_err(|code| write_failed(&path, code))?;
    let replaced = || write_failed_because(&path, "the staging directory was replaced");
    let fd = Fd::open_at(
        folder.raw(),
        &c_name,
        libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        0,
    )
    .map_err(|_| replaced())?;
    let info = sys::fstat(fd.raw()).map_err(|_| replaced())?;
    // SAFETY: `geteuid` takes no arguments, touches no memory and cannot fail.
    let owner = seams
        .staging_owner
        .unwrap_or_else(|| unsafe { libc::geteuid() });
    if info.st_mode & libc::S_IFMT != libc::S_IFDIR
        || info.st_uid != owner
        || !sys::is_empty_directory(fd.raw())
    {
        return Err(replaced());
    }
    let stage = Stage {
        fd,
        folder,
        name: c_name,
        removable: None,
        kept: None,
    };
    clear_inherited_acl(stage.fd.raw(), &path, &sys::set_acl_fd)?;
    // `mkdirat` masks the mode with the umask; the directory must be owner-only. A folder that
    // hands its group down (setgid, Linux) hands the bit to the directory too, and it stays, so a
    // new file takes that group as a plain create would. The mode is set only when it is not
    // already right: `fchmod` drops the bit for a user outside the folder's group.
    let private = 0o700 | (info.st_mode & libc::S_ISGID);
    if info.st_mode & 0o7777 != private {
        // SAFETY: `stage.fd` is the stage folder's descriptor, owned by `stage`, which this
        // function holds; `fchmod` takes no pointer.
        check(unsafe { libc::fchmod(stage.fd.raw(), private) })
            .map_err(|code| write_failed(&path, code))?;
    }
    Ok(stage)
}

/// Creates `doc` in the staging directory with `O_CREAT | O_EXCL | O_NOFOLLOW` and returns its
/// descriptor and identity, taken before anything else can happen to it: from then on cleanup knows
/// which entry is the save's own.
fn create_staged_file(
    stage: &Fd,
    mode: mode_t,
    path: &Path,
) -> Result<(Fd, NodeIdentity), SaveError> {
    let failure = |code| write_failed(path, code);
    let staged = Fd::open_at(
        stage.raw(),
        c"doc",
        libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_WRONLY | libc::O_CLOEXEC,
        mode,
    )
    .map_err(failure)?;
    match sys::fstat(staged.raw()) {
        Ok(info) => Ok((staged, NodeIdentity::of(&info))),
        Err(code) => {
            drop(staged);
            // SAFETY: `stage` is an open descriptor borrowed for the call, and `c"doc"` is a
            // static NUL-terminated string.
            unsafe { libc::unlinkat(stage.raw(), c"doc".as_ptr(), 0) };
            Err(failure(code))
        }
    }
}

/// A directory's inheritable ACL entries are copied onto every new item, and they grant access
/// beside the mode: an empty ACL removes them (hardening K2). A volume without ACLs (FAT, ExFAT)
/// answers ENOTSUP: nothing was inherited, so the save goes on. On iOS only, a denied clear
/// can also proceed if the same staging descriptor proves no ACL exists.
fn clear_inherited_acl(
    descriptor: c_int,
    path: &Path,
    set_acl: &dyn Fn(c_int, sys::Acl) -> c_int,
) -> Result<(), SaveError> {
    #[cfg(not(target_os = "ios"))]
    use sys::clear_acl;
    #[cfg(target_os = "ios")]
    use sys::clear_ios_staging_acl as clear_acl;
    clear_acl(descriptor, set_acl).map_err(|code| write_failed(path, code))
}

/// Writes every byte to `descriptor`, retrying interrupted writes. A zero result is a failure.
fn write_all(descriptor: c_int, bytes: &[u8], path: &Path) -> Result<(), SaveError> {
    let mut offset = 0;
    while offset < bytes.len() {
        let rest = &bytes[offset..];
        // SAFETY: `rest` is readable for its whole length, which is what `write` is told.
        let written = unsafe { libc::write(descriptor, rest.as_ptr().cast(), rest.len()) };
        if written < 0 {
            let code = errno();
            if code == libc::EINTR {
                continue;
            }
            return Err(write_failed(path, code));
        }
        if written == 0 {
            return Err(write_failed_because(path, "the write returned 0"));
        }
        offset += written.unsigned_abs();
    }
    Ok(())
}

/// The original's extended attributes, group, permission bits, hidden and no-dump flags, and
/// creation date, onto the staged file, as far as the system keeps each (`sys`). Not the
/// original's modification time. A volume without extended attributes has none to keep, and the
/// creation date is kept where the volume takes one.
fn copy_metadata(
    original: c_int,
    info: &libc::stat,
    staged: c_int,
    path: &Path,
    seams: &mut Seams<'_>,
) -> Result<(), SaveError> {
    let failure = |code| write_failed(path, code);
    sys::copy_xattrs(original, staged).map_err(failure)?;
    keep_permissions(&FilePermissions::of(info), staged, path, seams)?;
    sys::copy_file_flags(info, staged).map_err(failure)?;
    sys::copy_creation_date(info, staged);
    Ok(())
}

/// The group and permission bits of the file the save replaces onto the staged file, by `fchmod`
/// so the umask does not narrow them.
///
/// The group is kept where the user belongs to it. Where it cannot be (EPERM: the user is not in
/// it; ENOTSUP: the volume has no owners) the staged file keeps the folder's group, which must not
/// gain the original group's access (K7.1, F5); nor may the original group's members read it
/// through "other": only the owner's bits stay (K7.2, N2).
fn keep_permissions(
    permissions: &FilePermissions,
    staged: c_int,
    path: &Path,
    seams: &mut Seams<'_>,
) -> Result<(), SaveError> {
    let failure = |code| write_failed(path, code);
    let staged_info = sys::fstat(staged).map_err(failure)?;
    let mut mode = permissions.mode;
    if staged_info.st_gid != permissions.gid {
        let result = match seams.at(Step::Group) {
            Err(code) => Err(code),
            // SAFETY: `staged` is a descriptor the caller holds open for this call; `fchown` takes
            // no pointer, and `uid_t::MAX` (-1) leaves the owner alone.
            Ok(()) => check(unsafe { libc::fchown(staged, uid_t::MAX, permissions.gid) }),
        };
        if let Err(code) = result {
            if code != libc::EPERM && code != libc::ENOTSUP {
                return Err(failure(code));
            }
            mode &= 0o700;
        }
    }
    // SAFETY: `staged` is a descriptor the caller holds open for this call; `fchmod` takes no
    // pointer.
    check(unsafe { libc::fchmod(staged, mode) }).map_err(failure)
}

/// Moves the folder `name` of `folder` into the Trash (Plugins Admin's Remove, red team P2).
/// `folder` is a descriptor the caller opened with no link anywhere in its path
/// (`O_NOFOLLOW_ANY`) and may have written through first; `shown` is its path, for messages.
/// `trash` is opened with no link anywhere in its path, `name` must be an entry of `folder`'s
/// own listing and a real folder, and the move is one `renameatx_np(RENAME_EXCL)` from that
/// descriptor, so nothing already in the Trash is replaced: a taken name gets " 2", " 3" and so
/// on, as Finder does. Returns where it went.
pub fn trash_entry(
    folder: std::os::fd::BorrowedFd<'_>,
    shown: &Path,
    name: &str,
    trash: &Path,
) -> std::io::Result<PathBuf> {
    use std::os::fd::AsRawFd as _;
    let error = std::io::Error::from_raw_os_error;
    let open = |path: &Path, flags: c_int| -> std::io::Result<Fd> {
        Fd::open(
            &sys::c_path(path).map_err(error)?,
            flags | libc::O_DIRECTORY | sys::O_NOFOLLOW_ANY | libc::O_CLOEXEC,
        )
        .map_err(error)
    };
    let from = folder.as_raw_fd();
    let listed = sys::names(from).map_err(error)?;
    if !listed
        .iter()
        .any(|entry| entry.as_slice() == name.as_bytes())
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("{name:?} is not in {}", shown.display()),
        ));
    }
    let name_c = sys::c_bytes(name.as_bytes()).map_err(error)?;
    let info = sys::lstat_at(from, &name_c).map_err(error)?;
    if info.st_mode & libc::S_IFMT != libc::S_IFDIR {
        return Err(std::io::Error::other(format!(
            "{} is not a folder",
            shown.join(name).display()
        )));
    }
    // The Trash folder refuses a reading open without Full Disk Access; a search open is enough.
    let into = open(trash, sys::O_SEARCH)?;
    for n in 1..=10_000 {
        let target = trash_folder_name(name, n);
        let target_c = sys::c_bytes(target.as_bytes()).map_err(error)?;
        match sys::renameatx(from, &name_c, into.raw(), &target_c, sys::RENAME_EXCL) {
            0 => return Ok(trash.join(target)),
            libc::EEXIST => continue,
            code => return Err(error(code)),
        }
    }
    Err(error(libc::EEXIST))
}

fn trash_folder_name(name: &str, attempt: u32) -> String {
    const NAME_MAX: usize = 255;
    if attempt == 1 && name.len() <= NAME_MAX {
        return name.to_owned();
    }
    let suffix = if attempt == 1 {
        String::new()
    } else {
        format!(" {attempt}")
    };
    let mut room = NAME_MAX.saturating_sub(suffix.len()).min(name.len());
    while !name.is_char_boundary(room) {
        room -= 1;
    }
    format!("{}{suffix}", &name[..room])
}

#[cfg(test)]
mod regression_tests {
    use super::*;

    #[test]
    fn write_atomically_with_backup_refuses_symlinks_and_preserves_backup_on_refusal() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = std::fs::canonicalize(dir.path()).expect("real");
        let outside_dir = tempfile::tempdir().expect("outside");
        let outside = std::fs::canonicalize(outside_dir.path()).expect("real outside");
        let secret = outside.join("secret.txt");
        std::fs::write(&secret, b"SECRET").expect("secret");

        let file = root.join("doc.txt");
        std::fs::write(&file, b"v1").expect("seed");
        let (_, binding) = read_bound(&file).expect("read");

        // 1. Symlink at sibling .bak target is refused without touching secret or doc.txt.
        std::os::unix::fs::symlink(&secret, root.join("doc.txt.bak")).expect("bak link");
        let err = write_atomically_with_backup(
            &file,
            b"v2",
            &binding,
            None,
            Some(&BackupDestination::Sibling {
                name: OsString::from("doc.txt.bak"),
            }),
            1 << 20,
            |_| Ok(()),
        )
        .expect_err("symlink .bak must be refused");
        assert!(matches!(
            err,
            WriteWithBackupError::Backup(SaveError::ThroughLink { .. })
        ));
        assert_eq!(std::fs::read(&secret).expect("secret"), b"SECRET");
        assert_eq!(std::fs::read(&file).expect("file"), b"v1");

        // 2. Symlink at nppBackup subdir is refused without writing into outside dir.
        std::os::unix::fs::symlink(&outside, root.join("nppBackup")).expect("nppBackup link");
        let err = write_atomically_with_backup(
            &file,
            b"v2",
            &binding,
            None,
            Some(&BackupDestination::Subdir {
                subdir: OsString::from("nppBackup"),
                name: OsString::from("doc.txt.2026-11-24_000000.bak"),
            }),
            1 << 20,
            |_| Ok(()),
        )
        .expect_err("symlink nppBackup must be refused");
        assert!(matches!(
            err,
            WriteWithBackupError::Backup(SaveError::ThroughLink { .. })
        ));
        assert_eq!(
            std::fs::read_dir(&outside).expect("dir").count(),
            1,
            "outside dir must not receive a backup"
        );
        assert_eq!(std::fs::read(&file).expect("file"), b"v1");

        // 3. Valid backup succeeds, then K1 refusal on replaced source preserves previous .bak.
        std::fs::remove_file(root.join("doc.txt.bak")).expect("rm link");
        let binding2 = write_atomically_with_backup(
            &file,
            b"v2",
            &binding,
            None,
            Some(&BackupDestination::Sibling {
                name: OsString::from("doc.txt.bak"),
            }),
            1 << 20,
            |_| Ok(()),
        )
        .expect("valid write with backup")
        .binding;
        assert_eq!(std::fs::read(&file).expect("file"), b"v2");
        assert_eq!(std::fs::read(root.join("doc.txt.bak")).expect("bak"), b"v1");

        // Replace file externally so binding2 is stale: save fails BEFORE backup runs.
        let tmp = root.join("incoming");
        std::fs::write(&tmp, b"external").expect("tmp");
        std::fs::rename(&tmp, &file).expect("swap");
        let err = write_atomically_with_backup(
            &file,
            b"v3",
            &binding2,
            None,
            Some(&BackupDestination::Sibling {
                name: OsString::from("doc.txt.bak"),
            }),
            1 << 20,
            |_| Ok(()),
        )
        .expect_err("K1 must refuse");
        assert!(matches!(
            err,
            WriteWithBackupError::Save(SaveError::FileChangedOnDisk { .. })
        ));
        assert_eq!(
            std::fs::read(root.join("doc.txt.bak")).expect("bak preserved"),
            b"v1",
            "refused save must not clobber existing backup"
        );
    }

    #[test]
    fn write_atomically_with_backup_enforces_backup_read_limit() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = std::fs::canonicalize(dir.path()).expect("real");
        let file = root.join("doc.txt");
        std::fs::write(&file, b"0123456789").expect("seed");
        let (_, binding) = read_bound(&file).expect("read");
        let err = write_atomically_with_backup(
            &file,
            b"new",
            &binding,
            None,
            Some(&BackupDestination::Sibling {
                name: OsString::from("doc.txt.bak"),
            }),
            4,
            |_| Ok(()),
        )
        .expect_err("backup read cap must refuse oversize source");
        assert!(matches!(
            err,
            WriteWithBackupError::Backup(SaveError::NotReadable { .. })
        ));
        assert_eq!(std::fs::read(&file).expect("file untouched"), b"0123456789");
    }

    #[test]
    fn write_atomically_with_backup_preserves_previous_backup_when_doc_staging_fails() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = tempfile::tempdir().expect("tempdir");
        let root = std::fs::canonicalize(dir.path()).expect("real");
        let doc_dir = root.join("docdir");
        let bak_dir = root.join("bakdir");
        std::fs::create_dir(&doc_dir).expect("doc_dir");
        std::fs::create_dir(&bak_dir).expect("bak_dir");
        let file = doc_dir.join("doc.txt");
        let bak = bak_dir.join("doc.txt.bak");
        std::fs::write(&file, b"current").expect("seed doc");
        std::fs::write(&bak, b"precious-old-backup").expect("seed bak");
        let (_, binding) = read_bound(&file).expect("read");

        // Make the document directory read-only so staging a new file there fails, while the
        // file itself and the custom backup directory remain writable.
        std::fs::set_permissions(&doc_dir, std::fs::Permissions::from_mode(0o555))
            .expect("chmod 555");
        let result = write_atomically_with_backup(
            &file,
            b"new-bytes",
            &binding,
            None,
            Some(&BackupDestination::Custom {
                dir: bak_dir.clone(),
                name: OsString::from("doc.txt.bak"),
            }),
            1 << 20,
            |_| Ok(()),
        );
        // Restore write permission before assertions so TempDir cleanup succeeds even on panic.
        std::fs::set_permissions(&doc_dir, std::fs::Permissions::from_mode(0o755))
            .expect("chmod 755");
        assert!(
            matches!(result, Err(WriteWithBackupError::Save(_))),
            "unwritable doc_dir must fail Save during staging: {result:?}"
        );
        assert_eq!(
            std::fs::read(&bak).expect("bak preserved"),
            b"precious-old-backup",
            "failed document staging must never destroy the previous backup"
        );
        assert_eq!(std::fs::read(&file).expect("doc preserved"), b"current");
    }

    /// On a volume without the exclusive rename a create-only write is refused, so a file another
    /// program puts at the name in between stays. `write_atomically` would check and rename there.
    #[test]
    fn a_create_only_write_never_falls_back_to_a_plain_rename() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = std::fs::canonicalize(dir.path())
            .expect("real")
            .join("new.txt");
        let absent = FileBinding::destination(&file).expect("free");
        let write = |publish| {
            let mut hook = |step: Step| match step {
                Step::Swap => Err(libc::ENOTSUP),
                _ => Ok(()),
            };
            let mut seams = Seams {
                step: Some(&mut hook),
                ..Seams::default()
            };
            resolve_and_write(&file, b"mine", &absent, None, publish, &mut seams)
        };
        let refused = write(Publish::Create).expect_err("refused").to_string();
        assert!(refused.contains(NO_EXCLUSIVE_CREATE), "{refused}");
        assert!(!file.exists());
        write(Publish::Save).expect("control: the plain rename");

        std::fs::write(&file, b"theirs").expect("another program");
        create_atomically(&file, b"mine", &absent).expect_err("a file is there");
        assert_eq!(std::fs::read(&file).expect("kept"), b"theirs");
    }

    #[test]
    fn write_atomically_with_backup_restores_previous_backup_without_rename_swap() {
        use std::os::unix::fs::MetadataExt as _;

        let dir = tempfile::tempdir().expect("tempdir");
        let root = std::fs::canonicalize(dir.path()).expect("real");
        let file = root.join("doc.txt");
        let bak = root.join("doc.txt.bak");
        std::fs::write(&file, b"current-doc").expect("seed doc");
        std::fs::write(&bak, b"precious-prior-backup").expect("seed bak");
        let prior_ino = std::fs::metadata(&bak).expect("bak meta").ino();
        let (_, binding) = read_bound(&file).expect("read");

        let mut backup_hook = |step: Step| -> Result<(), c_int> {
            if step == Step::Swap {
                Err(libc::ENOTSUP)
            } else {
                Ok(())
            }
        };
        let mut doc_hook = |step: Step| -> Result<(), c_int> {
            if step == Step::Swap {
                Err(libc::EIO)
            } else {
                Ok(())
            }
        };
        let mut backup_seams = Seams {
            step: Some(&mut backup_hook),
            ..Seams::default()
        };
        let mut doc_seams = Seams {
            step: Some(&mut doc_hook),
            ..Seams::default()
        };

        let result = write_atomically_with_backup_with(
            &file,
            b"new-doc-bytes",
            &binding,
            None,
            Some(&BackupDestination::Sibling {
                name: OsString::from("doc.txt.bak"),
            }),
            1 << 20,
            |_| Ok(()),
            &mut doc_seams,
            &mut backup_seams,
        );
        assert!(
            matches!(
                result,
                Err(WriteWithBackupError::Save(SaveError::WriteFailed { .. }))
            ),
            "document swap EIO must fail Save: {result:?}"
        );
        assert_eq!(std::fs::read(&file).expect("doc untouched"), b"current-doc");
        assert_eq!(
            std::fs::read(&bak).expect("prior backup restored"),
            b"precious-prior-backup",
            "non-RENAME_SWAP backup fallback must restore prior backup on document swap failure"
        );
        assert_eq!(
            std::fs::metadata(&bak).expect("bak meta after").ino(),
            prior_ino,
            "restored backup must preserve the original prior backup inode"
        );
        let leftovers: Vec<_> = std::fs::read_dir(&root)
            .expect("list root")
            .filter_map(|e| e.ok())
            .map(|e| e.file_name())
            .collect();
        assert_eq!(
            leftovers.len(),
            2,
            "no staging directory may remain after rollback: {leftovers:?}"
        );
    }

    /// The document is published but its folder's sync fails: the save succeeds, unsynced, and the
    /// new backup stays, since it holds the contents the document had. Putting the prior backup
    /// back would leave no copy of them.
    #[test]
    fn write_atomically_with_backup_keeps_the_new_backup_when_the_save_is_unsynced() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = std::fs::canonicalize(dir.path()).expect("real");
        let file = root.join("doc.txt");
        let bak = root.join("doc.txt.bak");
        std::fs::write(&file, b"current-doc").expect("seed doc");
        std::fs::write(&bak, b"prior-backup").expect("seed bak");
        let (_, binding) = read_bound(&file).expect("read");

        let mut doc_hook = |step: Step| -> Result<(), c_int> {
            if step == Step::FolderSyncing {
                Err(libc::EIO)
            } else {
                Ok(())
            }
        };
        let mut doc_seams = Seams {
            step: Some(&mut doc_hook),
            ..Seams::default()
        };

        let result = write_atomically_with_backup_with(
            &file,
            b"new-doc-bytes",
            &binding,
            None,
            Some(&BackupDestination::Sibling {
                name: OsString::from("doc.txt.bak"),
            }),
            1 << 20,
            |_| Ok(()),
            &mut doc_seams,
            &mut Seams::default(),
        );
        assert!(
            matches!(&result, Ok(saved) if saved.unsynced == Some(strerror(libc::EIO))),
            "a folder sync failure after publication saves, unsynced: {result:?}"
        );
        assert_eq!(std::fs::read(&file).expect("doc"), b"new-doc-bytes");
        assert_eq!(std::fs::read(&bak).expect("bak"), b"current-doc");
        let mut leftovers: Vec<_> = std::fs::read_dir(&root)
            .expect("list root")
            .filter_map(|e| e.ok())
            .map(|e| e.file_name())
            .collect();
        leftovers.sort();
        assert_eq!(leftovers, ["doc.txt", "doc.txt.bak"]);
    }

    #[test]
    fn folder_write_checking_revision_checks_revision_and_refuses_symlinks() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = std::fs::canonicalize(dir.path()).expect("real");
        let sub = root.join("sub");
        std::fs::create_dir(&sub).expect("mkdir sub");
        let file = sub.join("note.md");
        std::fs::write(&file, b"v1").expect("seed note");

        let root_folder = Folder::open(&root).expect("open root");
        let folder = root_folder
            .real_sub_folder(OsStr::new("sub"))
            .expect("open sub")
            .expect("sub is not a symlink");
        let (bytes, binding1) = folder
            .read_at_most(OsStr::new("note.md"), 1024)
            .expect("read");
        assert_eq!(bytes, b"v1");

        let saved = folder
            .write_checking_revision(
                OsStr::new("note.md"),
                b"v2-longer",
                &binding1,
                binding1.revision(),
            )
            .expect("matching revision succeeds");
        assert_eq!(std::fs::read(&file).expect("read v2"), b"v2-longer");

        // Stale binding after atomic swap must fail with FileChangedOnDisk.
        let err = folder
            .write_checking_revision(
                OsStr::new("note.md"),
                b"stale",
                &binding1,
                binding1.revision(),
            )
            .expect_err("stale binding must fail");
        assert!(
            matches!(err, SaveError::FileChangedOnDisk { .. }),
            "{err:?}"
        );
        assert_eq!(std::fs::read(&file).expect("unchanged"), b"v2-longer");

        // In-place overwrite keeping the same inode must fail with FileModifiedOnDisk.
        std::fs::write(&file, b"external-in-place").expect("in-place write");
        let err = folder
            .write_checking_revision(
                OsStr::new("note.md"),
                b"overwrite-in-place",
                &saved.binding,
                saved.binding.revision(),
            )
            .expect_err("stale revision on same inode must fail");
        assert!(
            matches!(err, SaveError::FileModifiedOnDisk { .. }),
            "{err:?}"
        );
        assert_eq!(
            std::fs::read(&file).expect("in-place preserved"),
            b"external-in-place"
        );

        // Replace target file with a symlink to an outside file: refused without writing outside.
        let outside_dir = tempfile::tempdir().expect("outside");
        let outside = outside_dir.path().join("outside.md");
        std::fs::write(&outside, b"OUTSIDE").expect("seed outside");
        std::fs::remove_file(&file).expect("rm note");
        std::os::unix::fs::symlink(&outside, &file).expect("symlink note");
        let err = folder
            .write_checking_revision(
                OsStr::new("note.md"),
                b"overwrite",
                &saved.binding,
                saved.binding.revision(),
            )
            .expect_err("symlink at entry must be refused");
        assert!(
            matches!(
                err,
                SaveError::FileChangedOnDisk { .. } | SaveError::ThroughLink { .. }
            ),
            "{err:?}"
        );
        assert_eq!(std::fs::read(&outside).expect("outside intact"), b"OUTSIDE");
    }
}
