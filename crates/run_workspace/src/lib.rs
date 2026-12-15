//! Agent run workspaces (KTD5 in docs/specs/agentnotes/plan.md): snapshots, changesets and
//! conflict-checked apply, with no Zed or GPUI dependency.
//!
//! A run lives at `<data>/runs/<id>/`:
//! - `snapshot/` is the agent's working directory;
//! - `baseline/` holds the files as the snapshot had them at the last baseline (creation, Aplicar
//!   or Descartar), outside the agent's reach;
//! - `run.json` records the baseline hashes and marks the folder as this crate's, for [`sweep`].
//!
//! The only writes to the user's vault go through `safe_save`, from [`RunWorkspace::apply`] and
//! [`RunWorkspace::undo`].

mod apply;
mod changeset;
mod dir;
mod exclude;
mod link;
mod secrets;
mod snapshot;
pub mod trash_context;

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub use apply::{ApplyReport, Conflict, ConflictCause, Undo};
pub use changeset::{ChangeKind, Changeset, FileChange, MAX_CHANGED_BYTES, MAX_CHANGED_FILES};
pub use dir::{create_private_dir, private_trash};
pub use exclude::{ExcludeSet, PathError, RelPath};
pub use link::{markdown_options, resolve_link};
pub use secrets::{SecretFinding, SecretKind, scan_secrets};
pub use snapshot::{
    Document, DocumentSource, Scope, ScopeCount, SnapshotReport, count, link_targets_in_folder,
};

/// Runs older than this are removed by [`sweep`].
pub const MAX_RUN_AGE: Duration = Duration::from_secs(7 * 24 * 60 * 60);

const RUNS: &str = "runs";
const MANIFEST: &str = "run.json";
const MARKER: &str = "run_workspace/1";

#[derive(thiserror::Error, Debug)]
pub enum Error {
    #[error("{}: {source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error(transparent)]
    Save(#[from] safe_save::SaveError),
    #[error("{path:?} was refused: {reason}")]
    InvalidPath { path: String, reason: PathError },
    #[error("{0:?} is not a valid run id")]
    InvalidRunId(String),
    #[error("run {0:?} already exists")]
    RunExists(String),
    #[error("{} is not a run folder this crate created", .0.display())]
    NotARun(PathBuf),
    #[error("the run folder would lie inside the vault")]
    SnapshotInsideVault,
    #[error("{} lies inside the run folder", .0.display())]
    RealPathInRun(PathBuf),
    #[error("the changeset touches {count} files; at most {MAX_CHANGED_FILES} are allowed")]
    TooManyFiles { count: usize },
    /// `bytes` is a lower bound: reading stops once the cap is passed.
    #[error(
        "the changeset carries at least {bytes} bytes; at most {MAX_CHANGED_BYTES} are allowed"
    )]
    TooLarge { bytes: u64 },
    #[error("the changeset no longer matches the baseline at {0}")]
    StaleChangeset(RelPath),
    #[error("Desfazer was refused: changed since the apply: {0:?}")]
    UndoRefused(Vec<RelPath>),
    #[error("{} could not be restored from the Trash (errno {code})", path.display())]
    NotRestored { path: PathBuf, code: i32 },
    #[error("{0} turns a file into a folder or a folder into a file, which Desfazer cannot undo")]
    KindChanged(RelPath),
    /// The vault was written but the run's record of it was not: `report` holds what was applied
    /// and the undo for it. Nothing after the failure was tried.
    #[error("the vault was written, but the run could not record it: {source}")]
    Bookkeeping {
        source: Box<Error>,
        report: Box<ApplyReport>,
    },
    #[error("{0} changed while the snapshot was made; nothing was kept")]
    ChangedDuringSnapshot(RelPath),
    #[error("run.json: {0}")]
    Manifest(String),
}

pub(crate) fn io_error(path: &Path) -> impl FnOnce(io::Error) -> Error + '_ {
    move |source| Error::Io {
        path: path.to_path_buf(),
        source,
    }
}

