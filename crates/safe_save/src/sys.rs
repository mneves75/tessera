//! The system calls the writer makes, as small safe wrappers. Every failure is the errno the call
//! set, read at once.
//!
//! The `libc` crate lacks the ACL calls (`sys/acl.h`) and Core Foundation's volume capacity; both
//! are declared here from the macOS SDK headers.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

/// The errno the last failing call set.
pub(crate) fn errno() -> c_int {
    std::io::Error::last_os_error()
        .raw_os_error()
        .unwrap_or(libc::EIO)
}

/// `strerror`'s text for `code`, as the archived writer reported it (no "(os error N)" suffix).
pub(crate) fn strerror(code: c_int) -> String {
    let mut buffer = [0 as c_char; 256];
    // SAFETY: `buffer` is writable for its whole length, which is what `strerror_r` is told; it
    // NUL-terminates what it writes, and the last byte stays 0 in every case.
    unsafe { libc::strerror_r(code, buffer.as_mut_ptr(), buffer.len() - 1) };
    // SAFETY: the buffer is NUL-terminated (see above) and lives for the call.
    let text = unsafe { CStr::from_ptr(buffer.as_ptr()) };
    if text.is_empty() {
        return format!("Unknown error: {code}");
    }
    text.to_string_lossy().into_owned()
}

/// A path or name as the C string the calls take; a NUL inside is EINVAL.
pub(crate) fn c_path(path: &Path) -> Result<CString, c_int> {
    c_bytes(path.as_os_str().as_bytes())
}

pub(crate) fn c_bytes(bytes: &[u8]) -> Result<CString, c_int> {
    CString::new(bytes).map_err(|_| libc::EINVAL)
}

/// An open descriptor, closed when dropped.
#[derive(Debug)]
pub(crate) struct Fd(c_int);

impl Fd {
    pub(crate) fn raw(&self) -> c_int {
        self.0
    }

    /// `open` (no `O_CREAT`).
    pub(crate) fn open(path: &CStr, flags: c_int) -> Result<Fd, c_int> {
        // SAFETY: `path` is a valid NUL-terminated string; no mode is passed because the flags
        // never create.
        let descriptor = unsafe { libc::open(path.as_ptr(), flags) };
        if descriptor < 0 {
            Err(errno())
        } else {
            Ok(Fd(descriptor))
        }
    }

    /// `openat`, with `mode` for an `O_CREAT`.
    pub(crate) fn open_at(
        directory: c_int,
        name: &CStr,
        flags: c_int,
        mode: libc::mode_t,
    ) -> Result<Fd, c_int> {
        // SAFETY: `name` is a valid NUL-terminated string; the variadic mode is promoted to
        // `c_uint` as C's default argument promotion requires.
        let descriptor =
            unsafe { libc::openat(directory, name.as_ptr(), flags, libc::c_uint::from(mode)) };
        if descriptor < 0 {
            Err(errno())
        } else {
            Ok(Fd(descriptor))
        }
    }
}

impl Fd {
    /// The descriptor as a `File`, which owns and closes it from now on.
    pub(crate) fn into_file(self) -> std::fs::File {
        use std::os::fd::FromRawFd as _;
        let descriptor = self.0;
        std::mem::forget(self);
        // SAFETY: the descriptor is open and owned by this value, which gives it up here.
        unsafe { std::fs::File::from_raw_fd(descriptor) }
    }
}

impl Drop for Fd {
    fn drop(&mut self) {
        // SAFETY: the descriptor is owned by this value and closed exactly once.
        unsafe { libc::close(self.0) };
    }
}

/// Maps a `0`/`-1` result to `Ok`/the errno.
pub(crate) fn check(result: c_int) -> Result<(), c_int> {
    if result == 0 { Ok(()) } else { Err(errno()) }
}

pub(crate) fn fstat(descriptor: c_int) -> Result<libc::stat, c_int> {
    // SAFETY: `stat` is plain old data; all zeroes is a valid value.
    let mut info: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: `info` is a valid, writable `stat`.
    check(unsafe { libc::fstat(descriptor, &mut info) })?;
    Ok(info)
}

