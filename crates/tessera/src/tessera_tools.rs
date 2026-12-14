//! Tessera-only BBEdit-inspired power features (`docs/specs/bbedit-features/spec.md`):
//! Command Palette, Open File by Name, Open Counterpart, Pattern Playground, Extract Matches,
//! Process Lines Containing, Find & Select All, Highlight Patterns, native macOS Spell Checking
//! (`NSSpellChecker`), built-in Diff/Compare, Unix Text Filters, Zap Gremlins, Unicode/Quote
//! transforms, Power Text Transforms, Copy/Cut & Append, Paste & Match Indentation, Copy as
//! Styled HTML/RTF, Hex Dump, auto-soft-wrap long lines, and opt-in `.editorconfig` indentation.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fmt::Write as _;
use std::io::Write as _;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use editor::{
    Editor, EditorEvent, HighlightKey, MultiBufferOffset, SelectionEffects, scroll::Autoscroll,
};
use gpui::{
    Action, App, AppContext as _, BorrowAppContext as _, ClipboardItem, Context, Entity, EntityId,
    Global, Hsla, Subscription, Task, WeakEntity, Window, actions,
};
use language::{Buffer, BufferEvent, BufferSnapshot, language_settings::SoftWrap};
use npp_core::doc::{self, Applied, Eol, Format};
use npp_core::formats::langs::LangType;
use npp_core::inspect::{
    IndentConfig, IndentStyle, editorconfig_for_path, find_counterpart, unified_diff,
};
use npp_core::search::{Mode, Options, Searcher};
use npp_core::text_tools::{
    CanonizeOptions, ColumnOp, DedupOptions, LineAction, TransformOp, ZapMode, ZapTarget, canonize,
    csv_columns, extract_matches, hard_wrap, hex_dump, paste_match_indentation,
    prefix_suffix_lines, process_duplicate_lines, process_lines_containing, sort_lines_by_regex,
    styled_html_export, styled_rtf_export, transform_text, zap_gremlins,
};
use serde::{Deserialize, Serialize};
use settings::{LocalSettingsKind, LocalSettingsPath, SettingsStore, WorktreeId};
use util::rel_path::RelPath;
use workspace::item::Item as _;
use workspace::notifications::NotificationId;
use workspace::{MultiWorkspace, Toast, Workspace};

use crate::tessera_defaults::{
    AUTO_WRAP_LONG_LINES, HONOR_EDITORCONFIG_INDENT, SPELL_CHECK_AS_YOU_TYPE,
};

/// Maximum document byte size scanned by live Highlight Patterns and Spell Checking (`T1` DoS cap).
const LIVE_SCAN_LIMIT: usize = 1 << 20;
const HIGHLIGHT_MATCH_LIMIT: usize = 4096;
const HIGHLIGHT_TIME_LIMIT: Duration = Duration::from_millis(8);
/// Maximum stdout bytes accepted from a Unix Text Filter (`MAC-FILTER-1`).
const FILTER_STDOUT_CAP: usize = 16 << 20;
/// Maximum runtime for a Unix Text Filter (`MAC-FILTER-1`).
const FILTER_TIMEOUT: Duration = Duration::from_secs(15);
/// How long a killed filter's group is signalled again while a member other than its shell remains.
const FILTER_GROUP_DRAIN: Duration = Duration::from_millis(500);
/// The stderr a failed filter's report keeps; the rest is read and dropped.
const FILTER_STDERR_CAP: usize = 64 << 10;
/// The most input one poll pass writes, so a large stdin never holds up the deadline or the
/// drains.
const FILTER_STDIN_CHUNK: usize = 8 << 10;
/// Line length threshold for `autoWrapLongLines` (`MAC-ERG-1`).
const LONG_LINE_THRESHOLD: usize = 8192;
/// Maximum formatted output bytes for a Hex Dump tab (`MAC-INSPECT-1`).
const HEX_DUMP_LIMIT: usize = 4 << 20;
/// Maximum file size read for Compare Against Disk / `tessera diff` (`T1` DoS cap).
const DIFF_FILE_CAP: u64 = 32 << 20;
/// Base `HighlightKey::HighlightsTreeView` slot for Highlight Patterns (marks use 0..6, spell uses 99).
const HIGHLIGHT_PATTERN_BASE_KEY: usize = 100;
const SPELL_HIGHLIGHT_KEY: usize = 99;
const HIGHLIGHT_RULES_FILE: &str = "tessera-highlight-patterns.json";
const MAX_RULES_BYTES: usize = 512 * 1024;
const TEXT_FILTERS_SUBDIR: &str = "Text Filters";
const MAX_SAVED_FILTER_BYTES: usize = 1 << 20;

actions!(
    tessera_tools,
    [
        /// Opens the searchable Command Palette across all Notepad++ and Tessera commands.
        OpenCommandPalette,
        /// Fuzzy-opens a file from open tabs, Folder as Workspace, or Project Panels.
        OpenFileByName,
        /// Switches to or opens the sibling counterpart file (e.g. .h <-> .cpp, .ts <-> .test.ts).
        OpenCounterpart,
        /// Opens the interactive Boost.Regex Pattern Playground.
        OpenPatternPlayground,
        /// Extracts every match of the active Find query into a new untitled document.
        ExtractMatches,
        /// Prompts to extract or delete lines matching/not matching a query.
        ProcessLinesContainingAction,
        /// Selects every match of the active Find query as multi-selections.
        FindAndSelectAll,
        /// Opens the persistent Highlight Patterns editor.
        OpenHighlightPatterns,
        /// Compares Main and Sub View (or the top two tabs) into a Diff tab.
        CompareActiveViews,
        /// Compares the active document buffer against its current bytes on disk.
        CompareAgainstDisk,
        /// Pipes selection (or document) through a local Unix command or Text Filter script.
        ApplyUnixTextFilter,
        /// Pipes clipboard through a local Unix command or Text Filter script and pastes result.
        PasteUsingFilter,
        /// Opens Zap Gremlins options to clean control, NUL, zero-width, or non-ASCII characters.
        ZapGremlinsAction,
        /// Precompose Unicode (NFC).
        PrecomposeUnicode,
        /// Decompose Unicode (NFD).
        DecomposeUnicode,
        /// Strip combining diacritical marks.
        StripDiacriticals,
        /// Convert text to printable ASCII equivalents.
        ConvertToAscii,
        /// Normalize Unicode spaces (NBSP, thin spaces) to ASCII spaces.
        NormalizeSpaces,
        /// Convert straight quotes to typographic quotes.
        EducateQuotes,
        /// Convert typographic quotes to straight ASCII quotes.
        StraightenQuotes,
        /// Sort lines using a Boost regex capture key.
        RegexSortLines,
        /// Deduplicate lines using a Boost regex capture key.
        RegexDedupLines,
        /// Manipulate delimiter-separated (CSV/TSV) columns.
        CsvColumnsAction,
        /// Batch search-and-replace driven by a 2-column lookup table.
        CanonizeAction,
        /// Prefix and/or suffix every line in selection or document.
        PrefixSuffixLinesAction,
        /// Word-boundary hard wrap with optional quote-prefix preservation.
        HardWrapAction,
        /// Copies selection and appends it to the current clipboard text.
        CopyAndAppend,
        /// Cuts selection and appends it to the current clipboard text.
        CutAndAppend,
        /// Pastes clipboard text re-indented to match the current line's indentation.
        PasteMatchIndentation,
        /// Copies syntax-highlighted selection as HTML to the pasteboard.
        CopyAsStyledHtml,
        /// Copies syntax-highlighted selection as RTF to the pasteboard.
        CopyAsStyledRtf,
        /// Opens a read-only canonical hex + ASCII dump of the active document.
        HexDumpDocument,
        /// Toggles native macOS NSSpellChecker highlighting on/off.
        ToggleSpellCheck,
        /// Selects the next misspelled word using macOS NSSpellChecker.
        FindNextMisspelledWord,
    ]
);

/// Shared catalogue of Tessera-only commands (exact spec labels) for both `menus.rs` and the Command Palette.
pub(crate) type ActionCtor = fn() -> Box<dyn Action>;

pub(crate) const TESSERA_COMMANDS: &[(&str, &str, ActionCtor)] = &[
    ("Tessera", "Command Palette…", || {
        Box::new(OpenCommandPalette)
    }),
    ("Tessera", "Open File by Name…", || {
        Box::new(OpenFileByName)
    }),
    ("Tessera", "Open Counterpart", || Box::new(OpenCounterpart)),
    ("Tessera", "Pattern Playground…", || {
        Box::new(OpenPatternPlayground)
    }),
    ("Tessera", "Extract Matches to New Document", || {
        Box::new(ExtractMatches)
    }),
    ("Tessera", "Process Lines Containing…", || {
        Box::new(ProcessLinesContainingAction)
    }),
    ("Tessera", "Find & Select All", || {
        Box::new(FindAndSelectAll)
    }),
    ("Tessera", "Highlight Patterns…", || {
        Box::new(OpenHighlightPatterns)
    }),
    ("Tessera", "Compare Active Views", || {
        Box::new(CompareActiveViews)
    }),
    ("Tessera", "Compare Against Disk File", || {
        Box::new(CompareAgainstDisk)
    }),
    ("Tessera", "Apply Unix Text Filter…", || {
        Box::new(ApplyUnixTextFilter)
    }),
    ("Tessera", "Paste Using Filter…", || {
        Box::new(PasteUsingFilter)
    }),
    ("Tessera › Text & Unicode", "Zap Gremlins…", || {
        Box::new(ZapGremlinsAction)
    }),
    (
        "Tessera › Text & Unicode",
        "Precompose Unicode (NFC)",
        || Box::new(PrecomposeUnicode),
    ),
    (
        "Tessera › Text & Unicode",
        "Decompose Unicode (NFD)",
        || Box::new(DecomposeUnicode),
    ),
    ("Tessera › Text & Unicode", "Strip Diacriticals", || {
        Box::new(StripDiacriticals)
    }),
    ("Tessera › Text & Unicode", "Convert to ASCII", || {
        Box::new(ConvertToAscii)
    }),
    (
        "Tessera › Text & Unicode",
        "Normalize Spaces (NBSP → space)",
        || Box::new(NormalizeSpaces),
    ),
    ("Tessera › Text & Unicode", "Educate Quotes", || {
        Box::new(EducateQuotes)
    }),
    ("Tessera › Text & Unicode", "Straighten Quotes", || {
        Box::new(StraightenQuotes)
    }),
    (
        "Tessera › Text & Unicode",
        "Regex-Keyed Sort Lines…",
        || Box::new(RegexSortLines),
    ),
    (
        "Tessera › Text & Unicode",
        "Regex-Keyed Deduplicate Lines…",
        || Box::new(RegexDedupLines),
    ),
    ("Tessera › Text & Unicode", "CSV / TSV Columns…", || {
        Box::new(CsvColumnsAction)
    }),
    ("Tessera › Text & Unicode", "Canonize…", || {
        Box::new(CanonizeAction)
    }),
    (
        "Tessera › Text & Unicode",
        "Prefix / Suffix Lines…",
        || Box::new(PrefixSuffixLinesAction),
    ),
    ("Tessera › Text & Unicode", "Hard Wrap…", || {
        Box::new(HardWrapAction)
    }),
    ("Tessera › Clipboard & Export", "Copy & Append", || {
        Box::new(CopyAndAppend)
    }),
    ("Tessera › Clipboard & Export", "Cut & Append", || {
        Box::new(CutAndAppend)
    }),
    (
        "Tessera › Clipboard & Export",
        "Paste & Match Indentation",
        || Box::new(PasteMatchIndentation),
    ),
    (
        "Tessera › Clipboard & Export",
        "Copy as Styled HTML",
        || Box::new(CopyAsStyledHtml),
    ),
    (
        "Tessera › Clipboard & Export",
        "Copy as Styled RTF",
        || Box::new(CopyAsStyledRtf),
    ),
    ("Tessera", "Hex Dump Front Document", || {
        Box::new(HexDumpDocument)
    }),
    ("Tessera", "Toggle Spell Check", || {
        Box::new(ToggleSpellCheck)
    }),
    ("Tessera", "Find Next Misspelled Word", || {
        Box::new(FindNextMisspelledWord)
    }),
];

/// One persistent Highlight Pattern rule (`MAC-HL-1`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct HighlightRule {
    pub(crate) name: String,
    pub(crate) pattern: String,
    pub(crate) regex: bool,
    pub(crate) match_case: bool,
    pub(crate) enabled: bool,
    /// `0xRRGGBBAA` color tint.
    pub(crate) rgba: u32,
}

/// An off-thread Highlight Patterns scan and what it scans: a repaint with the same buffer,
/// version and rules keeps it rather than starting another.
struct ScanTask {
    scan_gen: u64,
    buffer_id: EntityId,
    /// Whether a buffer is still at the scanned version (`clock::Global`, which Tessera cannot
    /// name without depending on `clock`).
    at_scanned_version: Box<dyn Fn(&Buffer) -> bool>,
    rules_revision: u64,
    rules: Vec<HighlightRule>,
    cancel: Arc<AtomicBool>,
    _task: Task<()>,
}

