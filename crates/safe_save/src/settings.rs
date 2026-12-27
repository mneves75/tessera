//! The settings door (owner decision, 2026-11-17: one settings door; links are refused): every
//! read, write, seed, listing and folder creation in Tessera's settings folder goes through a
//! [`Root`]. Documented in docs/spec/03-editing.md, "The settings door".
//!
//! The folder is opened once, walking down from `/` one name at a time, each opened
//! `O_NOFOLLOW_ANY` and a missing one made with `mkdirat` in its parent's descriptor, and the
//! descriptor is kept. Every later operation is relative to it, so the folder is never resolved
//! by path again: swapping it or a folder above it for a link changes nothing the door does.
//! Inside it, every path is plain names opened `O_NOFOLLOW_ANY`, so a link anywhere on the way is
//! refused (ELOOP), and bytes go in only by renaming a new file of the door's own over the name,
//! which replaces the entry and never follows it.

use std::ffi::{CStr, CString, OsStr, OsString};
use std::io::{Read as _, Write as _};
use std::os::unix::ffi::OsStrExt as _;
use std::path::{Component, Path, PathBuf};

use libc::c_int;

use crate::NodeIdentity;
use crate::sys::{self, Fd};

/// The stand-in errno a rename gives when the staged file was replaced ([`Error::Replaced`]).
const REPLACED: c_int = -1;

/// How the door opens a folder: never through a link, anywhere on the way.
const FOLDER: c_int = libc::O_RDONLY | libc::O_DIRECTORY | sys::O_NOFOLLOW_ANY | libc::O_CLOEXEC;

/// Why a settings operation was refused. Every one leaves the settings folder as it was.
#[derive(thiserror::Error, Debug)]
pub enum Error {
    /// The entry, or a folder on the way to it, is a link (symbolic, or a hard link to a file
    /// that has another name): links in the settings folder are refused.
    #[error("“{}” is a link, and the settings folder takes no links.", .0.display())]
    Link(PathBuf),
    /// The entry is not a regular file (or, for a folder, not a folder): a FIFO, a device, a
    /// folder where a file belongs.
    #[error("“{}” is not a regular file.", .0.display())]
    NotAFile(PathBuf),
    /// The file holds more than the limit the read was given.
    #[error("“{}” is too large: more than {limit} bytes.", path.display())]
    TooLarge { path: PathBuf, limit: usize },
    /// Another program replaced the door's staged file while it was being written: nothing it
    /// staged was put in place, and the entry at the name may be that program's.
    #[error("“{}” was replaced while it was being written, so it was not saved.", .0.display())]
    Replaced(PathBuf),
    /// A relative path that is not plain names under the settings folder (`..`, absolute, empty).
    #[error("“{}” is not a name inside the settings folder.", .0.display())]
    Name(PathBuf),
    #[error("“{}”: {source}", path.display())]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
}

impl Error {
    /// Whether the entry (or a folder on the way to it) does not exist.
    pub fn is_not_found(&self) -> bool {
        matches!(self, Error::Io { source, .. } if source.kind() == std::io::ErrorKind::NotFound)
    }

    fn io(path: &Path, source: std::io::Error) -> Error {
        Error::Io {
            path: path.to_owned(),
            source,
        }
    }

    /// A failed call's errno: ELOOP, which `O_NOFOLLOW_ANY` gives for a link, is [`Error::Link`],
    /// and [`REPLACED`] is [`Error::Replaced`].
    fn code(path: &Path, code: c_int) -> Error {
        match code {
            libc::ELOOP => Error::Link(path.to_owned()),
            REPLACED => Error::Replaced(path.to_owned()),
            _ => Error::io(path, std::io::Error::from_raw_os_error(code)),
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// A folder's regular files, by name, and the links it holds, which are skipped.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Listing {
    pub files: Vec<OsString>,
    pub links: Vec<OsString>,
}

/// What a seed did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seeded {
    /// No entry was there; the bytes are.
    Written,
    /// An entry was there, or appeared before the bytes went in; it is kept as it was.
    Kept,
}

/// A file the user picked from outside the settings folder (an import), read once.
#[derive(Debug)]
pub struct Source {
    pub bytes: Vec<u8>,
    stamp: FileStamp,
    names: libc::nlink_t,
}

/// The identity and revision of a single-link settings file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileStamp {
    node: NodeIdentity,
    modified: (i64, i64),
    changed: (i64, i64),
    size: i64,
}

impl FileStamp {
    fn of(info: &libc::stat) -> Self {
        Self {
            node: NodeIdentity::of(info),
            modified: (info.st_mtime, info.st_mtime_nsec),
            changed: (info.st_ctime, info.st_ctime_nsec),
            size: info.st_size,
        }
    }

    /// The modification time in seconds since the Unix epoch.
    pub fn modified(self) -> i64 {
        self.modified.0
    }
}

/// The settings folder, open for the app's lifetime.
#[derive(Debug)]
pub struct Root {
    path: PathBuf,
    fd: Fd,
}

impl Root {
    /// The settings folder at `path`, an absolute path with no link on it, made one folder at a
    /// time when missing. A link anywhere on the path is refused.
    pub fn open(path: &Path) -> Result<Root> {
        at(Step::Open, Path::new(""));
        let refused = |code| Error::code(path, code);
        let mut parts = path.components();
        if parts.next() != Some(Component::RootDir) {
            return Err(Error::Name(path.to_owned()));
        }
        let mut fd = Fd::open(c"/", FOLDER).map_err(refused)?;
        for part in parts {
            let Component::Normal(name) = part else {
                return Err(Error::Name(path.to_owned()));
            };
            let name = sys::c_bytes(name.as_bytes()).map_err(refused)?;
            fd = match Fd::open_at(fd.raw(), &name, FOLDER, 0) {
                Err(libc::ENOENT) => {
                    make_dir(&fd, &name).map_err(refused)?;
                    Fd::open_at(fd.raw(), &name, FOLDER, 0)
                }
                opened => opened,
            }
            .map_err(refused)?;
        }
        Ok(Root {
            path: path.to_owned(),
            fd,
        })
    }

    /// The folder's path, for messages and for opening it in the Finder; never for an operation.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The folder's device and inode, from its own descriptor.
    pub fn identity(&self) -> Result<(u64, u64)> {
        let info = sys::fstat(self.fd.raw()).map_err(|code| Error::code(&self.path, code))?;
        Ok((info.st_dev as u64, info.st_ino))
    }