/// `fstatat` with `AT_SYMLINK_NOFOLLOW`: the entry itself, never what a link leads to.
pub(crate) fn lstat_at(directory: c_int, name: &CStr) -> Result<libc::stat, c_int> {
    // SAFETY: `stat` is plain old data; all zeroes is a valid value.
    let mut info: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: `name` is NUL-terminated and `info` is a valid, writable `stat`.
    check(unsafe {
        libc::fstatat(
            directory,
            name.as_ptr(),
            &mut info,
            libc::AT_SYMLINK_NOFOLLOW,
        )
    })?;
    Ok(info)
}

/// `fstatat` following a link at `name`, with its errno.
pub(crate) fn stat_at(directory: c_int, name: &CStr) -> Result<libc::stat, c_int> {
    // SAFETY: `stat` is plain old data; `fstatat` fills it on success.
    let mut info: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: `name` is NUL-terminated and `info` is a valid, writable `stat`.
    check(unsafe { libc::fstatat(directory, name.as_ptr(), &mut info, 0) })?;
    Ok(info)
}

pub(crate) fn fstatfs(descriptor: c_int) -> Result<libc::statfs, c_int> {
    // SAFETY: `statfs` is plain old data; all zeroes is a valid value.
    let mut info: libc::statfs = unsafe { std::mem::zeroed() };
    // SAFETY: `info` is a valid, writable `statfs`.
    check(unsafe { libc::fstatfs(descriptor, &mut info) })?;
    Ok(info)
}

/// `renameatx_np`; `flags` is `RENAME_SWAP` or `RENAME_EXCL`. Returns 0 or the errno.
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

/// The names in `directory` besides `.` and `..`, listed through a descriptor of its own so the
/// caller's keeps its offset.
pub(crate) fn names_in(directory: c_int) -> Result<Vec<std::ffi::OsString>, c_int> {
    let listing = Fd::open_at(
        directory,
        c".",
        libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
        0,
    )?;
    // SAFETY: `listing` is an open directory descriptor; on success the stream owns it.
    let stream = unsafe { libc::fdopendir(listing.raw()) };
    if stream.is_null() {
        return Err(errno());
    }
    // The stream owns the descriptor now and `closedir` closes it.
    std::mem::forget(listing);
    let mut names = Vec::new();
    loop {
        // SAFETY: `stream` is the non-null stream `fdopendir` returned above, not yet closed.
        let entry = unsafe { libc::readdir(stream) };
        if entry.is_null() {
            break;
        }
        // SAFETY: `entry` is non-null: `stream`'s current entry, valid until the next `readdir`;
        // `d_name` is NUL-terminated, and the name is used before that call.
        let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) };
        if name != c"." && name != c".." {
            names.push(std::ffi::OsStr::from_bytes(name.to_bytes()).to_os_string());
        }
    }
    // SAFETY: `stream` is the open stream from `fdopendir`, closed once here; that also
    // closes the descriptor it took over from `listing`.
    unsafe { libc::closedir(stream) };
    Ok(names)
}

/// Whether `directory` holds no entry besides `.` and `..`, listed through a descriptor of its own
/// so the caller's keeps its offset.
pub(crate) fn is_empty_directory(directory: c_int) -> bool {
    let Ok(listing) = Fd::open_at(
        directory,
        c".",
        libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
        0,
    ) else {
        return false;
    };
    // SAFETY: `listing` is an open directory descriptor; on success the stream owns it.
    let stream = unsafe { libc::fdopendir(listing.raw()) };
    if stream.is_null() {
        return false;
    }
    // The stream owns the descriptor now and `closedir` closes it.
    std::mem::forget(listing);
    let mut empty = true;
    loop {
        // SAFETY: `stream` is the non-null stream `fdopendir` returned above, not yet closed.
        let entry = unsafe { libc::readdir(stream) };
        if entry.is_null() {
            break;
        }
        // SAFETY: `entry` is non-null: `stream`'s current entry, valid until the next `readdir`;
        // `d_name` is NUL-terminated, and the name is used before that call.
        let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) };
        if name != c"." && name != c".." {
            empty = false;
            break;
        }
    }
    // SAFETY: `stream` is the open stream from `fdopendir`, closed once here; that also
    // closes the descriptor it took over from `listing`.
    unsafe { libc::closedir(stream) };
    empty
}

