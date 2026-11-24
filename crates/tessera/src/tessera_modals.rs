//! Modal UI views for Tessera-only BBEdit-inspired tools (`docs/specs/bbedit-features/spec.md`):
//! Command Palette, Open File by Name, Pattern Playground, Highlight Patterns manager, and
//! parameterized Tool Prompt. Built with [`crate::dialog`] so Enter/Escape/Tab match Tessera.

use std::path::{Path, PathBuf};

use editor::Editor;
use gpui::{
    Action, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, WeakEntity, Window, px, size,
};
use npp_core::menu::{CommandId, MAIN_MENU, MenuEntry};
use npp_core::search::{Mode, Options, Searcher};
use npp_core::text_tools::extract_matches;
use ui::{Button, Color, Label, LabelSize, h_flex, prelude::*, v_flex};
use workspace::{ModalView, Workspace};

use crate::dialog;
use crate::menus::{Coverage, coverage};
use crate::tessera_tools::{
    ApplyUnixTextFilter, CanonizeAction, CompareActiveViews, CompareAgainstDisk, ConvertToAscii,
    CopyAndAppend, CopyAsStyledHtml, CopyAsStyledRtf, CsvColumnsAction, CutAndAppend,
    DecomposeUnicode, EducateQuotes, ExtractMatches, FindAndSelectAll, FindNextMisspelledWord,
    HardWrapAction, HexDumpDocument, HighlightRule, NormalizeSpaces, OpenCounterpart,
    OpenFileByName, OpenHighlightPatterns, OpenPatternPlayground, PasteMatchIndentation,
    PasteUsingFilter, PrecomposeUnicode, PrefixSuffixLinesAction, ProcessLinesContainingAction,
    RegexDedupLines, RegexSortLines, StraightenQuotes, StripDiacriticals, ToggleSpellCheck,
    ZapGremlinsAction, apply_prompt_tool, highlight_rules, list_text_filters, save_rules,
};

// ---------------------------------------------------------------------------
// 1. Command Palette (`MAC-NAV-1`)
// ---------------------------------------------------------------------------

type ActionCtor = fn() -> Box<dyn Action>;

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