    /// The device and inode of the entry `rel`, never followed.
    pub fn identity_of(&self, rel: &Path) -> Result<(u64, u64)> {
        let path = self.path.join(rel);
        let (folder, name) = self.folder_of(rel)?;
        let info = sys::lstat_at(folder.raw(), &name).map_err(|code| Error::code(&path, code))?;
        Ok((info.st_dev as u64, info.st_ino))
    }

    /// The bytes of the regular file `rel`, at most `limit` of them. It is opened without
    /// waiting (a FIFO would wait for a writer) and its own descriptor decides: anything but a
    /// regular file with one name is refused before a byte is read.
    pub fn read(&self, rel: &Path, limit: usize) -> Result<Vec<u8>> {
        Ok(self.read_entry(rel, limit)?.bytes)
    }

    /// The file's bytes and the revision observed on the same descriptor.
    pub fn read_with_stamp(&self, rel: &Path, limit: usize) -> Result<(Vec<u8>, FileStamp)> {
        let source = self.read_entry(rel, limit)?;
        Ok((source.bytes, source.stamp))
    }

    /// The identity and revision of a regular file, observed without following its name.
    pub fn file_stamp(&self, rel: &Path) -> Result<FileStamp> {
        let path = self.path.join(rel);
        let (folder, name) = self.folder_of(rel)?;
        let info = sys::lstat_at(folder.raw(), &name).map_err(|code| Error::code(&path, code))?;
        if info.st_mode & libc::S_IFMT != libc::S_IFREG || info.st_nlink != 1 {
            return Err(Error::NotAFile(path));
        }
        Ok(FileStamp::of(&info))
    }

    /// [`Root::read`], with the file's identity.
    fn read_entry(&self, rel: &Path, limit: usize) -> Result<Source> {
        let path = self.path.join(rel);
        let c_rel = plain(rel)?;
        at(Step::Open, rel);
        let source = read_regular(self.fd.raw(), &c_rel, limit, &path, rel)?;
        if source.names > 1 {
            return Err(Error::Link(path));
        }
        Ok(source)
    }

    /// The file the user picked to import, at most `limit` bytes. The picked path is resolved
    /// once (`realpath`, links on it followed: `/tmp` and `/var` are links on macOS), and that is
    /// the file the user chose. One in the settings folder is then read through the door, as
    /// [`Root::read`] reads it. One outside is opened `O_NOFOLLOW_ANY | O_NONBLOCK` and judged by
    /// its descriptor's `fstat`, so nothing swapped in after the pick redirects the read.
    pub fn read_source(&self, path: &Path, limit: usize) -> Result<Source> {
        let real = std::fs::canonicalize(path).map_err(|error| Error::io(path, error))?;
        at(Step::Open, &real);
        if let Ok(rel) = real.strip_prefix(&self.path) {
            return self.read_entry(rel, limit);
        }
        let c_path = sys::c_path(&real).map_err(|_| Error::Name(real.clone()))?;
        read_regular(libc::AT_FDCWD, &c_path, limit, &real, &real)
    }

    /// The regular files of the folder `rel`, by name; links in it are skipped and named in
    /// `links`, anything else (folders, FIFOs) skipped.
    pub fn list(&self, rel: &Path) -> Result<Listing> {
        self.list_folder(&plain(rel)?, rel)
    }

    /// [`Root::list`] of the door's own folder, through its descriptor.
    pub fn list_own(&self) -> Result<Listing> {
        self.list_folder(c".", Path::new(""))
    }

    /// Verifies that the retained settings-root descriptor `self.fd` and every ancestor directory
    /// from `/` down to its kernel `F_GETPATH` are owned by root or the effective user, not group-
    /// or world-writable, and carry no extended ACL entries, and that `self.fd` itself is owned by
    /// the effective user.
    fn verify_locked(&self) -> Result<()> {
        let refused = |code| Error::code(&self.path, code);
        let root_info = sys::fstat(self.fd.raw()).map_err(refused)?;
        if !sys::fd_owned_no_other_write(self.fd.raw(), false, false).map_err(refused)? {
            return Err(refused(libc::EACCES));
        }
        let real = sys::descriptor_path(self.fd.raw()).map_err(refused)?;
        let leaf = sys::verify_locked_dir_chain(&real, false).map_err(refused)?;
        let leaf_info = sys::fstat(leaf.raw()).map_err(refused)?;
        if NodeIdentity::of(&leaf_info) != NodeIdentity::of(&root_info) {
            return Err(refused(libc::EACCES));
        }
        Ok(())
    }

    /// Lists regular single-link executable files inside `subdir` directly through `self.fd`,
    /// requiring owner-only write permissions and no extended ACLs on the settings root, all its
    /// ancestors, `subdir`, and each listed file.
    pub fn list_verified_executables(&self, subdir: &OsStr) -> Result<Vec<OsString>> {
        let rel = Path::new(subdir);
        let c_sub = single_name(rel)?;
        self.verify_locked()?;
        let sub_path = self.path.join(rel);
        let refused = |code| Error::code(&sub_path, code);
        let folder = Fd::open_at(self.fd.raw(), &c_sub, FOLDER, 0).map_err(refused)?;
        if !sys::fd_owned_no_other_write(folder.raw(), false, false).map_err(refused)? {
            return Err(refused(libc::EACCES));
        }
        let entries = sys::names(folder.raw()).map_err(refused)?;
        let mut out = Vec::new();
        for raw_name in entries {
            let Ok(c_name) = sys::c_bytes(&raw_name) else {
                continue;
            };
            let Ok(fd) = Fd::open_at(
                folder.raw(),
                &c_name,
                libc::O_RDONLY | libc::O_NONBLOCK | sys::O_NOFOLLOW_ANY | libc::O_CLOEXEC,
                0,
            ) else {
                continue;
            };
            let Ok(info) = sys::fstat(fd.raw()) else {
                continue;
            };
            if info.st_mode & libc::S_IFMT == libc::S_IFREG
                && info.st_nlink == 1
                && (info.st_mode & 0o111) != 0
                && sys::fd_owned_no_other_write(fd.raw(), false, false).unwrap_or(false)
            {
                out.push(OsStr::from_bytes(&raw_name).to_os_string());
            }
        }
        out.sort();
        Ok(out)
    }

