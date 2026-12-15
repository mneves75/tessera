//! Linux's side of [`super`], under the names macOS's has. Where Linux has no equivalent the
//! function says what it keeps instead: no file flags, no settable creation date, POSIX ACLs in
//! place of extended ones.

use std::ffi::{CStr, c_int, c_uint, c_void};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::{c_bytes, c_path, check, errno, fstat};

/// A folder opened to look names up in. Linux has no `O_SEARCH`; a reading open is the nearest,
/// so a folder this user may search but not list cannot be opened. macOS's is `O_EXEC |
/// O_DIRECTORY`, so this one refuses a file (ENOTDIR) too, with the same errno for a link.
pub(crate) const O_SEARCH: c_int = libc::O_RDONLY | libc::O_DIRECTORY;
/// Open flags for traversing and inspecting ancestor directories (`0711` parents) without read permission.
pub(crate) const O_ANCESTOR: c_int = libc::O_PATH | libc::O_DIRECTORY;
/// No link anywhere in the path, the last name included, is followed: one there is ELOOP. No Linux
/// open flag uses this bit; [`openat`] takes it out and asks `openat2` for `RESOLVE_NO_SYMLINKS`.
pub(crate) const O_NOFOLLOW_ANY: c_int = 0x2000_0000;
/// [`renameatx`]'s exchange of the two entries.
pub(crate) const RENAME_SWAP: c_uint = libc::RENAME_EXCHANGE;
/// [`renameatx`]'s rename that fails with EEXIST where the destination exists.
pub(crate) const RENAME_EXCL: c_uint = libc::RENAME_NOREPLACE;

/// `openat`, with `mode` for an `O_CREAT`; the descriptor, or -1 with errno set. With
/// [`O_NOFOLLOW_ANY`] it is `openat2` with `RESOLVE_NO_SYMLINKS`, which refuses a link at any
/// component; the flag never reaches a plain `openat`, which would ignore it.
pub(super) fn openat(directory: c_int, name: &CStr, flags: c_int, mode: libc::mode_t) -> c_int {
    if flags & O_NOFOLLOW_ANY == 0 {
        // SAFETY: `name` is a valid NUL-terminated string; the variadic mode is a `c_uint`.
        return unsafe { libc::openat(directory, name.as_ptr(), flags, mode) };
    }
    let flags = flags & !O_NOFOLLOW_ANY;
    // SAFETY: `open_how` is plain old data; all zeroes is a valid value (`libc` marks it
    // non-exhaustive, so it is filled field by field).
    let mut how: libc::open_how = unsafe { std::mem::zeroed() };
    how.flags = u64::from(flags.cast_unsigned());
    // `openat2` refuses a mode without `O_CREAT`.
    if flags & libc::O_CREAT != 0 {
        how.mode = u64::from(mode);
    }
    how.resolve = libc::RESOLVE_NO_SYMLINKS;
    // SAFETY: `name` is NUL-terminated and `how` is a valid `open_how` of the size passed, both
    // alive for the call.
    let result = unsafe {
        libc::syscall(
            libc::SYS_openat2,
            directory,
            name.as_ptr(),
            &raw const how,
            std::mem::size_of::<libc::open_how>(),
        )
    };
    c_int::try_from(result).unwrap_or(-1)
}

/// Fills `bytes` from the kernel's random source (`getrandom`), retrying an interrupted call.
pub(super) fn random_bytes(bytes: &mut [u8]) -> Result<(), c_int> {
    let mut filled = 0;
    while filled < bytes.len() {
        let rest = &mut bytes[filled..];
        // SAFETY: `rest` is writable for its whole length, the length passed.
        let got = unsafe { libc::getrandom(rest.as_mut_ptr().cast::<c_void>(), rest.len(), 0) };
        match usize::try_from(got) {
            Ok(count) => filled += count,
            Err(_) if errno() == libc::EINTR => {}
            Err(_) => return Err(errno()),
        }
    }
    Ok(())
}

fn proc_fd_path(descriptor: c_int) -> Result<std::ffi::CString, c_int> {
    std::ffi::CString::new(format!("/proc/self/fd/{descriptor}")).map_err(|_| libc::EINVAL)
}

