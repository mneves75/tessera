//! Making a run's snapshot: a filtered clone of the vault (Agent Notes), or the text of open
//! documents (Tessera), plus the baseline copy and hashes.

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;

use crate::exclude::{TRASH, is_disallowed};
use crate::{Error, ExcludeSet, RelPath, RunWorkspace, hash, io_error};

/// What a vault snapshot took and left out.
#[derive(Clone, Debug, Default)]
pub struct SnapshotReport {
    /// Files in the snapshot.
    pub files: usize,
    /// Excluded notes, and attachments only excluded notes reference.
    pub excluded: Vec<RelPath>,
    /// Files whose names a run cannot carry (not UTF-8, not NFC, lookalike characters).
    pub skipped: Vec<PathBuf>,
    /// Files cloned (`clonefile`, `FICLONE`) and files copied byte by byte.
    pub cloned: usize,
    pub copied: usize,
}

/// One open document for a Tessera snapshot: its current text, unsaved edits included.
#[derive(Clone, Debug)]
pub struct Document {
    /// `None` for a document never saved, such as "new 1".
    pub path: Option<PathBuf>,
    pub title: String,
    pub text: String,
}

/// Where a Tessera snapshot file came from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DocumentSource {
    File(PathBuf),
    Untitled(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CopyMethod {
    Cloned,
    Copied,
}

/// The files under `root` a run may carry. Hidden entries, the root's `Trash/`, links and
/// special files are passed over and never followed; names a [`RelPath`] refuses go to `invalid`.
#[derive(Default)]
pub(crate) struct Walk {
    pub(crate) files: Vec<RelPath>,
    pub(crate) invalid: Vec<PathBuf>,
}

pub(crate) fn walk(root: &Path) -> Result<Walk, Error> {
    let mut found = Walk::default();
    walk_into(root, "", &mut found)?;
    found.files.sort();
    found.invalid.sort();
    Ok(found)
}

fn walk_into(root: &Path, prefix: &str, found: &mut Walk) -> Result<(), Error> {
    let folder = if prefix.is_empty() {
        root.to_path_buf()
    } else {
        root.join(prefix)
    };
    for entry in fs::read_dir(&folder).map_err(io_error(&folder))? {
        let entry = entry.map_err(io_error(&folder))?;
        let path = entry.path();
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            found.invalid.push(path);
            continue;
        };
        if name.starts_with('.') || (prefix.is_empty() && name == TRASH) {
            continue;
        }
        let relative = if prefix.is_empty() {
            name.to_owned()
        } else {
            format!("{prefix}/{name}")
        };
        // `DirEntry::file_type` does not follow a link.
        let kind = entry.file_type().map_err(io_error(&path))?;
        if kind.is_dir() {
            walk_into(root, &relative, found)?;
        } else if kind.is_file() {
            match RelPath::new(&relative) {
                Ok(file) => found.files.push(file),
                Err(_) => found.invalid.push(path),
            }
        }
    }
    Ok(())
}

fn is_note(path: &RelPath) -> bool {
    let name = path.file_name().to_ascii_lowercase();
    [".md", ".markdown", ".txt"]
        .iter()
        .any(|extension| name.ends_with(extension))
}

/// An attachment is a file under an `i/` or `files/` folder, at any depth.
fn is_attachment(path: &RelPath) -> bool {
    let mut folders = path.as_str().split('/').rev().skip(1);
    folders.any(|folder| folder == "i" || folder == "files")
}

/// Whether `text` names `attachment` by its relative path or its file name (also with spaces as
/// `%20`), as a whole name: not inside a longer word.
fn references(text: &str, attachment: &RelPath) -> bool {
    let name = attachment.file_name();
    [
        attachment.as_str().to_owned(),
        name.to_owned(),
        name.replace(' ', "%20"),
    ]
    .iter()
    .any(|needle| {
        text.match_indices(needle.as_str()).any(|(at, _)| {
            let word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '.');
            let before = text[..at].chars().next_back();
            let after = text[at + needle.len()..].chars().next();
            !before.is_some_and(word) && !after.is_some_and(char::is_alphanumeric)
        })
    })
}

