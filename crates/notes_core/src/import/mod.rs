//! Apple Notes importer (plan U14, R11, KTD12): macOS JXA extraction, HTML-to-Markdown
//! conversion, idempotent vault writing via `.agentnotes/import-map.json`, and automatic secret
//! exclusion via `.agentnotes/agent-exclude.json`.

pub mod html;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsStr;
use std::fmt::{self, Write as _};
use std::fs;
use std::io;
use std::os::fd::AsFd as _;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use safe_save::{FileBinding, Folder, SaveError};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use unicode_normalization::UnicodeNormalization as _;

use crate::meta::{
    is_missing, json_failure, meta_folder_made, path_prefixes, read_meta_json,
    read_meta_json_readonly,
};
use crate::{
    MAX_NAME_BYTES, MetaError, NOTE_READ_LIMIT, PathList, Vault, VaultLock, check_name,
    scan_secrets,
};

pub use html::{ConvertedNote, ExtractedImage, html_to_markdown};

const IMPORT_MAP_FILE: &str = "import-map.json";
const MAP_READ_LIMIT: u64 = 32 * 1024 * 1024;
const FALLBACK_TITLE: &str = "Sem título";

/// One raw note extracted from Apple Notes (or constructed as a synthetic test fixture).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RawAppleNote {
    pub id: String,
    pub title: String,
    /// Folder path relative to the account root, e.g. `"Trabalho/2025"` or `""`.
    pub folder: String,
    pub body_html: String,
    /// Creation timestamp in Unix milliseconds.
    pub created_ms: i64,
    /// Last modification timestamp in Unix milliseconds.
    pub modified_ms: i64,
    #[serde(default)]
    pub locked: bool,
    /// Apple Notes could not give this note's body. `body_html` is then empty, which is not the
    /// note's text, so the note is skipped rather than imported blank.
    #[serde(default)]
    pub unreadable: bool,
    /// The note is in an account's Recently Deleted folder, as the source tells it; a folder
    /// of the user's with that name is not.
    #[serde(default)]
    pub trashed: bool,
}

/// Options controlling an Apple Notes import run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImportOptions {
    pub dry_run: bool,
}

/// Counts of notes intentionally skipped during import, by reason.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SkipCounts {
    pub locked: usize,
    pub recently_deleted: usize,
    pub unreadable: usize,
}

impl SkipCounts {
    pub fn total(&self) -> usize {
        self.locked + self.recently_deleted + self.unreadable
    }
}

/// Persisted mapping entry in `.agentnotes/import-map.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportMapEntry {
    pub rel_path: String,
    pub content_sha256: String,
    pub created_ms: i64,
    pub modified_ms: i64,
}

/// Privacy-safe summary report of an import run.
///
/// Neither `summary()`, `Display`, nor `Debug` ever contains note titles, note paths, or note
/// body content — only counts, folder totals, skip counts, and content SHA-256 hashes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportReport {
    pub dry_run: bool,
    pub total: usize,
    pub written: usize,
    pub updated: usize,
    pub unchanged: usize,
    /// Notes edited in the vault since their last import: kept as edited, not overwritten.
    pub conflicts: usize,
    pub skipped: SkipCounts,
    pub flagged_secrets: usize,
    pub images_written: usize,
    /// Files written whose place on disk the system did not confirm (a failed folder sync): in
    /// the vault and mapped, but a crash now could still lose them.
    pub warnings: usize,
    pub folder_counts: BTreeMap<String, usize>,
    pub content_hashes: Vec<String>,
}

impl ImportReport {
    /// Renders a privacy-safe text summary containing only counts, per-folder counts, skip
    /// reasons, and content SHA-256 hashes.
    pub fn summary(&self) -> String {
        let mut out = String::new();
        let mode = if self.dry_run { " (simulação)" } else { "" };
        let _ = writeln!(out, "Importação do Apple Notes{mode}:");
        let _ = writeln!(
            out,
            "  total={}, gravadas={}, atualizadas={}, inalteradas={}, conflitos={}, imagens={}, \
             segredos={}, avisos={}",
            self.total,
            self.written,
            self.updated,
            self.unchanged,
            self.conflicts,
            self.images_written,
            self.flagged_secrets,
            self.warnings
        );
        let _ = writeln!(
            out,
            "  ignoradas: bloqueadas={}, apagadas_recentemente={}, ilegíveis={}",
            self.skipped.locked, self.skipped.recently_deleted, self.skipped.unreadable
        );
        if !self.folder_counts.is_empty() {
            out.push_str("  pastas:\n");
            for (folder, count) in &self.folder_counts {
                let label = if folder.is_empty() {
                    "(raiz)"
                } else {
                    folder.as_str()
                };
                let _ = writeln!(out, "    {label}: {count}");
            }
        }
        if !self.content_hashes.is_empty() {
            out.push_str("  hashes:\n");
            for hash in &self.content_hashes {
                let _ = writeln!(out, "    {hash}");
            }
        }
        out
    }
}

impl fmt::Display for ImportReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.summary())
    }
}

#[derive(thiserror::Error, Debug)]
pub enum ImportError {
    #[error("a importação do Apple Notes só está disponível no macOS")]
    UnsupportedPlatform,
    #[error("falha ao executar o osascript: {0}")]
    Osascript(String),
    #[error("saída inválida do Apple Notes: {0}")]
    InvalidPayload(String),
    #[error("erro ao preparar a pasta “{}”: {reason}", path.display())]
    Folder { path: PathBuf, reason: String },
    #[error("erro ao ler ou gravar metadados: {0}")]
    Meta(#[from] MetaError),
    #[error("erro ao gravar o mapa de importação: {0}")]
    Map(String),
    /// One note could not be written. It is named by its 1-based place in the input, never by
    /// its path: the path comes from the note's title.
    #[error("erro ao gravar a nota nº {position} da importação: {reason}")]
    Note { position: usize, reason: String },
}

/// Fetches all notes from Apple Notes via `osascript -l JavaScript`, reading one folder batch at
/// a time. Returns [`ImportError::UnsupportedPlatform`] on non-macOS systems.
#[cfg(target_os = "macos")]
pub fn fetch_apple_notes() -> Result<Vec<RawAppleNote>, ImportError> {
    use std::process::Command;

    #[derive(Deserialize)]
    struct JxaFolder {
        id: String,
        path: String,
        trash: bool,
    }

    const LIST_FOLDERS_JS: &str = r#"
const Notes = Application('Notes');
const result = [];
function walk(folders, prefix) {
  const count = folders.length;
  for (let i = 0; i < count; i++) {
    const f = folders[i];
    const name = String(f.name());
    const path = prefix ? (prefix + '/' + name) : name;
    const lower = name.toLowerCase();
    // The trash is a folder of the account itself; a folder of the user's may share its name.
    const trash = !prefix && (lower === 'recently deleted' || lower === 'apagadas recentemente');
    result.push({ id: String(f.id()), path: path, trash: trash });
    if (!trash) {
      try {
        const subs = f.folders();
        if (subs && subs.length > 0) walk(subs, path);
      } catch (e) {}
    }
  }
}
const accounts = Notes.accounts();
for (let a = 0; a < accounts.length; a++) {
  try {
    walk(accounts[a].folders(), '');
  } catch (e) {}
}
JSON.stringify(result);
"#;

    const FETCH_FOLDER_NOTES_JS: &str = r#"
function run(argv) {
  const folderId = argv[0];
  const folderPath = argv[1];
  const isTrash = argv[2] === '1';
  const Notes = Application('Notes');
  const folder = Notes.folders.byId(folderId);
  const notes = folder.notes;
  const ids = notes.id();
  const out = [];
  if (isTrash) {
    for (let i = 0; i < ids.length; i++) {
      out.push({
        id: String(ids[i]),
        title: '',
        folder: folderPath,
        body_html: '',
        created_ms: 0,
        modified_ms: 0,
        locked: false,
        unreadable: false,
        trashed: true
      });
    }
    return JSON.stringify(out);
  }
  const names = notes.name();
  const created = notes.creationDate();
  const modified = notes.modificationDate();
  const lockedFlags = notes.passwordProtected();
  let bodies = null;
  try {
    if (!lockedFlags.some(Boolean)) {
      bodies = notes.body();
    }
  } catch (e) {
    bodies = null;
  }
  for (let i = 0; i < ids.length; i++) {
    const locked = Boolean(lockedFlags[i]);
    let bodyHtml = '';
    let unreadable = false;
    if (!locked) {
      if (bodies !== null) {
        bodyHtml = String(bodies[i] || '');
      } else {
        try {
          bodyHtml = String(notes[i].body() || '');
        } catch (e) {
          unreadable = true;
        }
      }
    }
    const cMs = created[i] ? Math.round(created[i].getTime()) : 0;
    const mMs = modified[i] ? Math.round(modified[i].getTime()) : 0;
    out.push({
      id: String(ids[i]),
      title: locked ? '' : String(names[i] || ''),
      folder: folderPath,
      body_html: bodyHtml,
      created_ms: cMs,
      modified_ms: mMs,
      locked: locked,
      unreadable: unreadable
    });
  }
  return JSON.stringify(out);
}
"#;

    let folders_out = Command::new("osascript")
        .args(["-l", "JavaScript", "-e", LIST_FOLDERS_JS])
        .output()
        .map_err(|err| ImportError::Osascript(err.to_string()))?;
    if !folders_out.status.success() {
        return Err(osascript_failed(folders_out.status, &folders_out.stderr));
    }
    let folders: Vec<JxaFolder> = serde_json::from_slice(&folders_out.stdout)
        .map_err(|err| ImportError::InvalidPayload(json_failure(&err)))?;

    let mut all_notes = Vec::new();
    for folder in folders {
        let trash_flag = if folder.trash { "1" } else { "0" };
        let batch_out = Command::new("osascript")
            .args([
                "-l",
                "JavaScript",
                "-e",
                FETCH_FOLDER_NOTES_JS,
                &folder.id,
                &folder.path,
                trash_flag,
            ])
            .output()
            .map_err(|err| ImportError::Osascript(err.to_string()))?;
        if !batch_out.status.success() {
            return Err(osascript_failed(batch_out.status, &batch_out.stderr));
        }
        let mut batch: Vec<RawAppleNote> = serde_json::from_slice(&batch_out.stdout)
            .map_err(|err| ImportError::InvalidPayload(json_failure(&err)))?;
        all_notes.append(&mut batch);
    }

    Ok(all_notes)
}

/// Returns [`ImportError::UnsupportedPlatform`] on non-macOS systems.
/// An osascript run that failed, as it may be shown: its exit code, or the one refusal it is
/// told apart by (Automação denied, `-1743`). Its stderr is never kept: Apple Notes' errors can
/// quote a note.
#[cfg(any(target_os = "macos", test))]
fn osascript_failed(status: std::process::ExitStatus, stderr: &[u8]) -> ImportError {
    let denied = stderr.windows(7).any(|window| window == b"(-1743)");
    ImportError::Osascript(match (denied, status.code()) {
        (true, _) => "sem permissão de Automação para controlar o Notes".to_owned(),
        (false, Some(code)) => format!("saiu com o código {code}"),
        (false, None) => "encerrado por um sinal".to_owned(),
    })
}

#[cfg(not(target_os = "macos"))]
pub fn fetch_apple_notes() -> Result<Vec<RawAppleNote>, ImportError> {
    Err(ImportError::UnsupportedPlatform)
}

/// Fetches notes from Apple Notes on macOS and imports them into `vault`.
pub fn import_apple_notes(
    vault: &Vault,
    options: ImportOptions,
) -> Result<ImportReport, ImportError> {
    let notes = fetch_apple_notes()?;
    import_notes(vault, &notes, options)
}

/// Imports `notes` into `vault` idempotently, preserving folders, dates, checklists, tables,
/// links, and embedded images, and automatically excluding notes flagged by [`scan_secrets`].
///
/// The whole run is planned before anything is written, under the vault's lock from reading the
/// exclusion list and the import map to saving the map: an exclusion or another import saved in
/// the meantime is either read here or waits for this run. The exclusion list is then saved first,
/// so no flagged note is ever on disk unexcluded; each note goes out before the images it shows,
/// and the import map last. A note edited in the vault since its last import is a conflict: it
/// keeps the edit and is counted, never overwritten. A dry run reads without the lock.
pub fn import_notes(
    vault: &Vault,
    notes: &[RawAppleNote],
    options: ImportOptions,
) -> Result<ImportReport, ImportError> {
    let root = vault.root();
    let lock = if options.dry_run {
        None
    } else {
        Some(VaultLock::acquire(root)?)
    };
    let mut agent_exclude = if options.dry_run {
        PathList::agent_exclude_checked_readonly(root)?
    } else {
        PathList::agent_exclude_checked(root)?
    };
    let mut import_map = if options.dry_run {
        load_import_map_readonly(root)?
    } else {
        load_import_map(root)?
    };

    let mut report = ImportReport {
        dry_run: options.dry_run,
        total: notes.len(),
        ..ImportReport::default()
    };

    let mut used_paths: HashSet<String> = HashSet::new();
    let active = prepare_import_candidates(root, notes, &import_map, &mut used_paths, &mut report)?;

    // Reserve paths already owned by other previously-imported notes still on disk.
    for entry in import_map.values() {
        let lower = path_key(&entry.rel_path);
        if !used_paths.contains(&lower) && file_exists_no_symlink(&root.join(&entry.rel_path)) {
            used_paths.insert(lower);
        }
    }

    let PlannedImport { writes, images } = plan_note_writes(
        root,
        active,
        &import_map,
        &mut used_paths,
        &mut agent_exclude,
        &mut report,
    )?;

    // Held to the last write: a snapshot reads the exclusions either before any of this run's
    // notes is in the vault or after every one of them is excluded.
    let Some(lock) = lock else {
        return Ok(report);
    };
    #[cfg(test)]
    seams::before_publishing();
    // Durable before the first note: a note on disk after a power cut always has the list that
    // excludes it. A list written but not confirmed stops the run here, before any note: going
    // on could leave a flagged note on disk with the older list, and the list only adds
    // exclusions, which leave notes out of agents and never let one in. An unchanged list that
    // names anything is confirmed too before a note goes out: a plain save may have written it
    // without the system confirming it, and it may be what excludes one of these notes.
    if agent_exclude.has_changes() || (!writes.is_empty() && agent_exclude.paths().next().is_some())
    {
        agent_exclude.save_locked_durably(&lock)?;
    }

    let (published, map_changed) = publish_note_writes(
        root,
        &lock,
        writes,
        &images,
        &mut used_paths,
        &mut agent_exclude,
        &mut import_map,
        &mut report,
    );
    let saved = if map_changed {
        save_import_map(root, &import_map)
    } else {
        Ok(())
    };
    drop(lock);
    published?;
    saved?;
    Ok(report)
}

struct PreparedImport<'a> {
    /// 1-based place in `notes`: how errors name the note.
    position: usize,
    raw: &'a RawAppleNote,
    folder: String,
    stem: String,
    kept_rel_path: Option<String>,
}

