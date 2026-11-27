//! Raw mutations confined to allowed roots (ADR 0018, the raw-mutation boundary). Each one opens
//! its root, walks to the entry's folder one name at a time with `openat` and `O_NOFOLLOW`, and
//! acts relative to that folder's descriptor (`mkdirat`, `symlinkat`, `openat`, `unlinkat`,
//! `renameatx_np`). No path is looked up again after the walk, so a folder another program swaps
//! for a link on the way fails the walk (ENOTDIR or ELOOP) instead of leading outside the root (Codex review
//! of 79041cd, P1). What cannot be done relative to a descriptor is not offered here.

use std::ffi::{CStr, CString, OsStr, OsString};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};

use crate::sys::{self, Fd, check};
use crate::{
    FileBinding, FilePermissions, FileRevision, NodeIdentity, OpenedFolder, SaveError, Seams,
};

/// The folder an entry is in, reached from an allowed root through descriptors only, and the
/// entry's final name there.
pub struct Within(pub(crate) OpenedFolder);

fn os(code: libc::c_int) -> io::Error {
    io::Error::from_raw_os_error(code)
}

fn outside(path: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        format!(
            "{} is outside the folders Tessera may change",
            path.display()
        ),
    )
}

/// `path` made absolute, with `.` dropped and `..` taken lexically: the walk follows no link, so
/// a lexical `..` is the one the kernel would take.
fn lexical(path: &Path) -> io::Result<PathBuf> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };
    let mut normal = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::ParentDir => {
                normal.pop();
            }
            Component::CurDir => {}
            other => normal.push(other.as_os_str()),
        }
    }
    Ok(normal)
}

/// The root `path` lies inside (as written, or as the root really is) and the names under it,
/// the last one the entry's own. `None` when no root holds it, or it is a root itself.
fn rooted(roots: &[&Path], path: &Path) -> Option<(PathBuf, Vec<OsString>)> {
    let path = lexical(path).ok()?;
    roots.iter().find_map(|root| {
        let written = lexical(root).ok()?;
        let real = std::fs::canonicalize(root).ok()?;
        [&written, &real].into_iter().find_map(|spelling| {
            let rest = path.strip_prefix(spelling).ok()?;
            let names: Vec<OsString> = rest
                .components()
                .map(|component| component.as_os_str().to_os_string())
                .collect();
            (!names.is_empty()).then(|| (real.clone(), names))
        })
    })
}

/// Whether one of `roots` holds `path`, by its spelling alone: a quick refusal before anything
/// else. Only [`within`]'s walk decides what an operation acts on.
pub fn is_inside(roots: &[&Path], path: &Path) -> bool {
    rooted(roots, path).is_some()
}

const WALK: libc::c_int = libc::O_SEARCH | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;

fn c_name(name: &OsStr) -> io::Result<CString> {
    sys::c_bytes(name.as_bytes()).map_err(os)
}

/// Opens `path`'s folder from the root that holds it, one name at a time, never following a
/// link; with `make`, a missing folder on the way is made (`mkdirat`) and then opened the same
/// way. A link anywhere below the root fails the walk (ENOTDIR or ELOOP).
pub fn within(roots: &[&Path], path: &Path, make: bool) -> io::Result<Within> {
    let (root, mut names) = rooted(roots, path).ok_or_else(|| outside(path))?;
    let name = names.pop().unwrap_or_default();
    if name == ".." || name == "." || name.is_empty() {
        return Err(os(libc::EINVAL));
    }
    let mut fd = Fd::open(
        &sys::c_path(&root).map_err(os)?,
        libc::O_SEARCH | libc::O_DIRECTORY | libc::O_NOFOLLOW_ANY | libc::O_CLOEXEC,
    )
    .map_err(os)?;
    let mut folder = root;
    for step in &names {
        let c = c_name(step)?;
        fd = match Fd::open_at(fd.raw(), &c, WALK, 0) {
            Ok(next) => next,
            Err(libc::ENOENT) if make => {
                // SAFETY: `c` is NUL-terminated; `mkdirat` only reads it.
                match check(unsafe { libc::mkdirat(fd.raw(), c.as_ptr(), 0o777) }) {
                    Ok(()) | Err(libc::EEXIST) => {}
                    Err(code) => return Err(os(code)),
                }
                Fd::open_at(fd.raw(), &c, WALK, 0).map_err(os)?
            }
            Err(code) => return Err(os(code)),
        };
        folder.push(step);
    }
    let identity = NodeIdentity::of(&sys::fstat(fd.raw()).map_err(os)?);
    Ok(Within(OpenedFolder {
        fd,
        identity,
        path: folder,
        name,
    }))
}

