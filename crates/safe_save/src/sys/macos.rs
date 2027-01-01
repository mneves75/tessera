//! macOS's side of [`super`]. The `libc` crate lacks the ACL calls (`sys/acl.h`) and Core
//! Foundation's volume capacity; both are declared here from the macOS SDK headers.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

#[cfg(target_os = "macos")]
use super::{Fd, c_bytes, fstat};
use super::{check, errno};

/// A folder opened to look names up in, not to list.
pub(crate) const O_SEARCH: c_int = libc::O_SEARCH;
/// Open flags for traversing and inspecting ancestor directories without requiring read/list permission.
pub(crate) const O_ANCESTOR: c_int = libc::O_SEARCH | libc::O_DIRECTORY;
/// No link anywhere in the path, the last name included, is followed: one there is ELOOP.
pub(crate) const O_NOFOLLOW_ANY: c_int = libc::O_NOFOLLOW_ANY;
/// [`renameatx`]'s exchange of the two entries.
pub(crate) const RENAME_SWAP: libc::c_uint = libc::RENAME_SWAP;
/// [`renameatx`]'s rename that fails with EEXIST where the destination exists.
pub(crate) const RENAME_EXCL: libc::c_uint = libc::RENAME_EXCL;

/// `openat`, with `mode` for an `O_CREAT`; the descriptor, or -1 with errno set.
pub(super) fn openat(directory: c_int, name: &CStr, flags: c_int, mode: libc::mode_t) -> c_int {
    // SAFETY: `name` is a valid NUL-terminated string; the variadic mode is promoted to `c_uint`
    // as C's default argument promotion requires.
    unsafe { libc::openat(directory, name.as_ptr(), flags, libc::c_uint::from(mode)) }
}

/// Fills `bytes` from the system's random source, which cannot fail.
pub(super) fn random_bytes(bytes: &mut [u8]) -> Result<(), c_int> {
    // SAFETY: `bytes` is writable for its whole length, the length passed.
    unsafe { libc::arc4random_buf(bytes.as_mut_ptr().cast::<c_void>(), bytes.len()) };
    Ok(())
}

pub(crate) fn fstatfs(descriptor: c_int) -> Result<libc::statfs, c_int> {
    // SAFETY: `statfs` is plain old data; all zeroes is a valid value.
    let mut info: libc::statfs = unsafe { std::mem::zeroed() };
    // SAFETY: `info` is a valid, writable `statfs`.
    check(unsafe { libc::fstatfs(descriptor, &mut info) })?;
    Ok(info)
}

/// What a volume says about itself that decides how a save publishes: its `statfs` flags.
pub(crate) type Volume = u32;

/// The facts of the volume holding `descriptor`.
pub(crate) fn volume(descriptor: c_int) -> Result<Volume, c_int> {
    Ok(fstatfs(descriptor)?.f_flags)
}

/// Whether the volume treats every user as the owner of every file (`MNT_IGNORE_OWNERSHIP`,
/// `noowners`).
pub(crate) fn ignores_ownership(volume: Volume) -> bool {
    volume & MNT_IGNORE_OWNERSHIP != 0
}

/// Whether the volume holding `path` looks names up regardless of case (`_PC_CASE_SENSITIVE`);
/// `None` when it does not say.
pub(crate) fn ignores_case(path: &CStr) -> Option<bool> {
    // SAFETY: `path` is NUL-terminated; pathconf only queries its volume.
    let sensitive = unsafe { libc::pathconf(path.as_ptr(), libc::_PC_CASE_SENSITIVE) };
    (sensitive >= 0).then_some(sensitive == 0)
}

/// APFS and HFS+ look a name up regardless of its Unicode normalization.
pub(crate) const NAMES_IGNORE_NORMALIZATION: bool = true;

/// An entry's `st_flags` (`UF_HIDDEN` and the rest).
pub(crate) fn file_flags(info: &libc::stat) -> u32 {
    info.st_flags
}