    /// Reads the exact bytes of an executable regular file `subdir/name` directly through `self.fd`
    /// after verifying ownership, non-group/world-writable permissions, and absence of extended
    /// ACLs on the settings root, all its ancestors, `subdir`, and the opened file descriptor.
    pub fn read_verified_executable(
        &self,
        subdir: &OsStr,
        name: &OsStr,
        limit: usize,
    ) -> Result<Vec<u8>> {
        let sub_rel = Path::new(subdir);
        let name_rel = Path::new(name);
        let c_sub = single_name(sub_rel)?;
        let c_name = single_name(name_rel)?;
        self.verify_locked()?;
        let sub_path = self.path.join(sub_rel);
        let folder = Fd::open_at(self.fd.raw(), &c_sub, FOLDER, 0)
            .map_err(|code| Error::code(&sub_path, code))?;
        if !sys::fd_owned_no_other_write(folder.raw(), false, false)
            .map_err(|code| Error::code(&sub_path, code))?
        {
            return Err(Error::code(&sub_path, libc::EACCES));
        }
        let file_path = sub_path.join(name_rel);
        let fd = Fd::open_at(
            folder.raw(),
            &c_name,
            libc::O_RDONLY | libc::O_NONBLOCK | sys::O_NOFOLLOW_ANY | libc::O_CLOEXEC,
            0,
        )
        .map_err(|code| Error::code(&file_path, code))?;
        let info = sys::fstat(fd.raw()).map_err(|code| Error::code(&file_path, code))?;
        if info.st_mode & libc::S_IFMT != libc::S_IFREG {
            return Err(Error::NotAFile(file_path));
        }
        if info.st_nlink != 1 {
            return Err(Error::Link(file_path));
        }
        if (info.st_mode & 0o111) == 0
            || !sys::fd_owned_no_other_write(fd.raw(), false, false)
                .map_err(|code| Error::code(&file_path, code))?
        {
            return Err(Error::code(&file_path, libc::EACCES));
        }
        bounded(fd.into_file(), limit, &file_path)
    }

    fn list_folder(&self, c_rel: &CStr, rel: &Path) -> Result<Listing> {
        let path = self.path.join(rel);
        let refused = |code| Error::code(&path, code);
        at(Step::Open, rel);
        let folder = Fd::open_at(self.fd.raw(), c_rel, FOLDER, 0).map_err(refused)?;
        let names = sys::names(folder.raw()).map_err(refused)?;
        let mut found = Listing::default();
        for raw_name in names {
            let Ok(name) = sys::c_bytes(&raw_name) else {
                continue;
            };
            at(Step::Check, rel);
            let Ok(info) = sys::lstat_at(folder.raw(), &name) else {
                continue;
            };
            let name = OsStr::from_bytes(&raw_name).to_os_string();
            match info.st_mode & libc::S_IFMT {
                libc::S_IFREG if info.st_nlink == 1 => found.files.push(name),
                libc::S_IFREG | libc::S_IFLNK => found.links.push(name),
                _ => {}
            }
        }
        found.files.sort();
        found.links.sort();
        Ok(found)
    }

    /// `bytes` as the file `rel` only if the entry still has the observed revision `stamp`.
    /// Returns `Ok(true)` if the write published, `Ok(false)` if `rel` was missing or changed
    /// since `stamp` (leaving whatever is on disk untouched), or an error for links, non-files,
    /// or I/O failures.
    pub fn write_observed(&self, rel: &Path, bytes: &[u8], stamp: FileStamp) -> Result<bool> {
        let path = self.path.join(rel);
        let refused = |code| Error::code(&path, code);
        let (folder, name) = self.folder_of(rel)?;
        let _lock = FolderLock::acquire(&folder).map_err(refused)?;
        let staged = Staged::new(&folder, bytes, &path, rel, false)?;
        at(Step::Check, rel);
        match sys::lstat_at(folder.raw(), &name) {
            Err(libc::ENOENT) => return Ok(false),
            Err(code) => return Err(refused(code)),
            Ok(info) => match info.st_mode & libc::S_IFMT {
                libc::S_IFREG => {
                    if info.st_nlink != 1 || FileStamp::of(&info) != stamp {
                        return Ok(false);
                    }
                    // The destination's explicit ACL, from its own descriptor, never followed.
                    let original = Fd::open_at(
                        folder.raw(),
                        &name,
                        libc::O_RDONLY | libc::O_NONBLOCK | sys::O_NOFOLLOW_ANY | libc::O_CLOEXEC,
                        0,
                    )
                    .map_err(refused)?;
                    sys::copy_acl(original.raw(), staged.fd.raw()).map_err(refused)?;
                    staged.chmod(info.st_mode & 0o777).map_err(refused)?;
                }
                libc::S_IFLNK => return Err(Error::Link(path)),
                _ => return Err(Error::NotAFile(path)),
            },
        }
        at(Step::Rename, rel);
        staged.rename_observed(&name, stamp, rel).map_err(refused)
    }

    /// `bytes` as the file `rel`: a new file of the door's own in the same folder, written and
    /// synced, renamed over the name. An entry there that is a link, a folder or anything but a
    /// regular file is refused; a regular one gives the new file its permission bits.
    pub fn write(&self, rel: &Path, bytes: &[u8]) -> Result<()> {
        self.write_mode(rel, bytes, false)
    }

    /// [`Root::write`] for a file only its owner may read (a snapshot's payload, `session.xml`,
    /// MAC-REST-1): the new file is set to `0600` with an empty ACL on its descriptor, whatever
    /// was there, the umask or an inheritable ACL above.
    pub fn write_private(&self, rel: &Path, bytes: &[u8]) -> Result<()> {
        self.write_mode(rel, bytes, true)
    }

    fn write_mode(&self, rel: &Path, bytes: &[u8], private: bool) -> Result<()> {
        let path = self.path.join(rel);
        let refused = |code| Error::code(&path, code);
        let (folder, name) = self.folder_of(rel)?;
        let _lock = FolderLock::acquire(&folder).map_err(refused)?;
        let staged = Staged::new(&folder, bytes, &path, rel, private)?;
        at(Step::Check, rel);
        match sys::lstat_at(folder.raw(), &name) {
            // The staged file was made private before its first byte.
            Err(libc::ENOENT) if private => Ok(()),
            Err(libc::ENOENT) => staged.chmod(create_mode(&folder).map_err(refused)?),
            Err(code) => return Err(refused(code)),
            Ok(info) => match info.st_mode & libc::S_IFMT {
                libc::S_IFREG if private => Ok(()),
                libc::S_IFREG => {
                    // The destination's explicit ACL, from its own descriptor, never followed.
                    let original = Fd::open_at(
                        folder.raw(),
                        &name,
                        libc::O_RDONLY | libc::O_NONBLOCK | sys::O_NOFOLLOW_ANY | libc::O_CLOEXEC,
                        0,
                    )
                    .map_err(refused)?;
                    sys::copy_acl(original.raw(), staged.fd.raw()).map_err(refused)?;
                    staged.chmod(info.st_mode & 0o777)
                }
                libc::S_IFLNK => return Err(Error::Link(path)),
                _ => return Err(Error::NotAFile(path)),
            },
        }
        .map_err(refused)?;
        at(Step::Rename, rel);
        staged.rename(&name, 0).map_err(refused)
    }