/// Attachments that only excluded notes reference.
fn orphaned_attachments(
    vault: &Path,
    files: &[RelPath],
    exclude: &ExcludeSet,
) -> Result<BTreeSet<RelPath>, Error> {
    let candidates: Vec<&RelPath> = files
        .iter()
        .filter(|file| is_attachment(file) && !exclude.contains(file))
        .collect();
    let mut by_excluded = vec![false; candidates.len()];
    let mut by_included = vec![false; candidates.len()];
    for note in files.iter().filter(|file| is_note(file)) {
        let path = vault.join(note.as_str());
        let text = String::from_utf8_lossy(&fs::read(&path).map_err(io_error(&path))?).into_owned();
        let flags = if exclude.contains(note) {
            &mut by_excluded
        } else {
            &mut by_included
        };
        for (flag, attachment) in flags.iter_mut().zip(&candidates) {
            *flag = *flag || references(&text, attachment);
        }
    }
    Ok(candidates
        .into_iter()
        .zip(by_excluded.iter().zip(&by_included))
        .filter(|(_, (excluded, included))| **excluded && !**included)
        .map(|(attachment, _)| attachment.clone())
        .collect())
}

impl RunWorkspace {
    /// Agent Notes: a new run `id` under `data` whose snapshot is `vault`, cloned where the file
    /// system can, less hidden entries, `Trash/`, links, `exclude` and the attachments only
    /// excluded notes use.
    pub fn from_vault(
        data: &Path,
        id: &str,
        vault: &Path,
        exclude: &ExcludeSet,
    ) -> Result<(RunWorkspace, SnapshotReport), Error> {
        Self::from_vault_with(data, id, vault, exclude, true)
    }

    /// [`RunWorkspace::from_vault`]; `allow_clone` false forces the plain copy (the test seam).
    pub(crate) fn from_vault_with(
        data: &Path,
        id: &str,
        vault: &Path,
        exclude: &ExcludeSet,
        allow_clone: bool,
    ) -> Result<(RunWorkspace, SnapshotReport), Error> {
        let vault = fs::canonicalize(vault).map_err(io_error(vault))?;
        let data_real = fs::canonicalize(data).map_err(io_error(data))?;
        if data_real.starts_with(&vault) {
            return Err(Error::SnapshotInsideVault);
        }
        let mut run = RunWorkspace::create(data, id)?;
        match run.fill_from_vault(&vault, exclude, allow_clone) {
            Ok(report) => Ok((run, report)),
            Err(error) => {
                // The half-made run holds vault bytes: it goes now rather than at the sweep.
                let _ = fs::remove_dir_all(&run.dir);
                Err(error)
            }
        }
    }

    fn fill_from_vault(
        &mut self,
        vault: &Path,
        exclude: &ExcludeSet,
        allow_clone: bool,
    ) -> Result<SnapshotReport, Error> {
        let found = walk(vault)?;
        let orphans = orphaned_attachments(vault, &found.files, exclude)?;
        let mut report = SnapshotReport {
            skipped: found.invalid,
            ..SnapshotReport::default()
        };
        let snapshot = self.snapshot_dir();
        let mut kept = Vec::new();
        for file in found.files {
            if exclude.contains(&file) || orphans.contains(&file) {
                report.excluded.push(file);
                continue;
            }
            let target = snapshot.join(file.as_str());
            make_parent(&target)?;
            match copy_file(&vault.join(file.as_str()), &target, allow_clone)? {
                CopyMethod::Cloned => report.cloned += 1,
                CopyMethod::Copied => report.copied += 1,
            }
            kept.push(file);
        }
        report.files = kept.len();
        self.record_baseline(&kept, allow_clone)?;
        Ok(report)
    }

    /// Tessera: a new run `id` under `data` whose snapshot holds each document's text. Saved
    /// documents go at the top by file name, unsaved ones under `untitled/`; [`documents`] maps
    /// each back. No snapshot path is a document's real path.
    ///
    /// [`documents`]: RunWorkspace::documents
    pub fn from_documents(
        data: &Path,
        id: &str,
        documents: &[Document],
    ) -> Result<RunWorkspace, Error> {
        let mut run = RunWorkspace::create(data, id)?;
        let result = run.fill_from_documents(documents);
        match result {
            Ok(()) => Ok(run),
            Err(error) => {
                let _ = fs::remove_dir_all(&run.dir);
                Err(error)
            }
        }
    }

