//! Zed's file system with Tessera's save path (ADR 0011, ENC-SAVE-1, ADR 0018).
//!
//! Raw Zed mutations are confined to Tessera state and the system temp folder. Document saves
//! carry their buffer identity and go through `safe_save`, bound to the file the buffer read.
//! Document text comes in decoded by the registry in `documents` (docs/specs/m1-encodings/plan.md,
//! "Read doors"). A document's save never reaches `Fs`: Zed hands it, with its buffer, to the
//! writer [`TesseraFs::install`] sets (`project::buffer_store::BufferWriter`), which encodes it
//! from the buffer and writes it through the same door.

use std::{
    collections::HashMap,
    io::Cursor,
    path::{Path, PathBuf},
    pin::Pin,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use anyhow::{Context as _, Result};
use async_tar::Archive;
use fs::{
    CopyOptions, CreateOptions, FileHandle, Fs, JobEventReceiver, Metadata, PathEvent, ReadSeek,
    RealFs, RemoveOptions, RenameOptions, TrashId, TrashRestoreError, Watcher,
};
use futures::{AsyncRead, AsyncReadExt as _, Stream, StreamExt as _};
use git::repository::GitRepository;
use gpui::{App, AppContext as _, Entity, EntityId, Task};
use language::{Buffer, DiskState};
use npp_core::codepage::CodePage;
use project::{
    File, Worktree,
    buffer_store::{AttachLoadedBuffer, BufferLoader, BufferWriter, LoadedFile},
};
use rope::Rope;
use safe_save::{FileBinding, FileId, SaveError};
use text::LineEnding;
use util::rel_path::RelPath;

use crate::documents::{Copy, Documents, Refusal, Ticket};

fn is_stage_dir_name(component: &std::ffi::OsStr) -> bool {
    component
        .to_str()
        .and_then(|name| name.strip_prefix(".tessera-"))
        .filter(|name| name.len() == 36)
        .and_then(|name| uuid::Uuid::parse_str(name).ok())
        .is_some_and(|uuid| uuid.get_version_num() == 4)
}

/// A swap briefly puts the original inode here. If the worktree indexes it, its rename
/// tracker can move the document to the staging file instead of keeping the published path.
fn in_save_stage(path: &Path) -> bool {
    path.iter().any(is_stage_dir_name)
}

/// True only when `current` is the exact transient swap path (`<parent>/.tessera-<v4-uuid>/doc`)
/// created by `safe_save` beside `last`. Evaluated independently of whether `last` still exists so
/// an external move or delete before staging cleanup never retargets the worktree onto the staging
/// file. A real user rename (even to `.tessera-<v4-uuid>` or `.tessera-drafts`) returns false.
fn is_save_stage_swap(current: &Path, last: &Path) -> bool {
    current.file_name() == Some(std::ffi::OsStr::new("doc"))
        && current.parent().is_some_and(|dir| {
            dir.file_name().is_some_and(is_stage_dir_name) && dir.parent() == last.parent()
        })
}

/// Wraps an OS file handle so `F_GETPATH` during `safe_save`'s atomic swap (which briefly leaves
/// the old inode at `.tessera-<uuid>/doc`) never causes Zed's single-file worktree rename tracker
/// to move an open document onto the transient staging path.
#[derive(Debug)]
struct StageHidingHandle {
    inner: Arc<dyn FileHandle>,
    last_known: std::sync::Mutex<PathBuf>,
}

impl FileHandle for StageHidingHandle {
    fn current_path(&self, fs: &Arc<dyn Fs>) -> Result<PathBuf> {
        let current = self.inner.current_path(fs)?;
        let mut last = self
            .last_known
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if is_save_stage_swap(&current, &last) {
            return Ok(last.clone());
        }
        *last = current.clone();
        Ok(current)
    }
}

/// Zed's `LocalWorktree::load_file` limit (`worktree.rs:1715-1728`).
const FILE_SIZE_MAX: u64 = 6 * 1024 * 1024 * 1024;
/// Most bytes `Fs::load` reads: the bound on Notepad++'s own format files.
const LOAD_SIZE_MAX: u64 = npp_core::formats::MAX_FILE_BYTES as u64;
/// Largest file that does not require Notepad++'s 2 GB confirmation (`Buffer.cpp:2044-2049`).
pub(crate) const HUGE_UNAPPROVED_LIMIT: u64 = i32::MAX as u64 - (1 << 20);
/// Maximum bytes copied by FILE-BACKUP-1 before Save.
const BACKUP_READ_LIMIT: u64 = 2 * 1024 * 1024 * 1024;

/// Reads `path` (at most `limit` bytes) and binds it to the very file read, which the bytes come
/// back with: the binding is the reading document's own (hardening K1), never shared by path. A
/// path Tessera cannot bind (missing, a folder, unreadable) gets the `io::Error` a plain read
/// gives, whose kind Zed's callers check. Synchronous: `load_bytes` runs it on a blocking thread,
/// `load` on Zed's background executor.
fn read_bound_at_most(path: &Path, limit: u64) -> Result<(Vec<u8>, FileBinding)> {
    safe_save::read_bound_at_most(path, limit).map_err(|refused| match std::fs::metadata(path) {
        Err(io) => anyhow::Error::new(io).context(format!("reading {path:?}")),
        Ok(_) => anyhow::Error::new(refused),
    })
}

#[cfg(test)]
fn read_bound(path: &Path) -> Result<(Vec<u8>, FileBinding)> {
    read_bound_at_most(path, FILE_SIZE_MAX)
}

/// The two folders Zed's raw mutations may change: Tessera's data folder and the system
/// temporary folder (ADR 0018, the raw-mutation boundary).
fn raw_roots() -> [PathBuf; 2] {
    [paths::data_dir().clone(), std::env::temp_dir()]
}

/// Runs `change` with the raw roots as the slice `safe_save::within` takes.
fn in_roots<T>(change: impl FnOnce(&[&Path]) -> T) -> T {
    let roots = raw_roots();
    change(&[roots[0].as_path(), roots[1].as_path()])
}

/// A raw write (`Fs::save`, `Fs::write`): `bytes` to `path` through the bound writer against
/// `known`, what Tessera last read or raw-wrote at the path, and the binding of the file written.
/// The folder is reached from a raw root by descriptors (`safe_save::within`), missing folders
/// made on the way, and the writer works in that folder: no path is looked up after the walk
/// (Codex review of 79041cd, P1). A link at the name is never followed.
fn write_bound(
    path: &Path,
    bytes: &[u8],
    known: Option<FileBinding>,
) -> Result<FileBinding, SaveError> {
    let within =
        in_roots(|roots| safe_save::within::within(roots, path, true)).map_err(|error| {
            SaveError::WriteFailed {
                path: path.to_path_buf(),
                reason: error.to_string(),
            }
        })?;
    let binding = match known {
        None => within.binding()?,
        // A raw write recreates a file deleted since in the same folder, as a Save does (K9).
        Some(known) => match (&known, within.binding()) {
            (FileBinding::File { folder, .. }, Ok(FileBinding::Absent { .. }))
                if *folder == within.folder() =>
            {
                known.after_deletion()
            }
            _ => known,
        },
    };
    within.write(bytes, &binding).map(|saved| saved.binding)
}

/// The entry a binding names: its folder, file and final name.
fn entry(
    binding: &FileBinding,
) -> Option<(
    safe_save::NodeIdentity,
    safe_save::NodeIdentity,
    &std::ffi::OsStr,
)> {
    match binding {
        FileBinding::File {
            folder, file, name, ..
        } => Some((*folder, *file, name.as_os_str())),
        _ => None,
    }
}

/// Whether `destination`, bound just now at `path`, is the entry `mine` names: the same file under
/// the same name in the same folder, or that name, found deleted, in that folder.
fn is_entry(mine: &FileBinding, source: &Path, destination: &FileBinding, path: &Path) -> bool {
    match (mine, destination) {
        (
            FileBinding::File { folder, name, .. },
            FileBinding::Absent {
                folder: Some(now), ..
            },
        ) => folder == now && path.file_name() == Some(name.as_os_str()),
        (
            FileBinding::Absent {
                folder: Some(folder),
                previous: Some(_),
            },
            FileBinding::Absent {
                folder: Some(now), ..
            },
        ) => folder == now && source.file_name() == path.file_name(),
        _ => entry(mine).is_some() && entry(mine) == entry(destination),
    }
}

pub struct TesseraFs {
    inner: Arc<RealFs>,
    /// Zed's background executor, which `load` reads on, as `RealFs::load` does.
    executor: gpui::BackgroundExecutor,
    door: Door,
}

/// The one door every byte Tessera writes goes through (ENC-SAVE-1), shared by `Fs` and the
/// document writer.
#[derive(Clone, Default)]
struct Door {
    documents: Arc<Documents>,
    /// What each path named when Tessera last read it or a raw write (`Fs::save`, `Fs::write`)
    /// wrote it, for raw writes only (K1 for Zed's own files): a document's save is bound by the
    /// document's own binding (`Documents::save_binding`) and never looks here.
    raw: Arc<Mutex<HashMap<PathBuf, FileBinding>>>,
    /// One write at a time from the disk to the record, so the registry's last write is the one
    /// on disk.
    saving: Arc<Mutex<()>>,
    /// The last save this door refused, for the quit.
    refused: RefusedSave,
    /// What this door moved to the Trash, by the id it gave: the path it was at, and the entry,
    /// the folder it left and where it is in the Trash. `Fs::restore` puts it back
    /// ([`Door::restore`]).
    trashed: Arc<Mutex<Vec<(TrashId, PathBuf, safe_save::Trashed)>>>,
}

/// The door's Trash ids sit in a version range Zed's slotmap of `RealFs` trash ids never reaches
/// (it starts at version 1 and steps by 2 per reuse), so one never names the other's entry.
const DOOR_TRASH_VERSION: u64 = 0xFFFF_0001;
static NEXT_TRASH: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

enum WriteOutcome {
    Saved,
    Refused(Refused),
    BackupFailed { error: String, target: PathBuf },
}

impl Door {
    /// Writes `bytes` to `path` through the bound writer, then records them for the ticket's
    /// document. Synchronous: callers run it on a blocking thread.
    ///
    /// Claims are checked here, under the lock every claim is added under (`State::claims`), so
    /// no write decided on before someone claimed the file lands after (Codex m1g, m1h): a write
    /// that is no document's save (`Fs::save`, `Fs::write`) is refused on any claimed file, and a
    /// document's save on a file someone else claims.
    fn write(&self, path: &Path, bytes: &[u8], ticket: Option<&Ticket>) -> Result<(), Refused> {
        match self.write_with_backup(path, bytes, ticket, None) {
            WriteOutcome::Saved => Ok(()),
            WriteOutcome::Refused(refused) => Err(refused),
            WriteOutcome::BackupFailed { error, target } => {
                Err(Refused::Writer(SaveError::WriteFailed {
                    path: target,
                    reason: error,
                }))
            }
        }
    }

    /// Writes `bytes` to `path` under the save lock, optionally performing FILE-BACKUP-1's
    /// symlink-safe backup AFTER validating `ticket.abandoned()`, claims, K1 binding, expected
    /// revision, writability, and free space, from the verified open source descriptor.
    fn write_with_backup(
        &self,
        path: &Path,
        bytes: &[u8],
        ticket: Option<&Ticket>,
        backup: Option<&(safe_save::BackupDestination, PathBuf)>,
    ) -> WriteOutcome {
        #[cfg(test)]
        gate::pass(path, gate::Call::Write);
        #[cfg(test)]
        self.documents.1.queue(true);
        let _one_at_a_time = self.lock();
        #[cfg(test)]
        self.documents.1.queue(false);
        // Checked against every claim (`State::claims`): a save, decided while the file was its
        // own or free, lands only while no one else claims the file.
        if let Some(ticket) = ticket
            && ticket.abandoned()
        {
            #[cfg(test)]
            self.documents.1.refused();
            return WriteOutcome::Refused(Refused::Writer(SaveError::WriteFailed {
                path: path.to_path_buf(),
                reason: "its save was cancelled".into(),
            }));
        }
        if ticket.is_none()
            && let Err(error) = check_raw_path(path)
        {
            #[cfg(test)]
            self.documents.1.refused();
            return WriteOutcome::Refused(Refused::Writer(SaveError::WriteFailed {
                path: path.to_path_buf(),
                reason: error.to_string(),
            }));
        }
        let claimed = self.documents.claimant(path, ticket.map(Ticket::buffer));
        let refusal = claimed.map(|_| match ticket {
            None => Refusal::Raw(path.to_path_buf()),
            Some(_) => Refusal::Open(path.to_path_buf()),
        });
        if let Some(refusal) = refusal {
            #[cfg(test)]
            self.documents.1.refused();
            return WriteOutcome::Refused(Refused::Document(refusal));
        }
        // A raw write is checked; another program may act before it reaches its folder.
        #[cfg(test)]
        if ticket.is_none() {
            gate::pass(path, gate::Call::Checked);
        }
        // Only `Unmade::make` creates missing folders for document saves; a deleted parent of an
        // existing bound file is rejected by K1 instead of recreating orphaned directories.
        let made = match ticket.and_then(Ticket::unmade) {
            Some(unmade) => match unmade.make(path) {
                Ok(made) => Some(made),
                Err(error) => return WriteOutcome::Refused(Refused::Writer(error)),
            },
            None => None,
        };
        // Tests read the disk under this lock, so a file never holds bytes the journal lacks.
        #[cfg(test)]
        let mut journal = self.documents.1.lock();
        // A document's save is checked against the file its frozen bytes are based on (ADR 0018,
        // the one rule): the document's own binding, never a path map (Codex on 97c9b96, P1). A
        // raw write is checked against what Tessera last read or raw-wrote at the path.
        let written = match ticket {
            Some(ticket) => {
                // `made` binds a Save As into folders the door just made ([`Unmade::make`]).
                let binding = match made {
                    Some(made) => made,
                    None => match self.documents.save_binding(ticket) {
                        Ok(binding) => binding,
                        Err(error) => return WriteOutcome::Refused(Refused::Writer(error)),
                    },
                };
                let revision = ticket.expected_revision(&binding);
                // The write is decided; the one-rule checker plays another program here.
                #[cfg(test)]
                gate::between();
                if ticket.create_only() {
                    // A new file replaces none, so there is nothing to back up.
                    match safe_save::create_atomically(path, bytes, &binding) {
                        Ok(written) => written.binding,
                        Err(error) => return WriteOutcome::Refused(Refused::Writer(error)),
                    }
                } else if let Some((destination, display_target)) = backup {
                    match safe_save::write_atomically_with_backup(
                        path,
                        bytes,
                        &binding,
                        revision,
                        Some(destination),
                        BACKUP_READ_LIMIT,
                        |target| {
                            if self.documents.claimant(target, None).is_some() {
                                Err(Refusal::Open(target.to_path_buf()).to_string())
                            } else {
                                Ok(())
                            }
                        },
                    ) {
                        Ok(written) => written.binding,
                        Err(safe_save::WriteWithBackupError::Backup(error)) => {
                            return WriteOutcome::BackupFailed {
                                error: error.to_string(),
                                target: display_target.clone(),
                            };
                        }
                        Err(safe_save::WriteWithBackupError::Save(error)) => {
                            return WriteOutcome::Refused(Refused::Writer(error));
                        }
                        Err(safe_save::WriteWithBackupError::SaveWithKeptBackup {
                            save,
                            backup_path,
                            kept_at,
                        }) => {
                            log::error!(
                                "save of {} failed ({save}); previous backup of {} was kept at {}",
                                path.display(),
                                backup_path.display(),
                                kept_at.display()
                            );
                            return WriteOutcome::Refused(Refused::WriterWithKeptBackup {
                                save,
                                backup_path,
                                kept_at,
                            });
                        }
                    }
                } else {
                    match safe_save::write_atomically_checking_revision(
                        path, bytes, &binding, revision,
                    ) {
                        Ok(written) => written.binding,
                        Err(error) => return WriteOutcome::Refused(Refused::Writer(error)),
                    }
                }
            }
            None => {
                let known = self.raw_bindings().get(path).cloned();
                match write_bound(path, bytes, known) {
                    Ok(written) => {
                        self.raw_bindings()
                            .insert(path.to_path_buf(), written.clone());
                        written
                    }
                    Err(error) => return WriteOutcome::Refused(Refused::Writer(error)),
                }
            }
        };
        #[cfg(test)]
        gate::pass(path, gate::Call::Landing);
        if let Some(ticket) = ticket {
            self.documents.landed(ticket, written);
        }
        #[cfg(test)]
        journal.push(crate::documents::Landed {
            seq: ticket.map(|ticket| ticket.seq),
            path: path.to_path_buf(),
            bytes: bytes.to_vec(),
        });
        WriteOutcome::Saved
    }

    /// Writes a Save a Copy As through the bound writer, under the lock every claim is checked
    /// under: refused on a file another document claims, as Save As is. The destination is the
    /// one its panel approved, frozen in the panel's turn ([`Copy::approved`]); this thread never
    /// samples it (Codex review of 79041cd, P1). That binding is what everything is decided on:
    /// it is the document's own file only when it is the entry the document is bound to
    /// ([`is_entry`]), never because a path resolves there; the claims are checked against its
    /// inode; and the writer writes only to it, so a file put at the name since the panel is a
    /// change the writer refuses (K1), and where there was none it creates exclusively. The
    /// document's binding is its own, from its own read or write, never another window's read of
    /// the same path (Codex on 97c9b96, P1). Written over the document's own file, the document
    /// is bound to the file written (`Documents::copied`); no Save As claim comes of it.
    fn write_copy(&self, path: &Path, copy: &Copy) -> Result<(), Refused> {
        #[cfg(test)]
        gate::pass(path, gate::Call::Write);
        let _one_at_a_time = self.lock();
        let binding = copy.approved.clone().map_err(Refused::Writer)?;
        #[cfg(test)]
        gate::pass(path, gate::Call::Bound);
        let own = self
            .documents
            .copy_binding(copy)
            .filter(|(source, mine)| is_entry(mine, source, &binding, path));
        if self
            .documents
            .copy_claimant(copy, path, FileId::bound(path, &binding), own.is_some())
            .is_some()
        {
            #[cfg(test)]
            self.documents.1.refused();
            return Err(Refused::Document(Refusal::Open(path.to_path_buf())));
        }
        #[cfg(test)]
        gate::pass(path, gate::Call::Checked);
        // The copy is decided; the one-rule checker plays another program here.
        #[cfg(test)]
        gate::between();
        #[cfg(test)]
        let mut journal = self.documents.1.lock();
        let approved = match &own {
            Some((_, mine @ FileBinding::Absent { .. })) => mine,
            _ => &binding,
        };
        let written = safe_save::write_atomically_checking_revision(
            path,
            &copy.bytes,
            approved,
            copy.revision,
        )
        .map_err(Refused::Writer)?
        .binding;
        if own.is_some() {
            self.documents.copied(copy, &written);
        }
        #[cfg(test)]
        journal.push(crate::documents::Landed {
            seq: None,
            path: path.to_path_buf(),
            bytes: copy.bytes.clone(),
        });
        Ok(())
    }

    /// Moves `buffer`'s document's file to the Trash, under the save lock: only while that
    /// document is the file's sole claimant and the entry taken from the name is the very file
    /// Tessera last read or wrote for it. `safe_save::trash_bound` checks the entry, renames it
    /// into its volume's Trash through descriptors, and checks what arrived, so a file another
    /// program puts at the name, however late, never stays in the Trash. The path's binding and
    /// the document's claim go only once the file is in the Trash.
    fn trash(&self, buffer: EntityId, path: &Path) -> Result<TrashId, Refused> {
        let _one_at_a_time = self.lock();
        self.documents
            .sole_claimant(buffer, path)
            .map_err(Refused::Document)?;
        let bound = (self.documents.binding_of(buffer)).unwrap_or(FileBinding::Unknown);
        #[cfg(test)]
        gate::pass(path, gate::Call::Checked);
        // The move is decided; the one-rule checker plays another program here.
        #[cfg(test)]
        gate::between();
        #[cfg(not(test))]
        let moved = safe_save::trash_bound(path, &bound);
        #[cfg(test)]
        let moved = safe_save::trash_bound_into(path, &bound, test_trash());
        let moved = moved.map_err(|error| match error {
            SaveError::FileChangedOnDisk { .. } => Refused::Document(Refusal::NotTrashed(
                path.to_path_buf(),
                "changed on disk since Tessera last read or saved it",
            )),
            other => Refused::Writer(other),
        })?;
        self.documents.trashed(buffer);
        let mut trashed = self.trashed.lock().unwrap_or_else(PoisonError::into_inner);
        let index = u64::from(NEXT_TRASH.fetch_add(1, std::sync::atomic::Ordering::SeqCst));
        let id = TrashId::from_proto(DOOR_TRASH_VERSION << 32 | index);
        trashed.push((id, path.to_path_buf(), moved));
        Ok(id)
    }

    /// Flips the owner write bit of `buffer`'s document's file, under the save lock, on the very
    /// file the document is bound to (`safe_save::toggle_owner_write_bound`); returns whether the
    /// file is now read-only.
    fn toggle_owner_write(&self, buffer: EntityId, path: &Path) -> Result<bool, Refused> {
        let _one_at_a_time = self.lock();
        let bound = (self.documents.binding_of(buffer)).unwrap_or(FileBinding::Unknown);
        safe_save::toggle_owner_write_bound(path, &bound).map_err(Refused::Writer)
    }

    /// Renames `buffer`'s document's file `from` to `to`, under the save lock (File › Rename): only
    /// while no load, Save As or reload claims `from` and no one claims `to`, and only the very
    /// file the document is bound to, never a file put at its name since
    /// (`safe_save::rename_bound`, `RENAME_EXCL` through both folders' descriptors, `to`'s held
    /// since its panel returned). The document is rebound to the file at `to` before the lock is
    /// let go, as its own Save rebinds it.
    fn rename(
        &self,
        buffer: EntityId,
        from: &Path,
        target: &safe_save::RenameTarget,
    ) -> Result<(), Refused> {
        let to = target.path();
        let _one_at_a_time = self.lock();
        self.documents
            .renaming(buffer, from, to)
            .map_err(Refused::Document)?;
        let bound = (self.documents.binding_of(buffer)).unwrap_or(FileBinding::Unknown);
        #[cfg(test)]
        gate::pass(from, gate::Call::Checked);
        #[cfg(test)]
        gate::between();
        let moved = safe_save::rename_bound(from, &bound, target).map_err(|error| match error {
            SaveError::FileChangedOnDisk { .. } => Refused::Document(Refusal::NotRenamed(
                from.to_path_buf(),
                "changed on disk since Tessera last read or saved it",
            )),
            other => Refused::Writer(other),
        })?;
        if let Some(reason) = &moved.unsynced {
            log::warn!(
                "{} was renamed, but its folders' sync failed: {reason}",
                to.display()
            );
        }
        self.documents.renamed(buffer, to, moved.binding);
        Ok(())
    }

    /// Where a file this door trashed was, if `id` is one of them.
    fn trashed_from(&self, id: TrashId) -> Option<PathBuf> {
        self.trashed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .find(|(trashed, _, _)| *trashed == id)
            .map(|(_, from, _)| from.clone())
    }

    /// Puts a file this door trashed back at its path, under the save lock, only while no
    /// document claims the path, nothing is at it, and the Trash entry and the folder are still
    /// the ones the door moved and left (`safe_save::restore_trashed`).
    fn restore(&self, id: TrashId) -> std::result::Result<PathBuf, TrashRestoreError> {
        let _one_at_a_time = self.lock();
        let mut trashed = self.trashed.lock().unwrap_or_else(PoisonError::into_inner);
        let index = trashed
            .iter()
            .position(|(trashed, _, _)| *trashed == id)
            .ok_or(TrashRestoreError::AlreadyRestored)?;
        let (_, from, moved) = trashed[index].clone();
        if let Some(claim) = self.documents.claimant(&from, None) {
            return Err(TrashRestoreError::Unknown {
                description: format!("“{}” is open in Tessera", claim.display()),
            });
        }
        safe_save::restore_trashed(&moved, &from).map_err(|code| {
            let error = std::io::Error::from_raw_os_error(code);
            match error.kind() {
                std::io::ErrorKind::AlreadyExists => {
                    TrashRestoreError::Collision { path: from.clone() }
                }
                std::io::ErrorKind::StaleNetworkFileHandle => TrashRestoreError::Unknown {
                    description: "its Trash entry or its folder is no longer the one Tessera \
                                  moved it from"
                        .to_owned(),
                },
                std::io::ErrorKind::Unsupported => TrashRestoreError::Unknown {
                    description: safe_save::NO_EXCLUSIVE_RENAME.to_owned(),
                },
                _ => TrashRestoreError::Unknown {
                    description: error.to_string(),
                },
            }
        })?;
        trashed.remove(index);
        Ok(from)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, ()> {
        self.saving.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn raw_bindings(&self) -> std::sync::MutexGuard<'_, HashMap<PathBuf, FileBinding>> {
        self.raw.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The door app commands reach without going through `Fs` ([`save_prepared_copy`], [`trash`]), set by
/// [`TesseraFs::install`] beside the document writer.
#[derive(Clone)]
struct FileDoor(Door);

impl gpui::Global for FileDoor {}

fn file_door(cx: &App) -> Result<Door> {
    cx.try_global::<FileDoor>()
        .map(|found| found.0.clone())
        .context("Tessera's file system is not installed")
}

/// File › Save a Copy As (`NppCommands.cpp:452-454`; `NppIO.cpp:2048-2055`;
/// `Buffer.cpp:1706-1710`): writes `buffer`'s text, encoded as Save encodes it, to `destination`
/// through `safe_save`. The document keeps its path, file, unsaved state and title. Refused when
/// another document claims the destination. Call it in the turn the panel returns `destination`:
/// what is there then is what the copy may replace ([`Documents::copy_of`]).
#[cfg(test)]
pub fn save_copy(buffer: &Entity<Buffer>, destination: &Path, cx: &mut App) -> Task<Result<()>> {
    let door = match file_door(cx) {
        Ok(door) => door,
        Err(error) => return Task::ready(Err(error)),
    };
    let copy = match door.documents.copy_of(buffer, destination, cx) {
        Ok(copy) => copy,
        Err(refusal) => return Task::ready(Err(for_prompt(refusal))),
    };
    save_prepared_copy(destination.to_path_buf(), copy, cx)
}

pub(crate) fn save_prepared_copy(target: PathBuf, copy: Copy, cx: &mut App) -> Task<Result<()>> {
    let door = match file_door(cx) {
        Ok(door) => door,
        Err(error) => return Task::ready(Err(error)),
    };
    if let Some(refusal) = door.forbidden(cx) {
        return Task::ready(Err(refusal));
    }
    let writing = smol::unblock(move || door.write_copy(&target, &copy));
    cx.spawn(async move |_| writing.await.map_err(for_prompt))
}

/// File › Move to Recycle Bin (`NppIO.cpp:2346-2380`): moves `buffer`'s document's file to its
/// volume's Trash, then closes its tabs in every window without asking (`doClose` in both views).
/// Refused unless the document is the file's sole claimant and the entry that reaches the Trash is
/// the file it is bound to ([`Door::trash`]). Returns the Trash entry, which `Fs::restore` puts
/// back.
pub fn trash(buffer: &Entity<Buffer>, cx: &mut App) -> Task<Result<TrashId>> {
    let door = match file_door(cx) {
        Ok(door) => door,
        Err(error) => return Task::ready(Err(error)),
    };
    let id = buffer.entity_id();
    let Some(path) = buffer
        .read(cx)
        .file()
        .and_then(|file| file.as_local())
        .map(|file| file.abs_path(cx))
    else {
        return Task::ready(Err(anyhow::anyhow!(
            "an untitled document has no file to move to the Trash"
        )));
    };
    let trashing = smol::unblock(move || door.trash(id, &path));
    cx.spawn(async move |cx| {
        let trashed = trashing.await.map_err(for_prompt)?;
        cx.update(|cx| crate::documents::close_everywhere(id, cx));
        Ok(trashed)
    })
}

/// Edit › Read-Only Attribute in Windows (EDIT-RO-2): flips the owner write bit of `buffer`'s
/// document's file through the door ([`Door::toggle_owner_write`]); resolves to whether the file
/// is now read-only.
pub fn toggle_owner_write(buffer: &Entity<Buffer>, cx: &mut App) -> Task<Result<bool>> {
    let door = match file_door(cx) {
        Ok(door) => door,
        Err(error) => return Task::ready(Err(error)),
    };
    let id = buffer.entity_id();
    let Some(path) = buffer
        .read(cx)
        .file()
        .and_then(|file| file.as_local())
        .map(|file| file.abs_path(cx))
    else {
        return Task::ready(Err(anyhow::anyhow!("an untitled document has no file")));
    };
    let toggling = smol::unblock(move || door.toggle_owner_write(id, &path));
    cx.spawn(async move |_| toggling.await.map_err(for_prompt))
}

/// File › Save Session (NppIO.cpp:2921-2964): writes `bytes` to the file the user chose through
/// safe_save, under the save lock. `approved` is the destination as the panel's path named it the
/// moment the panel returned ([`FileBinding::destination`]): the file the user agreed to replace,
/// or none, which the write then creates exclusively. A file any document claims is refused
/// (Save As's rule), so a session never lands on an open document.
pub fn write_chosen(
    path: &Path,
    bytes: Vec<u8>,
    approved: std::result::Result<FileBinding, SaveError>,
    cx: &App,
) -> Task<Result<()>> {
    let door = match file_door(cx) {
        Ok(door) => door,
        Err(error) => return Task::ready(Err(error)),
    };
    let path = path.to_path_buf();
    let writing = smol::unblock(move || {
        let _one_at_a_time = door.lock();
        let binding = approved.map_err(Refused::Writer)?;
        if door.documents.claimant(&path, None).is_some() {
            return Err(Refused::Document(Refusal::Open(path.clone())));
        }
        safe_save::write_atomically(&path, &bytes, &binding).map_err(Refused::Writer)?;
        Ok(())
    });
    cx.background_spawn(async move { writing.await.map_err(for_prompt) })
}

/// File › Rename for a saved file (`NppIO.cpp:2097-2133`, `Buffer.cpp:1212-1237`): moves
/// `buffer`'s document's file to `to` on disk through the door ([`Door::rename`]), then gives the
/// buffer its file at `to`, and every other window's buffer on the same file too, whose document
/// follows only by identity ([`Documents::file_changed`]). The text, its undo and its unsaved
/// state stay. A name that exists is refused, never replaced (`RENAME_EXCL`; Notepad++'s
/// `MoveFileEx` replaces it, recorded in docs/spec/03-editing.md, VIEW-RENAME-1). `to`'s folder is
/// opened here, in the turn the caller's panel returned, and the file moves into that folder only.
pub fn rename(
    buffer: &Entity<Buffer>,
    project: &Entity<project::Project>,
    to: &Path,
    cx: &mut App,
) -> Task<Result<()>> {
    let door = match file_door(cx) {
        Ok(door) => door,
        Err(error) => return Task::ready(Err(error)),
    };
    let id = buffer.entity_id();
    let Some(from) = buffer
        .read(cx)
        .file()
        .and_then(|file| file.as_local())
        .map(|file| file.abs_path(cx))
    else {
        return Task::ready(Err(anyhow::anyhow!(
            "an untitled document has no file to rename"
        )));
    };
    let target = match safe_save::RenameTarget::open(to) {
        Ok(target) => target,
        Err(error) => return Task::ready(Err(for_prompt(error))),
    };
    let to = to.to_path_buf();
    let moving_from = from.clone();
    let moving = smol::unblock(move || door.rename(id, &moving_from, &target));
    let mut followers = vec![(buffer.clone(), project.clone())];
    for window in cx.windows() {
        let Some(multi) = window.downcast::<workspace::MultiWorkspace>() else {
            continue;
        };
        let Ok(multi) = multi.read(cx) else { continue };
        for workspace in multi.workspaces() {
            let project = workspace.read(cx).project().clone();
            for other in project.read(cx).opened_buffers(cx) {
                let same = other
                    .read(cx)
                    .file()
                    .and_then(|file| file.as_local())
                    .is_some_and(|file| file.abs_path(cx) == from);
                if same && other != *buffer {
                    followers.push((other, project.clone()));
                }
            }
        }
    }
    cx.spawn(async move |cx| {
        moving.await.map_err(for_prompt)?;
        for (buffer, project) in followers {
            let found = project.update(cx, |project, cx| {
                project.find_or_create_worktree(&to, false, cx)
            });
            let (worktree, path) = found.await?;
            let (fs, is_private) = worktree.read_with(cx, |worktree, _| {
                let local = worktree.as_local().context("not a local worktree")?;
                anyhow::Ok((local.fs().clone(), local.is_path_private(&path)))
            })?;
            let file =
                finish_write(worktree.downgrade(), path, to.clone(), is_private, fs, cx).await?;
            buffer.update(cx, |buffer, cx| buffer.file_updated(file, cx));
            cx.update(|cx| {
                if let Some(documents) = crate::documents::global(cx) {
                    documents.file_changed(&buffer, cx);
                }
            });
        }
        Ok(())
    })
}

/// The door Search › Replace in Files writes the files no document shows through (SRCH-FIF-1),
/// taken in the turn the command starts and carried to its worker ([`files_door`]).
#[derive(Clone)]
pub(crate) struct FilesDoor(Door);

/// The installed door, for Replace in Files.
pub(crate) fn files_door(cx: &App) -> Result<FilesDoor> {
    file_door(cx).map(FilesDoor)
}

impl FilesDoor {
    /// Writes `bytes` over the file `name` in `folder`, against the binding of its read, by name
    /// through the folder's descriptor (`safe_save::Folder::write`). `Ok(None)`, nothing
    /// written, while anyone claims the file: an open or loading document, a Save As not adopted
    /// yet, a reload not ended. Checked under the lock every claim is added under, as
    /// [`Door::write`] checks a raw write (ADR 0018, Claims and the caller note).
    pub(crate) fn write(
        &self,
        folder: &safe_save::Folder,
        name: &std::ffi::OsStr,
        bytes: &[u8],
        binding: &FileBinding,
    ) -> std::result::Result<Option<FileBinding>, SaveError> {
        let _one_at_a_time = self.0.lock();
        if self
            .0
            .documents
            .claimant(&folder.path().join(name), None)
            .is_some()
        {
            return Ok(None);
        }
        folder
            .write(name, bytes, binding)
            .map(|saved| Some(saved.binding))
    }

    /// A door over `documents` alone, for a test that drives Replace in Files without the app.
    #[cfg(test)]
    pub(crate) fn of(documents: Arc<Documents>) -> Self {
        FilesDoor(Door {
            documents,
            ..Door::default()
        })
    }
}

/// The end of the refusal the load door gives a file it opens otherwise.
const NOT_A_DOCUMENT: &str = "opened otherwise, not as a document";

/// Puts back everything this app's door moved to the test Trash ([`test_trash`]) when dropped,
/// so a test leaves nothing there even when it fails or panics.
#[cfg(test)]
pub(crate) struct TrashRestorer(Door);

#[cfg(test)]
impl TrashRestorer {
    pub(crate) fn new(cx: &mut gpui::TestAppContext) -> Self {
        Self(cx.update(|cx| file_door(cx).expect("installed")))
    }

    /// Where in the Trash each file this app's door moved there went.
    pub(crate) fn trashed_at(&self) -> Vec<PathBuf> {
        (self
            .0
            .trashed
            .lock()
            .unwrap_or_else(PoisonError::into_inner))
        .iter()
        .map(|(_, _, moved)| moved.at.clone())
        .collect()
    }

    /// Puts back what was trashed so far; returns where each went. Fails the test when any of
    /// it had gone to the user's own Trash ([`in_the_users_trash`]), after putting it back.
    pub(crate) fn restore(&self) -> Vec<PathBuf> {
        let trashed: Vec<_> = (self
            .0
            .trashed
            .lock()
            .unwrap_or_else(PoisonError::into_inner))
        .iter()
        .map(|(id, _, moved)| (*id, moved.at.clone()))
        .collect();
        let restored = trashed
            .iter()
            .filter_map(|(id, _)| match self.0.restore(*id) {
                Ok(restored) => Some(restored),
                Err(error) if std::thread::panicking() => {
                    eprintln!("a trashed test file was not restored: {error:?}");
                    None
                }
                Err(error) => panic!("a trashed test file was not restored: {error:?}"),
            })
            .collect();
        let reached: Vec<_> = trashed
            .iter()
            .map(|(_, at)| at)
            .filter(|at| in_the_users_trash(at))
            .collect();
        if !reached.is_empty() && !std::thread::panicking() {
            panic!("a test moved a file into the user's own Trash: {reached:?}");
        }
        restored
    }
}

/// The Trash every test's Move to Recycle Bin uses: `tessera-test-Trash` in the temporary
/// folder, on the volume of the folders the tests' files live in (`safe_save` refuses a stand-in
/// on another volume). Each test puts back what it moved ([`TrashRestorer`]).
#[cfg(test)]
pub(crate) fn test_trash() -> &'static Path {
    static FOLDER: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    FOLDER.get_or_init(|| {
        use std::os::unix::fs::DirBuilderExt as _;
        let folder = std::env::temp_dir().join("tessera-test-Trash");
        match std::fs::DirBuilder::new().mode(0o700).create(&folder) {
            Err(error) if error.kind() != std::io::ErrorKind::AlreadyExists => {
                panic!("the test Trash {}: {error}", folder.display())
            }
            _ => folder.canonicalize().expect("the test Trash resolves"),
        }
    })
}

/// Whether `at` is in this user's own Trash (`~/.Trash`), which no test may touch.
#[cfg(test)]
pub(crate) fn in_the_users_trash(at: &Path) -> bool {
    let Some(home) = std::env::home_dir() else {
        return false;
    };
    let trash = home.join(".Trash");
    at.starts_with(&trash) || trash.canonicalize().is_ok_and(|real| at.starts_with(real))
}

#[cfg(test)]
impl Drop for TrashRestorer {
    fn drop(&mut self) {
        self.restore();
    }
}

/// Why a save did not reach the disk: the registry's refusal or the writer's.
#[derive(Debug)]
enum Refused {
    Document(Refusal),
    Writer(SaveError),
    /// A save error where the prior backup could not be put back either (finding S4): keep the
    /// original `SaveError` intact so an ambiguous swap error is not rewritten as `WriteFailed`.
    WriterWithKeptBackup {
        save: SaveError,
        backup_path: PathBuf,
        kept_at: PathBuf,
    },
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refused::Document(refusal) => refusal.fmt(f),
            Refused::Writer(error) => error.fmt(f),
            Refused::WriterWithKeptBackup {
                save,
                backup_path,
                kept_at,
            } => write!(
                f,
                "{save} Previous backup of “{}” was kept at “{}”.",
                backup_path.display(),
                kept_at.display()
            ),
        }
    }
}

/// Which door a read came through.
#[derive(Clone, Copy)]
enum ReadDoor {
    /// `open_sync`: text reads only, always decoded.
    Open(Option<CodePage>),
    /// `load_bytes`: reloads and images, decoded only for a path a document claims.
    Load(Option<crate::documents::ReloadClaim>),
}

impl TesseraFs {
    pub fn new(inner: Arc<RealFs>, executor: gpui::BackgroundExecutor) -> Self {
        Self {
            inner,
            executor,
            door: Door::default(),
        }
    }

    /// The last save this file system refused; `main` makes it the app's global.
    pub fn refused_save(&self) -> RefusedSave {
        self.door.refused.clone()
    }

    /// The registry the doors decode and encode with; the app adopts buffers into it.
    pub fn documents(&self) -> Arc<Documents> {
        self.door.documents.clone()
    }

    /// A frozen ticket's write through the door, as the writer Zed calls runs it: the one-rule
    /// checker drives the door without a worktree.
    #[cfg(test)]
    pub(crate) fn write_ticket(&self, ticket: &Ticket) -> std::result::Result<(), String> {
        self.door
            .write(ticket.path(), &ticket.bytes, Some(ticket))
            .map_err(|refused| refused.to_string())
    }

    /// A Save a Copy As's write through the door, as [`save_copy`]'s worker runs it.
    #[cfg(test)]
    pub(crate) fn write_copy(&self, path: &Path, copy: &Copy) -> std::result::Result<(), String> {
        self.door
            .write_copy(path, copy)
            .map_err(|refused| refused.to_string())
    }

    /// A Move to Recycle Bin of `buffer`'s document at `path` through the door, as [`trash`]'s
    /// worker runs it.
    #[cfg(test)]
    pub(crate) fn trash_document(
        &self,
        buffer: EntityId,
        path: &Path,
    ) -> std::result::Result<(), String> {
        self.door
            .trash(buffer, path)
            .map(drop)
            .map_err(|refused| refused.to_string())
    }

    /// Where in the Trash each file this door moved there went.
    #[cfg(test)]
    pub(crate) fn trashed_at(&self) -> Vec<PathBuf> {
        (self
            .door
            .trashed
            .lock()
            .unwrap_or_else(PoisonError::into_inner))
        .iter()
        .map(|(_, _, moved)| moved.at.clone())
        .collect()
    }

    /// Makes this file system's door the writer of every document save Zed starts (ADR 0018), and
    /// the door of Save a Copy As and Move to Recycle Bin ([`save_prepared_copy`], [`trash`]).
    pub fn install(&self, cx: &mut App) {
        // A file the door does not open as a document (a session or workspace file, one waiting
        // for the 2 GB question) leaves no "could not open" tab: Notepad++ shows nothing there.
        let documents = self.door.documents.clone();
        cx.observe_new(
            move |view: &mut workspace::invalid_item_view::InvalidItemView, window, cx| {
                if !documents.turned_away(&view.abs_path) {
                    return;
                }
                let Some(window) = window else {
                    return;
                };
                let id = cx.entity_id();
                window.defer(cx, move |window, cx| {
                    let Some(Some(multi)) = window.root::<workspace::MultiWorkspace>() else {
                        return;
                    };
                    let workspace = multi.read(cx).workspace().clone();
                    for pane in workspace.read(cx).panes().to_vec() {
                        pane.update(cx, |pane, cx| pane.remove_item(id, false, true, window, cx));
                    }
                });
            },
        )
        .detach();
        cx.set_global(FileDoor(self.door.clone()));
        let door = self.door.clone();
        cx.set_global(BufferWriter(Arc::new(
            move |buffer, worktree, path, save_as, cx| {
                write_buffer(&door, buffer, worktree, path, save_as, cx)
            },
        )));
        let reload_door = self.door.clone();
        cx.set_global(language::ReloadByteLoader(Arc::new(
            move |buffer, path, cx| {
                let claim = reload_door.documents.claim_reload_for(buffer, path);
                let door_lock = reload_door.clone();
                let target = path.to_path_buf();
                cx.background_spawn(async move {
                    Self::read_bytes_with_door(door_lock, target, ReadDoor::Load(claim)).await
                })
            },
        )));
    }

    /// The single door document text comes in through: Zed opens a buffer with `open_sync` and
    /// reloads one after a change on disk with `load_bytes`, so both rebind the path.
    async fn read_bytes(&self, path: &Path, door: ReadDoor) -> Result<Vec<u8>> {
        Self::read_bytes_with_door(self.door.clone(), path.to_path_buf(), door).await
    }

    /// Shared descriptor-bound read path for `Fs::open_sync`, `Fs::load_bytes`, and
    /// `language::buffer::ReloadByteLoader`.
    async fn read_bytes_with_door(
        door_lock: Door,
        target: PathBuf,
        door: ReadDoor,
    ) -> Result<Vec<u8>> {
        smol::unblock(move || {
            door_lock.read(&target, door, |bytes, binding| match door {
                ReadDoor::Open(_) => door_lock.documents.open(&target, &bytes, binding),
                ReadDoor::Load(claim) => {
                    let (decoded, unclaimed) =
                        door_lock.documents.reload(&target, bytes, binding, claim)?;
                    if let Some(binding) = unclaimed {
                        door_lock.raw_bindings().insert(target.clone(), binding);
                    }
                    Ok(decoded)
                }
            })
        })
        .await
    }

    /// The single boundary for Zed's raw mutations. The check and operation share the save
    /// door; user files are never eligible, even when no document claims them. `change` acts
    /// through `safe_save::within`, which reaches each entry from a raw root by descriptors and
    /// acts relative to its folder's descriptor, so what it changes is inside the root whatever
    /// another program swaps in after the check (Codex review of 79041cd, P1); it never hands a
    /// path to `RealFs`.
    async fn raw_change<T>(
        &self,
        paths: Vec<PathBuf>,
        change: impl FnOnce(&[&Path]) -> std::io::Result<T> + Send + 'static,
    ) -> Result<T>
    where
        T: Send + 'static,
    {
        let door = self.door.clone();
        smol::unblock(move || {
            #[cfg(test)]
            if let Some(path) = paths.first() {
                gate::pass(path, gate::Call::Write);
            }
            let _saving = door.lock();
            for path in &paths {
                check_raw_path(path)?;
                if let Some(open) = door.documents.claimant(path, None) {
                    return Err(for_prompt(Refusal::Raw(open)));
                }
            }
            #[cfg(test)]
            gate::pass(
                paths.first().map_or(Path::new(""), PathBuf::as_path),
                gate::Call::Checked,
            );
            Ok(in_roots(change)?)
        })
        .await
    }

    /// A raw mutation Tessera cannot do through a descriptor: refused after the boundary's
    /// checks, never handed to `RealFs` by path.
    async fn raw_refused<T: Send + 'static>(&self, path: &Path, what: &'static str) -> Result<T> {
        let path = path.to_path_buf();
        self.raw_change(vec![path.clone()], move |_| {
            Err(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                format!("{}: Tessera does not {what}", path.display()),
            ))
        })
        .await
    }

    async fn save_bytes(&self, path: &Path, bytes: Vec<u8>) -> Result<()> {
        let door = self.door.clone();
        let target = path.to_path_buf();
        smol::unblock(move || door.write(&target, &bytes, None))
            .await
            .map_err(|refused| self.door.refuse(refused))
    }
}