fn fstatfs(descriptor: c_int) -> Result<libc::statfs, c_int> {
    // SAFETY: `statfs` is plain old data; all zeroes is a valid value.
    let mut info: libc::statfs = unsafe { std::mem::zeroed() };
    // SAFETY: `info` is a valid, writable `statfs`.
    match check(unsafe { libc::fstatfs(descriptor, &mut info) }) {
        Ok(()) => Ok(info),
        Err(libc::EBADF) => {
            let path = proc_fd_path(descriptor)?;
            // SAFETY: `path` is NUL-terminated and `info` is a valid, writable `statfs`.
            check(unsafe { libc::statfs(path.as_ptr(), &mut info) })?;
            Ok(info)
        }
        Err(code) => Err(code),
    }
}

/// What a volume says about itself that decides how a save publishes: its file system type.
pub(crate) type Volume = libc::c_long;

/// The facts of the volume holding `descriptor`.
pub(crate) fn volume(descriptor: c_int) -> Result<Volume, c_int> {
    Ok(fstatfs(descriptor)?.f_type)
}

/// `exfat`, `ntfs3`, the old `ntfs`, and CIFS's two magics (`linux/magic.h` and the drivers).
const EXFAT_SUPER_MAGIC: Volume = 0x2011_BAB0;
const NTFS3_SUPER_MAGIC: Volume = 0x7366_746E;
const NTFS_SB_MAGIC: Volume = 0x5346_544E;
const CIFS_SUPER_MAGIC: Volume = 0xFF53_4D42;
const SMB2_SUPER_MAGIC: Volume = 0xFE53_4D42;

/// Whether the volume treats every user as the owner of every file: FAT, exFAT and NTFS give every
/// file the mount's owner, and a FUSE or SMB volume decides access on its own side.
pub(crate) fn ignores_ownership(volume: Volume) -> bool {
    matches!(
        volume,
        libc::MSDOS_SUPER_MAGIC
            | EXFAT_SUPER_MAGIC
            | NTFS3_SUPER_MAGIC
            | NTFS_SB_MAGIC
            | libc::FUSE_SUPER_MAGIC
            | libc::SMB_SUPER_MAGIC
            | CIFS_SUPER_MAGIC
            | SMB2_SUPER_MAGIC
    )
}

/// Whether the volume holding `path` looks names up regardless of case: FAT and exFAT do; `None`
/// when it does not say. A folder with ext4's or f2fs's per-folder case folding is not detected.
pub(crate) fn ignores_case(path: &CStr) -> Option<bool> {
    // SAFETY: `statfs` is plain old data; all zeroes is a valid value.
    let mut info: libc::statfs = unsafe { std::mem::zeroed() };
    // SAFETY: `path` is NUL-terminated and `info` is a valid, writable `statfs`.
    if unsafe { libc::statfs(path.as_ptr(), &mut info) } != 0 {
        return None;
    }
    Some(matches!(
        info.f_type,
        libc::MSDOS_SUPER_MAGIC | EXFAT_SUPER_MAGIC
    ))
}

/// Linux file systems compare names as bytes: two normalizations are two names.
pub(crate) const NAMES_IGNORE_NORMALIZATION: bool = false;

/// Linux has no `st_flags`; nothing is hidden by a flag.
pub(crate) fn file_flags(_info: &libc::stat) -> u32 {
    0
}

/// `renameat2`; `flags` is [`RENAME_SWAP`] or [`RENAME_EXCL`]. Returns 0 or the errno. A volume or
/// a kernel without the flag refuses it with EINVAL or ENOSYS, reported as ENOTSUP, which is what
/// macOS answers and what the callers handle.
pub(crate) fn renameatx(
    from_directory: c_int,
    from: &CStr,
    to_directory: c_int,
    to: &CStr,
    flags: c_uint,
) -> c_int {
    // SAFETY: both names are valid NUL-terminated strings.
    let result = unsafe {
        libc::renameat2(
            from_directory,
            from.as_ptr(),
            to_directory,
            to.as_ptr(),
            flags,
        )
    };
    if result == 0 {
        return 0;
    }
    match errno() {
        libc::EINVAL | libc::ENOSYS if flags != 0 => libc::ENOTSUP,
        code => code,
    }
}

