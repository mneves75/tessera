//! Panic-safe, length-delimited C ABI bridging `notes_core` and `safe_save` for the native
//! SwiftUI `AgentNotesIOS` iOS/iPadOS application. Never depends on Zed or GPUI.

use std::collections::{BTreeSet, HashMap};
use std::ffi::{CString, OsStr, c_char};
use std::fs;
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::slice;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use notes_core::{
    DEFAULT_CAP, Index, NOTE_READ_LIMIT, NoteMove, PathList, SecretFinding, SecretKind, Skipped,
    Vault, Versions, WikiLink, check_name, is_asset_folder, is_trash_folder, parse_wikilinks,
    rewrite_links, scan_secrets,
};
use pulldown_cmark::{Event, HeadingLevel, Parser, Tag, TagEnd};
use safe_save::{
    FileBinding, Folder, RenameTarget, SaveError, is_disallowed_path_char, trash_bound_into, within,
};
use serde::Serialize;

const NOTE_EXTENSIONS: [&str; 3] = ["md", "markdown", "txt"];
const TRASH_FOLDER: &str = "Trash";
const BOM: char = '\u{feff}';
const MAX_PREVIEW_SNIPPET_CHARS: usize = 160;

/// The note as it was opened or last saved: its `safe_save::FileBinding`, and whether its text
/// follows a byte order mark, which the app never sees and a save writes again.
pub struct AgentNotesBoundFile {
    file: FileBinding,
    bom: bool,
}

