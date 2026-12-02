//! Modal UI views for Tessera-only BBEdit-inspired tools (`docs/specs/bbedit-features/spec.md`):
//! Command Palette, Open File by Name, Pattern Playground, Highlight Patterns manager, and
//! parameterized Tool Prompt. Built with [`crate::dialog`] so Enter/Escape/Tab match Tessera.

use std::collections::HashSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use editor::{Editor, EditorEvent};
use gpui::{
    Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, WeakEntity, Window, px,
    size,
};
use npp_core::menu::{CommandId, MAIN_MENU, MenuEntry};
use npp_core::search::{Mode, Options, Searcher};
use npp_core::text_tools::find_regex_captures;
use ui::{Button, Color, Label, LabelSize, ListItem, h_flex, prelude::*, v_flex};
use workspace::item::Item as _;
use workspace::{ModalView, Workspace};

use crate::dialog;
use crate::menus::{Coverage, coverage};
use crate::tessera_tools::{
    ActionCtor, HighlightRule, TESSERA_COMMANDS, apply_prompt_tool, highlight_rules,
    list_text_filters, save_rules,
};

// ---------------------------------------------------------------------------
// 1. Command Palette (`MAC-NAV-1`)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
enum PaletteTarget {
    Npp(CommandId),
    Action(ActionCtor),
}

struct PaletteEntry {
    label: String,
    category: String,
    search_key: String,
    target: PaletteTarget,
}

fn collect_npp_entries(
    entries: &[MenuEntry],
    prefix: &str,
    strings: Option<&npp_core::formats::native_lang::NativeLang>,
    out: &mut Vec<PaletteEntry>,
) {
    for entry in entries {
        match entry {
            MenuEntry::Separator => {}
            MenuEntry::Popup(name, children) => {
                let next = if prefix.is_empty() {
                    (*name).to_owned()
                } else {
                    format!("{prefix} › {name}")
                };
                collect_npp_entries(children, &next, strings, out);
            }
            MenuEntry::Item(label, id) => {
                if coverage(*id) == Coverage::Missing {
                    continue;
                }
                let raw = strings.and_then(|s| s.command(id.value)).unwrap_or(label);
                let clean = raw.replace('&', "");
                let search_key = format!("{prefix} {clean}").to_lowercase();
                out.push(PaletteEntry {
                    label: clean,
                    category: prefix.to_owned(),
                    search_key,
                    target: PaletteTarget::Npp(*id),
                });
            }
        }
    }
}

fn tessera_palette_entries() -> Vec<PaletteEntry> {
    TESSERA_COMMANDS
        .iter()
        .map(|&(category, label, ctor)| PaletteEntry {
            label: label.to_owned(),
            category: category.to_owned(),
            search_key: format!("{category} {label}").to_lowercase(),
            target: PaletteTarget::Action(ctor),
        })
        .collect()
}

/// Subsequence + token fuzzy scorer (lower score = better match).
fn fuzzy_match_score(query: &str, haystack: &str) -> Option<usize> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Some(0);
    }
    if let Some(pos) = haystack.find(&q) {
        return Some(pos);
    }
    let mut score = 500usize;
    let mut rest = haystack;
    let mut all_tokens = true;
    for token in q.split_whitespace() {
        if let Some(rel) = rest.find(token) {
            score += rel;
            rest = &rest[rel + token.len()..];
        } else {
            all_tokens = false;
            break;
        }
    }
    if all_tokens {
        return Some(score);
    }
    // Character-level subsequence fuzzy match (e.g. "ofbn" -> "open file by name").
    let mut sub_score = 2000usize;
    let mut h_chars = haystack.chars().enumerate();
    let mut prev = 0usize;
    for qc in q.chars().filter(|c| !c.is_whitespace()) {
        let mut matched = None;
        for (idx, hc) in h_chars.by_ref() {
            if hc == qc {
                matched = Some(idx);
                break;
            }
        }
        let idx = matched?;
        sub_score += idx.saturating_sub(prev);
        prev = idx + 1;
    }
    Some(sub_score)
}

pub(crate) struct CommandPaletteModal {
    workspace: WeakEntity<Workspace>,
    query: Entity<Editor>,
    entries: Vec<PaletteEntry>,
    selected: usize,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<DismissEvent> for CommandPaletteModal {}
impl ModalView for CommandPaletteModal {}

impl Focusable for CommandPaletteModal {
    fn focus_handle(&self, cx: &gpui::App) -> FocusHandle {
        self.query.focus_handle(cx)
    }
}

impl CommandPaletteModal {
    fn filtered(&self, cx: &gpui::App) -> Vec<usize> {
        let q = dialog::text(&self.query, cx);
        let mut matches: Vec<(usize, usize)> = self
            .entries
            .iter()
            .enumerate()
            .filter_map(|(i, e)| fuzzy_match_score(&q, &e.search_key).map(|s| (s, i)))
            .collect();
        matches.sort_by_key(|&(score, idx)| (score, idx));
        matches.into_iter().take(18).map(|(_, i)| i).collect()
    }

