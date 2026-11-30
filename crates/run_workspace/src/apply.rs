//! Aplicar and Desfazer: a changeset written into the vault through `safe_save`, file by file,
//! with conflicts kept beside the user's note, and the bytes each write replaced kept for undo.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use safe_save::{FileBinding, NodeIdentity, SaveError, Trashed, within};

use crate::changeset::{ChangeKind, Changeset, FileChange, Race, race};
use crate::dir::Dir;
use crate::exclude::TRASH;
use crate::{Error, RelPath, RunWorkspace, hash, io_error};

/// Why a changed file was not written over the vault's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConflictCause {
    /// The vault file no longer matches the baseline (edited, replaced, created or deleted).
    ChangedInVault,
    /// The caller reported unsaved edits to it.
    UnsavedEdits,
}

/// A file left as the user has it. `agent_copy` is where the agent's version went (`X (agente).md`
/// beside X); `None` for a deletion, which has no version to keep.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conflict {
    pub path: RelPath,
    pub cause: ConflictCause,
    pub agent_copy: Option<RelPath>,
}

/// What Aplicar did. Files in `failed` were not touched and stay in the next changeset.
/// `unconfirmed` names the files written (applied, or an agent copy) whose save the system could
/// not confirm on disk: in place and in `undo`, but a crash could still lose them.
#[derive(Debug)]
pub struct ApplyReport {
    pub applied: Vec<RelPath>,
    pub conflicts: Vec<Conflict>,
    pub failed: Vec<(RelPath, Error)>,
    pub unconfirmed: Vec<RelPath>,
    pub undo: Undo,
}

/// Desfazer for one apply: what each step replaced, checked against the vault before any of it
/// is put back. Consumed by [`RunWorkspace::undo`].
#[derive(Debug)]
pub struct Undo {
    vault: PathBuf,
    steps: Vec<Step>,
    baselines: Vec<Rebaseline>,
    /// Desfazer began putting the vault back and has not yet saved its baselines and manifest:
    /// another try finishes them, even with no step left.
    pending: bool,
    /// What Desfazer put back without the system confirming it on disk, so far.
    unconfirmed: Vec<RelPath>,
}

impl Undo {
    /// Nothing for Desfazer to do: no step to put back, and none of its bookkeeping left.
    pub fn is_empty(&self) -> bool {
        self.steps.is_empty() && !self.pending
    }
}

#[derive(Debug)]
enum Step {
    /// `path` was written with bytes hashing to `written`, leaving `binding`; `previous` is what it
    /// held (`None`: no file, as for an agent copy).
    Wrote {
        path: RelPath,
        previous: Option<Vec<u8>>,
        written: String,
        binding: FileBinding,
    },
    /// The vault note at `path` went to the vault's `Trash/`, last written at `revision`.
    Trashed {
        path: RelPath,
        trashed: Trashed,
        revision: Option<SystemTime>,
    },
}

impl Step {
    fn path(&self) -> &RelPath {
        match self {
            Step::Wrote { path, .. } | Step::Trashed { path, .. } => path,
        }
    }
}

#[derive(Debug)]
struct Rebaseline {
    path: RelPath,
    before: Option<Vec<u8>>,
    after: Option<String>,
    /// Desfazer has settled the snapshot's file (put back, or left as the agent changed it since):
    /// another try only finishes the baseline.
    snapshot_done: bool,
}

enum Outcome {
    Applied(Option<Step>),
    Conflict(Conflict, Option<Step>),
}

/// A vault file as found now: the walk to it, its binding and its bytes.
struct Found {
    entry: within::Within,
    binding: FileBinding,
    bytes: Option<Vec<u8>>,
}

/// A failure that means another program changed the file between the check and the write.
fn raced(error: &SaveError) -> bool {
    matches!(
        error,
        SaveError::FileChangedOnDisk { .. } | SaveError::FileModifiedOnDisk { .. }
    )
}

fn is_race(error: &Error) -> bool {
    matches!(error, Error::Save(error) if raced(error))
}

/// A write's binding, also when the system could not confirm it on disk: the file is in place
/// either way, so it is what the vault now holds, and `path` goes to `unconfirmed`.
fn published(
    written: Result<FileBinding, SaveError>,
    path: &RelPath,
    unconfirmed: &mut Vec<RelPath>,
) -> Result<FileBinding, SaveError> {
    match written {
        Err(SaveError::NotDurable { binding, .. }) => {
            unconfirmed.push(path.clone());
            Ok(*binding)
        }
        written => written,
    }
}

