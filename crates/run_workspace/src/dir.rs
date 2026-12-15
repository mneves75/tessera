//! Folders held by descriptor. A walk lists, opens and reads every entry from the descriptor of
//! the folder it was listed in, never by path again, so a folder or file swapped for a link after
//! the listing is never followed. `safe_save::Folder` does the same but hands out bytes only; a
//! snapshot also clones files and hashes large ones as a stream, which take the file itself.

use std::ffi::{CStr, CString, OsStr, OsString};
use std::fs::{File, Metadata};
use std::io;
use std::mem::MaybeUninit;
use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd, OwnedFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use crate::exclude::NodeId;

/// A folder opened once; see the module docs.
#[derive(Debug)]
pub(crate) struct Dir {
    fd: OwnedFd,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    File,
    Folder,
    /// A link, a device, a socket or a pipe: never opened.
    Other,
}

/// One entry, as the entry itself says (a link's own type, never its target's).
#[derive(Debug)]
pub(crate) struct Entry {
    pub(crate) name: OsString,
    pub(crate) kind: Kind,
    pub(crate) node: NodeId,
    /// `st_nlink`: more than one means another name, anywhere on the volume, holds the same bytes.
    pub(crate) links: u64,
}

fn c_name(name: &OsStr) -> io::Result<CString> {
    CString::new(name.as_bytes()).map_err(|_| io::Error::from_raw_os_error(libc::EINVAL))
}