    fn fill_from_documents(&mut self, documents: &[Document]) -> Result<(), Error> {
        let snapshot = self.snapshot_dir();
        let run_real = fs::canonicalize(&self.dir).map_err(io_error(&self.dir))?;
        let mut names = Vec::new();
        for document in documents {
            let (wanted, source) = match &document.path {
                Some(path) => {
                    let real = fs::canonicalize(path).unwrap_or_else(|_| path.clone());
                    if path.starts_with(&self.dir) || real.starts_with(&run_real) {
                        return Err(Error::RealPathInRun(path.clone()));
                    }
                    let name = path
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    (clean_name(&name), DocumentSource::File(path.clone()))
                }
                None => (
                    format!("untitled/{}", clean_name(&document.title)),
                    DocumentSource::Untitled(document.title.clone()),
                ),
            };
            let name = unique_name(&wanted, &names)?;
            let target = snapshot.join(name.as_str());
            if document.path.as_deref() == Some(target.as_path()) {
                return Err(Error::RealPathInRun(target));
            }
            make_parent(&target)?;
            fs::write(&target, &document.text).map_err(io_error(&target))?;
            self.manifest.documents.insert(name.clone(), source);
            names.push(name);
        }
        names.sort();
        self.record_baseline(&names, true)
    }

    /// Copies each snapshot file into the baseline folder and records its hash.
    fn record_baseline(&mut self, files: &[RelPath], allow_clone: bool) -> Result<(), Error> {
        let (snapshot, baseline) = (self.snapshot_dir(), self.baseline_dir());
        for file in files {
            let target = baseline.join(file.as_str());
            make_parent(&target)?;
            copy_file(&snapshot.join(file.as_str()), &target, allow_clone)?;
            let bytes = fs::read(&target).map_err(io_error(&target))?;
            self.manifest.baseline.insert(file.clone(), hash(&bytes));
        }
        self.save_manifest()
    }
}

/// A file name a run can carry: NFC, without separators, controls or lookalikes, not hidden,
/// and never `untitled` or `Trash`, whose names the snapshot keeps for itself.
fn clean_name(name: &str) -> String {
    let cleaned: String = name
        .nfc()
        .map(|c| if c == '/' || is_disallowed(c) { '_' } else { c })
        .collect();
    let cleaned = cleaned.trim();
    let reserved = ["untitled", TRASH]
        .iter()
        .any(|reserved| cleaned.eq_ignore_ascii_case(reserved));
    if cleaned.is_empty() || cleaned.chars().all(|c| c == '.') {
        "document".to_owned()
    } else if cleaned.starts_with('.') || reserved {
        format!("_{cleaned}")
    } else {
        cleaned.to_owned()
    }
}

/// `wanted`, or `stem 2.ext`, `stem 3.ext`… when an earlier document took it.
fn unique_name(wanted: &str, taken: &[RelPath]) -> Result<RelPath, Error> {
    let (stem, extension) = match wanted.rfind('.') {
        Some(dot) if dot > wanted.rfind('/').map_or(0, |slash| slash + 1) => wanted.split_at(dot),
        _ => (wanted, ""),
    };
    for attempt in 1..=10_000 {
        let candidate = if attempt == 1 {
            wanted.to_owned()
        } else {
            format!("{stem} {attempt}{extension}")
        };
        let name = RelPath::new(&candidate).map_err(|reason| Error::InvalidPath {
            path: candidate.clone(),
            reason,
        })?;
        if !taken.contains(&name) {
            return Ok(name);
        }
    }
    Err(Error::InvalidPath {
        path: wanted.to_owned(),
        reason: crate::PathError::Empty,
    })
}

pub(crate) fn make_parent(path: &Path) -> Result<(), Error> {
    match path.parent() {
        Some(parent) => fs::create_dir_all(parent).map_err(io_error(parent)),
        None => Ok(()),
    }
}