/// The path the system has for an open descriptor now (`/proc/self/fd`). One whose last name was
/// removed, or that has no name in a folder at all, has none: ENOENT.
pub(crate) fn descriptor_path(descriptor: c_int) -> Result<PathBuf, c_int> {
    let link = std::fs::read_link(format!("/proc/self/fd/{descriptor}"))
        .map_err(|error| error.raw_os_error().unwrap_or(libc::EIO))?;
    if !link.is_absolute() || link.as_os_str().as_bytes().ends_with(b" (deleted)") {
        return Err(libc::ENOENT);
    }
    Ok(link)
}

// MARK: Extended attributes

/// A value whose size is asked first (`read` given no buffer), then read (`read` given one of
/// that size); a value that grew in between (ERANGE) is asked again.
fn sized(read: impl Fn(*mut c_void, usize) -> isize) -> Result<Vec<u8>, c_int> {
    loop {
        let size = usize::try_from(read(std::ptr::null_mut(), 0)).map_err(|_| errno())?;
        if size == 0 {
            return Ok(Vec::new());
        }
        let mut buffer = vec![0u8; size];
        match usize::try_from(read(buffer.as_mut_ptr().cast(), buffer.len())) {
            Ok(length) => {
                buffer.truncate(length);
                return Ok(buffer);
            }
            Err(_) if errno() == libc::ERANGE => {}
            Err(_) => return Err(errno()),
        }
    }
}

fn get_xattr(descriptor: c_int, name: &CStr) -> Result<Vec<u8>, c_int> {
    // SAFETY: `name` is NUL-terminated and `buffer` is writable for `size` bytes (or NULL with 0).
    sized(|buffer, size| unsafe { libc::fgetxattr(descriptor, name.as_ptr(), buffer, size) })
}

fn set_xattr(descriptor: c_int, name: &CStr, value: &[u8]) -> Result<(), c_int> {
    // SAFETY: `name` is NUL-terminated and `value` is readable for its length.
    check(unsafe {
        libc::fsetxattr(
            descriptor,
            name.as_ptr(),
            value.as_ptr().cast::<c_void>(),
            value.len(),
            0,
        )
    })
}

/// The original's `user.` extended attributes onto the staged file. The other namespaces are not
/// the user's: `security.` is the system's labels and capabilities, `trusted.` is root's, and
/// `system.` holds the ACLs, which [`copy_acl`] copies. A volume without extended attributes
/// answers ENOTSUP and has none to keep.
pub(crate) fn copy_xattrs(original: c_int, staged: c_int) -> Result<(), c_int> {
    // SAFETY: `buffer` is writable for `size` bytes (or NULL with 0).
    let names =
        match sized(|buffer, size| unsafe { libc::flistxattr(original, buffer.cast(), size) }) {
            Err(libc::ENOTSUP) => return Ok(()),
            names => names?,
        };
    for name in names
        .split(|byte| *byte == 0)
        .filter(|name| name.starts_with(b"user."))
    {
        let name = c_bytes(name)?;
        match get_xattr(original, &name) {
            // Removed since it was listed.
            Err(libc::ENODATA) => {}
            value => set_xattr(staged, &name, &value?)?,
        }
    }
    Ok(())
}

/// Linux has no hidden or no-dump file flags to keep.
pub(crate) fn copy_file_flags(_info: &libc::stat, _staged: c_int) -> Result<(), c_int> {
    Ok(())
}

/// Linux records a creation date (`statx`'s birth time) but takes none: the staged file keeps its
/// own.
pub(crate) fn copy_creation_date(_info: &libc::stat, _staged: c_int) {}

// MARK: ACLs (POSIX, as the `system.posix_acl_*` attributes)

const ACL_ACCESS: &CStr = c"system.posix_acl_access";
const ACL_DEFAULT: &CStr = c"system.posix_acl_default";