/// Whether the vault has nothing at `path` now.
fn absent(vault: &Path, path: &RelPath) -> bool {
    match find(vault, path, false) {
        Ok(found) => matches!(found.binding, FileBinding::Absent { .. }),
        Err(Error::Io { source, .. }) => source.kind() == io::ErrorKind::NotFound,
        Err(_) => false,
    }
}

/// Whether what `trashed` moved is still in the Trash as it was moved, and the folder it left is
/// still at `path`'s folder: what [`safe_save::restore_trashed`] checks again by descriptor.
fn restorable(
    vault: &Path,
    path: &RelPath,
    trashed: &Trashed,
    revision: Option<SystemTime>,
) -> bool {
    let entry = fs::symlink_metadata(&trashed.at).is_ok_and(|found| {
        NodeIdentity::of_metadata(&found) == trashed.entry
            && (found.file_type().is_symlink()
                || revision.is_some_and(|revision| found.modified().ok() == Some(revision)))
    });
    let target = vault.join(path.as_str());
    let folder = target
        .parent()
        .and_then(|folder| fs::metadata(folder).ok())
        .is_some_and(|found| NodeIdentity::of_metadata(&found) == trashed.folder);
    entry && folder
}

/// The change whose path lies inside another change's: a file that became a folder, or the
/// reverse. Desfazer cannot turn one back into the other.
fn kind_changed(changeset: &Changeset) -> Option<&RelPath> {
    let paths: BTreeSet<&str> = changeset
        .changes
        .iter()
        .map(|change| change.path.as_str())
        .collect();
    changeset
        .changes
        .iter()
        .map(|change| &change.path)
        .find(|path| {
            let text = path.as_str();
            text.match_indices('/')
                .any(|(at, _)| paths.contains(&text[..at]))
        })
}

fn find(vault: &Path, path: &RelPath, make: bool) -> Result<Found, Error> {
    let target = vault.join(path.as_str());
    let entry = within::within(&[vault], &target, make).map_err(io_error(&target))?;
    let binding = entry.binding()?;
    let bytes = match binding {
        FileBinding::File { .. } => {
            let (bytes, read) = safe_save::read_bound(&entry.path())?;
            if read != binding {
                return Err(Error::Save(SaveError::FileChangedOnDisk { path: target }));
            }
            Some(bytes)
        }
        _ => None,
    };
    Ok(Found {
        entry,
        binding,
        bytes,
    })
}

/// `dir/stem (agente).ext`, then `dir/stem (agente 2).ext`…
fn agent_name(path: &RelPath, attempt: u32) -> Result<RelPath, Error> {
    let text = path.as_str();
    let name_at = text.rfind('/').map_or(0, |slash| slash + 1);
    let split = match text[name_at..].rfind('.') {
        Some(dot) if dot > 0 => name_at + dot,
        _ => text.len(),
    };
    let label = if attempt == 1 {
        " (agente)".to_owned()
    } else {
        format!(" (agente {attempt})")
    };
    let candidate = format!("{}{label}{}", &text[..split], &text[split..]);
    RelPath::new(&candidate).map_err(|reason| Error::InvalidPath {
        path: candidate,
        reason,
    })
}

fn write_agent_copy(
    vault: &Path,
    path: &RelPath,
    bytes: &[u8],
    unconfirmed: &mut Vec<RelPath>,
) -> Result<(RelPath, Step), Error> {
    for attempt in 1..=100 {
        let copy = agent_name(path, attempt)?;
        let found = find(vault, &copy, true)?;
        if !matches!(found.binding, FileBinding::Absent { .. }) {
            continue;
        }
        match published(found.entry.write(bytes, &found.binding), &copy, unconfirmed) {
            Ok(binding) => {
                let step = Step::Wrote {
                    path: copy.clone(),
                    previous: None,
                    written: hash(bytes),
                    binding,
                };
                return Ok((copy, step));
            }
            Err(error) if raced(&error) => {}
            Err(error) => return Err(error.into()),
        }
    }
    Err(Error::Save(SaveError::NameTaken {
        path: vault.join(path.as_str()),
    }))
}

/// Moves `entry` into the vault's `Trash/`, which is made owner-only first: a note from a private
/// folder never lands where others may read it.
fn trash(vault: &Path, entry: &within::Within, binding: &FileBinding) -> Result<Trashed, Error> {
    let folder = vault.join(TRASH);
    Dir::open(vault)
        .and_then(|vault| vault.private_folder(OsStr::new(TRASH)))
        .map_err(io_error(&folder))?;
    Ok(safe_save::trash_bound_into(
        &entry.path(),
        binding,
        &folder,
    )?)
}

