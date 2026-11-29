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
use std::path::Path;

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
