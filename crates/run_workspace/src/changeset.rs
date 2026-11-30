//! A turn's changeset (the snapshot against its baseline) and Descartar.

use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::path::Path;
use std::sync::Arc;

use safe_save::{Folder, SaveError, within};
use sha2::{Digest, Sha256};

use crate::dir::{Dir, Kind};
use crate::exclude::is_trash;
use crate::snapshot::make_parent;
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

/// The moments another program (the agent, in its sandbox) could swap an entry in the snapshot;
/// tests act there through [`RACE`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Race {
    /// A file found by the walk, before it is read.
    Read,
    /// A folder Descartar keeps, before it is opened.
    Prune,
    /// A baseline file Descartar puts back, before it is written.
    Restore,
    /// A snapshot file being rewritten, at the name its new bytes are staged under, before they
    /// are written there.
    Rewrite,
    /// A vault file the walk found, before the snapshot copies it.
    Copy,
    /// A vault file Desfazer puts back, after its check and before it is written.
    Undo,
    /// A baseline file Aplicar or Desfazer rewrites, before its new bytes are staged beside it.
    Baseline,
}

#[cfg(test)]
type RaceHook = Box<dyn FnMut(Race, &Path)>;

#[cfg(test)]
thread_local! {
    pub(crate) static RACE: std::cell::RefCell<Option<RaceHook>> =
        const { std::cell::RefCell::new(None) };
}

pub(crate) fn race(point: Race, path: &Path) {
    #[cfg(test)]
    RACE.with(|hook| {
        if let Some(hook) = hook.borrow_mut().as_mut() {
            hook(point, path);
        }
    });
    #[cfg(not(test))]
    let _ = (point, path);
}

/// A regular file the walk found: the folder descriptor it was listed from and its name there.
struct Found {
    path: RelPath,
    folder: Arc<Dir>,
    name: OsString,
}

/// What reading a snapshot file for the changeset gave.
#[derive(Debug)]
pub(crate) enum Scanned {
    /// Its hash is the baseline's.
    Unchanged,
    /// Changed, and no larger than what could be kept.
    Bytes(Vec<u8>),
    /// Changed, and larger.
    Over,
    /// A link, or not a regular file, now: not a note, as the walk treats it.
    Skipped,
}

/// Reads `name` in `folder` once, through the folder's descriptor, as [`digest`] reads it.
fn scan(
    folder: &Dir,
    name: &OsStr,
    path: &Path,
    keep: u64,
    old: u64,
    expected: Option<&str>,
) -> Result<Scanned, Error> {
    let Some((file, found)) = folder.file(name).map_err(io_error(path))? else {
        return Ok(Scanned::Skipped);
    };
    let capacity = usize::try_from(found.len().min(keep)).unwrap_or(0);
    digest(file, capacity, keep, old, expected).map_err(io_error(path))
}

/// Hashes `source` as a stream, holding at most `keep` bytes of it, against `expected`, the hash
/// of an `old`-byte baseline file (`None`: a new file). The read stops once the outcome is known.
pub(crate) fn digest(
    mut source: impl io::Read,
    capacity: usize,
    keep: u64,
    old: u64,
    expected: Option<&str>,
) -> io::Result<Scanned> {
    // Past `limit` the file can neither match the baseline (longer than it) nor be kept: a file
    // still growing as it is read is cut off here too.
    let limit = match expected {
        Some(_) => keep.max(old),
        None => keep,
    };
    let mut hasher = Sha256::new();
    let mut kept = Vec::with_capacity(capacity);
    let (mut total, mut chunk) = (0u64, vec![0u8; 64 * 1024]);
    loop {
        let read = match source.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        total += read as u64;
        if total > limit {
            return Ok(Scanned::Over);
        }
        if total <= keep {
            kept.extend_from_slice(&chunk[..read]);
        } else if !kept.is_empty() {
            kept = Vec::new();
        }
        if expected.is_some() {
            hasher.update(&chunk[..read]);
        }
    }
    if expected.is_some_and(|expected| hex::encode(hasher.finalize()) == expected) {
        Ok(Scanned::Unchanged)
    } else if total > keep {
        Ok(Scanned::Over)
    } else {
        Ok(Scanned::Bytes(kept))
    }
}

/// What reading a snapshot file through its folder's descriptor gave.
enum Read {
    Bytes(Vec<u8>),
    /// A link, or not a regular file: not a note, as the walk treats it.
    Skipped,
    /// More than the limit.
    Over,
}

