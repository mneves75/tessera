//! The settings door (owner decision, 2026-11-17: one settings door; links are refused): every
//! read, write, seed, listing and folder creation in Tessera's settings folder goes through a
//! [`Root`]. Documented in docs/spec/03-editing.md, "The settings door".
//!
//! This first version keeps the path-based behavior the call sites had (`themes.rs`, `udls.rs`
//! at 8c73df3), so the checker in `settings_checker.rs` has the old behavior to be red against.

use std::ffi::OsString;
use std::io::Read as _;
use std::path::{Path, PathBuf};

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
    path: PathBuf,
}

/// The settings folder.
#[derive(Debug)]
pub struct Root {
    path: PathBuf,
}

impl Root {
    /// The settings folder at `path`, made when missing.
    pub fn open(path: &Path) -> Result<Root> {
        at(Step::Open, Path::new(""));
        std::fs::create_dir_all(path).map_err(|error| Error::io(path, error))?;
        Ok(Root {
            path: path.to_owned(),
        })
    }

    /// The folder's path, for messages and for opening it in the Finder.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The bytes of the regular file `rel`, at most `limit` of them.
    pub fn read(&self, rel: &Path, limit: usize) -> Result<Vec<u8>> {
        let path = self.path.join(rel);
        at(Step::Open, rel);
        let file = {
            use std::os::unix::fs::OpenOptionsExt as _;
            std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&path)
                .map_err(|error| Error::io(&path, error))?
        };
        at(Step::Check, rel);
        if !file
            .metadata()
            .map_err(|error| Error::io(&path, error))?
            .is_file()
        {
            return Err(Error::NotAFile(path));
        }
        bounded(file, limit, &path)
    }

    /// The regular files of the folder `rel`, by name.
    pub fn list(&self, rel: &Path) -> Result<Listing> {
        let path = self.path.join(rel);
        at(Step::Open, rel);
        let mut listing = Listing::default();
        for entry in std::fs::read_dir(&path).map_err(|error| Error::io(&path, error))? {
            at(Step::Check, rel);
            let entry = entry.map_err(|error| Error::io(&path, error))?;
            listing.files.push(entry.file_name());
        }
        listing.files.sort();
        Ok(listing)
    }

    /// `bytes` as the file `rel`, replacing what is there.
    pub fn write(&self, rel: &Path, bytes: &[u8]) -> Result<()> {
        let target = self.path.join(rel);
        let unresolved = || Error::Name(rel.to_owned());
        at(Step::Open, rel);
        let relative = rel.parent().ok_or_else(unresolved)?;
        let name = rel.file_name().ok_or_else(unresolved)?;
        let expected = self
            .path
            .canonicalize()
            .map_err(|error| Error::io(&self.path, error))?
            .join(relative);
        let failed =
            |error: crate::SaveError| Error::io(&target, std::io::Error::other(error.to_string()));
        let binding = crate::FileBinding::unfollowed(&expected, name).map_err(failed)?;
        at(Step::Check, rel);
        at(Step::Rename, rel);
        crate::write_atomically(&expected.join(name), bytes, &binding).map_err(failed)?;
        Ok(())
    }

    /// `bytes` as the file `rel` when no entry is there.
    pub fn seed(&self, rel: &Path, bytes: &[u8]) -> Result<Seeded> {
        let target = self.path.join(rel);
        at(Step::Open, rel);
        at(Step::Rename, rel);
        std::fs::write(&target, bytes).map_err(|error| Error::io(&target, error))?;
        Ok(Seeded::Written)
    }

    /// Makes the folder `rel`; whether it was missing.
    pub fn create_dir(&self, rel: &Path) -> Result<bool> {
        let path = self.path.join(rel);
        at(Step::Open, rel);
        let existed = path.exists();
        std::fs::create_dir_all(&path).map_err(|error| Error::io(&path, error))?;
        Ok(!existed)
    }

    /// Whether the entry `rel` is the very file `source` was read from.
    pub fn holds(&self, rel: &Path, source: &Source) -> bool {
        let (Some(a), Some(b)) = (
            crate::FileId::of(&source.path),
            crate::FileId::of(&self.path.join(rel)),
        ) else {
            return false;
        };
        a.is(&b)
    }
}

/// The regular file at `path` (outside the settings folder; a link there is followed, as the
/// open panel follows one), at most `limit` bytes, opened without waiting for a FIFO's writer.
pub fn read_source(path: &Path, limit: usize) -> Result<Source> {
    let file = {
        use std::os::unix::fs::OpenOptionsExt as _;
        std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC)
            .open(path)
            .map_err(|error| Error::io(path, error))?
    };
    if !file
        .metadata()
        .map_err(|error| Error::io(path, error))?
        .is_file()
    {
        return Err(Error::NotAFile(path.to_owned()));
    }
    Ok(Source {
        bytes: bounded(file, limit, path)?,
        path: path.to_owned(),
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
    /// The folder or file is open; before what was opened is checked.
    Check,
    /// Checked; before the bytes go in by name.
    Rename,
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