struct NoteWrite {
    position: usize,
    id: String,
    entry: ImportMapEntry,
    markdown: String,
    /// The file this update replaces, as read when it was checked against the map. Without
    /// it the note goes where nothing was when planned, and is only ever created there.
    bound: Option<FileBinding>,
    folder: String,
    stem: String,
}

fn prepare_import_candidates<'a>(
    root: &Path,
    notes: &'a [RawAppleNote],
    import_map: &BTreeMap<String, ImportMapEntry>,
    used_paths: &mut HashSet<String>,
    report: &mut ImportReport,
) -> Result<Vec<PreparedImport<'a>>, ImportError> {
    let mut active = Vec::with_capacity(notes.len());
    let mut seen_ids: HashSet<&str> = HashSet::new();
    let mut spellings: HashMap<String, String> = HashMap::new();

    for (index, raw) in notes.iter().enumerate() {
        if raw.locked {
            report.skipped.locked += 1;
            continue;
        }
        if raw.trashed {
            report.skipped.recently_deleted += 1;
            continue;
        }
        if raw.unreadable {
            report.skipped.unreadable += 1;
            continue;
        }
        if !seen_ids.insert(raw.id.as_str()) {
            continue;
        }

        let folder = disk_spelling(root, &sanitize_folder_path(&raw.folder), &mut spellings)?;
        let stem = sanitize_title_stem(&raw.title);
        let kept_rel_path = import_map.get(&raw.id).and_then(|entry| {
            if can_reuse_path(root, &entry.rel_path, &folder, &stem, |old| {
                disk_spelling(root, old, &mut spellings).ok()
            }) {
                used_paths.insert(path_key(&entry.rel_path));
                Some(entry.rel_path.clone())
            } else {
                None
            }
        });

        active.push(PreparedImport {
            position: index + 1,
            raw,
            folder,
            stem,
            kept_rel_path,
        });
    }
    Ok(active)
}

struct PlannedImport {
    writes: Vec<NoteWrite>,
    images: Vec<(usize, ExtractedImage)>,
}

fn plan_note_writes(
    root: &Path,
    active: Vec<PreparedImport<'_>>,
    import_map: &BTreeMap<String, ImportMapEntry>,
    used_paths: &mut HashSet<String>,
    agent_exclude: &mut PathList,
    report: &mut ImportReport,
) -> Result<PlannedImport, ImportError> {
    let mut planned_images: HashSet<String> = HashSet::new();
    let mut images: Vec<(usize, ExtractedImage)> = Vec::new();
    let mut writes: Vec<NoteWrite> = Vec::new();

    for item in active {
        let note_error = |reason: String| ImportError::Note {
            position: item.position,
            reason,
        };
        let rel_path = match item.kept_rel_path {
            Some(existing) => existing,
            None => {
                allocate_rel_path(root, &item.folder, &item.stem, used_paths).map_err(note_error)?
            }
        };

        let converted = html_to_markdown(&item.raw.body_html, &item.folder);
        let content_sha256 = sha256_hex(converted.markdown.as_bytes());
        report.content_hashes.push(content_sha256.clone());
        *report.folder_counts.entry(item.folder.clone()).or_insert(0) += 1;

        if has_secret(&converted.markdown) {
            report.flagged_secrets += 1;
            agent_exclude.set(&rel_path, true);
        }

        let prev = import_map.get(&item.raw.id);
        if let Some(prev) = prev
            && prev.rel_path != rel_path
        {
            // The new place is listed and what excluded the old one stays, even when the old
            // copy is gone: a Desfazer can put it back there, and only that entry keeps it out.
            // With the old copy gone no file answers to an entry spelled otherwise, so entries
            // match by name as a volume that ignores case and normalization would read them;
            // where the volume heeds case, that excludes more, never less.
            let named = path_prefixes(&prev.rel_path).any(|place| {
                let place = path_key(place);
                agent_exclude.paths().any(|path| path_key(path) == place)
            });
            if named || agent_exclude.covers(root, &prev.rel_path)? {
                agent_exclude.set(&rel_path, true);
            }
        }

        let on_disk = file_exists_no_symlink(&root.join(&rel_path));
        let unchanged = prev.is_some_and(|entry| {
            entry.rel_path == rel_path
                && entry.content_sha256 == content_sha256
                && entry.created_ms == item.raw.created_ms
                && entry.modified_ms == item.raw.modified_ms
                && on_disk
        });

        let mut bound = None;
        if !unchanged
            && let Some(prev) = prev
            && prev.rel_path == rel_path
            && on_disk
        {
            let (bytes, binding) =
                safe_save::read_bound_at_most(&root.join(&rel_path), NOTE_READ_LIMIT)
                    .map_err(|error| note_error(save_reason(&error)))?;
            if sha256_hex(&bytes) != prev.content_sha256 {
                report.conflicts += 1;
                continue;
            }
            bound = Some(binding);
        }

        for image in converted.images {
            if planned_images.insert(image.rel_path.clone())
                && !file_exists_no_symlink(&root.join(&image.rel_path))
            {
                report.images_written += 1;
                images.push((item.position, image));
            }
        }

        if unchanged {
            report.unchanged += 1;
            continue;
        }
        if prev.is_some() {
            report.updated += 1;
        } else {
            report.written += 1;
        }
        writes.push(NoteWrite {
            position: item.position,
            id: item.raw.id.clone(),
            entry: ImportMapEntry {
                rel_path,
                content_sha256,
                created_ms: item.raw.created_ms,
                modified_ms: item.raw.modified_ms,
            },
            markdown: converted.markdown,
            bound,
            folder: item.folder,
            stem: item.stem,
        });
    }

    Ok(PlannedImport { writes, images })
}

#[expect(clippy::too_many_arguments)]
fn publish_note_writes(
    root: &Path,
    lock: &VaultLock,
    writes: Vec<NoteWrite>,
    images: &[(usize, ExtractedImage)],
    used_paths: &mut HashSet<String>,
    agent_exclude: &mut PathList,
    import_map: &mut BTreeMap<String, ImportMapEntry>,
    report: &mut ImportReport,
) -> (Result<(), ImportError>, bool) {
    let mut map_changed = false;
    let mut published = Ok(());
    // New folders whose sync into their parent this run could not confirm.
    let mut unconfirmed_folders = HashSet::new();
    'notes: for mut write in writes {
        let mut moves = 0;
        let written = loop {
            let mode = match &write.bound {
                Some(binding) => Write::Update(binding),
                None => Write::Create,
            };
            match write_vault_file(
                root,
                &write.entry.rel_path,
                write.markdown.as_bytes(),
                mode,
                &mut unconfirmed_folders,
            ) {
                Err(WriteFailure::Taken) if write.bound.is_none() && moves < MAX_MOVES => {
                    // Something appeared where the note was to go: it is someone else's, and
                    // the note takes the next free name, with the exclusion the old name had.
                    moves += 1;
                    let next = match allocate_rel_path(root, &write.folder, &write.stem, used_paths)
                    {
                        Ok(next) => next,
                        Err(reason) => {
                            published = Err(ImportError::Note {
                                position: write.position,
                                reason,
                            });
                            break 'notes;
                        }
                    };
                    if agent_exclude.contains(&write.entry.rel_path) {
                        agent_exclude.set(&next, true);
                        if let Err(error) = agent_exclude.save_locked_durably(lock) {
                            published = Err(error.into());
                            break 'notes;
                        }
                    }
                    write.entry.rel_path = next;
                }
                other => break other,
            }
        };
        let rel_path = write.entry.rel_path.clone();
        match written {
            Ok(confirmed) => report.warnings += usize::from(!confirmed),
            Err(WriteFailure::Changed) => {
                // Edited between the check and the write: the edit wins here too.
                report.updated -= 1;
                report.conflicts += 1;
                continue;
            }
            Err(failure) => {
                published = Err(failure.for_note(write.position));
                break;
            }
        }
        // Mapped as soon as it is written, so a later failure cannot leave it looking edited.
        let modified_ms = write.entry.modified_ms;
        import_map.insert(write.id, write.entry);
        map_changed = true;
        if let Err(reason) = set_modified_ms(&root.join(&rel_path), modified_ms) {
            published = Err(ImportError::Note {
                position: write.position,
                reason,
            });
            break;
        }
    }

    if published.is_ok() {
        for (position, image) in images {
            match write_vault_file(
                root,
                &image.rel_path,
                &image.bytes,
                Write::Create,
                &mut unconfirmed_folders,
            ) {
                Ok(confirmed) => report.warnings += usize::from(!confirmed),
                // Images are named by their bytes' hash: what is there is kept.
                Err(WriteFailure::Taken) => report.images_written -= 1,
                Err(failure) => {
                    published = Err(failure.for_note(*position));
                    break;
                }
            }
        }
    }

    (published, map_changed)
}

/// How many times a new note moves on to the next name when another file takes its place first.
const MAX_MOVES: usize = 100;