#[derive(Default)]
pub(crate) struct ToolsState {
    pub(crate) rules: Vec<HighlightRule>,
    /// Bumped when `save_rules` updates `rules`.
    rules_revision: u64,
    editors: Vec<WeakEntity<Editor>>,
    /// Per-editor spellcheck & highlight subscriptions.
    subscriptions: HashMap<EntityId, Vec<Subscription>>,
    /// Highest Highlight Patterns layer count painted on each editor so deleted rules clear cleanly.
    painted_layers: HashMap<EntityId, usize>,
    /// Synthesized indent-only `.editorconfig` overrides per worktree directory.
    editorconfig_rules: HashMap<(WorktreeId, Arc<RelPath>), BTreeMap<String, IndentConfig>>,
    /// Per editor, its buffer and the Highlight Patterns rules switched off there because a find
    /// ran into Boost's complexity cap, until the buffer is edited or the rule changes (security
    /// audit run 2, `highlight-regex-aggregate-unbounded`).
    capped: HashMap<EntityId, (EntityId, Vec<HighlightRule>)>,
    /// Active off-thread pattern scan per editor; replacing or dropping cancels older scans.
    scan_tasks: HashMap<EntityId, ScanTask>,
    next_scan_gen: u64,
}

impl Global for ToolsState {}

/// Lists executable regular files inside `<settings>/Text Filters/` directly through the bound
/// settings-door descriptor, requiring owner-only write permissions and no extended ACLs on the
/// settings root, its ancestors, `Text Filters/`, and each script (`MAC-FILTER-1`).
pub(crate) fn list_text_filters(cx: &App) -> Vec<OsString> {
    cx.try_global::<crate::themes::Themes>()
        .and_then(|t| t.root.as_ref())
        .and_then(|root| {
            root.list_verified_executables(OsStr::new(TEXT_FILTERS_SUBDIR))
                .ok()
        })
        .unwrap_or_default()
}

/// Reads an approved saved Text Filter's exact bytes directly through the bound settings-door
/// descriptor (`O_NOFOLLOW_ANY`) after verifying ownership, non-group/world-writable permissions,
/// and absence of extended ACLs across the settings root, all ancestors, `Text Filters/`, and the
/// opened file descriptor.
fn read_verified_saved_filter(name: &OsStr, cx: &App) -> Result<Vec<u8>, String> {
    let Some(root) = cx
        .try_global::<crate::themes::Themes>()
        .and_then(|t| t.root.as_ref())
    else {
        return Err("Settings folder is unavailable".into());
    };
    root.read_verified_executable(
        OsStr::new(TEXT_FILTERS_SUBDIR),
        name,
        MAX_SAVED_FILTER_BYTES,
    )
    .map_err(|e| format!("Settings door refused saved filter: {e}"))
}

fn load_rules_from_disk(cx: &App) -> Vec<HighlightRule> {
    let Some(root) = cx
        .try_global::<crate::themes::Themes>()
        .and_then(|t| t.root.as_ref())
    else {
        return Vec::new();
    };
    let Ok(bytes) = root.read(Path::new(HIGHLIGHT_RULES_FILE), MAX_RULES_BYTES) else {
        return Vec::new();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

/// Persists Highlight Patterns via the settings door (`0600`, atomic rename, `O_NOFOLLOW_ANY`),
/// updating live state only if the write succeeds.
pub(crate) fn save_rules(rules: Vec<HighlightRule>, cx: &mut App) -> Result<(), String> {
    let json = serde_json::to_vec_pretty(&rules)
        .map_err(|e| format!("Failed to encode highlight rules: {e}"))?;
    if json.len() > MAX_RULES_BYTES {
        return Err(format!(
            "Highlight rules exceed {} KiB storage limit",
            MAX_RULES_BYTES >> 10
        ));
    }
    if let Some(root) = cx
        .try_global::<crate::themes::Themes>()
        .and_then(|t| t.root.as_ref())
    {
        root.write_private(Path::new(HIGHLIGHT_RULES_FILE), &json)
            .map_err(|e| format!("Could not save highlight rules: {e}"))?;
    }
    if cx.has_global::<ToolsState>() {
        let state = cx.global_mut::<ToolsState>();
        state.rules_revision += 1;
        state.rules = rules;
        // A rule changed or removed leaves the capped state it had (security audit run 2).
        state.capped.retain(|_, (_, capped)| {
            capped.retain(|rule| state.rules.contains(rule));
            !capped.is_empty()
        });
    }
    repaint_all_editors(cx);
    Ok(())
}

pub(crate) fn highlight_rules(cx: &App) -> Vec<HighlightRule> {
    cx.try_global::<ToolsState>()
        .map(|s| s.rules.clone())
        .unwrap_or_default()
}

/// Clears all synthesized `.editorconfig` indentation overrides when the preference is turned off.
pub(crate) fn clear_editorconfig_overrides(cx: &mut App) {
    let keys: Vec<(WorktreeId, Arc<RelPath>)> = cx
        .try_global::<ToolsState>()
        .map(|s| s.editorconfig_rules.keys().cloned().collect())
        .unwrap_or_default();
    if cx.has_global::<ToolsState>() {
        cx.global_mut::<ToolsState>().editorconfig_rules.clear();
    }
    if !keys.is_empty() && cx.has_global::<SettingsStore>() {
        cx.update_global::<SettingsStore, _>(|store, cx| {
            for (worktree_id, dir_rel) in keys {
                let _ = store.set_local_settings(
                    worktree_id,
                    LocalSettingsPath::InWorktree(dir_rel),
                    LocalSettingsKind::Editorconfig,
                    None,
                    cx,
                );
            }
        });
        cx.refresh_windows();
    }
}

/// Initializes Highlight Patterns, Spell Checking, auto-soft-wrap long lines, and `.editorconfig`.
pub(crate) fn init(cx: &mut App) {
    let rules = if cfg!(test) {
        Vec::new()
    } else {
        load_rules_from_disk(cx)
    };
    cx.set_global(ToolsState {
        rules,
        rules_revision: 0,
        editors: Vec::new(),
        subscriptions: HashMap::new(),
        painted_layers: HashMap::new(),
        editorconfig_rules: HashMap::new(),
        capped: HashMap::new(),
        scan_tasks: HashMap::new(),
        next_scan_gen: 0,
    });
    cx.observe_new(|editor: &mut Editor, _window, cx: &mut Context<Editor>| {
        if !editor.mode().is_full() {
            return;
        }
        let weak = cx.entity().downgrade();
        let editor_id = cx.entity().entity_id();
        cx.update_global(|state: &mut ToolsState, _| {
            state.editors.retain(|e| e.upgrade().is_some());
            let alive: HashSet<EntityId> = state
                .editors
                .iter()
                .map(|e| e.entity_id())
                .chain(std::iter::once(editor_id))
                .collect();
            state.subscriptions.retain(|id, _| alive.contains(id));
            state.painted_layers.retain(|id, _| alive.contains(id));
            state.capped.retain(|id, _| alive.contains(id));
            state.scan_tasks.retain(|id, task| {
                let keep = alive.contains(id);
                if !keep {
                    task.cancel.store(true, Ordering::Relaxed);
                }
                keep
            });
            state.editors.push(weak.clone());
        });
        apply_editor_open_ergonomics(editor, cx);
        repaint_editor_overlays(editor, cx);
        let Some(buffer) = editor.buffer().read(cx).as_singleton() else {
            return;
        };
        let sub_buf = cx.subscribe(&buffer, |editor, _, event, cx| {
            if matches!(event, BufferEvent::Reparsed) {
                repaint_editor_overlays(editor, cx);
            }
        });
        let sub_ed = cx.subscribe(&cx.entity(), |editor, _, event, cx| {
            if matches!(event, EditorEvent::BufferEdited) {
                let editor_id = cx.entity().entity_id();
                cx.update_global(|state: &mut ToolsState, _| state.capped.remove(&editor_id));
                repaint_editor_overlays(editor, cx);
            }
        });
        cx.update_global(|state: &mut ToolsState, _| {
            state.subscriptions.insert(editor_id, vec![sub_buf, sub_ed]);
        });
    })
    .detach();
}

fn is_document_buffer(buffer: &Entity<Buffer>, cx: &App) -> bool {
    crate::documents::global(cx).is_some_and(|docs| docs.format_of(buffer, cx).is_some())
}

fn escape_editorconfig_glob(name: &str) -> Option<String> {
    if name.contains('\n') || name.contains('\r') {
        return None;
    }
    let mut out = String::with_capacity(name.len());
    for ch in name.chars() {
        if matches!(ch, '\\' | '[' | ']' | '*' | '?' | '{' | '}' | '#' | ';') {
            out.push('\\');
        }
        out.push(ch);
    }
    Some(out)
}

fn render_indent_only_editorconfig(entries: &BTreeMap<String, IndentConfig>) -> String {
    let mut out = String::from("root = true\n");
    for (name, cfg) in entries {
        let Some(escaped) = escape_editorconfig_glob(name) else {
            continue;
        };
        let _ = writeln!(out, "[{escaped}]");
        if let Some(style) = cfg.style {
            let value = match style {
                IndentStyle::Spaces => "space",
                IndentStyle::Tabs => "tab",
            };
            let _ = writeln!(out, "indent_style = {value}");
        }
        if let Some(size) = cfg.tab_size {
            let _ = writeln!(out, "indent_size = {size}");
            let _ = writeln!(out, "tab_width = {size}");
        }
    }
    out
}

fn snapshot_has_long_line(snap: &BufferSnapshot, threshold: usize) -> bool {
    // At most four UTF-8 bytes per scalar. The rope maintains this maximum on edit.
    if (snap.as_rope().summary().longest_row_chars as usize).saturating_mul(4) <= threshold {
        return false;
    }
    let mut current_len = 0usize;
    for chunk in snap.as_rope().chunks() {
        for &byte in chunk.as_bytes() {
            if byte == b'\n' || byte == b'\r' {
                current_len = 0;
            } else {
                current_len += 1;
                if current_len > threshold {
                    return true;
                }
            }
        }
    }
    false
}

/// Applies `autoWrapLongLines` and opt-in `.editorconfig` indentation on newly opened document
/// editors (`MAC-ERG-1`), without altering Notepad++'s global settings or `ENC-EOL-1` on save.
fn apply_editor_open_ergonomics(editor: &mut Editor, cx: &mut Context<Editor>) {
    let Some(buffer) = editor.buffer().read(cx).as_singleton() else {
        return;
    };
    if !is_document_buffer(&buffer, cx) {
        return;
    }
    let is_large =
        crate::documents::global(cx).is_some_and(|docs| docs.is_large(buffer.entity_id()));
    if is_large {
        return;
    }
    if AUTO_WRAP_LONG_LINES.get(cx) {
        let snap = buffer.read(cx).snapshot();
        if snapshot_has_long_line(&snap, LONG_LINE_THRESHOLD) {
            editor.set_soft_wrap_mode(SoftWrap::EditorWidth, cx);
        }
    }
    if HONOR_EDITORCONFIG_INDENT.get(cx)
        && let Some(file) = buffer.read(cx).file().cloned()
        && let Some(local) = file.as_local()
    {
        let abs_path = local.abs_path(cx);
        let worktree_id = file.worktree_id(cx);
        let dir_rel: Arc<RelPath> = file
            .path()
            .parent()
            .map(Into::into)
            .unwrap_or_else(|| RelPath::empty().into());
        let Some(file_name) = abs_path
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| !n.contains('\n') && !n.contains('\r'))
            .map(str::to_owned)
        else {
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn(async move |_, cx| {
            let cfg = bg
                .spawn(async move { editorconfig_for_path(&abs_path, 16) })
                .await;
            if cfg.style.is_none() && cfg.tab_size.is_none() {
                return;
            }
            cx.update(|cx| {
                if !HONOR_EDITORCONFIG_INDENT.get(cx) {
                    return;
                }
                let snippet = cx.update_global(|state: &mut ToolsState, _| {
                    let bucket = state
                        .editorconfig_rules
                        .entry((worktree_id, dir_rel.clone()))
                        .or_default();
                    bucket.insert(file_name, cfg);
                    render_indent_only_editorconfig(bucket)
                });
                cx.update_global::<SettingsStore, _>(|store, cx| {
                    let _ = store.set_local_settings(
                        worktree_id,
                        LocalSettingsPath::InWorktree(dir_rel),
                        LocalSettingsKind::Editorconfig,
                        Some(&snippet),
                        cx,
                    );
                });
                cx.refresh_windows();
            });
        })
        .detach();
    }
}

pub(crate) fn repaint_all_editors(cx: &mut App) {
    let editors: Vec<Entity<Editor>> = cx
        .try_global::<ToolsState>()
        .map(|s| s.editors.iter().filter_map(WeakEntity::upgrade).collect())
        .unwrap_or_default();
    for editor in editors {
        editor.update(cx, repaint_editor_overlays);
    }
}

struct ScanOutcome {
    layers: Vec<(usize, u32, Vec<Range<usize>>)>,
    capped: Vec<HighlightRule>,
    painted_max: usize,
}

fn cancel_scan(editor_id: EntityId, cx: &mut App) {
    if cx.has_global::<ToolsState>()
        && let Some(task) = cx.global_mut::<ToolsState>().scan_tasks.remove(&editor_id)
    {
        task.cancel.store(true, Ordering::Relaxed);
    }
}

fn clear_pattern_highlights(
    editor: &mut Editor,
    editor_id: EntityId,
    rule_count: usize,
    cx: &mut Context<Editor>,
) {
    let prev_layers = cx
        .try_global::<ToolsState>()
        .and_then(|s| s.painted_layers.get(&editor_id).copied())
        .unwrap_or(0);
    let clear_count = prev_layers.max(rule_count);
    for idx in 0..clear_count {
        editor.clear_background_highlights(
            HighlightKey::HighlightsTreeView(HIGHLIGHT_PATTERN_BASE_KEY + idx),
            cx,
        );
    }
}

fn update_spell_highlights(
    editor: &mut Editor,
    buffer: &Entity<Buffer>,
    spell_on: bool,
    cx: &mut Context<Editor>,
) {
    editor.clear_background_highlights(HighlightKey::HighlightsTreeView(SPELL_HIGHLIGHT_KEY), cx);
    if !spell_on {
        return;
    }
    let text = buffer.read(cx).text();
    let misspelled = find_misspelled_ranges(&text);
    if misspelled.is_empty() {
        return;
    }
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let anchors: Vec<Range<editor::Anchor>> = misspelled
        .into_iter()
        .map(|r| {
            snapshot.anchor_after(MultiBufferOffset(r.start))
                ..snapshot.anchor_before(MultiBufferOffset(r.end))
        })
        .collect();
    let color: Hsla = gpui::rgba(0xE5393544).into();
    editor.highlight_background(
        HighlightKey::HighlightsTreeView(SPELL_HIGHLIGHT_KEY),
        &anchors,
        move |_, _| color,
        cx,
    );
}

fn store_capped(
    state: &mut ToolsState,
    editor_id: EntityId,
    buffer_id: EntityId,
    capped: Vec<HighlightRule>,
) {
    if capped.is_empty() {
        state.capped.remove(&editor_id);
    } else {
        state.capped.insert(editor_id, (buffer_id, capped));
    }
}

fn scan_highlight_rules(
    text: &str,
    rules: &[HighlightRule],
    mut capped: Vec<HighlightRule>,
    cancel: &AtomicBool,
) -> ScanOutcome {
    let mut layers = Vec::new();
    let mut painted_max = 0usize;
    let mut remaining = HIGHLIGHT_MATCH_LIMIT;
    let deadline = Instant::now() + HIGHLIGHT_TIME_LIMIT;
    for (idx, rule) in rules.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) || remaining == 0 || Instant::now() >= deadline {
            break;
        }
        if !rule.enabled || rule.pattern.is_empty() || capped.contains(rule) {
            continue;
        }
        let opts = Options {
            mode: if rule.regex {
                Mode::Regex
            } else {
                Mode::Normal
            },
            match_case: rule.match_case,
            wrap: false,
            ..Options::default()
        };
        let Some(found) =
            highlight_matches(text, &rule.pattern, &opts, &mut remaining, deadline, cancel)
        else {
            capped.push(rule.clone());
            continue;
        };
        if !found.is_empty() {
            painted_max = idx + 1;
            layers.push((idx, rule.rgba, found));
        }
    }
    ScanOutcome {
        layers,
        capped,
        painted_max,
    }
}