    fn execute(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.entries.get(index) else {
            return;
        };
        let ws = self.workspace.clone();
        let target = entry.target;
        // Dismiss BEFORE dispatching so the workspace/editor regains focus before the command runs.
        cx.emit(DismissEvent);
        window.defer(cx, move |window, cx| match target {
            PaletteTarget::Npp(id) => {
                if let Some(ws) = ws.upgrade() {
                    ws.update(cx, |workspace, cx| {
                        crate::menus::run(workspace, id, window, cx);
                    });
                }
            }
            PaletteTarget::Action(ctor) => {
                window.dispatch_action(ctor(), cx);
            }
        });
    }
}

impl Render for CommandPaletteModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let visible = self.filtered(cx);
        if self.selected >= visible.len() {
            self.selected = 0;
        }
        let rows = visible.iter().enumerate().map(|(row_idx, &entry_idx)| {
            let entry = &self.entries[entry_idx];
            result_row(
                ("cmd-pal", entry_idx),
                &entry.label,
                &entry.category,
                row_idx == self.selected,
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.execute(entry_idx, window, cx);
            }))
        });
        dialog::panel_frame(
            "CommandPaletteModal",
            "Command Palette",
            size(px(560.), px(460.)),
            window,
            cx,
        )
        .on_action(cx.listener(|_, _: &menu::Cancel, _, cx| cx.emit(DismissEvent)))
        .on_action(cx.listener(|this, _: &menu::SelectNext, _, cx| {
            let len = this.filtered(cx).len();
            if len > 0 {
                this.selected = (this.selected + 1) % len;
                cx.notify();
            }
        }))
        .on_action(cx.listener(|this, _: &menu::SelectPrevious, _, cx| {
            let len = this.filtered(cx).len();
            if len > 0 {
                this.selected = if this.selected == 0 {
                    len - 1
                } else {
                    this.selected - 1
                };
                cx.notify();
            }
        }))
        .on_action(cx.listener(|this, _: &menu::Confirm, window, cx| {
            let vis = this.filtered(cx);
            if let Some(&entry_idx) = vis.get(this.selected) {
                this.execute(entry_idx, window, cx);
            }
        }))
        .child(dialog::boxed(&self.query, cx))
        .child(v_flex().gap_1().overflow_hidden().children(rows))
    }
}