/// A vault path as a reservation compares it: a volume that ignores case and Unicode
/// normalization (APFS, by default) opens two spellings that differ only there as one file.
fn path_key(rel_path: &str) -> String {
    rel_path.to_lowercase().nfc().collect()
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn sanitize_component(raw: &str, replace_slashes: bool) -> Option<String> {
    let nfc: String = raw.nfc().collect();
    let mut clean = String::with_capacity(nfc.len());
    for ch in nfc.chars() {
        if ch == ':' || (replace_slashes && matches!(ch, '/' | '\\')) {
            clean.push('-');
        } else if !safe_save::is_disallowed_path_char(ch) {
            clean.push(ch);
        }
    }
    let trimmed = clean.trim().trim_start_matches(['.', ' ']).trim_end();
    (!trimmed.is_empty() && trimmed != "." && trimmed != "..").then(|| trimmed.to_owned())
}

fn sanitize_title_stem(raw: &str) -> String {
    sanitize_component(raw, true).unwrap_or_else(|| FALLBACK_TITLE.to_owned())
}

fn sanitize_folder_path(raw: &str) -> String {
    let normalized = raw.replace('\\', "/");
    let mut parts: Vec<String> = Vec::new();
    for segment in normalized.split('/') {
        let Some(trimmed) = sanitize_component(segment, false) else {
            continue;
        };
        // A volume that ignores case opens `trash/` as `Trash/`, so the reserved names are
        // matched the way `run_workspace::exclude::is_trash` matches them: case-folded, NFC.
        let folded = fold_case(&trimmed);
        let safe_seg =
            if folded == "i" || folded == "files" || (parts.is_empty() && folded == "trash") {
                format!("{trimmed} (Pasta)")
            } else {
                trimmed
            };
        let bounded = safe_seg[..safe_seg.floor_char_boundary(MAX_NAME_BYTES)].trim_end();
        if !bounded.is_empty() && check_name(bounded).is_ok() {
            parts.push(bounded.to_owned());
        }
    }
    parts.join("/")
}

/// `text` under the same case folding `run_workspace::exclude::is_trash` uses, so `TRASH`,
/// `TrAsH` and `trash` all name the vault's Trash.
pub(crate) fn fold_case(text: &str) -> String {
    text.nfc()
        .flat_map(char::to_uppercase)
        .flat_map(char::to_lowercase)
        .collect()
}

fn candidate_filename(stem: &str, suffix: &str) -> String {
    let max_stem = MAX_NAME_BYTES.saturating_sub(suffix.len() + ".md".len());
    let truncated = stem[..stem.floor_char_boundary(max_stem)].trim_end();
    let final_stem = if truncated.is_empty() || truncated == "." || truncated == ".." {
        FALLBACK_TITLE
    } else {
        truncated
    };
    format!("{final_stem}{suffix}.md")
}

fn join_rel(folder: &str, name: &str) -> String {
    if folder.is_empty() {
        name.to_owned()
    } else {
        format!("{folder}/{name}")
    }
}

/// Only a plausible case alias needs another directory lookup. Failure to resolve
/// the old spelling disqualifies that path without aborting the import.
fn can_reuse_path(
    root: &Path,
    rel_path: &str,
    folder: &str,
    stem: &str,
    resolve: impl FnOnce(&str) -> Option<String>,
) -> bool {
    let (old, name) = rel_path.rsplit_once('/').unwrap_or(("", rel_path));
    (old == folder || path_key(old) == path_key(folder))
        && matches_stem(name, stem)
        && !has_symlink_component(root, rel_path)
        && (old == folder || resolve(old).as_deref() == Some(folder))
}

fn matches_stem(existing_name: &str, stem: &str) -> bool {
    let Some(existing_stem) = existing_name.strip_suffix(".md") else {
        return false;
    };
    let base_name = candidate_filename(stem, "");
    let base_stem = base_name.strip_suffix(".md").unwrap_or(&base_name);
    if existing_stem == base_stem {
        return true;
    }
    if let Some((prefix, rest)) = existing_stem.rsplit_once(" (")
        && let Some(num) = rest.strip_suffix(')')
        && !num.is_empty()
        && num.bytes().all(|b| b.is_ascii_digit())
    {
        let expected_with_suffix = candidate_filename(stem, &format!(" ({num})"));
        let expected_stem = expected_with_suffix
            .strip_suffix(".md")
            .unwrap_or(&expected_with_suffix);
        return existing_stem == expected_stem || prefix == base_stem;
    }
    false
}

fn allocate_rel_path(
    root: &Path,
    folder: &str,
    stem: &str,
    used_paths: &mut HashSet<String>,
) -> Result<String, String> {
    let mut attempt = 1usize;
    loop {
        let suffix = if attempt == 1 {
            String::new()
        } else {
            format!(" ({attempt})")
        };
        let name = candidate_filename(stem, &suffix);
        let candidate = join_rel(folder, &name);
        // Only a name that is taken moves on to the next one; any other failure would fail the
        // same way for every name in the folder.
        match fs::symlink_metadata(root.join(&candidate)) {
            Ok(_) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                if used_paths.insert(path_key(&candidate)) {
                    return Ok(candidate);
                }
            }
            Err(err) => return Err(format!("o lugar da nota não pôde ser verificado: {err}")),
        }
        attempt += 1;
    }
}

/// `folder` spelled as the vault's directory entries spell it: on a volume that ignores case or
/// Unicode normalization, an existing folder answers to another spelling, and an exclusion must
/// name the entry a snapshot walk will see. Components that do not exist yet keep their spelling.
fn disk_spelling(
    root: &Path,
    folder: &str,
    cache: &mut HashMap<String, String>,
) -> Result<String, ImportError> {
    if let Some(spelled) = cache.get(folder) {
        return Ok(spelled.clone());
    }
    let mut spelled = String::new();
    let mut exists = true;
    for part in folder.split('/').filter(|part| !part.is_empty()) {
        let name = if exists {
            entry_spelling(&root.join(&spelled), part)?
        } else {
            None
        };
        exists = name.is_some();
        spelled = join_rel(&spelled, name.as_deref().unwrap_or(part));
    }
    cache.insert(folder.to_owned(), spelled.clone());
    Ok(spelled)
}

/// The name of the entry in `dir` that `name` resolves to, or `None` when nothing is there.
fn entry_spelling(dir: &Path, name: &str) -> Result<Option<String>, ImportError> {
    let refused = |path: PathBuf, err: io::Error| ImportError::Folder {
        path,
        reason: err.to_string(),
    };
    let target = match fs::symlink_metadata(dir.join(name)) {
        Ok(found) => found,
        Err(err)
            if matches!(
                err.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            return Ok(None);
        }
        Err(err) => return Err(refused(dir.join(name), err)),
    };
    if target.file_type().is_symlink() || !target.is_dir() {
        return Ok(None);
    }
    let mut alias = None;
    for entry in fs::read_dir(dir).map_err(|err| refused(dir.to_path_buf(), err))? {
        let entry = entry.map_err(|err| refused(dir.to_path_buf(), err))?;
        let Ok(entry_name) = entry.file_name().into_string() else {
            continue;
        };
        if entry_name == name {
            return Ok(Some(entry_name));
        }
        if alias.is_none()
            && fs::symlink_metadata(entry.path()).is_ok_and(|found| {
                !found.file_type().is_symlink()
                    && found.dev() == target.dev()
                    && found.ino() == target.ino()
            })
        {
            alias = Some(entry_name);
        }
    }
    Ok(Some(alias.unwrap_or_else(|| name.to_owned())))
}

/// Whether `markdown` holds a credential, read as written and with its Markdown escapes undone:
/// an escape can split a token the scanner looks for.
fn has_secret(markdown: &str) -> bool {
    !scan_secrets(markdown).is_empty() || !scan_secrets(&html::unescape(markdown)).is_empty()
}

/// The Apple Notes creation date of each imported note, by vault path. Empty when nothing was
/// imported or the map cannot be read; the file's own date then stands.
pub(crate) fn created_by_path(root: &Path) -> HashMap<String, SystemTime> {
    load_import_map_readonly(root)
        .map(|map| {
            map.into_values()
                .filter(|entry| entry.created_ms != 0)
                .map(|entry| (entry.rel_path, ms_to_system_time(entry.created_ms)))
                .collect()
        })
        .unwrap_or_default()
}

fn load_import_map_readonly(root: &Path) -> Result<BTreeMap<String, ImportMapEntry>, ImportError> {
    Ok(read_meta_json_readonly(root, IMPORT_MAP_FILE, MAP_READ_LIMIT)?.unwrap_or_default())
}

fn load_import_map(root: &Path) -> Result<BTreeMap<String, ImportMapEntry>, ImportError> {
    Ok(read_meta_json(root, IMPORT_MAP_FILE, MAP_READ_LIMIT)?.unwrap_or_default())
}

fn save_import_map(root: &Path, map: &BTreeMap<String, ImportMapEntry>) -> Result<(), ImportError> {
    // The map only matches notes to their source; like its own write's, a failed sync of a
    // `.agentnotes` made here is not waited for.
    let (meta, _) = meta_folder_made(root, false)?;
    let mut bytes = serde_json::to_vec_pretty(map)
        .map_err(|err| ImportError::InvalidPayload(json_failure(&err)))?;
    bytes.push(b'\n');
    let name = OsStr::new(IMPORT_MAP_FILE);
    let binding = match meta.read_at_most(name, MAP_READ_LIMIT) {
        Ok((_, binding)) => binding,
        Err(_) if is_missing(&meta.path().join(name)) => FileBinding::Absent {
            folder: Some(meta.identity()),
            previous: Some(safe_save::FilePermissions::owner_only()),
        },
        Err(error) => return Err(ImportError::Map(save_reason(&error))),
    };
    meta.write(name, &bytes, &binding)
        .map(|_| ())
        .map_err(|error| ImportError::Map(save_reason(&error)))
}

/// The folders of `rel_dir` under `root`, each made when missing, never through a link. Each one
/// made is synced into its parent; `Ok(false)` says the system did not confirm one of them, so a
/// file written there could be lost with it in a power cut. A folder whose sync failed is kept
/// in `unconfirmed`, and each later call that passes through it syncs its parent again, so every
/// file written there is reported until a sync succeeds.
fn ensure_real_dir(
    root: &Path,
    rel_dir: &str,
    unconfirmed: &mut HashSet<PathBuf>,
) -> Result<bool, ImportError> {
    let mut confirmed = true;
    let mut current = root.to_path_buf();
    for part in rel_dir.split('/').filter(|p| !p.is_empty()) {
        current.push(part);
        match fs::symlink_metadata(&current) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(ImportError::Folder {
                    path: current,
                    reason: "é um link simbólico".to_owned(),
                });
            }
            Ok(meta) if meta.is_dir() => {
                if unconfirmed.contains(&current) {
                    let synced = sync_into_parent(root, &current)?;
                    if synced {
                        unconfirmed.remove(&current);
                    }
                    confirmed &= synced;
                }
            }
            Ok(_) => {
                return Err(ImportError::Folder {
                    path: current,
                    reason: "não é uma pasta".to_owned(),
                });
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                let failure = |err: String| ImportError::Folder {
                    path: current.clone(),
                    reason: err,
                };
                fs::create_dir(&current).map_err(|err| failure(err.to_string()))?;
                if !sync_into_parent(root, &current)? {
                    unconfirmed.insert(current.clone());
                    confirmed = false;
                }
            }
            Err(err) => {
                return Err(ImportError::Folder {
                    path: current,
                    reason: err.to_string(),
                });
            }
        }
    }
    Ok(confirmed)
}

/// Syncs the parent of the folder `current` (under `root`); whether the system confirmed it.
fn sync_into_parent(root: &Path, current: &Path) -> Result<bool, ImportError> {
    let parent = current.parent().unwrap_or(root);
    let parent = Folder::open(parent).map_err(|err| ImportError::Folder {
        path: current.to_path_buf(),
        reason: err.to_string(),
    })?;
    Ok(safe_save::sync_parent(parent.as_fd()).is_none())
}

/// A vault write that did not happen. None of these names the path: note paths come from titles.
enum WriteFailure {
    /// A folder on the way could not be prepared; folder names are not note titles.
    Folder(ImportError),
    /// The file read for the update changed before the write: it is being edited.
    Changed,
    /// A file is where a new one was to be created.
    Taken,
    Refused(String),
}

impl WriteFailure {
    fn for_note(self, position: usize) -> ImportError {
        match self {
            WriteFailure::Folder(error) => error,
            WriteFailure::Changed => ImportError::Note {
                position,
                reason: CHANGED_ON_DISK.to_owned(),
            },
            WriteFailure::Taken => ImportError::Note {
                position,
                reason: "outro arquivo ocupou o lugar da nota".to_owned(),
            },
            WriteFailure::Refused(reason) => ImportError::Note { position, reason },
        }
    }
}

const CHANGED_ON_DISK: &str = "o arquivo mudou no disco durante a importação";

/// How [`write_vault_file`] may treat what is at the path.
#[derive(Clone, Copy)]
enum Write<'a> {
    /// Replace the file read for this update, only if it is still there unchanged.
    Update(&'a FileBinding),
    /// Create the file; whatever is there already is kept ([`WriteFailure::Taken`]).
    Create,
}