#[derive(Serialize)]
struct ErrorResponse {
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    conflict: Option<bool>,
    error: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct NoteSummaryJson {
    path: String,
    title: String,
    folder: String,
    modified_unix_ms: u64,
    created_unix_ms: Option<u64>,
    size: u64,
    pinned: bool,
    excluded: bool,
    has_secrets: bool,
    snippet: String,
}

#[derive(Serialize)]
struct FolderCountJson {
    path: String,
    count: usize,
}

#[derive(Serialize)]
struct SkippedJson {
    path: String,
    reason: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ScanVaultResponse {
    ok: bool,
    notes: Vec<NoteSummaryJson>,
    folders: Vec<FolderCountJson>,
    skipped: Vec<SkippedJson>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct WikiLinkJson {
    target: String,
    heading: Option<String>,
    alias: Option<String>,
    resolved_path: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct BacklinkJson {
    path: String,
    title: String,
    folder: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SecretFindingJson {
    kind: &'static str,
    label: &'static str,
    line: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct HeadingJson {
    level: u8,
    text: String,
    line: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct NoteStatsJson {
    lines: usize,
    words: usize,
    chars: usize,
    reading_minutes: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ReadNoteResponse {
    ok: bool,
    path: String,
    title: String,
    folder: String,
    text: String,
    pinned: bool,
    excluded: bool,
    wikilinks: Vec<WikiLinkJson>,
    backlinks: Vec<BacklinkJson>,
    secrets: Vec<SecretFindingJson>,
    headings: Vec<HeadingJson>,
    stats: NoteStatsJson,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SaveNoteResponse {
    ok: bool,
    saved_bytes: usize,
    version_recorded: bool,
    wikilinks: Vec<WikiLinkJson>,
    secrets: Vec<SecretFindingJson>,
    headings: Vec<HeadingJson>,
    stats: NoteStatsJson,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CreateNoteResponse {
    ok: bool,
    path: String,
    title: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RenameNoteResponse {
    ok: bool,
    path: String,
    title: String,
    rewritten_notes: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct InspectResponse {
    ok: bool,
    wikilinks: Vec<WikiLinkJson>,
    secrets: Vec<SecretFindingJson>,
    headings: Vec<HeadingJson>,
    stats: NoteStatsJson,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct VersionJson {
    saved_unix_ms: u64,
    bytes: u64,
    path: String,
}

#[derive(Serialize)]
struct ListVersionsResponse {
    ok: bool,
    versions: Vec<VersionJson>,
}

#[derive(Serialize)]
struct ReadVersionResponse {
    ok: bool,
    text: String,
}

#[derive(Serialize)]
struct OkResponse {
    ok: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SeedResponse {
    ok: bool,
    created_notes: usize,
}

fn to_c_json<T: Serialize>(value: &T) -> *mut c_char {
    let Ok(json) = serde_json::to_string(value) else {
        return std::ptr::null_mut();
    };
    match CString::new(json) {
        Ok(cstr) => cstr.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

fn error_json(message: impl Into<String>) -> *mut c_char {
    to_c_json(&ErrorResponse {
        ok: false,
        conflict: None,
        error: message.into(),
    })
}

fn conflict_error_json(message: impl Into<String>, conflict: bool) -> *mut c_char {
    to_c_json(&ErrorResponse {
        ok: false,
        conflict: Some(conflict),
        error: message.into(),
    })
}

fn ffi_entry(f: impl FnOnce() -> *mut c_char) -> *mut c_char {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(ptr) => ptr,
        Err(_) => error_json("Erro interno inesperado no núcleo do cofre."),
    }
}

/// # Safety
/// Caller must pass a valid buffer of `len` bytes, or `len == 0` with `ptr == NULL`.
unsafe fn read_utf8_arg(ptr: *const u8, len: usize, label: &str) -> Result<String, String> {
    if len == 0 {
        return Ok(String::new());
    }
    if len > isize::MAX as usize {
        return Err(format!("{label}: tamanho inválido."));
    }
    if ptr.is_null() {
        return Err(format!("{label}: ponteiro nulo."));
    }
    // SAFETY: Caller guarantees `ptr` is valid for `len` bytes and `len <= isize::MAX`.
    let bytes = unsafe { slice::from_raw_parts(ptr, len) };
    std::str::from_utf8(bytes)
        .map(str::to_owned)
        .map_err(|_| format!("{label}: texto não é UTF-8 válido."))
}

fn validate_root_dir<'a>(raw: &'a str, label: &str) -> Result<&'a Path, String> {
    if raw.trim().is_empty() || raw.contains('\0') {
        return Err(format!("{label} não pode ser vazio."));
    }
    Ok(Path::new(raw))
}

fn reject_disallowed_chars(name: &str) -> Result<(), String> {
    if name.chars().any(is_disallowed_path_char) {
        return Err("Nome contém caracteres não permitidos.".to_owned());
    }
    Ok(())
}

fn unix_ms(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

fn validate_rel_path(rel_path: &str) -> Result<(), String> {
    if rel_path.is_empty() || rel_path.contains('\0') {
        return Err("Caminho da nota inválido.".to_owned());
    }
    if rel_path.starts_with('/') || rel_path.ends_with('/') {
        return Err("Caminho da nota deve ser relativo ao cofre.".to_owned());
    }
    let parts: Vec<&str> = rel_path.split('/').collect();
    for (idx, part) in parts.iter().enumerate() {
        reject_disallowed_chars(part)?;
        check_name(part).map_err(|e| e.to_string())?;
        if part.starts_with('.') {
            return Err("Arquivos ou pastas ocultas não podem ser editados.".to_owned());
        }
        let is_last = idx + 1 == parts.len();
        if idx == 0 && is_trash_folder(part) {
            return Err("Notas na Lixeira são somente leitura.".to_owned());
        }
        if !is_last && matches!(*part, "i" | "files") {
            return Err("Pastas de anexos não são notas.".to_owned());
        }
        if is_last && !has_note_extension(part) {
            return Err("Extensão de nota não suportada (use .md, .markdown ou .txt).".to_owned());
        }
    }
    Ok(())
}

fn validate_rel_folder(rel_folder: &str) -> Result<String, String> {
    if rel_folder.starts_with('/') {
        return Err("Pasta deve ser relativa ao cofre.".to_owned());
    }
    let trimmed = rel_folder.trim_end_matches('/');
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    if trimmed.contains('\0') {
        return Err("Nome de pasta inválido.".to_owned());
    }
    let parts: Vec<&str> = trimmed.split('/').collect();
    for (idx, part) in parts.iter().enumerate() {
        reject_disallowed_chars(part)?;
        check_name(part).map_err(|e| e.to_string())?;
        if part.starts_with('.') {
            return Err("Pastas ocultas não são permitidas.".to_owned());
        }
        if idx == 0 && is_trash_folder(part) {
            return Err("A pasta Trash é reservada para a Lixeira.".to_owned());
        }
        if is_asset_folder(part) {
            return Err("Pastas de anexos são reservadas.".to_owned());
        }
    }
    Ok(trimmed.to_owned())
}

fn has_note_extension(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(stem, ext)| {
        !stem.is_empty()
            && NOTE_EXTENSIONS
                .iter()
                .any(|known| known.eq_ignore_ascii_case(ext))
    })
}

fn ensure_real_vault_root(root_path: &Path, create_missing: bool) -> Result<(), String> {
    match fs::symlink_metadata(root_path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err("A pasta do cofre não pode ser um atalho simbólico.".to_owned());
        }
        Ok(meta) if !meta.file_type().is_dir() => {
            return Err("O caminho do cofre não é uma pasta.".to_owned());
        }
        Ok(_) => return Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound && create_missing => {}
        Err(err) => return Err(format!("Falha ao verificar pasta do cofre: {err}")),
    }
    fs::create_dir_all(root_path).map_err(|err| format!("Falha ao preparar cofre: {err}"))?;
    match fs::symlink_metadata(root_path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            Err("A pasta do cofre não pode ser um atalho simbólico.".to_owned())
        }
        Ok(meta) if meta.file_type().is_dir() => Ok(()),
        Ok(_) => Err("O caminho do cofre não é uma pasta.".to_owned()),
        Err(err) => Err(format!("Falha ao verificar pasta do cofre: {err}")),
    }
}

/// Opens `rel_folder` inside `root_path` segment-by-segment with `O_NOFOLLOW`, optionally
/// creating missing intermediate directories without following symlinks.
fn open_vault_folder(
    root_path: &Path,
    rel_folder: &str,
    create_missing: bool,
) -> Result<Arc<Folder>, String> {
    ensure_real_vault_root(root_path, create_missing)?;
    let trimmed = rel_folder.trim_matches('/');
    if create_missing && !trimmed.is_empty() {
        within::create_dir_all(&[root_path], &root_path.join(trimmed))
            .map_err(|err| format!("Falha ao criar pasta: {err}"))?;
    }
    let mut current = Folder::open(root_path).map_err(|err| err.to_string())?;
    for segment in trimmed.split('/').filter(|part| !part.is_empty()) {
        current = match current.real_sub_folder(OsStr::new(segment)) {
            Ok(Some(next)) => next,
            Ok(None) => {
                return Err("Atalhos simbólicos dentro do cofre não são seguidos.".to_owned());
            }
            Err(err) => return Err(err.to_string()),
        };
    }
    Ok(current)
}

fn read_note_in_vault(
    root_path: &Path,
    rel_path: &str,
) -> Result<(String, AgentNotesBoundFile), String> {
    let (parent_rel, file_name) = rel_path.rsplit_once('/').unwrap_or(("", rel_path));
    let folder = open_vault_folder(root_path, parent_rel, false)?;
    let (bytes, binding) = folder
        .read_at_most(OsStr::new(file_name), NOTE_READ_LIMIT)
        .map_err(|e| e.to_string())?;
    let mut text = String::from_utf8(bytes)
        .map_err(|_| "A nota contém bytes inválidos em UTF-8.".to_owned())?;
    let bom = text.starts_with(BOM);
    if bom {
        text.drain(..BOM.len_utf8());
    }
    Ok((text, AgentNotesBoundFile { file: binding, bom }))
}

fn extract_snippet(text: &str) -> String {
    let mut out = String::with_capacity(MAX_PREVIEW_SNIPPET_CHARS * 2);
    let mut char_count = 0usize;
    for raw_line in text.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with("```") {
            continue;
        }
        let cleaned = trimmed
            .trim_start_matches('#')
            .trim_start_matches('>')
            .trim_start_matches(['-', '*', '+'])
            .trim();
        if cleaned.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
            char_count += 1;
        }
        let remaining = MAX_PREVIEW_SNIPPET_CHARS.saturating_sub(char_count);
        let mut iter = cleaned.chars();
        for ch in iter.by_ref().take(remaining) {
            out.push(ch);
            char_count += 1;
        }
        if iter.next().is_some() {
            out.pop();
            out.push('…');
            return out;
        }
        if char_count >= MAX_PREVIEW_SNIPPET_CHARS {
            return out;
        }
    }
    out
}

fn secret_kind_info(kind: SecretKind) -> (&'static str, &'static str) {
    match kind {
        SecretKind::ApiKey => ("api_key", "Chave de API (sk-…)"),
        SecretKind::AwsAccessKey => ("aws_access_key", "Chave de acesso AWS"),
        SecretKind::GitHubToken => ("github_token", "Token do GitHub"),
        SecretKind::PrivateKey => ("private_key", "Chave privada PEM"),
        SecretKind::Jwt => ("jwt", "Token JWT"),
        SecretKind::Credential => ("credential", "Senha ou credencial"),
    }
}

fn map_secrets(findings: &[SecretFinding]) -> Vec<SecretFindingJson> {
    findings
        .iter()
        .map(|f| {
            let (kind, label) = secret_kind_info(f.kind);
            SecretFindingJson {
                kind,
                label,
                line: f.line,
            }
        })
        .collect()
}

/// The links in `body`, each with the note it names in the vault at `root_path`. Runs after every
/// autosave and while the user types, so it goes by the names on disk and reads no note.
fn wikilinks_in(body: &str, root_path: &Path) -> Vec<WikiLinkJson> {
    let links = parse_wikilinks(body);
    let resolved = Vault::open(root_path)
        .and_then(|vault| vault.resolve_links(&links))
        .unwrap_or_default();
    map_wikilinks(links, resolved)
}

fn map_wikilinks(links: Vec<WikiLink>, resolved: Vec<Option<String>>) -> Vec<WikiLinkJson> {
    links
        .into_iter()
        .zip(resolved.into_iter().chain(std::iter::repeat(None)))
        .map(|(link, resolved_path)| WikiLinkJson {
            target: link.target,
            heading: link.heading,
            alias: link.alias,
            resolved_path,
        })
        .collect()
}

fn heading_level_u8(level: HeadingLevel) -> u8 {
    match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

fn extract_headings(text: &str) -> Vec<HeadingJson> {
    let bytes = text.as_bytes();
    let mut last_offset = 0usize;
    let mut line_cursor = 1usize;
    let mut headings = Vec::new();
    let parser = Parser::new(text).into_offset_iter();
    let mut current_level: Option<u8> = None;
    let mut current_line: usize = 1;
    let mut current_text = String::new();

    for (event, range) in parser {
        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                let clamped = range.start.min(bytes.len());
                if clamped >= last_offset {
                    line_cursor += bytes[last_offset..clamped]
                        .iter()
                        .filter(|&&b| b == b'\n')
                        .count();
                } else {
                    line_cursor = bytes[..clamped].iter().filter(|&&b| b == b'\n').count() + 1;
                }
                last_offset = clamped;
                current_level = Some(heading_level_u8(level));
                current_line = line_cursor;
                current_text.clear();
            }
            Event::Text(t) | Event::Code(t) if current_level.is_some() => {
                current_text.push_str(&t);
            }
            Event::SoftBreak | Event::HardBreak if current_level.is_some() => {
                current_text.push(' ');
            }
            Event::End(TagEnd::Heading(_)) => {
                if let Some(level) = current_level.take() {
                    let trimmed = current_text.trim().to_owned();
                    if !trimmed.is_empty() {
                        headings.push(HeadingJson {
                            level,
                            text: trimmed,
                            line: current_line,
                        });
                    }
                    current_text.clear();
                }
            }
            _ => {}
        }
    }
    headings
}

fn compute_stats(text: &str) -> NoteStatsJson {
    let mut lines = 1usize;
    let mut words = 0usize;
    let mut chars = 0usize;
    let mut in_word = false;
    for ch in text.chars() {
        chars += 1;
        if ch == '\n' {
            lines += 1;
        }
        if ch.is_whitespace() {
            in_word = false;
        } else if !in_word {
            in_word = true;
            words += 1;
        }
    }
    let reading_minutes = if words == 0 { 0 } else { words.div_ceil(200) };
    NoteStatsJson {
        lines,
        words,
        chars,
        reading_minutes,
    }
}

fn collect_folders(vault_root: &Path, notes: &[&notes_core::Note]) -> Vec<FolderCountJson> {
    let mut counts: HashMap<String, usize> = HashMap::new();
    let mut all_folders: BTreeSet<String> = BTreeSet::new();

    for note in notes {
        if !note.folder.is_empty() {
            let mut prefix = String::new();
            for part in note.folder.split('/') {
                if !prefix.is_empty() {
                    prefix.push('/');
                }
                prefix.push_str(part);
                all_folders.insert(prefix.clone());
            }
            *counts.entry(note.folder.clone()).or_insert(0) += 1;
        }
    }

    // Also surface empty user folders inside the vault so freshly created folders stay visible.
    let mut pending = vec![String::new()];
    while let Some(rel) = pending.pop() {
        let dir = if rel.is_empty() {
            vault_root.to_path_buf()
        } else {
            vault_root.join(&rel)
        };
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if !ft.is_dir() || ft.is_symlink() {
                continue;
            }
            let os_name = entry.file_name();
            let Some(name) = os_name.to_str() else {
                continue;
            };
            if name.starts_with('.')
                || (rel.is_empty() && is_trash_folder(name))
                || matches!(name, "i" | "files")
            {
                continue;
            }
            let child = if rel.is_empty() {
                name.to_owned()
            } else {
                format!("{rel}/{name}")
            };
            all_folders.insert(child.clone());
            pending.push(child);
        }
    }

    all_folders
        .into_iter()
        .map(|path| FolderCountJson {
            count: counts.get(&path).copied().unwrap_or(0),
            path,
        })
        .collect()
}

fn sanitize_note_stem(raw_title: &str) -> Result<String, String> {
    let trimmed = raw_title.trim();
    let stem = trimmed
        .strip_suffix(".md")
        .or_else(|| trimmed.strip_suffix(".markdown"))
        .or_else(|| trimmed.strip_suffix(".txt"))
        .unwrap_or(trimmed)
        .trim();
    if stem.is_empty() {
        return Err("Informe um título para a nota.".to_owned());
    }
    reject_disallowed_chars(stem)?;
    check_name(stem).map_err(|e| e.to_string())?;
    check_name(&format!("{stem}.md")).map_err(|e| e.to_string())?;
    if stem.starts_with('.') {
        return Err("Nomes de notas não podem começar com ponto.".to_owned());
    }
    Ok(stem.to_owned())
}

fn note_extension(rel_path: &str) -> &str {
    rel_path
        .rsplit_once('.')
        .map_or("md", |(_, ext)| if ext.is_empty() { "md" } else { ext })
}

/// # Safety
/// Caller must pass NULL or a valid pointer returned by `agentnotes_ios_*_json` that has not yet been freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn agentnotes_ios_string_free(ptr: *mut c_char) {
    if ptr.is_null() {
        return;
    }
    // SAFETY: Caller passes back pointer previously allocated by `CString::into_raw`.
    unsafe {
        let _ = CString::from_raw(ptr);
    }
}

/// # Safety
/// Caller must pass NULL or a valid `AgentNotesBoundFile *` that has not yet been freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn agentnotes_ios_binding_free(binding: *mut AgentNotesBoundFile) {
    if binding.is_null() {
        return;
    }
    // SAFETY: Caller passes back pointer previously allocated by `Box::into_raw`.
    unsafe {
        let _ = Box::from_raw(binding);
    }
}

/// # Safety
/// Pointer/length pairs must point to readable UTF-8 buffers for their given lengths (or be NULL with length 0).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn agentnotes_ios_scan_vault_json(
    vault_root: *const u8,
    vault_root_len: usize,
    query: *const u8,
    query_len: usize,
    folder: *const u8,
    folder_len: usize,
) -> *mut c_char {
    ffi_entry(|| {
        // SAFETY: Buffers follow contract in header.
        let Ok(root_str) = (unsafe { read_utf8_arg(vault_root, vault_root_len, "vault_root") })
        else {
            return error_json("Caminho do cofre inválido.");
        };
        // SAFETY: Buffers follow contract in header.
        let Ok(query_str) = (unsafe { read_utf8_arg(query, query_len, "query") }) else {
            return error_json("Consulta de busca inválida.");
        };
        // SAFETY: Buffers follow contract in header.
        let Ok(folder_str) = (unsafe { read_utf8_arg(folder, folder_len, "folder") }) else {
            return error_json("Pasta inválida.");
        };

        let root_path = match validate_root_dir(&root_str, "Caminho do cofre") {
            Ok(path) => path,
            Err(err) => return error_json(err),
        };
        if let Err(err) = ensure_real_vault_root(root_path, true) {
            return error_json(err);
        }
        let vault = match Vault::open(root_path) {
            Ok(v) => v,
            Err(err) => return error_json(err.to_string()),
        };
        let (index, mut extras) = match Index::build_with_extra(&vault, |_, body| {
            (extract_snippet(body), !scan_secrets(body).is_empty())
        }) {
            Ok(built) => built,
            Err(err) => return error_json(err.to_string()),
        };

        let pins = PathList::pins(root_path);
        let excludes = PathList::agent_exclude(root_path);
        let coverage = excludes.coverage(root_path);
        let all_notes: Vec<&notes_core::Note> = index.notes().collect();
        let folders = collect_folders(root_path, &all_notes);

        let folder_scope = (!folder_str.trim().is_empty()).then_some(folder_str.trim());
        let hits = index.search(&query_str, folder_scope, &pins);

        let notes = hits
            .into_iter()
            .map(|note| {
                let (snippet, has_secrets) = extras.remove(&note.path).unwrap_or_default();
                NoteSummaryJson {
                    path: note.path.clone(),
                    title: note.title.clone(),
                    folder: note.folder.clone(),
                    modified_unix_ms: unix_ms(note.modified),
                    created_unix_ms: note.created.map(unix_ms),
                    size: note.size,
                    pinned: pins.contains(&note.path),
                    excluded: coverage.covers(&note.path).unwrap_or(false),
                    has_secrets,
                    snippet,
                }
            })
            .collect();

        let skipped = index
            .skipped()
            .iter()
            .map(|s: &Skipped| SkippedJson {
                path: s.path.clone(),
                reason: s.reason.to_string(),
            })
            .collect();

        to_c_json(&ScanVaultResponse {
            ok: true,
            notes,
            folders,
            skipped,
        })
    })
}

/// # Safety
/// Pointer/length pairs must be readable for their given lengths and `out_binding` must be NULL or a valid out-pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn agentnotes_ios_read_note_json(
    vault_root: *const u8,
    vault_root_len: usize,
    rel_path: *const u8,
    rel_path_len: usize,
    out_binding: *mut *mut AgentNotesBoundFile,
) -> *mut c_char {
    ffi_entry(|| {
        // SAFETY: Buffers follow contract in header.
        let Ok(root_str) = (unsafe { read_utf8_arg(vault_root, vault_root_len, "vault_root") })
        else {
            return error_json("Caminho do cofre inválido.");
        };
        // SAFETY: Buffers follow contract in header.
        let Ok(rel) = (unsafe { read_utf8_arg(rel_path, rel_path_len, "rel_path") }) else {
            return error_json("Caminho da nota inválido.");
        };
        if let Err(err) = validate_rel_path(&rel) {
            return error_json(err);
        }
        let root_path = match validate_root_dir(&root_str, "Caminho do cofre") {
            Ok(path) => path,
            Err(err) => return error_json(err),
        };
        let (text, binding) = match read_note_in_vault(root_path, &rel) {
            Ok(pair) => pair,
            Err(err) => return error_json(err),
        };

        let index = Vault::open(root_path)
            .ok()
            .and_then(|v| Index::build(&v).ok());
        let pins = PathList::pins(root_path);
        let excludes = PathList::agent_exclude(root_path);

        let links = parse_wikilinks(&text);
        let resolved = index.as_ref().map_or_else(Vec::new, |index| {
            links
                .iter()
                .map(|link| index.resolve(&link.target).map(|note| note.path.clone()))
                .collect()
        });
        let wikilinks = map_wikilinks(links, resolved);
        let backlinks = index
            .as_ref()
            .map(|idx| {
                idx.backlinks(&rel)
                    .into_iter()
                    .map(|n| BacklinkJson {
                        path: n.path.clone(),
                        title: n.title.clone(),
                        folder: n.folder.clone(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let secrets = map_secrets(&scan_secrets(&text));
        let headings = extract_headings(&text);
        let stats = compute_stats(&text);

        let (folder, file_name) = rel.rsplit_once('/').unwrap_or(("", &rel));
        let title = file_name
            .rsplit_once('.')
            .map_or(file_name, |(stem, _)| stem)
            .to_owned();

        let json_ptr = to_c_json(&ReadNoteResponse {
            ok: true,
            path: rel.clone(),
            title,
            folder: folder.to_owned(),
            text,
            pinned: pins.contains(&rel),
            excluded: excludes.covers(root_path, &rel).unwrap_or(false),
            wikilinks,
            backlinks,
            secrets,
            headings,
            stats,
        });
        if json_ptr.is_null() {
            return error_json("Falha ao serializar resposta da nota.");
        }
        if !out_binding.is_null() {
            // SAFETY: Caller provided a valid `*mut *mut AgentNotesBoundFile` destination.
            unsafe {
                *out_binding = Box::into_raw(Box::new(binding));
            }
        }
        json_ptr
    })
}

/// # Safety
/// Pointer/length pairs must be readable for their given lengths and `binding_inout` must be NULL or point to a valid binding pointer.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn agentnotes_ios_save_note_json(
    vault_root: *const u8,
    vault_root_len: usize,
    versions_root: *const u8,
    versions_root_len: usize,
    rel_path: *const u8,
    rel_path_len: usize,
    binding_inout: *mut *mut AgentNotesBoundFile,
    text: *const u8,
    text_len: usize,
) -> *mut c_char {
    ffi_entry(|| {
        // SAFETY: Buffers follow contract in header.
        let Ok(root_str) = (unsafe { read_utf8_arg(vault_root, vault_root_len, "vault_root") })
        else {
            return error_json("Caminho do cofre inválido.");
        };
        // SAFETY: Buffers follow contract in header.
        let Ok(versions_str) =
            (unsafe { read_utf8_arg(versions_root, versions_root_len, "versions_root") })
        else {
            return error_json("Pasta de versões inválida.");
        };
        // SAFETY: Buffers follow contract in header.
        let Ok(rel) = (unsafe { read_utf8_arg(rel_path, rel_path_len, "rel_path") }) else {
            return error_json("Caminho da nota inválido.");
        };
        // SAFETY: Buffers follow contract in header.
        let Ok(body) = (unsafe { read_utf8_arg(text, text_len, "text") }) else {
            return error_json("O conteúdo da nota não é UTF-8 válido.");
        };
        if let Err(err) = validate_rel_path(&rel) {
            return error_json(err);
        }

        let root_path = match validate_root_dir(&root_str, "Caminho do cofre") {
            Ok(path) => path,
            Err(err) => return error_json(err),
        };
        if versions_str.contains('\0') {
            return error_json("Pasta de versões inválida.");
        }
        let (parent_rel, file_name) = rel.rsplit_once('/').unwrap_or(("", &rel));
        let folder = match open_vault_folder(root_path, parent_rel, true) {
            Ok(f) => f,
            Err(err) => return error_json(err),
        };

        // SAFETY: Caller passes either NULL or a valid `*mut *mut AgentNotesBoundFile`.
        let existing_binding = if !binding_inout.is_null() && unsafe { !(*binding_inout).is_null() }
        {
            // SAFETY: Non-null pointer points to a live `AgentNotesBoundFile`.
            Some(unsafe { &*(*binding_inout) })
        } else {
            None
        };

        let bom = existing_binding.is_some_and(|bound| bound.bom);
        let marked = bom.then(|| format!("{BOM}{body}"));
        let bytes = marked.as_deref().unwrap_or(&body).as_bytes();
        // With its mark: a larger file could not be opened again.
        if bytes.len() as u64 > NOTE_READ_LIMIT {
            return error_json("A nota excede o limite de 16 MiB.");
        }

        let saved = match existing_binding {
            Some(bound) => match folder.write_checking_revision(
                OsStr::new(file_name),
                bytes,
                &bound.file,
                bound.file.revision(),
            ) {
                Ok(saved) => saved,
                Err(SaveError::FileChangedOnDisk { .. } | SaveError::FileModifiedOnDisk { .. }) => {
                    return conflict_error_json(
                        "A nota foi modificada externamente no disco desde que foi aberta.",
                        true,
                    );
                }
                Err(err) => return error_json(err.to_string()),
            },
            None => {
                let target_path = folder.path().join(file_name);
                let bound = match within::within(&[root_path], &target_path, false)
                    .map_err(|e| e.to_string())
                    .and_then(|entry| entry.binding().map_err(|e| e.to_string()))
                {
                    Ok(b) => b,
                    Err(err) => return error_json(err),
                };
                match folder.write(OsStr::new(file_name), bytes, &bound) {
                    Ok(saved) => saved,
                    Err(err) => return error_json(err.to_string()),
                }
            }
        };

        if !binding_inout.is_null() {
            // SAFETY: Caller passes a valid mutable binding pointer; replace previous boxed value if any.
            unsafe {
                if !(*binding_inout).is_null() {
                    let _ = Box::from_raw(*binding_inout);
                }
                *binding_inout = Box::into_raw(Box::new(AgentNotesBoundFile {
                    file: saved.binding,
                    bom,
                }));
            }
        }

        let version_recorded = if !versions_str.trim().is_empty() {
            let store = Versions::new(PathBuf::from(versions_str), DEFAULT_CAP);
            store
                .record(&rel, bytes, SystemTime::now())
                .ok()
                .flatten()
                .is_some()
        } else {
            false
        };

        let wikilinks = wikilinks_in(&body, root_path);
        let secrets = map_secrets(&scan_secrets(&body));
        let headings = extract_headings(&body);
        let stats = compute_stats(&body);

        to_c_json(&SaveNoteResponse {
            ok: true,
            saved_bytes: bytes.len(),
            version_recorded,
            wikilinks,
            secrets,
            headings,
            stats,
        })
    })
}

/// # Safety
/// Pointer/length pairs must be readable for their given lengths (or NULL with length 0).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn agentnotes_ios_create_note_json(
    vault_root: *const u8,
    vault_root_len: usize,
    folder: *const u8,
    folder_len: usize,
    title: *const u8,
    title_len: usize,
    initial_text: *const u8,
    initial_text_len: usize,
) -> *mut c_char {
    ffi_entry(|| {
        // SAFETY: Buffers follow contract in header.
        let Ok(root_str) = (unsafe { read_utf8_arg(vault_root, vault_root_len, "vault_root") })
        else {
            return error_json("Caminho do cofre inválido.");
        };
        // SAFETY: Buffers follow contract in header.
        let Ok(folder_raw) = (unsafe { read_utf8_arg(folder, folder_len, "folder") }) else {
            return error_json("Pasta inválida.");
        };
        // SAFETY: Buffers follow contract in header.
        let Ok(title_raw) = (unsafe { read_utf8_arg(title, title_len, "title") }) else {
            return error_json("Título inválido.");
        };
        // SAFETY: Buffers follow contract in header.
        let Ok(body) = (unsafe { read_utf8_arg(initial_text, initial_text_len, "initial_text") })
        else {
            return error_json("Conteúdo inicial inválido.");
        };

        let root_path = match validate_root_dir(&root_str, "Caminho do cofre") {
            Ok(path) => path,
            Err(err) => return error_json(err),
        };
        if body.len() as u64 > NOTE_READ_LIMIT {
            return error_json("A nota excede o limite de 16 MiB.");
        }
        let clean_folder = match validate_rel_folder(&folder_raw) {
            Ok(f) => f,
            Err(err) => return error_json(err),
        };
        let base_stem = match sanitize_note_stem(&title_raw) {
            Ok(s) => s,
            Err(err) => return error_json(err),
        };

        let folder_handle = match open_vault_folder(root_path, &clean_folder, true) {
            Ok(f) => f,
            Err(err) => return error_json(err),
        };

        let mut candidate_stem = base_stem.clone();
        let mut suffix: usize = 2;
        loop {
            let file_name = format!("{candidate_stem}.md");
            if check_name(&file_name).is_err() {
                return error_json("Título da nota é longo demais.");
            }
            let rel = if clean_folder.is_empty() {
                file_name.clone()
            } else {
                format!("{clean_folder}/{file_name}")
            };
            if let Err(err) = validate_rel_path(&rel) {
                return error_json(err);
            }
            match folder_handle.has_entry(OsStr::new(&file_name)) {
                Ok(false) => {
                    let default_content;
                    let content_bytes = if body.is_empty() {
                        default_content = format!("# {candidate_stem}\n\n");
                        default_content.as_bytes()
                    } else {
                        body.as_bytes()
                    };
                    match folder_handle.create(OsStr::new(&file_name), content_bytes) {
                        Ok(_) => {
                            return to_c_json(&CreateNoteResponse {
                                ok: true,
                                path: rel,
                                title: candidate_stem,
                            });
                        }
                        Err(SaveError::NameTaken { .. } | SaveError::FileChangedOnDisk { .. }) => {}
                        Err(err) => return error_json(err.to_string()),
                    }
                }
                Ok(true) => {}
                Err(err) => return error_json(err.to_string()),
            }
            candidate_stem = format!("{base_stem} {suffix}");
            suffix += 1;
            if suffix > 999 {
                return error_json("Muitas notas com o mesmo título nesta pasta.");
            }
        }
    })
}

/// # Safety
/// Pointer/length pairs must be readable for their given lengths (or NULL with length 0).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn agentnotes_ios_create_folder_json(
    vault_root: *const u8,
    vault_root_len: usize,
    rel_folder: *const u8,
    rel_folder_len: usize,
) -> *mut c_char {
    ffi_entry(|| {
        // SAFETY: Buffers follow contract in header.
        let Ok(root_str) = (unsafe { read_utf8_arg(vault_root, vault_root_len, "vault_root") })
        else {
            return error_json("Caminho do cofre inválido.");
        };
        // SAFETY: Buffers follow contract in header.
        let Ok(folder_raw) = (unsafe { read_utf8_arg(rel_folder, rel_folder_len, "rel_folder") })
        else {
            return error_json("Nome de pasta inválido.");
        };

        let root_path = match validate_root_dir(&root_str, "Caminho do cofre") {
            Ok(path) => path,
            Err(err) => return error_json(err),
        };
        let clean = match validate_rel_folder(&folder_raw) {
            Ok(f) if !f.is_empty() => f,
            Ok(_) => return error_json("Informe um nome para a pasta."),
            Err(err) => return error_json(err),
        };

        if let Err(err) = open_vault_folder(root_path, &clean, true) {
            return error_json(err);
        }
        to_c_json(&OkResponse { ok: true })
    })
}

/// # Safety
/// Pointer/length pairs must be readable for their given lengths (or NULL with length 0).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn agentnotes_ios_rename_note_json(
    vault_root: *const u8,
    vault_root_len: usize,
    old_rel_path: *const u8,
    old_len: usize,
    new_title: *const u8,
    new_title_len: usize,
    rewrite_wikilinks: bool,
) -> *mut c_char {
    ffi_entry(|| {
        // SAFETY: Buffers follow contract in header.
        let Ok(root_str) = (unsafe { read_utf8_arg(vault_root, vault_root_len, "vault_root") })
        else {
            return error_json("Caminho do cofre inválido.");
        };
        // SAFETY: Buffers follow contract in header.
        let Ok(old_rel) = (unsafe { read_utf8_arg(old_rel_path, old_len, "old_rel_path") }) else {
            return error_json("Caminho atual inválido.");
        };
        // SAFETY: Buffers follow contract in header.
        let Ok(new_title_raw) = (unsafe { read_utf8_arg(new_title, new_title_len, "new_title") })
        else {
            return error_json("Novo título inválido.");
        };
        let root_path = match validate_root_dir(&root_str, "Caminho do cofre") {
            Ok(path) => path,
            Err(err) => return error_json(err),
        };
        if let Err(err) = validate_rel_path(&old_rel) {
            return error_json(err);
        }
        let stem = match sanitize_note_stem(&new_title_raw) {
            Ok(s) => s,
            Err(err) => return error_json(err),
        };

        let (folder, old_name) = old_rel.rsplit_once('/').unwrap_or(("", &old_rel));
        let parent_folder = match open_vault_folder(root_path, folder, false) {
            Ok(f) => f,
            Err(err) => return error_json(err),
        };
        let (_, binding) = match parent_folder.read_at_most(OsStr::new(old_name), NOTE_READ_LIMIT) {
            Ok(pair) => pair,
            Err(err) => return error_json(err.to_string()),
        };

        let old_title = old_name
            .rsplit_once('.')
            .map_or(old_name, |(s, _)| s)
            .to_owned();
        let ext = note_extension(&old_rel);
        let new_rel = if folder.is_empty() {
            format!("{stem}.{ext}")
        } else {
            format!("{folder}/{stem}.{ext}")
        };
        if new_rel == old_rel {
            return to_c_json(&RenameNoteResponse {
                ok: true,
                path: new_rel,
                title: stem,
                rewritten_notes: 0,
            });
        }
        if let Err(err) = validate_rel_path(&new_rel) {
            return error_json(err);
        }
        let new_name = new_rel
            .rsplit_once('/')
            .map_or(new_rel.as_str(), |(_, n)| n);
        match parent_folder.has_entry(OsStr::new(new_name)) {
            Ok(true) => return error_json("Já existe outra nota com esse nome nessa pasta."),
            Ok(false) => {}
            Err(err) => return error_json(err.to_string()),
        }

        let pre_vault_and_index = if rewrite_wikilinks && old_title != stem {
            Vault::open(root_path)
                .ok()
                .and_then(|v| Index::build(&v).ok().map(|idx| (v, idx)))
        } else {
            None
        };
        if let Some((_, index)) = &pre_vault_and_index
            && stem.contains(['[', ']', '|', '#'])
            && !index.backlinks(&old_rel).is_empty()
        {
            return error_json(
                "Outras notas têm links para esta, e um link não aceita [, ], | nem # no título.",
            );
        }

        let old_abs = parent_folder.path().join(old_name);
        let new_abs = parent_folder.path().join(new_name);
        let target = match RenameTarget::open(&new_abs) {
            Ok(t) => t,
            Err(err) => return error_json(err.to_string()),
        };

        // Preserve agent exclusion atomically across rename using `notes_core::NoteMove`.
        let mut note_move = match NoteMove::begin(root_path, &old_rel) {
            Ok(m) => m,
            Err(err) => return error_json(err.to_string()),
        };
        if let Err(err) = note_move.cover(&new_rel) {
            let _ = note_move.abort();
            return error_json(err.to_string());
        }
        let moved = match safe_save::rename_bound(&old_abs, &binding, &target) {
            Ok(moved) => moved,
            Err(SaveError::NameTaken { .. }) => {
                let _ = note_move.abort();
                return error_json("Já existe outra nota com esse nome nessa pasta.");
            }
            Err(err) => {
                if err.left_in_place() {
                    let _ = note_move.abort();
                } else {
                    let _ = note_move.keep();
                }
                return error_json(format!("Falha ao renomear nota: {err}"));
            }
        };
        if moved.unsynced.is_some() {
            let _ = note_move.keep();
        } else {
            let _ = note_move.finish();
        }

        let mut pins = PathList::pins(root_path);
        if pins.rename(&old_rel, &new_rel) {
            let _ = pins.save(root_path);
        }

        let mut rewritten_notes = 0usize;
        if let Some((vault, mut index)) = pre_vault_and_index
            && let Ok(linkers) = index.rename(&vault, &old_rel, &new_rel)
        {
            for path in linkers {
                let (linker_folder_rel, linker_name) = path.rsplit_once('/').unwrap_or(("", &path));
                let Ok(linker_folder) = open_vault_folder(root_path, linker_folder_rel, false)
                else {
                    continue;
                };
                let Ok((body_bytes, link_binding)) =
                    linker_folder.read_at_most(OsStr::new(linker_name), NOTE_READ_LIMIT)
                else {
                    continue;
                };
                let Ok(body) = String::from_utf8(body_bytes) else {
                    continue;
                };
                if let Some(updated) = rewrite_links(&body, &old_title, &stem)
                    && linker_folder
                        .write_checking_revision(
                            OsStr::new(linker_name),
                            updated.as_bytes(),
                            &link_binding,
                            link_binding.revision(),
                        )
                        .is_ok()
                {
                    rewritten_notes += 1;
                }
            }
        }

        to_c_json(&RenameNoteResponse {
            ok: true,
            path: new_rel,
            title: stem,
            rewritten_notes,
        })
    })
}

/// # Safety
/// Pointer/length pairs must be readable for their given lengths (or NULL with length 0).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn agentnotes_ios_trash_note_json(
    vault_root: *const u8,
    vault_root_len: usize,
    rel_path: *const u8,
    rel_path_len: usize,
) -> *mut c_char {
    ffi_entry(|| {
        // SAFETY: Buffers follow contract in header.
        let Ok(root_str) = (unsafe { read_utf8_arg(vault_root, vault_root_len, "vault_root") })
        else {
            return error_json("Caminho do cofre inválido.");
        };
        // SAFETY: Buffers follow contract in header.
        let Ok(rel) = (unsafe { read_utf8_arg(rel_path, rel_path_len, "rel_path") }) else {
            return error_json("Caminho da nota inválido.");
        };
        let root_path = match validate_root_dir(&root_str, "Caminho do cofre") {
            Ok(path) => path,
            Err(err) => return error_json(err),
        };
        if let Err(err) = validate_rel_path(&rel) {
            return error_json(err);
        }
        let (folder_rel, file_name) = rel.rsplit_once('/').unwrap_or(("", &rel));
        let parent_folder = match open_vault_folder(root_path, folder_rel, false) {
            Ok(f) => f,
            Err(err) => return error_json(err),
        };
        let (_, binding) = match parent_folder.read_at_most(OsStr::new(file_name), NOTE_READ_LIMIT)
        {
            Ok(pair) => pair,
            Err(err) => return error_json(err.to_string()),
        };

        let moving = match NoteMove::begin(root_path, &rel) {
            Ok(m) => m,
            Err(err) => return error_json(err.to_string()),
        };

        let trash_dir_raw = root_path.join(TRASH_FOLDER);
        if let Err(err) = within::create_dir_all(&[root_path], &trash_dir_raw) {
            let _ = moving.abort();
            return error_json(format!("Falha ao preparar a Lixeira: {err}"));
        }
        let trash_folder = match Folder::open(root_path)
            .map_err(|err| err.to_string())
            .and_then(|root| {
                root.real_sub_folder(OsStr::new(TRASH_FOLDER))
                    .map_err(|err| err.to_string())
            }) {
            Ok(Some(folder)) => folder,
            Ok(None) => {
                let _ = moving.abort();
                return error_json("A pasta Trash não pode ser um atalho simbólico.");
            }
            Err(err) => {
                let _ = moving.abort();
                return error_json(err);
            }
        };
        if let Err(err) = trash_folder.ensure_private() {
            let _ = moving.abort();
            return error_json(format!("Falha ao proteger a Lixeira: {err}"));
        }
        let src_abs = parent_folder.path().join(file_name);
        if let Err(err) = trash_bound_into(&src_abs, &binding, trash_folder.path()) {
            if err.left_in_place() {
                let _ = moving.abort();
            } else {
                let _ = moving.keep();
            }
            return error_json(format!("Falha ao mover nota para a Lixeira: {err}"));
        }
        let _ = moving.keep();

        let mut pins = PathList::pins(root_path);
        if pins.set(&rel, false) {
            let _ = pins.save(root_path);
        }
        to_c_json(&OkResponse { ok: true })
    })
}

/// # Safety
/// Pointer/length pairs must be readable for their given lengths (or NULL with length 0).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn agentnotes_ios_toggle_pin_json(
    vault_root: *const u8,
    vault_root_len: usize,
    rel_path: *const u8,
    rel_path_len: usize,
    pinned: bool,
) -> *mut c_char {
    ffi_entry(|| {
        // SAFETY: Buffers follow contract in header.
        let Ok(root_str) = (unsafe { read_utf8_arg(vault_root, vault_root_len, "vault_root") })
        else {
            return error_json("Caminho do cofre inválido.");
        };
        // SAFETY: Buffers follow contract in header.
        let Ok(rel) = (unsafe { read_utf8_arg(rel_path, rel_path_len, "rel_path") }) else {
            return error_json("Caminho da nota inválido.");
        };
        let root_path = match validate_root_dir(&root_str, "Caminho do cofre") {
            Ok(path) => path,
            Err(err) => return error_json(err),
        };
        if let Err(err) = validate_rel_path(&rel) {
            return error_json(err);
        }
        let mut pins = PathList::pins(root_path);
        pins.set(&rel, pinned);
        if let Err(err) = pins.save(root_path) {
            return error_json(err.to_string());
        }
        to_c_json(&OkResponse { ok: true })
    })
}

/// # Safety
/// Pointer/length pairs must be readable for their given lengths (or NULL with length 0).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn agentnotes_ios_toggle_exclude_json(
    vault_root: *const u8,
    vault_root_len: usize,
    rel_path: *const u8,
    rel_path_len: usize,
    excluded: bool,
) -> *mut c_char {
    ffi_entry(|| {
        // SAFETY: Buffers follow contract in header.
        let Ok(root_str) = (unsafe { read_utf8_arg(vault_root, vault_root_len, "vault_root") })
        else {
            return error_json("Caminho do cofre inválido.");
        };
        // SAFETY: Buffers follow contract in header.
        let Ok(rel) = (unsafe { read_utf8_arg(rel_path, rel_path_len, "rel_path") }) else {
            return error_json("Caminho da nota inválido.");
        };
        let root_path = match validate_root_dir(&root_str, "Caminho do cofre") {
            Ok(path) => path,
            Err(err) => return error_json(err),
        };
        if let Err(err) = validate_rel_path(&rel) {
            return error_json(err);
        }
        let mut excludes = match PathList::agent_exclude_checked(root_path) {
            Ok(list) => list,
            Err(err) => return error_json(err.to_string()),
        };
        excludes.set(&rel, excluded);
        if let Err(err) = excludes.save(root_path) {
            return error_json(err.to_string());
        }
        to_c_json(&OkResponse { ok: true })
    })
}

/// # Safety
/// Pointer/length pairs must be readable for their given lengths (or NULL with length 0).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn agentnotes_ios_list_versions_json(
    versions_root: *const u8,
    versions_root_len: usize,
    rel_path: *const u8,
    rel_path_len: usize,
) -> *mut c_char {
    ffi_entry(|| {
        // SAFETY: Buffers follow contract in header.
        let Ok(vroot_str) =
            (unsafe { read_utf8_arg(versions_root, versions_root_len, "versions_root") })
        else {
            return error_json("Pasta de versões inválida.");
        };
        // SAFETY: Buffers follow contract in header.
        let Ok(rel) = (unsafe { read_utf8_arg(rel_path, rel_path_len, "rel_path") }) else {
            return error_json("Caminho da nota inválido.");
        };
        let vroot_path = match validate_root_dir(&vroot_str, "Pasta de versões") {
            Ok(path) => path,
            Err(err) => return error_json(err),
        };
        if let Err(err) = validate_rel_path(&rel) {
            return error_json(err);
        }
        let store = Versions::new(vroot_path.to_path_buf(), DEFAULT_CAP);
        let versions = match store.list(&rel) {
            Ok(list) => list
                .into_iter()
                .map(|v| VersionJson {
                    saved_unix_ms: unix_ms(v.saved),
                    bytes: v.bytes,
                    path: v.path.to_string_lossy().into_owned(),
                })
                .collect(),
            Err(err) => return error_json(err.to_string()),
        };
        to_c_json(&ListVersionsResponse { ok: true, versions })
    })
}