/// An empty ACL needs no value on Linux: clearing removes the attributes.
pub(crate) type Acl = ();

/// The real clear: removes the access ACL, and a folder's default ACL, which every new item in it
/// would inherit. 0 or the errno; an item with neither is already clear.
pub(crate) fn set_acl_fd(descriptor: c_int, _empty: Acl) -> c_int {
    for name in [ACL_ACCESS, ACL_DEFAULT] {
        // SAFETY: `name` is a NUL-terminated static string.
        if unsafe { libc::fremovexattr(descriptor, name.as_ptr()) } != 0 {
            let code = errno();
            if code != libc::ENODATA {
                return code;
            }
        }
    }
    0
}

/// The access ACL [`copy_acl`] put on the staged file, as read from its source; none when the
/// source had none.
#[derive(Default)]
pub(crate) struct CopiedAcl(Option<Vec<u8>>);

/// `descriptor`'s access ACL as stored; none when it has none (ENODATA) or the volume has no ACLs
/// (ENOTSUP).
fn access_acl(descriptor: c_int) -> Result<Option<Vec<u8>>, c_int> {
    match get_xattr(descriptor, ACL_ACCESS) {
        Err(libc::ENODATA | libc::ENOTSUP) => Ok(None),
        acl => acl.map(Some),
    }
}

/// Puts `original`'s access ACL on `staged`, and returns it for [`still_holds`]. A POSIX ACL
/// carries the owner, group-class and other bits with it, so the staged file's own mode is put
/// back at once: it stays as private as it was until its permissions are set.
pub(crate) fn copy_acl(original: c_int, staged: c_int) -> Result<CopiedAcl, c_int> {
    let Some(acl) = access_acl(original)? else {
        return Ok(CopiedAcl(None));
    };
    let mode = fstat(staged)?.st_mode & 0o7777;
    set_xattr(staged, ACL_ACCESS, &acl)?;
    // SAFETY: `fchmod` takes no pointer; `staged` is the caller's open descriptor.
    check(unsafe { libc::fchmod(staged, mode) })?;
    Ok(CopiedAcl(Some(acl)))
}

/// Whether `source` still has `used`'s mode, owner and group, and the access ACL `copied` read
/// from it. A POSIX ACL and the mode share the group-class bits (its mask), so a source changed
/// between the stat and the ACL read would publish a mask and group bits it never held together:
/// one could unmask a named entry, or give the owning group access the ACL kept from it.
pub(crate) fn still_holds(
    source: c_int,
    used: &libc::stat,
    copied: &CopiedAcl,
) -> Result<bool, c_int> {
    let now = fstat(source)?;
    let acl = access_acl(source)?;
    Ok(agrees(&now, acl.as_deref(), used, copied.0.as_deref()))
}

/// [`still_holds`]'s test, on what it read: `now` and `now_acl` from the source, `used` and
/// `copied` from staging. The mode and the ACL come from two reads, so a source changed between
/// them can match each one; the copied ACL must also carry `used`'s own bits, which the kernel
/// keeps equal on any single state of the file (Sol, U5 third pass).
pub(crate) fn agrees(
    now: &libc::stat,
    now_acl: Option<&[u8]>,
    used: &libc::stat,
    copied: Option<&[u8]>,
) -> bool {
    (now.st_mode ^ used.st_mode) & 0o7777 == 0
        && now.st_uid == used.st_uid
        && now.st_gid == used.st_gid
        && now_acl == copied
        && copied.is_none_or(|acl| mode_bits(acl) == Some(used.st_mode & 0o777))
}