impl Door {
    /// Bind bytes to the file read and record their ownership before a writer can proceed.
    /// A reload waits for buffer adoption. An open also records the raw-write binding.
    fn read<T>(
        &self,
        path: &Path,
        source: ReadDoor,
        decode: impl FnOnce(Vec<u8>, FileBinding) -> Result<T>,
    ) -> Result<T> {
        #[cfg(test)]
        gate::pass(path, gate::Call::Read);
        let _ownership = self.lock();
        let limit = match source {
            ReadDoor::Open(code_page) => {
                let pre_huge = self.documents.asks_before_opening(path);
                if self.documents.refuses_huge(path, code_page)
                    || self.documents.opens_as_other(path)
                {
                    self.documents.turn_away(path);
                    anyhow::bail!("{}: {NOT_A_DOCUMENT}", path.display());
                }
                if pre_huge || !self.documents.asks_for_huge() {
                    FILE_SIZE_MAX
                } else {
                    HUGE_UNAPPROVED_LIMIT
                }
            }
            ReadDoor::Load(_) => FILE_SIZE_MAX,
        };
        let (bytes, binding) = match read_bound_at_most(path, limit) {
            Ok(read) => read,
            Err(error) => {
                if let ReadDoor::Load(claim) = source {
                    self.documents.read_failed(path, claim);
                }
                return Err(error);
            }
        };
        #[cfg(test)]
        gate::pass(path, gate::Call::Decode);
        if let ReadDoor::Open(_) = source {
            self.raw_bindings()
                .insert(path.to_path_buf(), binding.clone());
        }
        let decoded = decode(bytes, binding)?;
        #[cfg(test)]
        self.documents.1.read();
        Ok(decoded)
    }
}