/// # Safety
/// Pointer/length pairs must be readable for their given lengths (or NULL with length 0).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn agentnotes_ios_read_version_json(
    versions_root: *const u8,
    versions_root_len: usize,
    version_path: *const u8,
    version_path_len: usize,
) -> *mut c_char {
    ffi_entry(|| {
        // SAFETY: Buffers follow contract in header.
        let Ok(vroot_str) =
            (unsafe { read_utf8_arg(versions_root, versions_root_len, "versions_root") })
        else {
            return error_json("Pasta de versões inválida.");
        };
        // SAFETY: Buffers follow contract in header.
        let Ok(vpath_str) =
            (unsafe { read_utf8_arg(version_path, version_path_len, "version_path") })
        else {
            return error_json("Caminho da versão inválido.");
        };
        let vroot_path = match validate_root_dir(&vroot_str, "Pasta de versões") {
            Ok(path) => path,
            Err(err) => return error_json(err),
        };
        if vpath_str.trim().is_empty() || vpath_str.contains('\0') {
            return error_json("Caminho da versão inválido.");
        }
        let store = Versions::new(vroot_path.to_path_buf(), DEFAULT_CAP);
        let dummy = notes_core::Version {
            saved: UNIX_EPOCH,
            bytes: 0,
            path: PathBuf::from(vpath_str),
        };
        let bytes = match store.read(&dummy) {
            Ok(b) => b,
            Err(err) => return error_json(err.to_string()),
        };
        let Ok(text) = String::from_utf8(bytes) else {
            return error_json("Versão não contém UTF-8 válido.");
        };
        to_c_json(&ReadVersionResponse { ok: true, text })
    })
}