fn read_at_most(folder: &Folder, name: &OsStr, limit: u64) -> Result<Read, Error> {
    match folder.read_at_most(name, limit) {
        Ok((bytes, _)) => Ok(Read::Bytes(bytes)),
        Err(SaveError::ThroughLink { .. }) => Ok(Read::Skipped),
        // Both reasons are safe_save's archived messages.
        Err(SaveError::NotReadable { reason, .. })
            if reason == format!("it is larger than {limit} bytes") =>
        {
            Ok(Read::Over)
        }
        Err(SaveError::NotReadable { reason, .. }) if reason == "it is not a regular file" => {
            Ok(Read::Skipped)
        }
        Err(error) => Err(error.into()),
    }
}

impl RunWorkspace {
    /// The roots every snapshot mutation is confined to: the run folder, which the agent cannot
    /// change, so the walk to an entry opens `snapshot` itself without following a link there.
    fn run_root(&self) -> [&Path; 1] {
        [self.dir.as_path()]
    }

    /// The snapshot folder, opened from the run folder; a link in its place is refused.
    fn open_snapshot(&self) -> Result<Arc<Folder>, Error> {
        Folder::open(&self.dir)?
            .real_sub_folder(OsStr::new("snapshot"))?
            .ok_or_else(|| {
                SaveError::ThroughLink {
                    path: self.snapshot_dir(),
                }
                .into()
            })
    }

    fn baseline_len(&self, file: &RelPath) -> Result<u64, Error> {
        let path = self.baseline_dir().join(file.as_str());
        fs::symlink_metadata(&path)
            .map(|found| found.len())
            .map_err(io_error(&path))
    }