pub(crate) fn open_loader(code_page: CodePage) -> BufferLoader {
    BufferLoader(Arc::new(move |worktree, path, cx| {
        let door = match file_door(cx) {
            Ok(door) => door,
            Err(error) => return Task::ready(Err(error)),
        };
        load_buffer(&door, code_page, worktree, path, cx)
    }))
}

fn load_buffer(
    door: &Door,
    code_page: CodePage,
    worktree: &Entity<Worktree>,
    path: Arc<RelPath>,
    cx: &mut App,
) -> Task<Result<(LoadedFile, AttachLoadedBuffer)>> {
    let Some(local) = worktree.read(cx).as_local() else {
        return Task::ready(Err(anyhow::anyhow!(
            "a scoped file loader requires a local worktree"
        )));
    };
    let absolute_path = local.absolutize(&path);
    let is_private = local.is_path_private(&path);
    let fs = local.fs().clone();
    let loading = door.documents.loading(&absolute_path);
    let door = door.clone();
    let worktree = worktree.downgrade();
    cx.spawn(async move |cx| {
        // The same memory limit as LocalWorktree::load_file (worktree.rs:1715–1728).
        const FILE_SIZE_MAX: u64 = 6 * 1024 * 1024 * 1024;
        let metadata = fs.metadata(&absolute_path).await?;
        anyhow::ensure!(
            metadata
                .as_ref()
                .is_none_or(|metadata| metadata.len < FILE_SIZE_MAX),
            "File is too large to load"
        );
        let is_writable = metadata.is_some_and(|metadata| metadata.is_writable);
        let target = absolute_path.clone();
        let (text, attach) = smol::unblock(move || {
            let (text, attach) = door.read(
                &target,
                ReadDoor::Open(Some(code_page)),
                |bytes, binding| {
                    Ok(door
                        .documents
                        .open_with_code_page(&target, &bytes, binding, code_page, loading))
                },
            )?;
            Ok::<_, anyhow::Error>((Rope::from(text), attach))
        })
        .await?;
        let file = refreshed_file(worktree, path, absolute_path, is_private, fs, cx).await?;
        let loaded = LoadedFile {
            file,
            text,
            line_ending: LineEnding::Unix,
            encoding: encoding_rs::UTF_8,
            has_bom: true, // Like the ordinary Tessera read, which gives Zed its decoded UTF-8.
            is_writable,
        };
        Ok((loaded, attach))
    })
}

