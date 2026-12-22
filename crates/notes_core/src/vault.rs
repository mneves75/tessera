use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::import::fold_case;
use crate::wikilinks::WikiLink;

/// The longest file or folder name the vault accepts, in UTF-8 bytes.
pub const MAX_NAME_BYTES: usize = 255;
/// The largest note the vault reads, in bytes.
pub const NOTE_READ_LIMIT: u64 = 16 * 1024 * 1024;

const NOTE_EXTENSIONS: [&str; 3] = ["md", "markdown", "txt"];
/// Images (`i/`) and attachments (`files/`) sit beside the notes that use them, at any depth.
const ASSET_FOLDERS: [&str; 2] = ["i", "files"];
/// [`fold_case`] of the vault's Trash.
const TRASH: &str = "trash";

/// One note, as the vault scan found it. `path` and `folder` are relative to the vault root and
/// use `/`; `folder` is empty at the root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub path: String,
    pub title: String,
    pub folder: String,
    pub modified: SystemTime,
    pub created: Option<SystemTime>,
    pub size: u64,
}

/// A file that looked like a note and was left out of the scan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Skipped {
    pub path: String,
    pub reason: SkipReason,
}

#[derive(thiserror::Error, Clone, Debug, PartialEq, Eq)]
pub enum SkipReason {
    #[error("o nome passa de 255 bytes")]
    NameTooLong,
    #[error("o nome não é UTF-8")]
    NotUtf8Name,
    #[error("a nota passa de 16 MiB")]
    TooLarge,
    #[error("o conteúdo não é UTF-8")]
    NotUtf8,
    #[error("{0}")]
    Unreadable(String),
}

#[derive(thiserror::Error, Clone, Debug, PartialEq, Eq)]
pub enum VaultError {
    #[error("“{0}” não é um caminho dentro do cofre.")]
    NotInVault(String),
    #[error("“{path}”: {reason}.")]
    Refused { path: String, reason: SkipReason },
}

/// A folder opened as a vault.
#[derive(Clone, Debug)]
pub struct Vault {
    root: PathBuf,
}

/// Accepts a single file or folder name for a note: not empty, no `/`, and at most
/// [`MAX_NAME_BYTES`] bytes.
pub fn check_name(name: &str) -> Result<(), VaultError> {
    if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\0']) {
        return Err(VaultError::NotInVault(name.to_owned()));
    }
    if name.len() > MAX_NAME_BYTES {
        return Err(VaultError::Refused {
            path: name.to_owned(),
            reason: SkipReason::NameTooLong,
        });
    }
    Ok(())
}

/// Whether a top-level folder of a vault is its Trash. Case is ignored, as `run_workspace` and the
/// Mac's default volumes do: `TRASH/` there is the same folder.
pub fn is_trash_folder(name: &str) -> bool {
    fold_case(name) == TRASH
}

/// Whether a folder named `name` would hold images or attachments, not notes, on a volume that
/// ignores case.
pub fn is_asset_folder(name: &str) -> bool {
    ASSET_FOLDERS.contains(&fold_case(name).as_str())
}

/// Whether `path` is a plain relative path with no `.` or `..` component.
pub(crate) fn is_relative(path: &str) -> bool {
    !path.is_empty()
        && !path.contains('\0')
        && path
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

/// Whether a relative path names a note: a note extension, nothing hidden, not in `Trash/` or an
/// asset folder.
fn is_note_path(path: &str) -> bool {
    let mut parts = path.split('/').peekable();
    let mut first = true;
    while let Some(part) = parts.next() {
        let last = parts.peek().is_none();
        if part.starts_with('.') || (first && is_trash_folder(part)) {
            return false;
        }
        if last {
            return has_note_extension(part);
        }
        if ASSET_FOLDERS.contains(&part) {
            return false;
        }
        first = false;
    }
    false
}

fn has_note_extension(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(stem, extension)| {
        !stem.is_empty()
            && NOTE_EXTENSIONS
                .iter()
                .any(|known| known.eq_ignore_ascii_case(extension))
    })
}

/// A note's title: its file name without the extension.
fn title_of(name: &str) -> &str {
    name.rsplit_once('.').map_or(name, |(stem, _)| stem)
}

fn join(folder: &str, name: &str) -> String {
    if folder.is_empty() {
        name.to_owned()
    } else {
        format!("{folder}/{name}")
    }
}

struct ScanTask {
    path: String,
    folder: String,
    name: String,
    found: fs::Metadata,
    created: Option<SystemTime>,
}