impl Within {
    fn name(&self) -> io::Result<CString> {
        c_name(&self.0.name)
    }

    fn raw(&self) -> libc::c_int {
        self.0.fd.raw()
    }

    /// The entry's path as the walk reached it.
    pub fn path(&self) -> PathBuf {
        self.0.path.join(&self.0.name)
    }

    /// What is at the entry now, never followed: a file, or no file in this folder. Anything else
    /// (a link, a folder) is refused as a write target.
    pub fn binding(&self) -> Result<FileBinding, SaveError> {
        let path = self.path();
        let name = self
            .name()
            .map_err(|_| crate::write_failed(&path, libc::EINVAL))?;
        match sys::lstat_at(self.raw(), &name) {
            Err(libc::ENOENT) => Ok(FileBinding::Absent {
                folder: Some(self.0.identity),
                previous: None,
            }),
            Err(code) => Err(crate::write_failed(&path, code)),
            Ok(info) if info.st_mode & libc::S_IFMT != libc::S_IFREG => {
                Err(SaveError::NotWritable { path })
            }
            Ok(info) => Ok(FileBinding::File {
                folder: self.0.identity,
                file: NodeIdentity::of(&info),
                name: self.0.name.clone(),
                permissions: FilePermissions::of(&info),
                revision: FileRevision::of(&info),
            }),
        }
    }

    /// The folder's identity, as walked.
    pub fn folder(&self) -> NodeIdentity {
        self.0.identity
    }

    /// Writes `bytes` at the entry through the bound writer, in this folder, against `binding`.
    pub fn write(&self, bytes: &[u8], binding: &FileBinding) -> Result<FileBinding, SaveError> {
        crate::write_into(
            &self.path(),
            &self.0,
            bytes,
            binding,
            None,
            None,
            &mut Seams::default(),
        )
    }
}

/// A folder held by its descriptor, from which new folders are made without looking a path up
/// again (a Save As into folders not made yet, ADR 0018).
///
/// Not [`crate::Folder`], the bound folder a walk reads and writes in, on purpose: this one opens
/// with `O_SEARCH`, so a Save As passes through a folder it may enter but not list, only while the
/// folder is the one the user chose (ESTALE otherwise), and never follows a link below it; the
/// walk's folder opens with `O_RDONLY` to list its entries, follows links to read through them,
/// and has no identity to check against. Merging them would change one of those rules.
pub struct FolderMaker {
    fd: Fd,
    identity: NodeIdentity,
    path: PathBuf,
}

impl FolderMaker {
    /// Opens the folder at `path`, however it is spelled (a link to it included), only while it
    /// is `identity`: ESTALE when another folder is there by now.
    pub fn open(path: &Path, identity: NodeIdentity) -> io::Result<FolderMaker> {
        let fd = Fd::open(
            &sys::c_path(path).map_err(os)?,
            libc::O_SEARCH | libc::O_DIRECTORY | libc::O_CLOEXEC,
        )
        .map_err(os)?;
        if NodeIdentity::of(&sys::fstat(fd.raw()).map_err(os)?) != identity {
            return Err(os(libc::ESTALE));
        }
        Ok(FolderMaker {
            fd,
            identity,
            path: path.to_path_buf(),
        })
    }

    /// Makes `name` new in this folder (`mkdirat`; EEXIST when anything is there already) and
    /// opens it relative to this folder's descriptor with `O_NOFOLLOW`, so a link put there is
    /// refused (ENOTDIR or ELOOP) and the folder returned is known by its own descriptor.
    pub fn make(&self, name: &OsStr) -> io::Result<FolderMaker> {
        let c = c_name(name)?;
        // SAFETY: `c` is NUL-terminated; `mkdirat` only reads it.
        check(unsafe { libc::mkdirat(self.fd.raw(), c.as_ptr(), 0o777) }).map_err(os)?;
        let fd = Fd::open_at(self.fd.raw(), &c, WALK, 0).map_err(os)?;
        let identity = NodeIdentity::of(&sys::fstat(fd.raw()).map_err(os)?);
        Ok(FolderMaker {
            fd,
            identity,
            path: self.path.join(name),
        })
    }