/// Only Tessera's state and system temporary files may be mutated without a document save. By
/// spelling only, for a quick refusal: the operation itself walks from the root by descriptors
/// (`safe_save::within`), which is what keeps it inside.
fn check_raw_path(path: &Path) -> Result<()> {
    let allowed = in_roots(|roots| safe_save::within::is_inside(roots, path));
    anyhow::ensure!(
        allowed,
        "{}: Tessera doesn't let Zed change user files",
        path.display()
    );
    Ok(())
}

/// Zed's save of one document, in place of `Worktree::write_file` (ADR 0018): the buffer's bytes
/// are taken now, in the turn Zed takes the version it marks saved (`buffer_store.rs:402-406`),
/// written through the door, and the file is made as `write_file` makes it.
type WrittenBuffer = (Arc<File>, Box<dyn std::any::Any>);

fn write_buffer(
    door: &Door,
    buffer: &Entity<Buffer>,
    worktree: &Entity<Worktree>,
    path: Arc<RelPath>,
    save_as: bool,
    cx: &mut App,
) -> Task<Result<WrittenBuffer>> {
    let Some(local) = worktree.read(cx).as_local() else {
        return Task::ready(Err(anyhow::anyhow!(
            "remote worktree can't yet write files"
        )));
    };
    let abs_path = local.absolutize(&path);
    let is_private = local.is_path_private(&path);
    let fs = local.fs().clone();
    if let Some(refusal) = door.forbidden(cx) {
        return Task::ready(Err(refusal));
    }
    crate::plugins::before_save(buffer, &abs_path, cx);
    let ticket = match door.documents.begin_save(buffer, save_as, &abs_path, cx) {
        Ok(ticket) => ticket,
        Err(refusal) => return Task::ready(Err(door.refuse(Refused::Document(refusal)))),
    };
    let claim = door.documents.claim_of(&ticket);
    let save_id = ticket.save_id();
    // FILE-BACKUP-1: a Save copies the file it replaces first (`NppIO.cpp:1794-1877`), after K1,
    // revision, claim, and writability validation inside the door's lock.
    let backup = if save_as {
        None
    } else {
        backup_destination(&door.documents, buffer, &abs_path, cx)
    };
    let door_after = door.clone();
    let door = door.clone();
    let buffer_for_commit = buffer.clone();
    // Validation, backup, and write run under the save lock off the main thread; only a failed
    // backup asks the main thread before retrying the write without a backup.
    let first = smol::unblock(move || {
        match door.write_with_backup(ticket.path(), &ticket.bytes, Some(&ticket), backup.as_ref()) {
            WriteOutcome::Saved => Ok(Ok(())),
            WriteOutcome::Refused(refused) => Ok(Err(refused)),
            WriteOutcome::BackupFailed { error, target } => {
                Err(Box::new((error, target, door, ticket)))
            }
        }
    });
    let worktree = worktree.downgrade();
    cx.spawn(async move |cx| {
        let written = match first.await {
            Ok(written) => written,
            Err(failed) => {
                let (error, target, door, ticket) = *failed;
                log::error!("backup of {}: {error}", abs_path.display());
                if !save_without_backup(&target, &error, cx).await {
                    anyhow::bail!(
                        "{} was not saved: its backup could not be written ({error})",
                        abs_path.display()
                    );
                }
                smol::unblock(move || door.write(ticket.path(), &ticket.bytes, Some(&ticket))).await
            }
        };
        written.map_err(|refused| door_after.refuse(refused))?;
        cx.update(|cx| {
            door_after
                .documents
                .commit_landed(&buffer_for_commit, save_id, cx)
        });
        let file = finish_write(worktree, path, abs_path, is_private, fs, cx).await?;
        Ok((file, Box::new(claim) as Box<dyn std::any::Any>))
    })
}

