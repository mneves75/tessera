//! The plugins folder (10-plugins.md, PLUG-DIR-1, PLUG-ENABLE-1): `<root>/<name>/plugin.toml`,
//! read with bounded reads and no symbolic link followed; the private copy a plugin runs from;
//! and the enable record that says which copies the user approved.

use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{ITEM_NAME_MAX, PROTOCOL};

/// The largest `plugin.toml` read.
pub const MANIFEST_MAX: u64 = 64 * 1024;
/// The largest enable record read.
pub const RECORD_MAX: u64 = 1024 * 1024;
/// The most bytes a plugin's folder may hold, all files together.
pub const TREE_MAX: u64 = 512 * 1024 * 1024;
/// The most entries (files and folders) a plugin's folder may hold.
pub const TREE_ENTRIES_MAX: usize = 10_000;
/// Folders in `plugins/` that are never plugins (`PluginsManager.cpp:357-359`).
pub const RESERVED: &[&str] = &["Config", "disabled"];
/// The enable record, under `plugins/Config/`.
pub const RECORD: &str = "tessera-enabled.json";

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    protocol: String,
    executable: String,
    #[serde(default)]
    description: String,
}

/// An installed plugin: a folder with a valid manifest whose executable is a regular file in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    /// The folder's name, the plugin's identity in the enable record and in menus until it
    /// answers `getName`.
    pub folder: String,
    pub dir: PathBuf,
    pub executable: PathBuf,
    pub description: String,
}

#[derive(thiserror::Error, Debug)]
pub enum FolderError {
    #[error("{0} is a symbolic link")]
    Link(PathBuf),
    #[error("{0} is not a regular file")]
    NotFile(PathBuf),
    #[error("{} is over {limit} bytes", path.display())]
    TooBig { path: PathBuf, limit: u64 },
    #[error("{}: {reason}", path.display())]
    Manifest { path: PathBuf, reason: String },
    #[error("{}: {source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
}

fn io_error(path: &Path) -> impl FnOnce(io::Error) -> FolderError + '_ {
    move |source| {
        if source.raw_os_error() == Some(libc::ELOOP) {
            FolderError::Link(path.to_owned())
        } else {
            FolderError::Io {
                path: path.to_owned(),
                source,
            }
        }
    }
}

/// Opens `path` for reading without following a link at its last component.
fn open_no_follow(path: &Path) -> Result<File, FolderError> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
        .map_err(io_error(path))?;
    regular(file, path)
}

/// `file` when it is a regular file, made blocking again. It was opened with `O_NONBLOCK`, so a
/// FIFO or device at its path answers at once instead of waiting for a writer on the UI thread.
fn regular(file: File, path: &Path) -> Result<File, FolderError> {
    use std::os::fd::AsRawFd as _;
    if !file.metadata().map_err(io_error(path))?.is_file() {
        return Err(FolderError::NotFile(path.to_owned()));
    }
    let fd = file.as_raw_fd();
    // SAFETY: fcntl(2) on the open descriptor `file` owns.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    // SAFETY: as above.
    if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags & !libc::O_NONBLOCK) } < 0 {
        return Err(io_error(path)(io::Error::last_os_error()));
    }
    Ok(file)
}

/// Opens `name` in the folder open as `parent`, never following a link at it (`O_NOFOLLOW`);
/// `shown` names it in errors.
fn open_at(
    parent: &File,
    name: &std::ffi::OsStr,
    flags: libc::c_int,
    shown: &Path,
) -> Result<File, FolderError> {
    use std::os::fd::{AsRawFd as _, FromRawFd as _};
    use std::os::unix::ffi::OsStrExt as _;
    let name = std::ffi::CString::new(name.as_bytes())
        .map_err(|_| tree_error(shown, "the name holds a NUL byte"))?;
    // SAFETY: `parent` is an open descriptor and `name` a NUL-terminated string.
    let fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            name.as_ptr(),
            flags | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return Err(io_error(shown)(io::Error::last_os_error()));
    }
    // SAFETY: `fd` was just opened here and nothing else owns it.
    Ok(unsafe { File::from_raw_fd(fd) })
}

/// The names in the folder open as `dir`, sorted, listed through a descriptor of their own.
fn names_at(dir: &File, shown: &Path) -> Result<Vec<std::ffi::OsString>, FolderError> {
    use std::os::fd::{AsRawFd as _, IntoRawFd as _};
    use std::os::unix::ffi::OsStrExt as _;
    let listing = open_at(
        dir,
        std::ffi::OsStr::new("."),
        libc::O_RDONLY | libc::O_DIRECTORY,
        shown,
    )?;
    // SAFETY: `listing` is an open directory descriptor; on success the stream owns it.
    let stream = unsafe { libc::fdopendir(listing.as_raw_fd()) };
    if stream.is_null() {
        return Err(io_error(shown)(io::Error::last_os_error()));
    }
    // The stream owns the descriptor now and `closedir` closes it.
    let _ = listing.into_raw_fd();
    let mut names = Vec::new();
    let mut read_err = None;
    loop {
        // SAFETY: `__error()` points to thread-local `errno` on macOS; zero it so EOF vs error
        // is distinguishable when `readdir` returns null.
        unsafe { *libc::__error() = 0 };
        // SAFETY: `stream` is the non-null stream `fdopendir` returned above, not yet closed.
        let entry = unsafe { libc::readdir(stream) };
        if entry.is_null() {
            // SAFETY: `__error()` returns thread-local `errno` set by `readdir` on failure.
            let err = unsafe { *libc::__error() };
            if err != 0 {
                read_err = Some(io::Error::from_raw_os_error(err));
            }
            break;
        }
        // SAFETY: `entry` is `stream`'s current entry, valid until the next `readdir`; `d_name`
        // is NUL-terminated and is copied before that call.
        let name = unsafe { std::ffi::CStr::from_ptr((*entry).d_name.as_ptr()) };
        if name != c"." && name != c".." {
            names.push(std::ffi::OsStr::from_bytes(name.to_bytes()).to_os_string());
        }
    }
    // SAFETY: `stream` is the open stream from `fdopendir`, closed once here, with its descriptor.
    unsafe { libc::closedir(stream) };
    if let Some(err) = read_err {
        return Err(io_error(shown)(err));
    }
    names.sort();
    Ok(names)
}