fn open_at(folder: libc::c_int, name: &CStr, flags: libc::c_int) -> io::Result<OwnedFd> {
    // SAFETY: `name` is NUL-terminated and lives across the call; `openat` only reads it.
    let fd = unsafe { libc::openat(folder, name.as_ptr(), flags | libc::O_CLOEXEC) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `openat` just returned this descriptor, and nothing else owns it.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

fn clear_errno() {
    // SAFETY: the errno location is this thread's and always valid to write.
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    unsafe {
        *libc::__error() = 0;
    }
    // SAFETY: as above.
    #[cfg(target_os = "linux")]
    unsafe {
        *libc::__errno_location() = 0;
    }
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
unsafe extern "C" {
    fn acl_init(count: libc::c_int) -> *mut libc::c_void;
    fn acl_set_fd(descriptor: libc::c_int, acl: *mut libc::c_void) -> libc::c_int;
    fn acl_get_fd_np(descriptor: libc::c_int, kind: libc::c_int) -> *mut libc::c_void;
    fn acl_get_entry(
        acl: *mut libc::c_void,
        entry_id: libc::c_int,
        entry_p: *mut *mut libc::c_void,
    ) -> libc::c_int;
    fn acl_get_tag_type(entry: *mut libc::c_void, tag_type_p: *mut u32) -> libc::c_int;
    fn acl_free(object: *mut libc::c_void) -> libc::c_int;
}

/// Whether `descriptor` carries any granting extended ACL entry (ignoring pure DENY entries such
/// as macOS's default `everyone deny delete` on `$HOME`).
#[cfg(any(target_os = "macos", target_os = "ios"))]
pub(crate) fn has_allow_acl_fd(descriptor: libc::c_int) -> io::Result<bool> {
    const ACL_TYPE_EXTENDED: libc::c_int = 0x0000_0100;
    const ACL_FIRST_ENTRY: libc::c_int = 0;
    const ACL_NEXT_ENTRY: libc::c_int = -1;
    const ACL_EXTENDED_DENY: u32 = 2;
    // SAFETY: `acl_get_fd_np` only reads the descriptor and returns NULL or an allocated ACL.
    let acl = unsafe { acl_get_fd_np(descriptor, ACL_TYPE_EXTENDED) };
    if acl.is_null() {
        let error = io::Error::last_os_error();
        return match error.raw_os_error() {
            Some(libc::ENOENT | libc::ENOTSUP | libc::EINVAL) => Ok(false),
            _ => Err(error),
        };
    }
    let mut entry: *mut libc::c_void = std::ptr::null_mut();
    let mut which = ACL_FIRST_ENTRY;
    let mut found_allow = false;
    // SAFETY: `acl` is non-null; `acl_get_entry` returns 0 while populating `entry`.
    while unsafe { acl_get_entry(acl, which, &mut entry) } == 0 {
        which = ACL_NEXT_ENTRY;
        let mut tag: u32 = 0;
        // SAFETY: `entry` was populated above and `tag` is writable.
        let rc = unsafe { acl_get_tag_type(entry, &mut tag) };
        if rc != 0 || tag != ACL_EXTENDED_DENY {
            found_allow = true;
            break;
        }
    }
    // SAFETY: `acl` was returned by `acl_get_fd_np` and is freed once.
    unsafe { acl_free(acl) };
    Ok(found_allow)
}

#[cfg(target_os = "linux")]
fn proc_fd_path(descriptor: libc::c_int) -> io::Result<CString> {
    CString::new(format!("/proc/self/fd/{descriptor}"))
        .map_err(|_| io::Error::from_raw_os_error(libc::EINVAL))
}

#[cfg(target_os = "linux")]
pub(crate) fn has_allow_acl_fd(descriptor: libc::c_int) -> io::Result<bool> {
    for attr in [c"system.posix_acl_access", c"system.posix_acl_default"] {
        // SAFETY: `attr` is NUL-terminated; passing NULL/0 queries the xattr length.
        let size = unsafe { libc::fgetxattr(descriptor, attr.as_ptr(), std::ptr::null_mut(), 0) };
        let size = if size < 0 && io::Error::last_os_error().raw_os_error() == Some(libc::EBADF) {
            let path = proc_fd_path(descriptor)?;
            // SAFETY: `path` and `attr` are NUL-terminated; passing NULL/0 queries the xattr length.
            unsafe { libc::getxattr(path.as_ptr(), attr.as_ptr(), std::ptr::null_mut(), 0) }
        } else {
            size
        };
        if size > 0 {
            return Ok(true);
        }
        if size < 0 {
            let error = io::Error::last_os_error();
            match error.raw_os_error() {
                // On Linux `ENOTSUP` is an alias for `EOPNOTSUPP`.
                Some(libc::ENODATA | libc::EOPNOTSUPP) => {}
                _ => return Err(error),
            }
        }
    }
    Ok(false)
}

/// Puts an empty ACL on `descriptor` (`chmod -N`). A volume without ACLs has none to drop.
#[cfg(any(target_os = "macos", target_os = "ios"))]
fn clear_acl(descriptor: libc::c_int) -> io::Result<()> {
    // SAFETY: `acl_init` takes no pointer; it returns a new ACL this function owns, or NULL.
    let empty = unsafe { acl_init(0) };
    if empty.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `empty` is the live ACL from `acl_init`; `acl_set_fd` only reads it.
    let set = unsafe { acl_set_fd(descriptor, empty) };
    let error = io::Error::last_os_error();
    // SAFETY: `empty` came from `acl_init`, is freed once here and not used after.
    unsafe { acl_free(empty) };
    match set {
        0 => Ok(()),
        _ if error.raw_os_error() == Some(libc::ENOTSUP) => Ok(()),
        _ => Err(error),
    }
}

/// Removes the access ACL and the default ACL a folder's new entries would inherit.
#[cfg(target_os = "linux")]
fn clear_acl(descriptor: libc::c_int) -> io::Result<()> {
    for name in [c"system.posix_acl_access", c"system.posix_acl_default"] {
        // SAFETY: `name` is a NUL-terminated static string.
        if unsafe { libc::fremovexattr(descriptor, name.as_ptr()) } != 0 {
            let error = io::Error::last_os_error();
            if !matches!(error.raw_os_error(), Some(libc::ENODATA | libc::ENOTSUP)) {
                return Err(error);
            }
        }
    }
    Ok(())
}

/// The node and link count `stat` reports. Field types differ by platform (`dev_t` is signed on
/// macOS), so they widen with `as`, as `std::os::unix::fs::MetadataExt` does.
#[allow(clippy::unnecessary_cast)]
fn node_of(info: &libc::stat) -> (NodeId, u64) {
    let node = NodeId {
        device: info.st_dev as u64,
        inode: info.st_ino as u64,
    };
    (node, info.st_nlink as u64)
}

impl Dir {
    /// Opens the folder at `path`, following a link there: the caller resolved it on purpose.
    pub(crate) fn open(path: &Path) -> io::Result<Dir> {
        let path = c_name(path.as_os_str())?;
        let fd = open_at(libc::AT_FDCWD, &path, libc::O_RDONLY | libc::O_DIRECTORY)?;
        Ok(Dir { fd })
    }

    /// The real folder `name` here; `None` when a link, or anything but a folder, is there now.
    pub(crate) fn folder(&self, name: &OsStr) -> io::Result<Option<Dir>> {
        let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW;
        match open_at(self.fd.as_raw_fd(), &c_name(name)?, flags) {
            Ok(fd) => Ok(Some(Dir { fd })),
            Err(error) if matches!(error.raw_os_error(), Some(libc::ELOOP | libc::ENOTDIR)) => {
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    /// The folder `name` here, made `0700` when missing, as only this user may open it: opened
    /// without following a link, refused (EPERM) unless this user owns it, then set to `0700` with
    /// no ACL entry, which could grant access beside the mode.
    pub(crate) fn private_folder(&self, name: &OsStr) -> io::Result<Dir> {
        let c_name = c_name(name)?;
        // SAFETY: `c_name` is NUL-terminated and lives across the call; `mkdirat` only reads it.
        if unsafe { libc::mkdirat(self.fd.as_raw_fd(), c_name.as_ptr(), 0o700) } != 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(libc::EEXIST) {
                return Err(error);
            }
        }
        let refused = || io::Error::from_raw_os_error(libc::EPERM);
        let folder = self.folder(name)?.ok_or_else(refused)?;
        harden_private(&folder)?;
        Ok(folder)
    }

    /// The folder at `path`, never following a link there.
    fn open_no_follow(path: &Path) -> io::Result<Dir> {
        let name = c_name(path.as_os_str())?;
        let fd = open_at(
            libc::AT_FDCWD,
            &name,
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW,
        )?;
        Ok(Dir { fd })
    }

    /// The regular file `name` here, opened without following a link and without blocking on a
    /// pipe, with what its descriptor says of it; `None` when it is not a regular file now.
    pub(crate) fn file(&self, name: &OsStr) -> io::Result<Option<(File, Metadata)>> {
        let flags = libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY;
        let file = match open_at(self.fd.as_raw_fd(), &c_name(name)?, flags) {
            Ok(fd) => File::from(fd),
            Err(error) if error.raw_os_error() == Some(libc::ELOOP) => return Ok(None),
            Err(error) => return Err(error),
        };
        let found = file.metadata()?;
        Ok(found.is_file().then_some((file, found)))
    }

    /// Creates a new `0600` file `name` strictly inside this directory descriptor (`O_CREAT |
    /// O_EXCL | O_NOFOLLOW`), failing with `AlreadyExists` if an entry already exists.
    pub(crate) fn create_new_private_file(&self, name: &OsStr) -> io::Result<File> {
        let name = c_name(name)?;
        let flags =
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC;
        // SAFETY: `name` is NUL-terminated and lives across the call; `0o600` is a valid mode.
        let fd = unsafe {
            libc::openat(
                self.fd.as_raw_fd(),
                name.as_ptr(),
                flags,
                libc::c_uint::from(0o600u16),
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `openat` returned a fresh owned file descriptor.
        Ok(File::from(unsafe { OwnedFd::from_raw_fd(fd) }))
    }

    /// Atomically renames `from` to `to` inside this directory descriptor (`renameat`).
    pub(crate) fn rename_entry(&self, from: &OsStr, to: &OsStr) -> io::Result<()> {
        let from = c_name(from)?;
        let to = c_name(to)?;
        // SAFETY: both names are NUL-terminated and live across `renameat`.
        if unsafe {
            libc::renameat(
                self.fd.as_raw_fd(),
                from.as_ptr(),
                self.fd.as_raw_fd(),
                to.as_ptr(),
            )
        } != 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    /// Syncs this folder so the entries made, renamed or removed in it survive a power cut; the
    /// error of a failed `fsync`, reported as [`safe_save::Saved::unsynced`] is.
    pub(crate) fn sync(&self) -> Option<String> {
        use std::os::fd::AsFd as _;
        safe_save::sync_parent(self.fd.as_fd())
    }

    /// Unlinks `name` inside this directory descriptor (`unlinkat`, never removing directories).
    pub(crate) fn unlink_entry(&self, name: &OsStr) -> io::Result<()> {
        let name = c_name(name)?;
        // SAFETY: `name` is NUL-terminated and lives across `unlinkat`.
        if unsafe { libc::unlinkat(self.fd.as_raw_fd(), name.as_ptr(), 0) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    /// The entries, `.` and `..` left out, each stat'ed here without following a link. An entry
    /// gone between the listing and its stat is left out.
    pub(crate) fn entries(&self) -> io::Result<Vec<Entry>> {
        // A descriptor of its own: listing moves the offset of the one it reads.
        let listing = open_at(
            self.fd.as_raw_fd(),
            c".",
            libc::O_RDONLY | libc::O_DIRECTORY,
        )?;
        let raw = listing.into_raw_fd();
        // SAFETY: `raw` is an open folder descriptor; on success the stream owns it.
        let stream = unsafe { libc::fdopendir(raw) };
        if stream.is_null() {
            let error = io::Error::last_os_error();
            // SAFETY: `fdopendir` failed, so `raw` is still ours alone.
            drop(unsafe { OwnedFd::from_raw_fd(raw) });
            return Err(error);
        }
        let mut names = Vec::new();
        let listed = loop {
            clear_errno();
            // SAFETY: `stream` is open until the `closedir` below.
            let entry = unsafe { libc::readdir(stream) };
            if entry.is_null() {
                let error = io::Error::last_os_error();
                break match error.raw_os_error() {
                    Some(0) => Ok(()),
                    _ => Err(error),
                };
            }
            // SAFETY: `readdir` returned a valid entry whose `d_name` is NUL-terminated; it stays
            // valid until the next `readdir`, and the bytes are copied out before that.
            let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) }.to_bytes();
            if name != b"." && name != b".." {
                names.push(OsString::from_vec(name.to_vec()));
            }
        };
        // SAFETY: `stream` is open and not used after this; it closes `raw` with it.
        unsafe { libc::closedir(stream) };
        listed?;
        let mut entries = Vec::with_capacity(names.len());
        for name in names {
            if let Some(entry) = self.entry(name)? {
                entries.push(entry);
            }
        }
        Ok(entries)
    }

    fn entry(&self, name: OsString) -> io::Result<Option<Entry>> {
        let c_name = c_name(&name)?;
        let mut info = MaybeUninit::<libc::stat>::uninit();
        // SAFETY: `c_name` is NUL-terminated; `info` is writable and filled in full on success.
        let status = unsafe {
            libc::fstatat(
                self.fd.as_raw_fd(),
                c_name.as_ptr(),
                info.as_mut_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            )
        };
        if status != 0 {
            let error = io::Error::last_os_error();
            return match error.kind() {
                io::ErrorKind::NotFound => Ok(None),
                _ => Err(error),
            };
        }
        // SAFETY: `fstatat` succeeded, so it wrote the whole struct.
        let info = unsafe { info.assume_init() };
        let kind = match info.st_mode & libc::S_IFMT {
            libc::S_IFREG => Kind::File,
            libc::S_IFDIR => Kind::Folder,
            _ => Kind::Other,
        };
        let (node, links) = node_of(&info);
        Ok(Some(Entry {
            name,
            kind,
            node,
            links,
        }))
    }
}

/// Creates `path` and every missing folder above it owner-only, then refuses a folder this user
/// does not own and leaves the leaf `0700` with no ACL. Tessera's own data folders (agent homes,
/// run temp folders, the vault's Trash) stay closed to other local users even when `TMPDIR`,
/// `TESSERA_DATA_DIR` or an inheriting ACL above them is permissive.
pub fn create_private_dir(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt as _;
    let mut current = PathBuf::new();
    for component in path.components() {
        current.push(component.as_os_str());
        match std::fs::DirBuilder::new().mode(0o700).create(&current) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
        // A folder above the leaf that another account can write is a folder they can swap
        // the leaf through. Roots and sticky folders (`/tmp`, `/var/folders/...`) are
        // allowed: only their owner can replace an entry there, and the entry is ours.
        check_private_chain(&current)?;
    }
    let folder = Dir::open_no_follow(path)?;
    folder.verify_unshared_chain()?;
    harden_private(&folder)
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
const ANCESTOR_OPEN_FLAGS: libc::c_int = libc::O_SEARCH | libc::O_DIRECTORY;
#[cfg(target_os = "linux")]
const ANCESTOR_OPEN_FLAGS: libc::c_int = libc::O_PATH | libc::O_DIRECTORY;

fn check_private_chain(path: &Path) -> io::Result<()> {
    let raw = CString::new(path.as_os_str().as_bytes())
        .map_err(|_| io::Error::from_raw_os_error(libc::EINVAL))?;
    let fd = open_at(libc::AT_FDCWD, &raw, ANCESTOR_OPEN_FLAGS)?;
    check_unshared_fd(fd.as_raw_fd()).map(|_| ())
}

fn check_unshared_fd(fd: libc::c_int) -> io::Result<NodeId> {
    let refused = || io::Error::from_raw_os_error(libc::EPERM);
    if volume_ignores_ownership(fd)? {
        return Err(refused());
    }
    let mut info = MaybeUninit::<libc::stat>::uninit();
    // SAFETY: `info` is writable and initialized on success.
    if unsafe { libc::fstat(fd, info.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `fstat` succeeded.
    let info = unsafe { info.assume_init() };
    if info.st_mode & libc::S_IFMT != libc::S_IFDIR {
        return Err(io::Error::from_raw_os_error(libc::ENOTDIR));
    }
    // SAFETY: `geteuid` takes no arguments and cannot fail.
    if info.st_uid != unsafe { libc::geteuid() } && info.st_uid != 0 {
        return Err(refused());
    }
    if info.st_mode & 0o022 != 0 && info.st_mode & libc::S_ISVTX == 0 {
        return Err(refused());
    }
    if has_allow_acl_fd(fd)? {
        return Err(refused());
    }
    Ok(node_of(&info).0)
}

impl Dir {
    /// Walks `self` and every ancestor up to `/` via `openat("..")`, refusing any directory
    /// another non-root local account can rename entries in (foreign owner, ownership-ignoring
    /// volume, non-sticky group/other write bits, or granting ACL).
    pub(crate) fn verify_unshared_chain(&self) -> io::Result<()> {
        let mut cur_id = check_unshared_fd(self.fd.as_raw_fd())?;
        let mut owned_cur: Option<OwnedFd> = None;
        for _ in 0..256 {
            let cur_fd = owned_cur
                .as_ref()
                .map_or(self.fd.as_raw_fd(), AsRawFd::as_raw_fd);
            let parent = open_at(cur_fd, c"..", ANCESTOR_OPEN_FLAGS)?;
            let parent_id = check_unshared_fd(parent.as_raw_fd())?;
            if parent_id == cur_id {
                return Ok(());
            }
            cur_id = parent_id;
            owned_cur = Some(parent);
        }
        Err(io::Error::from_raw_os_error(libc::ELOOP))
    }

    /// Refuses a metadata directory that another local account owns or can write to (including
    /// ownership-ignoring volumes and granting ACLs).
    pub(crate) fn verify_private_dir(&self) -> io::Result<()> {
        let refused = || io::Error::from_raw_os_error(libc::EPERM);
        let fd = self.fd.as_raw_fd();
        if volume_ignores_ownership(fd)? {
            return Err(refused());
        }
        let mut info = MaybeUninit::<libc::stat>::uninit();
        // SAFETY: `info` is writable and initialized on success.
        if unsafe { libc::fstat(fd, info.as_mut_ptr()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `fstat` succeeded.
        let info = unsafe { info.assume_init() };
        // SAFETY: `geteuid` takes no arguments and cannot fail.
        if info.st_uid != unsafe { libc::geteuid() } {
            return Err(refused());
        }
        if info.st_mode & 0o022 != 0 || has_allow_acl_fd(fd)? {
            return Err(refused());
        }
        Ok(())
    }
}

/// The vault's `Trash/`, created or opened without following a link and made `0700` with no ACL.
/// The note moved into it must never land where another local user can read it, even when the
/// folder already existed with a looser mode. The vault folder is then synced, so a `Trash/`
/// made now, or by an earlier call whose sync failed, survives a power cut with what goes into
/// it; the second value is that sync's failure, reported like [`safe_save::Trashed::unsynced`].
pub fn private_trash(vault: &Path) -> io::Result<(PathBuf, Option<String>)> {
    use std::os::fd::AsFd as _;
    let folder = Dir::open(vault)?;
    folder.private_folder(OsStr::new(crate::exclude::TRASH))?;
    let unsynced = safe_save::sync_parent(folder.fd.as_fd());
    Ok((vault.join(crate::exclude::TRASH), unsynced))
}

#[cfg(target_os = "macos")]
fn volume_ignores_ownership(fd: libc::c_int) -> io::Result<bool> {
    let mut info = MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: `info` is writable and initialized in full on success.
    if unsafe { libc::fstatfs(fd, info.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `fstatfs` succeeded.
    let info = unsafe { info.assume_init() };
    Ok(info.f_flags & libc::MNT_IGNORE_OWNERSHIP.cast_unsigned() != 0)
}

#[cfg(target_os = "linux")]
fn volume_ignores_ownership(fd: libc::c_int) -> io::Result<bool> {
    const EXFAT_SUPER_MAGIC: libc::c_long = 0x2011_BAB0;
    const NTFS3_SUPER_MAGIC: libc::c_long = 0x7366_746E;
    const NTFS_SB_MAGIC: libc::c_long = 0x5346_544E;
    const CIFS_SUPER_MAGIC: libc::c_long = 0xFF53_4D42;
    const SMB2_SUPER_MAGIC: libc::c_long = 0xFE53_4D42;
    let mut info = MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: `info` is writable and initialized in full on success.
    if unsafe { libc::fstatfs(fd, info.as_mut_ptr()) } != 0 {
        let error = io::Error::last_os_error();
        if error.raw_os_error() == Some(libc::EBADF) {
            let path = proc_fd_path(fd)?;
            // SAFETY: `path` is NUL-terminated and `info` is writable.
            if unsafe { libc::statfs(path.as_ptr(), info.as_mut_ptr()) } != 0 {
                return Err(io::Error::last_os_error());
            }
        } else {
            return Err(error);
        }
    }
    // SAFETY: `fstatfs` succeeded.
    let info = unsafe { info.assume_init() };
    Ok(matches!(
        info.f_type,
        libc::MSDOS_SUPER_MAGIC
            | EXFAT_SUPER_MAGIC
            | NTFS3_SUPER_MAGIC
            | NTFS_SB_MAGIC
            | libc::FUSE_SUPER_MAGIC
            | libc::SMB_SUPER_MAGIC
            | CIFS_SUPER_MAGIC
            | SMB2_SUPER_MAGIC
    ))
}

fn harden_private(folder: &Dir) -> io::Result<()> {
    if volume_ignores_ownership(folder.fd.as_raw_fd())? {
        return Err(io::Error::from_raw_os_error(libc::EPERM));
    }
    let mut info = MaybeUninit::<libc::stat>::uninit();
    // SAFETY: `info` is writable and filled in full on success.
    if unsafe { libc::fstat(folder.fd.as_raw_fd(), info.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `fstat` succeeded, so it wrote the whole struct.
    let info = unsafe { info.assume_init() };
    // SAFETY: `geteuid` takes no arguments and cannot fail.
    if info.st_uid != unsafe { libc::geteuid() } {
        return Err(io::Error::from_raw_os_error(libc::EPERM));
    }
    // SAFETY: `fchmod` takes no pointer; the descriptor is open for the call.
    if unsafe { libc::fchmod(folder.fd.as_raw_fd(), 0o700) } != 0 {
        return Err(io::Error::last_os_error());
    }
    clear_acl(folder.fd.as_raw_fd())
}