/// `renameatx_np`; `flags` is [`RENAME_SWAP`] or [`RENAME_EXCL`]. Returns 0 or the errno.
pub(crate) fn renameatx(
    from_directory: c_int,
    from: &CStr,
    to_directory: c_int,
    to: &CStr,
    flags: libc::c_uint,
) -> c_int {
    // SAFETY: both names are valid NUL-terminated strings.
    let result = unsafe {
        libc::renameatx_np(
            from_directory,
            from.as_ptr(),
            to_directory,
            to.as_ptr(),
            flags,
        )
    };
    if result == 0 { 0 } else { errno() }
}

/// The path the system has for an open descriptor now (`F_GETPATH`).
pub(crate) fn descriptor_path(descriptor: c_int) -> Result<std::path::PathBuf, c_int> {
    let mut buffer = [0 as c_char; libc::PATH_MAX as usize];
    // SAFETY: `F_GETPATH` writes at most `PATH_MAX` bytes, NUL included, into `buffer`.
    check(unsafe { libc::fcntl(descriptor, libc::F_GETPATH, buffer.as_mut_ptr()) })?;
    // SAFETY: on success the buffer holds a NUL-terminated path.
    let bytes = unsafe { CStr::from_ptr(buffer.as_ptr()) }.to_bytes();
    Ok(std::path::PathBuf::from(std::ffi::OsStr::from_bytes(bytes)))
}

// MARK: Metadata a save keeps

/// The original's extended attributes onto the staged file (`fcopyfile`, `COPYFILE_XATTR`). A
/// volume without extended attributes answers ENOTSUP and has none to keep.
pub(crate) fn copy_xattrs(original: c_int, staged: c_int) -> Result<(), c_int> {
    // SAFETY: `original` and `staged` are descriptors the caller holds open for this call; a
    // NULL `copyfile_state_t` is allowed and nothing else is a pointer.
    let copied =
        unsafe { libc::fcopyfile(original, staged, std::ptr::null_mut(), libc::COPYFILE_XATTR) };
    if copied != 0 {
        let code = errno();
        if code != libc::ENOTSUP {
            return Err(code);
        }
    }
    Ok(())
}

/// The original's hidden and no-dump flags onto the staged file.
pub(crate) fn copy_file_flags(info: &libc::stat, staged: c_int) -> Result<(), c_int> {
    let flags = info.st_flags & (libc::UF_NODUMP | libc::UF_HIDDEN);
    if flags != 0 {
        // SAFETY: `staged` is a descriptor the caller holds open for this call; `fchflags` takes
        // no pointer.
        check(unsafe { libc::fchflags(staged, flags) })?;
    }
    Ok(())
}

/// The original's creation date onto the staged file, where the volume takes one.
pub(crate) fn copy_creation_date(info: &libc::stat, staged: c_int) {
    let mut list = libc::attrlist {
        bitmapcount: libc::ATTR_BIT_MAP_COUNT,
        reserved: 0,
        commonattr: libc::ATTR_CMN_CRTIME,
        volattr: 0,
        dirattr: 0,
        fileattr: 0,
        forkattr: 0,
    };
    let mut created = libc::timespec {
        tv_sec: info.st_birthtime,
        tv_nsec: info.st_birthtime_nsec,
    };
    // SAFETY: `list` asks for exactly one attribute, the creation time, and `created` is the
    // `timespec` buffer of that size. The result is ignored on purpose: a volume that does not take
    // a creation date has nothing to keep.
    unsafe {
        libc::fsetattrlist(
            staged,
            (&raw mut list).cast(),
            (&raw mut created).cast(),
            std::mem::size_of::<libc::timespec>(),
            0,
        )
    };
}

// MARK: ACLs (sys/acl.h)

/// `acl_t`, an opaque pointer.
pub(crate) type Acl = *mut c_void;

/// `ACL_TYPE_EXTENDED` (`sys/acl.h:102`).
pub(crate) const ACL_TYPE_EXTENDED: c_int = 0x0000_0100;