/// Opens the plugins folder `root` with no link anywhere in its path (`O_NOFOLLOW_ANY`): the
/// checked descriptor Remove moves a plugin's folder from.
pub fn open_root(root: &Path) -> Result<File, FolderError> {
    let dir = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW_ANY)
        .open(root)
        .map_err(io_error(root))?;
    Ok(dir)
}

/// Reads at most `limit` bytes of a regular file that is not a link.
pub fn read_bounded(path: &Path, limit: u64) -> Result<Vec<u8>, FolderError> {
    let file = open_no_follow(path)?;
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(io_error(path))?;
    if bytes.len() as u64 > limit {
        return Err(FolderError::TooBig {
            path: path.to_owned(),
            limit,
        });
    }
    Ok(bytes)
}

/// A real directory, not a link to one.
fn real_dir(path: &Path) -> Result<(), FolderError> {
    let meta = fs::symlink_metadata(path).map_err(io_error(path))?;
    if meta.file_type().is_symlink() {
        return Err(FolderError::Link(path.to_owned()));
    }
    if !meta.is_dir() {
        return Err(FolderError::Io {
            path: path.to_owned(),
            source: io::Error::other("not a folder"),
        });
    }
    Ok(())
}

/// Reads one plugin folder.
pub fn read_plugin(dir: &Path) -> Result<Installed, FolderError> {
    real_dir(dir)?;
    let folder = dir
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .to_owned();
    let path = dir.join("plugin.toml");
    let bad = |reason: String| FolderError::Manifest {
        path: path.clone(),
        reason,
    };
    if folder.is_empty() || folder.len() > ITEM_NAME_MAX {
        return Err(bad(format!(
            "the folder name must be 1 to {ITEM_NAME_MAX} bytes of UTF-8"
        )));
    }
    let text = String::from_utf8(read_bounded(&path, MANIFEST_MAX)?)
        .map_err(|_| bad("not UTF-8".into()))?;
    let manifest: Manifest = toml::from_str(&text).map_err(|e| bad(e.message().to_owned()))?;
    if manifest.protocol != PROTOCOL {
        return Err(bad(format!(
            "protocol {:?} is not {PROTOCOL:?}",
            manifest.protocol
        )));
    }
    // Inside the folder: plain names only, no `..`, no absolute path.
    let relative = Path::new(&manifest.executable);
    if manifest.executable.is_empty()
        || !relative
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
    {
        return Err(bad(format!(
            "executable {:?} must be a path inside the plugin's folder",
            manifest.executable
        )));
    }
    // No link anywhere between the folder and the executable.
    let mut at = dir.to_owned();
    let parts: Vec<_> = relative.components().collect();
    for (i, part) in parts.iter().enumerate() {
        at.push(part);
        if i + 1 < parts.len() {
            real_dir(&at)?;
        }
    }
    let file = open_no_follow(&at)?;
    let meta = file.metadata().map_err(io_error(&at))?;
    use std::os::unix::fs::PermissionsExt as _;
    if meta.permissions().mode() & 0o111 == 0 {
        return Err(bad(format!("{} is not executable", at.display())));
    }
    Ok(Installed {
        folder,
        dir: dir.to_owned(),
        executable: at,
        description: manifest.description,
    })
}

/// A folder of the plugins folder: its name from the listing and what reading it gave.
pub type Listed = (String, Result<Installed, FolderError>);

/// Every plugin folder in `root`, sorted by name, each with its name from `root`'s listing (never
/// from an error); a folder that is not a valid plugin is an error in the list, so Plugins Admin
/// can name it. A name that is not UTF-8 is skipped. A missing `root` has none.
pub fn discover(root: &Path) -> Result<Vec<Listed>, FolderError> {
    match fs::symlink_metadata(root) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        _ => real_dir(root)?,
    }
    let mut names: Vec<_> = fs::read_dir(root)
        .map_err(io_error(root))?
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| {
            !name.starts_with('.')
                && !RESERVED
                    .iter()
                    .any(|reserved| reserved.eq_ignore_ascii_case(name))
        })
        .collect();
    names.sort();
    Ok(names
        .into_iter()
        .map(|name| {
            let read = read_plugin(&root.join(&name));
            (name, read)
        })
        .collect())
}

/// What the user approved when enabling a plugin: the SHA-256 of its private copy's tree and, for
/// a script, the interpreter its `#!` line names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Approval {
    pub tree: String,
    pub interpreter: Option<Interpreter>,
}

/// A script's interpreter as it was at Enable: its real absolute path, device, inode and the
/// SHA-256 of its bytes, all checked again at every start (main session decision 5, 2026-11-19).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Interpreter {
    pub path: PathBuf,
    pub dev: u64,
    pub ino: u64,
    pub sha256: String,
}

/// Held while a private copy is replaced, deleted, or checked and started: the check right
/// before a start and the start itself see the copy no Enable or Disable is changing.
static STORE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Takes the store lock ([`STORE`]).
pub fn store_lock() -> std::sync::MutexGuard<'static, ()> {
    STORE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Opens `path` with no link anywhere in it (`O_NOFOLLOW_ANY`): a regular file.
fn open_no_link(path: &Path) -> Result<File, FolderError> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW_ANY)
        .open(path)
        .map_err(io_error(path))?;
    if !file.metadata().map_err(io_error(path))?.is_file() {
        return Err(FolderError::NotFile(path.to_owned()));
    }
    Ok(file)
}