/// One result of a searchable list: what the user looks for first, then what tells two alike
/// apart, small and muted. The accessible name keeps both.
fn result_row(id: (&'static str, usize), name: &str, detail: &str, active: bool) -> ListItem {
    ListItem::new(id)
        .aria_role(gpui::accesskit::Role::Button)
        .aria_label(SharedString::from(format!("{name}, {detail}")))
        .toggle_state(active)
        .child(
            h_flex()
                .gap_2()
                .overflow_hidden()
                .child(Label::new(name.to_owned()).flex_none())
                .child(
                    Label::new(detail.to_owned())
                        .size(LabelSize::Small)
                        .color(Color::Muted)
                        .truncate(),
                ),
        )
}

pub(crate) fn open_command_palette(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let weak = cx.entity().downgrade();
    let strings = cx
        .try_global::<crate::localization::Localization>()
        .map(|l| l.strings().clone());
    let mut entries = tessera_palette_entries();
    collect_npp_entries(MAIN_MENU, "", strings.as_ref(), &mut entries);
    dialog::open(workspace, window, cx, |window, cx| {
        let query = dialog::field("", window, cx);
        let sub = cx.subscribe(&query, |this: &mut CommandPaletteModal, _, event, cx| {
            if matches!(event, EditorEvent::BufferEdited) {
                this.selected = 0;
                cx.notify();
            }
        });
        CommandPaletteModal {
            workspace: weak,
            query,
            entries,
            selected: 0,
            _subscriptions: vec![sub],
        }
    });
}

// ---------------------------------------------------------------------------
// 2. Open File by Name (`MAC-NAV-1`)
// ---------------------------------------------------------------------------

const MAX_OPEN_FILE_CANDIDATES: usize = 2000;
const MAX_OPEN_FILE_VISITED: usize = 10_000;

enum FileTarget {
    OpenEditor(WeakEntity<Editor>),
    DiskPath(PathBuf),
}

struct FileCandidate {
    name: String,
    /// Where it is (the parent folder, or "(untitled)"), drawn after the name.
    detail: String,
    search_key: String,
    target: FileTarget,
}

/// The folder a candidate sits in, as the row's detail: the name is already drawn first.
fn parent_of(path: &Path) -> String {
    path.parent()
        .map(|parent| parent.display().to_string())
        .unwrap_or_default()
}

fn scan_dir_bounded(
    dir: &Path,
    seen: &mut HashSet<PathBuf>,
    out: &mut Vec<PathBuf>,
    visited: &mut usize,
    max_files: usize,
    depth: usize,
) {
    if depth > 6 || out.len() >= max_files || *visited >= MAX_OPEN_FILE_VISITED {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        if out.len() >= max_files || *visited >= MAX_OPEN_FILE_VISITED {
            break;
        }
        *visited += 1;
        let p = entry.path();
        if p.file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with('.') || n == "node_modules" || n == "target")
        {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(&p) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_file() {
            if seen.insert(p.clone()) {
                out.push(p);
            }
        } else if meta.is_dir() {
            scan_dir_bounded(&p, seen, out, visited, max_files, depth + 1);
        }
    }
}

pub(crate) struct OpenFileModal {
    workspace: WeakEntity<Workspace>,
    query: Entity<Editor>,
    files: Vec<FileCandidate>,
    selected: usize,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<DismissEvent> for OpenFileModal {}
impl ModalView for OpenFileModal {}

impl Focusable for OpenFileModal {
    fn focus_handle(&self, cx: &gpui::App) -> FocusHandle {
        self.query.focus_handle(cx)
    }
}

impl OpenFileModal {
    fn filtered(&self, cx: &gpui::App) -> Vec<usize> {
        let q = dialog::text(&self.query, cx);
        let mut matches: Vec<(usize, usize)> = self
            .files
            .iter()
            .enumerate()
            .filter_map(|(i, f)| fuzzy_match_score(&q, &f.search_key).map(|s| (s, i)))
            .collect();
        matches.sort_by_key(|&(score, idx)| (score, idx));
        matches.into_iter().take(18).map(|(_, i)| i).collect()
    }

    fn open_entry(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(candidate) = self.files.get(index) else {
            return;
        };
        if let Some(ws) = self.workspace.upgrade() {
            match &candidate.target {
                FileTarget::OpenEditor(weak_ed) => {
                    if let Some(editor) = weak_ed.upgrade() {
                        ws.update(cx, |workspace, cx| {
                            workspace.activate_item(&editor, true, true, window, cx);
                        });
                    }
                }
                FileTarget::DiskPath(path) => {
                    let path = path.clone();
                    ws.update(cx, |workspace, cx| {
                        workspace
                            .open_abs_path(path, workspace::OpenOptions::default(), window, cx)
                            .detach();
                    });
                }
            }
        }
        cx.emit(DismissEvent);
    }
}

impl Render for OpenFileModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let visible = self.filtered(cx);
        if self.selected >= visible.len() {
            self.selected = 0;
        }
        let rows = visible.iter().enumerate().map(|(row_idx, &idx)| {
            let item = &self.files[idx];
            result_row(
                ("open-file", idx),
                &item.name,
                &item.detail,
                row_idx == self.selected,
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_entry(idx, window, cx);
            }))
        });
        dialog::panel_frame(
            "OpenFileModal",
            "Open File by Name",
            size(px(580.), px(460.)),
            window,
            cx,
        )
        .on_action(cx.listener(|_, _: &menu::Cancel, _, cx| cx.emit(DismissEvent)))
        .on_action(cx.listener(|this, _: &menu::SelectNext, _, cx| {
            let len = this.filtered(cx).len();
            if len > 0 {
                this.selected = (this.selected + 1) % len;
                cx.notify();
            }
        }))
        .on_action(cx.listener(|this, _: &menu::SelectPrevious, _, cx| {
            let len = this.filtered(cx).len();
            if len > 0 {
                this.selected = if this.selected == 0 {
                    len - 1
                } else {
                    this.selected - 1
                };
                cx.notify();
            }
        }))
        .on_action(cx.listener(|this, _: &menu::Confirm, window, cx| {
            let vis = this.filtered(cx);
            if let Some(&idx) = vis.get(this.selected) {
                this.open_entry(idx, window, cx);
            }
        }))
        .child(dialog::boxed(&self.query, cx))
        .child(v_flex().gap_1().overflow_hidden().children(rows))
    }
}