/// `ACL_EXTENDED_DENY` (`sys/acl.h:106`).
const ACL_EXTENDED_DENY: u32 = 2;
/// `ACL_FIRST_ENTRY` / `ACL_NEXT_ENTRY` (`sys/acl.h:97-98`).
const ACL_FIRST_ENTRY: c_int = 0;
const ACL_NEXT_ENTRY: c_int = -1;
/// `MNT_LOCAL` / `MNT_IGNORE_OWNERSHIP` (`sys/mount.h`).
#[cfg(target_os = "macos")]
const MNT_LOCAL: u32 = 0x0000_1000;
const MNT_IGNORE_OWNERSHIP: u32 = 0x0020_0000;

unsafe extern "C" {
    pub(crate) fn acl_init(count: c_int) -> Acl;
    pub(crate) fn acl_free(object: *mut c_void) -> c_int;
    pub(crate) fn acl_get_entry(acl: Acl, entry_id: c_int, entry_p: *mut *mut c_void) -> c_int;
    pub(crate) fn acl_get_tag_type(entry_d: *mut c_void, tag_type_p: *mut u32) -> c_int;
    pub(crate) fn acl_set_fd(descriptor: c_int, acl: Acl) -> c_int;
    pub(crate) fn acl_get_fd_np(descriptor: c_int, kind: c_int) -> Acl;
    pub(crate) fn acl_set_fd_np(descriptor: c_int, acl: Acl, kind: c_int) -> c_int;
}

/// Whether `descriptor` has any extended ACL entry that could grant access (`ACL_EXTENDED_ALLOW`
/// or any non-deny tag). Strictly `ACL_EXTENDED_DENY` entries (such as macOS's default
/// `group:everyone deny delete` on `~`, `~/Library`, and `~/Library/Application Support`) only
/// restrict permissions and are accepted.
pub(crate) fn has_allow_acl(descriptor: c_int) -> Result<bool, c_int> {
    // SAFETY: `acl_get_fd_np` takes any descriptor and returns an owned ACL or NULL.
    let acl = unsafe { acl_get_fd_np(descriptor, ACL_TYPE_EXTENDED) };
    if acl.is_null() {
        let code = errno();
        return if code == libc::ENOENT || code == libc::ENOTSUP {
            Ok(false)
        } else {
            Err(code)
        };
    }
    let mut entry: *mut c_void = std::ptr::null_mut();
    let mut which = ACL_FIRST_ENTRY;
    let mut found_allow = false;
    // SAFETY: `acl` is the non-null ACL returned above; `acl_get_entry` advances through entries
    // and returns `0` while an entry is populated.
    while unsafe { acl_get_entry(acl, which, &mut entry) } == 0 {
        which = ACL_NEXT_ENTRY;
        let mut tag: u32 = 0;
        // SAFETY: `entry` was populated by `acl_get_entry` above and `tag` is a writable `u32`.
        let rc = unsafe { acl_get_tag_type(entry, &mut tag) };
        if rc != 0 || tag != ACL_EXTENDED_DENY {
            found_allow = true;
            break;
        }
    }
    // SAFETY: `acl` was allocated by `acl_get_fd_np` and is freed once.
    unsafe { acl_free(acl) };
    Ok(found_allow)
}

/// macOS per-user temp directory via `confstr(_CS_DARWIN_USER_TEMP_DIR)`, ignoring `TMPDIR`.
#[cfg(target_os = "macos")]
pub(crate) fn darwin_user_temp_dir() -> Result<std::path::PathBuf, c_int> {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt as _;
    // SAFETY: passing NULL/0 queries the required buffer length.
    let needed = unsafe { libc::confstr(libc::_CS_DARWIN_USER_TEMP_DIR, std::ptr::null_mut(), 0) };
    if needed == 0 {
        return Err(errno());
    }
    let mut buf = vec![0u8; needed];
    // SAFETY: `buf` is writable for `buf.len()` bytes.
    let written = unsafe {
        libc::confstr(
            libc::_CS_DARWIN_USER_TEMP_DIR,
            buf.as_mut_ptr().cast::<c_char>(),
            buf.len(),
        )
    };
    if written == 0 || written > buf.len() {
        return Err(errno());
    }
    let len = buf.iter().position(|&b| b == 0).unwrap_or(written);
    Ok(std::path::PathBuf::from(OsStr::from_bytes(&buf[..len])))
}