fn hash_file(mut file: File, hasher: &mut Sha256) -> io::Result<u64> {
    let mut buffer = [0u8; 16 * 1024];
    let mut total = 0;
    loop {
        match file.read(&mut buffer) {
            Ok(0) => return Ok(total),
            Ok(n) => {
                hasher.update(&buffer[..n]);
                total += n as u64;
            }
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        }
    }
}

/// The SHA-256, lowercase hex, of what `file` reads to its end.
fn sha256_of(file: File, path: &Path) -> Result<String, FolderError> {
    let mut hasher = Sha256::new();
    hash_file(file, &mut hasher).map_err(io_error(path))?;
    Ok(hex::encode(hasher.finalize()))
}

impl Interpreter {
    /// `path` as it is now, read through one descriptor opened with no link in its path.
    fn read(path: &Path) -> Result<Interpreter, FolderError> {
        use std::os::unix::fs::MetadataExt as _;
        let file = open_no_link(path)?;
        let meta = file.metadata().map_err(io_error(path))?;
        Ok(Interpreter {
            path: path.to_owned(),
            dev: meta.dev(),
            ino: meta.ino(),
            sha256: sha256_of(file, path)?,
        })
    }
}

/// A plugin's private copy, verified against its approval: what runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Copy {
    pub dir: PathBuf,
    pub executable: PathBuf,
}

fn tree_error(path: &Path, reason: impl Into<String>) -> FolderError {
    FolderError::Manifest {
        path: path.to_owned(),
        reason: reason.into(),
    }
}

/// The entries of `dir`, sorted by name, each a real folder or a regular file; a link or any
/// other kind is refused.
fn tree_entries(dir: &Path) -> Result<Vec<(std::ffi::OsString, bool)>, FolderError> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(dir).map_err(io_error(dir))? {
        let entry = entry.map_err(io_error(dir))?;
        let kind = entry.file_type().map_err(io_error(&entry.path()))?;
        if kind.is_symlink() {
            return Err(FolderError::Link(entry.path()));
        }
        if !kind.is_dir() && !kind.is_file() {
            return Err(FolderError::NotFile(entry.path()));
        }
        entries.push((entry.file_name(), kind.is_dir()));
    }
    entries.sort();
    Ok(entries)
}

/// Bounds kept across a whole tree walk.
#[derive(Default)]
struct Budget {
    bytes: u64,
    entries: usize,
}

impl Budget {
    fn take(&mut self, at: &Path, bytes: u64) -> Result<(), FolderError> {
        self.entries += 1;
        self.bytes += bytes;
        if self.entries > TREE_ENTRIES_MAX {
            return Err(tree_error(
                at,
                format!("the plugin's folder holds over {TREE_ENTRIES_MAX} entries"),
            ));
        }
        if self.bytes > TREE_MAX {
            return Err(FolderError::TooBig {
                path: at.to_owned(),
                limit: TREE_MAX,
            });
        }
        Ok(())
    }
}

/// Copies `from` into the new folder `to`: folders 0700, files 0700 when executable and 0600
/// otherwise, with inherited extended ACLs cleared; no link is followed or copied.
fn copy_tree(from: &Path, to: &Path, budget: &mut Budget) -> Result<(), FolderError> {
    use std::os::fd::AsRawFd as _;
    use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};
    fs::DirBuilder::new()
        .mode(0o700)
        .create(to)
        .map_err(io_error(to))?;
    clear_dir_acl(to)?;
    for (name, is_dir) in tree_entries(from)? {
        let (source, target) = (from.join(&name), to.join(&name));
        if is_dir {
            budget.take(&source, 0)?;
            copy_tree(&source, &target, budget)?;
            continue;
        }
        let file = open_no_follow(&source)?;
        let meta = file.metadata().map_err(io_error(&source))?;
        budget.take(&source, meta.len())?;
        let mode = if meta.permissions().mode() & 0o111 != 0 {
            0o700
        } else {
            0o600
        };
        let mut out = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(mode)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&target)
            .map_err(io_error(&target))?;
        clear_fd_acl(out.as_raw_fd()).map_err(io_error(&target))?;
        let copied =
            io::copy(&mut file.take(meta.len() + 1), &mut out).map_err(io_error(&target))?;
        if copied != meta.len() {
            return Err(tree_error(&source, "it changed while it was copied"));
        }
    }
    Ok(())
}

/// One entry of a plugin folder read whole for an import (PLUG-DIR-1), by its path inside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TreeEntry {
    Folder(PathBuf),
    File {
        path: PathBuf,
        bytes: Vec<u8>,
        executable: bool,
    },
}

/// The plugin folder `dir` read whole for an import, under the enable bounds (10,000 entries,
/// 512 MiB): each folder before what it holds, each file with its bytes and executable bit. A
/// link or special file anywhere, `dir` itself included, is refused; nothing is followed.
pub fn read_tree(dir: &Path) -> Result<Vec<TreeEntry>, FolderError> {
    real_dir(dir)?;
    let root = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(dir)
        .map_err(io_error(dir))?;
    let mut found = Vec::new();
    read_tree_into(
        &root,
        dir,
        Path::new(""),
        &mut found,
        &mut Budget::default(),
    )?;
    Ok(found)
}