pub(crate) fn open_file_by_name(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let weak = cx.entity().downgrade();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut files: Vec<FileCandidate> = Vec::new();
    // 1. Open tabs (both path-backed and untitled, sharing the global 2,000-entry budget).
    for editor in workspace.items_of_type::<Editor>(cx) {
        if files.len() >= MAX_OPEN_FILE_CANDIDATES {
            break;
        }
        let path = editor
            .read(cx)
            .buffer()
            .read(cx)
            .as_singleton()
            .and_then(|b| b.read(cx).file()?.as_local().map(|f| f.abs_path(cx)));
        if let Some(p) = path {
            if seen.insert(p.clone()) {
                let name = p
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let search_key = format!("{name}  —  {} (open)", p.display()).to_lowercase();
                files.push(FileCandidate {
                    detail: format!("{} (open)", parent_of(&p)),
                    name,
                    search_key,
                    target: FileTarget::OpenEditor(editor.downgrade()),
                });
            }
        } else {
            let title = editor.read(cx).tab_content_text(0, cx).to_string();
            let search_key = format!("{title}  —  (untitled)").to_lowercase();
            files.push(FileCandidate {
                name: title,
                detail: "(untitled)".to_owned(),
                search_key,
                target: FileTarget::OpenEditor(editor.downgrade()),
            });
        }
    }
    // 2. Project Panel entries.
    if let Some(project_files) = crate::panels::project::files_in_projects(
        workspace,
        [true, true, true],
        &npp_core::search::filters::Filters::parse(""),
        cx,
    ) {
        for p in project_files {
            if files.len() >= MAX_OPEN_FILE_CANDIDATES {
                break;
            }
            if seen.insert(p.clone()) {
                let name = p
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let search_key = format!("{name}  —  {}", p.display()).to_lowercase();
                files.push(FileCandidate {
                    detail: parent_of(&p),
                    name,
                    search_key,
                    target: FileTarget::DiskPath(p),
                });
            }
        }
    }
    // 3. Folder as Workspace / worktree files (one shared 2,000-entry budget).
    let worktrees: Vec<PathBuf> = workspace
        .worktrees(cx)
        .map(|wt| wt.read(cx).abs_path().to_path_buf())
        .collect();
    let remaining_budget = MAX_OPEN_FILE_CANDIDATES.saturating_sub(files.len());
    let mut disk_paths = Vec::new();
    let mut visited = 0usize;
    for root in worktrees {
        if disk_paths.len() >= remaining_budget || visited >= MAX_OPEN_FILE_VISITED {
            break;
        }
        scan_dir_bounded(
            &root,
            &mut seen,
            &mut disk_paths,
            &mut visited,
            remaining_budget,
            0,
        );
    }
    for path in disk_paths
        .into_iter()
        .take(MAX_OPEN_FILE_CANDIDATES.saturating_sub(files.len()))
    {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let search_key = format!("{name}  —  {}", path.display()).to_lowercase();
        files.push(FileCandidate {
            detail: parent_of(&path),
            name,
            search_key,
            target: FileTarget::DiskPath(path),
        });
    }
    dialog::open(workspace, window, cx, |window, cx| {
        let query = dialog::field("", window, cx);
        let sub = cx.subscribe(&query, |this: &mut OpenFileModal, _, event, cx| {
            if matches!(event, EditorEvent::BufferEdited) {
                this.selected = 0;
                cx.notify();
            }
        });
        OpenFileModal {
            workspace: weak,
            query,
            files,
            selected: 0,
            _subscriptions: vec![sub],
        }
    });
}

// ---------------------------------------------------------------------------
// 3. Pattern Playground (`MAC-REGEX-1`)
// ---------------------------------------------------------------------------

const PLAYGROUND_SAMPLE_CAP: usize = 64 * 1024;

pub(crate) struct PatternPlaygroundModal {
    pattern: Entity<Editor>,
    replacement: Entity<Editor>,
    sample: Entity<Editor>,
    match_case: bool,
    dot_matches_newline: bool,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<DismissEvent> for PatternPlaygroundModal {}
impl ModalView for PatternPlaygroundModal {}

impl Focusable for PatternPlaygroundModal {
    fn focus_handle(&self, cx: &gpui::App) -> FocusHandle {
        self.pattern.focus_handle(cx)
    }
}

impl Render for PatternPlaygroundModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pattern = dialog::text(&self.pattern, cx);
        let replacement = dialog::text(&self.replacement, cx);
        let raw_sample = dialog::text(&self.sample, cx);
        let sample: &str = if raw_sample.len() > PLAYGROUND_SAMPLE_CAP {
            let mut cut = PLAYGROUND_SAMPLE_CAP;
            while cut > 0 && !raw_sample.is_char_boundary(cut) {
                cut -= 1;
            }
            &raw_sample[..cut]
        } else {
            &raw_sample
        };
        let opts = Options {
            mode: Mode::Regex,
            match_case: self.match_case,
            dot_matches_newline: self.dot_matches_newline,
            wrap: true,
            ..Options::default()
        };
        let (summary, capture_lines, error_msg, preview) = if pattern.is_empty() {
            (String::new(), Vec::new(), None, String::new())
        } else {
            match find_regex_captures(
                sample,
                &pattern,
                self.match_case,
                self.dot_matches_newline,
                8,
            ) {
                Ok((count, captures)) => {
                    let lines: Vec<String> = captures
                        .iter()
                        .enumerate()
                        .map(|(i, m)| {
                            if m.groups.is_empty() {
                                format!("#{}: $0={:?}", i + 1, m.full)
                            } else {
                                format!("#{}: $0={:?}  [{}]", i + 1, m.full, m.groups.join(", "))
                            }
                        })
                        .collect();
                    let mut s = Searcher::new(sample);
                    let replaced_preview = match s.replace_all(&pattern, &replacement, &opts, 0..0)
                    {
                        Ok(_) => s.text().chars().take(240).collect(),
                        Err(e) => format!("Replace error: {e}"),
                    };
                    (format!("{count} match(es)"), lines, None, replaced_preview)
                }
                Err(err) => (
                    String::new(),
                    Vec::new(),
                    Some(SharedString::from(err.to_string())),
                    String::new(),
                ),
            }
        };
        let fields = [
            self.pattern.focus_handle(cx),
            self.replacement.focus_handle(cx),
            self.sample.focus_handle(cx),
        ];
        dialog::panel_frame(
            "PatternPlaygroundModal",
            "Pattern Playground",
            size(px(660.), px(560.)),
            window,
            cx,
        )
        .on_action(cx.listener(|_, _: &menu::Cancel, _, cx| cx.emit(DismissEvent)))
        .on_action(cx.listener({
            let fields = fields.clone();
            move |_, _: &menu::SelectNext, window, cx| {
                dialog::next_field(&fields, false, window, cx);
            }
        }))
        .on_action(cx.listener(move |_, _: &menu::SelectPrevious, window, cx| {
            dialog::next_field(&fields, true, window, cx);
        }))
        .child(dialog::row("Pattern", dialog::boxed(&self.pattern, cx)))
        .child(dialog::row("Replace", dialog::boxed(&self.replacement, cx)))
        .child(
            h_flex()
                .gap_3()
                .child(
                    dialog::check("pp-case", "Match case", self.match_case).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.match_case = !this.match_case;
                            cx.notify();
                        },
                    )),
                )
                .child(
                    dialog::check("pp-dot", ". matches newline", self.dot_matches_newline)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.dot_matches_newline = !this.dot_matches_newline;
                            cx.notify();
                        })),
                ),
        )
        .child(Label::new("Sample text").size(LabelSize::Small))
        .child(dialog::boxed_area(&self.sample, cx))
        .children(dialog::error(error_msg.as_ref()))
        .when(!summary.is_empty(), |div| {
            div.child(Label::new(summary).size(LabelSize::Small))
        })
        .when(!capture_lines.is_empty(), |div| {
            div.child(
                v_flex().children(
                    capture_lines
                        .into_iter()
                        .map(|line| Label::new(line).size(LabelSize::XSmall)),
                ),
            )
        })
        .when(!pattern.is_empty() && error_msg.is_none(), |div| {
            div.child(
                Label::new(format!("Replace preview: {preview}")).size(LabelSize::Small),
            )
        })
        .child(
            Label::new(
                "Boost Cheat Sheet: (group) $1..$9 | \\K reset | (?=lookahead) | (?1yes:no) conditional | \\U\\L\\E case",
            )
            .size(LabelSize::XSmall)
            .color(Color::Muted),
        )
        .child(
            h_flex().justify_end().child(
                Button::new("pp-close", "Close")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
            ),
        )
    }
}