impl Vault {
    pub fn open(root: &Path) -> Result<Vault, VaultError> {
        let refused = |reason: String| VaultError::Refused {
            path: root.display().to_string(),
            reason: SkipReason::Unreadable(reason),
        };
        let found = fs::metadata(root).map_err(|error| refused(error.to_string()))?;
        if !found.is_dir() {
            return Err(refused("não é uma pasta".to_owned()));
        }
        Ok(Vault {
            root: root.to_path_buf(),
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The note files under the root, unread. Links are never followed, so a link loop ends.
    fn walk(&self) -> Result<(Vec<ScanTask>, Vec<Skipped>), VaultError> {
        let mut tasks = Vec::new();
        let mut skipped = Vec::new();
        let mut folders = vec![String::new()];
        let mut imported_created = crate::import::created_by_path(&self.root);
        while let Some(folder) = folders.pop() {
            let entries = match fs::read_dir(self.root.join(&folder)) {
                Ok(entries) => entries,
                Err(error) if folder.is_empty() => {
                    return Err(VaultError::Refused {
                        path: self.root.display().to_string(),
                        reason: SkipReason::Unreadable(error.to_string()),
                    });
                }
                Err(error) => {
                    skipped.push(Skipped {
                        path: folder,
                        reason: SkipReason::Unreadable(error.to_string()),
                    });
                    continue;
                }
            };
            for entry in entries.flatten() {
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                let os_name = entry.file_name();
                if kind.is_symlink() || os_name.as_encoded_bytes().first() == Some(&b'.') {
                    continue;
                }
                let Some(name) = os_name.to_str() else {
                    skipped.push(Skipped {
                        path: join(&folder, &os_name.to_string_lossy()),
                        reason: SkipReason::NotUtf8Name,
                    });
                    continue;
                };
                let path = join(&folder, name);
                if kind.is_dir() {
                    // `Files/` is refused for new folders, but one that is there may hold notes.
                    let reserved = (folder.is_empty() && is_trash_folder(name))
                        || ASSET_FOLDERS.contains(&name);
                    if !reserved && name.len() <= MAX_NAME_BYTES {
                        folders.push(path);
                    }
                } else if kind.is_file() && has_note_extension(name) {
                    if name.len() > MAX_NAME_BYTES {
                        skipped.push(Skipped {
                            path,
                            reason: SkipReason::NameTooLong,
                        });
                        continue;
                    }
                    match entry.metadata() {
                        Ok(found) if found.len() > NOTE_READ_LIMIT => {
                            skipped.push(Skipped {
                                path,
                                reason: SkipReason::TooLarge,
                            });
                        }
                        Ok(found) => {
                            let created = imported_created.remove(&path);
                            tasks.push(ScanTask {
                                path,
                                folder: folder.clone(),
                                name: name.to_owned(),
                                found,
                                created,
                            });
                        }
                        Err(error) => {
                            skipped.push(Skipped {
                                path,
                                reason: SkipReason::Unreadable(error.to_string()),
                            });
                        }
                    }
                }
            }
        }

        Ok((tasks, skipped))
    }

    /// For each link, the note [`Index::resolve`](crate::Index::resolve) finds, from the names on
    /// disk. Only notes that share a linked title are read, to pass over those the index skips; the
    /// one file with its title resolves unread, so also when it is not UTF-8.
    pub fn resolve_links(&self, links: &[WikiLink]) -> Result<Vec<Option<String>>, VaultError> {
        if links.is_empty() {
            return Ok(Vec::new());
        }
        let targets: Vec<String> = links
            .iter()
            .map(|link| link.target.trim().to_lowercase())
            .collect();
        let mut by_title: HashMap<&str, Vec<ScanTask>> = targets
            .iter()
            .map(|title| (title.as_str(), Vec::new()))
            .collect();
        for task in self.walk()?.0 {
            if let Some(named) = by_title.get_mut(title_of(&task.name).to_lowercase().as_str()) {
                named.push(task);
            }
        }
        let found: HashMap<&str, String> = by_title
            .into_iter()
            .filter_map(|(title, mut named)| {
                named.sort_by(|a, b| a.path.cmp(&b.path));
                let ambiguous = named.len() > 1;
                named
                    .into_iter()
                    .find(|task| !ambiguous || self.load_task(task).is_ok())
                    .map(|task| (title, task.path))
            })
            .collect();
        Ok(targets
            .iter()
            .map(|title| found.get(title.as_str()).cloned())
            .collect())
    }

    /// Every note under the root, mapped by `map`.
    pub(crate) fn scan_map<T: Send>(
        &self,
        map: impl Fn(Note, String) -> T + Sync,
    ) -> Result<(Vec<T>, Vec<Skipped>), VaultError> {
        let (tasks, mut skipped) = self.walk()?;
        let mut results = Vec::with_capacity(tasks.len());
        if tasks.len() < 32 {
            for task in &tasks {
                match self.load_task(task) {
                    Ok((note, body)) => results.push(map(note, body)),
                    Err(reason) => skipped.push(Skipped {
                        path: task.path.clone(),
                        reason,
                    }),
                }
            }
        } else {
            let workers = std::thread::available_parallelism()
                .map_or(4, |n| n.get().clamp(2, 8))
                .min(tasks.len());
            let next = AtomicUsize::new(0);
            let per_worker = std::thread::scope(|scope| {
                let mut handles = Vec::with_capacity(workers);
                for _ in 0..workers {
                    handles.push(scope.spawn(|| {
                        let mut local_ok = Vec::new();
                        let mut local_skipped = Vec::new();
                        loop {
                            let idx = next.fetch_add(1, Ordering::Relaxed);
                            let Some(task) = tasks.get(idx) else {
                                break;
                            };
                            match self.load_task(task) {
                                Ok((note, body)) => local_ok.push(map(note, body)),
                                Err(reason) => local_skipped.push(Skipped {
                                    path: task.path.clone(),
                                    reason,
                                }),
                            }
                        }
                        (local_ok, local_skipped)
                    }));
                }
                handles
                    .into_iter()
                    .map(|handle| handle.join().unwrap_or_default())
                    .collect::<Vec<_>>()
            });
            for (local_ok, local_skipped) in per_worker {
                results.extend(local_ok);
                skipped.extend(local_skipped);
            }
        }
        skipped.sort_by(|a, b| a.path.cmp(&b.path));
        Ok((results, skipped))
    }

    /// The note at `path` with its text, or `None` when no note is there (absent, a link, hidden,
    /// in `Trash/`, or not a note file).
    pub(crate) fn read(&self, path: &str) -> Result<Option<(Note, String)>, VaultError> {
        if !is_relative(path) {
            return Err(VaultError::NotInVault(path.to_owned()));
        }
        if path.split('/').any(|part| part.len() > MAX_NAME_BYTES) {
            return Err(VaultError::Refused {
                path: path.to_owned(),
                reason: SkipReason::NameTooLong,
            });
        }
        if !is_note_path(path) {
            return Ok(None);
        }
        let mut walked = self.root.clone();
        let mut last = None;
        for part in path.split('/') {
            walked.push(part);
            match fs::symlink_metadata(&walked) {
                Ok(found) if found.file_type().is_symlink() => return Ok(None),
                Ok(found) => last = Some(found),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                Err(error) => {
                    return Err(VaultError::Refused {
                        path: path.to_owned(),
                        reason: SkipReason::Unreadable(error.to_string()),
                    });
                }
            }
        }
        let Some(found) = last.filter(fs::Metadata::is_file) else {
            return Ok(None);
        };
        let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
        let created = crate::import::created_by_path(&self.root).remove(path);
        self.load(path, folder, name, &found, created)
            .map(Some)
            .map_err(|reason| VaultError::Refused {
                path: path.to_owned(),
                reason,
            })
    }

    fn load_task(&self, task: &ScanTask) -> Result<(Note, String), SkipReason> {
        self.load(
            &task.path,
            &task.folder,
            &task.name,
            &task.found,
            task.created,
        )
    }

    fn load(
        &self,
        path: &str,
        folder: &str,
        name: &str,
        found: &fs::Metadata,
        // An imported note was born in Apple Notes; its file is only as old as the import.
        imported_created: Option<SystemTime>,
    ) -> Result<(Note, String), SkipReason> {
        if found.len() > NOTE_READ_LIMIT {
            return Err(SkipReason::TooLarge);
        }
        let (bytes, binding) =
            safe_save::read_bound_at_most(&self.root.join(path), NOTE_READ_LIMIT)
                .map_err(|error| SkipReason::Unreadable(error.to_string()))?;
        let size = bytes.len() as u64;
        let mut text = String::from_utf8(bytes).map_err(|_| SkipReason::NotUtf8)?;
        if text.starts_with('\u{feff}') {
            text.drain(..'\u{feff}'.len_utf8());
        }
        let modified = binding
            .revision()
            .and_then(|revision| revision.system_time())
            .or_else(|| found.modified().ok())
            .unwrap_or(UNIX_EPOCH);
        let note = Note {
            path: path.to_owned(),
            title: title_of(name).to_owned(),
            folder: folder.to_owned(),
            modified,
            created: imported_created.or_else(|| found.created().ok()),
            size,
        };
        Ok((note, text))
    }
}