/// Where a Save of `path` copies the file first, if config.xml's `Backup` asks for a copy and
/// the document is not in large-file mode (`NppIO.cpp:1797`).
fn backup_destination(
    documents: &Documents,
    buffer: &Entity<Buffer>,
    path: &Path,
    cx: &App,
) -> Option<(safe_save::BackupDestination, PathBuf)> {
    let config = &cx.try_global::<crate::preferences::Preferences>()?.config;
    let backup = npp_core::backup::Backup::from_config(config);
    if backup.action == npp_core::backup::Action::None || documents.is_large(buffer.entity_id()) {
        return None;
    }
    let at = crate::lifecycle::local_time().ok()?;
    let target = backup.target(path, at, |name| std::env::var(name).ok())?;
    let name = target.file_name()?.to_os_string();
    let destination = if backup.use_dir && !backup.dir.is_empty() {
        safe_save::BackupDestination::Custom {
            dir: target.parent()?.to_path_buf(),
            name,
        }
    } else if backup.action == npp_core::backup::Action::Verbose {
        safe_save::BackupDestination::Subdir {
            subdir: std::ffi::OsString::from("nppBackup"),
            name,
        }
    } else {
        safe_save::BackupDestination::Sibling { name }
    };
    Some((destination, target))
}

/// `FileBackupFailed` (`NppIO.cpp:1862-1875`): whether to save anyway. No window, or no answer,
/// saves nothing.
async fn save_without_backup(target: &Path, detail: &str, cx: &mut gpui::AsyncApp) -> bool {
    let target = target.display().to_string();
    let detail = detail.to_string();
    let answer = cx.update(|cx| {
        let window = crate::active_or_first_window(cx)?;
        window
            .update(cx, |_, window, cx| {
                let (_, text) = crate::localization::message(
                    cx,
                    "FileBackupFailed",
                    "File Backup Failed",
                    "The previous version of the file could not be saved into the backup directory at \"$STR_REPLACE$\".\n\nDo you want to save the current file anyway?",
                    0,
                    Some(&target),
                );
                window.prompt(
                    gpui::PromptLevel::Critical,
                    &text,
                    (!detail.is_empty()).then_some(detail.as_str()),
                    &["Yes", "No"],
                    cx,
                )
            })
            .ok()
    });
    match answer {
        Some(answer) => answer.await.ok() == Some(0),
        None => false,
    }
}

/// `Worktree::write_file`'s tail (`worktree.rs:1885-1917`), once the bytes landed.
async fn finish_write(
    worktree: gpui::WeakEntity<Worktree>,
    path: Arc<RelPath>,
    abs_path: PathBuf,
    is_private: bool,
    fs: Arc<dyn Fs>,
    cx: &mut gpui::AsyncApp,
) -> Result<Arc<File>> {
    #[cfg(test)]
    if gate::fails(&abs_path) {
        anyhow::bail!("the save of {abs_path:?} failed after its write");
    }
    refreshed_file(worktree, path, abs_path, is_private, fs, cx).await
}

async fn refreshed_file(
    worktree: gpui::WeakEntity<Worktree>,
    path: Arc<RelPath>,
    abs_path: PathBuf,
    is_private: bool,
    fs: Arc<dyn Fs>,
    cx: &mut gpui::AsyncApp,
) -> Result<Arc<File>> {
    let refresh = worktree
        .update(cx, |worktree, cx| {
            worktree
                .as_local_mut()
                .map(|local| local.refresh_entry(path.clone(), None, cx))
        })?
        .context("not a local worktree")?;
    let entry = refresh.await?;
    let worktree = worktree.upgrade().context("worktree dropped")?;
    if let Some(entry) = entry {
        return Ok(File::for_entry(entry, worktree));
    }
    let metadata = fs
        .metadata(&abs_path)
        .await
        .with_context(|| format!("Fetching metadata for the excluded file {abs_path:?}"))?
        .with_context(|| format!("Excluded file {abs_path:?} was removed"))?;
    Ok(Arc::new(File {
        worktree,
        path,
        disk_state: DiskState::Present {
            mtime: metadata.mtime,
            size: metadata.len,
        },
        entry_id: None,
        is_local: true,
        is_private,
    }))
}

impl Door {
    /// Records a refused save for the quit ([`RefusedSave`]) and words it for Zed's prompt.
    fn refuse(&self, refused: Refused) -> anyhow::Error {
        let error = for_prompt(refused);
        *self
            .refused
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(error.to_string());
        error
    }

    /// `-fullReadOnlySavingForbidden` (CLI-APP-1): every save and copy is refused
    /// (`FileManager::saveBuffer`, Buffer.cpp:1514-1520) with `FullReadOnlySavingForbidden`'s
    /// words (`NppIO.cpp:714-720`), recorded for the quit as any refusal is.
    fn forbidden(&self, cx: &App) -> Option<anyhow::Error> {
        if !crate::command_line::saving_forbidden(cx) {
            return None;
        }
        let (_, text) = crate::localization::message(
            cx,
            "FullReadOnlySavingForbidden",
            "Save failed",
            "Cannot save file.\nThe Notepad++ full read-only saving forbidden mode prevented the \
             file from being saved.",
            0,
            None,
        );
        let error = for_prompt(text);
        *self
            .refused
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(error.to_string());
        Some(error)
    }
}

/// The last save a `TesseraFs` refused. Zed's quit reports a refused save and a Cancel alike, so
/// the quit reads this to name the refusal (`menus::quit`). It belongs to one file system, and so
/// to one app, never to the process: two apps in one process (the tests) cannot read each other's
/// (ported from 8d4626b on `feat/m5-commands`).
#[derive(Clone, Default)]
pub struct RefusedSave(Arc<Mutex<Option<String>>>);

impl gpui::Global for RefusedSave {}

impl RefusedSave {
    /// Takes the last refused save's message, leaving none.
    pub fn take(&self) -> Option<String> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).take()
    }
}

/// Zed shows a failed save as "Failed to save" over the error's text plus a period, so the writer's
/// message, which names the path, goes alone and without its own final period.
fn for_prompt(error: impl std::fmt::Display) -> anyhow::Error {
    anyhow::anyhow!("{}", error.to_string().trim_end_matches('.'))
}

#[async_trait::async_trait]
impl Fs for TesseraFs {
    async fn save(&self, path: &Path, text: &Rope, line_ending: LineEnding) -> Result<()> {
        let mut bytes = Vec::new();
        for chunk in text::chunks_with_line_ending(text, line_ending) {
            bytes.extend_from_slice(chunk.as_bytes());
        }
        self.save_bytes(path, bytes).await
    }

    async fn write(&self, path: &Path, content: &[u8]) -> Result<()> {
        self.save_bytes(path, content.to_vec()).await
    }

    async fn open_sync(&self, path: &Path) -> Result<Box<dyn ReadSeek + Send + Sync>> {
        Ok(Box::new(Cursor::new(
            self.read_bytes(path, ReadDoor::Open(None)).await?,
        )))
    }

    async fn load_bytes(&self, path: &Path) -> Result<Vec<u8>> {
        let claim = self.door.documents.claim_reload(path);
        self.read_bytes(path, ReadDoor::Load(claim)).await
    }

