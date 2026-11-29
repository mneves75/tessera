//! Apple Notes importer (plan U14, R11, KTD12): macOS JXA extraction, HTML-to-Markdown
//! conversion, idempotent vault writing via `.agentnotes/import-map.json`, and automatic secret
//! exclusion via `.agentnotes/agent-exclude.json`.

pub mod html;

use std::collections::{BTreeMap, HashSet};
use std::ffi::OsStr;
use std::fmt::{self, Write as _};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use safe_save::Folder;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use unicode_normalization::UnicodeNormalization as _;

use crate::{MAX_NAME_BYTES, MetaError, PathList, Vault, check_name, scan_secrets};

pub use html::{ConvertedNote, ExtractedImage, html_to_markdown};

const META_FOLDER: &str = ".agentnotes";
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
}

impl SkipCounts {
    pub fn total(&self) -> usize {
        self.locked + self.recently_deleted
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
    pub skipped: SkipCounts,
    pub flagged_secrets: usize,
    pub images_written: usize,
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
            "  total={}, gravadas={}, atualizadas={}, inalteradas={}, imagens={}, segredos={}",
            self.total,
            self.written,
            self.updated,
            self.unchanged,
            self.images_written,
            self.flagged_secrets
        );
        let _ = writeln!(
            out,
            "  ignoradas: bloqueadas={}, apagadas_recentemente={}",
            self.skipped.locked, self.skipped.recently_deleted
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
    #[error("erro ao gravar arquivo: {0}")]
    Save(#[from] safe_save::SaveError),
    #[error("erro de E/S em “{}”: {reason}", path.display())]
    Io { path: PathBuf, reason: String },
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
    const trash = (lower === 'recently deleted' || lower === 'apagadas recentemente');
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
        locked: false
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
    if (!locked) {
      if (bodies !== null) {
        bodyHtml = String(bodies[i] || '');
      } else {
        try {
          bodyHtml = String(notes[i].body() || '');
        } catch (e) {
          bodyHtml = '';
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
      locked: locked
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
        let stderr = String::from_utf8_lossy(&folders_out.stderr);
        return Err(ImportError::Osascript(stderr.trim().to_owned()));
    }
    let folders: Vec<JxaFolder> = serde_json::from_slice(&folders_out.stdout)
        .map_err(|err| ImportError::InvalidPayload(err.to_string()))?;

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
            let stderr = String::from_utf8_lossy(&batch_out.stderr);
            return Err(ImportError::Osascript(stderr.trim().to_owned()));
        }
        let mut batch: Vec<RawAppleNote> = serde_json::from_slice(&batch_out.stdout)
            .map_err(|err| ImportError::InvalidPayload(err.to_string()))?;
        all_notes.append(&mut batch);
    }

    Ok(all_notes)
}

/// Returns [`ImportError::UnsupportedPlatform`] on non-macOS systems.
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
pub fn import_notes(
    vault: &Vault,
    notes: &[RawAppleNote],
    options: ImportOptions,
) -> Result<ImportReport, ImportError> {
    let root = vault.root();
    let mut import_map = load_import_map(root)?;
    let mut agent_exclude = PathList::agent_exclude_checked(root)?;

    let mut report = ImportReport {
        dry_run: options.dry_run,
        total: notes.len(),
        ..ImportReport::default()
    };

    struct Prepared<'a> {
        raw: &'a RawAppleNote,
        folder: String,
        stem: String,
        kept_rel_path: Option<String>,
    }

    let mut active: Vec<Prepared<'_>> = Vec::with_capacity(notes.len());
    let mut seen_ids: HashSet<&str> = HashSet::new();
    let mut used_paths: HashSet<String> = HashSet::new();

    for raw in notes {
        if raw.locked {
            report.skipped.locked += 1;
            continue;
        }
        if is_recently_deleted(&raw.folder) {
            report.skipped.recently_deleted += 1;
            continue;
        }
        if !seen_ids.insert(raw.id.as_str()) {
            continue;
        }

        let folder = sanitize_folder_path(&raw.folder);
        let stem = sanitize_title_stem(&raw.title);
        let kept_rel_path = import_map.get(&raw.id).and_then(|entry| {
            if path_matches_folder_and_stem(&entry.rel_path, &folder, &stem)
                && !has_symlink_component(root, &entry.rel_path)
            {
                used_paths.insert(entry.rel_path.to_ascii_lowercase());
                Some(entry.rel_path.clone())
            } else {
                None
            }
        });

        active.push(Prepared {
            raw,
            folder,
            stem,
            kept_rel_path,
        });
    }

    // Reserve paths already owned by other previously-imported notes still on disk.
    for entry in import_map.values() {
        let lower = entry.rel_path.to_ascii_lowercase();
        if !used_paths.contains(&lower) && file_exists_no_symlink(&root.join(&entry.rel_path)) {
            used_paths.insert(lower);
        }
    }

    let mut planned_images: HashSet<String> = HashSet::new();
    let mut map_changed = false;
    let mut exclude_changed = false;

    for item in active {
        let rel_path = match item.kept_rel_path {
            Some(existing) => existing,
            None => allocate_rel_path(root, &item.folder, &item.stem, &mut used_paths),
        };

        let converted = html_to_markdown(&item.raw.body_html, &item.folder);
        let content_sha256 = sha256_hex(converted.markdown.as_bytes());
        report.content_hashes.push(content_sha256.clone());
        *report.folder_counts.entry(item.folder.clone()).or_insert(0) += 1;

        if !scan_secrets(&converted.markdown).is_empty() {
            report.flagged_secrets += 1;
            if agent_exclude.set(&rel_path, true) {
                exclude_changed = true;
            }
        }

        for image in &converted.images {
            if planned_images.insert(image.rel_path.clone())
                && !file_exists_no_symlink(&root.join(&image.rel_path))
            {
                report.images_written += 1;
                if !options.dry_run {
                    write_vault_file(root, &image.rel_path, &image.bytes)?;
                }
            }
        }

        let prev = import_map.get(&item.raw.id);
        let unchanged = prev.is_some_and(|entry| {
            entry.rel_path == rel_path
                && entry.content_sha256 == content_sha256
                && entry.created_ms == item.raw.created_ms
                && entry.modified_ms == item.raw.modified_ms
                && file_exists_no_symlink(&root.join(&rel_path))
        });

        if unchanged {
            report.unchanged += 1;
            continue;
        }

        if let Some(prev_entry) = prev {
            if prev_entry.rel_path != rel_path
                && agent_exclude.rename(&prev_entry.rel_path, &rel_path)
            {
                exclude_changed = true;
            }
            report.updated += 1;
        } else {
            report.written += 1;
        }

        if !options.dry_run {
            write_vault_file(root, &rel_path, converted.markdown.as_bytes())?;
            set_modified_ms(&root.join(&rel_path), item.raw.modified_ms)?;
            import_map.insert(
                item.raw.id.clone(),
                ImportMapEntry {
                    rel_path,
                    content_sha256,
                    created_ms: item.raw.created_ms,
                    modified_ms: item.raw.modified_ms,
                },
            );
            map_changed = true;
        }
    }

    if !options.dry_run {
        if map_changed {
            save_import_map(root, &import_map)?;
        }
        if exclude_changed {
            agent_exclude.save(root)?;
        }
    }

    Ok(report)
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn is_recently_deleted(folder: &str) -> bool {
    folder.replace('\\', "/").split('/').any(|seg| {
        let trimmed = seg.trim();
        trimmed.eq_ignore_ascii_case("recently deleted")
            || trimmed.eq_ignore_ascii_case("apagadas recentemente")
    })
}

fn sanitize_title_stem(raw: &str) -> String {
    let nfc: String = raw.nfc().collect();
    let mut clean = String::with_capacity(nfc.len());
    for ch in nfc.chars() {
        if ch == '\0' || ch.is_control() {
            continue;
        }
        if matches!(ch, '/' | '\\' | ':') {
            clean.push('-');
        } else {
            clean.push(ch);
        }
    }
    let trimmed = clean.trim().trim_start_matches(['.', ' ']).trim_end();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        FALLBACK_TITLE.to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn sanitize_folder_path(raw: &str) -> String {
    let normalized = raw.replace('\\', "/");
    let mut parts: Vec<String> = Vec::new();
    for segment in normalized.split('/') {
        let nfc: String = segment.nfc().collect();
        let mut clean = String::with_capacity(nfc.len());
        for ch in nfc.chars() {
            if ch == '\0' || ch.is_control() {
                continue;
            }
            if ch == ':' {
                clean.push('-');
            } else {
                clean.push(ch);
            }
        }
        let trimmed = clean.trim().trim_start_matches(['.', ' ']).trim_end();
        if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
            continue;
        }
        let safe_seg =
            if trimmed == "i" || trimmed == "files" || (parts.is_empty() && trimmed == "Trash") {
                format!("{trimmed} (Pasta)")
            } else {
                trimmed.to_owned()
            };
        let bounded = truncate_utf8(&safe_seg, MAX_NAME_BYTES).trim_end();
        if !bounded.is_empty() && check_name(bounded).is_ok() {
            parts.push(bounded.to_owned());
        }
    }
    parts.join("/")
}

fn truncate_utf8(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn candidate_filename(stem: &str, suffix: &str) -> String {
    let max_stem = MAX_NAME_BYTES.saturating_sub(suffix.len() + ".md".len());
    let truncated = truncate_utf8(stem, max_stem).trim_end();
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

fn path_matches_folder_and_stem(rel_path: &str, folder: &str, stem: &str) -> bool {
    let (existing_folder, existing_name) = rel_path.rsplit_once('/').unwrap_or(("", rel_path));
    if existing_folder != folder {
        return false;
    }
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
) -> String {
    let mut attempt = 1usize;
    loop {
        let suffix = if attempt == 1 {
            String::new()
        } else {
            format!(" ({attempt})")
        };
        let name = candidate_filename(stem, &suffix);
        let candidate = join_rel(folder, &name);
        let lower = candidate.to_ascii_lowercase();
        let disk_free = matches!(
            fs::symlink_metadata(root.join(&candidate)),
            Err(err) if err.kind() == io::ErrorKind::NotFound
        );
        if !used_paths.contains(&lower) && disk_free {
            used_paths.insert(lower);
            return candidate;
        }
        attempt += 1;
    }
}

fn load_import_map(root: &Path) -> Result<BTreeMap<String, ImportMapEntry>, ImportError> {
    let meta_path = root.join(META_FOLDER);
    if is_missing(&meta_path) {
        return Ok(BTreeMap::new());
    }
    let map_path = meta_path.join(IMPORT_MAP_FILE);
    let unreadable = |reason: String| MetaError::Unreadable {
        path: map_path.clone(),
        reason,
    };
    let meta = Folder::open(root)?
        .real_sub_folder(OsStr::new(META_FOLDER))?
        .ok_or_else(|| unreadable("“.agentnotes” é um link".to_owned()))?;
    let name = OsStr::new(IMPORT_MAP_FILE);
    let bytes = match meta.read_at_most(name, MAP_READ_LIMIT) {
        Ok((bytes, _)) => bytes,
        Err(_) if is_missing(&meta.path().join(name)) => return Ok(BTreeMap::new()),
        Err(err) => return Err(ImportError::Meta(err.into())),
    };
    let map: BTreeMap<String, ImportMapEntry> =
        serde_json::from_slice(&bytes).map_err(|err| unreadable(err.to_string()))?;
    Ok(map)
}

fn save_import_map(root: &Path, map: &BTreeMap<String, ImportMapEntry>) -> Result<(), ImportError> {
    ensure_real_dir(root, META_FOLDER)?;
    let mut bytes = serde_json::to_vec_pretty(map)
        .map_err(|err| ImportError::InvalidPayload(err.to_string()))?;
    bytes.push(b'\n');
    let rel = format!("{META_FOLDER}/{IMPORT_MAP_FILE}");
    write_vault_file(root, &rel, &bytes)
}

fn ensure_real_dir(root: &Path, rel_dir: &str) -> Result<(), ImportError> {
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
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => {
                return Err(ImportError::Folder {
                    path: current,
                    reason: "não é uma pasta".to_owned(),
                });
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                fs::create_dir(&current).map_err(|err| ImportError::Folder {
                    path: current.clone(),
                    reason: err.to_string(),
                })?;
            }
            Err(err) => {
                return Err(ImportError::Folder {
                    path: current,
                    reason: err.to_string(),
                });
            }
        }
    }
    Ok(())
}

fn write_vault_file(root: &Path, rel_path: &str, bytes: &[u8]) -> Result<(), ImportError> {
    if let Some((parent, _)) = rel_path.rsplit_once('/') {
        ensure_real_dir(root, parent)?;
    }
    let full_path = root.join(rel_path);
    match fs::symlink_metadata(&full_path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err(ImportError::Io {
                path: full_path,
                reason: "destino é um link simbólico".to_owned(),
            });
        }
        Ok(meta) if !meta.is_file() => {
            return Err(ImportError::Io {
                path: full_path,
                reason: "destino não é um arquivo".to_owned(),
            });
        }
        Ok(_) => {}
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => {
            return Err(ImportError::Io {
                path: full_path,
                reason: err.to_string(),
            });
        }
    }
    let binding = safe_save::FileBinding::destination(&full_path)?;
    safe_save::write_atomically(&full_path, bytes, &binding)?;
    Ok(())
}

fn set_modified_ms(path: &Path, modified_ms: i64) -> Result<(), ImportError> {
    let meta = fs::symlink_metadata(path).map_err(|err| ImportError::Io {
        path: path.to_path_buf(),
        reason: err.to_string(),
    })?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(ImportError::Io {
            path: path.to_path_buf(),
            reason: "não é um arquivo regular".to_owned(),
        });
    }
    let time = ms_to_system_time(modified_ms);
    let file = fs::File::options()
        .write(true)
        .open(path)
        .map_err(|err| ImportError::Io {
            path: path.to_path_buf(),
            reason: err.to_string(),
        })?;
    file.set_times(fs::FileTimes::new().set_modified(time))
        .map_err(|err| ImportError::Io {
            path: path.to_path_buf(),
            reason: err.to_string(),
        })?;
    Ok(())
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

fn is_missing(path: &Path) -> bool {
    matches!(fs::symlink_metadata(path), Err(err) if err.kind() == io::ErrorKind::NotFound)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw_note(id: &str, title: &str, folder: &str, body_html: &str) -> RawAppleNote {
        RawAppleNote {
            id: id.to_owned(),
            title: title.to_owned(),
            folder: folder.to_owned(),
            body_html: body_html.to_owned(),
            created_ms: 1_700_000_000_000,
            modified_ms: 1_700_000_123_000,
            locked: false,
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
        let trash_en = raw_note("t-1", "Apagada EN", "Recently Deleted", "<p>Lixo</p>");
        let trash_pt = raw_note(
            "t-2",
            "Apagada PT",
            "Apagadas Recentemente/Sub",
            "<p>Lixo PT</p>",
        );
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
}