    /// `bytes` as the file `rel` only when no entry is there: the new file goes in with an
    /// exclusive rename, so an entry that appears meanwhile, of any kind, is kept.
    pub fn seed(&self, rel: &Path, bytes: &[u8]) -> Result<Seeded> {
        self.seed_mode(rel, bytes, Mode::Plain)
    }

    /// [`Root::seed`] for a file only its owner may read: it goes in at `0600` with an empty
    /// ACL, as [`Root::write_private`] writes.
    pub fn seed_private(&self, rel: &Path, bytes: &[u8]) -> Result<Seeded> {
        self.seed_mode(rel, bytes, Mode::Private)
    }

    /// [`Root::seed`] for a program (an imported plugin's, PLUG-DIR-1): the create mode with
    /// execute added wherever it reads.
    pub fn seed_executable(&self, rel: &Path, bytes: &[u8]) -> Result<Seeded> {
        self.seed_mode(rel, bytes, Mode::Executable)
    }

    fn seed_mode(&self, rel: &Path, bytes: &[u8], kind: Mode) -> Result<Seeded> {
        let path = self.path.join(rel);
        let (folder, name) = self.folder_of(rel)?;
        let private = kind == Mode::Private;
        let staged = Staged::new(&folder, bytes, &path, rel, private)?;
        // A private file was made private before its first byte.
        if !private {
            let mut mode = create_mode(&folder).map_err(|code| Error::code(&path, code))?;
            if kind == Mode::Executable {
                mode |= (mode & 0o444) >> 2;
            }
            staged
                .chmod(mode)
                .map_err(|code| Error::code(&path, code))?;
        }
        at(Step::Rename, rel);
        match staged.rename(&name, sys::RENAME_EXCL) {
            Ok(()) => Ok(Seeded::Written),
            Err(libc::EEXIST) => Ok(Seeded::Kept),
            Err(code) => Err(Error::code(&path, code)),
        }
    }

    /// Makes the folder `rel` in its folder's descriptor; whether it was missing. A link there is
    /// refused, as is an entry that is not a folder.
    pub fn create_dir(&self, rel: &Path) -> Result<bool> {
        let path = self.path.join(rel);
        let (folder, name) = self.folder_of(rel)?;
        match make_dir(&folder, &name) {
            Ok(()) => Ok(true),
            Err(libc::EEXIST) => match sys::lstat_at(folder.raw(), &name) {
                Ok(info) if info.st_mode & libc::S_IFMT == libc::S_IFDIR => Ok(false),
                Ok(info) if info.st_mode & libc::S_IFMT == libc::S_IFLNK => Err(Error::Link(path)),
                Ok(_) => Err(Error::NotAFile(path)),
                Err(code) => Err(Error::code(&path, code)),
            },
            Err(code) => Err(Error::code(&path, code)),
        }
    }

    /// The folder `rel`, made when missing, as a door of its own for only its owner
    /// (MAC-REST-1): opened once without following, then `0700` with an empty ACL set on that
    /// descriptor, whatever the umask, an earlier run or an inheritable ACL above gave it. A
    /// missing one is made in a [`Room`], made private there and renamed in, so no other user can
    /// reach it at any point. Every operation of the returned door is relative to that
    /// descriptor, so a folder put at `rel` later receives nothing. A link there is refused and its
    /// target keeps its mode.
    pub fn open_private_dir(&self, rel: &Path) -> Result<Root> {
        let path = self.path.join(rel);
        let refused = |code| Error::code(&path, code);
        let (folder, name) = self.folder_of(rel)?;
        if matches!(sys::lstat_at(folder.raw(), &name), Err(libc::ENOENT)) {
            make_private_dir(&folder, &name, rel).map_err(refused)?;
        }
        let opened = match Fd::open_at(folder.raw(), &name, FOLDER, 0) {
            Err(libc::ENOTDIR) => return Err(Error::NotAFile(path)),
            opened => opened.map_err(refused)?,
        };
        at(Step::Check, rel);
        sys::make_private(opened.raw(), 0o700).map_err(refused)?;
        Ok(Root { path, fd: opened })
    }

    /// Removes the entry `rel` when it is a file or a link, never following it: a link goes and
    /// its target stays. Whether there was one; a folder there is refused.
    pub fn remove(&self, rel: &Path) -> Result<bool> {
        self.remove_entry(rel, None)
    }

    /// Removes a regular file only if the entry still has the observed revision at the
    /// descriptor-relative check. Intended for retiring records in a private settings folder.
    pub fn remove_observed(&self, rel: &Path, stamp: FileStamp) -> Result<bool> {
        self.remove_entry(rel, Some(stamp))
    }

    fn remove_entry(&self, rel: &Path, observed: Option<FileStamp>) -> Result<bool> {
        let path = self.path.join(rel);
        let (folder, name) = self.folder_of(rel)?;
        at(Step::Check, rel);
        match sys::lstat_at(folder.raw(), &name) {
            Err(libc::ENOENT) => return Ok(false),
            Err(code) => return Err(Error::code(&path, code)),
            Ok(info)
                if observed.is_some_and(|stamp| {
                    info.st_mode & libc::S_IFMT != libc::S_IFREG
                        || info.st_nlink != 1
                        || FileStamp::of(&info) != stamp
                }) =>
            {
                return Ok(false);
            }
            Ok(info) if info.st_mode & libc::S_IFMT == libc::S_IFDIR => {
                return Err(Error::NotAFile(path));
            }
            Ok(_) => {}
        }
        at(Step::Rename, rel);
        // SAFETY: `folder` is open and owned for the call and `name` is a NUL-terminated string
        // that outlives it; without
        // `AT_REMOVEDIR` a folder raced in is refused (EPERM), never removed.
        match sys::check(unsafe { libc::unlinkat(folder.raw(), name.as_ptr(), 0) }) {
            Ok(()) => Ok(true),
            Err(libc::ENOENT) => Ok(false),
            Err(code) => Err(Error::code(&path, code)),
        }
    }