/// Writes `bytes` at `rel_path` as `mode` allows. A link or anything but a regular file at the
/// path is refused. `Ok(false)`: the bytes are in place, but the system did not confirm the
/// folder holds them durably.
fn write_vault_file(
    root: &Path,
    rel_path: &str,
    bytes: &[u8],
    mode: Write<'_>,
    unconfirmed_folders: &mut HashSet<PathBuf>,
) -> Result<bool, WriteFailure> {
    let folders_confirmed = match rel_path.rsplit_once('/') {
        Some((parent, _)) => {
            ensure_real_dir(root, parent, unconfirmed_folders).map_err(WriteFailure::Folder)?
        }
        None => true,
    };
    let full_path = root.join(rel_path);
    let written = match mode {
        Write::Update(binding) => safe_save::write_atomically_checking_revision(
            &full_path,
            bytes,
            binding,
            binding.revision(),
        ),
        Write::Create => {
            match fs::symlink_metadata(&full_path) {
                Ok(meta) if meta.file_type().is_symlink() => {
                    return Err(WriteFailure::Refused(
                        "o destino é um link simbólico".to_owned(),
                    ));
                }
                Ok(meta) if !meta.is_file() => {
                    return Err(WriteFailure::Refused(
                        "o destino não é um arquivo".to_owned(),
                    ));
                }
                Ok(_) => return Err(WriteFailure::Taken),
                Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                Err(err) => return Err(WriteFailure::Refused(err.to_string())),
            }
            // Create-only: a file that appears in the meantime fails it instead of being
            // replaced, and a volume without an exclusive rename refuses it.
            create_in_vault(root, rel_path, bytes)?
        }
    };
    #[cfg(test)]
    let written = seams::unconfirmed(rel_path, written);
    match written {
        Ok(saved) => Ok(folders_confirmed && saved.unsynced.is_none()),
        Err(SaveError::FileChangedOnDisk { .. } | SaveError::FileModifiedOnDisk { .. })
            if matches!(mode, Write::Update(_)) =>
        {
            Err(WriteFailure::Changed)
        }
        Err(SaveError::FileChangedOnDisk { .. } | SaveError::NameTaken { .. }) => {
            Err(WriteFailure::Taken)
        }
        Err(error) => Err(WriteFailure::Refused(save_reason(&error))),
    }
}

/// [`Folder::create`] of `rel_path`, its folder opened from `root` one name at a time, never
/// through a link.
fn create_in_vault(
    root: &Path,
    rel_path: &str,
    bytes: &[u8],
) -> Result<Result<safe_save::Saved, SaveError>, WriteFailure> {
    let refused = |error: SaveError| WriteFailure::Refused(save_reason(&error));
    let (parent, name) = rel_path.rsplit_once('/').unwrap_or(("", rel_path));
    let mut folder = Folder::open(root).map_err(refused)?;
    for part in parent.split('/').filter(|part| !part.is_empty()) {
        folder = folder
            .real_sub_folder(OsStr::new(part))
            .map_err(refused)?
            .ok_or_else(|| WriteFailure::Refused("o caminho passa por um link".to_owned()))?;
    }
    Ok(folder.create(OsStr::new(name), bytes))
}

/// Why a save failed, without the path it names.
fn save_reason(error: &SaveError) -> String {
    match error {
        SaveError::WriteFailed { reason, .. } if reason == safe_save::NO_EXCLUSIVE_CREATE => {
            "o volume não permite criar o arquivo sem arriscar substituir outro".to_owned()
        }
        SaveError::NotReadable { reason, .. } => {
            format!("o arquivo não pôde ser lido: {reason}")
        }
        SaveError::NotWritable { .. } => "o arquivo é somente leitura".to_owned(),
        SaveError::NotEnoughRoom {
            needed, available, ..
        } => format!("espaço insuficiente: {needed} bytes necessários, {available} livres"),
        SaveError::DirectoryNotWritable { .. } => {
            "a pasta não aceita um arquivo temporário".to_owned()
        }
        SaveError::WriteFailed { reason, .. } => format!("falha na gravação: {reason}"),
        SaveError::FileChangedOnDisk { .. } | SaveError::FileModifiedOnDisk { .. } => {
            CHANGED_ON_DISK.to_owned()
        }
        SaveError::FileChangedOnDiskKeptAside { .. } => format!(
            "{CHANGED_ON_DISK}; o arquivo encontrado no lugar ficou na pasta temporária ao lado"
        ),
        SaveError::NotPutBack { reason, .. } => {
            format!("um arquivo não pôde voltar ao lugar depois de {reason}")
        }
        SaveError::NameTaken { .. } => "o nome já existe".to_owned(),
        SaveError::ThroughLink { .. } => "o caminho passa por um link".to_owned(),
    }
}

fn set_modified_ms(path: &Path, modified_ms: i64) -> Result<(), String> {
    let meta = fs::symlink_metadata(path).map_err(|err| err.to_string())?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err("não é um arquivo regular".to_owned());
    }
    let time = ms_to_system_time(modified_ms);
    let file = fs::File::options()
        .write(true)
        .open(path)
        .map_err(|err| err.to_string())?;
    file.set_times(fs::FileTimes::new().set_modified(time))
        .map_err(|err| err.to_string())
}

fn ms_to_system_time(ms: i64) -> SystemTime {
    if ms >= 0 {
        UNIX_EPOCH
            .checked_add(Duration::from_millis(ms as u64))
            .unwrap_or(UNIX_EPOCH)
    } else {
        UNIX_EPOCH
            .checked_sub(Duration::from_millis(ms.unsigned_abs()))
            .unwrap_or(UNIX_EPOCH)
    }
}

fn has_symlink_component(root: &Path, rel_path: &str) -> bool {
    let mut current = root.to_path_buf();
    for part in rel_path.split('/').filter(|p| !p.is_empty()) {
        current.push(part);
        if let Ok(meta) = fs::symlink_metadata(&current)
            && meta.file_type().is_symlink()
        {
            return true;
        }
    }
    false
}

fn file_exists_no_symlink(path: &Path) -> bool {
    matches!(fs::symlink_metadata(path), Ok(meta) if !meta.file_type().is_symlink() && meta.is_file())
}

/// Test seams: what another program, or the system, does at a given point of an import. Each is
/// set on the test's own thread, so parallel tests never see another's.
#[cfg(test)]
mod seams {
    use std::cell::RefCell;

    use safe_save::{SaveError, Saved};

    thread_local! {
        static BEFORE_PUBLISHING: RefCell<Option<Box<dyn FnOnce()>>> = RefCell::new(None);
        static UNCONFIRMED: RefCell<Option<String>> = const { RefCell::new(None) };
    }

    /// `hook` runs once the run is planned, before anything is written.
    pub(super) fn set_before_publishing(hook: impl FnOnce() + 'static) {
        BEFORE_PUBLISHING.with(|slot| *slot.borrow_mut() = Some(Box::new(hook)));
    }

    pub(super) fn before_publishing() {
        if let Some(hook) = BEFORE_PUBLISHING.with(|slot| slot.borrow_mut().take()) {
            hook();
        }
    }

    /// A write of `rel_path` puts its bytes in place, then the folder sync fails.
    pub(super) fn set_unconfirmed(rel_path: &str) {
        UNCONFIRMED.with(|slot| *slot.borrow_mut() = Some(rel_path.to_owned()));
    }