pub(crate) fn open_pattern_playground(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let seed = workspace
        .active_item_as::<Editor>(cx)
        .and_then(|ed| {
            let buf = ed.read(cx).buffer().read(cx).as_singleton()?;
            let text = buf.read(cx).text();
            let sel = ed.update(cx, |ed, cx| {
                let d = ed.display_snapshot(cx);
                ed.selections.newest::<editor::MultiBufferOffset>(&d)
            });
            let a = sel.start.0.min(sel.end.0).min(text.len());
            let b = sel.start.0.max(sel.end.0).min(text.len());
            if a < b {
                Some(text[a..b].chars().take(4096).collect::<String>())
            } else {
                Some(text.chars().take(1024).collect::<String>())
            }
        })
        .unwrap_or_default();
    dialog::open(workspace, window, cx, |window, cx| {
        let pattern = dialog::field("", window, cx);
        let replacement = dialog::field("", window, cx);
        let sample = dialog::text_box(false, window, cx);
        sample.update(cx, |ed, cx| ed.set_text(seed, window, cx));
        let subs = vec![
            cx.subscribe(&pattern, |_: &mut PatternPlaygroundModal, _, e, cx| {
                if matches!(e, EditorEvent::BufferEdited) {
                    cx.notify();
                }
            }),
            cx.subscribe(&replacement, |_: &mut PatternPlaygroundModal, _, e, cx| {
                if matches!(e, EditorEvent::BufferEdited) {
                    cx.notify();
                }
            }),
            cx.subscribe(&sample, |_: &mut PatternPlaygroundModal, _, e, cx| {
                if matches!(e, EditorEvent::BufferEdited) {
                    cx.notify();
                }
            }),
        ];
        PatternPlaygroundModal {
            pattern,
            replacement,
            sample,
            match_case: false,
            dot_matches_newline: false,
            _subscriptions: subs,
        }
    });
}

// ---------------------------------------------------------------------------
// 4. Highlight Patterns Manager (`MAC-HL-1`)
// ---------------------------------------------------------------------------

const PRESET_COLORS: &[(&str, u32)] = &[
    ("Amber", 0xFFB30055),
    ("Red", 0xEF535055),
    ("Green", 0x66BB6A55),
    ("Blue", 0x42A5F555),
    ("Purple", 0xAB47BC55),
];

pub(crate) struct HighlightPatternsModal {
    name: Entity<Editor>,
    pattern: Entity<Editor>,
    regex: bool,
    match_case: bool,
    color_idx: usize,
    rules: Vec<HighlightRule>,
    error: Option<SharedString>,
}