    /// Renames the regular file `from` to `to`, both in the settings folder, replacing an entry at
    /// `to` and following neither. A link or anything but a regular file at `from` is refused.
    pub fn rename(&self, from: &Path, to: &Path) -> Result<()> {
        let path = self.path.join(from);
        let refused = |code| Error::code(&path, code);
        let (from_folder, from_name) = self.folder_of(from)?;
        let (to_folder, to_name) = self.folder_of(to)?;
        at(Step::Check, from);
        let info = sys::lstat_at(from_folder.raw(), &from_name).map_err(refused)?;
        match info.st_mode & libc::S_IFMT {
            libc::S_IFREG => {}
            libc::S_IFLNK => return Err(Error::Link(path)),
            _ => return Err(Error::NotAFile(path)),
        }
        at(Step::Rename, from);
        let code = sys::renameatx(from_folder.raw(), &from_name, to_folder.raw(), &to_name, 0);
        if code != 0 {
            return Err(refused(code));
        }
        // SAFETY: `to_folder` is the destination folder's descriptor, open and owned until it
        // drops at the end of this function; `fsync` takes no pointer. It makes the rename durable.
        unsafe { libc::fsync(to_folder.raw()) };
        Ok(())
    }

    /// Whether the entry `rel`, not followed, is the very file `source` was read from.
    pub fn holds(&self, rel: &Path, source: &Source) -> bool {
        let Ok((folder, name)) = self.folder_of(rel) else {
            return false;
        };
        // A hard link is no shortcut, as reads refuse one: the import then copies the bytes in
        // under a name of the folder's own.
        sys::lstat_at(folder.raw(), &name).is_ok_and(|info| {
            info.st_mode & libc::S_IFMT == libc::S_IFREG
                && info.st_nlink == 1
                && NodeIdentity::of(&info) == source.stamp.node
        })
    }

    /// The folder `rel` is in, opened without following, and its last name.
    fn folder_of(&self, rel: &Path) -> Result<(Fd, CString)> {
        plain(rel)?;
        let path = self.path.join(rel);
        let refused = |code| Error::code(&path, code);
        at(Step::Open, rel);
        let parent = rel.parent().filter(|parent| !parent.as_os_str().is_empty());
        let folder = match parent {
            Some(parent) => Fd::open_at(self.fd.raw(), &plain(parent)?, FOLDER, 0),
            None => Fd::open_at(self.fd.raw(), c".", FOLDER, 0),
        }
        .map_err(refused)?;
        let name = rel.file_name().ok_or_else(|| Error::Name(rel.to_owned()))?;
        Ok((folder, sys::c_bytes(name.as_bytes()).map_err(refused)?))
    }
}

/// Validates that `rel` is a single normal filename component (no `/`, `.`, `..`, or root).
fn single_name(rel: &Path) -> Result<CString> {
    let mut parts = rel.components();
    match (parts.next(), parts.next()) {
        (Some(Component::Normal(_)), None) => {
            sys::c_path(rel).map_err(|_| Error::Name(rel.to_owned()))
        }
        _ => Err(Error::Name(rel.to_owned())),
    }
}

/// Returns macOS's per-user Darwin temporary directory (`confstr(_CS_DARWIN_USER_TEMP_DIR)`),
/// completely ignoring inherited `TMPDIR`, after verifying that every ancestor from `/` down is
/// owned by root or the effective user with no group/world write bits and no extended ACLs, and
/// that the leaf directory is owned by the effective user with mode `0700` and no extended ACLs.
pub fn verified_private_temp_dir() -> std::io::Result<PathBuf> {
    let raw = sys::darwin_user_temp_dir().map_err(std::io::Error::from_raw_os_error)?;
    let canonical = std::fs::canonicalize(&raw)?;
    let _leaf = sys::verify_locked_dir_chain(&canonical, true)
        .map_err(std::io::Error::from_raw_os_error)?;
    Ok(canonical)
}

/// `rel` as a C string when it is plain names: not empty, nothing absolute, no `.` or `..`.
fn plain(rel: &Path) -> Result<CString> {
    let named = rel.components().next().is_some()
        && rel
            .components()
            .all(|part| matches!(part, Component::Normal(_)));
    if !named {
        return Err(Error::Name(rel.to_owned()));
    }
    sys::c_path(rel).map_err(|_| Error::Name(rel.to_owned()))
}

/// Makes the folder `name` in `folder` for only its owner: made in a [`Room`], set to `0700` with
/// an empty ACL there, then renamed in without replacing anything. An entry that appeared at the
/// name meanwhile is kept, and the caller opens and checks what is there.
fn make_private_dir(folder: &Fd, name: &CStr, rel: &Path) -> std::result::Result<(), c_int> {
    let room = Room::new(folder)?;
    // SAFETY: `room.fd` is open for the call and `name` is a NUL-terminated string that outlives
    // it; `mkdirat` only reads it.
    sys::check(unsafe { libc::mkdirat(room.fd.raw(), name.as_ptr(), 0o700) })?;
    at(Step::Created, rel);
    let made = Fd::open_at(room.fd.raw(), name, FOLDER, 0)
        .and_then(|made| sys::make_private(made.raw(), 0o700))
        .and_then(|()| {
            match sys::renameatx(room.fd.raw(), name, folder.raw(), name, sys::RENAME_EXCL) {
                0 | libc::EEXIST => Ok(()),
                code => Err(code),
            }
        });
    // SAFETY: as for `mkdirat` above. Whatever was not renamed out goes, so the room is empty;
    // with `AT_REMOVEDIR` only an empty folder is removed.
    unsafe { libc::unlinkat(room.fd.raw(), name.as_ptr(), libc::AT_REMOVEDIR) };
    made
}

/// `mkdirat`, with the mode `create_dir_all` gives (`0777` less the umask).
fn make_dir(folder: &Fd, name: &CStr) -> std::result::Result<(), c_int> {
    // SAFETY: `folder` is an open descriptor borrowed for the call, and `name` is a
    // NUL-terminated string that outlives it; `mkdirat` only reads it.
    sys::check(unsafe { libc::mkdirat(folder.raw(), name.as_ptr(), 0o777) })
}

/// The mode a plain create gives a new file in `folder` (`0666` less the umask), read from an
/// empty probe file made and removed there: `umask` itself can only be read by setting it, which
/// races every other thread's creates.
fn create_mode(folder: &Fd) -> std::result::Result<libc::mode_t, c_int> {
    let name = sys::c_bytes(format!(".tessera-{}.tmp", sys::random_uuid()?).as_bytes())?;
    let probe = Fd::open_at(
        folder.raw(),
        &name,
        libc::O_CREAT | libc::O_EXCL | libc::O_WRONLY | sys::O_NOFOLLOW_ANY | libc::O_CLOEXEC,
        0o666,
    )?;
    let mode = sys::fstat(probe.raw()).map(|info| info.st_mode & 0o777);
    // SAFETY: `folder` is an open descriptor borrowed for the call, and `name` is a
    // NUL-terminated string that outlives it; `unlinkat` only reads it.
    unsafe { libc::unlinkat(folder.raw(), name.as_ptr(), 0) };
    mode
}