fn apply_scan_outcome(
    editor: &mut Editor,
    buffer_id: EntityId,
    rules_revision: u64,
    rules_snapshot: &[HighlightRule],
    scan_gen: u64,
    outcome: ScanOutcome,
    cx: &mut Context<Editor>,
) {
    let editor_id = cx.entity().entity_id();
    if !cx.has_global::<ToolsState>() {
        return;
    }
    let matches_state = {
        let state = cx.global_mut::<ToolsState>();
        let Some(active) = state.scan_tasks.get(&editor_id) else {
            return;
        };
        if active.scan_gen != scan_gen {
            return;
        }
        state.scan_tasks.remove(&editor_id);
        if state.rules_revision != rules_revision || state.rules != rules_snapshot {
            false
        } else {
            state.painted_layers.insert(editor_id, outcome.painted_max);
            store_capped(state, editor_id, buffer_id, outcome.capped);
            true
        }
    };
    if !matches_state {
        return;
    }
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    for (idx, rgba, found) in outcome.layers {
        let anchors: Vec<_> = found
            .into_iter()
            .map(|r| {
                snapshot.anchor_after(MultiBufferOffset(r.start))
                    ..snapshot.anchor_before(MultiBufferOffset(r.end))
            })
            .collect();
        let color: Hsla = gpui::rgba(rgba).into();
        editor.highlight_background(
            HighlightKey::HighlightsTreeView(HIGHLIGHT_PATTERN_BASE_KEY + idx),
            &anchors,
            move |_, _| color,
            cx,
        );
    }
}

fn repaint_editor_overlays(editor: &mut Editor, cx: &mut Context<Editor>) {
    let Some(buffer) = editor.buffer().read(cx).as_singleton() else {
        return;
    };
    if !is_document_buffer(&buffer, cx) {
        return;
    }
    let editor_id = cx.entity().entity_id();
    let buffer_id = buffer.entity_id();
    let rules = highlight_rules(cx);
    let spell_on = SPELL_CHECK_AS_YOU_TYPE.get(cx);
    let any_active_rule = rules.iter().any(|r| r.enabled && !r.pattern.is_empty());
    let is_large = crate::documents::global(cx).is_some_and(|docs| docs.is_large(buffer_id));
    let buf_len = buffer.read(cx).len();
    if is_large || buf_len > LIVE_SCAN_LIMIT || (!any_active_rule && !spell_on) {
        cancel_scan(editor_id, cx);
        clear_pattern_highlights(editor, editor_id, rules.len(), cx);
        editor
            .clear_background_highlights(HighlightKey::HighlightsTreeView(SPELL_HIGHLIGHT_KEY), cx);
        if cx.has_global::<ToolsState>() {
            cx.global_mut::<ToolsState>()
                .painted_layers
                .insert(editor_id, 0);
        }
        return;
    }

    let same_scan_in_flight = cx.try_global::<ToolsState>().is_some_and(|state| {
        state.scan_tasks.get(&editor_id).is_some_and(|task| {
            let buf = buffer.read(cx);
            task.buffer_id == buffer_id
                && (task.at_scanned_version)(buf)
                && task.rules_revision == state.rules_revision
                && task.rules == rules
        })
    });
    if same_scan_in_flight {
        update_spell_highlights(editor, &buffer, spell_on, cx);
        return;
    }

    cancel_scan(editor_id, cx);
    clear_pattern_highlights(editor, editor_id, rules.len(), cx);
    update_spell_highlights(editor, &buffer, spell_on, cx);

    let version = buffer.read(cx).version();
    let mut capped: Vec<HighlightRule> = cx
        .try_global::<ToolsState>()
        .and_then(|state| state.capped.get(&editor_id))
        .filter(|(id, _)| *id == buffer_id)
        .map(|(_, capped)| capped.clone())
        .unwrap_or_default();
    capped.retain(|rule| rules.contains(rule));
    let any_scannable = rules
        .iter()
        .any(|r| r.enabled && !r.pattern.is_empty() && !capped.contains(r));
    if !any_scannable || !cx.has_global::<ToolsState>() {
        if cx.has_global::<ToolsState>() {
            let state = cx.global_mut::<ToolsState>();
            state.painted_layers.insert(editor_id, 0);
            store_capped(state, editor_id, buffer_id, capped);
        }
        return;
    }

    let text = buffer.read(cx).text();
    let (scan_gen, rules_revision) = {
        let state = cx.global_mut::<ToolsState>();
        state.next_scan_gen += 1;
        state.painted_layers.insert(editor_id, 0);
        (state.next_scan_gen, state.rules_revision)
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_bg = cancel.clone();
    let cancel_ui = cancel.clone();
    let rules_snapshot = rules.clone();
    let task_rules = rules_snapshot.clone();
    let scanned_version = version.clone();
    let task = cx.spawn(async move |weak_editor, cx| {
        let outcome = cx
            .background_spawn(
                async move { scan_highlight_rules(&text, &rules, capped, &cancel_bg) },
            )
            .await;
        if cancel_ui.load(Ordering::Relaxed) {
            return;
        }
        let _ = weak_editor.update(cx, |editor, cx| {
            let matches_buffer = editor.buffer().read(cx).as_singleton().is_some_and(|buf| {
                buf.entity_id() == buffer_id && buf.read(cx).version() == scanned_version
            });
            if matches_buffer {
                apply_scan_outcome(
                    editor,
                    buffer_id,
                    rules_revision,
                    &rules_snapshot,
                    scan_gen,
                    outcome,
                    cx,
                );
            } else {
                cancel_scan(cx.entity().entity_id(), cx);
            }
        });
    });
    cx.global_mut::<ToolsState>().scan_tasks.insert(
        editor_id,
        ScanTask {
            scan_gen,
            buffer_id,
            at_scanned_version: Box::new(move |buf| buf.version() == version),
            rules_revision,
            rules: task_rules,
            cancel,
            _task: task,
        },
    );
}

/// The matches of one rule, within the shared budget; None when a find ran into Boost's
/// complexity cap (`error_complexity`, `regex_traits_defaults.hpp:142`), which a regular
/// expression reaches only after its whole state budget, so the rule paints nothing.
fn highlight_matches(
    text: &str,
    pattern: &str,
    options: &Options,
    remaining: &mut usize,
    deadline: Instant,
    cancel: &AtomicBool,
) -> Option<Vec<Range<usize>>> {
    let mut searcher = Searcher::new(text);
    let mut matches = Vec::new();
    let mut pos = 0;
    while pos < text.len()
        && *remaining != 0
        && Instant::now() < deadline
        && !cancel.load(Ordering::Relaxed)
    {
        let found = match searcher.find(
            pattern,
            pos as isize,
            text.len() as isize,
            options,
            npp_core::search::Operation::FindNext,
        ) {
            Ok(Some(found)) => found,
            Err(
                npp_core::search::Error::InvalidRegex(message)
                | npp_core::search::Error::Search(message),
            ) if message.contains("complexity") => return None,
            Ok(None) | Err(_) => break,
        };
        *remaining -= 1;
        if found.end > text.len()
            || !text.is_char_boundary(found.start)
            || !text.is_char_boundary(found.end)
        {
            break;
        }
        if found.is_empty() || found.end <= pos {
            pos = found.end.max(pos);
            let Some(next) = text[pos..].chars().next() else {
                break;
            };
            pos += next.len_utf8();
        } else {
            pos = found.end;
            matches.push(found);
        }
    }
    Some(matches)
}

/// Scans `text` for misspelled words using macOS `NSSpellChecker` (offline, automatic system
/// preferred languages, `wrap = false` to guarantee forward progress).
#[cfg(not(test))]
pub(crate) fn find_misspelled_ranges(text: &str) -> Vec<Range<usize>> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSSpellChecker;
    use objc2_foundation::NSString;

    if text.is_empty() || text.len() > LIVE_SCAN_LIMIT {
        return Vec::new();
    }
    if MainThreadMarker::new().is_none() {
        return Vec::new();
    }
    let checker = NSSpellChecker::sharedSpellChecker();
    let ns_text = NSString::from_str(text);
    let utf16_len = ns_text.length();
    let mut utf16_to_byte = Vec::with_capacity(utf16_len + 1);
    for (byte_idx, ch) in text.char_indices() {
        for _ in 0..ch.len_utf16() {
            utf16_to_byte.push(byte_idx);
        }
    }
    utf16_to_byte.push(text.len());

    let mut ranges = Vec::new();
    let mut offset = 0usize;
    let mut guard = 0usize;
    while offset < utf16_len && guard < 2048 {
        guard += 1;
        // SAFETY: `ns_text` is valid for this main-thread call; `language = None` uses system
        // automatic spell-check languages, `wrap = false` prevents wrap-around loops, and
        // `word_count = null_mut()` is explicitly permitted by AppKit.
        let found = unsafe {
            checker.checkSpellingOfString_startingAt_language_wrap_inSpellDocumentWithTag_wordCount(
                &ns_text,
                offset as isize,
                None,
                false,
                0,
                std::ptr::null_mut(),
            )
        };
        if found.length == 0 || found.location < offset || found.location >= utf16_len {
            break;
        }
        let end_u16 = found.location.saturating_add(found.length).min(utf16_len);
        if end_u16 <= offset {
            break;
        }
        let start_b = utf16_to_byte[found.location];
        let end_b = utf16_to_byte[end_u16];
        if start_b < end_b && text.is_char_boundary(start_b) && text.is_char_boundary(end_b) {
            ranges.push(start_b..end_b);
        }
        offset = end_u16;
    }
    ranges
}

#[cfg(test)]
pub(crate) fn find_misspelled_ranges(_text: &str) -> Vec<Range<usize>> {
    Vec::new()
}