impl EventEmitter<DismissEvent> for HighlightPatternsModal {}
impl ModalView for HighlightPatternsModal {}

impl Focusable for HighlightPatternsModal {
    fn focus_handle(&self, cx: &gpui::App) -> FocusHandle {
        self.pattern.focus_handle(cx)
    }
}

impl HighlightPatternsModal {
    fn add_rule(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pat = dialog::text(&self.pattern, cx);
        if pat.is_empty() {
            self.error = Some("Pattern cannot be empty".into());
            cx.notify();
            return;
        }
        let name = dialog::text(&self.name, cx);
        let rgba = PRESET_COLORS
            .get(self.color_idx)
            .map_or(0xFFB30055, |&(_, c)| c);
        let mut next = self.rules.clone();
        next.push(HighlightRule {
            name,
            pattern: pat,
            regex: self.regex,
            match_case: self.match_case,
            enabled: true,
            rgba,
        });
        match save_rules(next.clone(), cx) {
            Ok(()) => {
                self.rules = next;
                self.error = None;
                self.pattern.update(cx, |e, cx| e.set_text("", window, cx));
            }
            Err(err) => self.error = Some(err.into()),
        }
        cx.notify();
    }
}

impl Render for HighlightPatternsModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let fields = [self.name.focus_handle(cx), self.pattern.focus_handle(cx)];
        let rule_rows = self.rules.iter().enumerate().map(|(idx, rule)| {
            let label = format!(
                "{}: {} ({}{})",
                if rule.name.is_empty() {
                    "Rule"
                } else {
                    &rule.name
                },
                rule.pattern,
                if rule.regex { "regex" } else { "literal" },
                if rule.match_case { ", case" } else { "" }
            );
            h_flex()
                .gap_2()
                .child(
                    Button::new(("hl-en", idx), label)
                        .toggle_state(rule.enabled)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let mut next = this.rules.clone();
                            if let Some(r) = next.get_mut(idx) {
                                r.enabled = !r.enabled;
                                match save_rules(next.clone(), cx) {
                                    Ok(()) => {
                                        this.rules = next;
                                        this.error = None;
                                    }
                                    Err(err) => this.error = Some(err.into()),
                                }
                                cx.notify();
                            }
                        })),
                )
                .child(Button::new(("hl-del", idx), "Delete").on_click(cx.listener(
                    move |this, _, _, cx| {
                        if idx < this.rules.len() {
                            let mut next = this.rules.clone();
                            next.remove(idx);
                            match save_rules(next.clone(), cx) {
                                Ok(()) => {
                                    this.rules = next;
                                    this.error = None;
                                }
                                Err(err) => this.error = Some(err.into()),
                            }
                            cx.notify();
                        }
                    },
                )))
        });
        let color_buttons = PRESET_COLORS.iter().enumerate().map(|(idx, &(name, _))| {
            dialog::choice(format!("hl-col-{idx}"), name, idx == self.color_idx).on_click(
                cx.listener(move |this, _, _, cx| {
                    this.color_idx = idx;
                    cx.notify();
                }),
            )
        });
        dialog::panel_frame(
            "HighlightPatternsModal",
            "Highlight Patterns",
            size(px(580.), px(480.)),
            window,
            cx,
        )
        .on_action(cx.listener(|_, _: &menu::Cancel, _, cx| cx.emit(DismissEvent)))
        .on_action(cx.listener(|this, _: &menu::Confirm, window, cx| this.add_rule(window, cx)))
        .on_action(cx.listener({
            let fields = fields.clone();
            move |_, _: &menu::SelectNext, window, cx| {
                dialog::next_field(&fields, false, window, cx);
            }
        }))
        .on_action(cx.listener(move |_, _: &menu::SelectPrevious, window, cx| {
            dialog::next_field(&fields, true, window, cx);
        }))
        // What exists comes first and scrolls, so the form below stays in the frame.
        .child(
            v_flex()
                .id("hl-rules")
                .gap_1()
                .min_h_0()
                .overflow_y_scroll()
                .children(rule_rows),
        )
        .child(dialog::row("Name", dialog::boxed(&self.name, cx)))
        .child(dialog::row("Pattern", dialog::boxed(&self.pattern, cx)))
        .child(
            h_flex()
                .gap_3()
                .child(
                    dialog::check("hl-regex", "Regex (Boost)", self.regex).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.regex = !this.regex;
                            cx.notify();
                        },
                    )),
                )
                .child(
                    dialog::check("hl-case", "Match case", self.match_case).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.match_case = !this.match_case;
                            cx.notify();
                        },
                    )),
                ),
        )
        .child(h_flex().gap_1().children(color_buttons))
        .children(dialog::error(self.error.as_ref()))
        .child(
            h_flex()
                .gap_2()
                .justify_end()
                .child(
                    Button::new("hl-close", "Close")
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                )
                .child(
                    Button::new("hl-add", "Add Rule")
                        .style(ButtonStyle::Filled)
                        .on_click(cx.listener(|this, _, window, cx| this.add_rule(window, cx))),
                ),
        )
    }
}