/// Exclusive advisory lock (`flock(LOCK_EX)`) on a settings folder descriptor so concurrent
/// Tessera `Root` writers serialize cleanly across both `RENAME_SWAP` and `ENOTSUP` paths.
///
/// Single-lock + guarded-undo invariant:
/// - Every `Root` write (`write`, `write_private`, `write_observed`) holds this lock from
///   staging through rename/rollback, so two Tessera `Root` writers cannot race between
///   `lstat_at`, `RENAME_SWAP`/`rename`, and any rollback.
/// - External writers that do not take `flock` can still replace `name` at any point. On
///   `RENAME_SWAP` rollback, `rename_observed` checks `lstat_at(folder, name)` first and only
///   swaps back while `name` still holds our staged file's `(st_dev, st_ino)`.
struct FolderLock<'f> {
    folder: &'f Fd,
}

impl<'f> FolderLock<'f> {
    fn acquire(folder: &'f Fd) -> std::result::Result<Self, c_int> {
        loop {
            // SAFETY: `folder` is an open directory descriptor borrowed for `Self`'s lifetime.
            match sys::check(unsafe { libc::flock(folder.raw(), libc::LOCK_EX) }) {
                Ok(()) => return Ok(Self { folder }),
                Err(libc::EINTR) => continue,
                Err(code) => return Err(code),
            }
        }
    }
}

impl Drop for FolderLock<'_> {
    fn drop(&mut self) {
        loop {
            // SAFETY: `self.folder` is the open descriptor locked by `acquire`; unlock on drop.
            match sys::check(unsafe { libc::flock(self.folder.raw(), libc::LOCK_UN) }) {
                Ok(()) => break,
                Err(libc::EINTR) => continue,
                Err(_) => break,
            }
        }
    }
}

/// The mode a seed gives its file.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// What a plain create gives.
    Plain,
    /// A plain create's, with execute wherever it reads.
    Executable,
    /// `0600`.
    Private,
}

/// A private staging folder of the door's own in a settings folder (MAC-REST-1, T3): made
/// `0700`, opened without following, and set to `0700` with an empty ACL on its descriptor before
/// anything is created in it. Whatever ACL the folder above passes down, no other user can reach
/// what is staged inside it from its first moment, and the folder is on the same volume, so the
/// rename out of it is atomic. Its name ends in `.tmp`, so a leftover is never listed. Removed
/// when dropped (it must be empty by then).
struct Room<'f> {
    folder: &'f Fd,
    name: CString,
    fd: Fd,
}

impl<'f> Room<'f> {
    fn new(folder: &'f Fd) -> std::result::Result<Room<'f>, c_int> {
        let name = sys::c_bytes(format!(".tessera-{}.tmp", sys::random_uuid()?).as_bytes())?;
        // SAFETY: `folder` is an open descriptor borrowed for the call, and `name` is a
        // NUL-terminated `CString` that outlives it; `mkdirat` only reads it.
        sys::check(unsafe { libc::mkdirat(folder.raw(), name.as_ptr(), 0o700) })?;
        let fd = match Fd::open_at(folder.raw(), &name, FOLDER, 0) {
            Ok(fd) => fd,
            Err(code) => {
                // SAFETY: as for `mkdirat` above; with `AT_REMOVEDIR` only an empty folder goes.
                unsafe { libc::unlinkat(folder.raw(), name.as_ptr(), libc::AT_REMOVEDIR) };
                return Err(code);
            }
        };
        let room = Room { folder, name, fd };
        sys::make_private(room.fd.raw(), 0o700)?;
        Ok(room)
    }
}

impl Drop for Room<'_> {
    fn drop(&mut self) {
        // SAFETY: `self.folder` is open for `self`'s lifetime and `self.name` is a NUL-terminated
        // string `self` owns; with `AT_REMOVEDIR` only an empty folder is removed.
        unsafe { libc::unlinkat(self.folder.raw(), self.name.as_ptr(), libc::AT_REMOVEDIR) };
    }
}

/// A new file of the door's own in a settings folder, holding the bytes, removed unless renamed.
/// Its name ends in `.tmp`, so a leftover from a crash is never listed as a theme or a UDL. A
/// private one is staged in a [`Room`] and renamed out of it into `folder`.
struct Staged<'f> {
    folder: &'f Fd,
    name: CString,
    fd: Fd,
    renamed: bool,
    /// Dropped after the staged file is removed (fields drop after `Drop::drop`).
    room: Option<Room<'f>>,
}