    /// The folder's identity, from its descriptor.
    pub fn identity(&self) -> NodeIdentity {
        self.identity
    }
}

/// `create_dir_all`: every missing folder down to `path`, each made relative to its parent.
pub fn create_dir_all(roots: &[&Path], path: &Path) -> io::Result<()> {
    let within = within(roots, path, true)?;
    let name = within.name()?;
    // SAFETY: `name` is NUL-terminated; `mkdirat` only reads it.
    match check(unsafe { libc::mkdirat(within.raw(), name.as_ptr(), 0o777) }) {
        Ok(()) => Ok(()),
        Err(libc::EEXIST) => match sys::lstat_at(within.raw(), &name) {
            Ok(info) if info.st_mode & libc::S_IFMT == libc::S_IFDIR => Ok(()),
            _ => Err(os(libc::EEXIST)),
        },
        Err(code) => Err(os(code)),
    }
}

/// A symbolic link at `path` holding `target` as written.
pub fn create_symlink(roots: &[&Path], path: &Path, target: &Path) -> io::Result<()> {
    let within = within(roots, path, false)?;
    let name = within.name()?;
    let target = sys::c_path(target).map_err(os)?;
    // SAFETY: both strings are NUL-terminated; `symlinkat` only reads them.
    check(unsafe { libc::symlinkat(target.as_ptr(), within.raw(), name.as_ptr()) }).map_err(os)
}

/// An empty file at `path`, never through a link there: new, or, with `ignore_if_exists`, a file
/// already there left as it is.
pub fn create_file(roots: &[&Path], path: &Path, ignore_if_exists: bool) -> io::Result<()> {
    let within = within(roots, path, false)?;
    let mut flags = libc::O_WRONLY | libc::O_CREAT | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    if !ignore_if_exists {
        flags |= libc::O_EXCL;
    }
    Fd::open_at(within.raw(), &within.name()?, flags, 0o666)
        .map(drop)
        .map_err(os)
}

/// `bytes` written to `target`, never through a link there: a new file, or with `overwrite` the
/// file there truncated; without it, an existing entry is an error unless `ignore_if_exists`.
pub fn copy_into(
    roots: &[&Path],
    target: &Path,
    bytes: &[u8],
    overwrite: bool,
    ignore_if_exists: bool,
) -> io::Result<()> {
    let within = within(roots, target, false)?;
    let mut flags = libc::O_WRONLY | libc::O_CREAT | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    flags |= if overwrite {
        libc::O_TRUNC
    } else {
        libc::O_EXCL
    };
    let file = match Fd::open_at(within.raw(), &within.name()?, flags, 0o666) {
        Ok(fd) => fd.into_file(),
        Err(libc::EEXIST) if ignore_if_exists => return Ok(()),
        Err(code) => return Err(os(code)),
    };
    use std::io::Write as _;
    let mut file = file;
    file.write_all(bytes)?;
    file.sync_all()
}

/// Moves `source` to `target`, each entry taken relative to its own walked folder, never
/// following a link at either name. Without `overwrite`, `RENAME_EXCL` (EEXIST is Ok with
/// `ignore_if_exists`; a volume without it refuses, never a checked fallback).
pub fn rename(
    roots: &[&Path],
    source: &Path,
    target: &Path,
    overwrite: bool,
    ignore_if_exists: bool,
    create_parents: bool,
) -> io::Result<()> {
    let from = within(roots, source, false)?;
    let to = within(roots, target, create_parents)?;
    let (from_name, to_name) = (from.name()?, to.name()?);
    if overwrite {
        // SAFETY: both names are NUL-terminated; `renameat` only reads them.
        return check(unsafe {
            libc::renameat(from.raw(), from_name.as_ptr(), to.raw(), to_name.as_ptr())
        })
        .map_err(os);
    }
    match sys::renameatx(
        from.raw(),
        &from_name,
        to.raw(),
        &to_name,
        libc::RENAME_EXCL,
    ) {
        0 => Ok(()),
        libc::EEXIST if ignore_if_exists => Ok(()),
        code => Err(os(code)),
    }
}