/// Copies `source` (never through a link) to the new file `target`: a clone when `allow_clone`
/// and the file system can, else a plain copy. Clone failures that mean "not here" (another
/// volume, a file system without clones) fall back; others are errors.
pub(crate) fn copy_file(
    source: &Path,
    target: &Path,
    allow_clone: bool,
) -> Result<CopyMethod, Error> {
    if allow_clone {
        match clone_file(source, target) {
            Ok(()) => {
                // CLONE_NOFOLLOW clones a link as a link: one swapped in meanwhile is dropped.
                if fs::symlink_metadata(target).is_ok_and(|found| found.is_file()) {
                    return Ok(CopyMethod::Cloned);
                }
                let _ = fs::remove_file(target);
                return Err(Error::Io {
                    path: source.to_path_buf(),
                    source: io::Error::from_raw_os_error(libc::ELOOP),
                });
            }
            Err(error) if clone_unsupported(&error) => {}
            Err(error) => return Err(io_error(source)(error)),
        }
    }
    let mut from = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(source)
        .map_err(io_error(source))?;
    let mut to = File::options()
        .write(true)
        .create_new(true)
        .open(target)
        .map_err(io_error(target))?;
    io::copy(&mut from, &mut to).map_err(io_error(target))?;
    to.sync_all().map_err(io_error(target))?;
    Ok(CopyMethod::Copied)
}

fn clone_unsupported(error: &io::Error) -> bool {
    matches!(
        error.raw_os_error(),
        Some(libc::EXDEV | libc::ENOTSUP | libc::EINVAL | libc::ENOSYS | libc::ENOTTY)
    ) || error.raw_os_error() == Some(libc::EOPNOTSUPP)
}

#[cfg(target_os = "macos")]
fn c_path(path: &Path) -> io::Result<std::ffi::CString> {
    use std::os::unix::ffi::OsStrExt;
    std::ffi::CString::new(path.as_os_str().as_bytes())
        .map_err(|_| io::Error::from_raw_os_error(libc::EINVAL))
}

/// APFS: `clonefile(2)`, which never follows a link at `source` (`CLONE_NOFOLLOW`).
#[cfg(target_os = "macos")]
fn clone_file(source: &Path, target: &Path) -> io::Result<()> {
    const CLONE_NOFOLLOW: u32 = 0x0001;
    let (source, target) = (c_path(source)?, c_path(target)?);
    // SAFETY: both pointers come from NUL-terminated `CString`s alive for the whole call;
    // `clonefile` only reads them.
    let status = unsafe { libc::clonefile(source.as_ptr(), target.as_ptr(), CLONE_NOFOLLOW) };
    if status == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// btrfs (and XFS with reflinks): `ioctl(FICLONE)` from a source opened without following.
#[cfg(target_os = "linux")]
fn clone_file(source: &Path, target: &Path) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    let from = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(source)?;
    let to = File::options().write(true).create_new(true).open(target)?;
    // SAFETY: both descriptors are open and owned by `from` and `to` for the whole call;
    // FICLONE takes the source descriptor by value and touches no memory of ours.
    let status = unsafe { libc::ioctl(to.as_raw_fd(), libc::FICLONE, from.as_raw_fd()) };
    if status == 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    drop(to);
    // The empty file this call made goes, so the fallback can create it.
    let _ = fs::remove_file(target);
    Err(error)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn clone_file(_source: &Path, _target: &Path) -> io::Result<()> {
    Err(io::Error::from_raw_os_error(libc::ENOTSUP))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rel(path: &str) -> RelPath {
        RelPath::new(path).unwrap_or_else(|error| panic!("{path}: {error}"))
    }

    #[test]
    fn references_match_whole_names() {
        let attachment = rel("i/a.png");
        assert!(references("![](i/a.png)", &attachment));
        assert!(references("veja a.png.", &attachment));
        assert!(!references("veja data.png", &attachment));
        assert!(!references("veja a.pngx", &attachment));
        assert!(references("![](i/foto%201.png)", &rel("i/foto 1.png")));
    }

    #[test]
    fn attachments_live_under_i_or_files() {
        assert!(is_attachment(&rel("i/a.png")));
        assert!(is_attachment(&rel("pasta/files/b.pdf")));
        assert!(!is_attachment(&rel("i.md")));
        assert!(!is_attachment(&rel("files")));
    }

    #[test]
    fn document_names_are_cleaned_and_unique() {
        assert_eq!(clean_name(".bashrc"), "_.bashrc");
        assert_eq!(clean_name("a/b"), "a_b");
        assert_eq!(clean_name(".."), "document");
        assert_eq!(clean_name("untitled"), "_untitled");
        let taken = vec![rel("a.txt"), rel("a 2.txt")];
        assert_eq!(unique_name("a.txt", &taken).ok(), Some(rel("a 3.txt")));
        assert_eq!(
            unique_name("untitled/new 1", &[rel("untitled/new 1")]).ok(),
            Some(rel("untitled/new 1 2"))
        );
    }
}