pub(crate) fn hash(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

#[derive(Serialize, Deserialize)]
struct Manifest {
    marker: String,
    /// Seconds since the Unix epoch.
    created_at: u64,
    /// sha256 of every snapshot file at the baseline.
    baseline: BTreeMap<RelPath, String>,
    /// Tessera only: where each snapshot file came from.
    documents: BTreeMap<RelPath, DocumentSource>,
}

/// One agent thread's snapshot and its baseline, kept across turns.
pub struct RunWorkspace {
    dir: PathBuf,
    manifest: Manifest,
}

impl RunWorkspace {
    /// Reopens a run created earlier under `data`.
    pub fn open(data: &Path, id: &str) -> Result<RunWorkspace, Error> {
        validate_id(id)?;
        let dir = data.join(RUNS).join(id);
        let manifest = read_manifest(&dir)?.ok_or_else(|| Error::NotARun(dir.clone()))?;
        Ok(RunWorkspace { dir, manifest })
    }

    /// The agent's working directory.
    pub fn snapshot_dir(&self) -> PathBuf {
        self.dir.join("snapshot")
    }

    /// Tessera's map from snapshot path to the document it holds.
    pub fn documents(&self) -> &BTreeMap<RelPath, DocumentSource> {
        &self.manifest.documents
    }

    fn baseline_dir(&self) -> PathBuf {
        self.dir.join("baseline")
    }

    /// Makes `<data>/runs/<id>` with its marker, an empty snapshot and an empty baseline.
    fn create(data: &Path, id: &str) -> Result<RunWorkspace, Error> {
        validate_id(id)?;
        let runs = data.join(RUNS);
        crate::create_private_dir(&runs).map_err(io_error(&runs))?;
        let dir = runs.join(id);
        match fs::create_dir(&dir) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                return Err(Error::RunExists(id.to_owned()));
            }
            other => other.map_err(io_error(&dir))?,
        }
        crate::create_private_dir(&dir).map_err(io_error(&dir))?;
        let created_at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_secs());
        let run = RunWorkspace {
            dir,
            manifest: Manifest {
                marker: MARKER.to_owned(),
                created_at,
                baseline: BTreeMap::new(),
                documents: BTreeMap::new(),
            },
        };
        // The marker goes first, so a run that fails halfway is still swept.
        run.save_manifest()?;
        for folder in [run.snapshot_dir(), run.baseline_dir()] {
            crate::create_private_dir(&folder).map_err(io_error(&folder))?;
        }
        Ok(run)
    }

    fn save_manifest(&self) -> Result<(), Error> {
        let bytes = serde_json::to_vec_pretty(&self.manifest)
            .map_err(|error| Error::Manifest(error.to_string()))?;
        let staged = self.dir.join("run.json.tmp");
        fs::write(&staged, bytes).map_err(io_error(&staged))?;
        let target = self.dir.join(MANIFEST);
        fs::rename(&staged, &target).map_err(io_error(&target))
    }
}

fn validate_id(id: &str) -> Result<(), Error> {
    let valid = (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if valid {
        Ok(())
    } else {
        Err(Error::InvalidRunId(id.to_owned()))
    }
}

/// The run's manifest, or `None` when `dir` is not a real folder holding this crate's marker.
fn read_manifest(dir: &Path) -> Result<Option<Manifest>, Error> {
    let is_folder = fs::symlink_metadata(dir).is_ok_and(|found| found.is_dir());
    let path = dir.join(MANIFEST);
    if !is_folder || !fs::symlink_metadata(&path).is_ok_and(|found| found.is_file()) {
        return Ok(None);
    }
    let bytes = fs::read(&path).map_err(io_error(&path))?;
    Ok(serde_json::from_slice::<Manifest>(&bytes)
        .ok()
        .filter(|manifest| manifest.marker == MARKER))
}

/// Removes every run under `<data>/runs/` this crate created more than [`MAX_RUN_AGE`] before
/// `now`, and returns their ids. A folder without the marker is left alone.
pub fn sweep(data: &Path, now: SystemTime) -> Result<Vec<String>, Error> {
    let runs = data.join(RUNS);
    let entries = match fs::read_dir(&runs) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        other => other.map_err(io_error(&runs))?,
    };
    let cutoff = now
        .checked_sub(MAX_RUN_AGE)
        .and_then(|cutoff| cutoff.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_secs());
    let mut removed = Vec::new();
    for entry in entries {
        let entry = entry.map_err(io_error(&runs))?;
        let Some(id) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if validate_id(&id).is_err() {
            continue;
        }
        let dir = entry.path();
        // A run whose manifest is unreadable or foreign is not this crate's to delete.
        let Ok(Some(manifest)) = read_manifest(&dir) else {
            continue;
        };
        if manifest.created_at < cutoff {
            fs::remove_dir_all(&dir).map_err(io_error(&dir))?;
            removed.push(id);
        }
    }
    removed.sort();
    Ok(removed)
}

#[cfg(test)]
mod tests;