/// Registers every Tessera-only action on `workspace`.
pub(crate) fn register(
    workspace: &mut Workspace,
    _window: &mut Window,
    _cx: &mut Context<Workspace>,
) {
    workspace.register_action(|workspace, _: &OpenCommandPalette, window, cx| {
        crate::tessera_modals::open_command_palette(workspace, window, cx);
    });
    workspace.register_action(|workspace, _: &OpenFileByName, window, cx| {
        crate::tessera_modals::open_file_by_name(workspace, window, cx);
    });
    workspace.register_action(|workspace, _: &OpenCounterpart, window, cx| {
        open_counterpart(workspace, window, cx);
    });
    workspace.register_action(|workspace, _: &OpenPatternPlayground, window, cx| {
        crate::tessera_modals::open_pattern_playground(workspace, window, cx);
    });
    workspace.register_action(|workspace, _: &ExtractMatches, window, cx| {
        extract_active_matches(workspace, window, cx);
    });
    workspace.register_action(|workspace, _: &ProcessLinesContainingAction, window, cx| {
        crate::tessera_modals::open_tool_prompt(
            workspace,
            crate::tessera_modals::ToolKind::ProcessLines,
            window,
            cx,
        );
    });
    workspace.register_action(|workspace, _: &FindAndSelectAll, window, cx| {
        find_and_select_all(workspace, window, cx);
    });
    workspace.register_action(|workspace, _: &OpenHighlightPatterns, window, cx| {
        crate::tessera_modals::open_highlight_patterns(workspace, window, cx);
    });
    workspace.register_action(|workspace, _: &CompareActiveViews, window, cx| {
        compare_active_views(workspace, window, cx);
    });
    workspace.register_action(|workspace, _: &CompareAgainstDisk, window, cx| {
        compare_against_disk(workspace, window, cx);
    });
    workspace.register_action(|workspace, _: &ApplyUnixTextFilter, window, cx| {
        crate::tessera_modals::open_tool_prompt(
            workspace,
            crate::tessera_modals::ToolKind::UnixFilter {
                from_clipboard: false,
            },
            window,
            cx,
        );
    });
    workspace.register_action(|workspace, _: &PasteUsingFilter, window, cx| {
        crate::tessera_modals::open_tool_prompt(
            workspace,
            crate::tessera_modals::ToolKind::UnixFilter {
                from_clipboard: true,
            },
            window,
            cx,
        );
    });
    workspace.register_action(|workspace, _: &ZapGremlinsAction, window, cx| {
        crate::tessera_modals::open_tool_prompt(
            workspace,
            crate::tessera_modals::ToolKind::ZapGremlins,
            window,
            cx,
        );
    });
    workspace.register_action(|workspace, _: &PrecomposeUnicode, window, cx| {
        apply_pure_transform(workspace, TransformOp::PrecomposeUnicode, window, cx);
    });
    workspace.register_action(|workspace, _: &DecomposeUnicode, window, cx| {
        apply_pure_transform(workspace, TransformOp::DecomposeUnicode, window, cx);
    });
    workspace.register_action(|workspace, _: &StripDiacriticals, window, cx| {
        apply_pure_transform(workspace, TransformOp::StripDiacriticals, window, cx);
    });
    workspace.register_action(|workspace, _: &ConvertToAscii, window, cx| {
        apply_pure_transform(workspace, TransformOp::ConvertToAscii, window, cx);
    });
    workspace.register_action(|workspace, _: &NormalizeSpaces, window, cx| {
        apply_pure_transform(workspace, TransformOp::NormalizeSpaces, window, cx);
    });
    workspace.register_action(|workspace, _: &EducateQuotes, window, cx| {
        apply_pure_transform(workspace, TransformOp::EducateQuotes, window, cx);
    });
    workspace.register_action(|workspace, _: &StraightenQuotes, window, cx| {
        apply_pure_transform(workspace, TransformOp::StraightenQuotes, window, cx);
    });
    workspace.register_action(|workspace, _: &RegexSortLines, window, cx| {
        crate::tessera_modals::open_tool_prompt(
            workspace,
            crate::tessera_modals::ToolKind::RegexSort,
            window,
            cx,
        );
    });
    workspace.register_action(|workspace, _: &RegexDedupLines, window, cx| {
        crate::tessera_modals::open_tool_prompt(
            workspace,
            crate::tessera_modals::ToolKind::RegexDedup,
            window,
            cx,
        );
    });
    workspace.register_action(|workspace, _: &CsvColumnsAction, window, cx| {
        crate::tessera_modals::open_tool_prompt(
            workspace,
            crate::tessera_modals::ToolKind::CsvColumns,
            window,
            cx,
        );
    });
    workspace.register_action(|workspace, _: &CanonizeAction, window, cx| {
        crate::tessera_modals::open_tool_prompt(
            workspace,
            crate::tessera_modals::ToolKind::Canonize,
            window,
            cx,
        );
    });
    workspace.register_action(|workspace, _: &PrefixSuffixLinesAction, window, cx| {
        crate::tessera_modals::open_tool_prompt(
            workspace,
            crate::tessera_modals::ToolKind::PrefixSuffix,
            window,
            cx,
        );
    });
    workspace.register_action(|workspace, _: &HardWrapAction, window, cx| {
        crate::tessera_modals::open_tool_prompt(
            workspace,
            crate::tessera_modals::ToolKind::HardWrap,
            window,
            cx,
        );
    });
    workspace.register_action(|workspace, _: &CopyAndAppend, window, cx| {
        copy_or_cut_append(workspace, false, window, cx);
    });
    workspace.register_action(|workspace, _: &CutAndAppend, window, cx| {
        copy_or_cut_append(workspace, true, window, cx);
    });
    workspace.register_action(|workspace, _: &PasteMatchIndentation, window, cx| {
        paste_matching_indent(workspace, window, cx);
    });
    workspace.register_action(|workspace, _: &CopyAsStyledHtml, window, cx| {
        copy_styled(workspace, true, window, cx);
    });
    workspace.register_action(|workspace, _: &CopyAsStyledRtf, window, cx| {
        copy_styled(workspace, false, window, cx);
    });
    workspace.register_action(|workspace, _: &HexDumpDocument, window, cx| {
        hex_dump_front(workspace, window, cx);
    });
    workspace.register_action(|workspace, _: &ToggleSpellCheck, _window, cx| {
        let next = !SPELL_CHECK_AS_YOU_TYPE.get(cx);
        SPELL_CHECK_AS_YOU_TYPE.set(next, cx);
        repaint_all_editors(cx);
        toast(
            workspace,
            if next {
                "Spell checking enabled"
            } else {
                "Spell checking disabled"
            },
            cx,
        );
    });
    workspace.register_action(|workspace, _: &FindNextMisspelledWord, window, cx| {
        find_next_misspelled(workspace, window, cx);
    });
}

pub(crate) fn toast(
    workspace: &mut Workspace,
    msg: impl Into<String>,
    cx: &mut Context<Workspace>,
) {
    workspace.show_toast(
        Toast::new(NotificationId::unique::<ToolsState>(), msg.into()),
        cx,
    );
}

fn newest_selection_range(editor: &Entity<Editor>, max_len: usize, cx: &mut App) -> Range<usize> {
    editor.update(cx, |ed, cx| {
        let display = ed.display_snapshot(cx);
        let sel = ed.selections.newest::<MultiBufferOffset>(&display);
        let a = sel.start.0.min(max_len);
        let b = sel.end.0.min(max_len);
        a.min(b)..a.max(b)
    })
}

fn selection_or_document(
    editor: &Entity<Editor>,
    buffer: &Entity<Buffer>,
    cx: &mut App,
) -> Option<(Range<usize>, String)> {
    let snapshot = buffer.read(cx).text_snapshot();
    let mut range = newest_selection_range(editor, snapshot.len(), cx);
    if range.is_empty() {
        range = 0..snapshot.len();
    }
    let rope = snapshot.as_rope();
    if !rope.is_char_boundary(range.start) || !rope.is_char_boundary(range.end) {
        return None;
    }
    let mut text = String::with_capacity(range.len());
    text.extend(rope.chunks_in_range(range.clone()));
    Some((range, text))
}

fn apply_lf_buffer_edit(
    workspace: &mut Workspace,
    buffer: &Entity<Buffer>,
    range: Range<usize>,
    replaced: String,
    external_eol: bool,
    cx: &mut Context<Workspace>,
) {
    let Some(documents) = crate::documents::global(cx) else {
        buffer.update(cx, |buf, cx| {
            buf.edit([(range, replaced)], None, cx);
        });
        return;
    };
    if let Some((Some(format), read_only)) = documents.format_of(buffer, cx) {
        if read_only {
            toast(workspace, "Document is read-only", cx);
            return;
        }
        let snapshot = buffer.read(cx).text_snapshot();
        let applied = if external_eol {
            Applied::replacing(
                range,
                &replaced,
                &format.exceptions,
                format.eol.unwrap_or(Eol::Unix),
            )
        } else {
            Applied::of_edits(vec![(range, replaced)], &format.exceptions)
        };
        if let Err(err) = documents.apply_view_edits(buffer, &snapshot, &format, &applied, cx) {
            toast(workspace, format!("Edit refused: {err:?}"), cx);
        }
    } else {
        buffer.update(cx, |buf, cx| {
            buf.edit([(range, replaced)], None, cx);
        });
    }
}

/// Replaces the current selection (or whole document when empty) in one undoable transaction,
/// preserving the document's existing EOL format (`ENC-EOL-1`).
pub(crate) fn replace_selection_or_document(
    workspace: &mut Workspace,
    transform: impl FnOnce(&str) -> Result<String, String>,
    _window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let Some(editor) = workspace.active_item_as::<Editor>(cx) else {
        return;
    };
    if editor.read(cx).read_only(cx) {
        toast(workspace, "Document is read-only", cx);
        return;
    }
    let Some(buffer) = editor.read(cx).buffer().read(cx).as_singleton() else {
        return;
    };
    let Some((range, slice)) = selection_or_document(&editor, &buffer, cx) else {
        return;
    };
    let replaced = match transform(&slice) {
        Ok(val) => val,
        Err(err) => {
            toast(workspace, err, cx);
            return;
        }
    };
    if replaced == slice {
        return;
    }
    apply_lf_buffer_edit(workspace, &buffer, range, replaced, false, cx);
}

/// Inserts at the caret (or replaces the current selection) without expanding an empty selection to
/// the whole document.
fn insert_or_replace_selection(
    workspace: &mut Workspace,
    inserted: String,
    external_eol: bool,
    cx: &mut Context<Workspace>,
) {
    let Some(editor) = workspace.active_item_as::<Editor>(cx) else {
        return;
    };
    if editor.read(cx).read_only(cx) {
        toast(workspace, "Document is read-only", cx);
        return;
    }
    let Some(buffer) = editor.read(cx).buffer().read(cx).as_singleton() else {
        return;
    };
    let len = buffer.read(cx).len();
    let sel_range = newest_selection_range(&editor, len, cx);
    apply_lf_buffer_edit(workspace, &buffer, sel_range, inserted, external_eol, cx);
}

/// Asynchronously opens a brand-new untitled tab with `contents`, optional `lang`, and optional
/// `read_only` (marked clean so read-only Diff/Hex previews never prompt to save on close).
pub(crate) fn open_untitled_with_text(
    workspace: &mut Workspace,
    contents: String,
    lang: Option<LangType>,
    read_only: bool,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let creating = Editor::new_in_workspace(workspace, window, cx);
    cx.spawn_in(window, async move |_, cx| {
        let Ok(editor) = creating.await else {
            return;
        };
        let _ = cx.update(|_, cx| {
            let Some(buffer) = editor.read(cx).buffer().read(cx).as_singleton() else {
                return;
            };
            buffer.update(cx, |buf, cx| {
                let len = buf.len();
                buf.edit([(0..len, contents)], None, cx);
                if read_only {
                    let version = buf.version();
                    buf.did_save(version, None, cx);
                }
            });
            if let Some(lang) = lang
                && let Some(docs) = crate::documents::global(cx)
            {
                docs.set_language(buffer.entity_id(), lang, "");
            }
            if read_only {
                editor.update(cx, |ed, cx| {
                    ed.set_read_only(true);
                    cx.notify();
                });
            }
        });
    })
    .detach();
}

fn apply_pure_transform(
    workspace: &mut Workspace,
    op: TransformOp,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    replace_selection_or_document(workspace, |s| Ok(transform_text(s, op)), window, cx);
}

fn open_counterpart(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    let Some(editor) = workspace.active_item_as::<Editor>(cx) else {
        return;
    };
    let Some(path) = editor
        .read(cx)
        .buffer()
        .read(cx)
        .as_singleton()
        .and_then(|b| b.read(cx).file()?.as_local().map(|f| f.abs_path(cx)))
    else {
        toast(
            workspace,
            "Save the document first to find a counterpart",
            cx,
        );
        return;
    };
    let Some(parent) = path.parent() else {
        return;
    };
    let siblings: Vec<PathBuf> = std::fs::read_dir(parent)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| std::fs::metadata(p).is_ok_and(|m| m.is_file()))
        .collect();
    let Some(target) = find_counterpart(&path, &siblings) else {
        toast(workspace, "No sibling counterpart file found", cx);
        return;
    };
    workspace
        .open_abs_path(target, workspace::OpenOptions::default(), window, cx)
        .detach();
}

fn extract_active_matches(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let Some(dialog) = crate::find_window::dialog(cx) else {
        toast(workspace, "Open Find first to set a search pattern", cx);
        return;
    };
    let (query, replacement, options) = {
        let d = dialog.read(cx);
        (
            d.text.clone(),
            d.replacement.clone(),
            d.dialog.options.clone(),
        )
    };
    if query.is_empty() {
        toast(workspace, "Find query is empty", cx);
        return;
    }
    let Some(editor) = workspace.active_item_as::<Editor>(cx) else {
        return;
    };
    let Some(buffer) = editor.read(cx).buffer().read(cx).as_singleton() else {
        return;
    };
    let (_, _, view, to_view) = crate::commands::document_view(&buffer, cx);
    let scope_text = if options.in_selection {
        let lf_len = buffer.read(cx).len();
        let sel = newest_selection_range(&editor, lf_len, cx);
        if sel.is_empty() {
            view.as_str()
        } else {
            let v_start = to_view(sel.start).min(view.len());
            let v_end = to_view(sel.end).min(view.len());
            view.get(v_start..v_end).unwrap_or(view.as_str())
        }
    } else {
        view.as_str()
    };
    match extract_matches(scope_text, &query, &replacement, &options) {
        Ok(hits) if hits.is_empty() => toast(workspace, "No matches to extract", cx),
        Ok(hits) => {
            let count = hits.len();
            open_untitled_with_text(workspace, hits.join("\n"), None, false, window, cx);
            toast(workspace, format!("Extracted {count} match(es)"), cx);
        }
        Err(err) => toast(workspace, err.to_string(), cx),
    }
}