/// Checks that `descriptor` resides on a local mount that enforces ownership (rejecting
/// `MNT_IGNORE_OWNERSHIP` / `noowners` and non-local mounts), is owned by the effective user (or
/// root when `allow_root` is set), has no group/other write bits (or exact mode `0700` when
/// `require_owner_only` is set), and carries no allow-granting extended ACL entries.
#[cfg(target_os = "macos")]
pub(crate) fn fd_owned_no_other_write(
    descriptor: c_int,
    require_owner_only: bool,
    allow_root: bool,
) -> Result<bool, c_int> {
    // SAFETY: `statfs` is plain old data; all zeroes is a valid initial value.
    let mut fs: libc::statfs = unsafe { std::mem::zeroed() };
    // SAFETY: `fs` is a valid writable `statfs` struct and `descriptor` is open.
    check(unsafe { libc::fstatfs(descriptor, &mut fs) })?;
    if (fs.f_flags & MNT_LOCAL) == 0 || (fs.f_flags & MNT_IGNORE_OWNERSHIP) != 0 {
        return Ok(false);
    }
    let info = fstat(descriptor)?;
    // SAFETY: `geteuid()` is a standard POSIX query with no preconditions.
    let euid = unsafe { libc::geteuid() };
    let owner_ok = info.st_uid == euid || (allow_root && info.st_uid == 0);
    if !owner_ok {
        return Ok(false);
    }
    if require_owner_only {
        if (info.st_mode & 0o7777) != 0o700 {
            return Ok(false);
        }
    } else if (info.st_mode & 0o022) != 0 {
        return Ok(false);
    }
    Ok(!has_allow_acl(descriptor)?)
}

/// Walks an absolute canonical directory path from `/` with `O_NOFOLLOW_ANY`, verifying that every
/// ancestor is owned by root or the effective user with no group/world write bits and no extended
/// ACL, and that the leaf directory is owned by the effective user (and `0700` when
/// `require_leaf_0700` is true) with no extended ACL.
#[cfg(target_os = "macos")]
pub(crate) fn verify_locked_dir_chain(
    canonical: &Path,
    require_leaf_0700: bool,
) -> Result<Fd, c_int> {
    use std::path::Component;
    const DIR_FLAGS: c_int = libc::O_RDONLY | libc::O_DIRECTORY | O_NOFOLLOW_ANY | libc::O_CLOEXEC;
    let mut parts = canonical.components();
    if parts.next() != Some(Component::RootDir) {
        return Err(libc::EINVAL);
    }
    let mut fd = Fd::open(c"/", DIR_FLAGS)?;
    if !fd_owned_no_other_write(fd.raw(), false, true)? {
        return Err(libc::EACCES);
    }
    let rest: Vec<&std::ffi::OsStr> = parts
        .map(|part| match part {
            Component::Normal(name) => Ok(name),
            _ => Err(libc::EINVAL),
        })
        .collect::<Result<_, _>>()?;
    if rest.is_empty() {
        return Err(libc::EACCES);
    }
    for (idx, name) in rest.iter().enumerate() {
        let c_name = c_bytes(name.as_bytes())?;
        fd = Fd::open_at(fd.raw(), &c_name, DIR_FLAGS, 0)?;
        let is_leaf = idx + 1 == rest.len();
        let ok = if is_leaf {
            fd_owned_no_other_write(fd.raw(), require_leaf_0700, false)?
        } else {
            fd_owned_no_other_write(fd.raw(), false, true)?
        };
        if !ok {
            return Err(libc::EACCES);
        }
    }
    Ok(fd)
}