pub(crate) fn open_highlight_patterns(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let rules = highlight_rules(cx);
    dialog::open(workspace, window, cx, |window, cx| HighlightPatternsModal {
        name: dialog::field("", window, cx),
        pattern: dialog::field("TODO|FIXME", window, cx),
        regex: true,
        match_case: true,
        color_idx: 0,
        rules,
        error: None,
    });
}

// ---------------------------------------------------------------------------
// 5. Unified Parameterized Tool Prompt (`ToolPromptModal`)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ToolKind {
    UnixFilter { from_clipboard: bool },
    ProcessLines,
    ZapGremlins,
    RegexSort,
    RegexDedup,
    CsvColumns,
    Canonize,
    PrefixSuffix,
    HardWrap,
}

impl ToolKind {
    /// The window's title: the menu item the user chose, without its ellipsis.
    fn title(self) -> &'static str {
        match self {
            Self::UnixFilter {
                from_clipboard: false,
            } => "Apply Unix Text Filter",
            Self::UnixFilter {
                from_clipboard: true,
            } => "Paste Using Filter",
            Self::ProcessLines => "Process Lines Containing",
            Self::ZapGremlins => "Zap Gremlins",
            Self::RegexSort => "Regex-Keyed Sort Lines",
            Self::RegexDedup => "Regex-Keyed Deduplicate Lines",
            Self::CsvColumns => "CSV / TSV Columns",
            Self::Canonize => "Canonize",
            Self::PrefixSuffix => "Prefix / Suffix Lines",
            Self::HardWrap => "Hard Wrap",
        }
    }

    fn meta(
        self,
    ) -> (
        &'static str,
        Option<&'static str>,
        Option<&'static str>,
        Option<&'static str>,
        &'static str,
    ) {
        // (field1_label, field2_label, check1_label, check2_label, field1_default)
        match self {
            Self::UnixFilter { .. } => ("Command", None, None, None, "jq ."),
            Self::ProcessLines => (
                "Match",
                None,
                Some("Non-matching lines"),
                Some("Delete lines (unchecked = extract to new tab)"),
                "",
            ),
            Self::ZapGremlins => (
                "Target",
                None,
                Some("Include non-ASCII characters"),
                None,
                "",
            ),
            Self::RegexSort => (
                "Key Regex",
                None,
                Some("Descending"),
                Some("Compare numerically"),
                r"(\d+)",
            ),
            Self::RegexDedup => (
                "Key Regex",
                None,
                Some("Match numbers numerically"),
                Some("Remove all duplicates (leave unique only)"),
                "",
            ),
            Self::CsvColumns => ("Columns", None, Some("Tab-separated (TSV)"), None, "1,2"),
            Self::Canonize => (
                "Table",
                None,
                Some("Use Boost Regex"),
                Some("Match case"),
                "old\tnew",
            ),
            Self::PrefixSuffix => ("Prefix", Some("Suffix"), None, None, ""),
            Self::HardWrap => ("Width", None, Some("Preserve > quote prefixes"), None, "80"),
        }
    }

    fn mode_choices(self) -> &'static [&'static str] {
        match self {
            Self::ProcessLines => &["Normal", "Extended", "Boost Regex"],
            Self::ZapGremlins => &["Delete", "Replace with •", "Replace with \\xNN"],
            Self::CsvColumns => &["Extract", "Rearrange", "Delete"],
            _ => &[],
        }
    }
}

pub(crate) struct ToolPromptModal {
    workspace: WeakEntity<Workspace>,
    focus: FocusHandle,
    kind: ToolKind,
    arg1: Entity<Editor>,
    arg2: Option<Entity<Editor>>,
    flag1: bool,
    flag2: bool,
    mode_idx: usize,
    error: Option<SharedString>,
    saved_filters: Vec<OsString>,
    selected_filter: Option<OsString>,
}

impl EventEmitter<DismissEvent> for ToolPromptModal {}
impl ModalView for ToolPromptModal {}

impl Focusable for ToolPromptModal {
    fn focus_handle(&self, cx: &gpui::App) -> FocusHandle {
        if matches!(self.kind, ToolKind::ZapGremlins) {
            self.focus.clone()
        } else {
            self.arg1.focus_handle(cx)
        }
    }
}

impl ToolPromptModal {
    fn run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let arg1 = dialog::text(&self.arg1, cx);
        let arg2 = self
            .arg2
            .as_ref()
            .map(|e| dialog::text(e, cx))
            .unwrap_or_default();
        let saved_filter = self.selected_filter.take();
        if let Some(ws) = self.workspace.upgrade() {
            let (kind, flag1, flag2, mode_idx) = (self.kind, self.flag1, self.flag2, self.mode_idx);
            let res = ws.update(cx, |workspace, cx| {
                apply_prompt_tool(
                    workspace,
                    kind,
                    crate::tessera_tools::PromptArgs {
                        arg1: &arg1,
                        arg2: &arg2,
                        flag1,
                        flag2,
                        mode_idx,
                        saved_filter: saved_filter.as_deref(),
                    },
                    window,
                    cx,
                )
            });
            if let Err(err) = res {
                self.error = Some(err.into());
                cx.notify();
                return;
            }
        }
        cx.emit(DismissEvent);
    }
}