/// # Safety
/// Pointer/length pairs must be readable for their given lengths (or NULL with length 0).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn agentnotes_ios_inspect_text_json(
    vault_root: *const u8,
    vault_root_len: usize,
    _rel_path: *const u8,
    _rel_path_len: usize,
    text: *const u8,
    text_len: usize,
) -> *mut c_char {
    ffi_entry(|| {
        // SAFETY: Buffers follow contract in header.
        let Ok(root_str) = (unsafe { read_utf8_arg(vault_root, vault_root_len, "vault_root") })
        else {
            return error_json("Caminho do cofre inválido.");
        };
        // SAFETY: Buffers follow contract in header.
        let Ok(body) = (unsafe { read_utf8_arg(text, text_len, "text") }) else {
            return error_json("Texto não é UTF-8 válido.");
        };
        let root_path = match validate_root_dir(&root_str, "Caminho do cofre") {
            Ok(path) => path,
            Err(err) => return error_json(err),
        };
        let wikilinks = wikilinks_in(&body, root_path);
        let secrets = map_secrets(&scan_secrets(&body));
        let headings = extract_headings(&body);
        let stats = compute_stats(&body);

        to_c_json(&InspectResponse {
            ok: true,
            wikilinks,
            secrets,
            headings,
            stats,
        })
    })
}