/// The real `acl_set_fd`: 0 or the errno.
pub(crate) fn set_acl_fd(descriptor: c_int, acl: Acl) -> c_int {
    // SAFETY: `acl` is a valid ACL the caller owns for the call.
    if unsafe { acl_set_fd(descriptor, acl) } == 0 {
        0
    } else {
        errno()
    }
}

/// What [`copy_acl`] copied; macOS does not compare it (see [`still_holds`]).
#[derive(Default)]
pub(crate) struct CopiedAcl;

/// Puts `original`'s extended ACL on `staged`. "No ACL" (ENOENT) and "no ACLs here" (ENOTSUP)
/// leave the staged file's, already empty, as it is.
pub(crate) fn copy_acl(original: c_int, staged: c_int) -> Result<CopiedAcl, c_int> {
    // SAFETY: `acl_get_fd_np` takes any descriptor and returns an owned ACL or NULL.
    let acl = unsafe { acl_get_fd_np(original, ACL_TYPE_EXTENDED) };
    if acl.is_null() {
        let code = errno();
        return if code == libc::ENOENT || code == libc::ENOTSUP {
            Ok(CopiedAcl)
        } else {
            Err(code)
        };
    }
    // SAFETY: `acl` is the valid ACL just returned.
    let result = unsafe { acl_set_fd_np(staged, acl, ACL_TYPE_EXTENDED) };
    let code = errno();
    // SAFETY: `acl` was allocated by `acl_get_fd_np` and is freed once.
    unsafe { acl_free(acl) };
    if result == 0 {
        Ok(CopiedAcl)
    } else {
        Err(code)
    }
}

/// Always true. An extended ACL sits beside the mode and shares no bits with it, but the two are
/// still read at different times here, and a source changed between them is not caught (issue 05
/// of the Agents Notes specs records it).
pub(crate) fn still_holds(
    _source: c_int,
    _used: &libc::stat,
    _copied: &CopiedAcl,
) -> Result<bool, c_int> {
    Ok(true)
}

/// The iOS sandbox can deny clearing the ACL on a new staging item even when it has none.
#[cfg(any(target_os = "ios", test))]
pub(crate) fn clear_ios_staging_acl(
    descriptor: c_int,
    set_acl: &dyn Fn(c_int, Acl) -> c_int,
) -> Result<(), c_int> {
    let result = clear_acl(descriptor, set_acl);
    if result != Err(libc::EPERM) {
        return result;
    }
    // SAFETY: the query borrows the same descriptor and returns an owned ACL or NULL.
    let acl = unsafe { acl_get_fd_np(descriptor, ACL_TYPE_EXTENDED) };
    if acl.is_null() {
        return if errno() == libc::ENOENT {
            Ok(())
        } else {
            result
        };
    }
    // SAFETY: the query above returned this non-null ACL. It is freed once.
    unsafe { acl_free(acl) };
    result
}

/// An empty ACL put on `descriptor` through `set_acl` (the real one is [`set_acl_fd`]), which
/// drops every entry it inherited or was given (`chmod -N`). A volume without ACLs (ENOTSUP) has
/// none to drop; any other failure is the errno.
pub(crate) fn clear_acl(
    descriptor: c_int,
    set_acl: &dyn Fn(c_int, Acl) -> c_int,
) -> Result<(), c_int> {
    // SAFETY: `acl_init` takes no pointer; it returns a newly allocated empty ACL that this
    // function owns, or NULL, checked next.
    let empty = unsafe { acl_init(0) };
    if empty.is_null() {
        return Err(errno());
    }
    let code = set_acl(descriptor, empty);
    // SAFETY: `empty` is the non-null ACL `acl_init` returned above; `set_acl` only borrowed
    // it, and it is freed once here and not used after.
    unsafe { acl_free(empty) };
    if code == 0 || code == libc::ENOTSUP {
        Ok(())
    } else {
        Err(code)
    }
}