fn find_and_select_all(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let Some(dialog) = crate::find_window::dialog(cx) else {
        toast(workspace, "Open Find first to set a search pattern", cx);
        return;
    };
    let (query, options) = {
        let d = dialog.read(cx);
        (d.text.clone(), d.dialog.options.clone())
    };
    if query.is_empty() {
        toast(workspace, "Find query is empty", cx);
        return;
    }
    let Some(editor) = workspace.active_item_as::<Editor>(cx) else {
        return;
    };
    let Some(buffer) = editor.read(cx).buffer().read(cx).as_singleton() else {
        return;
    };
    let lf_len = buffer.read(cx).len();
    let (_, _, view, to_view) = crate::commands::document_view(&buffer, cx);
    let mut searcher = Searcher::new(&view);
    let opts = Options {
        in_selection: false,
        ..options
    };
    let hits = match searcher.find_all(&query, &opts, 0..0) {
        Ok(hits) => hits,
        Err(err) => {
            toast(workspace, err.to_string(), cx);
            return;
        }
    };
    if hits.is_empty() {
        toast(workspace, "No matches found", cx);
        return;
    }
    let ranges: Vec<Range<MultiBufferOffset>> = hits
        .into_iter()
        .filter_map(|r| {
            let start = doc::lf_offset(&to_view, lf_len, r.start)?;
            let end = doc::lf_offset(&to_view, lf_len, r.end)
                .or_else(|| doc::lf_offset(&to_view, lf_len, r.end.saturating_sub(1)))?;
            Some(MultiBufferOffset(start)..MultiBufferOffset(end))
        })
        .collect();
    if ranges.is_empty() {
        toast(workspace, "No matches found", cx);
        return;
    }
    let count = ranges.len();
    editor.update(cx, |ed, cx| {
        ed.change_selections(
            SelectionEffects::scroll(Autoscroll::fit()),
            window,
            cx,
            |s| {
                s.select_ranges(ranges);
            },
        );
    });
    toast(workspace, format!("Selected {count} match(es)"), cx);
}

fn compare_active_views(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let panes = workspace.panes();
    let pair = if panes.len() >= 2
        && let Some(left) = panes[0]
            .read(cx)
            .active_item()
            .and_then(|i| i.act_as::<Editor>(cx))
        && let Some(right) = panes[1]
            .read(cx)
            .active_item()
            .and_then(|i| i.act_as::<Editor>(cx))
    {
        Some((left, right))
    } else {
        let active = workspace.active_item_as::<Editor>(cx);
        let all: Vec<Entity<Editor>> = workspace.items_of_type::<Editor>(cx).collect();
        match active {
            Some(first) => all
                .into_iter()
                .find(|e| e.entity_id() != first.entity_id())
                .map(|second| (first, second)),
            None if all.len() >= 2 => Some((all[0].clone(), all[1].clone())),
            None => None,
        }
    };
    let Some((left_ed, right_ed)) = pair else {
        toast(workspace, "Open at least two documents to compare", cx);
        return;
    };
    let (left_name, left_text) = editor_label_and_view(&left_ed, cx);
    let (right_name, right_text) = editor_label_and_view(&right_ed, cx);
    let bg = cx.background_executor().clone();
    cx.spawn_in(window, async move |workspace, cx| {
        let body = bg
            .spawn(async move {
                let report = unified_diff(&left_name, &left_text, &right_name, &right_text);
                format!(
                    "# Diff: {left_name}  vs  {right_name} (+{} / -{} lines across {} hunk(s))\n\n{}",
                    report.added, report.removed, report.hunks, report.unified
                )
            })
            .await;
        let _ = workspace.update_in(cx, |workspace, window, cx| {
            open_untitled_with_text(workspace, body, Some(LangType::Diff), true, window, cx);
        });
    })
    .detach();
}

fn compare_against_disk(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let Some(editor) = workspace.active_item_as::<Editor>(cx) else {
        return;
    };
    let Some(buffer) = editor.read(cx).buffer().read(cx).as_singleton() else {
        return;
    };
    let Some(path) = buffer
        .read(cx)
        .file()
        .and_then(|f| f.as_local())
        .map(|f| f.abs_path(cx))
    else {
        toast(workspace, "Active document has no file on disk", cx);
        return;
    };
    let (_, _, live_view, _) = crate::commands::document_view(&buffer, cx);
    let doc_encoding = crate::documents::global(cx)
        .and_then(|docs| docs.format_of(&buffer, cx))
        .and_then(|(fmt, _)| fmt.and_then(|f| f.code_page).map(doc::Encoding::CodePage))
        .unwrap_or(doc::Encoding::Undecided);
    let load_opts = crate::documents::global(cx).map_or_else(
        || crate::documents::load_options(doc_encoding),
        |docs| docs.load_options(doc_encoding),
    );
    let bg = cx.background_executor().clone();
    cx.spawn_in(window, async move |workspace, cx| {
        let result = bg
            .spawn(async move {
                let (disk_bytes, _) = safe_save::read_bound_at_most(&path, DIFF_FILE_CAP)
                    .map_err(|err| format!("Could not read disk file: {err}"))?;
                let loaded = doc::load(&disk_bytes, &load_opts)
                    .map_err(|err| format!("Could not decode disk file: {err}"))?;
                let disk_view = doc::view(&loaded.text, &loaded.format)
                    .map_err(|err| format!("Could not build disk view: {err}"))?;
                let label = path.to_string_lossy();
                let report = unified_diff(
                    &format!("{label} (on disk)"),
                    disk_view.text(),
                    &format!("{label} (buffer)"),
                    &live_view,
                );
                Ok::<String, String>(format!(
                    "# Compare Against Disk: {label} (+{} / -{} lines across {} hunk(s))\n\n{}",
                    report.added, report.removed, report.hunks, report.unified
                ))
            })
            .await;
        let _ = workspace.update_in(cx, |workspace, window, cx| match result {
            Ok(body) => {
                open_untitled_with_text(workspace, body, Some(LangType::Diff), true, window, cx);
            }
            Err(err) => toast(workspace, err, cx),
        });
    })
    .detach();
}

/// Computes a bounded unified diff between two files off the UI thread (used by `tessera diff`).
pub(crate) fn compute_file_diff(left: &Path, right: &Path) -> Result<String, String> {
    let (lb, _) = safe_save::read_bound_at_most(left, DIFF_FILE_CAP)
        .map_err(|e| format!("{}: {e}", left.display()))?;
    let (rb, _) = safe_save::read_bound_at_most(right, DIFF_FILE_CAP)
        .map_err(|e| format!("{}: {e}", right.display()))?;
    let load_opts = crate::documents::load_options(doc::Encoding::Undecided);
    let left_loaded = doc::load(&lb, &load_opts).map_err(|e| format!("{}: {e}", left.display()))?;
    let right_loaded =
        doc::load(&rb, &load_opts).map_err(|e| format!("{}: {e}", right.display()))?;
    let left_view = doc::view(&left_loaded.text, &left_loaded.format)
        .map_err(|e| format!("{}: {e}", left.display()))?;
    let right_view = doc::view(&right_loaded.text, &right_loaded.format)
        .map_err(|e| format!("{}: {e}", right.display()))?;
    let l_name = left.to_string_lossy();
    let r_name = right.to_string_lossy();
    let report = unified_diff(&l_name, left_view.text(), &r_name, right_view.text());
    Ok(format!(
        "# Diff: {l_name}  vs  {r_name} (+{} / -{} lines across {} hunk(s))\n\n{}",
        report.added, report.removed, report.hunks, report.unified
    ))
}

