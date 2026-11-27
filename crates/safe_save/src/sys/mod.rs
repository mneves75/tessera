//! The system calls the writer makes, as small safe wrappers. Every failure is the errno the call
//! set, read at once.
//!
//! What macOS and Linux do differently sits in one file per system under the same names: the open
//! flags, the exchange and exclusive renames, a descriptor's path, ACLs, the volume's facts and
//! free space, and the metadata a save keeps. Everything here is the same on both.

use std::ffi::{CStr, CString, c_char, c_int};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub(crate) use macos::*;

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
        Fd::open_at(libc::AT_FDCWD, path, flags, 0)
    }

    /// `openat`, with `mode` for an `O_CREAT`. Every descriptor the writer opens comes from here,
    /// so [`O_NOFOLLOW_ANY`] holds on each system.
    pub(crate) fn open_at(
        directory: c_int,
        name: &CStr,
        flags: c_int,
        mode: libc::mode_t,
    ) -> Result<Fd, c_int> {
        let descriptor = openat(directory, name, flags, mode);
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

/// A random name part in the shape of a version 4 UUID, uppercase, as Foundation prints one; the
/// errno when the system's random source fails.
pub(crate) fn random_uuid() -> Result<String, c_int> {
    let mut bytes = [0u8; 16];
    random_bytes(&mut bytes)?;
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|byte| format!("{byte:02X}")).collect();
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    ))
}

/// `fchmod` of `descriptor` to `mode`, then [`clear_acl`]: only the owner reads it, whatever the
/// umask or an inheritable ACL above.
pub(crate) fn make_private(descriptor: c_int, mode: libc::mode_t) -> Result<(), c_int> {
    // SAFETY: `fchmod` takes no pointer; `descriptor` is the caller's open descriptor, borrowed
    // for the call, and a stale one fails with EBADF, which `check` returns.
    check(unsafe { libc::fchmod(descriptor, mode) })?;
    clear_acl(descriptor, &set_acl_fd)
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