    /// The snapshot's files against the baseline hashes. Links, hidden entries and `Trash/` in
    /// the snapshot are not changes; a file whose name a [`RelPath`] refuses is an error. Every
    /// file is read once, through the descriptor of the folder it was listed from, and no more of
    /// it is held than the byte cap still allows.
    pub fn changeset(&self) -> Result<Changeset, Error> {
        let mut found = Vec::new();
        let mut invalid = Vec::new();
        let run = Dir::open(&self.dir).map_err(io_error(&self.dir))?;
        let snapshot = run
            .folder(OsStr::new("snapshot"))
            .map_err(io_error(&self.snapshot_dir()))?
            .ok_or_else(|| SaveError::ThroughLink {
                path: self.snapshot_dir(),
            })?;
        walk(&Arc::new(snapshot), "", &mut found, &mut invalid)?;
        if let Some(shown) = invalid.into_iter().min() {
            let reason = RelPath::new(&shown)
                .err()
                .unwrap_or(crate::PathError::Empty);
            return Err(Error::InvalidPath {
                path: shown,
                reason,
            });
        }
        found.sort_by(|a, b| a.path.cmp(&b.path));
        let mut current = BTreeSet::new();
        let mut pending: Vec<(RelPath, ChangeKind, Option<Vec<u8>>)> = Vec::new();
        let (mut bytes, mut over) = (0u64, false);
        for file in found {
            let path = self.snapshot_dir().join(file.path.as_str());
            race(Race::Read, &path);
            let expected = self.manifest.baseline.get(&file.path);
            let old = match expected {
                Some(_) => self.baseline_len(&file.path)?,
                None => 0,
            };
            let remaining = MAX_CHANGED_BYTES.saturating_sub(bytes);
            // Over the cap, a baseline file is still hashed to learn whether it changed.
            let keep = match (expected, over) {
                (None, true) => {
                    current.insert(file.path.clone());
                    pending.push((file.path, ChangeKind::Added, None));
                    continue;
                }
                (None, false) => remaining,
                (Some(_), true) => 0,
                (Some(_), false) => remaining.saturating_sub(old),
            };
            let kind = if expected.is_some() {
                ChangeKind::Modified
            } else {
                ChangeKind::Added
            };
            match scan(
                &file.folder,
                &file.name,
                &path,
                keep,
                old,
                expected.map(String::as_str),
            )? {
                Scanned::Skipped => continue,
                Scanned::Unchanged => {
                    current.insert(file.path);
                }
                Scanned::Over => {
                    if !over {
                        bytes += old + keep + 1;
                        over = true;
                    }
                    current.insert(file.path.clone());
                    pending.push((file.path, kind, None));
                }
                Scanned::Bytes(new) => {
                    current.insert(file.path.clone());
                    if !over {
                        bytes += old + new.len() as u64;
                        over = bytes > MAX_CHANGED_BYTES;
                    }
                    pending.push((file.path, kind, (!over).then_some(new)));
                }
            }
        }
        for file in self.manifest.baseline.keys() {
            if !current.contains(file) {
                if !over {
                    bytes += self.baseline_len(file)?;
                    over = bytes > MAX_CHANGED_BYTES;
                }
                pending.push((file.clone(), ChangeKind::Deleted, None));
            }
        }
        if pending.len() > MAX_CHANGED_FILES {
            return Err(Error::TooManyFiles {
                count: pending.len(),
            });
        }
        if over {
            return Err(Error::TooLarge { bytes });
        }
        let baseline = self.baseline_dir();
        let mut changes = Vec::with_capacity(pending.len());
        for (path, kind, new) in pending {
            let old = match kind {
                ChangeKind::Added => None,
                _ => {
                    let source = baseline.join(path.as_str());
                    Some(fs::read(&source).map_err(io_error(&source))?)
                }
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
    /// hold goes (links and hidden entries included, never followed); every baseline file is
    /// restored. A snapshot whose root is a link is refused.
    pub fn discard(&mut self) -> Result<(), Error> {
        self.prune(&self.open_snapshot()?, "")?;
        let roots = self.run_root();
        let (snapshot, baseline) = (self.snapshot_dir(), self.baseline_dir());
        for file in self.manifest.baseline.keys() {
            let target = snapshot.join(file.as_str());
            race(Race::Restore, &target);
            let source = baseline.join(file.as_str());
            let bytes = fs::read(&source).map_err(io_error(&source))?;
            if let Some(parent) = target.parent() {
                within::create_dir_all(&roots, parent).map_err(io_error(parent))?;
            }
            // An intact file is still there and stays.
            within::copy_into(&roots, &target, &bytes, false, true).map_err(io_error(&target))?;
        }
        Ok(())
    }

    /// Removes under `prefix` (opened as `folder`) every entry that is not a baseline file with
    /// its baseline hash or a folder holding one.
    fn prune(&self, folder: &Arc<Folder>, prefix: &str) -> Result<(), Error> {
        let roots = self.run_root();
        let place = self.snapshot_dir().join(prefix);
        for entry in folder.entries_no_follow()? {
            let path = place.join(&entry.name);
            let relative = entry.name.to_str().map(|name| {
                if prefix.is_empty() {
                    name.to_owned()
                } else {
                    format!("{prefix}/{name}")
                }
            });
            let known = relative.as_deref().and_then(|name| RelPath::new(name).ok());
            if entry.folder.is_some() && !entry.link {
                let holds_baseline = known.as_ref().is_some_and(|folder| {
                    self.manifest
                        .baseline
                        .keys()
                        .any(|file| file != folder && file.is_within(folder))
                });
                if let (true, Some(relative)) = (holds_baseline, relative) {
                    race(Race::Prune, &path);
                    match folder.real_sub_folder(&entry.name)? {
                        Some(sub) => self.prune(&sub, &relative)?,
                        // Swapped for a link since the listing: the link goes, never followed.
                        None => within::remove_file(&roots, &path).map_err(io_error(&path))?,
                    }
                } else {
                    within::remove_dir(&roots, &path, true).map_err(io_error(&path))?;
                }
                continue;
            }
            let intact = match known
                .as_ref()
                .filter(|_| !entry.link)
                .and_then(|file| Some((file, self.manifest.baseline.get(file)?)))
            {
                Some((file, expected)) => {
                    let limit = self.baseline_len(file)?;
                    matches!(
                        read_at_most(folder, &entry.name, limit)?,
                        Read::Bytes(bytes) if hash(&bytes) == *expected
                    )
                }
                None => false,
            };
            if !intact {
                within::remove_file(&roots, &path).map_err(io_error(&path))?;
            }
        }
        Ok(())
    }

    /// Makes `file`'s baseline `bytes` (`None`: no such file), in the baseline folder and hashes.
    /// New bytes are written beside the old ones and renamed over them, so a failure leaves the
    /// baseline the hashes still name.
    pub(crate) fn set_baseline(
        &mut self,
        file: &RelPath,
        bytes: Option<&[u8]>,
    ) -> Result<(), Error> {
        let target = self.baseline_dir().join(file.as_str());
        match bytes {
            Some(bytes) => {
                make_parent(&target)?;
                race(Race::Baseline, &target);
                // A hidden name, which no `RelPath` is: never another file's baseline.
                let staged = target.with_file_name(".baseline.tmp");
                if let Err(error) =
                    fs::write(&staged, bytes).and_then(|()| fs::rename(&staged, &target))
                {
                    let _ = fs::remove_file(&staged);
                    return Err(io_error(&target)(error));
                }
                self.manifest.baseline.insert(file.clone(), hash(bytes));
            }
            None => {
                if fs::symlink_metadata(&target).is_ok() {
                    fs::remove_file(&target).map_err(io_error(&target))?;
                }
                self.manifest.baseline.remove(file);
            }
        }
        Ok(())
    }

    /// Writes `file` in the snapshot as `bytes` (`None`: removes it), through descriptors from the
    /// run folder: a link on the way fails, a link at the name is replaced, never written through.
    /// New bytes are staged beside the file and renamed over it, so a failure leaves the old file.
    pub(crate) fn set_snapshot_file(
        &self,
        file: &RelPath,
        bytes: Option<&[u8]>,
    ) -> Result<(), Error> {
        let roots = self.run_root();
        let target = self.snapshot_dir().join(file.as_str());
        let ok_if_absent = |error: io::Error, path: &Path| match error.kind() {
            io::ErrorKind::NotFound => Ok(()),
            _ => Err(io_error(path)(error)),
        };
        let Some(bytes) = bytes else {
            return within::remove_file(&roots, &target)
                .or_else(|error| ok_if_absent(error, &target));
        };
        if let Some(parent) = target.parent() {
            within::create_dir_all(&roots, parent).map_err(io_error(parent))?;
        }
        // A hidden name, which no `RelPath` is: never another snapshot file, and never walked.
        let staged = target.with_file_name(".snapshot.tmp");
        within::remove_file(&roots, &staged).or_else(|error| ok_if_absent(error, &staged))?;
        race(Race::Rewrite, &staged);
        if let Err(error) = within::copy_into(&roots, &staged, bytes, false, false)
            .and_then(|()| within::rename(&roots, &staged, &target, true, false, false))
        {
            let _ = within::remove_file(&roots, &staged);
            return Err(io_error(&target)(error));
        }
        Ok(())
    }

    /// The hash of `file` in the snapshot now, `None` when it is not a regular file there, a link
    /// leads to it, or it is larger than any changeset could carry.
    pub(crate) fn snapshot_hash(&self, file: &RelPath) -> Option<String> {
        let mut folder = self.open_snapshot().ok()?;
        let mut names: Vec<&str> = file.as_str().split('/').collect();
        let name = names.pop()?;
        for step in names {
            folder = folder.real_sub_folder(OsStr::new(step)).ok()??;
        }
        match read_at_most(&folder, OsStr::new(name), MAX_CHANGED_BYTES).ok()? {
            Read::Bytes(bytes) => Some(hash(&bytes)),
            Read::Skipped | Read::Over => None,
        }
    }

    pub(crate) fn baseline_hash(&self, file: &RelPath) -> Option<&String> {
        self.manifest.baseline.get(file)
    }
}

/// Lists the regular-file candidates under `folder` through descriptors: links, special files,
/// hidden entries, the root `Trash` and folders swapped for a link are left out; a name a
/// [`RelPath`] refuses goes to `invalid`.
fn walk(
    folder: &Arc<Dir>,
    prefix: &str,
    found: &mut Vec<Found>,
    invalid: &mut Vec<String>,
) -> Result<(), Error> {
    let entries = folder.entries().map_err(|source| Error::Io {
        path: prefix.into(),
        source,
    })?;
    for entry in entries {
        if entry.kind == Kind::Other {
            continue;
        }
        let shown = |name: &str| {
            if prefix.is_empty() {
                name.to_owned()
            } else {
                format!("{prefix}/{name}")
            }
        };
        let Some(name) = entry.name.to_str() else {
            invalid.push(shown(&entry.name.to_string_lossy()));
            continue;
        };
        if name.starts_with('.') || (prefix.is_empty() && is_trash(name)) {
            continue;
        }
        let relative = shown(name);
        if entry.kind == Kind::Folder {
            // `None`: swapped for a link since the listing, left out unfollowed.
            let sub = folder.folder(&entry.name).map_err(|source| Error::Io {
                path: relative.clone().into(),
                source,
            })?;
            if let Some(sub) = sub {
                walk(&Arc::new(sub), &relative, found, invalid)?;
            }
            continue;
        }
        match RelPath::new(&relative) {
            Ok(path) => found.push(Found {
                path,
                folder: Arc::clone(folder),
                name: entry.name,
            }),
            Err(_) => invalid.push(relative),
        }
    }
    Ok(())
}
