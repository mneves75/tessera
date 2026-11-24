//! Tessera-only BBEdit-inspired power features (`docs/specs/bbedit-features/spec.md`):
//! Command Palette, Open File by Name, Open Counterpart, Pattern Playground, Extract Matches,
//! Process Lines Containing, Find & Select All, Highlight Patterns, native macOS Spell Checking
//! (`NSSpellChecker`), built-in Diff/Compare, Unix Text Filters, Zap Gremlins, Unicode/Quote
//! transforms, Power Text Transforms, Copy/Cut & Append, Paste & Match Indentation, Copy as
//! Styled HTML/RTF, Hex Dump, auto-soft-wrap long lines, and opt-in `.editorconfig` indentation.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::io::{Read as _, Write as _};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use editor::{
    Editor, EditorEvent, HighlightKey, MultiBufferOffset, SelectionEffects, scroll::Autoscroll,
};
use gpui::{
    App, BorrowAppContext as _, ClipboardItem, Context, Entity, EntityId, Global, Hsla,
    Subscription, WeakEntity, Window, actions,
};
use language::{BufferEvent, language_settings::SoftWrap};
use npp_core::doc::{self, Applied, Eol};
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
use workspace::{MultiWorkspace, NewFile, Toast, Workspace};

use crate::tessera_defaults::{
    AUTO_WRAP_LONG_LINES, HONOR_EDITORCONFIG_INDENT, SPELL_CHECK_AS_YOU_TYPE,
};

/// Maximum document byte size scanned by live Highlight Patterns and Spell Checking (`T1` DoS cap).
const LIVE_SCAN_LIMIT: usize = 1 << 20;
/// Maximum stdout bytes accepted from a Unix Text Filter (`MAC-FILTER-1`).
const FILTER_STDOUT_CAP: usize = 16 << 20;
/// Maximum runtime for a Unix Text Filter (`MAC-FILTER-1`).
const FILTER_TIMEOUT: Duration = Duration::from_secs(15);
/// Line length threshold for `autoWrapLongLines` (`MAC-ERG-1`).
const LONG_LINE_THRESHOLD: usize = 8192;
/// Maximum bytes formatted into a Hex Dump tab (`MAC-INSPECT-1`).
const HEX_DUMP_LIMIT: usize = 4 << 20;
/// Base `HighlightKey::HighlightsTreeView` slot for Highlight Patterns (marks use 0..6, spell uses 99).
const HIGHLIGHT_PATTERN_BASE_KEY: usize = 100;
const SPELL_HIGHLIGHT_KEY: usize = 99;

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

const HIGHLIGHT_RULES_FILE: &str = "tessera-highlight-patterns.json";
const MAX_RULES_BYTES: usize = 512 * 1024;

#[derive(Default)]
pub(crate) struct ToolsState {
    pub(crate) rules: Vec<HighlightRule>,
    editors: Vec<WeakEntity<Editor>>,
    /// Per-editor spellcheck & highlight subscriptions.
    subscriptions: HashMap<EntityId, Vec<Subscription>>,
    /// Synthesized indent-only `.editorconfig` overrides per worktree directory.
    editorconfig_rules: HashMap<(WorktreeId, Arc<RelPath>), BTreeMap<String, IndentConfig>>,
}

impl Global for ToolsState {}

/// Folder where user-installed executable Unix Text Filters live (`MAC-FILTER-1`).
pub(crate) fn text_filters_dir(cx: &App) -> PathBuf {
    cx.try_global::<crate::themes::Themes>()
        .map(|themes| themes.folder.join("Text Filters"))
        .unwrap_or_else(|| paths::data_dir().join("Text Filters"))
}

/// Lists executable files inside `<settings>/Text Filters/` (sorted by name, ignoring symlinks).
pub(crate) fn list_text_filters(cx: &App) -> Vec<PathBuf> {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = text_filters_dir(cx);
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            std::fs::symlink_metadata(p).is_ok_and(|m| {
                !m.file_type().is_symlink() && m.is_file() && (m.permissions().mode() & 0o111) != 0
            })
        })
        .collect();
    out.sort();
    out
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