impl Render for ToolPromptModal {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (label1, label2, check1, check2, _) = self.kind.meta();
        let show_arg1 = !matches!(self.kind, ToolKind::ZapGremlins);
        let is_multiline = matches!(self.kind, ToolKind::Canonize);
        let mut fields = Vec::new();
        if show_arg1 {
            fields.push(self.arg1.focus_handle(cx));
        }
        if let Some(ed2) = &self.arg2 {
            fields.push(ed2.focus_handle(cx));
        }
        let mut frame = dialog::frame("ToolPromptModal", self.kind.title(), cx)
            .track_focus(&self.focus)
            .on_action(cx.listener(|_, _: &menu::Cancel, _, cx| cx.emit(DismissEvent)))
            .on_action(cx.listener(|this, _: &menu::Confirm, window, cx| this.run(window, cx)));
        if fields.len() > 1 {
            let next_fields = fields.clone();
            frame = frame
                .on_action(cx.listener(move |_, _: &menu::SelectNext, window, cx| {
                    dialog::next_field(&next_fields, false, window, cx);
                }))
                .on_action(cx.listener(move |_, _: &menu::SelectPrevious, window, cx| {
                    dialog::next_field(&fields, true, window, cx);
                }));
        }
        if show_arg1 {
            frame = if is_multiline {
                frame
                    .child(
                        Label::new("Lookup table (find<TAB>replace or find => replace per line)")
                            .size(LabelSize::Small),
                    )
                    .child(dialog::boxed_area(&self.arg1, cx))
            } else {
                frame.child(dialog::row(label1, dialog::boxed(&self.arg1, cx)))
            };
        }
        if let (Some(l2), Some(ed2)) = (label2, &self.arg2) {
            frame = frame.child(dialog::row(l2, dialog::boxed(ed2, cx)));
        }
        let modes = self.kind.mode_choices();
        if !modes.is_empty() {
            let btns = modes.iter().enumerate().map(|(idx, &label)| {
                dialog::choice(format!("tp-mode-{idx}"), label, idx == self.mode_idx).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.mode_idx = idx;
                        cx.notify();
                    }),
                )
            });
            frame = frame.child(h_flex().gap_1().children(btns));
        }
        if let Some(c1) = check1 {
            frame = frame.child(
                dialog::check("tp-flag1", c1, self.flag1).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.flag1 = !this.flag1;
                        cx.notify();
                    },
                )),
            );
        }
        if let Some(c2) = check2 {
            frame = frame.child(
                dialog::check("tp-flag2", c2, self.flag2).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.flag2 = !this.flag2;
                        cx.notify();
                    },
                )),
            );
        }
        if !self.saved_filters.is_empty() {
            let btns = self.saved_filters.iter().enumerate().map(|(i, name)| {
                let label = name.to_string_lossy().into_owned();
                let target_name = name.clone();
                Button::new(("saved-flt", i), label).on_click(cx.listener(
                    move |this, _, window, cx| {
                        this.selected_filter = Some(target_name.clone());
                        this.run(window, cx);
                    },
                ))
            });
            frame = frame
                .child(Label::new("Saved Text Filters").size(LabelSize::Small))
                .child(h_flex().gap_1().children(btns));
        }
        frame.children(dialog::error(self.error.as_ref())).child(
            h_flex()
                .justify_end()
                .gap_2()
                .child(
                    Button::new("tp-cancel", "Cancel")
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                )
                .child(
                    Button::new("tp-run", "Run")
                        .style(ButtonStyle::Filled)
                        .on_click(cx.listener(|this, _, window, cx| this.run(window, cx))),
                ),
        )
    }
}

pub(crate) fn open_tool_prompt(
    workspace: &mut Workspace,
    kind: ToolKind,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let weak = cx.entity().downgrade();
    let (_, label2, _, _, default1) = kind.meta();
    let saved_filters = if matches!(kind, ToolKind::UnixFilter { .. }) {
        list_text_filters(cx)
    } else {
        Vec::new()
    };
    dialog::open(workspace, window, cx, |window, cx| {
        let arg1 = if matches!(kind, ToolKind::Canonize) {
            let tb = dialog::text_box(false, window, cx);
            tb.update(cx, |ed, cx| ed.set_text(default1, window, cx));
            tb
        } else {
            dialog::field(default1, window, cx)
        };
        let arg2 = label2.map(|_| dialog::field("", window, cx));
        ToolPromptModal {
            workspace: weak,
            focus: cx.focus_handle(),
            kind,
            arg1,
            arg2,
            flag1: false,
            flag2: false,
            mode_idx: 0,
            error: None,
            saved_filters,
            selected_filter: None,
        }
    });
}