    pub(super) fn unconfirmed(
        rel_path: &str,
        written: Result<Saved, SaveError>,
    ) -> Result<Saved, SaveError> {
        let hit = UNCONFIRMED.with(|slot| slot.borrow().as_deref() == Some(rel_path));
        written.map(|saved| Saved {
            unsynced: hit.then(|| "fsync injetado".to_owned()).or(saved.unsynced),
            ..saved
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meta::META_FOLDER;

    proptest::proptest! {
        #[test]
        fn reuse_only_resolves_plausible_aliases(stem in "[a-z]{1,18}", suffix in 2..500u16) {
            let dir = tempfile::tempdir().expect("temporary vault");
            let root = dir.path();
            let path = format!("Notes/{stem} ({suffix}).md");
            assert!(can_reuse_path(root, &path, "Notes", &stem, |_| unreachable!()));
            assert!(!can_reuse_path(root, &path, "Other", &stem, |_| unreachable!()));
            assert!(!can_reuse_path(root, &path, "notes", "Wrong", |_| unreachable!()));
            assert!(!can_reuse_path(root, &path, "notes", &stem, |_| None));
            assert!(!can_reuse_path(root, &path, "notes", &stem, |old| Some(old.into())));
            assert!(can_reuse_path(root, &path, "notes", &stem, |old| {
                assert_eq!(old, "Notes");
                Some("notes".into())
            }));
            std::os::unix::fs::symlink("Other", root.join("Notes")).expect("alias");
            assert!(!can_reuse_path(root, &path, "notes", &stem, |_| unreachable!()));
        }
    }

    #[test]
    fn a_bad_payload_says_where_it_failed_never_what_it_held() {
        let error = serde_json::from_slice::<Vec<RawAppleNote>>(
            br#"[{"id":"1","title":"t","folder":"","body_html":"","created_ms":"Diario secreto","modified_ms":0}]"#,
        )
        .expect_err("a string is no timestamp");
        let message = ImportError::InvalidPayload(json_failure(&error)).to_string();
        assert!(!message.contains("Diario secreto"), "{message}");
        assert!(message.contains("linha 1"), "{message}");
    }

    #[test]
    fn a_corrupt_import_map_is_reported_without_its_content() {
        let dir = tempfile::tempdir().expect("tempdir");
        fs::create_dir(dir.path().join(META_FOLDER)).expect("meta folder");
        fs::write(
            dir.path().join(META_FOLDER).join(IMPORT_MAP_FILE),
            r#"{"x": "Titulo secreto"}"#,
        )
        .expect("map");
        let message = load_import_map(dir.path())
            .expect_err("a title is no map entry")
            .to_string();
        assert!(!message.contains("Titulo secreto"), "{message}");
    }

    #[test]
    fn an_osascript_failure_keeps_its_code_never_its_stderr() {
        use std::os::unix::process::ExitStatusExt as _;

        let status = std::process::ExitStatus::from_raw(1 << 8);
        let message =
            osascript_failed(status, b"execution error: Nota secreta: Error (-2700)").to_string();
        assert!(!message.contains("Nota secreta"), "{message}");
        assert!(message.contains("código 1"), "{message}");
        let denied = osascript_failed(
            status,
            b"execution error: Not authorized to send Apple events to Notes. (-1743)",
        )
        .to_string();
        assert!(denied.contains("Automação"), "{denied}");
    }

    fn raw_note(id: &str, title: &str, folder: &str, body_html: &str) -> RawAppleNote {
        RawAppleNote {
            id: id.to_owned(),
            title: title.to_owned(),
            folder: folder.to_owned(),
            body_html: body_html.to_owned(),
            created_ms: 1_700_000_000_000,
            modified_ms: 1_700_000_123_000,
            locked: false,
            unreadable: false,
            trashed: false,
        }
    }

    fn encode_b64(bytes: &[u8]) -> String {
        const TABLE: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in bytes.chunks(3) {
            let b0 = chunk[0] as usize;
            let b1 = *chunk.get(1).unwrap_or(&0) as usize;
            let b2 = *chunk.get(2).unwrap_or(&0) as usize;
            out.push(TABLE[b0 >> 2] as char);
            out.push(TABLE[((b0 & 0x03) << 4) | (b1 >> 4)] as char);
            if chunk.len() > 1 {
                out.push(TABLE[((b1 & 0x0f) << 2) | (b2 >> 6)] as char);
            } else {
                out.push('=');
            }
            if chunk.len() > 2 {
                out.push(TABLE[b2 & 0x3f] as char);
            } else {
                out.push('=');
            }
        }
        out
    }

    #[test]
    fn html_conversion_handles_rich_elements_entities_and_images() {
        let png_bytes: &[u8] = b"\x89PNG\r\n\x1a\nFAKE_PNG_DATA";
        let b64 = encode_b64(png_bytes);
        let html = format!(
            r#"<html><head><title>Ignored</title><style>body {{ color: red; }}</style></head>
            <body>
            <script>alert("xss")</script>
            <!-- hidden comment -->
            <h1>Título &amp; Resumo</h1>
            <h2>Subtítulo</h2>
            <p>Texto com <b>negrito</b>, <i>itálico</i>, <s>riscado</s> e <code>inline &lt;code&gt;</code>.</p>
            <p>Link para <a href="https://example.com/a b">Exemplo &mdash; site</a> e <a href="javascript:alert(1)">ignorado</a>.</p>
            <blockquote><p>Citação importante &ldquo;com aspas&rdquo;.</p></blockquote>
            <ul class="Apple-todo-list">
              <li data-checked="false">Tarefa aberta</li>
              <li data-checked="true">Tarefa feita</li>
            </ul>
            <ul>
              <li><input type="checkbox"> Caixa HTML aberta</li>
              <li><input type="checkbox" checked> Caixa HTML marcada</li>
              <li>Item comum<ul><li>Subitem</li></ul></li>
            </ul>
            <ol start="3">
              <li>Terceiro</li>
              <li>Quarto</li>
            </ol>
            <table>
              <tbody>
                <tr><td>Coluna A</td><td>Coluna B</td></tr>
                <tr><td>Valor 1 | pipe</td><td>Linha 1<br>Linha 2</td></tr>
              </tbody>
            </table>
            <pre><code class="language-rust">fn main() {{
    println!("&lt;ok&gt;");
}}</code></pre>
            <p><img src="data:image/png;base64,{b64}" alt="Diagrama"></p>
            </body></html>"#
        );

        let root_conv = html_to_markdown(&html, "");
        assert!(!root_conv.markdown.contains("alert"));
        assert!(!root_conv.markdown.contains("color: red"));
        assert!(!root_conv.markdown.contains("hidden comment"));
        assert!(root_conv.markdown.contains("# Título & Resumo"));
        assert!(root_conv.markdown.contains("## Subtítulo"));
        assert!(
            root_conv
                .markdown
                .contains("**negrito**, *itálico*, ~~riscado~~ e `inline <code>`")
        );
        assert!(
            root_conv
                .markdown
                .contains("[Exemplo — site](https://example.com/a%20b)")
        );
        assert!(!root_conv.markdown.contains("javascript:"));
        assert!(
            root_conv
                .markdown
                .contains("> Citação importante “com aspas”.")
        );
        assert!(root_conv.markdown.contains("- [ ] Tarefa aberta"));
        assert!(root_conv.markdown.contains("- [x] Tarefa feita"));
        assert!(root_conv.markdown.contains("- [ ] Caixa HTML aberta"));
        assert!(root_conv.markdown.contains("- [x] Caixa HTML marcada"));
        assert!(root_conv.markdown.contains("- Item comum\n  - Subitem"));
        assert!(root_conv.markdown.contains("3. Terceiro\n4. Quarto"));
        assert!(root_conv.markdown.contains(
            "| Coluna A | Coluna B |\n| --- | --- |\n| Valor 1 \\| pipe | Linha 1<br>Linha 2 |"
        ));
        assert!(
            root_conv
                .markdown
                .contains("```rust\nfn main() {\n    println!(\"<ok>\");\n}\n```")
        );
        assert_eq!(root_conv.images.len(), 1);
        let img = &root_conv.images[0];
        assert_eq!(img.bytes, png_bytes);
        assert!(img.rel_path.starts_with("i/") && img.rel_path.ends_with(".png"));
        assert!(
            root_conv
                .markdown
                .contains(&format!("![Diagrama]({})", img.rel_path))
        );

        let nested_conv = html_to_markdown(&html, "Trabalho/2025");
        let filename = img.rel_path.strip_prefix("i/").expect("i/ prefix");
        assert!(
            nested_conv
                .markdown
                .contains(&format!("![Diagrama](../../i/{filename})"))
        );
    }

    #[test]
    fn an_unmatched_angle_bracket_is_literal_text() {
        let markdown = within(Duration::from_secs(10), || {
            html_to_markdown("<p>1 &lt; 2</p>3 < 4", "").markdown
        });
        assert!(markdown.contains("1 < 2"), "{markdown}");
        assert!(markdown.contains("3 < 4"), "{markdown}");
    }

    #[test]
    fn literal_markdown_syntax_in_note_text_stays_literal() {
        let html = "<p>[clique](https://exemplo.invalid)</p>\
            <p>&lt;div&gt;oculto&lt;/div&gt; e &lt;https://exemplo.invalid&gt;</p>\
            <p># não é título</p>\
            <p>&gt; não é citação</p>\
            <p>*não* _ênfase_ ~~nem~~ `nem código` snake_case</p>\
            <p>- não é lista</p>\
            <p>2025. Não é lista</p>\
            <p>&amp;copy; fica literal e A &amp; B também</p>\
            <p>C:\\pasta</p>\
            <p><b>negrito</b> e <code>[x](y) *a*</code></p>\
            <p><a href=\"https://exemplo.invalid/a\">rótulo [1]</a></p>";
        let md = html_to_markdown(html, "").markdown;
        for expected in [
            "\\[clique\\](https://exemplo.invalid)",
            "\\<div>oculto\\</div> e \\<https://exemplo.invalid>",
            "\\# não é título",
            "\\> não é citação",
            "\\*não\\* \\_ênfase\\_ \\~\\~nem\\~\\~ \\`nem código\\` snake_case",
            "\\- não é lista",
            "2025\\. Não é lista",
            "\\&copy; fica literal e A & B também",
            "C:\\\\pasta",
            "**negrito** e `[x](y) *a*`",
            "[rótulo \\[1\\]](https://exemplo.invalid/a)",
        ] {
            assert!(md.contains(expected), "missing {expected:?} in:\n{md}");
        }
    }

    #[test]
    fn a_credential_written_with_markdown_characters_is_still_flagged() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = Vault::open(dir.path()).expect("open vault");
        let notes = vec![raw_note("cred-1", "Wifi", "", "<p>*senha*: Abc_12345</p>")];
        let report = import_notes(&vault, &notes, ImportOptions::default()).expect("import");
        assert_eq!(report.flagged_secrets, 1);
    }

    #[test]
    fn import_is_idempotent_and_updates_modified_notes_in_place() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = Vault::open(dir.path()).expect("open vault");
        let png_bytes: &[u8] = b"\x89PNG\r\n\x1a\nONE";
        let html_with_img = format!(
            "<p>Primeira nota</p><img src=\"data:image/png;base64,{}\">",
            encode_b64(png_bytes)
        );
        let notes = vec![
            raw_note("id-1", "Nota Um", "Trabalho", &html_with_img),
            raw_note("id-2", "Nota Dois", "", "<p>Segunda nota</p>"),
        ];

        let first = import_notes(&vault, &notes, ImportOptions::default()).expect("first import");
        assert_eq!(first.total, 2);
        assert_eq!(first.written, 2);
        assert_eq!(first.updated, 0);
        assert_eq!(first.unchanged, 0);
        assert_eq!(first.images_written, 1);

        let note1_path = dir.path().join("Trabalho/Nota Um.md");
        let map_path = dir.path().join(".agentnotes/import-map.json");
        assert!(note1_path.exists());
        assert!(map_path.exists());
        let note1_text = fs::read_to_string(&note1_path).expect("read note1");
        assert!(note1_text.contains("](../i/"));

        // Touch the file's mtime? Keep sentinel mtime on import-map.json to verify 0 writes on 2nd run.
        let sentinel_time = UNIX_EPOCH + Duration::from_secs(1_600_000_000);
        fs::File::options()
            .write(true)
            .open(&map_path)
            .expect("open map")
            .set_modified(sentinel_time)
            .expect("set sentinel time");

        let second = import_notes(&vault, &notes, ImportOptions::default()).expect("second import");
        assert_eq!(second.total, 2);
        assert_eq!(second.written, 0);
        assert_eq!(second.updated, 0);
        assert_eq!(second.unchanged, 2);
        assert_eq!(second.images_written, 0);
        assert_eq!(
            fs::metadata(&map_path)
                .expect("map meta")
                .modified()
                .expect("map mtime"),
            sentinel_time,
            "second identical run must make zero writes"
        );

        let mut updated_notes = notes;
        updated_notes[0].body_html = "<p>Primeira nota atualizada</p>".to_owned();
        updated_notes[0].modified_ms = 1_700_000_999_000;

        let third =
            import_notes(&vault, &updated_notes, ImportOptions::default()).expect("third import");
        assert_eq!(third.written, 0);
        assert_eq!(third.updated, 1);
        assert_eq!(third.unchanged, 1);
        assert_eq!(
            fs::read_to_string(&note1_path).expect("updated text"),
            "Primeira nota atualizada\n"
        );
    }

    #[test]
    fn dry_run_computes_counts_without_writing_anything() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = Vault::open(dir.path()).expect("open vault");
        let b64 = encode_b64(b"GIF89a");
        let notes = vec![raw_note(
            "dry-1",
            "Rascunho",
            "Ideias",
            &format!("<p>Conteúdo</p><img src=\"data:image/gif;base64,{b64}\">"),
        )];

        let report =
            import_notes(&vault, &notes, ImportOptions { dry_run: true }).expect("dry run");
        assert!(report.dry_run);
        assert_eq!(report.written, 1);
        assert_eq!(report.images_written, 1);
        assert_eq!(report.content_hashes.len(), 1);
        let entries: Vec<_> = fs::read_dir(dir.path()).expect("read dir").collect();
        assert!(
            entries.is_empty(),
            "dry run must not create any files or dirs"
        );
    }

    #[test]
    fn title_collisions_and_traversal_or_long_names_are_sanitized() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = Vault::open(dir.path()).expect("open vault");
        let long_title = "Á".repeat(200); // 400 UTF-8 bytes
        let notes = vec![
            raw_note("c1", "Reunião", "Trabalho", "<p>A</p>"),
            raw_note("c2", "Reunião", "Trabalho", "<p>B</p>"),
            raw_note("c3", "Reunião", "Trabalho", "<p>C</p>"),
            raw_note(
                "bad-1",
                "..hidden/a:b\\c\0\x07",
                "../../fora/.oculta/i",
                "<p>Seguro</p>",
            ),
            raw_note("bad-2", "...", "../..", "<p>Vazio</p>"),
            raw_note("long-1", &long_title, "Pasta", "<p>Longa</p>"),
        ];

        let report = import_notes(&vault, &notes, ImportOptions::default()).expect("import");
        assert_eq!(report.written, 6);

        assert!(dir.path().join("Trabalho/Reunião.md").exists());
        assert!(dir.path().join("Trabalho/Reunião (2).md").exists());
        assert!(dir.path().join("Trabalho/Reunião (3).md").exists());
        assert!(
            dir.path()
                .join("fora/oculta/i (Pasta)/hidden-a-b-c.md")
                .exists()
        );
        assert!(dir.path().join("Sem título.md").exists());

        let map = load_import_map(dir.path()).expect("load map");
        let long_entry = map.get("long-1").expect("long-1 mapped");
        let long_name = long_entry.rel_path.rsplit('/').next().expect("filename");
        assert!(long_name.len() <= MAX_NAME_BYTES);
        assert!(check_name(long_name).is_ok());