pub(crate) fn save_rules(rules: Vec<HighlightRule>, cx: &mut App) {
    if let Ok(json) = serde_json::to_vec_pretty(&rules)
        && let Some(root) = cx
            .try_global::<crate::themes::Themes>()
            .and_then(|t| t.root.as_ref())
        && let Err(err) = root.write_private(Path::new(HIGHLIGHT_RULES_FILE), &json)
    {
        log::error!("highlight patterns save refused: {err}");
    }
    if cx.has_global::<ToolsState>() {
        cx.global_mut::<ToolsState>().rules = rules;
    }
    repaint_all_editors(cx);
}

pub(crate) fn highlight_rules(cx: &App) -> Vec<HighlightRule> {
    cx.try_global::<ToolsState>()
        .map(|s| s.rules.clone())
        .unwrap_or_default()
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
        editors: Vec::new(),
        subscriptions: HashMap::new(),
        editorconfig_rules: HashMap::new(),
    });
    cx.observe_new(|editor: &mut Editor, _window, cx: &mut Context<Editor>| {
        if !editor.mode().is_full() {
            return;
        }
        let weak = cx.entity().downgrade();
        let editor_id = cx.entity().entity_id();
        cx.update_global(|state: &mut ToolsState, _| {
            state.editors.retain(|e| e.upgrade().is_some());
            let alive: std::collections::HashSet<EntityId> = state
                .editors
                .iter()
                .map(|e| e.entity_id())
                .chain(std::iter::once(editor_id))
                .collect();
            state.subscriptions.retain(|id, _| alive.contains(id));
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
                repaint_editor_overlays(editor, cx);
            }
        });
        cx.update_global(|state: &mut ToolsState, _| {
            state.subscriptions.insert(editor_id, vec![sub_buf, sub_ed]);
        });
    })
    .detach();
}