fn apply_one(
    vault: &Path,
    change: &FileChange,
    unsaved: &BTreeSet<RelPath>,
    unconfirmed: &mut Vec<RelPath>,
) -> Result<Outcome, Error> {
    let path = &change.path;
    let expected = change.old.as_deref().map(hash);
    let conflict = |cause, step: Option<(RelPath, Step)>| {
        let (agent_copy, step) = step.map_or((None, None), |(copy, step)| (Some(copy), Some(step)));
        Outcome::Conflict(
            Conflict {
                path: path.clone(),
                cause,
                agent_copy,
            },
            step,
        )
    };
    let Some(new) = change.new.as_deref() else {
        let found = match find(vault, path, false) {
            Err(Error::Io { source, .. }) if source.kind() == io::ErrorKind::NotFound => {
                return Ok(Outcome::Applied(None));
            }
            Err(error) if is_race(&error) => {
                return Ok(conflict(ConflictCause::ChangedInVault, None));
            }
            other => other?,
        };
        if found.bytes.is_none() {
            return Ok(Outcome::Applied(None));
        }
        if unsaved.contains(path) {
            return Ok(conflict(ConflictCause::UnsavedEdits, None));
        }
        if found.bytes.as_deref().map(hash) != expected {
            return Ok(conflict(ConflictCause::ChangedInVault, None));
        }
        let revision = match &found.binding {
            FileBinding::File { revision, .. } => revision.system_time(),
            _ => None,
        };
        return match trash(vault, &found.entry, &found.binding) {
            Ok(trashed) => Ok(Outcome::Applied(Some(Step::Trashed {
                path: path.clone(),
                trashed,
                revision,
            }))),
            Err(error) if is_race(&error) => Ok(conflict(ConflictCause::ChangedInVault, None)),
            Err(error) => Err(error),
        };
    };
    let found = match find(vault, path, true) {
        Err(error) if is_race(&error) => None,
        Err(error) => return Err(error),
        Ok(found) => Some(found),
    };
    let cause = match found {
        Some(found) if !unsaved.contains(path) && found.bytes.as_deref().map(hash) == expected => {
            match published(found.entry.write(new, &found.binding), path, unconfirmed) {
                Ok(binding) => {
                    return Ok(Outcome::Applied(Some(Step::Wrote {
                        path: path.clone(),
                        previous: found.bytes,
                        written: hash(new),
                        binding,
                    })));
                }
                Err(error) if raced(&error) => ConflictCause::ChangedInVault,
                Err(error) => return Err(error.into()),
            }
        }
        _ if unsaved.contains(path) => ConflictCause::UnsavedEdits,
        _ => ConflictCause::ChangedInVault,
    };
    let copy = write_agent_copy(vault, path, new, unconfirmed)?;
    Ok(conflict(cause, Some(copy)))
}

/// A bookkeeping failure after vault writes: the report goes back with the error, so its undo is
/// not lost.
fn bookkeeping(error: Error, report: ApplyReport) -> Error {
    Error::Bookkeeping {
        source: Box::new(error),
        report: Box::new(report),
    }
}

impl RunWorkspace {
    /// Aplicar: writes each change into `vault` through `safe_save`. A file the vault changed
    /// since the baseline, or one in `unsaved`, is a conflict: the user's file stays and the agent's
    /// version goes beside it as `X (agente).md`. A deletion moves the note to `Trash/`. Every
    /// file applied or kept as a conflict takes the agent's version as its new baseline.
    pub fn apply(
        &mut self,
        changeset: &Changeset,
        vault: &Path,
        unsaved: &BTreeSet<RelPath>,
    ) -> Result<ApplyReport, Error> {
        for change in &changeset.changes {
            let consistent = match change.kind {
                ChangeKind::Added => change.old.is_none() && change.new.is_some(),
                ChangeKind::Modified => change.old.is_some() && change.new.is_some(),
                ChangeKind::Deleted => change.old.is_some() && change.new.is_none(),
            };
            let expected = change.old.as_deref().map(hash);
            if !consistent || self.baseline_hash(&change.path) != expected.as_ref() {
                return Err(Error::StaleChangeset(change.path.clone()));
            }
        }
        if let Some(path) = kind_changed(changeset) {
            return Err(Error::KindChanged(path.clone()));
        }
        let vault = std::fs::canonicalize(vault).map_err(io_error(vault))?;
        let mut report = ApplyReport {
            applied: Vec::new(),
            conflicts: Vec::new(),
            failed: Vec::new(),
            unconfirmed: Vec::new(),
            undo: Undo {
                vault: vault.clone(),
                steps: Vec::new(),
                baselines: Vec::new(),
                pending: false,
                unconfirmed: Vec::new(),
            },
        };
        for change in &changeset.changes {
            let step = match apply_one(&vault, change, unsaved, &mut report.unconfirmed) {
                Ok(Outcome::Applied(step)) => {
                    report.applied.push(change.path.clone());
                    step
                }
                Ok(Outcome::Conflict(conflict, step)) => {
                    report.conflicts.push(conflict);
                    step
                }
                Err(error) => {
                    report.failed.push((change.path.clone(), error));
                    continue;
                }
            };
            report.undo.steps.extend(step);
            report.undo.baselines.push(Rebaseline {
                path: change.path.clone(),
                before: change.old.clone(),
                after: change.new.as_deref().map(hash),
                snapshot_done: false,
            });
            if let Err(error) = self.set_baseline(&change.path, change.new.as_deref()) {
                return Err(bookkeeping(error, report));
            }
        }
        match self.save_manifest() {
            Ok(()) => Ok(report),
            Err(error) => Err(bookkeeping(error, report)),
        }
    }