fn collect_npp_entries(entries: &[MenuEntry], prefix: &str, out: &mut Vec<PaletteEntry>) {
    for entry in entries {
        match entry {
            MenuEntry::Separator => {}
            MenuEntry::Popup(name, children) => {
                let next = if prefix.is_empty() {
                    (*name).to_owned()
                } else {
                    format!("{prefix} › {name}")
                };
                collect_npp_entries(children, &next, out);
            }
            MenuEntry::Item(label, id) => {
                if coverage(*id) == Coverage::Missing {
                    continue;
                }
                let clean = label.replace('&', "");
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
    let items: &[(&str, ActionCtor)] = &[
        ("Open File by Name…", || Box::new(OpenFileByName)),
        ("Open Counterpart", || Box::new(OpenCounterpart)),
        ("Pattern Playground (Boost Regex)…", || {
            Box::new(OpenPatternPlayground)
        }),
        ("Extract Matches to New Document", || {
            Box::new(ExtractMatches)
        }),
        ("Process Lines Containing…", || {
            Box::new(ProcessLinesContainingAction)
        }),
        ("Find & Select All Matches", || Box::new(FindAndSelectAll)),
        ("Highlight Patterns…", || Box::new(OpenHighlightPatterns)),
        ("Compare Active Views (Diff)", || {
            Box::new(CompareActiveViews)
        }),
        ("Compare Against Disk File (Diff)", || {
            Box::new(CompareAgainstDisk)
        }),
        ("Apply Unix Text Filter…", || {
            Box::new(ApplyUnixTextFilter)
        }),
        ("Paste Using Unix Filter…", || Box::new(PasteUsingFilter)),
        ("Zap Gremlins…", || Box::new(ZapGremlinsAction)),
        ("Precompose Unicode (NFC)", || Box::new(PrecomposeUnicode)),
        ("Decompose Unicode (NFD)", || Box::new(DecomposeUnicode)),
        ("Strip Diacriticals", || Box::new(StripDiacriticals)),
        ("Convert to ASCII", || Box::new(ConvertToAscii)),
        ("Normalize Spaces (NBSP → Space)", || {
            Box::new(NormalizeSpaces)
        }),
        ("Educate Quotes", || Box::new(EducateQuotes)),
        ("Straighten Quotes", || Box::new(StraightenQuotes)),
        ("Regex Sort Lines…", || Box::new(RegexSortLines)),
        ("Regex Deduplicate Lines…", || Box::new(RegexDedupLines)),
        ("CSV / TSV Columns…", || Box::new(CsvColumnsAction)),
        ("Canonize (Batch Lookup Replace)…", || {
            Box::new(CanonizeAction)
        }),
        ("Prefix / Suffix Lines…", || {
            Box::new(PrefixSuffixLinesAction)
        }),
        ("Hard Wrap…", || Box::new(HardWrapAction)),
        ("Copy & Append", || Box::new(CopyAndAppend)),
        ("Cut & Append", || Box::new(CutAndAppend)),
        ("Paste & Match Indentation", || {
            Box::new(PasteMatchIndentation)
        }),
        ("Copy as Styled HTML", || Box::new(CopyAsStyledHtml)),
        ("Copy as Styled RTF", || Box::new(CopyAsStyledRtf)),
        ("Hex Dump Front Document", || Box::new(HexDumpDocument)),
        ("Toggle Spell Check", || Box::new(ToggleSpellCheck)),
        ("Find Next Misspelled Word", || {
            Box::new(FindNextMisspelledWord)
        }),
    ];
    items
        .iter()
        .map(|&(label, ctor)| PaletteEntry {
            label: label.to_owned(),
            category: "Tessera".into(),
            search_key: format!("tessera {label}").to_lowercase(),
            target: PaletteTarget::Action(ctor),
        })
        .collect()
}

fn fuzzy_match_score(query: &str, haystack: &str) -> Option<usize> {
    if query.is_empty() {
        return Some(0);
    }
    let q = query.to_lowercase();
    if let Some(pos) = haystack.find(&q) {
        return Some(pos);
    }
    let mut score = 1000usize;
    let mut from = 0usize;
    for token in q.split_whitespace() {
        let rel = haystack[from..].find(token)?;
        score += rel;
        from += rel + token.len();
    }
    Some(score)
}

pub(crate) struct CommandPaletteModal {
    workspace: WeakEntity<Workspace>,
    query: Entity<Editor>,
    entries: Vec<PaletteEntry>,
    selected: usize,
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
        let ws = self.workspace.upgrade();
        match entry.target {
            PaletteTarget::Npp(id) => {
                if let Some(ws) = ws {
                    ws.update(cx, |workspace, cx| {
                        crate::menus::run(workspace, id, window, cx);
                    });
                }
            }
            PaletteTarget::Action(ctor) => {
                let action = ctor();
                window.dispatch_action(action, cx);
            }
        }
        cx.emit(DismissEvent);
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
            let active = row_idx == self.selected;
            let text = format!("{}  —  {}", entry.label, entry.category);
            Button::new(("cmd-pal", entry_idx), text)
                .toggle_state(active)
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

pub(crate) fn open_command_palette(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let weak = cx.entity().downgrade();
    let mut entries = tessera_palette_entries();
    collect_npp_entries(MAIN_MENU, "", &mut entries);
    dialog::open(workspace, window, cx, |window, cx| CommandPaletteModal {
        workspace: weak,
        query: dialog::field("", window, cx),
        entries,
        selected: 0,
    });
}

// ---------------------------------------------------------------------------
// 2. Open File by Name (`MAC-NAV-1`)
// ---------------------------------------------------------------------------

struct FileCandidate {
    display: String,
    search_key: String,
    path: PathBuf,
}

fn scan_dir_bounded(dir: &Path, out: &mut Vec<PathBuf>, depth: usize) {
    if depth > 6 || out.len() >= 2000 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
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
            out.push(p);
        } else if meta.is_dir() {
            scan_dir_bounded(&p, out, depth + 1);
        }
    }
}

pub(crate) struct OpenFileModal {
    workspace: WeakEntity<Workspace>,
    query: Entity<Editor>,
    files: Vec<FileCandidate>,
    selected: usize,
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

    fn open_index(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.files.get(index) else {
            return;
        };
        let path = item.path.clone();
        if let Some(ws) = self.workspace.upgrade() {
            ws.update(cx, |workspace, cx| {
                workspace
                    .open_abs_path(path, workspace::OpenOptions::default(), window, cx)
                    .detach();
            });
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
            Button::new(("ofbn", idx), item.display.clone())
                .toggle_state(row_idx == self.selected)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_index(idx, window, cx);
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
                this.open_index(idx, window, cx);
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
    let mut paths: Vec<PathBuf> = Vec::new();
    for editor in workspace.items_of_type::<Editor>(cx) {
        if let Some(p) = editor
            .read(cx)
            .buffer()
            .read(cx)
            .as_singleton()
            .and_then(|b| b.read(cx).file()?.as_local().map(|f| f.abs_path(cx)))
            && !paths.contains(&p)
        {
            paths.push(p);
        }
    }
    let worktrees: Vec<PathBuf> = workspace
        .worktrees(cx)
        .map(|wt| wt.read(cx).abs_path().to_path_buf())
        .collect();
    for root in worktrees {
        let mut found = Vec::new();
        scan_dir_bounded(&root, &mut found, 0);
        for p in found {
            if !paths.contains(&p) {
                paths.push(p);
            }
        }
    }
    let files = paths
        .into_iter()
        .map(|path| {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let display = format!("{name}  —  {}", path.display());
            let search_key = display.to_lowercase();
            FileCandidate {
                display,
                search_key,
                path,
            }
        })
        .collect();
    dialog::open(workspace, window, cx, |window, cx| OpenFileModal {
        workspace: weak,
        query: dialog::field("", window, cx),
        files,
        selected: 0,
    });
}

// ---------------------------------------------------------------------------
// 3. Pattern Playground (`MAC-REGEX-1`)
// ---------------------------------------------------------------------------

pub(crate) struct PatternPlaygroundModal {
    pattern: Entity<Editor>,
    replacement: Entity<Editor>,
    sample: Entity<Editor>,
    match_case: bool,
    dot_matches_newline: bool,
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
        let sample = dialog::text(&self.sample, cx);
        let opts = Options {
            mode: Mode::Regex,
            match_case: self.match_case,
            dot_matches_newline: self.dot_matches_newline,
            wrap: true,
            ..Options::default()
        };
        let (summary, error_msg, preview) = if pattern.is_empty() {
            (
                "Type a Boost regular expression to test live.".to_owned(),
                None,
                String::new(),
            )
        } else {
            match extract_matches(&sample, &pattern, &replacement, &opts) {
                Ok(hits) => {
                    let count = hits.len();
                    let sample_hits = hits.iter().take(8).cloned().collect::<Vec<_>>().join(" | ");
                    let replaced_preview = if !replacement.is_empty() {
                        let mut s = Searcher::new(&sample);
                        match s.replace_all(&pattern, &replacement, &opts, 0..0) {
                            Ok(_) => s.text().chars().take(240).collect(),
                            Err(e) => format!("Replace error: {e}"),
                        }
                    } else {
                        String::new()
                    };
                    (
                        format!("{count} match(es): {sample_hits}"),
                        None,
                        replaced_preview,
                    )
                }
                Err(err) => (
                    String::new(),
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
            "Pattern Playground (Boost.Regex)",
            size(px(640.), px(520.)),
            window,
            cx,
        )
        .on_action(cx.listener(|_, _: &menu::Cancel, _, cx| cx.emit(DismissEvent)))
        .on_action(cx.listener(move |_, _: &menu::SelectNext, window, cx| {
            dialog::next_field(&fields, false, window, cx);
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
        .when(!preview.is_empty(), |div| {
            div.child(Label::new(format!("Replace preview: {preview}")).size(LabelSize::Small))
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
                Some(text[a..b].to_owned())
            } else {
                Some(text.chars().take(1024).collect())
            }
        })
        .unwrap_or_default();
    dialog::open(workspace, window, cx, |window, cx| {
        let sample = dialog::text_box(false, window, cx);
        sample.update(cx, |ed, cx| ed.set_text(seed, window, cx));
        PatternPlaygroundModal {
            pattern: dialog::field("", window, cx),
            replacement: dialog::field("", window, cx),
            sample,
            match_case: false,
            dot_matches_newline: false,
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
}

impl EventEmitter<DismissEvent> for HighlightPatternsModal {}
impl ModalView for HighlightPatternsModal {}

impl Focusable for HighlightPatternsModal {
    fn focus_handle(&self, cx: &gpui::App) -> FocusHandle {
        self.pattern.focus_handle(cx)
    }
}

impl Render for HighlightPatternsModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
                            if let Some(r) = this.rules.get_mut(idx) {
                                r.enabled = !r.enabled;
                                save_rules(this.rules.clone(), cx);
                                cx.notify();
                            }
                        })),
                )
                .child(Button::new(("hl-del", idx), "Delete").on_click(cx.listener(
                    move |this, _, _, cx| {
                        if idx < this.rules.len() {
                            this.rules.remove(idx);
                            save_rules(this.rules.clone(), cx);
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
            "Highlight Patterns (Persistent Live Highlights)",
            size(px(580.), px(460.)),
            window,
            cx,
        )
        .on_action(cx.listener(|_, _: &menu::Cancel, _, cx| cx.emit(DismissEvent)))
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
        .child(
            h_flex()
                .gap_2()
                .child(Button::new("hl-add", "Add Rule").on_click(cx.listener(
                    |this, _, window, cx| {
                        let pat = dialog::text(&this.pattern, cx);
                        if pat.is_empty() {
                            return;
                        }
                        let name = dialog::text(&this.name, cx);
                        let rgba = PRESET_COLORS
                            .get(this.color_idx)
                            .map_or(0xFFB30055, |&(_, c)| c);
                        this.rules.push(HighlightRule {
                            name,
                            pattern: pat,
                            regex: this.regex,
                            match_case: this.match_case,
                            enabled: true,
                            rgba,
                        });
                        save_rules(this.rules.clone(), cx);
                        this.pattern.update(cx, |e, cx| e.set_text("", window, cx));
                        cx.notify();
                    },
                )))
                .child(
                    Button::new("hl-close", "Close")
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                ),
        )
        .child(v_flex().gap_1().children(rule_rows))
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
    fn title(self) -> &'static str {
        match self {
            Self::UnixFilter {
                from_clipboard: false,
            } => "Apply Unix Text Filter",
            Self::UnixFilter {
                from_clipboard: true,
            } => "Paste Using Unix Text Filter",
            Self::ProcessLines => "Process Lines Containing",
            Self::ZapGremlins => "Zap Gremlins",
            Self::RegexSort => "Regex-Keyed Sort Lines",
            Self::RegexDedup => "Regex-Keyed Process Duplicate Lines",
            Self::CsvColumns => "CSV / TSV Column Operations",
            Self::Canonize => "Canonize (Lookup-Table Batch Replace)",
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
                Some("Use Boost Regex"),
                Some("Delete matching (unchecked = extract)"),
                "",
            ),
            Self::ZapGremlins => (
                "Target",
                None,
                Some("Include non-ASCII characters"),
                Some("Replace with \\xNN / \\u{NNNN} escapes"),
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
            Self::CsvColumns => (
                "Columns",
                None,
                Some("Tab-separated (TSV)"),
                Some("Delete listed columns (unchecked = rearrange)"),
                "1,2",
            ),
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
}

pub(crate) struct ToolPromptModal {
    workspace: WeakEntity<Workspace>,
    kind: ToolKind,
    arg1: Entity<Editor>,
    arg2: Option<Entity<Editor>>,
    flag1: bool,
    flag2: bool,
    saved_filters: Vec<PathBuf>,
}

impl EventEmitter<DismissEvent> for ToolPromptModal {}
impl ModalView for ToolPromptModal {}

impl Focusable for ToolPromptModal {
    fn focus_handle(&self, cx: &gpui::App) -> FocusHandle {
        self.arg1.focus_handle(cx)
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
        if let Some(ws) = self.workspace.upgrade() {
            let (kind, flag1, flag2) = (self.kind, self.flag1, self.flag2);
            ws.update(cx, |workspace, cx| {
                apply_prompt_tool(
                    workspace,
                    kind,
                    crate::tessera_tools::PromptArgs {
                        arg1: &arg1,
                        arg2: &arg2,
                        flag1,
                        flag2,
                    },
                    window,
                    cx,
                );
            });
        }
        cx.emit(DismissEvent);
    }
}

impl Render for ToolPromptModal {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (label1, label2, check1, check2, _) = self.kind.meta();
        let show_arg1 = !matches!(self.kind, ToolKind::ZapGremlins);
        let is_multiline = matches!(self.kind, ToolKind::Canonize);
        let mut frame = dialog::frame("ToolPromptModal", self.kind.title(), cx)
            .on_action(cx.listener(|_, _: &menu::Cancel, _, cx| cx.emit(DismissEvent)))
            .on_action(cx.listener(|this, _: &menu::Confirm, window, cx| this.run(window, cx)));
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
            let btns = self.saved_filters.iter().enumerate().map(|(i, p)| {
                let name = p
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let quoted = format!("'{}'", p.to_string_lossy().replace('\'', "'\\''"));
                Button::new(("saved-flt", i), name).on_click(cx.listener(
                    move |this, _, window, cx| {
                        this.arg1
                            .update(cx, |ed, cx| ed.set_text(quoted.clone(), window, cx));
                        this.run(window, cx);
                    },
                ))
            });
            frame = frame
                .child(Label::new("Saved Text Filters").size(LabelSize::Small))
                .child(h_flex().gap_1().children(btns));
        }
        frame.child(
            h_flex()
                .justify_end()
                .gap_2()
                .child(
                    Button::new("tp-cancel", "Cancel")
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                )
                .child(
                    Button::new("tp-run", "Run")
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
            kind,
            arg1,
            arg2,
            flag1: false,
            flag2: false,
            saved_filters,
        }
    });
}
