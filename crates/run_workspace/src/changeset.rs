//! A turn's changeset (the snapshot against its baseline) and Descartar.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use crate::snapshot::{copy_file, make_parent, walk};
use crate::{Error, RelPath, RunWorkspace, hash, io_error};

/// The most files one changeset may touch.
pub const MAX_CHANGED_FILES: usize = 200;
/// The most bytes one changeset may carry, old and new versions together.
pub const MAX_CHANGED_BYTES: u64 = 20 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    Added,
    Modified,
    Deleted,
}

/// One changed file, with both versions for the review's diff.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileChange {
    pub path: RelPath,
    pub kind: ChangeKind,
    /// The baseline's bytes; `None` for an added file.
    pub old: Option<Vec<u8>>,
    /// The snapshot's bytes; `None` for a deleted file.
    pub new: Option<Vec<u8>>,
}

/// What the agent changed since the baseline, in path order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Changeset {
    pub changes: Vec<FileChange>,
}

impl Changeset {
    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }
}

impl RunWorkspace {
    /// The snapshot's files against the baseline hashes. Links, hidden entries and `Trash/` in
    /// the snapshot are not changes; a file whose name a [`RelPath`] refuses is an error.
    pub fn changeset(&self) -> Result<Changeset, Error> {
        let (snapshot, baseline) = (self.snapshot_dir(), self.baseline_dir());
        let found = walk(&snapshot)?;
        if let Some(path) = found.invalid.first() {
            let shown = path
                .strip_prefix(&snapshot)
                .unwrap_or(path)
                .to_string_lossy()
                .into_owned();
            let reason = crate::RelPath::new(&shown)
                .err()
                .unwrap_or(crate::PathError::Empty);
            return Err(Error::InvalidPath {
                path: shown,
                reason,
            });
        }
        let current: BTreeSet<&RelPath> = found.files.iter().collect();
        let mut pending = Vec::new();
        for file in &found.files {
            let path = snapshot.join(file.as_str());
            match self.manifest.baseline.get(file) {
                None => pending.push((file.clone(), ChangeKind::Added)),
                Some(expected) => {
                    let bytes = fs::read(&path).map_err(io_error(&path))?;
                    if hash(&bytes) != *expected {
                        pending.push((file.clone(), ChangeKind::Modified));
                    }
                }
            }
        }
        for file in self.manifest.baseline.keys() {
            if !current.contains(file) {
                pending.push((file.clone(), ChangeKind::Deleted));
            }
        }
        if pending.len() > MAX_CHANGED_FILES {
            return Err(Error::TooManyFiles {
                count: pending.len(),
            });
        }
        let size = |root: &Path, file: &RelPath| {
            let path = root.join(file.as_str());
            fs::symlink_metadata(&path)
                .map(|found| found.len())
                .map_err(io_error(&path))
        };
        let mut bytes = 0u64;
        for (file, kind) in &pending {
            if *kind != ChangeKind::Added {
                bytes += size(&baseline, file)?;
            }
            if *kind != ChangeKind::Deleted {
                bytes += size(&snapshot, file)?;
            }
        }
        if bytes > MAX_CHANGED_BYTES {
            return Err(Error::TooLarge { bytes });
        }
        let read = |root: &Path, file: &RelPath| {
            let path = root.join(file.as_str());
            fs::read(&path).map_err(io_error(&path))
        };
        let mut changes = Vec::with_capacity(pending.len());
        for (path, kind) in pending {
            let old = match kind {
                ChangeKind::Added => None,
                _ => Some(read(&baseline, &path)?),
            };
            let new = match kind {
                ChangeKind::Deleted => None,
                _ => Some(read(&snapshot, &path)?),
            };
            changes.push(FileChange {
                path,
                kind,
                old,
                new,
            });
        }
        changes.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(Changeset { changes })
    }