fn editor_label_and_view(editor: &Entity<Editor>, cx: &App) -> (String, String) {
    let buffer = editor.read(cx).buffer().read(cx).as_singleton();
    let text = buffer
        .as_ref()
        .map(|b| crate::commands::document_view(b, cx).2)
        .unwrap_or_default();
    let label = buffer
        .and_then(|b| {
            b.read(cx)
                .file()?
                .as_local()
                .map(|f| f.abs_path(cx).to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| editor.read(cx).tab_content_text(0, cx).to_string());
    (label, text)
}

/// Kills the filter's whole process group, then reaps its shell. Called only while the shell is
/// unreaped, so its PID, the group's ID, cannot have passed to another process. A child the group
/// is still forking can miss one signal, so it is sent again until the shell has exited and no
/// other member remains, for at most [`FILTER_GROUP_DRAIN`], as a plugin's group is
/// (`plugin_rpc::spawn`). A shell still alive may be inside fork(2), whose child the member
/// snapshot does not show yet; an exited one forks nothing more.
fn kill_process_group(
    child: &mut std::process::Child,
) -> std::io::Result<std::process::ExitStatus> {
    let pid = child.id() as libc::pid_t;
    let _ = child.kill();
    if pid > 0 {
        let deadline = Instant::now() + FILTER_GROUP_DRAIN;
        loop {
            // SAFETY: Child was spawned with `process_group(0)` so its PID is its own process
            // group ID, and it is unreaped.
            unsafe {
                libc::killpg(pid, libc::SIGKILL);
            }
            let drained = matches!(shell_exited(child), Ok(true))
                && plugin_rpc::only_leader_remains(child.id());
            if drained || Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    child.wait()
}

/// Whether the filter's shell has exited, leaving it unreaped (`WNOWAIT`) so its group can still
/// be signalled safely.
fn shell_exited(child: &std::process::Child) -> std::io::Result<bool> {
    // SAFETY: an all-zero `siginfo_t` is a valid out-parameter; `si_pid` stays 0 when nothing exited.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    // SAFETY: `info` outlives the call, and the PID is this process's own unreaped child.
    let rc = unsafe {
        libc::waitid(
            libc::P_PID,
            child.id(),
            &mut info,
            libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
        )
    };
    if rc == -1 {
        let error = std::io::Error::last_os_error();
        return match error.kind() {
            std::io::ErrorKind::Interrupted => Ok(false),
            _ => Err(error),
        };
    }
    Ok(info.si_pid != 0)
}

fn set_nonblocking(fd: std::os::fd::RawFd) -> std::io::Result<()> {
    // SAFETY: `fd` is an open pipe end this process owns; F_GETFL/F_SETFL only change its flags.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    // SAFETY: as above.
    if flags == -1 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } == -1 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

/// Reads what a nonblocking pipe holds now, keeping at most `keep` bytes and dropping the rest; the
/// pipe is closed (set to `None`) at end of file. A bounded number of reads per call lets a fast
/// writer never starve the caller's deadline.
fn read_available<R: std::io::Read>(
    pipe: &mut Option<R>,
    kept: &mut Vec<u8>,
    keep: usize,
) -> std::io::Result<()> {
    let Some(reader) = pipe.as_mut() else {
        return Ok(());
    };
    let mut chunk = [0u8; 16 * 1024];
    for _ in 0..64 {
        match reader.read(&mut chunk) {
            Ok(0) => {
                *pipe = None;
                return Ok(());
            }
            Ok(n) => {
                let room = keep.saturating_sub(kept.len());
                kept.extend_from_slice(&chunk[..n.min(room)]);
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// A filter's three pipes, driven without blocking from one thread (FILTER-DRAIN): no reader
/// outlives the run, and dropping this closes every pipe end the run holds.
struct FilterPipes {
    stdin: Option<std::process::ChildStdin>,
    input: Vec<u8>,
    written: usize,
    stdout: Option<std::process::ChildStdout>,
    stderr: Option<std::process::ChildStderr>,
    out: Vec<u8>,
    err: Vec<u8>,
}

impl FilterPipes {
    fn take(child: &mut std::process::Child, input: &str) -> std::io::Result<Self> {
        use std::os::fd::AsRawFd as _;
        let pipes = Self {
            stdin: child.stdin.take(),
            input: input.as_bytes().to_vec(),
            written: 0,
            stdout: child.stdout.take(),
            stderr: child.stderr.take(),
            out: Vec::new(),
            err: Vec::new(),
        };
        for fd in [
            pipes.stdin.as_ref().map(|p| p.as_raw_fd()),
            pipes.stdout.as_ref().map(|p| p.as_raw_fd()),
            pipes.stderr.as_ref().map(|p| p.as_raw_fd()),
        ]
        .into_iter()
        .flatten()
        {
            set_nonblocking(fd)?;
        }
        Ok(pipes)
    }

    /// Waits up to `wait` for any pipe to be ready, then moves what it can: input in, stdout
    /// (one byte past its cap, so overflow shows) and the first 64 KiB of stderr out, the rest of
    /// stderr read and dropped so a filter still writing it is never killed by SIGPIPE
    /// (FILTER-STDERR-CAP).
    fn pump(&mut self, wait: Duration) -> std::io::Result<()> {
        use std::os::fd::AsRawFd as _;
        let poll = |fd: std::os::fd::RawFd, events: libc::c_short| libc::pollfd {
            fd,
            events,
            revents: 0,
        };
        let mut fds: Vec<libc::pollfd> = [
            self.stdin
                .as_ref()
                .map(|p| poll(p.as_raw_fd(), libc::POLLOUT)),
            self.stdout
                .as_ref()
                .map(|p| poll(p.as_raw_fd(), libc::POLLIN)),
            self.stderr
                .as_ref()
                .map(|p| poll(p.as_raw_fd(), libc::POLLIN)),
        ]
        .into_iter()
        .flatten()
        .collect();
        let ms = wait.as_millis().min(libc::c_int::MAX as u128) as libc::c_int;
        // SAFETY: `fds` is a live array of `fds.len()` pollfd entries for open descriptors.
        let rc = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, ms) };
        if rc == -1 {
            let error = std::io::Error::last_os_error();
            if error.kind() != std::io::ErrorKind::Interrupted {
                return Err(error);
            }
        }
        self.write_input();
        read_available(&mut self.stdout, &mut self.out, FILTER_STDOUT_CAP + 1)?;
        read_available(&mut self.stderr, &mut self.err, FILTER_STDERR_CAP)
    }

    /// Makes one write of at most `FILTER_STDIN_CHUNK` bytes, so a large input never holds up
    /// the caller's deadline, cap or drains; a full pipe or an interrupted write waits for the
    /// next pass. At the end of the input, or when the filter stops reading (a write error),
    /// stdin is closed.
    fn write_input(&mut self) {
        let Some(stdin) = self.stdin.as_mut() else {
            return;
        };
        if self.written < self.input.len() {
            let end = self.input.len().min(self.written + FILTER_STDIN_CHUNK);
            match stdin.write(&self.input[self.written..end]) {
                Ok(n) => self.written += n,
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted
                    ) =>
                {
                    return;
                }
                Err(_) => self.written = self.input.len(),
            }
        }
        if self.written >= self.input.len() {
            self.stdin = None;
        }
    }
}

fn filter_result(
    status: std::process::ExitStatus,
    stdout: Vec<u8>,
    stderr: &[u8],
) -> Result<String, String> {
    if !status.success() {
        let err_msg = String::from_utf8_lossy(stderr);
        return Err(format!(
            "Filter exited with {}: {}",
            status.code().map_or("signal".into(), |c| c.to_string()),
            err_msg.trim()
        ));
    }
    String::from_utf8(stdout).map_err(|_| "Filter output is not valid UTF-8".into())
}

fn execute_filter_command(
    mut cmd: Command,
    stdin_text: &str,
    login_path: Option<&str>,
    timeout: Duration,
) -> Result<String, String> {
    use std::os::unix::process::CommandExt as _;

    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    if let Some(path) = login_path {
        cmd.env("PATH", path);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to start filter: {e}"))?;
    let mut pipes = match FilterPipes::take(&mut child, stdin_text) {
        Ok(pipes) => pipes,
        Err(e) => {
            let _ = kill_process_group(&mut child);
            return Err(format!("Failed to start filter: {e}"));
        }
    };

    let deadline = Instant::now() + timeout;
    let mut status = None;
    loop {
        if status.is_none() {
            match shell_exited(&child) {
                // The shell has exited but is unreaped, so its PID still names its group. The
                // group is killed now, before the drain, so a job it left (FILTER-LEFTOVER) can
                // neither outlive the run nor hold a pipe open; the shell is reaped at once and
                // nothing is signalled after that.
                Ok(true) => {
                    status = Some(
                        kill_process_group(&mut child)
                            .map_err(|e| format!("Failed waiting for filter: {e}"))?,
                    );
                    pipes.stdin = None;
                }
                Ok(false) => {}
                // No signal: after a wait error (ECHILD above all) the PID may no longer be ours.
                Err(e) => return Err(format!("Failed waiting for filter: {e}")),
            }
        }
        if pipes.out.len() > FILTER_STDOUT_CAP {
            if status.is_none() {
                let _ = kill_process_group(&mut child);
            }
            return Err(format!(
                "Filter output exceeded {} MiB cap",
                FILTER_STDOUT_CAP >> 20
            ));
        }
        // A success is complete at stdout's end of file; a failure at stderr's, since its
        // output is not used.
        if let Some(status) = status
            && (if status.success() {
                pipes.stdout.is_none()
            } else {
                pipes.stderr.is_none()
            })
        {
            return filter_result(status, std::mem::take(&mut pipes.out), &pipes.err);
        }
        let now = Instant::now();
        if now >= deadline {
            // Returning drops `pipes`, closing every pipe end, so a helper outside the group
            // that still holds one keeps no reader of this run waiting.
            return match status {
                None => {
                    let _ = kill_process_group(&mut child);
                    Err(format!(
                        "Unix filter timed out after {} s",
                        timeout.as_secs()
                    ))
                }
                // A failure keeps its status and the stderr it has; only a success whose
                // stdout has not ended lacks its output.
                Some(status) if !status.success() => filter_result(status, Vec::new(), &pipes.err),
                Some(_) => Err(format!(
                    "Unix filter timed out waiting for output after {} s",
                    timeout.as_secs()
                )),
            };
        }
        // Until the shell exits, wake often to see it; after, sleep until a pipe is ready.
        let left = deadline - now;
        let wait = if status.is_none() {
            left.min(Duration::from_millis(10))
        } else {
            left
        };
        if let Err(e) = pipes.pump(wait) {
            if status.is_none() {
                let _ = kill_process_group(&mut child);
            }
            return Err(format!("Failed reading filter output: {e}"));
        }
    }
}

/// Runs a user-supplied Unix Text Filter command (`MAC-FILTER-1`) with stdin, login-shell `PATH`,
/// isolated process group, bounded stdout, and one shared deadline across exit and pipe drain.
pub(crate) fn run_unix_filter_command_with_path(
    cmd_line: &str,
    stdin_text: &str,
    login_path: Option<&str>,
) -> Result<String, String> {
    let trimmed = cmd_line.trim();
    if trimmed.is_empty() {
        return Err("Filter command is empty".into());
    }
    let mut cmd = Command::new("/bin/sh");
    cmd.arg("-c").arg(trimmed);
    execute_filter_command(cmd, stdin_text, login_path, FILTER_TIMEOUT)
}

struct PrivateFilterDir(PathBuf);

impl Drop for PrivateFilterDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Executes approved saved-filter bytes from a private `0700` snapshot inside macOS's verified
/// per-user Darwin temporary directory (ignoring inherited `TMPDIR`) without invoking `/bin/sh`,
/// eliminating shared-directory TOCTOU substitution (`MAC-FILTER-1`).
fn run_saved_filter_snapshot(
    filter_bytes: &[u8],
    stdin_text: &str,
    login_path: Option<&str>,
) -> Result<String, String> {
    use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
    let private_root = safe_save::settings::verified_private_temp_dir()
        .map_err(|e| format!("Private Darwin temp directory unavailable: {e}"))?;
    let dir_path = private_root.join(format!("tessera-filter-{}", uuid::Uuid::new_v4()));
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&dir_path)
        .map_err(|e| format!("Failed creating private filter temp dir: {e}"))?;
    let _guard = PrivateFilterDir(dir_path.clone());
    let exe_path = dir_path.join("filter");
    {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o700)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&exe_path)
            .map_err(|e| format!("Failed creating filter snapshot: {e}"))?;
        f.write_all(filter_bytes)
            .map_err(|e| format!("Failed writing filter snapshot: {e}"))?;
        f.sync_all()
            .map_err(|e| format!("Failed flushing filter snapshot: {e}"))?;
    }
    let cmd = Command::new(&exe_path);
    execute_filter_command(cmd, stdin_text, login_path, FILTER_TIMEOUT)
}

fn copy_or_cut_append(
    workspace: &mut Workspace,
    cut: bool,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let Some(editor) = workspace.active_item_as::<Editor>(cx) else {
        return;
    };
    let Some(buffer) = editor.read(cx).buffer().read(cx).as_singleton() else {
        return;
    };
    let snapshot = buffer.read(cx).text_snapshot();
    let range = newest_selection_range(&editor, snapshot.len(), cx);
    if range.is_empty() {
        return;
    }
    let mut combined = cx
        .read_from_clipboard()
        .and_then(|item| item.text())
        .unwrap_or_default();
    combined.reserve(range.len());
    combined.extend(snapshot.text_for_range(range));
    cx.write_to_clipboard(ClipboardItem::new_string(combined));
    if cut && !editor.read(cx).read_only(cx) {
        replace_selection_or_document(workspace, |_| Ok(String::new()), window, cx);
    }
}

fn paste_matching_indent(
    workspace: &mut Workspace,
    _window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let Some(pasted) = cx.read_from_clipboard().and_then(|item| item.text()) else {
        return;
    };
    let Some(editor) = workspace.active_item_as::<Editor>(cx) else {
        return;
    };
    let Some(buffer) = editor.read(cx).buffer().read(cx).as_singleton() else {
        return;
    };
    let snapshot = buffer.read(cx).text_snapshot();
    let start = newest_selection_range(&editor, snapshot.len(), cx).start;
    let row = snapshot.offset_to_point(start).row;
    let line_start = snapshot.point_to_offset(text::Point::new(row, 0));
    let target_indent: String = snapshot
        .text_for_range(line_start..start)
        .flat_map(str::chars)
        .take_while(|c| matches!(c, ' ' | '\t'))
        .collect();
    let formatted = paste_match_indentation(&target_indent, &pasted);
    insert_or_replace_selection(workspace, formatted, true, cx);
}

fn copy_styled(
    workspace: &mut Workspace,
    as_html: bool,
    _window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let Some(editor) = workspace.active_item_as::<Editor>(cx) else {
        return;
    };
    let Some(buffer) = editor.read(cx).buffer().read(cx).as_singleton() else {
        return;
    };
    let Some((range, slice)) = selection_or_document(&editor, &buffer, cx) else {
        return;
    };
    let runs = crate::highlight::style_runs(&buffer, range.start, &slice, cx);
    let (default_fg, default_bg) = crate::highlight::default_colours(cx);
    let rich = if as_html {
        styled_html_export(&slice, &runs, default_fg, default_bg)
    } else {
        styled_rtf_export(&slice, &runs, default_fg)
    };
    write_rich_pasteboard(rich.as_bytes(), slice.as_bytes(), as_html, cx);
    toast(
        workspace,
        if as_html {
            "Copied selection as styled HTML"
        } else {
            "Copied selection as styled RTF"
        },
        cx,
    );
}

#[cfg(not(test))]
fn write_rich_pasteboard(rich: &[u8], plain: &[u8], as_html: bool, _cx: &mut App) {
    use objc2::rc::{Retained, autoreleasepool};
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use std::ffi::CString;

    let rich_uti = if as_html { "public.html" } else { "public.rtf" };
    autoreleasepool(|_| {
        // SAFETY: AppKit NSPasteboard, NSString, and NSData calls run on the main thread with valid
        // C strings and byte slices that outlive the message sends.
        unsafe {
            let pb: Option<Retained<AnyObject>> =
                msg_send![class!(NSPasteboard), generalPasteboard];
            let Some(pb) = pb else { return };
            let _: isize = msg_send![&*pb, clearContents];
            let make_nsstr = |s: &str| -> Option<Retained<AnyObject>> {
                let c = CString::new(s).ok()?;
                msg_send![class!(NSString), stringWithUTF8String: c.as_ptr()]
            };
            let make_data = |bytes: &[u8]| -> Option<Retained<AnyObject>> {
                msg_send![class!(NSData), dataWithBytes: bytes.as_ptr(), length: bytes.len()]
            };
            if let (Some(uti), Some(data)) = (make_nsstr(rich_uti), make_data(rich)) {
                let _: bool = msg_send![&*pb, setData: &*data, forType: &*uti];
            }
            if let (Some(uti), Some(data)) =
                (make_nsstr("public.utf8-plain-text"), make_data(plain))
            {
                let _: bool = msg_send![&*pb, setData: &*data, forType: &*uti];
            }
        }
    });
}

#[cfg(test)]
fn write_rich_pasteboard(rich: &[u8], _plain: &[u8], _as_html: bool, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(
        String::from_utf8_lossy(rich).into_owned(),
    ));
}

fn hex_dump_front(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    // 4 MiB of canonical hex output holds at most ~850 KiB of raw bytes; cap input before encoding
    // so invoking Hex Dump on a multi-hundred-MiB file never stalls the UI or OOMs.
    const HEX_INPUT_PREFIX_CAP: usize = 1 << 20;
    let Some(editor) = workspace.active_item_as::<Editor>(cx) else {
        return;
    };
    let Some(buffer) = editor.read(cx).buffer().read(cx).as_singleton() else {
        return;
    };
    let buf_len = buffer.read(cx).len();
    let truncated_input = buf_len > HEX_INPUT_PREFIX_CAP;
    let slice: String = if truncated_input {
        let snap = buffer.read(cx).snapshot();
        let mut out = String::with_capacity(HEX_INPUT_PREFIX_CAP.min(buf_len));
        for chunk in snap.as_rope().chunks() {
            let rem = HEX_INPUT_PREFIX_CAP.saturating_sub(out.len());
            if rem == 0 {
                break;
            }
            if chunk.len() <= rem {
                out.push_str(chunk);
            } else {
                out.push_str(&chunk[..chunk.floor_char_boundary(rem)]);
                break;
            }
        }
        out
    } else {
        buffer.read(cx).text()
    };
    let bytes = if let Some(docs) = crate::documents::global(cx)
        && let Some((Some(mut format), _)) = docs.format_of(&buffer, cx)
    {
        if truncated_input {
            format.exceptions.retain(|&(at, _)| at < slice.len());
        }
        match doc::encode(&slice, &format) {
            Ok(encoded) => encoded,
            Err(err) => {
                toast(
                    workspace,
                    format!("Could not encode document for hex dump: {err}"),
                    cx,
                );
                return;
            }
        }
    } else {
        slice.into_bytes()
    };
    let mut dump = hex_dump(&bytes, 16, HEX_DUMP_LIMIT);
    if truncated_input && !dump.contains("... truncated at ") {
        let _ = writeln!(
            dump,
            "\n... truncated at {} bytes (buffer length {buf_len} bytes) ...",
            bytes.len()
        );
    }
    open_untitled_with_text(workspace, dump, None, true, window, cx);
}

fn find_next_misspelled(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let Some(editor) = workspace.active_item_as::<Editor>(cx) else {
        return;
    };
    let Some(buffer) = editor.read(cx).buffer().read(cx).as_singleton() else {
        return;
    };
    let is_large =
        crate::documents::global(cx).is_some_and(|docs| docs.is_large(buffer.entity_id()));
    if is_large || buffer.read(cx).len() > LIVE_SCAN_LIMIT {
        toast(
            workspace,
            "Document exceeds live spell-check size limit (1 MiB)",
            cx,
        );
        return;
    }
    let text = buffer.read(cx).text();
    let caret = newest_selection_range(&editor, text.len(), cx).end;
    let tail_ranges = find_misspelled_ranges(&text[caret..]);
    let target = tail_ranges
        .first()
        .map(|r| (caret + r.start)..(caret + r.end))
        .or_else(|| find_misspelled_ranges(&text).into_iter().next());
    let Some(target) = target else {
        toast(workspace, "No misspelled words found", cx);
        return;
    };
    editor.update(cx, |ed, cx| {
        ed.change_selections(
            SelectionEffects::scroll(Autoscroll::fit()),
            window,
            cx,
            |s| {
                s.select_ranges([MultiBufferOffset(target.start)..MultiBufferOffset(target.end)]);
            },
        );
    });
}

/// Arguments collected by [`crate::tessera_modals::ToolPromptModal`].
pub(crate) struct PromptArgs<'a> {
    pub(crate) arg1: &'a str,
    pub(crate) arg2: &'a str,
    pub(crate) flag1: bool,
    pub(crate) flag2: bool,
    pub(crate) mode_idx: usize,
    pub(crate) saved_filter: Option<&'a OsStr>,
}

/// Applies parameterized prompt actions invoked from [`crate::tessera_modals::ToolPromptModal`].
/// Returns `Err(message)` when input validation fails so the modal stays open and shows the error.
pub(crate) fn apply_prompt_tool(
    workspace: &mut Workspace,
    kind: crate::tessera_modals::ToolKind,
    args: PromptArgs<'_>,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Result<(), String> {
    let PromptArgs {
        arg1,
        arg2,
        flag1,
        flag2,
        mode_idx,
        saved_filter,
    } = args;
    use crate::tessera_modals::ToolKind;
    match kind {
        ToolKind::UnixFilter { from_clipboard } => {
            let saved_bytes = if let Some(name) = saved_filter {
                Some(read_verified_saved_filter(name, cx)?)
            } else {
                if arg1.trim().is_empty() {
                    return Err("Enter a Unix filter command".into());
                }
                None
            };
            let Some(editor) = workspace.active_item_as::<Editor>(cx) else {
                return Err("No active editor".into());
            };
            if editor.read(cx).read_only(cx) {
                return Err("Document is read-only".into());
            }
            let Some(buffer) = editor.read(cx).buffer().read(cx).as_singleton() else {
                return Err("No active buffer".into());
            };
            let captured_format: Option<Format> = if let Some(docs) = crate::documents::global(cx) {
                if let Some((fmt, ro)) = docs.format_of(&buffer, cx) {
                    if ro {
                        return Err("Document is read-only".into());
                    }
                    fmt
                } else {
                    None
                }
            } else {
                None
            };
            let (text, snapshot) = {
                let b = buffer.read(cx);
                (b.text(), b.text_snapshot())
            };
            let sel_range = newest_selection_range(&editor, text.len(), cx);
            let target_range = if from_clipboard {
                sel_range
            } else if sel_range.is_empty() {
                0..text.len()
            } else {
                sel_range
            };
            let input = if from_clipboard {
                let Some(clip) = cx.read_from_clipboard().and_then(|c| c.text()) else {
                    return Err("Clipboard is empty".into());
                };
                clip
            } else {
                let (_, _, view, to_view) = crate::commands::document_view(&buffer, cx);
                let v_start = to_view(target_range.start).min(view.len());
                let v_end = to_view(target_range.end).min(view.len());
                view.get(v_start..v_end).unwrap_or(view.as_str()).to_owned()
            };
            let cmd = arg1.to_owned();
            let weak_editor = editor.downgrade();
            let weak_buffer = buffer.downgrade();
            let expected_version = snapshot.version().clone();
            let bg = cx.background_executor().clone();
            let login_task = cx
                .background_executor()
                .spawn(crate::ai_panel::login_path());
            let login_limit = cx.background_executor().timer(Duration::from_secs(2));
            cx.spawn_in(window, async move |workspace, cx| {
                let login_path = smol::future::or(login_task, async {
                    login_limit.await;
                    None
                })
                .await;
                let result = bg
                    .spawn(async move {
                        if let Some(bytes) = saved_bytes {
                            run_saved_filter_snapshot(&bytes, &input, login_path.as_deref())
                        } else {
                            run_unix_filter_command_with_path(&cmd, &input, login_path.as_deref())
                        }
                    })
                    .await;
                let _ = workspace.update_in(cx, |workspace, _window, cx| match result {
                    Err(err) => toast(workspace, err, cx),
                    Ok(out) => {
                        let (Some(ed), Some(buf)) = (weak_editor.upgrade(), weak_buffer.upgrade())
                        else {
                            toast(
                                workspace,
                                "Target document closed while Unix filter was running",
                                cx,
                            );
                            return;
                        };
                        if ed.read(cx).read_only(cx)
                            || buf.read(cx).version() != expected_version
                        {
                            toast(
                                workspace,
                                "Target document changed while Unix filter was running; edit cancelled",
                                cx,
                            );
                            return;
                        }
                        if let Some(docs) = crate::documents::global(cx)
                            && let Some(format) = captured_format
                        {
                            let applied = Applied::replacing(
                                target_range,
                                &out,
                                &format.exceptions,
                                format.eol.unwrap_or(Eol::Unix),
                            );
                            if let Err(err) =
                                docs.apply_view_edits(&buf, &snapshot, &format, &applied, cx)
                            {
                                toast(workspace, format!("Edit refused: {err:?}"), cx);
                            }
                        } else {
                            buf.update(cx, |b, cx| {
                                b.edit([(target_range, out)], None, cx);
                            });
                        }
                    }
                });
            })
            .detach();
            Ok(())
        }
        ToolKind::ProcessLines => {
            if arg1.trim().is_empty() {
                return Err("Enter a search query first".into());
            }
            let mode = match mode_idx {
                1 => Mode::Extended,
                2 => Mode::Regex,
                _ => Mode::Normal,
            };
            let opts = Options {
                mode,
                match_case: true,
                ..Options::default()
            };
            let action = match (flag1, flag2) {
                (false, false) => LineAction::ExtractMatching,
                (true, false) => LineAction::ExtractNonMatching,
                (false, true) => LineAction::DeleteMatching,
                (true, true) => LineAction::DeleteNonMatching,
            };
            if matches!(
                action,
                LineAction::ExtractMatching | LineAction::ExtractNonMatching
            ) {
                let Some(editor) = workspace.active_item_as::<Editor>(cx) else {
                    return Err("No active editor".into());
                };
                let Some(buffer) = editor.read(cx).buffer().read(cx).as_singleton() else {
                    return Err("No active buffer".into());
                };
                let (_, _, view, _) = crate::commands::document_view(&buffer, cx);
                let extracted = process_lines_containing(&view, arg1, &opts, action)
                    .map_err(|e| e.to_string())?;
                open_untitled_with_text(workspace, extracted, None, false, window, cx);
            } else {
                replace_selection_or_document(
                    workspace,
                    |s| process_lines_containing(s, arg1, &opts, action).map_err(|e| e.to_string()),
                    window,
                    cx,
                );
            }
            Ok(())
        }
        ToolKind::ZapGremlins => {
            let target = ZapTarget {
                non_ascii: flag1,
                ..ZapTarget::default()
            };
            let mode = match mode_idx {
                1 => ZapMode::ReplaceWithChar('•'),
                2 => ZapMode::ReplaceWithEscape,
                _ => ZapMode::Delete,
            };
            let mut removed = 0usize;
            replace_selection_or_document(
                workspace,
                |s| {
                    let res = zap_gremlins(s, target, mode);
                    removed = res.count;
                    Ok(res.text)
                },
                window,
                cx,
            );
            toast(workspace, format!("Zapped {removed} gremlin(s)"), cx);
            Ok(())
        }
        ToolKind::RegexSort => {
            replace_selection_or_document(
                workspace,
                |s| sort_lines_by_regex(s, arg1, flag1, true, flag2).map_err(|e| e.to_string()),
                window,
                cx,
            );
            Ok(())
        }
        ToolKind::RegexDedup => {
            let opts = DedupOptions {
                case_sensitive: true,
                match_numbers_numerically: flag1,
                remove_all_matches: flag2,
                key_pattern: (!arg1.is_empty()).then(|| arg1.to_owned()),
                ..DedupOptions::default()
            };
            replace_selection_or_document(
                workspace,
                |s| process_duplicate_lines(s, &opts).map_err(|e| e.to_string()),
                window,
                cx,
            );
            Ok(())
        }
        ToolKind::CsvColumns => {
            let delim = if flag1 { '\t' } else { ',' };
            let indices: Vec<usize> = arg1
                .split(|c: char| !c.is_ascii_digit())
                .filter_map(|t| t.parse::<usize>().ok())
                .filter(|&n| n > 0)
                .collect();
            if indices.is_empty() {
                return Err("Enter 1-based column numbers (e.g. 2,1,3)".into());
            }
            let op = match mode_idx {
                1 => ColumnOp::Rearrange(indices),
                2 => ColumnOp::Delete(indices),
                _ => ColumnOp::Extract(indices),
            };
            replace_selection_or_document(
                workspace,
                |s| Ok(csv_columns(s, delim, &op)),
                window,
                cx,
            );
            Ok(())
        }
        ToolKind::Canonize => {
            let opts = CanonizeOptions {
                use_regex: flag1,
                match_case: flag2,
                whole_word: false,
            };
            replace_selection_or_document(
                workspace,
                |s| canonize(s, arg1, opts).map_err(|e| e.to_string()),
                window,
                cx,
            );
            Ok(())
        }
        ToolKind::PrefixSuffix => {
            replace_selection_or_document(
                workspace,
                |s| Ok(prefix_suffix_lines(s, arg1, arg2)),
                window,
                cx,
            );
            Ok(())
        }
        ToolKind::HardWrap => {
            let width = arg1.trim().parse::<usize>().unwrap_or(80).clamp(10, 1000);
            replace_selection_or_document(
                workspace,
                |s| Ok(hard_wrap(s, width, flag1)),
                window,
                cx,
            );
            Ok(())
        }
    }
}

/// Ensures at least one Tessera window exists and returns its workspace, used by CLI helpers.
pub(crate) fn active_workspace(
    cx: &App,
) -> Option<(gpui::WindowHandle<MultiWorkspace>, Entity<Workspace>)> {
    let win = crate::active_or_first_window(cx)?;
    let ws = win.read(cx).ok()?.workspace().clone();
    Some((win, ws))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    async fn tools_read_the_selected_utf8_range_or_the_whole_document(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(init);
        let middle = "é🦀".repeat(512);
        let text = format!("x\n{middle}\ny");
        let (window, _workspace, editor, _folder) =
            crate::find::tests::open(text.as_bytes(), cx).await;
        window
            .update(cx, |_, window, cx| {
                let buffer = editor
                    .read(cx)
                    .buffer()
                    .read(cx)
                    .as_singleton()
                    .expect("singleton");
                let snap = buffer.read(cx).snapshot();
                assert!(!snapshot_has_long_line(&snap, middle.len()));
                assert!(snapshot_has_long_line(&snap, middle.len() - 1));
                for (end, expected) in [
                    (2 + middle.len(), (2..2 + middle.len(), middle)),
                    (2, (0..text.len(), text)),
                ] {
                    editor.update(cx, |ed, cx| {
                        ed.change_selections(Default::default(), window, cx, |s| {
                            s.select_ranges([MultiBufferOffset(2)..MultiBufferOffset(end)]);
                        })
                    });
                    assert_eq!(selection_or_document(&editor, &buffer, cx), Some(expected));
                }
            })
            .expect("window");
    }

    #[test]
    fn highlight_rules_share_a_budget_and_count_empty_unicode_matches() {
        let options = Options {
            mode: Mode::Regex,
            wrap: false,
            ..Options::default()
        };
        let text = "é".repeat(HIGHLIGHT_MATCH_LIMIT + 1);
        let mut remaining = HIGHLIGHT_MATCH_LIMIT;
        let deadline = Instant::now() + Duration::from_secs(60);
        let matches = |text: &str, pattern: &str, remaining: &mut usize, deadline: Instant| {
            let cancel = AtomicBool::new(false);
            highlight_matches(text, pattern, &options, remaining, deadline, &cancel)
                .expect("not capped")
        };
        assert!(matches("é😀é", "(?=.)", &mut remaining, deadline).is_empty());
        assert_eq!(remaining, HIGHLIGHT_MATCH_LIMIT - 3);
        let hits = matches(&text, "é", &mut remaining, deadline);
        assert_eq!(hits.len(), HIGHLIGHT_MATCH_LIMIT - 3);
        assert_eq!(remaining, 0);
        assert!(matches(&text, "é", &mut remaining, deadline).is_empty());
        assert!(matches(&text, "é", &mut 1, Instant::now()).is_empty());
    }

    /// Security audit run 2 (`highlight-regex-aggregate-unbounded`): pattern scanning runs off the
    /// UI thread (`repaint_editor_overlays` returns without blocking on Boost), and a rule whose
    /// find runs into Boost's complexity cap is switched off for the editor's buffer until the
    /// buffer is edited or the rule changes; a newer repaint supersedes any in-flight scan
    /// (MAC-HL-1).
    #[gpui::test]
    async fn a_rule_at_the_complexity_cap_is_off_until_the_buffer_or_the_rule_changes(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(init);
        let rule = HighlightRule {
            name: "catastrophic".into(),
            pattern: "(a+)+b".into(),
            regex: true,
            match_case: false,
            enabled: true,
            rgba: 0xFF00_0044,
        };
        cx.update(|cx| cx.global_mut::<ToolsState>().rules = vec![rule]);
        let text = "a".repeat(30);
        let (window, _workspace, editor, _folder) =
            crate::find::tests::open(text.as_bytes(), cx).await;
        let editor_id = editor.entity_id();

        // Editing queues the scan and returns: the test executor runs background work only when
        // parked, so a find on the UI thread would already have recorded the cap here.
        window
            .update(cx, |_, window, cx| {
                editor.update(cx, |editor, cx| editor.set_text(text.clone(), window, cx))
            })
            .expect("window");
        let first_gen = cx.update(|cx| {
            let state = cx.global::<ToolsState>();
            assert!(
                !state.capped.contains_key(&editor_id),
                "the capped find ran on the UI thread"
            );
            state.scan_tasks.get(&editor_id).map(|task| task.scan_gen)
        });
        assert!(first_gen.is_some(), "background scan should be queued");

        // A repeat repaint for the same buffer/version/rules keeps the in-flight scan running.
        editor.update(cx, repaint_editor_overlays);
        cx.update(|cx| {
            let task_gen = cx
                .global::<ToolsState>()
                .scan_tasks
                .get(&editor_id)
                .map(|task| task.scan_gen);
            assert_eq!(task_gen, first_gen, "in-flight scan should be reused");
        });

        cx.run_until_parked();
        cx.update(|cx| {
            let state = cx.global::<ToolsState>();
            assert!(state.capped.contains_key(&editor_id));
            assert!(!state.scan_tasks.contains_key(&editor_id));
        });

        // With nothing changed, repaint does not even queue a scan.
        editor.update(cx, repaint_editor_overlays);
        cx.update(|cx| {
            assert!(
                !cx.global::<ToolsState>()
                    .scan_tasks
                    .contains_key(&editor_id),
                "nothing changed, no scan queued"
            );
        });
        cx.run_until_parked();

        // Changing the rule via save_rules (even disabling it with spell check off) prunes
        // the stale capped entry immediately.
        let mut disabled = cx.update(|cx| cx.global::<ToolsState>().rules[0].clone());
        disabled.enabled = false;
        cx.update(|cx| save_rules(vec![disabled], cx).expect("save"));
        cx.update(|cx| {
            assert!(
                !cx.global::<ToolsState>().capped.contains_key(&editor_id),
                "disabling a capped rule clears its stale cap entry"
            );
        });

        // Re-enabling / changing the rule queues a fresh background scan.
        cx.update(|cx| {
            let state = cx.global_mut::<ToolsState>();
            state.rules[0].enabled = true;
            state.rules[0].rgba = 0x00FF_0044;
        });
        editor.update(cx, repaint_editor_overlays);
        cx.update(|cx| {
            assert!(
                cx.global::<ToolsState>()
                    .scan_tasks
                    .contains_key(&editor_id),
                "changed rule should queue a background scan"
            );
        });
        cx.run_until_parked();
        cx.update(|cx| {
            assert!(cx.global::<ToolsState>().capped.contains_key(&editor_id));
        });
    }

    /// Superseding an in-flight scan with a newer buffer edit discards the stale scan's layers
    /// and applies only the latest version's highlights.
    #[gpui::test]
    async fn superseded_highlight_scan_does_not_apply_stale_highlights(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(init);
        let rule = HighlightRule {
            name: "literal".into(),
            pattern: "ab".into(),
            regex: false,
            match_case: false,
            enabled: true,
            rgba: 0xFF00_0044,
        };
        cx.update(|cx| cx.global_mut::<ToolsState>().rules = vec![rule]);
        let (window, _workspace, editor, _folder) = crate::find::tests::open(b"zz", cx).await;
        let editor_id = editor.entity_id();
        window
            .update(cx, |_, window, cx| {
                editor.update(cx, |editor, cx| editor.set_text("ab", window, cx))
            })
            .expect("window");
        // Before background scan parks, supersede with an edit that has no matches.
        let first_gen = cx.update(|cx| {
            cx.global::<ToolsState>()
                .scan_tasks
                .get(&editor_id)
                .map(|task| task.scan_gen)
        });
        assert!(first_gen.is_some());
        window
            .update(cx, |_, window, cx| {
                editor.update(cx, |editor, cx| editor.set_text("zz", window, cx))
            })
            .expect("window");
        let second_gen = cx.update(|cx| {
            cx.global::<ToolsState>()
                .scan_tasks
                .get(&editor_id)
                .map(|task| task.scan_gen)
        });
        assert!(second_gen > first_gen);
        cx.run_until_parked();
        cx.update(|cx| {
            let state = cx.global::<ToolsState>();
            assert_eq!(state.painted_layers.get(&editor_id).copied(), Some(0));
            assert!(!state.scan_tasks.contains_key(&editor_id));
        });
    }

    #[test]
    fn unix_filter_pipes_stdin_and_rejects_errors() {
        let out = run_unix_filter_command_with_path("tr 'a-z' 'A-Z'", "hello\nworld\n", None)
            .expect("tr");
        assert_eq!(out, "HELLO\nWORLD\n");

        let empty = run_unix_filter_command_with_path("   ", "x", None).expect_err("empty cmd");
        assert!(empty.contains("empty"));

        let fail = run_unix_filter_command_with_path("echo oops >&2; exit 2", "x", None)
            .expect_err("exit 2");
        assert!(fail.contains("2") && fail.contains("oops"));
    }

    fn filter_within(script: &str, timeout: Duration) -> Result<String, String> {
        let mut cmd = Command::new("/bin/sh");
        cmd.arg("-c").arg(script);
        execute_filter_command(cmd, "", None, timeout)
    }

    /// Up to 10 s for `done` to hold, without signalling anything.
    fn eventually(mut done: impl FnMut() -> bool) -> bool {
        (0..500).any(|_| {
            let held = done();
            if !held {
                std::thread::sleep(Duration::from_millis(20));
            }
            held
        })
    }

    /// FILTER-LEFTOVER (`tessera-formal` FINDINGS-rpc.md §7): a job a filter leaves running in its
    /// process group is killed once the filter exits. The job keeps the filter's stdout, so the
    /// output ends only if the group is killed before the drain waits for end of file. It also
    /// holds the only writer of a FIFO the test reads, so its death shows as end of file there;
    /// the test signals nothing.
    #[test]
    fn a_filter_leaves_no_member_in_its_process_group() {
        use std::io::Read as _;
        use std::os::unix::ffi::OsStrExt as _;
        use std::os::unix::fs::OpenOptionsExt as _;
        let dir = tempfile::tempdir().expect("dir");
        let fifo = dir.path().join("held");
        let c_path = std::ffi::CString::new(fifo.as_os_str().as_bytes()).expect("path");
        // SAFETY: `c_path` is a valid NUL-terminated path.
        assert_eq!(unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) }, 0, "mkfifo");
        // Opened first, so the shell's write open below does not block.
        let mut reader = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&fifo)
            .expect("the FIFO's read end");
        let script = format!(
            "exec 3>'{}'; sleep 60 2>/dev/null & exec 3>&-; echo ok",
            fifo.display()
        );
        let out = run_unix_filter_command_with_path(&script, "", None);
        assert_eq!(out, Ok("ok\n".to_string()));
        let gone = eventually(|| matches!(reader.read(&mut [0u8; 16]), Ok(0)));
        assert!(gone, "the filter's background job outlived the run");
    }

    /// A job left in the group that keeps stderr open does not hold up a filter whose shell has
    /// exited: the group is killed when the exit is seen, before the pipes drain.
    #[test]
    fn a_job_holding_stderr_does_not_hold_up_a_finished_filter() {
        let out = run_unix_filter_command_with_path("sleep 30 >/dev/null & echo ok", "", None);
        assert_eq!(out, Ok("ok\n".to_string()));
    }

    /// A helper outside the filter's group (`set -m` gives it its own) that keeps stdout and
    /// stderr open does not hide a failure: the run waits for stderr until its deadline, reports
    /// the exit status with the stderr it has, and closes its pipe ends, so the helper's next
    /// write, made only once the call has returned, fails.
    #[test]
    fn a_helper_outside_the_group_holding_the_pipes_is_cut_off_at_the_deadline() {
        let dir = tempfile::tempdir().expect("dir");
        let (gate, marker) = (dir.path().join("returned"), dir.path().join("cut-off"));
        let script = format!(
            "set -m; (trap '' PIPE; i=0; while [ ! -e '{}' ] && [ $i -lt 400 ]; do sleep 0.05; \
             i=$((i+1)); done; echo late >&2 || : >'{}') & echo early >&2; exit 3",
            gate.display(),
            marker.display()
        );
        let started = Instant::now();
        let result = filter_within(&script, Duration::from_secs(1));
        let elapsed = started.elapsed();
        std::fs::write(&gate, b"").expect("the gate");
        assert_eq!(result, Err("Filter exited with 3: early".to_string()));
        assert!(
            elapsed >= Duration::from_millis(900),
            "stderr was given up after {elapsed:?}, before the deadline"
        );
        assert!(
            eventually(|| marker.exists()),
            "the run kept the stderr pipe open after it returned"
        );
    }

    /// A failed filter is reported with its status and stderr as soon as stderr ends, though a
    /// helper outside its group keeps stdout open until the test lets it go: output does not
    /// matter then, so the run does not wait for its deadline.
    #[test]
    fn a_failed_filter_is_reported_while_a_helper_holds_stdout() {
        let dir = tempfile::tempdir().expect("dir");
        let gate = dir.path().join("released");
        let script = format!(
            "set -m; (i=0; while [ ! -e '{}' ] && [ $i -lt 400 ]; do sleep 0.05; i=$((i+1)); \
             done) 2>/dev/null & echo bad >&2; exit 4",
            gate.display()
        );
        let started = Instant::now();
        let result = filter_within(&script, Duration::from_secs(5));
        let elapsed = started.elapsed();
        std::fs::write(&gate, b"").expect("the gate");
        assert_eq!(result, Err("Filter exited with 4: bad".to_string()));
        assert!(
            elapsed < Duration::from_secs(2),
            "the failure waited {elapsed:?}, as if for its 5 s deadline"
        );
    }

    /// One poll pass writes at most one chunk of a large input, so the deadline, the stdout cap
    /// and the drains keep running while it is written.
    #[test]
    fn one_pump_pass_writes_at_most_one_chunk_of_input() {
        use std::os::unix::ffi::OsStrExt as _;
        use std::os::unix::fs::OpenOptionsExt as _;
        use std::os::unix::process::CommandExt as _;
        let dir = tempfile::tempdir().expect("dir");
        let fifo = dir.path().join("out");
        let c_path = std::ffi::CString::new(fifo.as_os_str().as_bytes()).expect("path");
        // SAFETY: `c_path` is a valid NUL-terminated path.
        assert_eq!(unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) }, 0, "mkfifo");
        // `cat` copies its stdin into this FIFO, and the test never reads it, so `cat` keeps its
        // stdin open until the test lets both go: the write below cannot meet a closed pipe.
        let held = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&fifo)
            .expect("the FIFO's read end");
        let mut child = Command::new("/bin/sh")
            .arg("-c")
            .arg(format!("cat >'{}'", fifo.display()))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .spawn()
            .expect("the shell");
        let input = "x".repeat(1 << 20);
        let mut pipes = FilterPipes::take(&mut child, &input).expect("the pipes");
        pipes.write_input();
        let written = pipes.written;
        // The shell is this test's own unreaped child, so its group is still its own.
        let _ = kill_process_group(&mut child);
        drop(held);
        assert!(
            written > 0 && written <= FILTER_STDIN_CHUNK,
            "{written} bytes in one pass"
        );
    }

    /// FILTER-STDERR-CAP (`tessera-formal` FINDINGS-rpc.md §9): a filter writing 200 KiB to stderr
    /// finishes the write and reaches its own exit status (not SIGPIPE), and the report keeps
    /// exactly the first 64 KiB.
    #[test]
    fn stderr_past_64_kib_is_drained_and_the_report_keeps_the_first_64_kib() {
        let script = "i=0; while [ $i -lt 200 ]; do printf '%04d%1019s\\n' $i x >&2; \
                      i=$((i+1)); done; exit 3";
        let err = run_unix_filter_command_with_path(script, "", None).expect_err("exit 3");
        let first: String = (0..64).map(|i| format!("{i:04}{:>1019}\n", "x")).collect();
        assert_eq!(first.len(), 64 * 1024);
        assert_eq!(err, format!("Filter exited with 3: {}", first.trim()));
    }
}