/// The owner, group-class and other bits a stored access ACL (`posix_acl_xattr.h`: a version 2
/// header, then 8-byte `tag, perm, id` entries) gives the mode. The group class is the mask, or the
/// owning group where there is no mask. None for a value that is not such a list.
fn mode_bits(acl: &[u8]) -> Option<u32> {
    const USER_OBJ: u16 = 0x01;
    const GROUP_OBJ: u16 = 0x04;
    const MASK: u16 = 0x10;
    const OTHER: u16 = 0x20;
    let (header, entries) = acl.split_first_chunk::<4>()?;
    let (entries, rest) = entries.as_chunks::<8>();
    if u32::from_le_bytes(*header) != 2 || !rest.is_empty() {
        return None;
    }
    let (mut owner, mut group, mut mask, mut other) = (None, None, None, None);
    for entry in entries {
        let perm = Some(u32::from(u16::from_le_bytes([entry[2], entry[3]]) & 0o7));
        match u16::from_le_bytes([entry[0], entry[1]]) {
            USER_OBJ => owner = perm,
            GROUP_OBJ => group = perm,
            MASK => mask = perm,
            OTHER => other = perm,
            _ => {}
        }
    }
    Some((owner? << 6) | (mask.or(group)? << 3) | other?)
}

/// Drops every ACL entry `descriptor` inherited or was given, through `set_acl` (the real one is
/// [`set_acl_fd`]). A volume without ACLs (ENOTSUP) has none to drop; any other failure is the
/// errno.
pub(crate) fn clear_acl(
    descriptor: c_int,
    set_acl: &dyn Fn(c_int, Acl) -> c_int,
) -> Result<(), c_int> {
    match set_acl(descriptor, ()) {
        0 | libc::ENOTSUP => Ok(()),
        code => Err(code),
    }
}

fn get_xattr_or_path(descriptor: c_int, name: &CStr) -> Result<Vec<u8>, c_int> {
    match get_xattr(descriptor, name) {
        Err(libc::EBADF) => {
            let path = proc_fd_path(descriptor)?;
            // SAFETY: `path` and `name` are NUL-terminated; `buffer` is writable for `size` bytes.
            sized(|buffer, size| unsafe {
                libc::getxattr(path.as_ptr(), name.as_ptr(), buffer.cast(), size)
            })
        }
        other => other,
    }
}

/// Whether `descriptor` carries a POSIX access ACL whose group/other mask could grant access
/// beyond owner-only mode bits, or a default ACL that new entries would inherit.
pub(crate) fn has_allow_acl(descriptor: c_int) -> Result<bool, c_int> {
    match get_xattr_or_path(descriptor, ACL_ACCESS) {
        Ok(acl) if mode_bits(&acl).is_none_or(|bits| bits & 0o077 != 0) => return Ok(true),
        Ok(_) | Err(libc::ENODATA | libc::ENOTSUP) => {}
        Err(code) => return Err(code),
    }
    match get_xattr_or_path(descriptor, ACL_DEFAULT) {
        Ok(_) => Ok(true),
        Err(libc::ENODATA | libc::ENOTSUP) => Ok(false),
        Err(code) => Err(code),
    }
}

/// Narrows `descriptor` to `mode` first (which also narrows any POSIX ACL mask immediately, so
/// group access can never widen transiently) and then clears any access or default ACL.
pub(crate) fn make_private(descriptor: c_int, mode: libc::mode_t) -> Result<(), c_int> {
    // SAFETY: `fchmod` takes no pointer; `descriptor` is the caller's open descriptor, borrowed
    // for the call, and a stale one fails with EBADF, which `check` returns.
    check(unsafe { libc::fchmod(descriptor, mode) })?;
    clear_acl(descriptor, &set_acl_fd)
}

// MARK: Volume capacity

/// The space this user may still write on the volume holding `directory` (`statvfs`). Linux has no
/// "important usage" figure, so only the plain one is given.
pub(crate) fn volume_capacity(directory: &Path) -> (Option<i64>, Option<i64>) {
    let Ok(path) = c_path(directory) else {
        return (None, None);
    };
    // SAFETY: `statvfs` is plain old data; all zeroes is a valid value.
    let mut info: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `path` is NUL-terminated and `info` is a valid, writable `statvfs`.
    if unsafe { libc::statvfs(path.as_ptr(), &mut info) } != 0 {
        return (None, None);
    }
    let bytes = info.f_bavail.saturating_mul(info.f_frsize);
    (None, Some(i64::try_from(bytes).unwrap_or(i64::MAX)))
}