    async fn create_dir(&self, path: &Path) -> Result<()> {
        let path = path.to_path_buf();
        self.raw_change(vec![path.clone()], move |roots| {
            safe_save::within::create_dir_all(roots, &path)
        })
        .await
    }
    async fn create_symlink(&self, path: &Path, target: PathBuf) -> Result<()> {
        let path = path.to_path_buf();
        self.raw_change(vec![path.clone()], move |roots| {
            safe_save::within::create_symlink(roots, &path, &target)
        })
        .await
    }
    async fn create_file(&self, path: &Path, options: CreateOptions) -> Result<()> {
        if options.overwrite {
            return self.save_bytes(path, Vec::new()).await;
        }
        let path = path.to_path_buf();
        self.raw_change(vec![path.clone()], move |roots| {
            safe_save::within::create_file(roots, &path, options.ignore_if_exists)
        })
        .await
    }
    async fn create_file_with(
        &self,
        path: &Path,
        mut content: Pin<&mut (dyn AsyncRead + Send)>,
    ) -> Result<()> {
        check_raw_path(path)?;
        let mut bytes = Vec::new();
        content.read_to_end(&mut bytes).await?;
        self.save_bytes(path, bytes).await
    }
    /// Refused. An archive unpacks while its reader waits on input, so no check made first holds
    /// for its entries. Only Zed's extension and dev-container downloads call this
    /// (`extension_host/src/wasm_host/wit/since_v0_1_0.rs:574`, `since_v0_8_0.rs:1134`,
    /// `dev_container/src/oci.rs:138`), and Tessera stays off the network.
    async fn extract_tar_file(
        &self,
        path: &Path,
        _content: Archive<Pin<&mut (dyn AsyncRead + Send)>>,
    ) -> Result<()> {
        check_raw_path(path)?;
        anyhow::bail!("Tessera does not unpack archives into {path:?}")
    }
    /// The source is read as any read is; the target is written relative to its walked folder,
    /// never through a link at its name.
    async fn copy_file(&self, source: &Path, target: &Path, options: CopyOptions) -> Result<()> {
        let (source, target) = (source.to_path_buf(), target.to_path_buf());
        self.raw_change(vec![target.clone()], move |roots| {
            let (bytes, _) =
                read_bound_at_most(&source, FILE_SIZE_MAX).map_err(std::io::Error::other)?;
            safe_save::within::copy_into(
                roots,
                &target,
                &bytes,
                options.overwrite,
                options.ignore_if_exists,
            )
        })
        .await
    }
    async fn rename(&self, source: &Path, target: &Path, options: RenameOptions) -> Result<()> {
        let (source, target) = (source.to_path_buf(), target.to_path_buf());
        self.raw_change(vec![source.clone(), target.clone()], move |roots| {
            safe_save::within::rename(
                roots,
                &source,
                &target,
                options.overwrite,
                options.ignore_if_exists,
                options.create_parents,
            )
        })
        .await
    }
    async fn remove_dir(&self, path: &Path, options: RemoveOptions) -> Result<()> {
        let folder = path.to_path_buf();
        self.raw_change(
            vec![folder.clone()],
            move |roots| match safe_save::within::remove_dir(roots, &folder, options.recursive) {
                Err(error)
                    if error.kind() == std::io::ErrorKind::NotFound
                        && options.ignore_if_not_exists =>
                {
                    Ok(())
                }
                other => other,
            },
        )
        .await
    }
    /// Refused: `RealFs::open_lock_file` creates a lock file by path; only Zed's agent-install
    /// lease calls it, which Tessera does not use.
    async fn lock_file(&self, path: &Path, _kind: ::fs::FileLockKind) -> Result<::fs::FileLock> {
        self.raw_refused(path, "lock Zed's files").await
    }
    async fn try_lock_file(
        &self,
        path: &Path,
        _kind: ::fs::FileLockKind,
    ) -> Result<Option<::fs::FileLock>> {
        self.raw_refused(path, "lock Zed's files").await
    }
    /// Refused: the system's Trash call takes a path (`trash` in Zed's `RealFs`), which Tessera
    /// does not hand over after its check. File > Move to Recycle Bin is [`trash`].
    async fn trash(&self, path: &Path, _options: RemoveOptions) -> Result<TrashId> {
        self.raw_refused(path, "move Zed's files to the Trash")
            .await
    }
    async fn remove_file(&self, path: &Path, options: RemoveOptions) -> Result<()> {
        let file = path.to_path_buf();
        self.raw_change(
            vec![file.clone()],
            move |roots| match safe_save::within::remove_file(roots, &file) {
                Err(error)
                    if error.kind() == std::io::ErrorKind::NotFound
                        && options.ignore_if_not_exists =>
                {
                    Ok(())
                }
                other => other,
            },
        )
        .await
    }
    async fn open_handle(&self, path: &Path) -> Result<Arc<dyn FileHandle>> {
        let inner = self.inner.open_handle(path).await?;
        let inner_fs: Arc<dyn Fs> = self.inner.clone();
        let initial = match inner.current_path(&inner_fs) {
            Ok(resolved) => resolved,
            Err(_) => self
                .inner
                .canonicalize(path)
                .await
                .unwrap_or_else(|_| path.to_path_buf()),
        };
        Ok(Arc::new(StageHidingHandle {
            inner,
            last_known: std::sync::Mutex::new(initial),
        }))
    }
    /// Zed's settings, keymap, `.gitignore` and `.editorconfig` reads: the bound reader
    /// `load_bytes` uses, so a FIFO, a device or an oversized file is an error, never a hang. It
    /// reads on Zed's background executor, as `RealFs::load` does (`fs.rs:962-970` at v1.28.1):
    /// Zed awaits it on the UI thread, and the test executor drives that executor's tasks.
    async fn load(&self, path: &Path) -> Result<String> {
        let path = path.to_path_buf();
        let read = self
            .executor
            .spawn(async move { read_bound_at_most(&path, LOAD_SIZE_MAX) });
        let (bytes, _) = read.await?;
        Ok(String::from_utf8(bytes)?)
    }
    async fn atomic_write(&self, path: PathBuf, text: String) -> Result<()> {
        self.save_bytes(&path, text.into_bytes()).await
    }
    async fn canonicalize(&self, path: &Path) -> Result<PathBuf> {
        self.inner.canonicalize(path).await
    }
    async fn is_file(&self, path: &Path) -> bool {
        self.inner.is_file(path).await
    }
    async fn is_dir(&self, path: &Path) -> bool {
        self.inner.is_dir(path).await
    }
    async fn metadata(&self, path: &Path) -> Result<Option<Metadata>> {
        self.inner.metadata(path).await
    }
    async fn is_symlink(&self, path: &Path) -> Result<bool> {
        self.inner.is_symlink(path).await
    }
    async fn read_link(&self, path: &Path) -> Result<PathBuf> {
        self.inner.read_link(path).await
    }
    async fn read_dir(
        &self,
        path: &Path,
    ) -> Result<Pin<Box<dyn Send + Stream<Item = Result<PathBuf>>>>> {
        let entries = self.inner.read_dir(path).await?;
        Ok(Box::pin(entries.filter(|entry| {
            std::future::ready(!entry.as_ref().is_ok_and(|path| in_save_stage(path)))
        })))
    }
    fn start_native_watcher(&self) -> Result<()> {
        self.inner.start_native_watcher()
    }
    fn record_watcher_diagnostics(&self) -> Option<fs::fs_watcher::WatchRecording> {
        self.inner.record_watcher_diagnostics()
    }
    fn path_exists(&self, path: &Path) -> bool {
        self.inner.path_exists(path)
    }
    fn is_path_case_sensitive(&self, path: &Path) -> bool {
        self.inner.is_path_case_sensitive(path)
    }
    fn requires_poll_watcher(&self, path: &Path) -> bool {
        self.inner.requires_poll_watcher(path)
    }
    async fn watch(
        &self,
        path: &Path,
        latency: Duration,
    ) -> (
        Pin<Box<dyn Send + Stream<Item = Vec<PathEvent>>>>,
        Arc<dyn Watcher>,
    ) {
        let (events, watcher) = self.inner.watch(path, latency).await;
        let events = events.filter_map(|mut batch| {
            batch.retain(|event| !in_save_stage(&event.path));
            std::future::ready((!batch.is_empty()).then_some(batch))
        });
        (Box::pin(events), watcher)
    }
    fn open_repo(
        &self,
        abs_dot_git: &Path,
        system_git_binary_path: Option<&Path>,
    ) -> Result<Arc<dyn GitRepository>> {
        self.inner.open_repo(abs_dot_git, system_git_binary_path)
    }
    /// Refused, with `git_clone` and `git_config`: a `git` subprocess takes a path, which Tessera
    /// does not hand over after its check. Only Zed's Git panel calls them.
    async fn git_init(
        &self,
        abs_work_directory: &Path,
        _fallback_branch_name: String,
    ) -> Result<()> {
        self.raw_refused(abs_work_directory, "run git").await
    }
    async fn git_clone(&self, abs_work_directory: &Path, _repo_url: &str) -> Result<()> {
        self.raw_refused(abs_work_directory, "run git").await
    }
    async fn git_config(&self, abs_work_directory: &Path, _args: Vec<String>) -> Result<String> {
        self.raw_refused(abs_work_directory, "run git").await
    }
    async fn git_command(
        &self,
        _git_binary_path: &Path,
        abs_work_directory: &Path,
        _args: Vec<String>,
    ) -> Result<String> {
        self.raw_refused(abs_work_directory, "run git").await
    }
    fn is_fake(&self) -> bool {
        self.inner.is_fake()
    }
    async fn is_case_sensitive(&self) -> bool {
        self.inner.is_case_sensitive().await
    }
    fn subscribe_to_jobs(&self) -> JobEventReceiver {
        self.inner.subscribe_to_jobs()
    }
    fn original_path_for_trash_id(&self, trash_id: TrashId) -> Option<PathBuf> {
        self.door.trashed_from(trash_id)
    }
    /// A file Move to Recycle Bin trashed goes back through the door ([`Door::restore`]). Any
    /// other fails on anything at the path (`RestoreCollision`, Zed's trash-rs 41c6c80
    /// `src/macos/mod.rs:310-318`); put where an open document's file was deleted, the read
    /// binding refuses to save over it.
    async fn restore(&self, trash_id: TrashId) -> std::result::Result<PathBuf, TrashRestoreError> {
        if self.door.trashed_from(trash_id).is_some() {
            let door = self.door.clone();
            return smol::unblock(move || door.restore(trash_id)).await;
        }
        // `Fs::trash` is refused, so no other id is Tessera's; `RealFs` would put it back by path.
        Err(TrashRestoreError::Unknown {
            description: "Tessera did not move it to the Trash".to_owned(),
        })
    }
}

/// Tests hold a door shut on one path, so a read or a save can be caught between Zed starting it
/// and Tessera handling it. The doors run on blocking threads, so waiting there is safe.
#[cfg(test)]
pub(crate) mod gate {
    use std::{
        path::{Path, PathBuf},
        sync::{Arc, Condvar, Mutex, PoisonError},
    };

    #[derive(Default)]
    struct Door {
        open: bool,
        arrived: usize,
    }

    type Shared = Arc<(Mutex<Door>, Condvar)>;

    /// Which door a call comes through. `Decode` is a read that has read its bytes and not yet
    /// handed them to the registry; `Landing`, a write published and not yet recorded.
    #[derive(Clone, Copy, PartialEq, Eq)]
    pub enum Call {
        Read,
        Write,
        Decode,
        Landing,
        /// A Save a Copy As or a Move to Recycle Bin that checked its claims, not yet at the file.
        Checked,
        /// A Save a Copy As holding the door's lock that has not checked its claims.
        Bound,
    }