fn escape_editorconfig_glob(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for ch in name.chars() {
        if matches!(ch, '\\' | '[' | ']' | '*' | '?' | '{' | '}' | '#' | ';') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

fn render_indent_only_editorconfig(entries: &BTreeMap<String, IndentConfig>) -> String {
    let mut out = String::from("root = true\n");
    for (name, cfg) in entries {
        let _ = writeln!(out, "[{}]", escape_editorconfig_glob(name));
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

/// Applies `autoWrapLongLines` and opt-in `.editorconfig` indentation on newly opened editors
/// (`MAC-ERG-1`), without altering Notepad++'s global settings or `ENC-EOL-1` on save.
fn apply_editor_open_ergonomics(editor: &mut Editor, cx: &mut Context<Editor>) {
    let Some(buffer) = editor.buffer().read(cx).as_singleton() else {
        return;
    };
    let is_large =
        crate::documents::global(cx).is_some_and(|docs| docs.is_large(buffer.entity_id()));
    if is_large {
        return;
    }
    if AUTO_WRAP_LONG_LINES.get(cx) {
        let snap = buffer.read(cx).snapshot();
        let has_long_line = snap
            .text()
            .lines()
            .take(512)
            .any(|line| line.len() > LONG_LINE_THRESHOLD);
        if has_long_line {
            editor.set_soft_wrap_mode(SoftWrap::EditorWidth, cx);
        }
    }
    if HONOR_EDITORCONFIG_INDENT.get(cx)
        && let Some(file) = buffer.read(cx).file().cloned()
        && let Some(local) = file.as_local()
    {
        let abs_path = local.abs_path(cx);
        let cfg = editorconfig_for_path(&abs_path, 16);
        if cfg.style.is_some() || cfg.tab_size.is_some() {
            let worktree_id = file.worktree_id(cx);
            let rel_path = file.path();
            let dir_rel: Arc<RelPath> = rel_path
                .parent()
                .map(Into::into)
                .unwrap_or_else(|| RelPath::empty().into());
            let Some(file_name) = abs_path.file_name().and_then(|n| n.to_str()) else {
                return;
            };
            let snippet = cx.update_global(|state: &mut ToolsState, _| {
                let bucket = state
                    .editorconfig_rules
                    .entry((worktree_id, dir_rel.clone()))
                    .or_default();
                bucket.insert(file_name.to_owned(), cfg);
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
        }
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

fn repaint_editor_overlays(editor: &mut Editor, cx: &mut Context<Editor>) {
    let Some(buffer) = editor.buffer().read(cx).as_singleton() else {
        return;
    };
    let is_large =
        crate::documents::global(cx).is_some_and(|docs| docs.is_large(buffer.entity_id()));
    let text = buffer.read(cx).text();
    let rules = highlight_rules(cx);
    let max_layers = rules.len().max(16);
    for idx in 0..max_layers {
        editor.clear_highlights(
            HighlightKey::HighlightsTreeView(HIGHLIGHT_PATTERN_BASE_KEY + idx),
            cx,
        );
    }
    editor.clear_highlights(HighlightKey::HighlightsTreeView(SPELL_HIGHLIGHT_KEY), cx);
    if is_large || text.len() > LIVE_SCAN_LIMIT {
        return;
    }
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    for (idx, rule) in rules.iter().enumerate() {
        if !rule.enabled || rule.pattern.is_empty() {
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
        let mut searcher = Searcher::new(&text);
        let Ok(hits) = searcher.find_all(&rule.pattern, &opts, 0..0) else {
            continue;
        };
        if hits.is_empty() {
            continue;
        }
        let anchors: Vec<Range<editor::Anchor>> = hits
            .into_iter()
            .take(4096)
            .filter(|r| !r.is_empty() && r.end <= text.len())
            .map(|r| {
                snapshot.anchor_after(MultiBufferOffset(r.start))
                    ..snapshot.anchor_before(MultiBufferOffset(r.end))
            })
            .collect();
        if !anchors.is_empty() {
            let color: Hsla = gpui::rgba(rule.rgba).into();
            editor.highlight_background(
                HighlightKey::HighlightsTreeView(HIGHLIGHT_PATTERN_BASE_KEY + idx),
                &anchors,
                move |_, _| color,
                cx,
            );
        }
    }
    if SPELL_CHECK_AS_YOU_TYPE.get(cx) {
        let misspelled = find_misspelled_ranges(&text);
        if !misspelled.is_empty() {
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
    }
}

/// Scans `text` for misspelled words using macOS `NSSpellChecker` (offline, respects system languages).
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
    // Map UTF-16 code unit indices to UTF-8 byte offsets.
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
        let found = checker.checkSpellingOfString_startingAt(&ns_text, offset as isize);
        if found.length == 0 || found.location >= utf16_len {
            break;
        }
        let end_u16 = (found.location + found.length).min(utf16_len);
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

/// Replaces the current selection (or whole document when empty) in one undoable transaction.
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
    let text = buffer.read(cx).text();
    let sel_range = newest_selection_range(&editor, text.len(), cx);
    let range = if sel_range.is_empty() {
        0..text.len()
    } else {
        sel_range
    };
    let Some(slice) = text.get(range.clone()) else {
        return;
    };
    let replaced = match transform(slice) {
        Ok(val) => val,
        Err(err) => {
            toast(workspace, err, cx);
            return;
        }
    };
    if replaced == slice {
        return;
    }
    let Some(documents) = crate::documents::global(cx) else {
        buffer.update(cx, |buf, cx| {
            buf.edit([(range, replaced)], None, cx);
        });
        return;
    };
    if let Some((Some(format), read_only)) = documents.format_of(&buffer, cx) {
        if read_only {
            toast(workspace, "Document is read-only", cx);
            return;
        }
        let snapshot = buffer.read(cx).text_snapshot();
        let applied = Applied::replacing(
            range,
            &replaced,
            &format.exceptions,
            format.eol.unwrap_or(Eol::Unix),
        );
        if let Err(err) = documents.apply_view_edits(&buffer, &snapshot, &format, &applied, cx) {
            toast(workspace, format!("Edit refused: {err:?}"), cx);
        }
    } else {
        buffer.update(cx, |buf, cx| {
            buf.edit([(range, replaced)], None, cx);
        });
    }
}

/// Opens a new untitled tab with `contents`, optional `lang`, and optional `read_only`.
pub(crate) fn open_untitled_with_text(
    workspace: &mut Workspace,
    contents: String,
    lang: Option<LangType>,
    read_only: bool,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    Editor::new_file(workspace, &NewFile, window, cx);
    let Some(editor) = workspace.active_item_as::<Editor>(cx) else {
        return;
    };
    let Some(buffer) = editor.read(cx).buffer().read(cx).as_singleton() else {
        return;
    };
    buffer.update(cx, |buf, cx| {
        let len = buf.len();
        buf.edit([(0..len, contents)], None, cx);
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
    let (_, _, view, _) = crate::commands::document_view(&buffer, cx);
    match extract_matches(&view, &query, &replacement, &options) {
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
    let text = buffer.read(cx).text();
    let mut searcher = Searcher::new(&text);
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
        .take(4096)
        .filter(|r| r.end <= text.len())
        .map(|r| MultiBufferOffset(r.start)..MultiBufferOffset(r.end))
        .collect();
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
    let editors: Vec<Entity<Editor>> = workspace.items_of_type::<Editor>(cx).collect();
    if editors.len() < 2 {
        toast(workspace, "Open at least two documents to compare", cx);
        return;
    }
    let (left_ed, right_ed) = (&editors[0], &editors[1]);
    let (left_name, left_text) = editor_label_and_text(left_ed, cx);
    let (right_name, right_text) = editor_label_and_text(right_ed, cx);
    let report = unified_diff(&left_name, &left_text, &right_name, &right_text);
    let header = format!(
        "# Diff: {left_name}  vs  {right_name} (+{} / -{} lines across {} hunk(s))\n\n{}",
        report.added, report.removed, report.hunks, report.unified
    );
    open_untitled_with_text(workspace, header, Some(LangType::Diff), true, window, cx);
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
    let disk_bytes = match safe_save::read_bound(&path) {
        Ok((bytes, _)) => bytes,
        Err(err) => {
            toast(workspace, format!("Could not read disk file: {err}"), cx);
            return;
        }
    };
    let load_opts = doc::LoadOptions {
        encoding: doc::Encoding::Undecided,
        autodetect: true,
        default_code_page: npp_core::codepage::CodePage::new(1252).expect("Windows-1252"),
    };
    let disk_text = match doc::load(&disk_bytes, &load_opts) {
        Ok(loaded) => loaded.text,
        Err(err) => {
            toast(workspace, format!("Could not decode disk file: {err}"), cx);
            return;
        }
    };
    let live_text = buffer.read(cx).text();
    let label = path.to_string_lossy();
    let report = unified_diff(
        &format!("{label} (on disk)"),
        &disk_text,
        &format!("{label} (buffer)"),
        &live_text,
    );
    let header = format!(
        "# Compare Against Disk: {label} (+{} / -{} lines across {} hunk(s))\n\n{}",
        report.added, report.removed, report.hunks, report.unified
    );
    open_untitled_with_text(workspace, header, Some(LangType::Diff), true, window, cx);
}

/// Used by `tessera diff <left> <right>` over the CLI socket (`MAC-CLI-2` / `MAC-DIFF-1`).
pub(crate) fn open_diff_files(
    workspace: &mut Workspace,
    left: &Path,
    right: &Path,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Result<(), String> {
    let (lb, _) = safe_save::read_bound(left).map_err(|e| format!("{}: {e}", left.display()))?;
    let (rb, _) = safe_save::read_bound(right).map_err(|e| format!("{}: {e}", right.display()))?;
    let load_opts = doc::LoadOptions {
        encoding: doc::Encoding::Undecided,
        autodetect: true,
        default_code_page: npp_core::codepage::CodePage::new(1252).expect("Windows-1252"),
    };
    let lt = doc::load(&lb, &load_opts)
        .map_err(|e| format!("{}: {e}", left.display()))?
        .text;
    let rt = doc::load(&rb, &load_opts)
        .map_err(|e| format!("{}: {e}", right.display()))?
        .text;
    let l_name = left.to_string_lossy();
    let r_name = right.to_string_lossy();
    let report = unified_diff(&l_name, &lt, &r_name, &rt);
    let body = format!(
        "# Diff: {l_name}  vs  {r_name} (+{} / -{} lines across {} hunk(s))\n\n{}",
        report.added, report.removed, report.hunks, report.unified
    );
    open_untitled_with_text(workspace, body, Some(LangType::Diff), true, window, cx);
    Ok(())
}

fn editor_label_and_text(editor: &Entity<Editor>, cx: &App) -> (String, String) {
    let buffer = editor.read(cx).buffer().read(cx).as_singleton();
    let text = buffer
        .as_ref()
        .map(|b| b.read(cx).text())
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

/// Runs a user-supplied Unix Text Filter command (`MAC-FILTER-1`) with stdin, bounded stdout, and timeout.
pub(crate) fn run_unix_filter_command(cmd_line: &str, stdin_text: &str) -> Result<String, String> {
    let trimmed = cmd_line.trim();
    if trimmed.is_empty() {
        return Err("Filter command is empty".into());
    }
    let mut child = Command::new("/bin/sh")
        .arg("-c")
        .arg(trimmed)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Failed to start filter: {e}"))?;

    let input_bytes = stdin_text.as_bytes().to_vec();
    if let Some(mut stdin) = child.stdin.take() {
        std::thread::spawn(move || {
            let _ = stdin.write_all(&input_bytes);
        });
    }
    let stdout_handle = child.stdout.take().map(|out| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = out.take(FILTER_STDOUT_CAP as u64 + 1).read_to_end(&mut buf);
            buf
        })
    });
    let stderr_handle = child.stderr.take().map(|err| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = err.take(64 * 1024).read_to_end(&mut buf);
            buf
        })
    });

    let deadline = Instant::now() + FILTER_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "Unix filter timed out after {} s",
                    FILTER_TIMEOUT.as_secs()
                ));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(15)),
            Err(e) => return Err(format!("Failed waiting for filter: {e}")),
        }
    };
    let stdout = stdout_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    let stderr = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();

    if !status.success() {
        let err_msg = String::from_utf8_lossy(&stderr);
        return Err(format!(
            "Filter exited with {}: {}",
            status.code().map_or("signal".into(), |c| c.to_string()),
            err_msg.trim()
        ));
    }
    if stdout.len() > FILTER_STDOUT_CAP {
        return Err(format!(
            "Filter output exceeded {} MiB cap",
            FILTER_STDOUT_CAP >> 20
        ));
    }
    String::from_utf8(stdout).map_err(|_| "Filter output is not valid UTF-8".into())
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
    let text = buffer.read(cx).text();
    let range = newest_selection_range(&editor, text.len(), cx);
    if range.is_empty() {
        return;
    }
    let piece = &text[range.clone()];
    let prev = cx
        .read_from_clipboard()
        .and_then(|item| item.text())
        .unwrap_or_default();
    let mut combined = prev;
    combined.push_str(piece);
    cx.write_to_clipboard(ClipboardItem::new_string(combined));
    if cut && !editor.read(cx).read_only(cx) {
        replace_selection_or_document(workspace, |_| Ok(String::new()), window, cx);
    }
}

fn paste_matching_indent(
    workspace: &mut Workspace,
    window: &mut Window,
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
    let text = buffer.read(cx).text();
    let start = newest_selection_range(&editor, text.len(), cx).start;
    let line_start = text[..start].rfind('\n').map_or(0, |p| p + 1);
    let line_prefix = &text[line_start..start];
    let indent_len = line_prefix.len() - line_prefix.trim_start_matches([' ', '\t']).len();
    let target_indent = line_prefix[..indent_len].to_owned();
    let formatted = paste_match_indentation(&target_indent, &pasted);
    replace_selection_or_document(workspace, |_| Ok(formatted), window, cx);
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
    let text = buffer.read(cx).text();
    let sel_range = newest_selection_range(&editor, text.len(), cx);
    let range = if sel_range.is_empty() {
        0..text.len()
    } else {
        sel_range
    };
    let runs = crate::highlight::style_runs(&buffer, range.clone(), cx);
    let (default_fg, default_bg) = crate::highlight::default_colours(cx);
    let slice = &text[range];
    let rich = if as_html {
        styled_html_export(slice, &runs, default_fg, default_bg)
    } else {
        styled_rtf_export(slice, &runs, default_fg)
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
    let Some(editor) = workspace.active_item_as::<Editor>(cx) else {
        return;
    };
    let Some(buffer) = editor.read(cx).buffer().read(cx).as_singleton() else {
        return;
    };
    let bytes = if let Some(docs) = crate::documents::global(cx)
        && let Some((Some(format), _)) = docs.format_of(&buffer, cx)
        && let Ok(encoded) = doc::encode(&buffer.read(cx).text(), &format)
    {
        encoded
    } else {
        buffer.read(cx).text().into_bytes()
    };
    let dump = hex_dump(&bytes, 16, HEX_DUMP_LIMIT);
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
    let text = buffer.read(cx).text();
    let ranges = find_misspelled_ranges(&text);
    if ranges.is_empty() {
        toast(workspace, "No misspelled words found", cx);
        return;
    }
    let caret = newest_selection_range(&editor, text.len(), cx).end;
    let next = ranges
        .iter()
        .find(|r| r.start > caret)
        .or_else(|| ranges.first())
        .cloned();
    if let Some(target) = next {
        editor.update(cx, |ed, cx| {
            ed.change_selections(
                SelectionEffects::scroll(Autoscroll::fit()),
                window,
                cx,
                |s| {
                    s.select_ranges([
                        MultiBufferOffset(target.start)..MultiBufferOffset(target.end)
                    ]);
                },
            );
        });
    }
}

/// Arguments collected by [`crate::tessera_modals::ToolPromptModal`].
pub(crate) struct PromptArgs<'a> {
    pub(crate) arg1: &'a str,
    pub(crate) arg2: &'a str,
    pub(crate) flag1: bool,
    pub(crate) flag2: bool,
}

/// Applies parameterized prompt actions invoked from [`crate::tessera_modals::ToolPromptModal`].
pub(crate) fn apply_prompt_tool(
    workspace: &mut Workspace,
    kind: crate::tessera_modals::ToolKind,
    args: PromptArgs<'_>,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let PromptArgs {
        arg1,
        arg2,
        flag1,
        flag2,
    } = args;
    use crate::tessera_modals::ToolKind;
    match kind {
        ToolKind::UnixFilter { from_clipboard } => {
            let cmd = arg1.to_owned();
            let input = if from_clipboard {
                let Some(clip) = cx.read_from_clipboard().and_then(|c| c.text()) else {
                    toast(workspace, "Clipboard is empty", cx);
                    return;
                };
                clip
            } else {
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
                let text = buffer.read(cx).text();
                let sel_range = newest_selection_range(&editor, text.len(), cx);
                let range = if sel_range.is_empty() {
                    0..text.len()
                } else {
                    sel_range
                };
                let Some(slice) = text.get(range) else {
                    return;
                };
                slice.to_owned()
            };
            let bg = cx.background_executor().clone();
            cx.spawn_in(window, async move |workspace, cx| {
                let result = bg
                    .spawn(async move { run_unix_filter_command(&cmd, &input) })
                    .await;
                let _ = workspace.update_in(cx, |workspace, window, cx| match result {
                    Ok(out) => replace_selection_or_document(workspace, |_| Ok(out), window, cx),
                    Err(err) => toast(workspace, err, cx),
                });
            })
            .detach();
        }
        ToolKind::ProcessLines => {
            let opts = Options {
                mode: if flag1 { Mode::Regex } else { Mode::Normal },
                match_case: true,
                ..Options::default()
            };
            let action = if flag2 {
                LineAction::DeleteMatching
            } else {
                LineAction::ExtractMatching
            };
            replace_selection_or_document(
                workspace,
                |s| process_lines_containing(s, arg1, &opts, action).map_err(|e| e.to_string()),
                window,
                cx,
            );
        }
        ToolKind::ZapGremlins => {
            let target = ZapTarget {
                non_ascii: flag1,
                ..ZapTarget::default()
            };
            let mode = if flag2 {
                ZapMode::ReplaceWithEscape
            } else {
                ZapMode::Delete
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
        }
        ToolKind::RegexSort => {
            replace_selection_or_document(
                workspace,
                |s| sort_lines_by_regex(s, arg1, flag1, true, flag2).map_err(|e| e.to_string()),
                window,
                cx,
            );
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
        }
        ToolKind::CsvColumns => {
            let delim = if flag1 { '\t' } else { ',' };
            let indices: Vec<usize> = arg1
                .split(|c: char| !c.is_ascii_digit())
                .filter_map(|t| t.parse::<usize>().ok())
                .collect();
            if indices.is_empty() {
                toast(workspace, "Enter 1-based column numbers (e.g. 2,1,3)", cx);
                return;
            }
            let op = if flag2 {
                ColumnOp::Delete(indices)
            } else {
                ColumnOp::Rearrange(indices)
            };
            replace_selection_or_document(
                workspace,
                |s| Ok(csv_columns(s, delim, &op)),
                window,
                cx,
            );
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
        }
        ToolKind::PrefixSuffix => {
            replace_selection_or_document(
                workspace,
                |s| Ok(prefix_suffix_lines(s, arg1, arg2)),
                window,
                cx,
            );
        }
        ToolKind::HardWrap => {
            let width = arg1.trim().parse::<usize>().unwrap_or(80).clamp(10, 1000);
            replace_selection_or_document(
                workspace,
                |s| Ok(hard_wrap(s, width, flag1)),
                window,
                cx,
            );
        }
    }
}

/// Ensures at least one Tessera window exists and returns its workspace, used by CLI helpers.
pub(crate) fn active_workspace(
    cx: &App,
) -> Option<(gpui::WindowHandle<MultiWorkspace>, Entity<Workspace>)> {
    let win = cx
        .active_window()
        .and_then(|w| w.downcast::<MultiWorkspace>())
        .or_else(|| {
            cx.windows()
                .into_iter()
                .find_map(|w| w.downcast::<MultiWorkspace>())
        })?;
    let ws = win.read(cx).ok()?.workspace().clone();
    Some((win, ws))
}

#[cfg(test)]
mod tests {
    use super::run_unix_filter_command;

    #[test]
    fn unix_filter_pipes_stdin_and_rejects_errors() {
        let out = run_unix_filter_command("tr 'a-z' 'A-Z'", "hello\nworld\n").expect("tr");
        assert_eq!(out, "HELLO\nWORLD\n");

        let empty = run_unix_filter_command("   ", "x").expect_err("empty cmd");
        assert!(empty.contains("empty"));

        let fail = run_unix_filter_command("echo oops >&2; exit 2", "x").expect_err("exit 2");
        assert!(fail.contains("2") && fail.contains("oops"));
    }
}