/// `fchmod` of `descriptor` to `mode`, then [`clear_acl`]: only the owner reads it, whatever the
/// umask or an inheritable ACL above.
pub(crate) fn make_private(descriptor: c_int, mode: libc::mode_t) -> Result<(), c_int> {
    // SAFETY: `fchmod` takes no pointer; `descriptor` is the caller's open descriptor, borrowed
    // for the call, and a stale one fails with EBADF, which `check` returns.
    check(unsafe { libc::fchmod(descriptor, mode) })?;
    clear_acl(descriptor, &set_acl_fd)
}

// MARK: Volume capacity (CoreFoundation, CFURL.h)

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFURLVolumeAvailableCapacityKey: *const c_void;
    static kCFURLVolumeAvailableCapacityForImportantUsageKey: *const c_void;
    fn CFURLCreateFromFileSystemRepresentation(
        allocator: *const c_void,
        buffer: *const u8,
        length: isize,
        is_directory: u8,
    ) -> *const c_void;
    fn CFURLCopyResourcePropertyForKey(
        url: *const c_void,
        key: *const c_void,
        value: *mut *const c_void,
        error: *mut *const c_void,
    ) -> u8;
    fn CFGetTypeID(object: *const c_void) -> usize;
    fn CFNumberGetTypeID() -> usize;
    fn CFNumberGetValue(number: *const c_void, kind: isize, value: *mut c_void) -> u8;
    fn CFRelease(object: *const c_void);
}

/// `kCFNumberSInt64Type` (`CFNumber.h:36`).
const CF_NUMBER_SINT64: isize = 4;

/// The volume's two capacity values for `directory`, as `URL.resourceValues` gave the archived
/// writer: `volumeAvailableCapacityForImportantUsage`, then `volumeAvailableCapacity`.
pub(crate) fn volume_capacity(directory: &Path) -> (Option<i64>, Option<i64>) {
    let bytes = directory.as_os_str().as_bytes();
    let Ok(length) = isize::try_from(bytes.len()) else {
        return (None, None);
    };
    // SAFETY: `bytes` is valid for `length` bytes; a NULL allocator is the default one.
    let url = unsafe {
        CFURLCreateFromFileSystemRepresentation(std::ptr::null(), bytes.as_ptr(), length, 1)
    };
    if url.is_null() {
        return (None, None);
    }
    // SAFETY: the keys are Core Foundation's own constants, valid for the process.
    let (important_key, plain_key) = unsafe {
        (
            kCFURLVolumeAvailableCapacityForImportantUsageKey,
            kCFURLVolumeAvailableCapacityKey,
        )
    };
    let values = (
        number_property(url, important_key),
        number_property(url, plain_key),
    );
    // SAFETY: `url` was created above and is released once.
    unsafe { CFRelease(url) };
    values
}

fn number_property(url: *const c_void, key: *const c_void) -> Option<i64> {
    let mut value: *const c_void = std::ptr::null();
    // SAFETY: `url` and `key` are valid CF objects; `value` receives a +1 reference or NULL, and a
    // NULL error pointer is allowed.
    let found =
        unsafe { CFURLCopyResourcePropertyForKey(url, key, &mut value, std::ptr::null_mut()) };
    if found == 0 || value.is_null() {
        return None;
    }
    let mut number: i64 = 0;
    // SAFETY: `value` is a valid CF object; it is read as a number only when it is one.
    let read = unsafe {
        CFGetTypeID(value) == CFNumberGetTypeID()
            && CFNumberGetValue(value, CF_NUMBER_SINT64, (&raw mut number).cast::<c_void>()) != 0
    };
    // SAFETY: `value` was returned with a +1 reference and is released once.
    unsafe { CFRelease(value) };
    read.then_some(number)
}