impl<'f> Staged<'f> {
    /// A new staged file holding `bytes`. A `private` one is created in a [`Room`], so no other
    /// user can open it at any point, and is set to `0600` with an empty ACL before its first
    /// byte.
    fn new(
        folder: &'f Fd,
        bytes: &[u8],
        path: &Path,
        rel: &Path,
        private: bool,
    ) -> Result<Staged<'f>> {
        let refused = |code| Error::code(path, code);
        let unique = sys::random_uuid().map_err(refused)?;
        let name = sys::c_bytes(format!(".tessera-{unique}.tmp").as_bytes()).map_err(refused)?;
        let room = match private {
            true => Some(Room::new(folder).map_err(refused)?),
            false => None,
        };
        let fd = Fd::open_at(
            room.as_ref().map_or(folder.raw(), |room| room.fd.raw()),
            &name,
            libc::O_CREAT | libc::O_EXCL | libc::O_WRONLY | sys::O_NOFOLLOW_ANY | libc::O_CLOEXEC,
            // Owner-only while it holds the bytes; the caller gives it its mode before the rename.
            0o600,
        )
        .map_err(refused)?;
        if private {
            at(Step::Created, rel);
        }
        let staged = Staged {
            folder,
            name,
            fd,
            renamed: false,
            room,
        };
        if private {
            sys::make_private(staged.fd.raw(), 0o600).map_err(refused)?;
        }
        at(Step::Staged, rel);
        let failed = |error| Error::io(path, error);
        // A `File` over the staged descriptor, never closed by it: the `Fd` owns it.
        let file = {
            use std::os::fd::FromRawFd as _;
            // SAFETY: `staged.fd` stays open and owned by `staged` while `file` lives, since both
            // live to the end of this function; `ManuallyDrop` keeps the `File` from closing it.
            std::mem::ManuallyDrop::new(unsafe { std::fs::File::from_raw_fd(staged.fd.raw()) })
        };
        (&*file).write_all(bytes).map_err(failed)?;
        file.sync_all().map_err(failed)?;
        Ok(staged)
    }

    /// `fchmod` of the staged file to `mode`.
    fn chmod(&self, mode: libc::mode_t) -> std::result::Result<(), c_int> {
        // SAFETY: `self.fd` is the staged file's descriptor, open and owned by `self`;
        // `fchmod` takes no pointer.
        sys::check(unsafe { libc::fchmod(self.fd.raw(), mode) })
    }

    /// The folder the staged file is in: its room, or the destination folder.
    fn source(&self) -> c_int {
        self.room
            .as_ref()
            .map_or(self.folder.raw(), |room| room.fd.raw())
    }

    /// `renameatx_np` of the staged file to `name` in the destination folder, with `flags`. The
    /// staged name must still be this very file just before, and `name` must be it just after:
    /// an entry another program swapped in for the staged file is [`REPLACED`], never reported
    /// written.
    fn rename(mut self, name: &CStr, flags: libc::c_uint) -> std::result::Result<(), c_int> {
        let ours = NodeIdentity::of(&sys::fstat(self.fd.raw())?);
        let is_ours = |folder: c_int, entry: &CStr| {
            sys::lstat_at(folder, entry).is_ok_and(|info| {
                info.st_mode & libc::S_IFMT == libc::S_IFREG && NodeIdentity::of(&info) == ours
            })
        };
        if !is_ours(self.source(), &self.name) {
            return Err(REPLACED);
        }
        let code = sys::renameatx(self.source(), &self.name, self.folder.raw(), name, flags);
        if code != 0 {
            return Err(code);
        }
        self.renamed = true;
        if !is_ours(self.folder.raw(), name) {
            return Err(REPLACED);
        }
        // SAFETY: `self.folder` is the folder's descriptor, open for `self`'s lifetime; `fsync`
        // takes no pointer. It makes the folder's entry durable too.
        unsafe { libc::fsync(self.folder.raw()) };
        Ok(())
    }

    /// Atomically swaps the staged file with `name` only when the existing entry still matches
    /// `stamp`, undoing the swap if a concurrent change raced in before `RENAME_SWAP`.
    fn rename_observed(
        mut self,
        name: &CStr,
        stamp: FileStamp,
        rel: &Path,
    ) -> std::result::Result<bool, c_int> {
        let ours = NodeIdentity::of(&sys::fstat(self.fd.raw())?);
        let is_ours = |folder: c_int, entry: &CStr| {
            sys::lstat_at(folder, entry).is_ok_and(|info| {
                info.st_mode & libc::S_IFMT == libc::S_IFREG && NodeIdentity::of(&info) == ours
            })
        };
        if !is_ours(self.source(), &self.name) {
            return Err(REPLACED);
        }
        let matches_observed = |info: &libc::stat, check_changed: bool| {
            info.st_mode & libc::S_IFMT == libc::S_IFREG
                && info.st_nlink == 1
                && NodeIdentity::of(info) == stamp.node
                && (info.st_mtime, info.st_mtime_nsec) == stamp.modified
                && info.st_size == stamp.size
                && (!check_changed || (info.st_ctime, info.st_ctime_nsec) == stamp.changed)
        };
        match sys::renameatx(
            self.source(),
            &self.name,
            self.folder.raw(),
            name,
            sys::RENAME_SWAP,
        ) {
            0 => {
                // `RENAME_SWAP` itself updates `st_ctime`, so compare node, mtime, and size.
                let swapped = sys::lstat_at(self.source(), &self.name);
                let valid = swapped
                    .as_ref()
                    .is_ok_and(|info| matches_observed(info, false));
                if !valid {
                    at(Step::Undoing, rel);
                    // Guarded-undo invariant: only swap back while `name` still holds our staged
                    // inode; if a third writer replaced `name` after our swap, leave theirs intact.
                    if !is_ours(self.folder.raw(), name) {
                        return Ok(false);
                    }
                    let undone = sys::renameatx(
                        self.source(),
                        &self.name,
                        self.folder.raw(),
                        name,
                        sys::RENAME_SWAP,
                    ) == 0;
                    if undone && is_ours(self.source(), &self.name) {
                        return Ok(false);
                    }
                    return Err(REPLACED);
                }
                if !is_ours(self.folder.raw(), name) {
                    return Err(REPLACED);
                }
                // SAFETY: `self.source()` is open for `self`'s lifetime and `self.name` is a
                // NUL-terminated string `self` owns; unlink the old swapped-out file before fsync.
                unsafe { libc::unlinkat(self.source(), self.name.as_ptr(), 0) };
                self.renamed = true;
                // SAFETY: `self.folder` is open for `self`'s lifetime; `fsync` takes no pointer.
                unsafe { libc::fsync(self.folder.raw()) };
                Ok(true)
            }
            libc::ENOENT => Ok(false),
            libc::ENOTSUP => {
                match sys::lstat_at(self.folder.raw(), name) {
                    Ok(info) if matches_observed(&info, true) => {}
                    Ok(info) if info.st_mode & libc::S_IFMT == libc::S_IFLNK => {
                        return Err(libc::ELOOP);
                    }
                    Ok(_) | Err(libc::ENOENT) => return Ok(false),
                    Err(code) => return Err(code),
                }
                self.rename(name, 0)?;
                Ok(true)
            }
            code => Err(code),
        }
    }
}

impl Drop for Staged<'_> {
    fn drop(&mut self) {
        if !self.renamed {
            // SAFETY: the staged file's folder (its room or `self.folder`) is open for `self`'s
            // lifetime and `self.name` is a NUL-terminated string `self` owns; `unlinkat` only
            // reads it.
            unsafe { libc::unlinkat(self.source(), self.name.as_ptr(), 0) };
        }
    }
}

/// The regular file `name` in `directory`, opened `O_NONBLOCK | O_NOFOLLOW_ANY` (a FIFO never
/// waits for a writer; a link anywhere on the way is refused) and judged by its descriptor's
/// `fstat`, then read to at most `limit` bytes from that descriptor.
fn read_regular(
    directory: c_int,
    name: &CStr,
    limit: usize,
    path: &Path,
    rel: &Path,
) -> Result<Source> {
    let fd = Fd::open_at(
        directory,
        name,
        libc::O_RDONLY | libc::O_NONBLOCK | sys::O_NOFOLLOW_ANY | libc::O_CLOEXEC,
        0,
    )
    .map_err(|code| Error::code(path, code))?;
    at(Step::Check, rel);
    let info = sys::fstat(fd.raw()).map_err(|code| Error::code(path, code))?;
    if info.st_mode & libc::S_IFMT != libc::S_IFREG {
        return Err(Error::NotAFile(path.to_owned()));
    }
    Ok(Source {
        bytes: bounded(fd.into_file(), limit, path)?,
        stamp: FileStamp::of(&info),
        names: info.st_nlink,
    })
}