    /// Desfazer: puts back what `undo`'s apply replaced, and that apply's baseline. Refused, with
    /// nothing changed, when any file it wrote, trashed or created changed in the vault since, or
    /// a trashed note is no longer in the Trash as it went. Each write is bound to the file the
    /// check saw, so an edit made after the check stops Desfazer there; what was not put back,
    /// its baselines and manifest included, stays in `undo`, for another try. Returns the files
    /// put back whose save the system could not confirm on disk.
    pub fn undo(&mut self, undo: &mut Undo) -> Result<Vec<RelPath>, Error> {
        let vault = undo.vault.clone();
        let vault = vault.as_path();
        let mut changed = Vec::new();
        for step in &undo.steps {
            let (path, intact) = match step {
                Step::Wrote {
                    path,
                    written,
                    binding,
                    ..
                } => (
                    path,
                    find(vault, path, false).is_ok_and(|found| {
                        found.binding == *binding
                            && found.bytes.as_deref().map(hash).as_ref() == Some(written)
                    }),
                ),
                Step::Trashed {
                    path,
                    trashed,
                    revision,
                } => (
                    path,
                    absent(vault, path) && restorable(vault, path, trashed, *revision),
                ),
            };
            if !intact {
                changed.push(path.clone());
            }
        }
        if !changed.is_empty() {
            return Err(Error::UndoRefused(changed));
        }
        undo.pending = true;
        // Last step first; a step leaves `undo` only once it is put back.
        while let Some(step) = undo.steps.last() {
            let target = vault.join(step.path().as_str());
            race(Race::Undo, &target);
            match step {
                Step::Wrote {
                    previous, binding, ..
                } => {
                    match previous {
                        // The checked revision too: an edit in place since the check is refused.
                        Some(bytes) => {
                            published(
                                safe_save::write_atomically_checking_revision(
                                    &target,
                                    bytes,
                                    binding,
                                    binding.revision(),
                                ),
                                step.path(),
                                &mut undo.unconfirmed,
                            )?;
                        }
                        None => {
                            let entry = within::within(&[vault], &target, false)
                                .map_err(io_error(&target))?;
                            trash(vault, &entry, binding)?;
                        }
                    }
                }
                Step::Trashed { trashed, .. } => {
                    safe_save::restore_trashed(trashed, &target).map_err(|code| {
                        Error::NotRestored {
                            path: target.clone(),
                            code,
                        }
                    })?;
                }
            }
            undo.steps.pop();
        }
        // The snapshot's file, then the baseline, each once; the manifest last, then `pending`.
        while let Some(rebaseline) = undo.baselines.last_mut() {
            if self.baseline_hash(&rebaseline.path) == rebaseline.after.as_ref() {
                if !rebaseline.snapshot_done
                    && self.snapshot_hash(&rebaseline.path) == rebaseline.after
                {
                    self.set_snapshot_file(&rebaseline.path, rebaseline.before.as_deref())?;
                }
                rebaseline.snapshot_done = true;
                self.set_baseline(&rebaseline.path, rebaseline.before.as_deref())?;
            }
            undo.baselines.pop();
        }
        self.save_manifest()?;
        undo.pending = false;
        Ok(std::mem::take(&mut undo.unconfirmed))
    }
}