    /// Each hold's path, the calls it holds, and its door.
    static HELD: Mutex<Vec<(PathBuf, &'static [Call], Shared)>> = Mutex::new(Vec::new());

    /// The door for one path, shut until [`Held::open`] or drop.
    pub struct Held(Shared);

    /// Holds every read and write of `path`.
    pub fn hold(path: &Path) -> Held {
        held(path, &[Call::Read, Call::Write])
    }

    /// Holds only the writes of `path`: another document can still open the file meanwhile.
    pub fn hold_writes(path: &Path) -> Held {
        held(path, &[Call::Write])
    }

    /// Holds only the reads of `path`, before the door's lock: writes still land meanwhile.
    pub fn hold_reads(path: &Path) -> Held {
        held(path, &[Call::Read])
    }

    /// Holds reads of `path` after their bytes are read and before the registry decodes them.
    pub fn hold_decodes(path: &Path) -> Held {
        held(path, &[Call::Decode])
    }

    /// Holds writes of `path` after they are published and before the registry records them.
    pub fn hold_landings(path: &Path) -> Held {
        held(path, &[Call::Landing])
    }

    /// Holds Save a Copy As and Move to Recycle Bin after their claim checks.
    pub fn hold_checked(path: &Path) -> Held {
        held(path, &[Call::Checked])
    }

    /// Holds Save a Copy As under the door's lock, before its claim check.
    pub fn hold_bound(path: &Path) -> Held {
        held(path, &[Call::Bound])
    }

    fn held(path: &Path, calls: &'static [Call]) -> Held {
        let shared: Shared = Arc::default();
        HELD.lock().unwrap_or_else(PoisonError::into_inner).push((
            path.to_path_buf(),
            calls,
            shared.clone(),
        ));
        Held(shared)
    }

    impl Held {
        /// How many calls have reached the door. Zed starts them on the test's executor, so a
        /// test polls this while running it.
        pub fn reached(&self) -> usize {
            self.0
                .0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .arrived
        }

        pub fn open(self) {}
    }

    impl Drop for Held {
        fn drop(&mut self) {
            HELD.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .retain(|(_, _, shared)| !Arc::ptr_eq(shared, &self.0));
            let (door, signal) = &*self.0;
            door.lock().unwrap_or_else(PoisonError::into_inner).open = true;
            signal.notify_all();
        }
    }

    /// Paths whose next saves fail once their bytes landed, in the rest of Zed's save.
    static FAILING: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

    /// Saves of `path` fail after their write lands, until the result is dropped.
    pub fn fail_after_landing(path: &Path) -> Failing {
        FAILING
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(path.to_path_buf());
        Failing(path.to_path_buf())
    }

    pub struct Failing(PathBuf);

    impl Drop for Failing {
        fn drop(&mut self) {
            FAILING
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .retain(|path| *path != self.0);
        }
    }

    pub(crate) fn fails(path: &Path) -> bool {
        FAILING
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .any(|failing| failing == path)
    }

    std::thread_local! {
        /// What runs on this thread between a document write's decision and its landing.
        static BETWEEN: std::cell::RefCell<Option<Box<dyn FnMut()>>> =
            std::cell::RefCell::new(None);
    }

    /// Runs `between` on this thread after the next document writes are decided and before they
    /// land, until the result is dropped.
    pub fn between_writes(between: impl FnMut() + 'static) -> Between {
        BETWEEN.with(|slot| *slot.borrow_mut() = Some(Box::new(between)));
        Between
    }

    pub struct Between;

    impl Drop for Between {
        fn drop(&mut self) {
            BETWEEN.with(|slot| slot.borrow_mut().take());
        }
    }

    pub(crate) fn between() {
        let taken = BETWEEN.with(|slot| slot.borrow_mut().take());
        if let Some(mut between) = taken {
            between();
            BETWEEN.with(|slot| {
                slot.borrow_mut().get_or_insert(between);
            });
        }
    }

    pub(crate) fn pass(path: &Path, call: Call) {
        let shared = HELD
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            // The newest hold on a path takes the calls that arrive from now on; calls already
            // at an older door stay there until it opens.
            .rfind(|(held, calls, _)| held == path && calls.contains(&call))
            .map(|(_, _, shared)| shared.clone());
        let Some(shared) = shared else {
            return;
        };
        let (door, signal) = &*shared;
        let mut door = door.lock().unwrap_or_else(PoisonError::into_inner);
        door.arrived += 1;
        signal.notify_all();
        while !door.open {
            door = signal.wait(door).unwrap_or_else(PoisonError::into_inner);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;

    use super::*;

    fn folder() -> tempfile::TempDir {
        tempfile::tempdir().expect("temporary folder")
    }

    fn on_disk(path: &Path) -> Vec<u8> {
        std::fs::read(path).expect("read back")
    }

    /// A refusal is read back from the file system that made it, never from another one in the
    /// same process: two apps in one process (the tests) cannot read each other's. Run 1 of the
    /// final M2 proof showed `quit_asks_about_a_read_only_edit` naming the `foo.txt` another
    /// test's raw write was refused on (the class 8d4626b fixed on `feat/m5-commands`).
    #[gpui::test]
    async fn a_refusal_stays_with_its_file_system(cx: &mut gpui::TestAppContext) {
        crate::tests::isolate_zed_folders();
        cx.executor().allow_parking();
        let dir = folder();
        let path = dir.path().join("a.txt");
        std::fs::write(&path, b"old").expect("seed");
        let one = TesseraFs::new(RealFs::new(None, cx.executor()), cx.executor());
        let other = TesseraFs::new(RealFs::new(None, cx.executor()), cx.executor());
        one.read_bytes(&path, ReadDoor::Open(None))
            .await
            .expect("read");
        replace(&path, b"theirs");
        assert!(one.save_bytes(&path, b"mine".to_vec()).await.is_err());
        assert_eq!(other.refused_save().take(), None, "another app's refusal");
        let message = one.refused_save().take().expect("the refusal");
        assert!(message.contains("a.txt"), "{message}");
        assert_eq!(one.refused_save().take(), None);
    }

    /// Another program's atomic save: a new file renamed over the path.
    fn replace(path: &Path, bytes: &[u8]) {
        let incoming = path.with_extension("incoming");
        std::fs::write(&incoming, bytes).expect("write the replacement");
        std::fs::rename(&incoming, path).expect("rename it over the path");
    }

    #[test]
    fn a_save_writes_the_file_it_read() {
        let dir = folder();
        let path = dir.path().join("a.txt");
        std::fs::write(&path, b"old").expect("seed");
        let (bytes, binding) = read_bound(&path).expect("read");
        assert_eq!(bytes, b"old");
        write_bound(&path, b"new", Some(binding)).expect("save");
        assert_eq!(on_disk(&path), b"new");
    }

    /// K1, and Zed's reload: a file replaced on disk is not written over, until Zed reads the new
    /// file into the buffer (`load_bytes`); the buffer then holds that file's text and saves to it.
    #[test]
    fn a_file_replaced_on_disk_saves_only_after_it_is_read_again() {
        let dir = folder();
        let path = dir.path().join("a.txt");
        std::fs::write(&path, b"old").expect("seed");
        let (_, binding) = read_bound(&path).expect("read");
        replace(&path, b"theirs");
        assert!(matches!(
            write_bound(&path, b"mine", Some(binding)),
            Err(SaveError::FileChangedOnDisk { .. })
        ));
        assert_eq!(on_disk(&path), b"theirs");
        let (bytes, binding) = read_bound(&path).expect("reload");
        assert_eq!(bytes, b"theirs");
        write_bound(&path, b"mine", Some(binding)).expect("save after the reload");
        assert_eq!(on_disk(&path), b"mine");
    }

    /// VIEW-EXT-1 with K9: Zed keeps a deleted file in its tab, and saving it recreates it with
    /// the owner's bits of its last mode.
    #[test]
    fn a_file_deleted_while_open_comes_back_owner_only() {
        let dir = folder();
        let path = dir.path().join("a.txt");
        std::fs::write(&path, b"old").expect("seed");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).expect("chmod");
        let (_, binding) = read_bound(&path).expect("read");
        std::fs::remove_file(&path).expect("delete");
        write_bound(&path, b"kept", Some(binding)).expect("save recreates");
        assert_eq!(on_disk(&path), b"kept");
        let mode = std::fs::metadata(&path).expect("stat").permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn a_file_put_in_place_of_a_deleted_one_is_not_written() {
        let dir = folder();
        let path = dir.path().join("a.txt");
        std::fs::write(&path, b"old").expect("seed");
        let (_, binding) = read_bound(&path).expect("read");
        std::fs::remove_file(&path).expect("delete");
        std::fs::write(&path, b"newcomer").expect("someone else creates the name");
        assert!(matches!(
            write_bound(&path, b"mine", Some(binding)),
            Err(SaveError::FileChangedOnDisk { .. })
        ));
        assert_eq!(on_disk(&path), b"newcomer");
    }

    /// Save As and new files: a path Tessera never read is bound to what is there at the save.
    #[test]
    fn a_path_never_read_is_bound_to_what_is_there() {
        let dir = folder();
        let fresh = dir.path().join("new.txt");
        let existing = dir.path().join("existing.txt");
        std::fs::write(&existing, b"theirs").expect("seed");
        write_bound(&fresh, b"one", None).expect("save a new file");
        write_bound(&existing, b"two", None).expect("save over a confirmed destination");
        assert_eq!(on_disk(&fresh), b"one");
        assert_eq!(on_disk(&existing), b"two");
    }

    /// Zed tells a missing file by its `io::Error` kind (opening a path that does not exist yet).
    #[test]
    fn a_missing_file_reads_as_not_found() {
        let dir = folder();
        let error = read_bound(&dir.path().join("missing.txt")).expect_err("nothing to read");
        let io = error
            .downcast_ref::<std::io::Error>()
            .expect("an io::Error");
        assert_eq!(io.kind(), std::io::ErrorKind::NotFound);
    }

    /// Zed's prompt reads "Failed to save" and then this text and a period.
    #[test]
    fn a_refused_save_names_the_path_once_and_ends_without_a_period() {
        let path = PathBuf::from("/tmp/a.txt");
        let text = for_prompt(SaveError::FileChangedOnDisk { path: path.clone() }).to_string();
        assert_eq!(text.matches("/tmp/a.txt").count(), 1, "{text}");
        assert!(!text.ends_with('.'), "{text}");
        assert!(text.ends_with("It was not saved"), "{text}");
    }

    /// A path that exists but cannot be bound is refused, never read unbound.
    #[test]
    fn a_folder_is_refused_not_read_unbound() {
        let dir = folder();
        let error = read_bound(dir.path()).expect_err("not a file");
        assert!(matches!(
            error.downcast_ref::<SaveError>(),
            Some(SaveError::NotReadable { .. })
        ));
    }

    /// Audit 0.6.0 ticket 04: `Fs::load` refuses a FIFO within a second instead of waiting for
    /// a writer.
    #[gpui::test]
    async fn load_rejects_fifo_without_hanging(cx: &mut gpui::TestAppContext) {
        use std::os::unix::ffi::OsStrExt as _;
        crate::tests::isolate_zed_folders();
        cx.executor().allow_parking();
        let dir = folder();
        let fifo = dir.path().canonicalize().expect("canonical").join("pipe");
        let c_fifo = std::ffi::CString::new(fifo.as_os_str().as_bytes()).expect("C path");
        // SAFETY: `c_fifo` is a NUL-terminated path.
        assert_eq!(unsafe { libc::mkfifo(c_fifo.as_ptr(), 0o600) }, 0);
        // A writer that comes and goes ends a blocked read, so a read that waits fails the test
        // instead of hanging it.
        let release = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(1500));
            let flags = libc::O_WRONLY | libc::O_NONBLOCK | libc::O_CLOEXEC;
            // SAFETY: `c_fifo` is a NUL-terminated path; the descriptor is closed at once.
            unsafe {
                let fd = libc::open(c_fifo.as_ptr(), flags);
                if fd >= 0 {
                    libc::close(fd);
                }
            }
        });
        let fs = TesseraFs::new(RealFs::new(None, cx.executor()), cx.executor());
        let started = std::time::Instant::now();
        let loaded = fs.load(&fifo).await;
        let elapsed = started.elapsed();
        release.join().expect("release");
        assert!(elapsed < Duration::from_secs(1), "took {elapsed:?}");
        assert!(loaded.is_err(), "a FIFO must be refused: {loaded:?}");
    }

    /// Codex review of 6b950fec (P2): Zed awaits `Fs::load` on the UI thread, so the read runs
    /// on the background executor, as `RealFs::load` does, never inside the caller's poll.
    #[gpui::test]
    async fn load_reads_on_the_background_executor(cx: &mut gpui::TestAppContext) {
        crate::tests::isolate_zed_folders();
        let fs = TesseraFs::new(RealFs::new(None, cx.executor()), cx.executor());
        let dir = folder();
        let path = dir
            .path()
            .canonicalize()
            .expect("canonical")
            .join("settings.json");
        std::fs::write(&path, "{}").expect("write");
        let mut load = fs.load(&path);
        assert!(
            futures::FutureExt::now_or_never(&mut load).is_none(),
            "the read ran in the caller's poll"
        );
        assert_eq!(load.await.expect("read"), "{}");
    }

    /// Audit 0.6.0 ticket 04: `Fs::load` refuses an oversized file and a device within a second,
    /// and still reads a regular file, through a link too, as Zed's own read did.
    #[gpui::test]
    async fn load_rejects_oversized_file_and_device(cx: &mut gpui::TestAppContext) {
        crate::tests::isolate_zed_folders();
        cx.executor().allow_parking();
        let fs = TesseraFs::new(RealFs::new(None, cx.executor()), cx.executor());
        let dir = folder();
        let root = dir.path().canonicalize().expect("canonical");

        let regular = root.join("settings.json");
        std::fs::write(&regular, "{}").expect("write");
        assert_eq!(fs.load(&regular).await.expect("a regular file"), "{}");
        let link = root.join(".editorconfig");
        std::os::unix::fs::symlink(&regular, &link).expect("symlink");
        assert_eq!(fs.load(&link).await.expect("a link to one"), "{}");

        // Sparse, so writing it costs nothing; its bytes are NULs, valid UTF-8.
        let oversized = root.join("oversized.json");
        std::fs::File::create(&oversized)
            .and_then(|file| file.set_len(LOAD_SIZE_MAX + 1))
            .expect("oversized file");
        for path in [oversized.as_path(), Path::new("/dev/null")] {
            let started = std::time::Instant::now();
            let loaded = fs.load(path).await;
            let elapsed = started.elapsed();
            assert!(
                elapsed < Duration::from_secs(1),
                "{path:?} took {elapsed:?}"
            );
            assert!(
                loaded.is_err(),
                "{path:?} must be refused, read {:?} bytes",
                loaded.as_ref().map(String::len)
            );
        }
    }
}

/// Zed's `Buffer::reload` against text typed while it runs (ADR 0016, vendor/zed/language.patch).
/// The reload starts, the typing lands before its task reads the file, then the executor runs it.
#[cfg(test)]
mod reload_tests {
    use ::fs::FakeFs;
    use gpui::{Entity, TestAppContext};
    use language::Buffer;

    const PATH: &str = "/f/a.txt";

    /// A buffer open on "disk one\n", whose file now holds "disk two\n". Events are paused so
    /// Zed's watcher does not start a reload of its own.
    async fn buffer_behind_its_file(cx: &mut TestAppContext) -> Entity<Buffer> {
        crate::tests::isolate_zed_folders();
        cx.update(|cx| {
            let store = settings::SettingsStore::test(cx);
            cx.set_global(store);
        });
        let fs = FakeFs::new(cx.executor());
        fs.insert_tree("/f", serde_json::json!({ "a.txt": "disk one\n" }))
            .await;
        let project = project::Project::test(fs.clone(), [PATH.as_ref()], cx).await;
        let buffer = project
            .update(cx, |project, cx| project.open_local_buffer(PATH, cx))
            .await
            .expect("open");
        cx.run_until_parked();
        fs.pause_events();
        fs.insert_file(PATH, b"disk two\n".to_vec()).await;
        buffer
    }

    fn type_at_end(buffer: &mut Buffer, text: &str, cx: &mut gpui::Context<Buffer>) {
        let end = buffer.len();
        buffer.edit([(end..end, text)], None, cx);
    }

    fn assert_dirty(buffer: &Entity<Buffer>, cx: &mut TestAppContext) {
        buffer.read_with(cx, |buffer, _| {
            assert!(buffer.has_unsaved_edits(), "has unsaved edits");
            assert!(buffer.is_dirty(), "is dirty");
        });
    }

    #[gpui::test]
    async fn typing_during_reload_survives_and_stays_dirty(cx: &mut TestAppContext) {
        let buffer = buffer_behind_its_file(cx).await;
        let _reload = buffer.update(cx, |buffer, cx| {
            let reload = buffer.reload(cx);
            type_at_end(buffer, "typed", cx);
            reload
        });
        cx.run_until_parked();
        buffer.read_with(cx, |buffer, _| {
            assert_eq!(buffer.text(), "disk one\ntyped");
            assert!(buffer.has_conflict(), "the file changed under the typing");
        });
        assert_dirty(&buffer, cx);
    }

    /// Control: an explicit reload with nothing typed during it replaces unsaved text.
    #[gpui::test]
    async fn reload_of_dirty_buffer_still_discards(cx: &mut TestAppContext) {
        let buffer = buffer_behind_its_file(cx).await;
        buffer.update(cx, |buffer, cx| type_at_end(buffer, "unsaved", cx));
        let _reload = buffer.update(cx, |buffer, cx| buffer.reload(cx));
        cx.run_until_parked();
        buffer.read_with(cx, |buffer, _| {
            assert_eq!(buffer.text(), "disk two\n");
            assert!(!buffer.is_dirty(), "the reload marked it clean");
            assert!(!buffer.has_conflict());
        });
    }

    #[gpui::test]
    async fn dirty_then_typed_during_reload_stays_dirty(cx: &mut TestAppContext) {
        let buffer = buffer_behind_its_file(cx).await;
        buffer.update(cx, |buffer, cx| type_at_end(buffer, "unsaved", cx));
        let _reload = buffer.update(cx, |buffer, cx| {
            let reload = buffer.reload(cx);
            type_at_end(buffer, " typed", cx);
            reload
        });
        cx.run_until_parked();
        buffer.read_with(cx, |buffer, _| {
            assert_eq!(buffer.text(), "disk one\nunsaved typed");
        });
        assert_dirty(&buffer, cx);
    }
}

/// FILE-BACKUP-1 in the app: a Save of a window's file on this Mac's disk.
#[cfg(test)]
mod backup_tests {
    use std::time::Duration;

    use gpui::{Entity, TestAppContext, WindowHandle};
    use workspace::MultiWorkspace;

    use editor::Editor;

    fn prefer(attr: &str, raw: &str, cx: &mut TestAppContext) {
        cx.update(|cx| {
            cx.global_mut::<crate::preferences::Preferences>()
                .change("Backup", Some(attr), raw)
        });
    }