/// Reads the folder open as `folder`, `dir`/`rel`, into `found`. Each entry is opened by
/// descriptor from its folder with no link followed and judged by what was opened, so a folder
/// swapped for a link after its listing is refused (the walk Find in Files takes, 04-search.md).
fn read_tree_into(
    folder: &File,
    dir: &Path,
    rel: &Path,
    found: &mut Vec<TreeEntry>,
    budget: &mut Budget,
) -> Result<(), FolderError> {
    use std::os::unix::fs::PermissionsExt as _;
    let names = names_at(folder, &dir.join(rel))?;
    #[cfg(test)]
    tests::after_listing(&dir.join(rel));
    for name in names {
        let path = rel.join(&name);
        let source = dir.join(&path);
        // No deeper than a path can name, as the copy that enables it needs: one descriptor
        // stays open per level.
        if source.as_os_str().len() >= libc::PATH_MAX as usize {
            return Err(io_error(&source)(io::Error::from_raw_os_error(
                libc::ENAMETOOLONG,
            )));
        }
        let entry = open_at(
            folder,
            &name,
            libc::O_RDONLY | libc::O_NONBLOCK | libc::O_NOCTTY,
            &source,
        )?;
        if entry.metadata().map_err(io_error(&source))?.is_dir() {
            budget.take(&source, 0)?;
            found.push(TreeEntry::Folder(path.clone()));
            read_tree_into(&entry, dir, &path, found, budget)?;
            continue;
        }
        let file = regular(entry, &source)?;
        let meta = file.metadata().map_err(io_error(&source))?;
        budget.take(&source, meta.len())?;
        let mut bytes = Vec::new();
        file.take(meta.len() + 1)
            .read_to_end(&mut bytes)
            .map_err(io_error(&source))?;
        if bytes.len() as u64 != meta.len() {
            return Err(tree_error(&source, "it changed while it was read"));
        }
        found.push(TreeEntry::File {
            path,
            bytes,
            executable: meta.permissions().mode() & 0o111 != 0,
        });
    }
    Ok(())
}

/// The SHA-256 of a tree, lowercase hex: every entry's relative path, kind (folder, file,
/// executable file) and bytes, in name order. No link is followed.
pub fn tree_hash(dir: &Path) -> Result<String, FolderError> {
    tree_digest(dir).map(|(hash, _)| hash)
}

/// Each file's (device, inode) as the hash read it, by its path relative to the tree.
type Identities = HashMap<PathBuf, (u64, u64)>;

/// [`tree_hash`], with the identity of every file it read.
fn tree_digest(dir: &Path) -> Result<(String, Identities), FolderError> {
    fn walk(
        dir: &Path,
        relative: &Path,
        hasher: &mut Sha256,
        budget: &mut Budget,
        ids: &mut Identities,
    ) -> Result<(), FolderError> {
        use std::os::unix::ffi::OsStrExt as _;
        use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
        for (name, is_dir) in tree_entries(dir)? {
            let (path, inside) = (dir.join(&name), relative.join(&name));
            let bytes = inside.as_os_str().as_bytes();
            hasher.update((bytes.len() as u64).to_be_bytes());
            hasher.update(bytes);
            if is_dir {
                budget.take(&path, 0)?;
                hasher.update(b"d");
                walk(&path, &inside, hasher, budget, ids)?;
                continue;
            }
            let file = open_no_follow(&path)?;
            let meta = file.metadata().map_err(io_error(&path))?;
            budget.take(&path, meta.len())?;
            ids.insert(inside.clone(), (meta.dev(), meta.ino()));
            let kind = if meta.permissions().mode() & 0o111 != 0 {
                b"x"
            } else {
                b"f"
            };
            hasher.update(kind);
            hasher.update(meta.len().to_be_bytes());
            let total = hash_file(file, hasher).map_err(io_error(&path))?;
            if total != meta.len() {
                return Err(tree_error(&path, "it changed while it was read"));
            }
        }
        Ok(())
    }
    real_dir(dir)?;
    let mut hasher = Sha256::new();
    let mut ids = Identities::new();
    walk(
        dir,
        Path::new(""),
        &mut hasher,
        &mut Budget::default(),
        &mut ids,
    )?;
    Ok((hex::encode(hasher.finalize()), ids))
}

/// The private store's folder for a plugin: `store` must be a real folder this user owns with
/// no access for anyone else, made 0700 when missing.
fn store_dir(store: &Path) -> Result<(), FolderError> {
    use std::os::unix::fs::{DirBuilderExt as _, MetadataExt as _, PermissionsExt as _};
    match fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(store)
    {
        Ok(()) => {}
        Err(e) => return Err(io_error(store)(e)),
    }
    real_dir(store)?;
    let meta = fs::symlink_metadata(store).map_err(io_error(store))?;
    // SAFETY: `getuid` takes no arguments, touches no memory and cannot fail.
    let me = unsafe { libc::getuid() };
    if meta.uid() != me {
        return Err(tree_error(store, "the plugin store is not this user's"));
    }
    if meta.permissions().mode() & 0o077 != 0 {
        fs::set_permissions(store, fs::Permissions::from_mode(0o700)).map_err(io_error(store))?;
    }
    clear_dir_acl(store)?;
    Ok(())
}

/// Clears any inherited extended ACL on a real directory without following symlinks.
fn clear_dir_acl(dir: &Path) -> Result<(), FolderError> {
    use std::os::fd::AsRawFd as _;
    let handle = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(dir)
        .map_err(io_error(dir))?;
    clear_fd_acl(handle.as_raw_fd()).map_err(io_error(dir))
}

/// Installs an empty extended ACL on `fd` (`chmod -N` equivalent), dropping any inherited ACEs.
/// A volume that does not support ACLs (`ENOTSUP`) has none to drop.
fn clear_fd_acl(fd: libc::c_int) -> io::Result<()> {
    unsafe extern "C" {
        fn acl_init(count: libc::c_int) -> *mut libc::c_void;
        fn acl_set_fd(descriptor: libc::c_int, acl: *mut libc::c_void) -> libc::c_int;
        fn acl_free(object: *mut libc::c_void) -> libc::c_int;
    }
    // SAFETY: `acl_init(0)` takes no pointers and returns an owned empty ACL or NULL.
    let empty = unsafe { acl_init(0) };
    if empty.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `fd` is a valid open descriptor borrowed from the caller and `empty` is non-null.
    let rc = unsafe { acl_set_fd(fd, empty) };
    let err = io::Error::last_os_error();
    // SAFETY: `empty` was allocated by `acl_init` and is freed once here.
    unsafe { acl_free(empty) };
    if rc == 0 || err.raw_os_error() == Some(libc::ENOTSUP) {
        Ok(())
    } else {
        Err(err)
    }
}