    /// Descartar: puts the snapshot back exactly at the baseline. Everything the baseline does not
    /// hold goes (links and hidden entries included); every baseline file is restored.
    pub fn discard(&mut self) -> Result<(), Error> {
        let snapshot = self.snapshot_dir();
        self.prune(&snapshot, "")?;
        let baseline = self.baseline_dir();
        for file in self.manifest.baseline.keys() {
            let target = snapshot.join(file.as_str());
            if fs::symlink_metadata(&target).is_err() {
                make_parent(&target)?;
                copy_file(&baseline.join(file.as_str()), &target, true)?;
            }
        }
        Ok(())
    }

    /// Removes under `prefix` every entry that is not a baseline file with its baseline hash or a
    /// folder holding one.
    fn prune(&self, snapshot: &Path, prefix: &str) -> Result<(), Error> {
        let folder = snapshot.join(prefix);
        for entry in fs::read_dir(&folder).map_err(io_error(&folder))? {
            let entry = entry.map_err(io_error(&folder))?;
            let path = entry.path();
            let kind = entry.file_type().map_err(io_error(&path))?;
            let relative = entry.file_name().to_str().map(|name| {
                if prefix.is_empty() {
                    name.to_owned()
                } else {
                    format!("{prefix}/{name}")
                }
            });
            let known = relative.as_deref().and_then(|name| RelPath::new(name).ok());
            if kind.is_dir() {
                let holds_baseline = known.as_ref().is_some_and(|folder| {
                    self.manifest
                        .baseline
                        .keys()
                        .any(|file| file != folder && file.is_within(folder))
                });
                match (holds_baseline, relative) {
                    (true, Some(relative)) => self.prune(snapshot, &relative)?,
                    _ => fs::remove_dir_all(&path).map_err(io_error(&path))?,
                }
                continue;
            }
            let intact = kind.is_file()
                && known
                    .as_ref()
                    .and_then(|file| self.manifest.baseline.get(file))
                    .is_some_and(|expected| {
                        fs::read(&path).is_ok_and(|bytes| hash(&bytes) == *expected)
                    });
            if !intact {
                fs::remove_file(&path).map_err(io_error(&path))?;
            }
        }
        Ok(())
    }

    /// Makes `file`'s baseline `bytes` (`None`: no such file), in the baseline folder and hashes.
    pub(crate) fn set_baseline(
        &mut self,
        file: &RelPath,
        bytes: Option<&[u8]>,
    ) -> Result<(), Error> {
        let target = self.baseline_dir().join(file.as_str());
        if fs::symlink_metadata(&target).is_ok() {
            fs::remove_file(&target).map_err(io_error(&target))?;
        }
        match bytes {
            Some(bytes) => {
                make_parent(&target)?;
                fs::write(&target, bytes).map_err(io_error(&target))?;
                self.manifest.baseline.insert(file.clone(), hash(bytes));
            }
            None => {
                self.manifest.baseline.remove(file);
            }
        }
        Ok(())
    }

    /// Writes `file` in the snapshot as `bytes` (`None`: removes it).
    pub(crate) fn set_snapshot_file(
        &self,
        file: &RelPath,
        bytes: Option<&[u8]>,
    ) -> Result<(), Error> {
        let target = self.snapshot_dir().join(file.as_str());
        if fs::symlink_metadata(&target).is_ok() {
            fs::remove_file(&target).map_err(io_error(&target))?;
        }
        if let Some(bytes) = bytes {
            make_parent(&target)?;
            fs::write(&target, bytes).map_err(io_error(&target))?;
        }
        Ok(())
    }

    /// The hash of `file` in the snapshot now, `None` when it is not a regular file there.
    pub(crate) fn snapshot_hash(&self, file: &RelPath) -> Option<String> {
        let path = self.snapshot_dir().join(file.as_str());
        let regular = fs::symlink_metadata(&path).is_ok_and(|found| found.is_file());
        regular
            .then(|| fs::read(&path).ok().map(|bytes| hash(&bytes)))
            .flatten()
    }

    pub(crate) fn baseline_hash(&self, file: &RelPath) -> Option<&String> {
        self.manifest.baseline.get(file)
    }
}
