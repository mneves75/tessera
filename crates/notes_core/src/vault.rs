use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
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

struct DirNote {
    path: String,
    folder: String,
    name: String,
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

    /// Walks directories incrementally through descriptor-relative `Folder` handles so only the
    /// active ancestor chain stays open (never unvisited or completed siblings). Links are never
    /// followed, so a link loop ends and enumeration/size checks stay bound to the opened folder.
    fn walk_incremental_from(
        &self,
        root_dir: Arc<safe_save::Folder>,
        imported_created: &mut HashMap<String, SystemTime>,
        skipped: &mut Vec<Skipped>,
        mut on_dir: impl FnMut(&Arc<safe_save::Folder>, Vec<DirNote>),
    ) -> Result<(), VaultError> {
        struct DirFrame {
            dir: Arc<safe_save::Folder>,
            subdirs: Vec<(String, OsString)>,
        }

        let mut stack: Vec<DirFrame> = Vec::new();
        let mut current = Some((String::new(), root_dir));
        while let Some((folder, dir)) = current.take().or_else(|| {
            while let Some(top) = stack.last_mut() {
                if let Some((sub_path, sub_name)) = top.subdirs.pop() {
                    let parent = Arc::clone(&top.dir);
                    if top.subdirs.is_empty() {
                        stack.pop();
                    }
                    match parent.real_sub_folder(&sub_name) {
                        Ok(Some(sub)) => return Some((sub_path, sub)),
                        Ok(None) => continue,
                        Err(error) => {
                            skipped.push(Skipped {
                                path: sub_path,
                                reason: SkipReason::Unreadable(error.to_string()),
                            });
                            continue;
                        }
                    }
                }
                stack.pop();
            }
            None
        }) {
            let entries = match dir.entries_no_follow() {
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
            let mut subdirs = Vec::new();
            let mut notes = Vec::new();
            for entry in entries {
                if entry.link || entry.name.as_encoded_bytes().first() == Some(&b'.') {
                    continue;
                }
                let Some(name) = entry.name.to_str() else {
                    skipped.push(Skipped {
                        path: join(&folder, &entry.name.to_string_lossy()),
                        reason: SkipReason::NotUtf8Name,
                    });
                    continue;
                };
                let path = join(&folder, name);
                if let Some(reason) = entry.stat_error {
                    let reserved = (folder.is_empty() && is_trash_folder(name))
                        || ASSET_FOLDERS.contains(&name);
                    if !reserved {
                        skipped.push(Skipped {
                            path,
                            reason: SkipReason::Unreadable(reason),
                        });
                    }
                    continue;
                }
                if entry.folder.is_some() {
                    // `Files/` is refused for new folders, but one that is there may hold notes.
                    let reserved = (folder.is_empty() && is_trash_folder(name))
                        || ASSET_FOLDERS.contains(&name);
                    if !reserved && name.len() <= MAX_NAME_BYTES {
                        subdirs.push((path, entry.name));
                    }
                } else if entry.regular && has_note_extension(name) {
                    if name.len() > MAX_NAME_BYTES {
                        skipped.push(Skipped {
                            path,
                            reason: SkipReason::NameTooLong,
                        });
                        continue;
                    }
                    if entry.size > NOTE_READ_LIMIT {
                        skipped.push(Skipped {
                            path,
                            reason: SkipReason::TooLarge,
                        });
                        continue;
                    }
                    let created = imported_created.remove(&path);
                    notes.push(DirNote {
                        path,
                        folder: folder.clone(),
                        name: name.to_owned(),
                        created,
                    });
                }
            }
            if !notes.is_empty() {
                on_dir(&dir, notes);
            }
            if !subdirs.is_empty() {
                stack.push(DirFrame { dir, subdirs });
            }
        }
        Ok(())
    }

    /// Descriptor-relative verification that a relative note path resolves without symlinks,
    /// fits within `NOTE_READ_LIMIT`, and contains valid UTF-8 (independent of `PATH_MAX`).
    fn is_readable_note_relative(root_dir: &Arc<safe_save::Folder>, path: &str) -> bool {
        let mut dir = Arc::clone(root_dir);
        let mut parts = path.split('/').peekable();
        while let Some(part) = parts.next() {
            if parts.peek().is_some() {
                match dir.real_sub_folder(OsStr::new(part)) {
                    Ok(Some(sub)) => dir = sub,
                    _ => return false,
                }
            } else {
                return dir
                    .read_at_most(OsStr::new(part), NOTE_READ_LIMIT)
                    .ok()
                    .is_some_and(|(bytes, _)| String::from_utf8(bytes).is_ok());
            }
        }
        false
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
        let mut by_title: HashMap<&str, Vec<String>> = targets
            .iter()
            .map(|title| (title.as_str(), Vec::new()))
            .collect();
        let mut imported_created = HashMap::new();
        let mut skipped = Vec::new();
        let root_dir =
            safe_save::Folder::open(&self.root).map_err(|error| VaultError::Refused {
                path: self.root.display().to_string(),
                reason: SkipReason::Unreadable(error.to_string()),
            })?;
        self.walk_incremental_from(
            Arc::clone(&root_dir),
            &mut imported_created,
            &mut skipped,
            |_dir, notes| {
                for note in notes {
                    if let Some(named) =
                        by_title.get_mut(title_of(&note.name).to_lowercase().as_str())
                    {
                        named.push(note.path);
                    }
                }
            },
        )?;
        let found: HashMap<&str, String> = by_title
            .into_iter()
            .filter_map(|(title, mut named)| {
                named.sort();
                let ambiguous = named.len() > 1;
                named
                    .into_iter()
                    .find(|path| !ambiguous || Self::is_readable_note_relative(&root_dir, path))
                    .map(|path| (title, path))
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
        let mut imported_created = crate::import::created_by_path(&self.root);
        let mut walk_skipped = Vec::new();
        let mut load_skipped = Vec::new();
        let mut results = Vec::new();

        // Process each directory's notes immediately while only the single active DFS ancestor
        // chain is open, so deep multi-branch trees never multiply open descriptors across
        // sibling branches.
        let root_dir =
            safe_save::Folder::open(&self.root).map_err(|error| VaultError::Refused {
                path: self.root.display().to_string(),
                reason: SkipReason::Unreadable(error.to_string()),
            })?;
        self.walk_incremental_from(
            root_dir,
            &mut imported_created,
            &mut walk_skipped,
            |dir, notes| {
                if notes.len() < 32 {
                    for note in notes {
                        match Self::load_dir_note(dir, &note) {
                            Ok((loaded, body)) => results.push(map(loaded, body)),
                            Err(reason) => load_skipped.push(Skipped {
                                path: note.path,
                                reason,
                            }),
                        }
                    }
                    return;
                }
                let workers = std::thread::available_parallelism()
                    .map_or(4, |n| n.get().clamp(2, 8))
                    .min(notes.len());
                let next = AtomicUsize::new(0);
                let per_worker = std::thread::scope(|scope| {
                    let mut handles = Vec::with_capacity(workers);
                    for _ in 0..workers {
                        handles.push(scope.spawn(|| {
                            let mut local_ok = Vec::new();
                            let mut local_skipped = Vec::new();
                            loop {
                                let idx = next.fetch_add(1, Ordering::Relaxed);
                                let Some(note) = notes.get(idx) else {
                                    break;
                                };
                                match Self::load_dir_note(dir, note) {
                                    Ok((loaded, body)) => local_ok.push(map(loaded, body)),
                                    Err(reason) => local_skipped.push(Skipped {
                                        path: note.path.clone(),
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
                    load_skipped.extend(local_skipped);
                }
            },
        )?;
        walk_skipped.extend(load_skipped);
        walk_skipped.sort_by(|a, b| a.path.cmp(&b.path));
        Ok((results, walk_skipped))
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

    fn load_dir_note(
        dir: &safe_save::Folder,
        note: &DirNote,
    ) -> Result<(Note, String), SkipReason> {
        let (bytes, binding, file_created) = dir
            .read_at_most_with_created(OsStr::new(&note.name), NOTE_READ_LIMIT)
            .map_err(|error| {
                let text = error.to_string();
                if text.contains("larger than") {
                    SkipReason::TooLarge
                } else {
                    SkipReason::Unreadable(text)
                }
            })?;
        Self::finish_load(
            &note.path,
            &note.folder,
            &note.name,
            None,
            note.created.or(file_created),
            bytes,
            binding,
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
        Self::finish_load(
            path,
            folder,
            name,
            found.modified().ok(),
            imported_created.or_else(|| found.created().ok()),
            bytes,
            binding,
        )
    }

    fn finish_load(
        path: &str,
        folder: &str,
        name: &str,
        fallback_modified: Option<SystemTime>,
        created: Option<SystemTime>,
        bytes: Vec<u8>,
        binding: safe_save::FileBinding,
    ) -> Result<(Note, String), SkipReason> {
        let size = bytes.len() as u64;
        let mut text = String::from_utf8(bytes).map_err(|_| SkipReason::NotUtf8)?;
        if text.starts_with('\u{feff}') {
            text.drain(..'\u{feff}'.len_utf8());
        }
        let modified = binding
            .revision()
            .and_then(|revision| revision.system_time())
            .or(fallback_modified)
            .unwrap_or(UNIX_EPOCH);
        let note = Note {
            path: path.to_owned(),
            title: title_of(name).to_owned(),
            folder: folder.to_owned(),
            modified,
            created,
            size,
        };
        Ok((note, text))
    }
}