/// Removes the entry at `path` (a link itself, never what it leads to).
pub fn remove_file(roots: &[&Path], path: &Path) -> io::Result<()> {
    let within = within(roots, path, false)?;
    let name = within.name()?;
    // SAFETY: `name` is NUL-terminated; `unlinkat` only reads it.
    check(unsafe { libc::unlinkat(within.raw(), name.as_ptr(), 0) }).map_err(os)
}

/// Removes the folder at `path`; with `recursive`, everything in it first, each entry relative
/// to a descriptor of the folder holding it, never following a link.
pub fn remove_dir(roots: &[&Path], path: &Path, recursive: bool) -> io::Result<()> {
    let within = within(roots, path, false)?;
    let name = within.name()?;
    if recursive {
        let info = sys::lstat_at(within.raw(), &name).map_err(os)?;
        if info.st_mode & libc::S_IFMT != libc::S_IFDIR {
            return Err(os(libc::ENOTDIR));
        }
        empty_folder(within.raw(), &name)?;
    }
    // SAFETY: `name` is NUL-terminated; `unlinkat` only reads it.
    check(unsafe { libc::unlinkat(within.raw(), name.as_ptr(), libc::AT_REMOVEDIR) }).map_err(os)
}

/// Removes everything inside the folder `name` in `parent`, depth first.
fn empty_folder(parent: libc::c_int, name: &CStr) -> io::Result<()> {
    let folder = Fd::open_at(
        parent,
        name,
        libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        0,
    )
    .map_err(os)?;
    for entry in entries(&folder)? {
        let info = sys::lstat_at(folder.raw(), &entry).map_err(os)?;
        let flags = if info.st_mode & libc::S_IFMT == libc::S_IFDIR {
            empty_folder(folder.raw(), &entry)?;
            libc::AT_REMOVEDIR
        } else {
            0
        };
        // SAFETY: `entry` is NUL-terminated; `unlinkat` only reads it.
        check(unsafe { libc::unlinkat(folder.raw(), entry.as_ptr(), flags) }).map_err(os)?;
    }
    Ok(())
}

/// The names in `folder`, besides `.` and `..`, listed through a descriptor of its own.
fn entries(folder: &Fd) -> io::Result<Vec<CString>> {
    let listing = Fd::open_at(
        folder.raw(),
        c".",
        libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
        0,
    )
    .map_err(os)?;
    // SAFETY: `listing` is an open directory descriptor; on success the stream owns it.
    let stream = unsafe { libc::fdopendir(listing.raw()) };
    if stream.is_null() {
        return Err(io::Error::last_os_error());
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
            names.push(name.to_owned());
        }
    }
    // SAFETY: `stream` is the open stream from `fdopendir`, closed once here; that also
    // closes the descriptor it took over from `listing`.
    unsafe { libc::closedir(stream) };
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A recursive removal unlinks a link inside the tree and never follows it, a link standing
    /// for a folder on the way is refused, and a path outside every root is refused.
    #[test]
    fn walks_never_follow_links_and_stay_in_their_roots() {
        let root = tempfile::tempdir().expect("root");
        let elsewhere = tempfile::tempdir().expect("elsewhere");
        let kept = elsewhere.path().join("kept.txt");
        std::fs::write(&kept, b"kept").expect("seed");
        let roots = [root.path()];
        let tree = root.path().join("tree");
        create_dir_all(&roots, &tree.join("a/b")).expect("made");
        std::os::unix::fs::symlink(elsewhere.path(), tree.join("a/out")).expect("link");
        let through = tree.join("a/out/kept.txt");
        let code = remove_file(&roots, &through)
            .expect_err("refused")
            .raw_os_error();
        assert!(
            matches!(code, Some(libc::ELOOP | libc::ENOTDIR)),
            "{code:?}"
        );
        remove_dir(&roots, &tree, true).expect("removed");
        assert!(!tree.exists());
        assert_eq!(std::fs::read(&kept).expect("still there"), b"kept");
        let refused = remove_file(&roots, &kept).expect_err("outside");
        assert_eq!(refused.kind(), io::ErrorKind::PermissionDenied);
        assert!(
            !is_inside(&roots, root.path()),
            "a root is not inside itself"
        );
    }
}