        // Second run preserves collision paths without creating Reunião (4).md.
        let rerun = import_notes(&vault, &notes, ImportOptions::default()).expect("rerun");
        assert_eq!(rerun.unchanged, 6);
        assert_eq!(rerun.written, 0);
        assert!(!dir.path().join("Trabalho/Reunião (4).md").exists());
    }

    #[test]
    fn dates_are_preserved_on_disk_and_in_import_map() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = Vault::open(dir.path()).expect("open vault");
        let note = RawAppleNote {
            id: "date-1".to_owned(),
            title: "Datas".to_owned(),
            folder: "Arquivo".to_owned(),
            body_html: "<p>Com data</p>".to_owned(),
            created_ms: 1_650_000_000_000,
            modified_ms: 1_680_000_000_000,
            locked: false,
            unreadable: false,
            trashed: false,
        };

        import_notes(&vault, &[note], ImportOptions::default()).expect("import");

        let disk_mtime = fs::metadata(dir.path().join("Arquivo/Datas.md"))
            .expect("meta")
            .modified()
            .expect("mtime");
        assert_eq!(
            disk_mtime,
            UNIX_EPOCH + Duration::from_millis(1_680_000_000_000)
        );

        let map = load_import_map(dir.path()).expect("map");
        let entry = map.get("date-1").expect("entry");
        assert_eq!(entry.created_ms, 1_650_000_000_000);
        assert_eq!(entry.modified_ms, 1_680_000_000_000);
    }

    #[test]
    fn secret_scanner_excludes_flagged_notes_and_leaves_benign_notes() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = Vault::open(dir.path()).expect("open vault");
        let synth_suffix: String = "aB3dE5gH7jK9mN1pQ2rS4tU6v".chars().collect();
        let synth_key = format!("sk-{synth_suffix}");
        let notes = vec![
            raw_note(
                "sec-1",
                "Credenciais",
                "Trabalho",
                &format!("<p>Chave: <code>{synth_key}</code></p>"),
            ),
            raw_note("ok-1", "Receita", "Pessoal", "<p>Café, pão e água.</p>"),
        ];

        let report = import_notes(&vault, &notes, ImportOptions::default()).expect("import");
        assert_eq!(report.flagged_secrets, 1);

        let exclude = PathList::agent_exclude_checked(dir.path()).expect("exclude list");
        assert!(exclude.contains("Trabalho/Credenciais.md"));
        assert!(!exclude.contains("Pessoal/Receita.md"));
    }

    /// A table cell ends with Markdown's `|`, which must not read as part of the credential.
    #[test]
    fn a_credential_in_a_table_cell_is_flagged() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = Vault::open(dir.path()).expect("open vault");
        let notes = vec![raw_note(
            "tbl-1",
            "Senhas",
            "Trabalho",
            "<table><tr><td>password: hunter2233</td></tr></table>",
        )];

        let report = import_notes(&vault, &notes, ImportOptions::default()).expect("import");

        assert_eq!(report.flagged_secrets, 1);
        let exclude = PathList::agent_exclude_checked(dir.path()).expect("exclude list");
        assert!(exclude.contains("Trabalho/Senhas.md"));
    }

    /// A folder the volume would open as `Trash/`, and a bidi or lookalike mark in a title or
    /// folder, never reaches the import map or `agent-exclude.json`.
    #[test]
    fn reserved_folders_and_bidi_marks_never_reach_a_snapshot_path() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = Vault::open(dir.path()).expect("open vault");
        let notes = vec![
            raw_note("r-1", "Rascunho", "trash", "<p>Fica</p>"),
            raw_note("r-2", "Segredo", "TRASH", &secret_body()),
            raw_note(
                "r-3",
                "Nota\u{200B}Secreta",
                "Pasta\u{2044}",
                &secret_body(),
            ),
        ];

        let report = import_notes(&vault, &notes, ImportOptions::default()).expect("import");

        assert_eq!(report.written, 3);
        let files = notes_on_disk(dir.path());
        assert_eq!(files.len(), 3);
        for file in &files {
            for part in file.split('/') {
                assert!(
                    !part.chars().any(safe_save::is_disallowed_path_char),
                    "a refused character reached {file}"
                );
            }
            let root = file.split('/').next().expect("component");
            assert_ne!(
                fold_case(root),
                "trash",
                "{file} lands in the vault's Trash"
            );
        }
        let exclude = PathList::agent_exclude_checked(dir.path()).expect("exclude list");
        assert_eq!(exclude.paths().count(), 2);
        for path in exclude.paths() {
            assert!(
                files.iter().any(|file| path_key(file) == path_key(path)),
                "{path} is not a file on disk"
            );
        }
    }

    #[test]
    fn report_summary_and_debug_never_leak_titles_or_bodies() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = Vault::open(dir.path()).expect("open vault");
        let secret_title = "TITULO_CONFIDENCIAL_XYZ";
        let secret_body = "CORPO_SECRETO_UNICO_987654";
        let notes = vec![raw_note(
            "priv-1",
            secret_title,
            "PastaNormal",
            &format!("<p>{secret_body}</p>"),
        )];

        let report = import_notes(&vault, &notes, ImportOptions::default()).expect("import");
        let summary = report.summary();
        let display = report.to_string();
        let debug = format!("{report:?}");

        for text in [&summary, &display, &debug] {
            assert!(!text.contains(secret_title));
            assert!(!text.contains(secret_body));
        }
        assert!(summary.contains("PastaNormal: 1"));
        assert_eq!(report.content_hashes.len(), 1);
        assert!(summary.contains(&report.content_hashes[0]));
    }

    #[test]
    fn locked_and_recently_deleted_notes_are_skipped_with_counts() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = Vault::open(dir.path()).expect("open vault");
        let mut locked_note = raw_note("l-1", "Segredo Bloqueado", "Pessoal", "<p>Oculto</p>");
        locked_note.locked = true;
        let mut trash_en = raw_note("t-1", "Apagada EN", "Recently Deleted", "<p>Lixo</p>");
        trash_en.trashed = true;
        let mut trash_pt = raw_note(
            "t-2",
            "Apagada PT",
            "Apagadas Recentemente/Sub",
            "<p>Lixo PT</p>",
        );
        trash_pt.trashed = true;
        let normal = raw_note("ok-1", "Normal", "Pessoal", "<p>Válida</p>");

        let report = import_notes(
            &vault,
            &[locked_note, trash_en, trash_pt, normal],
            ImportOptions::default(),
        )
        .expect("import");

        assert_eq!(report.total, 4);
        assert_eq!(report.written, 1);
        assert_eq!(report.skipped.locked, 1);
        assert_eq!(report.skipped.recently_deleted, 2);
        assert_eq!(report.skipped.total(), 3);
        assert!(!dir.path().join("Pessoal/Segredo Bloqueado.md").exists());
        assert!(!dir.path().join("Recently Deleted").exists());
        assert!(!dir.path().join("Apagadas Recentemente").exists());
        assert!(dir.path().join("Pessoal/Normal.md").exists());
    }

    /// R11: only the account's Recently Deleted folder is the trash; a folder of the user's
    /// with that name, at any depth, is imported like any other.
    #[test]
    fn a_users_folder_named_like_the_trash_is_imported() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = Vault::open(dir.path()).expect("open vault");
        let notes = [
            raw_note("w-1", "Lista", "Trabalho/Recently Deleted", "<p>Fica</p>"),
            raw_note("w-2", "Rascunho", "Apagadas recentemente", "<p>Fica</p>"),
        ];

        let report = import_notes(&vault, &notes, ImportOptions::default()).expect("import");

        assert_eq!(report.written, 2);
        assert_eq!(report.skipped.recently_deleted, 0);
        assert!(
            dir.path()
                .join("Trabalho/Recently Deleted/Lista.md")
                .exists()
        );
        assert!(
            dir.path()
                .join("Apagadas recentemente/Rascunho.md")
                .exists()
        );
    }

    fn synthetic_key() -> String {
        format!("sk-{}", "aB3dE5gH7jK9mN1pQ2rS4tU6v")
    }

    fn secret_body() -> String {
        format!("<p>Chave: <code>{}</code></p>", synthetic_key())
    }

    /// Every note file under `root` as its directory entries spell it, the way a snapshot walk
    /// names it.
    fn notes_on_disk(root: &Path) -> Vec<String> {
        fn visit(root: &Path, prefix: &str, out: &mut Vec<String>) {
            for entry in fs::read_dir(root.join(prefix)).expect("read dir") {
                let entry = entry.expect("entry");
                let name = entry.file_name().into_string().expect("utf-8 name");
                if name.starts_with('.') {
                    continue;
                }
                let rel = join_rel(prefix, &name);
                let kind = entry.file_type().expect("file type");
                if kind.is_dir() {
                    visit(root, &rel, out);
                } else if name.ends_with(".md") {
                    out.push(rel);
                }
            }
        }
        let mut out = Vec::new();
        visit(root, "", &mut out);
        out.sort();
        out
    }

    /// Runs `work` on another thread and fails the test if it has not returned by `limit`, so a
    /// hang reads as a failure instead of stalling the suite.
    fn within<T: Send + 'static>(limit: Duration, work: impl FnOnce() -> T + Send + 'static) -> T {
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = sender.send(work());
        });
        receiver
            .recv_timeout(limit)
            .unwrap_or_else(|_| panic!("did not finish within {limit:?}: it hangs"))
    }

    #[test]
    fn reimport_after_a_rename_keeps_the_old_copy_excluded() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = Vault::open(dir.path()).expect("open vault");
        let mut note = raw_note("ren-1", "Credenciais", "Trabalho", &secret_body());
        import_notes(
            &vault,
            std::slice::from_ref(&note),
            ImportOptions::default(),
        )
        .expect("first import");

        note.title = "Credenciais novas".to_owned();
        note.modified_ms += 1_000;
        import_notes(&vault, &[note], ImportOptions::default()).expect("second import");

        assert!(dir.path().join("Trabalho/Credenciais.md").exists());
        assert!(dir.path().join("Trabalho/Credenciais novas.md").exists());
        let exclude = PathList::agent_exclude_checked(dir.path()).expect("exclude list");
        assert!(
            exclude.contains("Trabalho/Credenciais.md"),
            "the old copy still holds the secret and must stay excluded"
        );
        assert!(exclude.contains("Trabalho/Credenciais novas.md"));
    }

    #[test]
    fn a_failed_write_never_leaves_a_flagged_note_unexcluded() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = Vault::open(dir.path()).expect("open vault");
        // A file where the image folder goes: the image write fails once notes are going out.
        fs::write(dir.path().join("i"), "não é pasta").expect("file");
        let secret = raw_note("sec-1", "Chaves", "Trabalho", &secret_body());
        let with_image = raw_note(
            "img-1",
            "Foto",
            "",
            &format!("<img src=\"data:image/png;base64,{}\">", encode_b64(b"PNG")),
        );

        let result = import_notes(&vault, &[secret, with_image], ImportOptions::default());
        assert!(result.is_err(), "the file in the way fails the import");

        let exclude = PathList::agent_exclude_checked(dir.path()).expect("exclude list");
        let published = notes_on_disk(dir.path());
        assert!(
            published.contains(&"Trabalho/Chaves.md".to_owned()),
            "the fixture must publish the flagged note before the failure: {published:?}"
        );
        for path in published {
            let text = fs::read_to_string(dir.path().join(&path)).expect("read");
            if !scan_secrets(&text).is_empty() {
                assert!(
                    exclude.contains(&path),
                    "{path} is on disk without its exclusion"
                );
            }
        }
    }

    #[test]
    fn titles_that_differ_only_in_non_ascii_case_never_share_a_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = Vault::open(dir.path()).expect("open vault");
        let notes = vec![
            raw_note("uc-1", "Ásia", "", "<p>Primeira</p>"),
            raw_note("uc-2", "ásia", "", "<p>Segunda</p>"),
        ];
        import_notes(&vault, &notes, ImportOptions::default()).expect("import");

        let map = load_import_map(dir.path()).expect("map");
        let (first, second) = (&map["uc-1"].rel_path, &map["uc-2"].rel_path);
        assert_ne!(
            first.to_lowercase(),
            second.to_lowercase(),
            "a volume that ignores case opens {first} and {second} as one file"
        );
    }

    #[test]
    fn an_import_over_a_damaged_exclusion_list_writes_no_note() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = Vault::open(dir.path()).expect("open vault");
        let list = dir.path().join(".agentnotes/agent-exclude.json");
        fs::create_dir_all(list.parent().expect("folder")).expect("meta folder");
        fs::write(&list, "{ danificada").expect("damaged list");

        let result = import_notes(
            &vault,
            &[raw_note("dmg-1", "Chaves", "", &secret_body())],
            ImportOptions::default(),
        );
        assert!(result.is_err(), "the import refuses a list it cannot read");
        assert!(notes_on_disk(dir.path()).is_empty());
        assert_eq!(fs::read_to_string(&list).expect("read"), "{ danificada");
    }

    #[test]
    fn a_list_damaged_during_an_import_stops_it_before_any_note() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = Vault::open(dir.path()).expect("open vault");
        let mut excluded = PathList::agent_exclude_checked(dir.path()).expect("list");
        excluded.set("Antiga.md", true);
        excluded.save(dir.path()).expect("save");
        let list = dir.path().join(".agentnotes/agent-exclude.json");
        let damaged = list.clone();
        seams::set_before_publishing(move || {
            fs::write(&damaged, r#"["Antiga.md", "Outra.md""#).expect("damage the list");
        });

        let result = import_notes(
            &vault,
            &[raw_note("dmg-2", "Chaves", "", &secret_body())],
            ImportOptions::default(),
        );
        assert!(result.is_err(), "the import refuses a list it cannot read");
        assert!(notes_on_disk(dir.path()).is_empty());
        assert_eq!(
            fs::read_to_string(&list).expect("read"),
            r#"["Antiga.md", "Outra.md""#
        );
    }

    #[test]
    fn a_file_that_appears_where_a_new_note_goes_is_never_replaced() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = Vault::open(dir.path()).expect("open vault");
        let taken = dir.path().join("Chaves.md");
        let other = taken.clone();
        seams::set_before_publishing(move || {
            fs::write(&other, "escrito por outro programa\n").expect("the other program writes");
        });

        let report = import_notes(
            &vault,
            &[raw_note("new-1", "Chaves", "", &secret_body())],
            ImportOptions::default(),
        )
        .expect("import");

        assert_eq!(
            fs::read_to_string(&taken).expect("read"),
            "escrito por outro programa\n",
            "the file that appeared is someone else's"
        );
        let map = load_import_map(dir.path()).expect("map");
        let rel_path = &map["new-1"].rel_path;
        assert_eq!(rel_path, "Chaves (2).md");
        let written = fs::read_to_string(dir.path().join(rel_path)).expect("the note");
        assert!(written.contains(&synthetic_key()), "{written}");
        let exclude = PathList::agent_exclude_checked(dir.path()).expect("exclude list");
        assert!(
            exclude.contains(rel_path),
            "the note's new place is excluded too"
        );
        assert_eq!(report.written, 1);
    }

    #[test]
    fn reimport_keeps_an_exclusion_spelled_as_another_name_of_the_same_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = Vault::open(dir.path()).expect("open vault");
        let mut note = raw_note("alias-1", "Diario", "", "<p>Particular</p>");
        import_notes(
            &vault,
            std::slice::from_ref(&note),
            ImportOptions::default(),
        )
        .expect("first import");
        // A volume that ignores case opens "diario.md" as "Diario.md". Where the volume heeds
        // case, a second name of the same file stands in for that alias.
        let (real, alias) = (dir.path().join("Diario.md"), dir.path().join("diario.md"));
        let identity = |path: &Path| {
            fs::symlink_metadata(path)
                .ok()
                .map(|found| (found.dev(), found.ino()))
        };
        if identity(&alias).is_none() {
            fs::hard_link(&real, &alias).expect("alias");
        }
        assert_eq!(identity(&alias), identity(&real), "one file, two spellings");
        let mut exclude = PathList::agent_exclude_checked(dir.path()).expect("exclude list");
        exclude.set("diario.md", true);
        exclude.save(dir.path()).expect("exclude save");

        note.title = "Diario novo".to_owned();
        note.modified_ms += 1_000;
        import_notes(&vault, &[note], ImportOptions::default()).expect("second import");

        let exclude = PathList::agent_exclude_checked(dir.path()).expect("exclude list");
        assert!(
            exclude.contains("Diario novo.md"),
            "the renamed copy keeps the old copy's exclusion: {:?}",
            exclude.paths().collect::<Vec<_>>()
        );
    }

    /// As above, but the old copy is away in the Trash (Aplicar deleted it) when the re-import
    /// runs, so no file answers to either spelling and only the names can match.
    #[test]
    fn reimport_keeps_an_exclusion_spelled_otherwise_while_the_old_copy_is_away() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = Vault::open(dir.path()).expect("open vault");
        let mut note = raw_note("alias-2", "Diario", "", "<p>Particular</p>");
        import_notes(
            &vault,
            std::slice::from_ref(&note),
            ImportOptions::default(),
        )
        .expect("first import");
        let mut exclude = PathList::agent_exclude_checked(dir.path()).expect("exclude list");
        exclude.set("diario.md", true);
        exclude.save(dir.path()).expect("exclude save");
        fs::create_dir(dir.path().join("Trash")).expect("trash");
        fs::rename(
            dir.path().join("Diario.md"),
            dir.path().join("Trash/Diario.md"),
        )
        .expect("the old copy goes to the Trash");

        note.title = "Diario novo".to_owned();
        note.modified_ms += 1_000;
        import_notes(&vault, &[note], ImportOptions::default()).expect("second import");

        assert!(dir.path().join("Diario novo.md").exists());
        let exclude = PathList::agent_exclude_checked(dir.path()).expect("exclude list");
        assert!(
            exclude.contains("Diario novo.md"),
            "the renamed copy lost the old copy's exclusion: {:?}",
            exclude.paths().collect::<Vec<_>>()
        );
        assert!(exclude.contains("diario.md"), "the old entry stays");
    }

    #[test]
    fn a_note_written_but_not_confirmed_on_disk_is_mapped_as_written() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = Vault::open(dir.path()).expect("open vault");
        let mut note = raw_note("dur-1", "Diario", "", "<p>Primeira versão</p>");
        import_notes(
            &vault,
            std::slice::from_ref(&note),
            ImportOptions::default(),
        )
        .expect("first import");

        note.body_html = "<p>Segunda versão</p>".to_owned();
        note.modified_ms += 1_000;
        seams::set_unconfirmed("Diario.md");
        let report = import_notes(
            &vault,
            std::slice::from_ref(&note),
            ImportOptions::default(),
        )
        .expect("bytes in place are a written note, with a warning");
        assert!(
            report.summary().contains("avisos=1"),
            "{}",
            report.summary()
        );
        let on_disk = fs::read(dir.path().join("Diario.md")).expect("read");
        assert!(String::from_utf8_lossy(&on_disk).contains("Segunda versão"));
        let map = load_import_map(dir.path()).expect("map");
        assert_eq!(map["dur-1"].content_sha256, sha256_hex(&on_disk));

        // The next run knows its own write: unchanged, not a local edit.
        seams::set_unconfirmed("");
        let again = import_notes(&vault, &[note], ImportOptions::default()).expect("third import");
        assert_eq!(
            (again.unchanged, again.conflicts),
            (1, 0),
            "{}",
            again.summary()
        );
    }

    #[test]
    fn exclusions_name_folders_as_the_vault_spells_them() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = Vault::open(dir.path()).expect("open vault");
        fs::create_dir(dir.path().join("Trabalho")).expect("mkdir");
        let notes = vec![raw_note("case-1", "Chaves", "trabalho", &secret_body())];

        let report = import_notes(&vault, &notes, ImportOptions::default()).expect("import");
        assert_eq!(report.flagged_secrets, 1);

        let exclude = PathList::agent_exclude_checked(dir.path()).expect("exclude list");
        let on_disk = notes_on_disk(dir.path());
        assert_eq!(on_disk.len(), 1);
        assert!(
            exclude.contains(&on_disk[0]),
            "{:?} must name {}",
            exclude.paths().collect::<Vec<_>>(),
            on_disk[0]
        );
    }

    #[test]
    fn reimport_keeps_local_edits_and_reports_a_conflict() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = Vault::open(dir.path()).expect("open vault");
        let mut note = raw_note("edit-1", "Diario", "", "<p>Original</p>");
        import_notes(
            &vault,
            std::slice::from_ref(&note),
            ImportOptions::default(),
        )
        .expect("first import");
        let path = dir.path().join("Diario.md");
        fs::write(&path, "Editado no cofre\n").expect("local edit");

        note.body_html = "<p>Mudou no Apple Notes</p>".to_owned();
        note.modified_ms += 1_000;
        let report = import_notes(
            &vault,
            std::slice::from_ref(&note),
            ImportOptions::default(),
        )
        .expect("second import");

        assert_eq!(
            fs::read_to_string(&path).expect("read"),
            "Editado no cofre\n",
            "a local edit is never overwritten"
        );
        assert_eq!(report.updated, 0);
        assert!(
            report.summary().contains("conflitos=1"),
            "{}",
            report.summary()
        );

        // Still diverged on the next run: still a conflict, still not overwritten.
        let again = import_notes(&vault, &[note], ImportOptions::default()).expect("third import");
        assert!(
            again.summary().contains("conflitos=1"),
            "{}",
            again.summary()
        );
        assert_eq!(
            fs::read_to_string(&path).expect("read"),
            "Editado no cofre\n"
        );
    }

    #[test]
    fn an_unreadable_body_is_skipped_and_never_erases_the_note() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = Vault::open(dir.path()).expect("open vault");
        let note = raw_note("body-1", "Lista", "", "<p>Texto importante</p>");
        import_notes(
            &vault,
            std::slice::from_ref(&note),
            ImportOptions::default(),
        )
        .expect("first import");

        // What the fetch script reports when one note's body cannot be read.
        let payload = serde_json::json!([{
            "id": "body-1",
            "title": "Lista",
            "folder": "",
            "body_html": "",
            "created_ms": note.created_ms,
            "modified_ms": note.modified_ms + 1_000,
            "locked": false,
            "unreadable": true
        }]);
        let unreadable: Vec<RawAppleNote> = serde_json::from_value(payload).expect("payload");
        let report =
            import_notes(&vault, &unreadable, ImportOptions::default()).expect("second import");

        assert_eq!(
            fs::read_to_string(dir.path().join("Lista.md")).expect("read"),
            "Texto importante\n"
        );
        assert!(
            report.summary().contains("ilegíveis=1"),
            "{}",
            report.summary()
        );
    }

    #[test]
    fn a_file_in_place_of_a_folder_fails_the_import_instead_of_hanging() {
        let dir = tempfile::tempdir().expect("tempdir");
        fs::write(dir.path().join("Trabalho"), "não é pasta").expect("file");
        let root = dir.path().to_path_buf();
        let result = within(Duration::from_secs(10), move || {
            let vault = Vault::open(&root).expect("open vault");
            let notes = vec![raw_note(
                "dir-1",
                "TITULO_PRIVADO_ABC",
                "Trabalho",
                "<p>x</p>",
            )];
            import_notes(&vault, &notes, ImportOptions::default()).map_err(|e| e.to_string())
        });
        let error = result.expect_err("a file where the folder goes fails the import");
        assert!(!error.contains("TITULO_PRIVADO_ABC"), "{error}");
    }

    #[test]
    fn import_errors_never_name_the_note() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = Vault::open(dir.path()).expect("open vault");
        let title = "TITULO_CONFIDENCIAL_XYZ";
        let mut note = raw_note("err-1", title, "Pessoal", "<p>a</p>");
        import_notes(
            &vault,
            std::slice::from_ref(&note),
            ImportOptions::default(),
        )
        .expect("first import");
        let target = dir.path().join(format!("Pessoal/{title}.md"));
        fs::remove_file(&target).expect("remove");
        fs::create_dir(&target).expect("mkdir");
        note.body_html = "<p>b</p>".to_owned();
        note.modified_ms += 1_000;

        let error = import_notes(&vault, &[note], ImportOptions::default())
            .expect_err("a folder in the note's place fails");
        let display = error.to_string();
        let debug = format!("{error:?}");
        for text in [&display, &debug] {
            assert!(!text.contains(title), "{text}");
        }
    }

    #[test]
    fn imported_notes_keep_their_apple_notes_creation_date() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = Vault::open(dir.path()).expect("open vault");
        let mut note = raw_note("born-1", "Antiga", "Arquivo", "<p>De 2022</p>");
        note.created_ms = 1_650_000_000_000;
        import_notes(&vault, &[note], ImportOptions::default()).expect("import");

        let expected = UNIX_EPOCH + Duration::from_millis(1_650_000_000_000);
        let index = crate::Index::build(&vault).expect("index");
        let found = index.note("Arquivo/Antiga.md").expect("indexed");
        assert_eq!(found.created, Some(expected));

        let mut index = index;
        index.refresh(&vault, "Arquivo/Antiga.md").expect("refresh");
        let found = index.note("Arquivo/Antiga.md").expect("still indexed");
        assert_eq!(found.created, Some(expected));
    }

    #[test]
    fn import_map_json_is_written_and_readable() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = Vault::open(dir.path()).expect("open vault");
        let notes = vec![raw_note("m-1", "Mapa", "", "<p>Conteúdo</p>")];
        import_notes(&vault, &notes, ImportOptions::default()).expect("import");

        let raw_json = fs::read_to_string(dir.path().join(".agentnotes/import-map.json"))
            .expect("read import-map.json");
        let parsed: BTreeMap<String, ImportMapEntry> =
            serde_json::from_str(&raw_json).expect("valid json");
        let entry = parsed.get("m-1").expect("m-1 entry");
        assert_eq!(entry.rel_path, "Mapa.md");
        assert_eq!(entry.content_sha256, sha256_hex(b"Conte\xc3\xbado\n"));
    }

    /// Another holder has the vault's lock when the import first asks for it; `meanwhile` runs
    /// then, before the import waits, with that holder's lock.
    fn when_the_import_waits(root: &Path, meanwhile: impl FnOnce(&VaultLock) + 'static) {
        let held = VaultLock::acquire(root).expect("the other holder's lock");
        crate::meta::on_vault_lock_wait(move || {
            meanwhile(&held);
            drop(held);
        });
    }

    #[test]
    fn an_exclusion_added_before_the_import_locks_reaches_the_renamed_copy() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = Vault::open(dir.path()).expect("open vault");
        let mut note = raw_note("late-1", "Diario", "", "<p>Particular</p>");
        import_notes(
            &vault,
            std::slice::from_ref(&note),
            ImportOptions::default(),
        )
        .expect("first import");
        let root = dir.path().to_path_buf();
        when_the_import_waits(dir.path(), move |lock| {
            let mut exclude = PathList::agent_exclude_checked(&root).expect("exclude list");
            exclude.set("Diario.md", true);
            exclude
                .save_locked(lock)
                .expect("the user excludes the original");
        });

        note.title = "Diario novo".to_owned();
        note.modified_ms += 1_000;
        import_notes(&vault, &[note], ImportOptions::default()).expect("second import");

        assert!(dir.path().join("Diario novo.md").exists());
        let exclude = PathList::agent_exclude_checked(dir.path()).expect("exclude list");
        assert!(
            exclude.contains("Diario novo.md"),
            "the renamed copy lost the exclusion added before the lock: {:?}",
            exclude.paths().collect::<Vec<_>>()
        );
    }

    #[test]
    fn two_imports_planned_from_one_map_keep_both_entries() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().to_path_buf();
        let held = VaultLock::acquire(&root).expect("the lock, held while both wait");
        let (waiting, waited) = std::sync::mpsc::channel();
        let start = |id: &'static str, title: &'static str| {
            let (root, waiting) = (root.clone(), waiting.clone());
            std::thread::spawn(move || {
                crate::meta::on_vault_lock_wait(move || waiting.send(()).expect("signal"));
                let vault = Vault::open(&root).expect("open vault");
                import_notes(
                    &vault,
                    &[raw_note(id, title, "", "<p>Texto</p>")],
                    ImportOptions::default(),
                )
            })
        };
        let first = start("one-1", "Primeira");
        waited
            .recv_timeout(Duration::from_secs(20))
            .expect("the first import waits for the lock");
        let second = start("two-1", "Segunda");
        waited
            .recv_timeout(Duration::from_secs(20))
            .expect("the second import waits for the lock");
        drop(held);
        first.join().expect("first").expect("first import");
        second.join().expect("second").expect("second import");

        let map = load_import_map(&root).expect("map");
        assert!(
            map.contains_key("one-1") && map.contains_key("two-1"),
            "an import dropped the other's map entries: {:?}",
            map.keys().collect::<Vec<_>>()
        );
    }

    /// ENOTSUP, as the system answers an exclusive rename on a volume without one.
    #[cfg(target_os = "macos")]
    const ENOTSUP: std::ffi::c_int = 45;
    #[cfg(target_os = "linux")]
    const ENOTSUP: std::ffi::c_int = 95;

    #[test]
    fn a_new_note_on_a_volume_without_exclusive_rename_is_refused() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = Vault::open(dir.path()).expect("open vault");
        safe_save::fault::fail_next(safe_save::fault::Point::Publish, ENOTSUP);

        let result = import_notes(
            &vault,
            &[raw_note("nx-1", "Nova", "", "<p>Texto</p>")],
            ImportOptions::default(),
        );
        assert!(
            matches!(
                &result,
                Err(ImportError::Note { reason, .. })
                    if reason == "o volume não permite criar o arquivo sem arriscar substituir outro"
            ),
            "not the create-only refusal: {:?}",
            result.as_ref().map(|_| ())
        );
        assert!(!dir.path().join("Nova.md").exists());
    }

    /// EIO, the same on macOS and Linux.
    const EIO: std::ffi::c_int = 5;

    /// V9-2: a note's new folder is synced into its parent; when that sync fails the note is
    /// written all the same and counted as unconfirmed, as a note whose own folder sync failed.
    #[test]
    fn a_new_folder_the_system_did_not_confirm_makes_its_note_a_warning() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = Vault::open(dir.path()).expect("open vault");
        safe_save::fault::fail_next(safe_save::fault::Point::ParentSync, EIO);

        let report = import_notes(
            &vault,
            &[raw_note("pf-1", "Nota", "Trabalho", "<p>Texto</p>")],
            ImportOptions::default(),
        )
        .expect("the import writes the note");
        assert_eq!(notes_on_disk(dir.path()), ["Trabalho/Nota.md"]);
        assert_eq!(
            report.warnings, 1,
            "a note in an unconfirmed new folder was reported as durable"
        );
    }

    /// A new folder whose sync into its parent failed stays unconfirmed for the rest of the run:
    /// every later note written into it syncs the parent again and is a warning while that sync
    /// still fails, and confirmed once it succeeds.
    #[test]
    fn a_new_folder_stays_unconfirmed_for_every_note_until_its_sync_succeeds() {
        let notes = [
            raw_note("pf-1", "Um", "Trabalho", "<p>Um</p>"),
            raw_note("pf-2", "Dois", "Trabalho", "<p>Dois</p>"),
            raw_note("pf-3", "Tres", "Trabalho", "<p>Tres</p>"),
        ];
        for (failures, warnings) in [(3, 3), (2, 2), (1, 1)] {
            let dir = tempfile::tempdir().expect("tempdir");
            let vault = Vault::open(dir.path()).expect("open vault");
            safe_save::fault::fail_next_times(safe_save::fault::Point::ParentSync, EIO, failures);
            let report =
                import_notes(&vault, &notes, ImportOptions::default()).expect("the import writes");
            safe_save::fault::fail_next_times(safe_save::fault::Point::ParentSync, EIO, 0);
            assert_eq!(notes_on_disk(dir.path()).len(), 3);
            assert_eq!(
                report.warnings, warnings,
                "{failures} failed syncs of the new folder"
            );
        }
    }

    /// The exclusion list goes out before any note, and is confirmed durable first: when its
    /// folder's sync fails, no note is written, so a power cut can never leave a flagged note on
    /// disk with the older list (Residual 35). The list that was written stays.
    #[test]
    fn an_unconfirmed_exclusion_list_stops_the_import_before_any_note() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = Vault::open(dir.path()).expect("open vault");
        let secret = raw_note("sec-1", "Chaves", "Trabalho", &secret_body());
        safe_save::fault::fail_next(safe_save::fault::Point::FolderSync, EIO);

        let result = import_notes(&vault, &[secret], ImportOptions::default());
        assert!(
            matches!(&result, Err(ImportError::Meta(MetaError::Unsynced { .. }))),
            "not the unconfirmed list's refusal: {:?}",
            result.as_ref().map(|_| ())
        );
        assert!(
            notes_on_disk(dir.path()).is_empty(),
            "a note went out before its exclusion was durable: {:?}",
            notes_on_disk(dir.path())
        );
        assert!(
            PathList::agent_exclude_checked(dir.path())
                .expect("exclude list")
                .contains("Trabalho/Chaves.md"),
            "the written list is kept"
        );
    }

    /// A note the list already excludes (here by its folder) adds nothing to the list, but that
    /// list may be one a plain save wrote and the system never confirmed: it is confirmed durable
    /// before the note goes out, and an unconfirmed one stops the run before any note.
    #[test]
    fn an_unchanged_list_that_excludes_a_note_is_confirmed_before_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = Vault::open(dir.path()).expect("open vault");
        let mut list = PathList::agent_exclude_checked(dir.path()).expect("list");
        list.set("Trabalho", true);
        list.save(dir.path()).expect("plain save");
        safe_save::fault::fail_next(safe_save::fault::Point::FolderSync, EIO);

        let result = import_notes(
            &vault,
            &[raw_note("ex-1", "Plano", "Trabalho", "<p>Texto</p>")],
            ImportOptions::default(),
        );
        assert!(
            matches!(&result, Err(ImportError::Meta(MetaError::Unsynced { .. }))),
            "a note went out under an unconfirmed list: {:?}",
            result.as_ref().map(|_| ())
        );
        assert!(notes_on_disk(dir.path()).is_empty());
    }

    /// A snapshot leaves out every note under an excluded folder. A note Notas moved out of
    /// that folder must reach its new place excluded, as a move in the library does.
    #[test]
    fn a_note_moved_out_of_an_excluded_folder_stays_excluded() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = Vault::open(dir.path()).expect("open vault");
        let mut note = raw_note("moved-1", "Diario", "Segredos", "<p>Particular</p>");
        import_notes(
            &vault,
            std::slice::from_ref(&note),
            ImportOptions::default(),
        )
        .expect("first import");
        assert!(dir.path().join("Segredos/Diario.md").exists());
        let mut exclude = PathList::agent_exclude_checked(dir.path()).expect("exclude list");
        exclude.set("Segredos", true);
        exclude
            .save(dir.path())
            .expect("the user excludes the folder");

        note.folder = String::new();
        note.modified_ms += 1_000;
        import_notes(&vault, &[note], ImportOptions::default()).expect("second import");

        assert!(dir.path().join("Diario.md").exists());
        let exclude = PathList::agent_exclude_checked(dir.path()).expect("exclude list");
        assert!(
            exclude.contains("Diario.md"),
            "the note left its excluded folder unexcluded: {:?}",
            exclude.paths().collect::<Vec<_>>()
        );
    }

    #[cfg(unix)]
    #[test]
    fn import_hardens_meta_folder_and_map_permissions() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = tempfile::tempdir().expect("tempdir");
        let vault = Vault::open(dir.path()).expect("open vault");
        let notes = vec![raw_note("perm-1", "Nota", "", "<p>Conteúdo</p>")];
        import_notes(&vault, &notes, ImportOptions::default()).expect("import");

        let meta = dir.path().join(META_FOLDER);
        let map = meta.join(IMPORT_MAP_FILE);
        assert_eq!(
            fs::metadata(&meta).expect("meta").permissions().mode() & 0o777,
            0o700,
            ".agentnotes must be owner-only"
        );
        assert_eq!(
            fs::metadata(&map).expect("map").permissions().mode() & 0o777,
            0o600,
            "import-map.json must be owner-only"
        );

        fs::set_permissions(&meta, fs::Permissions::from_mode(0o755)).expect("loosen");
        import_notes(&vault, &notes, ImportOptions { dry_run: true }).expect("dry run");
        assert_eq!(
            fs::metadata(&meta).expect("meta").permissions().mode() & 0o777,
            0o755,
            "a dry run must not mutate existing .agentnotes permissions"
        );
        import_notes(&vault, &notes, ImportOptions::default()).expect("real import");
        assert_eq!(
            fs::metadata(&meta).expect("meta").permissions().mode() & 0o777,
            0o700,
            "a real import narrows a permissive .agentnotes to owner-only"
        );
    }

    #[test]
    fn case_variant_folders_in_same_batch_remain_idempotent_on_reimport() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = Vault::open(dir.path()).expect("open vault");
        let notes = vec![
            raw_note("id-0", "T0_a", "trash ", "<p>Um</p>"),
            raw_note("id-1", "T1_b", "TrAsH", "<p>Dois</p>"),
        ];
        let first = import_notes(&vault, &notes, ImportOptions::default()).expect("first import");
        assert_eq!(first.written, 2);

        let second = import_notes(&vault, &notes, ImportOptions::default()).expect("second import");
        assert_eq!(second.written, 0);
        assert_eq!(second.updated, 0);
        assert_eq!(second.conflicts, 0);
        assert_eq!(second.unchanged, 2);
    }

    #[cfg(unix)]
    #[test]
    fn disk_spelling_never_descends_into_symlinked_folder() {
        use std::os::unix::fs::symlink;

        let vault = tempfile::tempdir().expect("vault");
        let outside = tempfile::tempdir().expect("outside");
        fs::create_dir(outside.path().join("SubReal")).expect("sub");
        symlink(outside.path(), vault.path().join("Linked")).expect("ln -s");

        let mut cache = HashMap::new();
        // Must not follow `Linked` outside the vault to discover `SubReal`'s case spelling.
        let spelled = disk_spelling(vault.path(), "Linked/subreal", &mut cache).expect("spell");
        assert_eq!(spelled, "Linked/subreal");
    }
}