/// At most `limit` bytes of `file`, read from that one handle: more is refused.
fn bounded(file: std::fs::File, limit: usize, path: &Path) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| Error::io(path, error))?;
    if bytes.len() > limit {
        return Err(Error::TooLarge {
            path: path.to_owned(),
            limit,
        });
    }
    Ok(bytes)
}

// MARK: - The test seam

/// The points between a door operation's steps where the checker plays another program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// Before the operation opens its folder or file.
    Open,
    /// A private write's staged file, or a private folder, was just created; before anything
    /// else is done to it.
    Created,
    /// A write's or seed's staged file is created, empty; before its bytes are written.
    Staged,
    /// The folder or file is open; before what was opened is checked.
    Check,
    /// Checked; before the bytes go in by name.
    Rename,
    /// Observed swap saw a concurrent change; before guarded rollback.
    Undoing,
}

#[cfg(test)]
type Hook = Box<dyn FnMut(Step, &Path)>;

#[cfg(test)]
thread_local! {
    static HOOK: std::cell::RefCell<Option<Hook>> = const { std::cell::RefCell::new(None) };
}

/// Installs `hook` for this thread's door operations.
#[cfg(test)]
pub(crate) fn set_hook(hook: Option<Hook>) {
    HOOK.with(|slot| *slot.borrow_mut() = hook);
}

fn at(step: Step, rel: &Path) {
    #[cfg(test)]
    HOOK.with(|slot| {
        if let Some(hook) = slot.borrow_mut().as_mut() {
            hook(step, rel);
        }
    });
    #[cfg(not(test))]
    let _ = (step, rel);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_observed_writes_unchanged_and_preserves_concurrent_changes() {
        let dir = tempfile::tempdir().expect("tempdir");
        let base = std::fs::canonicalize(dir.path()).expect("canonical");
        let root = Root::open(&base).expect("open");
        let rel = Path::new("stylers.xml");

        root.write(rel, b"v1").expect("seed v1");
        let (bytes, stamp1) = root.read_with_stamp(rel, 1024).expect("read v1");
        assert_eq!(bytes, b"v1");
        assert!(root.write_observed(rel, b"v2", stamp1).expect("unchanged"));
        assert_eq!(root.read(rel, 1024).expect("read v2"), b"v2");

        // Stale stamp from v1 refuses to overwrite v2.
        assert!(!root.write_observed(rel, b"stale", stamp1).expect("stale"));
        assert_eq!(root.read(rel, 1024).expect("v2 kept"), b"v2");

        // Concurrent replacement at Step::Rename is detected atomically and undone.
        let (_, stamp2) = root.read_with_stamp(rel, 1024).expect("read v2");
        let path_copy = base.join(rel);
        set_hook(Some(Box::new(move |step, hook_rel| {
            if step == Step::Rename && hook_rel == Path::new("stylers.xml") {
                let tmp = path_copy.with_file_name("concurrent.tmp");
                std::fs::write(&tmp, b"concurrent-v3").expect("write tmp");
                std::fs::rename(&tmp, &path_copy).expect("concurrent rename");
            }
        })));
        let written = root.write_observed(rel, b"merged-v2", stamp2);
        set_hook(None);
        assert!(!written.expect("race detected cleanly"));
        assert_eq!(
            root.read(rel, 1024).expect("concurrent v3 preserved"),
            b"concurrent-v3"
        );
    }

    #[test]
    fn write_observed_guarded_undo_preserves_third_writer_after_swap() {
        let dir = tempfile::tempdir().expect("tempdir");
        let base = std::fs::canonicalize(dir.path()).expect("canonical");
        let root = Root::open(&base).expect("open");
        let rel = Path::new("stylers.xml");

        root.write(rel, b"v1").expect("seed v1");
        let (_, stamp1) = root.read_with_stamp(rel, 1024).expect("read v1");
        let path_copy = base.join(rel);
        set_hook(Some(Box::new(move |step, hook_rel| {
            if hook_rel != Path::new("stylers.xml") {
                return;
            }
            if step == Step::Rename {
                let tmp = path_copy.with_file_name("writer2.tmp");
                std::fs::write(&tmp, b"concurrent-v2").expect("write tmp2");
                std::fs::rename(&tmp, &path_copy).expect("concurrent rename2");
            } else if step == Step::Undoing {
                let tmp = path_copy.with_file_name("writer3.tmp");
                std::fs::write(&tmp, b"third-writer-v3").expect("write tmp3");
                std::fs::rename(&tmp, &path_copy).expect("concurrent rename3");
            }
        })));
        let written = root.write_observed(rel, b"merged-v1", stamp1);
        set_hook(None);
        assert!(!written.expect("third writer detected cleanly without overwriting"));
        assert_eq!(
            root.read(rel, 1024).expect("third writer v3 preserved"),
            b"third-writer-v3"
        );
    }

    #[test]
    fn folder_lock_serializes_concurrent_root_writes_and_observed_writes() {
        let dir = tempfile::tempdir().expect("tempdir");
        let base = std::fs::canonicalize(dir.path()).expect("canonical");
        let root1 = Root::open(&base).expect("open root1");
        let root2 = Root::open(&base).expect("open root2");
        let rel = Path::new("stylers.xml");

        root1.write(rel, b"v1").expect("seed v1");
        let (_, stamp1) = root1.read_with_stamp(rel, 1024).expect("read v1");

        let (tx, rx) = std::sync::mpsc::channel();
        let writer2 = std::thread::spawn(move || {
            rx.recv().expect("signal");
            root2.write_observed(rel, b"merged-v1", stamp1)
        });

        let mut tx_opt = Some(tx);
        set_hook(Some(Box::new(move |step, hook_rel| {
            if step == Step::Rename && hook_rel == Path::new("stylers.xml") {
                if let Some(tx) = tx_opt.take() {
                    tx.send(()).expect("notify");
                }
                std::thread::sleep(std::time::Duration::from_millis(40));
            }
        })));
        root1.write(rel, b"writer1-v2").expect("write v2");
        set_hook(None);

        let observed = writer2.join().expect("join").expect("observed result");
        assert!(
            !observed,
            "second writer serialized behind FolderLock and saw v2"
        );
        assert_eq!(root1.read(rel, 1024).expect("read"), b"writer1-v2");
    }
}