    fn until(cx: &mut TestAppContext, mut done: impl FnMut(&mut TestAppContext) -> bool) {
        for _ in 0..400 {
            cx.run_until_parked();
            if done(cx) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("condition never held");
    }

    fn type_and_save(
        window: WindowHandle<MultiWorkspace>,
        editor: &Entity<Editor>,
        text: &str,
        cx: &mut TestAppContext,
    ) {
        window
            .update(cx, |_, window, cx| {
                editor.update(cx, |editor, cx| {
                    editor.move_to_beginning(&editor::actions::MoveToBeginning, window, cx);
                    editor.insert(text, window, cx)
                })
            })
            .expect("window");
        cx.dispatch_action(window.into(), workspace::Save { save_intent: None });
        cx.run_until_parked();
    }

    /// NppIO.cpp:1800-1857: simple, verbose and custom-folder copies of the file a Save
    /// replaces; Save As makes none.
    #[gpui::test]
    async fn a_save_backs_up_the_file_it_replaces(cx: &mut TestAppContext) {
        let (window, _workspace, editor, folder) = crate::find::tests::open(b"one\n", cx).await;
        let root = folder.path().canonicalize().expect("canonical");
        let file = root.join("a.txt");
        let read = |path: &std::path::Path| std::fs::read(path).ok();
        type_and_save(window, &editor, "x", cx);
        until(cx, |_| read(&file).as_deref() == Some(b"xone\n"));
        assert!(!root.join("a.txt.bak").exists(), "action 0 copies nothing");

        prefer("action", "1", cx);
        type_and_save(window, &editor, "y", cx);
        until(cx, |_| read(&file).as_deref() == Some(b"yxone\n"));
        assert_eq!(
            read(&root.join("a.txt.bak")).as_deref(),
            Some(&b"xone\n"[..])
        );

        prefer("action", "2", cx);
        type_and_save(window, &editor, "z", cx);
        until(cx, |_| read(&file).as_deref() == Some(b"zyxone\n"));
        let verbose: Vec<_> = std::fs::read_dir(root.join("nppBackup"))
            .expect("nppBackup")
            .map(|entry| entry.expect("entry").path())
            .collect();
        assert_eq!(verbose.len(), 1, "{verbose:?}");
        let name = verbose[0]
            .file_name()
            .expect("name")
            .to_string_lossy()
            .into_owned();
        assert!(
            name.starts_with("a.txt.") && name.ends_with(".bak"),
            "{name}"
        );
        assert_eq!(read(&verbose[0]).as_deref(), Some(&b"yxone\n"[..]));

        let custom = root.join("custom");
        prefer("useCustumDir", "yes", cx);
        prefer("dir", &custom.to_string_lossy(), cx);
        prefer("action", "1", cx);
        type_and_save(window, &editor, "w", cx);
        until(cx, |_| read(&file).as_deref() == Some(b"wzyxone\n"));
        assert_eq!(
            read(&custom.join("a.txt.bak")).as_deref(),
            Some(&b"zyxone\n"[..])
        );
        // Large-file mode makes no copy (`NppIO.cpp:1797`).
        let documents = cx
            .update(|cx| crate::documents::global(cx))
            .expect("documents");
        let id = editor.read_with(cx, |editor, cx| {
            editor
                .buffer()
                .read(cx)
                .as_singleton()
                .expect("one")
                .entity_id()
        });
        documents.make_large(id);
        type_and_save(window, &editor, "v", cx);
        until(cx, |_| read(&file).as_deref() == Some(b"vwzyxone\n"));
        assert_eq!(
            read(&custom.join("a.txt.bak")).as_deref(),
            Some(&b"zyxone\n"[..])
        );
    }

    /// A backup carries the permissions of the file it copies, never the umask's or an old
    /// backup's: a `0600` file's copy is `0600` under umask 022, new or over a `0644` one, and a
    /// `0640` file's copy is `0640` (review 5, P1).
    #[gpui::test]
    async fn a_backup_carries_the_source_permissions(cx: &mut TestAppContext) {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = |path: &std::path::Path| {
            std::fs::metadata(path).expect("stat").permissions().mode() & 0o777
        };
        let chmod = |path: &std::path::Path, mode: u32| {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).expect("chmod")
        };
        // SAFETY: `umask` takes no pointer; 022 is the usual default every other test assumes.
        unsafe { libc::umask(0o022) };
        let (window, _workspace, editor, folder) = crate::find::tests::open(b"one\n", cx).await;
        let root = folder.path().canonicalize().expect("canonical");
        let file = root.join("a.txt");
        let backup = root.join("a.txt.bak");
        let read = |path: &std::path::Path| std::fs::read(path).ok();
        chmod(&file, 0o600);
        prefer("action", "1", cx);
        type_and_save(window, &editor, "x", cx);
        until(cx, |_| read(&file).as_deref() == Some(b"xone\n"));
        assert_eq!(read(&backup).as_deref(), Some(&b"one\n"[..]));
        assert_eq!(mode(&backup), 0o600, "a new backup of a 0600 file");

        chmod(&backup, 0o644);
        type_and_save(window, &editor, "y", cx);
        until(cx, |_| read(&file).as_deref() == Some(b"yxone\n"));
        assert_eq!(read(&backup).as_deref(), Some(&b"xone\n"[..]));
        assert_eq!(mode(&backup), 0o600, "a backup over a 0644 one");

        chmod(&file, 0o640);
        type_and_save(window, &editor, "z", cx);
        until(cx, |_| read(&file).as_deref() == Some(b"zyxone\n"));
        assert_eq!(mode(&backup), 0o640, "a backup of a 0640 file");
    }

    /// NppIO.cpp:1862-1875: a copy that cannot be made asks; No saves nothing, Yes saves.
    #[gpui::test]
    async fn a_failed_backup_asks_before_saving(cx: &mut TestAppContext) {
        let (window, _workspace, editor, folder) = crate::find::tests::open(b"one\n", cx).await;
        let root = folder.path().canonicalize().expect("canonical");
        let file = root.join("a.txt");
        // A folder under a file cannot be made.
        prefer("useCustumDir", "yes", cx);
        prefer("dir", &file.join("sub").to_string_lossy(), cx);
        prefer("action", "1", cx);
        type_and_save(window, &editor, "x", cx);
        until(cx, |cx| cx.has_pending_prompt());
        let (message, _) = cx.pending_prompt().expect("asked");
        assert!(
            message.contains("could not be saved into the backup"),
            "{message}"
        );
        cx.simulate_prompt_answer("No");
        // Zed then says the save failed.
        until(cx, |cx| cx.has_pending_prompt());
        cx.simulate_prompt_answer("OK");
        cx.run_until_parked();
        assert_eq!(std::fs::read(&file).expect("read"), b"one\n");
        cx.dispatch_action(window.into(), workspace::Save { save_intent: None });
        until(cx, |cx| cx.has_pending_prompt());
        cx.simulate_prompt_answer("Yes");
        until(cx, |_| {
            std::fs::read(&file).is_ok_and(|bytes| bytes == b"xone\n")
        });
    }

    #[gpui::test]
    async fn backup_refuses_symlink_at_bak_and_npp_backup_dir(cx: &mut TestAppContext) {
        let (window, _workspace, editor, folder) = crate::find::tests::open(b"one\n", cx).await;
        let root = folder.path().canonicalize().expect("canonical");
        let file = root.join("a.txt");
        let outside_dir = tempfile::tempdir().expect("outside dir");
        let outside_root = outside_dir.path().canonicalize().expect("canonical");
        let secret = outside_root.join("secret.txt");
        std::fs::write(&secret, b"SECRET").expect("secret");

        // T1: Simple backup with a.txt.bak -> outside secret file MUST be refused.
        let bak_link = root.join("a.txt.bak");
        std::os::unix::fs::symlink(&secret, &bak_link).expect("bak symlink");
        prefer("action", "1", cx);
        type_and_save(window, &editor, "x", cx);
        until(cx, |cx| cx.has_pending_prompt());
        let (message, _) = cx.pending_prompt().expect("backup failed prompt");
        assert!(
            message.contains("could not be saved into the backup"),
            "{message}"
        );
        cx.simulate_prompt_answer("No");
        until(cx, |cx| cx.has_pending_prompt());
        cx.simulate_prompt_answer("OK");
        cx.run_until_parked();
        assert_eq!(
            std::fs::read(&secret).expect("secret"),
            b"SECRET",
            "symlink target must never be overwritten"
        );
        assert_eq!(std::fs::read(&file).expect("file"), b"one\n");

        // T1: Verbose backup with nppBackup -> outside_root MUST be refused.
        let npp_backup_link = root.join("nppBackup");
        std::os::unix::fs::symlink(&outside_root, &npp_backup_link).expect("nppBackup symlink");
        prefer("action", "2", cx);
        cx.dispatch_action(window.into(), workspace::Save { save_intent: None });
        until(cx, |cx| cx.has_pending_prompt());
        let (message, _) = cx
            .pending_prompt()
            .expect("backup failed prompt for nppBackup");
        assert!(
            message.contains("could not be saved into the backup"),
            "{message}"
        );
        cx.simulate_prompt_answer("No");
        until(cx, |cx| cx.has_pending_prompt());
        cx.simulate_prompt_answer("OK");
        cx.run_until_parked();
        let outside_entries: Vec<_> = std::fs::read_dir(&outside_root)
            .expect("list")
            .map(|e| e.expect("entry").file_name())
            .collect();
        assert_eq!(
            outside_entries,
            ["secret.txt"],
            "nppBackup symlink must not receive backup files"
        );
    }

    #[gpui::test]
    async fn failed_save_does_not_clobber_existing_backup(cx: &mut TestAppContext) {
        let (window, _workspace, editor, folder) = crate::find::tests::open(b"one\n", cx).await;
        let root = folder.path().canonicalize().expect("canonical");
        let file = root.join("a.txt");
        let backup = root.join("a.txt.bak");
        prefer("action", "1", cx);

        // First save succeeds and creates a.txt.bak with "one\n".
        type_and_save(window, &editor, "x", cx);
        until(cx, |_| {
            std::fs::read(&file).as_deref().ok() == Some(&b"xone\n"[..])
        });
        assert_eq!(std::fs::read(&backup).expect("bak"), b"one\n");

        // Replace a.txt externally so K1 rejects the next save.
        let incoming = root.join("incoming.txt");
        std::fs::write(&incoming, b"external\n").expect("incoming");
        std::fs::rename(&incoming, &file).expect("replace");

        // Attempt another save: K1 refuses it, and a.txt.bak MUST NOT be clobbered with "external\n".
        type_and_save(window, &editor, "y", cx);
        until(cx, |cx| cx.has_pending_prompt());
        cx.simulate_prompt_answer("OK");
        cx.run_until_parked();
        assert_eq!(
            std::fs::read(&backup).expect("bak preserved"),
            b"one\n",
            "a refused save must never overwrite the previous backup"
        );
    }

    #[gpui::test]
    async fn open_handle_hides_save_stage_path_and_keeps_real_renames(cx: &mut TestAppContext) {
        use std::sync::Arc;

        use super::{Fs, TesseraFs};

        let dir = tempfile::tempdir().expect("dir");
        let root = dir.path().canonicalize().expect("canonical");
        let file = root.join("doc.txt");
        std::fs::write(&file, b"hello\n").expect("seed");

        let real = ::fs::RealFs::new(None, cx.background_executor.clone());
        let fs: Arc<dyn Fs> = Arc::new(TesseraFs::new(real, cx.background_executor.clone()));
        let handle = fs.open_handle(&file).await.expect("open handle");
        assert_eq!(handle.current_path(&fs).expect("initial"), file);

        // Simulating `safe_save`'s atomic swap: the old inode moves to
        // `<parent>/.tessera-<v4-uuid>/doc` while the newly published file sits at `doc.txt`.
        let stage_dir = root.join(format!(".tessera-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&stage_dir).expect("stage dir");
        let staged = stage_dir.join("doc");
        std::fs::rename(&file, &staged).expect("rename into stage");
        std::fs::write(&file, b"published\n").expect("published replacement");
        assert_eq!(
            handle.current_path(&fs).expect("staged path hidden"),
            file,
            "transient safe_save swap path must stay hidden from worktree rename tracking"
        );
        std::fs::remove_file(&file).expect("remove replacement");
        assert_eq!(
            handle
                .current_path(&fs)
                .expect("staged path still hidden after replacement removed"),
            file,
            "active save staging path must stay hidden even if the published file moves before staging cleanup"
        );

        // Real renames—even to `.tessera-<v4-uuid>` or `.tessera-drafts`—are still reported.
        let uuid_named = root.join(format!(".tessera-{}", uuid::Uuid::new_v4()));
        std::fs::rename(&staged, &uuid_named).expect("rename to uuid name");
        assert_eq!(
            handle.current_path(&fs).expect("uuid rename reported"),
            uuid_named
        );

        let draft_named = root.join(".tessera-drafts");
        std::fs::rename(&uuid_named, &draft_named).expect("rename to .tessera-drafts");
        assert_eq!(
            handle.current_path(&fs).expect("draft rename reported"),
            draft_named
        );

        let renamed = root.join("renamed.txt");
        std::fs::rename(&draft_named, &renamed).expect("real rename");
        assert_eq!(handle.current_path(&fs).expect("real rename"), renamed);
    }
}