/// The interpreter a script's `#!` line names, recorded with its identity (main session decision
/// 5, 2026-11-19): the real absolute path of a regular file inside one of `roots` (the folders
/// the sandbox lets a plugin read and run, [`crate::SYSTEM_ROOTS`]), with no link anywhere in
/// it, and never `env`, which would pick the real interpreter through `PATH` at every start. A
/// file without `#!` has none.
fn interpreter(executable: &Path, roots: &[&Path]) -> Result<Option<Interpreter>, FolderError> {
    let mut head = Vec::new();
    open_no_follow(executable)?
        .take(512)
        .read_to_end(&mut head)
        .map_err(io_error(executable))?;
    let Some(line) = head.strip_prefix(b"#!") else {
        return Ok(None);
    };
    let line = line.split(|&b| b == b'\n').next().unwrap_or_default();
    let first = String::from_utf8_lossy(line)
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_owned();
    let path = PathBuf::from(&first);
    let refuse = |why: &str| {
        Err(tree_error(
            executable,
            format!("its interpreter {first:?} {why}"),
        ))
    };
    if !path.is_absolute() || fs::canonicalize(&path).ok().as_deref() != Some(path.as_path()) {
        return refuse("must be the real absolute path of a file, with no link in it");
    }
    if path.file_name().is_some_and(|name| name == "env") {
        return refuse("is env: name the real interpreter's absolute path");
    }
    if !roots.iter().any(|root| path.starts_with(root)) {
        return refuse("must be in a system folder the plugin may read");
    }
    Interpreter::read(&path).map(Some)
}

/// Enabling: copies `plugin`'s whole folder into `store/<folder>` (replacing an earlier copy),
/// hashes the copy, never the original, and reads the copy's interpreter (red team P2).
/// `roots` are where a script's interpreter may be ([`interpreter`]). Under the store lock.
pub fn approve(plugin: &Installed, store: &Path, roots: &[&Path]) -> Result<Approval, FolderError> {
    let _store = store_lock();
    store_dir(store)?;
    let staged = store.join(format!(".{}.{}", plugin.folder, std::process::id()));
    if fs::symlink_metadata(&staged).is_ok() {
        fs::remove_dir_all(&staged).map_err(io_error(&staged))?;
    }
    let copied = copy_tree(&plugin.dir, &staged, &mut Budget::default());
    if let Err(e) = copied {
        fs::remove_dir_all(&staged).ok();
        return Err(e);
    }
    let copy = store.join(&plugin.folder);
    if fs::symlink_metadata(&copy).is_ok() {
        fs::remove_dir_all(&copy).map_err(io_error(&copy))?;
    }
    fs::rename(&staged, &copy).map_err(io_error(&copy))?;
    let copied = read_plugin(&copy)?;
    Ok(Approval {
        interpreter: interpreter(&copied.executable, roots)?,
        tree: tree_hash(&copy)?,
    })
}

/// Which plugins the user enabled: folder name → what was approved (PLUG-ENABLE-1).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Enabled(BTreeMap<String, Approval>);

impl Enabled {
    fn path(root: &Path) -> PathBuf {
        root.join(Self::relative())
    }