/// A random name part in the shape of a version 4 UUID, uppercase, as Foundation prints one.
pub(crate) fn random_uuid() -> String {
    let mut bytes = [0u8; 16];
    // SAFETY: `bytes` is writable for 16 bytes, the length passed.
    unsafe { libc::arc4random_buf(bytes.as_mut_ptr().cast::<c_void>(), bytes.len()) };
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|byte| format!("{byte:02X}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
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

/// Canonical kernel path of an open descriptor via `fcntl(F_GETPATH)`.
pub(crate) fn fd_path(descriptor: c_int) -> Result<std::path::PathBuf, c_int> {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt as _;
    let mut buf = [0u8; libc::PATH_MAX as usize];
    // SAFETY: `buf` is a writable buffer of `MAXPATHLEN` (`PATH_MAX`) bytes as `F_GETPATH` requires.
    check(unsafe { libc::fcntl(descriptor, libc::F_GETPATH, buf.as_mut_ptr()) })?;
    let len = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    Ok(std::path::PathBuf::from(OsStr::from_bytes(&buf[..len])))
}

/// macOS per-user temp directory via `confstr(_CS_DARWIN_USER_TEMP_DIR)`, ignoring `TMPDIR`.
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
pub(crate) fn verify_locked_dir_chain(
    canonical: &Path,
    require_leaf_0700: bool,
) -> Result<Fd, c_int> {
    use std::path::Component;
    const DIR_FLAGS: c_int =
        libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW_ANY | libc::O_CLOEXEC;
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

/// Puts `original`'s extended ACL on `staged`. "No ACL" (ENOENT) and "no ACLs here" (ENOTSUP)
/// leave the staged file's, already empty, as it is.
pub(crate) fn copy_acl(original: c_int, staged: c_int) -> Result<(), c_int> {
    // SAFETY: `acl_get_fd_np` takes any descriptor and returns an owned ACL or NULL.
    let acl = unsafe { acl_get_fd_np(original, ACL_TYPE_EXTENDED) };
    if acl.is_null() {
        let code = errno();
        return if code == libc::ENOENT || code == libc::ENOTSUP {
            Ok(())
        } else {
            Err(code)
        };
    }
    // SAFETY: `acl` is the valid ACL just returned.
    let result = unsafe { acl_set_fd_np(staged, acl, ACL_TYPE_EXTENDED) };
    let code = errno();
    // SAFETY: `acl` was allocated by `acl_get_fd_np` and is freed once.
    unsafe { acl_free(acl) };
    if result == 0 { Ok(()) } else { Err(code) }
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

/// The names in `directory` besides `.` and `..`, listed through a descriptor of its own so the
/// caller's keeps its offset.
pub(crate) fn names(directory: c_int) -> Result<Vec<Vec<u8>>, c_int> {
    let listing = Fd::open_at(
        directory,
        c".",
        libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
        0,
    )?;
    // SAFETY: `listing` is an open directory descriptor; on success the stream owns it.
    let stream = unsafe { libc::fdopendir(listing.raw()) };
    if stream.is_null() {
        return Err(errno());
    }
    // The stream owns the descriptor now and `closedir` closes it.
    std::mem::forget(listing);
    let mut names = Vec::new();
    loop {
        // SAFETY: `stream` is the non-null stream `fdopendir` returned above, not yet closed.
        let entry = unsafe { libc::readdir(stream) };
        if entry.is_null() {
            break;
        }
        // SAFETY: `entry` is non-null: `stream`'s current entry, valid until the next `readdir`;
        // `d_name` is NUL-terminated, and the name is used before that call.
        let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) };
        if name != c"." && name != c".." {
            names.push(name.to_bytes().to_vec());
        }
    }
    // SAFETY: `stream` is the open stream from `fdopendir`, closed once here; that also
    // closes the descriptor it took over from `listing`.
    unsafe { libc::closedir(stream) };
    Ok(names)
}