/// # Safety
/// `vault_root` must be readable for `vault_root_len` bytes (or NULL when length is 0).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn agentnotes_ios_seed_welcome_vault_json(
    vault_root: *const u8,
    vault_root_len: usize,
) -> *mut c_char {
    ffi_entry(|| {
        // SAFETY: Buffers follow contract in header.
        let Ok(root_str) = (unsafe { read_utf8_arg(vault_root, vault_root_len, "vault_root") })
        else {
            return error_json("Caminho do cofre inválido.");
        };
        let root_path = match validate_root_dir(&root_str, "Caminho do cofre") {
            Ok(path) => path,
            Err(err) => return error_json(err),
        };
        if let Err(err) = ensure_real_vault_root(root_path, true) {
            return error_json(err);
        }
        let vault = match Vault::open(root_path) {
            Ok(v) => v,
            Err(err) => return error_json(err.to_string()),
        };
        if let Ok(index) = Index::build(&vault)
            && index.notes().next().is_some()
        {
            return to_c_json(&SeedResponse {
                ok: true,
                created_notes: 0,
            });
        }

        let starter_notes: [(&str, &str); 3] = [
            (
                "Boas-vindas.md",
                "# Bem-vindo ao Agents Notes\n\n\
Um cofre local em Markdown inspirado no MiaoYan e construído sobre o núcleo `notes_core` e `safe_save`.\n\n\
## Começando\n\n\
- Conecte ideias com links entre notas, como [[Arquitetura Local]] e [[Atalhos e Markdown]].\n\
- Fixe suas notas principais para mantê-las sempre no topo da busca.\n\
- Use a busca instantânea sem se preocupar com acentos: procurar por `reuniao` encontra **Reunião**.\n\n\
## Lista de tarefas\n\n\
- [x] Cofre local criado com escrita atômica\n\
- [x] Verificador de segredos ativo em tempo real\n\
- [ ] Adicionar suas próprias notas em Markdown\n",
            ),
            (
                "Projetos/Arquitetura Local.md",
                "# Arquitetura Local e Privacidade\n\n\
Todas as suas notas ficam armazenadas como arquivos `.md` comuns no aparelho ou em qualquer pasta do app Arquivos.\n\n\
## Garantias do Cofre\n\n\
1. **Escrita atômica (`safe_save`)**: cada salvamento grava em arquivo temporário verificado antes de substituir a nota original.\n\
2. **Histórico fora do cofre**: versões antigas são guardadas fora da pasta do cofre para não poluir backups.\n\
3. **Proteção de segredos**: chaves e credenciais são detectadas localmente para você marcar a nota como excluída dos agentes.\n\n\
Veja também [[Boas-vindas]] e [[Atalhos e Markdown]].\n",
            ),
            (
                "Referências/Atalhos e Markdown.md",
                "# Atalhos e Recursos de Edição\n\n\
Experimente alternar entre os modos **Editar**, **Dividir** (no iPad) e **Visualizar**.\n\n\
## Bloco de código\n\n\
```rust\n\
// Busca sem acentos e escrita atômica garantida\n\
let query = \"arquitetura\";\n\
```\n\n\
> Dica: use `⌘N` para criar uma nova nota, `⌘⇧P` para alternar a pré-visualização e `⌘⌥I` para abrir o inspetor de wikilinks e versões.\n\n\
Voltar para [[Boas-vindas]].\n",
            ),
        ];

        let mut created = 0usize;
        for (rel, body) in starter_notes {
            let (parent_rel, file_name) = rel.rsplit_once('/').unwrap_or(("", rel));
            let Ok(folder) = open_vault_folder(root_path, parent_rel, true) else {
                continue;
            };
            if folder
                .create(OsStr::new(file_name), body.as_bytes())
                .is_ok()
            {
                created += 1;
            }
        }
        let mut pins = PathList::pins(root_path);
        pins.set("Boas-vindas.md", true);
        let _ = pins.save(root_path);

        to_c_json(&SeedResponse {
            ok: true,
            created_notes: created,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    unsafe fn take_json(ptr: *mut c_char) -> Value {
        assert!(!ptr.is_null());
        // SAFETY: Test takes ownership of CString produced by FFI function.
        let cstr = unsafe { CString::from_raw(ptr) };
        let raw = cstr.to_str().expect("valid json utf8");
        serde_json::from_str(raw).expect("valid json payload")
    }

    fn read_note(root: &str, rel: &str, binding: &mut *mut AgentNotesBoundFile) -> Value {
        // SAFETY: Valid UTF-8 buffers and an out-pointer that outlives the call.
        unsafe {
            take_json(agentnotes_ios_read_note_json(
                root.as_ptr(),
                root.len(),
                rel.as_ptr(),
                rel.len(),
                binding,
            ))
        }
    }

    fn save_note(
        root: &str,
        rel: &str,
        binding: &mut *mut AgentNotesBoundFile,
        text: &str,
    ) -> Value {
        // SAFETY: Valid UTF-8 buffers, no version store, and the binding `read_note` gave.
        unsafe {
            take_json(agentnotes_ios_save_note_json(
                root.as_ptr(),
                root.len(),
                std::ptr::null(),
                0,
                rel.as_ptr(),
                rel.len(),
                binding,
                text.as_ptr(),
                text.len(),
            ))
        }
    }

    #[test]
    fn saving_keeps_the_notes_byte_order_mark() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().to_str().expect("utf8 root");
        let note = dir.path().join("Marca.md");
        std::fs::write(&note, "\u{feff}um\n").expect("note");
        let mut binding = std::ptr::null_mut();
        let read = read_note(root, "Marca.md", &mut binding);
        assert_eq!(read["text"], "um\n");
        for text in ["um\n", "dois\n"] {
            let saved = save_note(root, "Marca.md", &mut binding, text);
            assert_eq!(saved["ok"], true, "{saved}");
            assert_eq!(
                std::fs::read_to_string(&note).expect("disk"),
                format!("\u{feff}{text}")
            );
        }
        let full = "x".repeat(usize::try_from(NOTE_READ_LIMIT).expect("fit") - BOM.len_utf8());
        let refused = save_note(root, "Marca.md", &mut binding, &format!("{full}x"));
        assert_eq!(refused["ok"], false, "the file could not be read again");
        let saved = save_note(root, "Marca.md", &mut binding, &full);
        assert_eq!(saved["ok"], true, "{saved}");
        // SAFETY: The binding came from the calls above and is freed once.
        unsafe { agentnotes_ios_binding_free(binding) };
    }

    /// A save runs after every pause in typing: it must not read the rest of the vault. A note
    /// that cannot be read would leave the index, so a link that still resolves was not read.
    #[test]
    fn saving_resolves_links_without_reading_the_linked_notes() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().to_str().expect("utf8 root");
        let linked = dir.path().join("Alvo.md");
        std::fs::write(&linked, "alvo\n").expect("note");
        std::fs::write(dir.path().join("Nota.md"), "").expect("note");
        std::fs::set_permissions(&linked, std::fs::Permissions::from_mode(0o000)).expect("mode");
        let mut binding = std::ptr::null_mut();
        read_note(root, "Nota.md", &mut binding);
        let saved = save_note(root, "Nota.md", &mut binding, "[[alvo#x|y]] [[Nada]]");
        assert_eq!(saved["wikilinks"][0]["resolvedPath"], "Alvo.md", "{saved}");
        assert!(saved["wikilinks"][1]["resolvedPath"].is_null(), "{saved}");
        // SAFETY: The binding came from the calls above and is freed once.
        unsafe { agentnotes_ios_binding_free(binding) };
    }

    #[test]
    fn a_title_that_would_break_the_links_to_it_is_refused() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().to_str().expect("utf8 root");
        std::fs::write(dir.path().join("Velha.md"), "").expect("note");
        std::fs::write(dir.path().join("Leitora.md"), "[[Velha]]").expect("note");
        let rename = |old: &str, title: &str| {
            // SAFETY: Valid UTF-8 buffers.
            unsafe {
                take_json(agentnotes_ios_rename_note_json(
                    root.as_ptr(),
                    root.len(),
                    old.as_ptr(),
                    old.len(),
                    title.as_ptr(),
                    title.len(),
                    true,
                ))
            }
        };
        for title in ["A#B", "A|B", "A[B", "A]B"] {
            let refused = rename("Velha.md", title);
            assert_eq!(refused["ok"], false, "{title}: {refused}");
            assert!(dir.path().join("Velha.md").exists());
        }
        // No note links to this one, so its title may hold any of them.
        assert_eq!(rename("Leitora.md", "C# e F#")["ok"], true);
    }

    #[test]
    fn seed_scan_search_pin_and_wikilinks_round_trip() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().to_str().expect("utf8 root");

        // SAFETY: Valid UTF-8 byte pointers and lengths passed to FFI entrypoint.
        let seeded = unsafe {
            take_json(agentnotes_ios_seed_welcome_vault_json(
                root.as_ptr(),
                root.len(),
            ))
        };
        assert_eq!(seeded["ok"], true);
        assert_eq!(seeded["createdNotes"], 3);

        // Diacritic-insensitive search finds "Arquitetura Local" cleanly.
        let search_q = "arquitetura";
        // SAFETY: Valid UTF-8 byte pointers and lengths passed to FFI entrypoint.
        let scan = unsafe {
            take_json(agentnotes_ios_scan_vault_json(
                root.as_ptr(),
                root.len(),
                search_q.as_ptr(),
                search_q.len(),
                std::ptr::null(),
                0,
            ))
        };
        assert_eq!(scan["ok"], true);
        let notes = scan["notes"].as_array().expect("notes array");
        assert!(notes.len() >= 2);
        // Pinned "Boas-vindas.md" sorts first.
        assert_eq!(notes[0]["path"], "Boas-vindas.md");
        assert_eq!(notes[0]["pinned"], true);
    }

    #[test]
    fn bound_save_conflict_versions_and_secrets_work_safely() {
        let vault_dir = tempfile::tempdir().expect("vault");
        let versions_dir = tempfile::tempdir().expect("versions");
        let root = vault_dir.path().to_str().expect("utf8 vault");
        let vroot = versions_dir.path().to_str().expect("utf8 versions");

        let title = "Reunião Semanal";
        let body = "# Reunião Semanal\n\nConteúdo com ação e link para [[Meta]].\n";
        // SAFETY: Valid UTF-8 byte pointers and lengths passed to FFI entrypoint.
        let created = unsafe {
            take_json(agentnotes_ios_create_note_json(
                root.as_ptr(),
                root.len(),
                std::ptr::null(),
                0,
                title.as_ptr(),
                title.len(),
                body.as_ptr(),
                body.len(),
            ))
        };
        assert_eq!(created["ok"], true);
        let rel = created["path"].as_str().expect("path").to_owned();

        // Accent-insensitive search finds "Reunião Semanal" with query "reuniao".
        let q = "reuniao";
        // SAFETY: Valid UTF-8 byte pointers and lengths passed to FFI entrypoint.
        let found = unsafe {
            take_json(agentnotes_ios_scan_vault_json(
                root.as_ptr(),
                root.len(),
                q.as_ptr(),
                q.len(),
                std::ptr::null(),
                0,
            ))
        };
        assert_eq!(found["notes"].as_array().expect("arr").len(), 1);

        let mut binding: *mut AgentNotesBoundFile = std::ptr::null_mut();
        // SAFETY: Valid pointers and mutable binding destination passed to FFI entrypoint.
        let read = unsafe {
            take_json(agentnotes_ios_read_note_json(
                root.as_ptr(),
                root.len(),
                rel.as_ptr(),
                rel.len(),
                &mut binding,
            ))
        };
        assert_eq!(read["ok"], true);
        assert!(!binding.is_null());

        // External file replacement must be detected by `safe_save`.
        let abs = vault_dir.path().join(&rel);
        fs::remove_file(&abs).expect("remove");
        fs::write(&abs, "recreated externally").expect("recreate");
        let next_body = "should fail conflict";
        // SAFETY: Valid pointers and live binding passed to FFI entrypoint.
        let conflict = unsafe {
            take_json(agentnotes_ios_save_note_json(
                root.as_ptr(),
                root.len(),
                vroot.as_ptr(),
                vroot.len(),
                rel.as_ptr(),
                rel.len(),
                &mut binding,
                next_body.as_ptr(),
                next_body.len(),
            ))
        };
        assert_eq!(conflict["ok"], false);
        assert_eq!(conflict["conflict"], true);
        // SAFETY: Free binding allocated by FFI above.
        unsafe { agentnotes_ios_binding_free(binding) };

        // Fresh read + save with a fake secret flags kind + line without returning the secret text.
        let mut fresh_binding: *mut AgentNotesBoundFile = std::ptr::null_mut();
        // SAFETY: Valid pointers and mutable binding destination passed to FFI entrypoint.
        let _ = unsafe {
            take_json(agentnotes_ios_read_note_json(
                root.as_ptr(),
                root.len(),
                rel.as_ptr(),
                rel.len(),
                &mut fresh_binding,
            ))
        };
        let secret_note = "# Nota\nsenha = segredo_ultrassecreto_123\n";
        // SAFETY: Valid pointers and live binding passed to FFI entrypoint.
        let saved = unsafe {
            take_json(agentnotes_ios_save_note_json(
                root.as_ptr(),
                root.len(),
                vroot.as_ptr(),
                vroot.len(),
                rel.as_ptr(),
                rel.len(),
                &mut fresh_binding,
                secret_note.as_ptr(),
                secret_note.len(),
            ))
        };
        assert_eq!(saved["ok"], true);
        assert_eq!(saved["versionRecorded"], true);
        let secrets = saved["secrets"].as_array().expect("secrets");
        assert_eq!(secrets.len(), 1);
        assert_eq!(secrets[0]["kind"], "credential");
        assert_eq!(secrets[0]["line"], 2);
        let serialized = saved.to_string();
        assert!(!serialized.contains("segredo_ultrassecreto_123"));
        // SAFETY: Free binding allocated by FFI above.
        unsafe { agentnotes_ios_binding_free(fresh_binding) };

        // SAFETY: Valid UTF-8 byte pointers and lengths passed to FFI entrypoint.
        let versions = unsafe {
            take_json(agentnotes_ios_list_versions_json(
                vroot.as_ptr(),
                vroot.len(),
                rel.as_ptr(),
                rel.len(),
            ))
        };
        let v_list = versions["versions"].as_array().expect("versions");
        assert_eq!(v_list.len(), 1);

        // Version path outside versions root is rejected.
        let escaped_version = abs.to_str().expect("abs");
        // SAFETY: Valid UTF-8 byte pointers and lengths passed to FFI entrypoint.
        let escaped_read = unsafe {
            take_json(agentnotes_ios_read_version_json(
                vroot.as_ptr(),
                vroot.len(),
                escaped_version.as_ptr(),
                escaped_version.len(),
            ))
        };
        assert_eq!(escaped_read["ok"], false);
    }

    #[test]
    fn traversal_dangling_symlink_rename_with_wikilinks_and_trash_behave_safely() {
        let dir = tempfile::tempdir().expect("dir");
        let root = dir.path().to_str().expect("root");

        let escape = "../fora.md";
        // SAFETY: Valid UTF-8 byte pointers and lengths passed to FFI entrypoint.
        let rejected = unsafe {
            take_json(agentnotes_ios_read_note_json(
                root.as_ptr(),
                root.len(),
                escape.as_ptr(),
                escape.len(),
                std::ptr::null_mut(),
            ))
        };
        assert_eq!(rejected["ok"], false);

        // Dangling symlink collision on create must skip the symlink instead of overwriting it.
        std::os::unix::fs::symlink(
            dir.path().join("nao-existe.md"),
            dir.path().join("Dangling.md"),
        )
        .expect("dangling symlink");
        let dangling_title = "Dangling";
        // SAFETY: Valid UTF-8 byte pointers and lengths passed to FFI entrypoint.
        let created_dangling = unsafe {
            take_json(agentnotes_ios_create_note_json(
                root.as_ptr(),
                root.len(),
                std::ptr::null(),
                0,
                dangling_title.as_ptr(),
                dangling_title.len(),
                std::ptr::null(),
                0,
            ))
        };
        assert_eq!(created_dangling["ok"], true);
        assert_eq!(created_dangling["path"], "Dangling 2.md");

        let alpha = "Alpha";
        let beta = "Beta";
        let beta_body = "# Beta\nReferência a [[Alpha]].\n";
        // SAFETY: Valid UTF-8 byte pointers and lengths passed to FFI entrypoint.
        let _ = unsafe {
            take_json(agentnotes_ios_create_note_json(
                root.as_ptr(),
                root.len(),
                std::ptr::null(),
                0,
                alpha.as_ptr(),
                alpha.len(),
                std::ptr::null(),
                0,
            ))
        };
        // SAFETY: Valid UTF-8 byte pointers and lengths passed to FFI entrypoint.
        let _ = unsafe {
            take_json(agentnotes_ios_create_note_json(
                root.as_ptr(),
                root.len(),
                std::ptr::null(),
                0,
                beta.as_ptr(),
                beta.len(),
                beta_body.as_ptr(),
                beta_body.len(),
            ))
        };

        // Rename onto an existing dangling symlink must be refused cleanly.
        let alpha_path = "Alpha.md";
        // SAFETY: Valid UTF-8 byte pointers and lengths passed to FFI entrypoint.
        let rename_conflict = unsafe {
            take_json(agentnotes_ios_rename_note_json(
                root.as_ptr(),
                root.len(),
                alpha_path.as_ptr(),
                alpha_path.len(),
                dangling_title.as_ptr(),
                dangling_title.len(),
                true,
            ))
        };
        assert_eq!(rename_conflict["ok"], false);

        let new_title = "Gamma";
        // SAFETY: Valid UTF-8 byte pointers and lengths passed to FFI entrypoint.
        let renamed = unsafe {
            take_json(agentnotes_ios_rename_note_json(
                root.as_ptr(),
                root.len(),
                alpha_path.as_ptr(),
                alpha_path.len(),
                new_title.as_ptr(),
                new_title.len(),
                true,
            ))
        };
        assert_eq!(renamed["ok"], true);
        assert_eq!(renamed["path"], "Gamma.md");
        assert_eq!(renamed["rewrittenNotes"], 1);
        let updated_beta = fs::read_to_string(dir.path().join("Beta.md")).expect("beta");
        assert!(updated_beta.contains("[[Gamma]]"));

        // SAFETY: Valid UTF-8 byte pointers and lengths passed to FFI entrypoint.
        let trashed = unsafe {
            take_json(agentnotes_ios_trash_note_json(
                root.as_ptr(),
                root.len(),
                "Gamma.md".as_ptr(),
                "Gamma.md".len(),
            ))
        };
        assert_eq!(trashed["ok"], true);
        assert!(fs::symlink_metadata(dir.path().join("Gamma.md")).is_err());
        assert!(dir.path().join("Trash/Gamma.md").exists());
    }

    #[test]
    fn ffi_boundaries_create_folder_pin_exclude_inspect_and_versions_work() {
        let vault_dir = tempfile::tempdir().expect("vault");
        let versions_dir = tempfile::tempdir().expect("versions");
        let root = vault_dir.path().to_str().expect("utf8 vault");
        let vroot = versions_dir.path().to_str().expect("utf8 versions");

        // Null/empty roots, bad UTF-8, huge lengths, and NULL frees must be rejected or no-op safely.
        // SAFETY: Intentional boundary tests matching header contract.
        unsafe {
            agentnotes_ios_string_free(std::ptr::null_mut());
            agentnotes_ios_binding_free(std::ptr::null_mut());

            let empty_root = take_json(agentnotes_ios_toggle_pin_json(
                std::ptr::null(),
                0,
                "Nota.md".as_ptr(),
                "Nota.md".len(),
                true,
            ));
            assert_eq!(empty_root["ok"], false);

            let empty_vroot = take_json(agentnotes_ios_list_versions_json(
                std::ptr::null(),
                0,
                "Nota.md".as_ptr(),
                "Nota.md".len(),
            ));
            assert_eq!(empty_vroot["ok"], false);

            let null_ptr_nonzero = take_json(agentnotes_ios_scan_vault_json(
                std::ptr::null(),
                4,
                std::ptr::null(),
                0,
                std::ptr::null(),
                0,
            ));
            assert_eq!(null_ptr_nonzero["ok"], false);

            let huge_len = take_json(agentnotes_ios_inspect_text_json(
                root.as_ptr(),
                root.len(),
                std::ptr::null(),
                0,
                root.as_ptr(),
                (isize::MAX as usize) + 1,
            ));
            assert_eq!(huge_len["ok"], false);

            let bad_utf8: [u8; 2] = [0xff, 0xfe];
            let invalid_utf8 = take_json(agentnotes_ios_inspect_text_json(
                root.as_ptr(),
                root.len(),
                std::ptr::null(),
                0,
                bad_utf8.as_ptr(),
                bad_utf8.len(),
            ));
            assert_eq!(invalid_utf8["ok"], false);
        }

        // Disallowed chars & oversized body rejected on create.
        let bad_title = "Nota\u{202E}Oculta";
        let too_big = "x".repeat(usize::try_from(NOTE_READ_LIMIT).expect("fit") + 1);
        // SAFETY: Valid buffers passed for boundary verification.
        unsafe {
            let bad_name = take_json(agentnotes_ios_create_note_json(
                root.as_ptr(),
                root.len(),
                std::ptr::null(),
                0,
                bad_title.as_ptr(),
                bad_title.len(),
                std::ptr::null(),
                0,
            ));
            assert_eq!(bad_name["ok"], false);

            let oversized = take_json(agentnotes_ios_create_note_json(
                root.as_ptr(),
                root.len(),
                std::ptr::null(),
                0,
                "Grande".as_ptr(),
                "Grande".len(),
                too_big.as_ptr(),
                too_big.len(),
            ));
            assert_eq!(oversized["ok"], false);
        }

        // Create folder + note, pin + exclude, inspect, save with NULL binding_inout, and read version.
        let rel_folder = "Trabalho/Projetos";
        let note_rel = "Trabalho/Projetos/Plano.md";
        // SAFETY: Valid UTF-8 buffers passed to FFI entrypoints.
        unsafe {
            let mk = take_json(agentnotes_ios_create_folder_json(
                root.as_ptr(),
                root.len(),
                rel_folder.as_ptr(),
                rel_folder.len(),
            ));
            assert_eq!(mk["ok"], true);

            let created = take_json(agentnotes_ios_create_note_json(
                root.as_ptr(),
                root.len(),
                rel_folder.as_ptr(),
                rel_folder.len(),
                "Plano".as_ptr(),
                "Plano".len(),
                std::ptr::null(),
                0,
            ));
            assert_eq!(created["path"], note_rel);

            assert_eq!(
                take_json(agentnotes_ios_toggle_pin_json(
                    root.as_ptr(),
                    root.len(),
                    note_rel.as_ptr(),
                    note_rel.len(),
                    true,
                ))["ok"],
                true
            );
            assert_eq!(
                take_json(agentnotes_ios_toggle_exclude_json(
                    root.as_ptr(),
                    root.len(),
                    note_rel.as_ptr(),
                    note_rel.len(),
                    true,
                ))["ok"],
                true
            );

            let inspect_body = "# Título\nVeja [[Outra]]\n";
            let inspected = take_json(agentnotes_ios_inspect_text_json(
                root.as_ptr(),
                root.len(),
                note_rel.as_ptr(),
                note_rel.len(),
                inspect_body.as_ptr(),
                inspect_body.len(),
            ));
            assert_eq!(inspected["ok"], true);
            assert_eq!(inspected["headings"][0]["text"], "Título");
            assert_eq!(inspected["wikilinks"][0]["target"], "Outra");

            let saved = take_json(agentnotes_ios_save_note_json(
                root.as_ptr(),
                root.len(),
                vroot.as_ptr(),
                vroot.len(),
                note_rel.as_ptr(),
                note_rel.len(),
                std::ptr::null_mut(),
                inspect_body.as_ptr(),
                inspect_body.len(),
            ));
            assert_eq!(saved["ok"], true);
            assert_eq!(saved["versionRecorded"], true);

            let versions = take_json(agentnotes_ios_list_versions_json(
                vroot.as_ptr(),
                vroot.len(),
                note_rel.as_ptr(),
                note_rel.len(),
            ));
            let vpath = versions["versions"][0]["path"].as_str().expect("vpath");
            let vtext = take_json(agentnotes_ios_read_version_json(
                vroot.as_ptr(),
                vroot.len(),
                vpath.as_ptr(),
                vpath.len(),
            ));
            assert_eq!(vtext["ok"], true);
            assert_eq!(vtext["text"], inspect_body);

            // Rename carries exclusion to new path and clears old pin cleanly.
            let renamed = take_json(agentnotes_ios_rename_note_json(
                root.as_ptr(),
                root.len(),
                note_rel.as_ptr(),
                note_rel.len(),
                "Plano Final".as_ptr(),
                "Plano Final".len(),
                false,
            ));
            assert_eq!(renamed["ok"], true);
            let new_rel = "Trabalho/Projetos/Plano Final.md";
            let read_new = take_json(agentnotes_ios_read_note_json(
                root.as_ptr(),
                root.len(),
                new_rel.as_ptr(),
                new_rel.len(),
                std::ptr::null_mut(),
            ));
            assert_eq!(read_new["pinned"], true);
            assert_eq!(read_new["excluded"], true);
        }
    }

    #[test]
    fn symlinks_duplicate_titles_and_consecutive_trash_preserve_safety() {
        use std::os::unix::fs::PermissionsExt as _;

        let vault_dir = tempfile::tempdir().expect("vault");
        let outside_dir = tempfile::tempdir().expect("outside");
        let root = vault_dir.path().to_str().expect("utf8 vault");
        let outside_note = outside_dir.path().join("Segredo.md");
        fs::write(&outside_note, "SECRET_CONTENT").expect("seed outside");

        // Intermediate symlinked folder inside vault must be refused on read, save, create, rename, trash.
        std::os::unix::fs::symlink(outside_dir.path(), vault_dir.path().join("LinkDir"))
            .expect("symlink dir");
        // Final symlinked file inside vault must also be refused on read & save.
        std::os::unix::fs::symlink(&outside_note, vault_dir.path().join("Leak.md"))
            .expect("symlink file");

        // SAFETY: Valid UTF-8 buffers passed to FFI entrypoints.
        unsafe {
            for rel in ["LinkDir/Segredo.md", "Leak.md"] {
                let read = take_json(agentnotes_ios_read_note_json(
                    root.as_ptr(),
                    root.len(),
                    rel.as_ptr(),
                    rel.len(),
                    std::ptr::null_mut(),
                ));
                assert_eq!(read["ok"], false, "symlink read must fail: {rel}");

                let save = take_json(agentnotes_ios_save_note_json(
                    root.as_ptr(),
                    root.len(),
                    std::ptr::null(),
                    0,
                    rel.as_ptr(),
                    rel.len(),
                    std::ptr::null_mut(),
                    "tamper".as_ptr(),
                    "tamper".len(),
                ));
                assert_eq!(save["ok"], false, "symlink save must fail: {rel}");
            }
            assert_eq!(
                fs::read_to_string(&outside_note).expect("read outside"),
                "SECRET_CONTENT"
            );

            // Duplicate note title in another folder keeps [[Duplicada]] links untouched on rename.
            for (folder, body) in [
                ("A", "# Duplicada\nA\n"),
                ("B", "# Duplicada\nB\n"),
                ("", "# Ref\nLigado a [[Duplicada]].\n"),
            ] {
                let title = if folder.is_empty() {
                    "Ref"
                } else {
                    "Duplicada"
                };
                let created = take_json(agentnotes_ios_create_note_json(
                    root.as_ptr(),
                    root.len(),
                    folder.as_ptr(),
                    folder.len(),
                    title.as_ptr(),
                    title.len(),
                    body.as_ptr(),
                    body.len(),
                ));
                assert_eq!(created["ok"], true);
            }
            let renamed = take_json(agentnotes_ios_rename_note_json(
                root.as_ptr(),
                root.len(),
                "A/Duplicada.md".as_ptr(),
                "A/Duplicada.md".len(),
                "Renomeada".as_ptr(),
                "Renomeada".len(),
                true,
            ));
            assert_eq!(renamed["ok"], true);
            assert_eq!(renamed["rewrittenNotes"], 0);
            assert!(
                fs::read_to_string(vault_dir.path().join("Ref.md"))
                    .expect("ref")
                    .contains("[[Duplicada]]")
            );

            // Trashing two same-named notes in sequence must preserve both in 0o700 Trash/.
            let create_other = take_json(agentnotes_ios_create_note_json(
                root.as_ptr(),
                root.len(),
                "B".as_ptr(),
                "B".len(),
                "Igual".as_ptr(),
                "Igual".len(),
                "from B".as_ptr(),
                "from B".len(),
            ));
            assert_eq!(create_other["ok"], true);
            let create_root = take_json(agentnotes_ios_create_note_json(
                root.as_ptr(),
                root.len(),
                std::ptr::null(),
                0,
                "Igual".as_ptr(),
                "Igual".len(),
                "from root".as_ptr(),
                "from root".len(),
            ));
            assert_eq!(create_root["ok"], true);

            assert_eq!(
                take_json(agentnotes_ios_trash_note_json(
                    root.as_ptr(),
                    root.len(),
                    "Igual.md".as_ptr(),
                    "Igual.md".len(),
                ))["ok"],
                true
            );
            assert_eq!(
                take_json(agentnotes_ios_trash_note_json(
                    root.as_ptr(),
                    root.len(),
                    "B/Igual.md".as_ptr(),
                    "B/Igual.md".len(),
                ))["ok"],
                true
            );
        }

        let trash_mode = fs::metadata(vault_dir.path().join("Trash"))
            .expect("trash meta")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(trash_mode, 0o700);
        assert_eq!(
            fs::read_to_string(vault_dir.path().join("Trash/Igual.md")).expect("first trashed"),
            "from root"
        );
        assert_eq!(
            fs::read_to_string(vault_dir.path().join("Trash/Igual 2.md")).expect("second trashed"),
            "from B"
        );
    }

    #[test]
    #[ignore = "release benchmark, run with --ignored --nocapture"]
    fn bench_scan_200_and_headings_1000() {
        use std::fmt::Write as _;
        use std::hint::black_box;
        use std::time::Instant;

        let dir = tempfile::tempdir().expect("tempdir");
        for i in 0..200 {
            let folder = format!("pasta{}", i % 10);
            let sub = dir.path().join(&folder);
            fs::create_dir_all(&sub).expect("mkdir");
            let mut body = String::with_capacity(4096);
            let _ = writeln!(body, "# Nota {i}\n");
            for j in 0..40 {
                let _ = writeln!(
                    body,
                    "Linha {j} da nota {i} com link [[Nota {}]] e texto comum de exemplo.",
                    (i + 1) % 200
                );
            }
            fs::write(sub.join(format!("Nota_{i:03}.md")), body).expect("write note");
        }
        let root = dir.path().to_string_lossy().into_owned();
        let mut min_scan_ns = u128::MAX;
        for _ in 0..5 {
            let start = Instant::now();
            // SAFETY: Valid UTF-8 slices passed to FFI entrypoint.
            let resp = unsafe {
                take_json(agentnotes_ios_scan_vault_json(
                    root.as_ptr(),
                    root.len(),
                    "".as_ptr(),
                    0,
                    "".as_ptr(),
                    0,
                ))
            };
            min_scan_ns = min_scan_ns.min(start.elapsed().as_nanos());
            assert_eq!(resp["ok"], true);
            assert_eq!(resp["notes"].as_array().map(Vec::len), Some(200));
        }

        let mut big_md = String::with_capacity(120_000);
        for h in 0..1000 {
            let _ = writeln!(big_md, "## Secao {h}");
            let _ = writeln!(
                big_md,
                "Paragrafo de detalhe para secao {h} com palavras adicionais para medir linhas."
            );
        }
        let mut min_head_ns = u128::MAX;
        for _ in 0..5 {
            let start = Instant::now();
            let headings = black_box(extract_headings(black_box(&big_md)));
            min_head_ns = min_head_ns.min(start.elapsed().as_nanos());
            assert_eq!(headings.len(), 1000);
            assert_eq!(headings[999].line, 1999);
        }

        println!("ios_scan_200_ns={min_scan_ns} headings_1000_ns={min_head_ns}");
    }
}