    /// The record in `root`; none when it is missing. A damaged record enables nothing.
    pub fn load(root: &Path) -> Enabled {
        let path = Self::path(root);
        match read_bounded(&path, RECORD_MAX) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map(Enabled)
                .unwrap_or_else(|e| {
                    log::warn!("{}: {e}; no plugin is enabled", path.display());
                    Enabled::default()
                }),
            Err(FolderError::Io { source, .. }) if source.kind() == io::ErrorKind::NotFound => {
                Enabled::default()
            }
            Err(e) => {
                log::warn!("{e}; no plugin is enabled");
                Enabled::default()
            }
        }
    }

    /// Where the record lives in the plugins folder; Tessera writes it there through its
    /// settings door (`safe_save::settings::Root`, PLUG-ENABLE-1).
    pub fn relative() -> PathBuf {
        Path::new("Config").join(RECORD)
    }

    /// The record's bytes as written.
    pub fn to_bytes(&self) -> Vec<u8> {
        serde_json::to_vec_pretty(&self.0).expect("a map of strings to plain records serializes")
    }

    /// At every start, under the store lock and right before the spawn: `folder`'s private copy
    /// in `store`, when it is enabled, the copy's tree still hashes to what was approved, the
    /// executable its manifest names opens with no link anywhere in its path as the very file
    /// the hash read, and a script's interpreter is still the file recorded at Enable (device,
    /// inode and hash; main session decision 5, 2026-11-19); otherwise why not.
    pub fn verify(&self, folder: &str, store: &Path) -> Result<Copy, FolderError> {
        use std::os::unix::fs::MetadataExt as _;
        let dir = store.join(folder);
        let approval = self
            .0
            .get(folder)
            .ok_or_else(|| tree_error(&dir, "it is not enabled"))?;
        let (tree, ids) = tree_digest(&dir)?;
        if tree != approval.tree {
            return Err(tree_error(
                &dir,
                "its private copy changed since it was enabled; enable it again",
            ));
        }
        let copied = read_plugin(&dir)?;
        let relative = copied
            .executable
            .strip_prefix(&dir)
            .map_err(|_| tree_error(&copied.executable, "the executable is outside its copy"))?;
        let meta = open_no_link(&copied.executable)?
            .metadata()
            .map_err(io_error(&copied.executable))?;
        if ids.get(relative) != Some(&(meta.dev(), meta.ino())) {
            return Err(tree_error(
                &copied.executable,
                "the executable is not the file that was checked",
            ));
        }
        if let Some(recorded) = &approval.interpreter
            && Interpreter::read(&recorded.path).ok().as_ref() != Some(recorded)
        {
            return Err(tree_error(
                &recorded.path,
                "its interpreter changed since it was enabled; enable it again",
            ));
        }
        Ok(Copy {
            executable: copied.executable,
            dir,
        })
    }

    /// Whether `folder` has an entry.
    pub fn lists(&self, folder: &str) -> bool {
        self.0.contains_key(folder)
    }

    pub fn enable(&mut self, folder: &str, approval: Approval) {
        self.0.insert(folder.to_owned(), approval);
    }

    pub fn disable(&mut self, folder: &str) {
        self.0.remove(folder);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt as _, symlink};

    fn plugin(root: &Path, name: &str, manifest: &str) -> PathBuf {
        let dir = root.join(name);
        fs::create_dir_all(&dir).expect("dir");
        fs::write(dir.join("plugin.toml"), manifest).expect("manifest");
        let exe = dir.join("run");
        fs::write(&exe, "#!/bin/sh\n").expect("exe");
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).expect("chmod");
        dir
    }

    const GOOD: &str = "protocol = \"tessera-plugin/1\"\nexecutable = \"run\"\n";

    type Hook = Box<dyn FnMut(&Path)>;

    thread_local! {
        /// Runs after `read_tree` lists a folder and before it reads what the listing named.
        static AFTER_LISTING: std::cell::RefCell<Option<Hook>> =
            const { std::cell::RefCell::new(None) };
    }

    pub(super) fn after_listing(dir: &Path) {
        AFTER_LISTING.with_borrow_mut(|hook| {
            if let Some(hook) = hook {
                hook(dir);
            }
        });
    }

    fn mkfifo(path: &Path) {
        use std::os::unix::ffi::OsStrExt as _;
        let name = std::ffi::CString::new(path.as_os_str().as_bytes()).expect("no NUL");
        // SAFETY: `name` is a valid NUL-terminated path.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0, "mkfifo");
    }

    /// Audit 0.6.0 (import runs on the UI thread): a FIFO where the manifest or the executable
    /// should be is refused at once. Opened without `O_NONBLOCK`, it blocked until a writer came.
    #[test]
    fn a_fifo_in_a_plugin_folder_is_refused_without_blocking() {
        let root = tempfile::tempdir().expect("tmp");
        let manifest = plugin(root.path(), "manifest", GOOD);
        fs::remove_file(manifest.join("plugin.toml")).expect("rm");
        mkfifo(&manifest.join("plugin.toml"));
        let executable = plugin(root.path(), "executable", GOOD);
        fs::remove_file(executable.join("run")).expect("rm");
        mkfifo(&executable.join("run"));
        for (dir, fifo) in [
            (manifest.clone(), manifest.join("plugin.toml")),
            (executable.clone(), executable.join("run")),
        ] {
            let (sender, receiver) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                sender.send(read_plugin(&dir).map(|_| ())).ok();
            });
            let read = receiver.recv_timeout(std::time::Duration::from_secs(2));
            if read.is_err() {
                // Lets a blocked open go without blocking here if the reader already exited.
                drop(
                    OpenOptions::new()
                        .write(true)
                        .custom_flags(libc::O_NONBLOCK)
                        .open(&fifo),
                );
            }
            assert!(
                matches!(read, Ok(Err(FolderError::NotFile(_)))),
                "{}: {read:?}",
                fifo.display()
            );
        }
    }

    /// Audit 0.6.0: a subfolder swapped for a link to a folder outside, between its parent's
    /// listing and the descent into it, is refused. Walked by path, the descent followed the link
    /// and returned the outside folder's file as the plugin's.
    #[test]
    fn a_subfolder_swapped_for_a_link_after_its_listing_is_refused() {
        let root = tempfile::tempdir().expect("tmp");
        let base = fs::canonicalize(root.path()).expect("real");
        let dir = plugin(&base, "p", GOOD);
        fs::create_dir(dir.join("zsub")).expect("zsub");
        fs::write(dir.join("zsub/file"), "mine").expect("file");
        let outside = base.join("outside");
        fs::create_dir(&outside).expect("outside");
        fs::write(outside.join("marker"), "TESSERA-DUMMY").expect("marker");
        let parked = base.join("parked");
        let (top, sub) = (dir.clone(), dir.join("zsub"));
        AFTER_LISTING.with_borrow_mut(|hook| {
            *hook = Some(Box::new(move |listed: &Path| {
                if listed == top && !parked.exists() {
                    fs::rename(&sub, &parked).expect("park");
                    symlink(&outside, &sub).expect("link");
                }
            }));
        });
        let read = read_tree(&dir);
        AFTER_LISTING.with_borrow_mut(|hook| *hook = None);
        assert!(
            fs::symlink_metadata(dir.join("zsub"))
                .expect("swapped")
                .file_type()
                .is_symlink(),
            "the swap ran"
        );
        assert!(matches!(read, Err(FolderError::Link(_))), "{read:?}");
    }

    /// PLUG-DIR-1, import: a folder is read whole, each folder before its entries, with the
    /// executable bit; a link anywhere in it, or the folder itself a link, is refused.
    #[test]
    fn a_tree_is_read_whole_and_links_are_refused() {
        let root = tempfile::tempdir().expect("tmp");
        let dir = plugin(root.path(), "p", GOOD);
        fs::create_dir(dir.join("lib")).expect("lib");
        fs::write(dir.join("lib/data"), "d").expect("data");
        let tree = read_tree(&dir).expect("read");
        assert_eq!(
            tree,
            [
                TreeEntry::Folder("lib".into()),
                TreeEntry::File {
                    path: "lib/data".into(),
                    bytes: b"d".to_vec(),
                    executable: false
                },
                TreeEntry::File {
                    path: "plugin.toml".into(),
                    bytes: GOOD.as_bytes().to_vec(),
                    executable: false
                },
                TreeEntry::File {
                    path: "run".into(),
                    bytes: b"#!/bin/sh\n".to_vec(),
                    executable: true
                },
            ]
        );
        symlink("/etc/hosts", dir.join("lib/hosts")).expect("link");
        assert!(matches!(read_tree(&dir), Err(FolderError::Link(_))));
        symlink(&dir, root.path().join("alias")).expect("link");
        assert!(matches!(
            read_tree(&root.path().join("alias")),
            Err(FolderError::Link(_))
        ));
    }

    /// PLUG-DIR-1: one folder per plugin, `Config` and `disabled` skipped, sorted.
    #[test]
    fn discover_reads_each_folder_and_skips_reserved_ones() {
        let root = tempfile::tempdir().expect("tmp");
        plugin(root.path(), "b", GOOD);
        plugin(root.path(), "a", GOOD);
        plugin(root.path(), "Config", GOOD);
        plugin(root.path(), "disabled", GOOD);
        let found = discover(root.path()).expect("discover");
        let names: Vec<_> = found
            .iter()
            .map(|(name, p)| {
                assert_eq!(&p.as_ref().expect("valid").folder, name);
                name.clone()
            })
            .collect();
        assert_eq!(names, ["a", "b"]);
        assert!(
            discover(&root.path().join("missing"))
                .expect("ok")
                .is_empty()
        );
    }

    /// Red team R4: links, escapes, oversized or foreign manifests are refused.
    #[test]
    fn folder_tricks_are_refused() {
        let root = tempfile::tempdir().expect("tmp");
        let outside = tempfile::tempdir().expect("tmp");
        let real = plugin(outside.path(), "real", GOOD);
        symlink(&real, root.path().join("linked")).expect("link");
        let dir = plugin(root.path(), "linked-exe", GOOD);
        fs::remove_file(dir.join("run")).expect("rm");
        symlink(real.join("run"), dir.join("run")).expect("link");
        let dir = plugin(root.path(), "linked-manifest", GOOD);
        fs::remove_file(dir.join("plugin.toml")).expect("rm");
        symlink(real.join("plugin.toml"), dir.join("plugin.toml")).expect("link");
        plugin(
            root.path(),
            "escape",
            "protocol = \"tessera-plugin/1\"\nexecutable = \"../escape/run\"\n",
        );
        plugin(
            root.path(),
            "absolute",
            "protocol = \"tessera-plugin/1\"\nexecutable = \"/bin/sh\"\n",
        );
        plugin(
            root.path(),
            "old",
            "protocol = \"tessera-plugin/0\"\nexecutable = \"run\"\n",
        );
        let big = format!("{GOOD}description = \"{}\"\n", "x".repeat(70_000));
        plugin(root.path(), "big", &big);
        let dir = plugin(root.path(), "noexec", GOOD);
        fs::set_permissions(dir.join("run"), fs::Permissions::from_mode(0o644)).expect("chmod");
        for (_, result) in discover(root.path()).expect("discover") {
            let error = result.expect_err("every folder here is refused");
            let text = error.to_string();
            match &error {
                FolderError::Link(_)
                | FolderError::TooBig { .. }
                | FolderError::Manifest { .. } => {}
                other => panic!("unexpected {other:?}"),
            }
            assert!(!text.is_empty());
        }
        assert_eq!(discover(root.path()).expect("discover").len(), 8);
    }

    /// PLUG-ENABLE-1 and red team P2: enabling copies the folder into the private store and
    /// binds the copy's tree; the original changing afterwards changes nothing that runs; a
    /// changed copy is refused; the record survives a reload.
    #[test]
    fn enabling_copies_and_binds_the_tree() {
        use std::os::unix::fs::MetadataExt as _;
        let tmp = tempfile::tempdir().expect("tmp");
        // The start check opens the executable with no link in its path: /var is one.
        let root = fs::canonicalize(tmp.path()).expect("real");
        let root = root.as_path();
        let store = root.join("store");
        let dir = plugin(root, "p", GOOD);
        fs::create_dir_all(dir.join("lib")).expect("lib");
        fs::write(dir.join("lib").join("code.sh"), "good").expect("code");
        let installed = read_plugin(&dir).expect("valid");
        let mut enabled = Enabled::load(root);
        assert!(
            enabled.verify("p", &store).is_err(),
            "installed is not enabled"
        );
        let approval = approve(&installed, &store, &[Path::new("/bin")]).expect("approve");
        assert_eq!(
            approval.interpreter.as_ref().map(|i| i.path.clone()),
            Some(PathBuf::from("/bin/sh"))
        );
        assert_eq!(
            fs::metadata(&store).expect("store").mode() & 0o777,
            0o700,
            "the store is private"
        );
        enabled.enable("p", approval);
        fs::create_dir_all(root.join("Config")).expect("Config");
        fs::write(root.join(Enabled::relative()), enabled.to_bytes()).expect("save");
        let reloaded = Enabled::load(root);
        let copy = reloaded.verify("p", &store).expect("verified");
        assert_eq!(copy.dir, store.join("p"));
        assert_eq!(copy.executable, store.join("p").join("run"));

        fs::write(&installed.executable, "#!/bin/sh\necho swapped\n").expect("swap");
        fs::write(dir.join("lib").join("code.sh"), "evil").expect("swap");
        assert_eq!(reloaded.verify("p", &store).expect("still verified"), copy);
        assert_eq!(
            fs::read(copy.dir.join("lib").join("code.sh")).expect("read"),
            b"good"
        );

        fs::write(copy.dir.join("lib").join("code.sh"), "evil").expect("tamper");
        let refused = reloaded.verify("p", &store).expect_err("a changed copy");
        assert!(refused.to_string().contains("changed"), "{refused}");
        fs::write(copy.dir.join("lib").join("code.sh"), "good").expect("put back");
        fs::write(copy.dir.join("new"), "").expect("add");
        assert!(reloaded.verify("p", &store).is_err(), "an added file");

        assert!(reloaded.lists("p"));
        let mut reloaded = reloaded;
        reloaded.disable("p");
        assert!(!reloaded.lists("p"));
    }

    /// Audit 0.5.1: inheritable extended ACLs on an ancestor of the plugin store are cleared from
    /// both the store directory and every copied directory/file.
    #[test]
    fn enabling_clears_inherited_acls() {
        use std::os::fd::AsRawFd as _;
        unsafe extern "C" {
            fn acl_get_fd_np(descriptor: libc::c_int, kind: libc::c_int) -> *mut libc::c_void;
            fn acl_free(object: *mut libc::c_void) -> libc::c_int;
        }
        const ACL_TYPE_EXTENDED: libc::c_int = 0x0000_0100;

        let root = tempfile::tempdir().expect("tmp");
        let base = fs::canonicalize(root.path()).expect("real");
        let parent = base.join("acl-parent");
        fs::create_dir(&parent).expect("parent");
        let applied = std::process::Command::new("/bin/chmod")
            .args([
                "+a",
                "everyone allow list,search,add_file,add_subdirectory,read,write,file_inherit,directory_inherit",
            ])
            .arg(&parent)
            .status()
            .is_ok_and(|s| s.success());
        if !applied {
            return;
        }
        let dir = plugin(&base, "p", GOOD);
        fs::create_dir(dir.join("lib")).expect("lib");
        fs::write(dir.join("lib").join("helper.sh"), "echo hi\n").expect("helper");
        // Positive control: verify the parent actually carries the extended ACL.
        let parent_f = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(&parent)
            .expect("open parent");
        // SAFETY: `parent_f.as_raw_fd()` is a valid open descriptor; returned ACL is freed.
        let parent_acl = unsafe { acl_get_fd_np(parent_f.as_raw_fd(), ACL_TYPE_EXTENDED) };
        assert!(!parent_acl.is_null(), "parent should carry the test ACL");
        // SAFETY: `parent_acl` is non-null and owned by this test.
        unsafe { acl_free(parent_acl) };

        let installed = read_plugin(&dir).expect("valid");
        let store = parent.join("store");
        approve(&installed, &store, &[Path::new("/bin")]).expect("approve");

        for target in [
            store.clone(),
            store.join("p"),
            store.join("p/lib"),
            store.join("p/run"),
            store.join("p/lib/helper.sh"),
        ] {
            let f = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW)
                .open(&target)
                .expect("open target");
            // SAFETY: `f.as_raw_fd()` is a valid open descriptor; returned ACL (if any) is freed.
            let acl = unsafe { acl_get_fd_np(f.as_raw_fd(), ACL_TYPE_EXTENDED) };
            let err = io::Error::last_os_error().raw_os_error();
            if !acl.is_null() {
                // SAFETY: `acl` was returned by `acl_get_fd_np` above.
                unsafe { acl_free(acl) };
                panic!("expected no inherited ACL on {}", target.display());
            }
            assert_eq!(
                err,
                Some(libc::ENOENT),
                "expected ENOENT (no ACL) on {}",
                target.display()
            );
        }
    }

    /// Red team P2 and decision 5: a script's interpreter is the real absolute path of a file in a
    /// system root, never `env`, and a link inside the plugin's folder is not copied.
    #[test]
    fn a_script_interpreter_is_a_system_path() {
        let root = tempfile::tempdir().expect("tmp");
        let home = fs::canonicalize(root.path()).expect("real");
        let store = home.join("store");
        let tool = home.join("python");
        fs::write(&tool, "").expect("tool");
        for (line, ok) in [
            ("#!/bin/sh\n".to_owned(), true),
            // `env` resolves the real interpreter through PATH at every start (decision 5).
            ("#!/usr/bin/env python3\n".to_owned(), false),
            (format!("#!{}\n", tool.display()), false),
            ("#!python3\n".to_owned(), false),
            ("#!/no/such/interpreter\n".to_owned(), false),
        ] {
            let dir = plugin(&home, "s", GOOD);
            fs::write(dir.join("run"), &line).expect("script");
            let installed = read_plugin(&dir).expect("valid");
            let roots: Vec<&Path> = crate::SYSTEM_ROOTS.iter().map(Path::new).collect();
            let approved = approve(&installed, &store, &roots);
            assert_eq!(approved.is_ok(), ok, "{line:?}: {approved:?}");
        }
        let dir = plugin(&home, "linked", GOOD);
        symlink(&tool, dir.join("lib")).expect("link");
        let installed = read_plugin(&dir).expect("valid");
        assert!(matches!(
            approve(&installed, &store, &[Path::new("/bin")]),
            Err(FolderError::Link(_))
        ));
    }

    /// Main session decision 5 (2026-11-19): the interpreter recorded at Enable is checked again
    /// at every start, by device, inode and hash; one swapped after Enable does not run.
    #[test]
    fn an_interpreter_swapped_after_enable_is_refused() {
        let root = tempfile::tempdir().expect("tmp");
        let base = fs::canonicalize(root.path()).expect("real");
        let (store, tools) = (base.join("store"), base.join("tools"));
        fs::create_dir_all(&tools).expect("tools");
        let shell = tools.join("sh");
        fs::copy("/bin/sh", &shell).expect("shell");
        let dir = plugin(&base, "s", GOOD);
        fs::write(dir.join("run"), format!("#!{}\n", shell.display())).expect("script");
        let installed = read_plugin(&dir).expect("valid");
        let approval = approve(&installed, &store, &[&tools]).expect("approve");
        let mut enabled = Enabled::default();
        enabled.enable("s", approval);
        enabled
            .verify("s", &store)
            .expect("verified before the swap");

        let swapped = tools.join("sh.new");
        fs::write(&swapped, "#!/bin/sh\necho swapped\n").expect("swap");
        fs::set_permissions(&swapped, fs::Permissions::from_mode(0o755)).expect("chmod");
        fs::rename(&swapped, &shell).expect("swapped in");
        let refused = enabled.verify("s", &store);
        assert!(
            refused.is_err(),
            "the swapped interpreter would run: {refused:?}"
        );
    }

    #[test]
    fn a_damaged_record_enables_nothing() {
        let root = tempfile::tempdir().expect("tmp");
        fs::create_dir_all(root.path().join("Config")).expect("dir");
        fs::write(root.path().join("Config").join(RECORD), "{not json").expect("write");
        assert_eq!(Enabled::load(root.path()), Enabled::default());
    }
}
