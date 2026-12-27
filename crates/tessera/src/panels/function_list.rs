//! The Function List panel (07-panels, FL-PANEL-1): the active document's functions as
//! Notepad++'s rules find them (`npp_core::function_list`), click to jump, sort, reload and the
//! search filter. Sources: `functionListPanel.cpp` (`panel:`) at v8.9.9.

use std::{
    collections::HashMap,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use editor::{
    Editor, EditorEvent, MultiBufferOffset, SelectionEffects, ToOffset as _, scroll::Autoscroll,
};
use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, ScrollHandle, Subscription, Task,
    WeakEntity, Window, prelude::*, px,
};
use npp_core::formats::langs::LangType;
use npp_core::function_list::{self as fl, Item};
use safe_save::settings::Root;
use ui::{Button, Color, IconName, Label, LabelSize, h_flex, prelude::*, v_flex};
use workspace::{
    Workspace,
    dock::{DockPosition, Panel, PanelEvent},
};

gpui::actions!(tessera, [ToggleFunctionList]);

pub fn register(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    let weak = cx.entity().downgrade();
    let panel = cx.new(|cx| FunctionListPanel::new(weak, window, cx));
    workspace.add_panel(panel, window, cx);
    workspace.register_action(|workspace, _: &ToggleFunctionList, window, cx| {
        super::toggle::<FunctionListPanel>(workspace, window, cx);
    });
}

/// What the tree shows for one document.
#[derive(Default)]
struct Parsed {
    /// The root's label, the file name; `None` when the document's language has no parser
    /// (panel:288-297: no root is added).
    root: Option<String>,
    /// The tree in Notepad++'s original parse order (NOT pre-sorted by position), so stable
    /// name sorting preserves parse order for equal-name items.
    tree: Arc<Vec<Item>>,
    /// The same tree pre-sorted by position for fast O(1) unsorted display.
    by_pos: Arc<Vec<Item>>,
    /// Byte offset of each line's start, for `markEntry`.
    line_starts: Vec<usize>,
    /// The parse ran out of its budget (FL-RUN-6): the root shows, with no entries.
    stopped: bool,
}

struct ShownCache {
    source: Arc<Vec<Item>>,
    search: String,
    sorted: bool,
    items: Arc<Vec<Item>>,
}

pub struct FunctionListPanel {
    workspace: WeakEntity<Workspace>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    search: Entity<Editor>,
    editor: Option<WeakEntity<Editor>>,
    /// The full path (or title) of the document the tree is for.
    key: String,
    parsed: Parsed,
    sorted: bool,
    shown_cache: Option<ShownCache>,
    /// Search text and sort per document, kept across switches (`addInStateArray`,
    /// panel:89-121, restored at :318-334).
    states: HashMap<String, (String, bool)>,
    /// The selected row: its path among the shown items of parse `generation`.
    marked: Option<(u64, Vec<usize>)>,
    /// Raised each time a parse lands, so a row, a click or a selection from an earlier tree is
    /// told from the current one (FL-PANEL-3).
    generation: u64,
    active: bool,
    position: DockPosition,
    parsing: Task<()>,
    /// Set while a parse runs: the rows are from the previous one and do nothing (FL-PANEL-3).
    stale: bool,
    /// The running parse's cancel flag, set when a newer parse replaces it.
    cancel: Arc<AtomicBool>,
    _editor_events: Option<Subscription>,
    _subscriptions: Vec<Subscription>,
}

impl FunctionListPanel {
    fn new(workspace: WeakEntity<Workspace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            let mut editor = Editor::single_line(window, cx);
            editor.set_placeholder_text("Search", window, cx);
            editor
        });
        let mut subscriptions = vec![cx.subscribe(&search, |panel, _, event, cx| {
            if matches!(event, EditorEvent::BufferEdited) {
                panel.marked = None;
                cx.notify();
            }
        })];
        if let Some(workspace) = workspace.upgrade() {
            // A document switch reloads a shown list (Notepad_plus.cpp:6997-6998).
            subscriptions.push(cx.subscribe_in(
                &workspace,
                window,
                |panel, _, event, window, cx| {
                    if matches!(event, workspace::Event::ActiveItemChanged) && panel.active {
                        panel.reload(window, cx);
                    }
                },
            ));
        }
        Self {
            workspace,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            search,
            editor: None,
            key: String::new(),
            parsed: Parsed::default(),
            sorted: false,
            shown_cache: None,
            states: HashMap::new(),
            marked: None,
            generation: 0,
            active: false,
            position: DockPosition::Right,
            parsing: Task::ready(()),
            stale: false,
            cancel: Arc::default(),
            _editor_events: None,
            _subscriptions: subscriptions,
        }
    }

    fn search_text(&self, cx: &App) -> String {
        self.search.read(cx).text(cx)
    }

    /// `reload` (panel:247-346): parse the active document again, keeping the previous
    /// document's search text and sort, and restoring this one's. The previous parse is cancelled,
    /// and its rows do nothing until the new parse lands (FL-PANEL-3).
    pub(crate) fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Arc::default();
        self.stale = false;
        if self.parsed.root.is_some() {
            let search = self.search_text(cx);
            self.states.insert(self.key.clone(), (search, self.sorted));
        }
        let editor = self
            .workspace
            .upgrade()
            .and_then(|workspace| workspace.read(cx).active_item_as::<Editor>(cx));
        let Some(editor) = editor else {
            self.editor = None;
            self._editor_events = None;
            self.parsed = Parsed::default();
            self.shown_cache = None;
            cx.notify();
            return;
        };
        self.watch(&editor, window, cx);
        let Document {
            key,
            name,
            lang,
            udl,
            snapshot,
            ..
        } = document(&editor, cx);
        let root = rules_root(cx);
        // functionListPanel.cpp:317-322: a document seen for the first time starts sorted when
        // config.xml's `MISC sortFunctionList` is `yes`.
        let (search, sorted) = self
            .states
            .get(&key)
            .cloned()
            .unwrap_or_else(|| (String::new(), sorts_by_default(cx)));
        self.key = key;
        self.sorted = sorted;
        self.marked = None;
        self.search
            .update(cx, |editor, cx| editor.set_text(search, window, cx));
        self.stale = true;
        let cancel = self.cancel.clone();
        self.parsing = cx.spawn_in(window, async move |panel, cx| {
            let parsed = cx
                .background_spawn(async move {
                    let text = snapshot.text();
                    parse_document(root.as_ref(), lang, udl.as_deref(), &name, &text, &cancel)
                })
                .await;
            panel
                .update(cx, |panel, cx| {
                    if let Some(parsed) = parsed {
                        panel.parsed = parsed;
                        panel.shown_cache = None;
                        panel.generation += 1;
                        panel.marked = None;
                        panel.stale = false;
                    }
                    cx.notify();
                })
                .ok();
        });
        cx.notify();
    }

    fn watch(&mut self, editor: &Entity<Editor>, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .editor
            .as_ref()
            .is_some_and(|known| known.entity_id() == editor.entity_id())
        {
            return;
        }
        self.editor = Some(editor.downgrade());
        self._editor_events = Some(cx.subscribe_in(
            editor,
            window,
            |panel, editor, event, window, cx| match event {
                // A save reloads a shown list (NppIO.cpp:844-847).
                EditorEvent::Saved if panel.active => panel.reload(window, cx),
                // The caret's entry is marked on each UI update (NppNotification.cpp:496-497).
                EditorEvent::SelectionsChanged { .. } => {
                    let caret = editor.read(cx).selections.newest_anchor().head();
                    let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
                    let offset = caret.to_offset(&snapshot).0;
                    panel.mark(offset, cx);
                }
                _ => {}
            },
        ));
    }

    fn line_of(&self, pos: usize) -> usize {
        self.parsed
            .line_starts
            .partition_point(|start| *start <= pos)
            .saturating_sub(1)
    }

    /// Selects the caret's entry (`markEntry`, panel:374-436); rows from before a running parse
    /// are not selected.
    fn mark(&mut self, offset: usize, cx: &mut Context<Self>) {
        if self.stale {
            return;
        }
        let caret = self.line_of(offset);
        let shown = self.shown_cached(cx);
        self.marked =
            fl::mark(&shown, caret, |pos| self.line_of(pos)).map(|path| (self.generation, path));
        cx.notify();
    }

    fn compute_shown(&self, search: &str) -> Arc<Vec<Item>> {
        if search.is_empty() && !self.sorted {
            return Arc::clone(&self.parsed.by_pos);
        }
        let mut items = if search.is_empty() {
            (*self.parsed.tree).clone()
        } else {
            fl::filter(&self.parsed.tree, search)
        };
        if self.sorted {
            fl::sort_by_name(&mut items);
        } else {
            fl::sort_by_position(&mut items);
        }
        Arc::new(items)
    }

    /// Cached version of [`Self::shown`], avoiding cloning and sorting `self.parsed.tree` on
    /// repeated caret moves.
    fn shown_cached(&mut self, cx: &App) -> Arc<Vec<Item>> {
        let search = self.search_text(cx);
        if let Some(cache) = &self.shown_cache
            && Arc::ptr_eq(&cache.source, &self.parsed.tree)
            && cache.sorted == self.sorted
            && cache.search == search
        {
            return Arc::clone(&cache.items);
        }
        let items = self.compute_shown(&search);
        self.shown_cache = Some(ShownCache {
            source: Arc::clone(&self.parsed.tree),
            search,
            sorted: self.sorted,
            items: Arc::clone(&items),
        });
        items
    }

    /// The items on screen: the tree, or the search's flat result (panel:582-628), each in the
    /// chosen order.
    #[cfg(test)]
    fn shown(&self, cx: &App) -> Arc<Vec<Item>> {
        let search = self.search_text(cx);
        if let Some(cache) = &self.shown_cache
            && Arc::ptr_eq(&cache.source, &self.parsed.tree)
            && cache.sorted == self.sorted
            && cache.search == search
        {
            return Arc::clone(&cache.items);
        }
        self.compute_shown(&search)
    }

    /// Whether a row of parse `generation` can act: it is from the tree on screen and no parse
    /// is running (FL-PANEL-3).
    fn live(&self, generation: u64) -> bool {
        !self.stale && generation == self.generation
    }

    /// `openSelection` (panel:480-505): a leaf of parse `generation` with a position moves the
    /// caret there and centers it; the root and class nodes, and rows of any other parse, do
    /// nothing.
    pub(crate) fn open(
        &mut self,
        generation: u64,
        item: &Item,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (true, true, Some(pos)) = (self.live(generation), item.leaf, item.pos) else {
            return;
        };
        let Some(editor) = self.editor.as_ref().and_then(WeakEntity::upgrade) else {
            return;
        };
        editor.update(cx, |editor, cx| {
            let len = editor.buffer().read(cx).len(cx).0;
            let at = MultiBufferOffset(pos.min(len));
            editor.change_selections(
                SelectionEffects::scroll(Autoscroll::center()).unfold(),
                window,
                cx,
                |s| s.select_ranges([at..at]),
            );
            window.focus(&editor.focus_handle(cx), cx);
        });
    }

    /// A click on a row of parse `generation` selects it and focuses the list; a double click
    /// jumps (panel:532-534). A row of another parse, or any row while a parse runs, refuses
    /// the click.
    fn click(
        &mut self,
        generation: u64,
        path: &[usize],
        item: &Item,
        click_count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.live(generation) {
            return;
        }
        self.marked = Some((generation, path.to_vec()));
        window.focus(&self.focus, cx);
        if click_count >= 2 {
            self.open(generation, item, window, cx);
        }
        cx.notify();
    }

    /// Enter on the list (panel:543-549): the selected row jumps, if it was selected in the tree
    /// on screen.
    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(row) = self.visible_rows(cx).into_iter().find(|row| row.marked) {
            self.open(self.generation, &row.item, window, cx);
        }
    }

    fn step(&mut self, down: bool, cx: &mut Context<Self>) {
        if self.stale {
            return;
        }
        let rows = self.visible_rows(cx);
        let marked = rows.iter().position(|row| row.marked);
        let next = match (marked, down) {
            (Some(index), true) => (index + 1).min(rows.len() - 1),
            (Some(index), false) => index.saturating_sub(1),
            (None, _) => 0,
        };
        if let Some(row) = rows.into_iter().nth(next) {
            self.marked = Some((self.generation, row.path));
            let headers =
                usize::from(self.parsed.root.is_some()) + usize::from(self.parsed.stopped);
            self.scroll.scroll_to_item(next + headers);
            cx.notify();
        }
    }

    fn visible_rows(&mut self, cx: &App) -> Vec<Row> {
        let mut rows = Vec::new();
        let shown = self.shown_cached(cx);
        self.rows(&shown, 1, &mut Vec::new(), &mut rows);
        rows
    }

    fn rows(&self, items: &[Item], depth: usize, path: &mut Vec<usize>, out: &mut Vec<Row>) {
        for (ix, item) in items.iter().enumerate() {
            path.push(ix);
            out.push(Row {
                item: Item {
                    label: item.label.clone(),
                    pos: item.pos,
                    children: Vec::new(),
                    leaf: item.leaf,
                },
                depth,
                marked: self.marked.as_ref().is_some_and(|(generation, marked)| {
                    *generation == self.generation && marked == path
                }),
                path: path.clone(),
            });
            self.rows(&item.children, depth + 1, path, out);
            path.pop();
        }
    }
}

struct Row {
    item: Item,
    depth: usize,
    /// The selected row: the caret's entry (`markEntry` selects it) or the one last clicked.
    marked: bool,
    path: Vec<usize>,
}

/// Notepad++'s `LangType` for the Zed languages Tessera's Language menu sets (`menus.rs`,
/// `zed_language`), for a document whose extension names no language.
fn lang_from_zed(name: &str) -> Option<usize> {
    let npp = match name {
        "Plain Text" => "normal",
        "Shell Script" => "bash",
        "C" => "c",
        "C++" => "cpp",
        "CSS" => "css",
        "Go" => "go",
        "JavaScript" => "javascript.js",
        "JSON" => "json",
        "Python" => "python",
        "Rust" => "rust",
        "TypeScript" => "typescript",
        "YAML" => "yaml",
        _ => return None,
    };
    LangType::ALL
        .iter()
        .position(|lang| lang.lang_name() == npp)
}

/// The document `editor` shows, as the parse reads it.
struct Document {
    /// Its full path, or its title when it has no file.
    key: String,
    /// The root's label: its file name, or its title.
    name: String,
    /// Its file on disk, if it has one.
    path: Option<std::path::PathBuf>,
    lang: Option<usize>,
    udl: Option<String>,
    snapshot: editor::MultiBufferSnapshot,
}

fn document(editor: &Entity<Editor>, cx: &App) -> Document {
    let multi = editor.read(cx).buffer().read(cx);
    let title = multi.title(cx).to_string();
    let buffer = multi.as_singleton();
    let path = buffer.as_ref().and_then(|buffer| {
        let buffer = buffer.read(cx);
        Some(buffer.file()?.as_local()?.abs_path(cx))
    });
    let zed_language = buffer
        .as_ref()
        .and_then(|buffer| buffer.read(cx).language().map(|l| l.name().to_string()));
    let name = path
        .as_deref()
        .and_then(Path::file_name)
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| title.clone());
    let ext = Path::new(&name)
        .extension()
        .map(|e| e.to_string_lossy().into_owned())
        .unwrap_or_default();
    let doc_lang = buffer
        .as_ref()
        .and_then(|buffer| crate::highlight::document_language(buffer.entity_id(), cx));
    let (lang, udl) = match doc_lang {
        Some((LangType::User, udl)) => (Some(fl::L_USER), (!udl.is_empty()).then_some(udl)),
        Some((lang_type, _)) => (LangType::ALL.iter().position(|&l| l == lang_type), None),
        None => (
            fl::lang_from_extension(&ext)
                .or_else(|| zed_language.as_deref().and_then(lang_from_zed)),
            None,
        ),
    };
    Document {
        key: path
            .as_ref()
            .map_or(title, |p| p.to_string_lossy().into_owned()),
        name,
        path,
        lang,
        udl,
        snapshot: multi.snapshot(cx),
    }
}

/// The settings folder's own door, for the parse's thread (the themes keep theirs).
fn rules_root(cx: &App) -> Option<Root> {
    cx.try_global::<crate::themes::Themes>()
        .and_then(|themes| themes.root.as_ref())
        .and_then(|root| Root::open(root.path()).ok())
}

/// The rules for `lang`: `overrideMap.xml`'s file for it (functionParser.cpp:334-338).
fn rules(
    root: Option<&Root>,
    lang: usize,
    udl: Option<&str>,
    cancel: Option<&AtomicBool>,
) -> Option<fl::Rules> {
    let map = load(root, "overrideMap.xml", |xml| {
        fl::parse_override_map_with_cancel(xml, cancel)
    })
    .unwrap_or_default();
    if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
        return None;
    }
    load(root, &map.rule_file(lang, udl)?, |xml| {
        fl::parse_rules_with_cancel(xml, cancel)
    })
}

/// `-export=functionList` for `editor`'s document (`NPPM_INTERNAL_EXPORTFUNCLISTANDQUIT`,
/// `NppBigSwitch.cpp:788-797`; `FunctionListPanel::serialize`, panel:174-238): where Notepad++
/// writes it, the document's path and `.result.json`, and the JSON, parsed in the background. A
/// document with no file on disk has none (panel:183-191).
pub(crate) fn export(
    editor: &Entity<Editor>,
    cx: &App,
) -> Option<(std::path::PathBuf, Task<String>)> {
    let document = document(editor, cx);
    let path = document.path.filter(|path| path.is_file())?;
    let mut out = path.into_os_string();
    out.push(".result.json");
    let root = rules_root(cx);
    let task = cx.background_spawn(async move {
        let text = document.snapshot.text();
        let found = document
            .lang
            .and_then(|lang| rules(root.as_ref(), lang, document.udl.as_deref(), None))
            .and_then(|rules| fl::parse(&rules, &text, &fl::Budget::default()).ok())
            .unwrap_or_default();
        fl::export_json(&document.name, &found)
    });
    Some((out.into(), task))
}

/// A rule file from the settings folder's `functionList/`, read through its door, else the one
/// Notepad++ ships (`FunctionParsersManager::init` and `getParser`, functionParser.cpp:35-48,
/// :334-338). A user file that the door refuses (a link, more than `MAX_FILE_BYTES`) or that does
/// not load falls back too.
fn load<T>(root: Option<&Root>, name: &str, parse: impl Fn(&str) -> Option<T>) -> Option<T> {
    let user = root
        .and_then(|root| {
            root.read(
                &Path::new("functionList").join(name),
                npp_core::api::MAX_FILE_BYTES,
            )
            .ok()
        })
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .and_then(|xml| parse(&xml));
    user.or_else(|| {
        fl::SHIPPED
            .iter()
            .find(|(file, _)| *file == name)
            .and_then(|(_, xml)| parse(xml))
    })
}

/// The tree for `text`, or `None` when `cancel` was set: a newer parse replaces this one.
fn parse_document(
    root: Option<&Root>,
    lang: Option<usize>,
    udl: Option<&str>,
    name: &str,
    text: &str,
    cancel: &AtomicBool,
) -> Option<Parsed> {
    let line_starts = std::iter::once(0)
        .chain(text.match_indices('\n').map(|(at, _)| at + 1))
        .collect();
    let rules = lang.and_then(|lang| rules(root, lang, udl, Some(cancel)));
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    let Some(rules) = rules else {
        return Some(Parsed {
            line_starts,
            ..Parsed::default()
        });
    };
    let budget = fl::Budget {
        cancel: Some(cancel),
        ..fl::Budget::default()
    };
    let (tree, by_pos, stopped) = match fl::parse(&rules, text, &budget) {
        Ok(found) => {
            let tree = fl::build_tree(&found);
            let mut by_pos = tree.clone();
            fl::sort_by_position(&mut by_pos);
            (tree, by_pos, false)
        }
        Err(fl::Stopped::Cancelled) => return None,
        Err(fl::Stopped::OverBudget) => (Vec::new(), Vec::new(), true),
    };
    Some(Parsed {
        root: Some(name.to_owned()),
        tree: Arc::new(tree),
        by_pos: Arc::new(by_pos),
        line_starts,
        stopped,
    })
}

impl EventEmitter<PanelEvent> for FunctionListPanel {}

impl Focusable for FunctionListPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for FunctionListPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.visible_rows(cx);
        let selected = cx.theme().colors().element_selected;
        let generation = self.generation;
        v_flex()
            .key_context("FunctionList")
            .track_focus(&self.focus)
            .on_key_down(
                cx.listener(|panel, event: &gpui::KeyDownEvent, window, cx| {
                    if !panel.focus.is_focused(window) {
                        return;
                    }
                    let key = &event.keystroke;
                    match key.key.as_str() {
                        "enter" => panel.confirm(window, cx),
                        "up" | "down" if !key.modifiers.modified() => {
                            panel.step(key.key == "down", cx)
                        }
                        _ => return,
                    }
                    cx.stop_propagation();
                }),
            )
            .size_full()
            .p_2()
            .gap_2()
            .child(
                h_flex()
                    .gap_1()
                    .child(
                        div()
                            .flex_1()
                            .border_1()
                            .border_color(cx.theme().colors().border)
                            .rounded_sm()
                            .px_2()
                            .py_1()
                            .child(self.search.clone()),
                    )
                    .child(
                        Button::new("fl-sort", "Sort")
                            .toggle_state(self.sorted)
                            .on_click(cx.listener(|panel, _, _, cx| {
                                panel.sorted = !panel.sorted;
                                panel.marked = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("fl-reload", "Reload")
                            .on_click(cx.listener(|panel, _, window, cx| panel.reload(window, cx))),
                    ),
            )
            .child(
                v_flex()
                    .id("fl-tree")
                    .flex_1()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .when_some(self.parsed.root.clone(), |this, root| {
                        this.child(Label::new(root).size(LabelSize::Small).color(Color::Muted))
                    })
                    .when(self.parsed.stopped, |this| {
                        this.child(
                            Label::new("Too large to list")
                                .size(LabelSize::Small)
                                .color(Color::Muted),
                        )
                    })
                    .children(rows.into_iter().enumerate().map(|(ix, row)| {
                        let item = row.item.clone();
                        let path = row.path.clone();
                        h_flex()
                            .id(("fl-row", ix))
                            .debug_selector(move || format!("fl-row-{ix}"))
                            .pl(px(12. * row.depth as f32))
                            .when(row.marked, |this| this.bg(selected))
                            // A stale row keeps the list's container from taking focus too.
                            .when(self.stale, |this| {
                                this.on_mouse_down(gpui::MouseButton::Left, |_, window, _| {
                                    window.prevent_default()
                                })
                            })
                            .child(
                                Label::new(row.item.label.clone())
                                    .size(LabelSize::Small)
                                    .when(self.stale, |label| label.color(Color::Disabled)),
                            )
                            .on_click(cx.listener(
                                move |panel, event: &gpui::ClickEvent, window, cx| {
                                    panel.click(
                                        generation,
                                        &path,
                                        &item,
                                        event.click_count(),
                                        window,
                                        cx,
                                    )
                                },
                            ))
                    })),
            )
    }
}

impl Panel for FunctionListPanel {
    fn persistent_name() -> &'static str {
        "FunctionList"
    }

    fn panel_key() -> &'static str {
        "FunctionList"
    }

    fn position(&self, _window: &Window, _cx: &App) -> DockPosition {
        self.position
    }

    fn position_is_valid(&self, position: DockPosition) -> bool {
        matches!(position, DockPosition::Left | DockPosition::Right)
    }

    fn set_position(
        &mut self,
        position: DockPosition,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.position = position;
        cx.notify();
    }

    fn default_size(&self, _window: &Window, _cx: &App) -> gpui::Pixels {
        px(280.)
    }

    fn icon(&self, _window: &Window, _cx: &App) -> Option<IconName> {
        Some(IconName::ListTree)
    }

    fn icon_tooltip(&self, _window: &Window, _cx: &App) -> Option<&'static str> {
        Some("Function List")
    }

    fn toggle_action(&self) -> Box<dyn gpui::Action> {
        Box::new(ToggleFunctionList)
    }

    fn activation_priority(&self) -> u32 {
        9
    }

    /// Showing the panel reloads it (`launchFunctionList`, NppCommands.cpp:1298-1301).
    fn set_active(&mut self, active: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.active = active;
        if active {
            // The workspace is mid-update while it activates a panel.
            cx.defer_in(window, |panel, window, cx| panel.reload(window, cx));
        }
    }
}

/// `MISC sortFunctionList` (`Parameters.cpp:7022`, `getBoolAttribute`: `yes`, else off).
fn sorts_by_default(cx: &App) -> bool {
    cx.try_global::<crate::preferences::Preferences>()
        .and_then(|preferences| preferences.config.value("MISC", Some("sortFunctionList")))
        == Some("yes")
}

#[cfg(test)]
mod tests {
    use super::super::command;
    use super::*;

    const SOURCE: &str = "class Point:\n    def move(self, dx):\n        pass\n\ndef zeta():\n    pass\n\ndef alpha():\n    pass\n";

    fn caret(editor: &Entity<Editor>, cx: &mut gpui::VisualTestContext) -> usize {
        editor.update(cx, |editor, cx| {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            editor
                .selections
                .newest_anchor()
                .head()
                .to_offset(&snapshot)
                .0
        })
    }

    /// Opens `shapes.py` holding [`SOURCE`], shows the Function List and waits for its rows.
    async fn shown_list(
        cx: &mut gpui::TestAppContext,
    ) -> (
        tempfile::TempDir,
        Entity<Editor>,
        Entity<FunctionListPanel>,
        gpui::VisualTestContext,
    ) {
        let app_state = crate::tests::real_app_state(cx);
        let folder = tempfile::tempdir().expect("temporary folder");
        let path = folder.path().join("shapes.py");
        std::fs::write(&path, SOURCE).expect("write");
        cx.update(|cx| crate::open_in_new_window(vec![path.clone()], app_state, cx))
            .await
            .expect("window");
        let window = cx
            .update(|cx| cx.windows()[0].downcast::<workspace::MultiWorkspace>())
            .expect("a workspace window");
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("window");
        let mut editor = None;
        for _ in 0..200 {
            cx.run_until_parked();
            editor = workspace.read_with(cx, |w, cx| w.active_item_as::<Editor>(cx));
            if editor.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let editor = editor.expect("the file is open");
        let mut cx = gpui::VisualTestContext::from_window(window.into(), cx);
        let id = command("IDM_VIEW_FUNC_LIST");
        cx.update(|window, cx| {
            window.dispatch_action(Box::new(crate::menus::NppCommand { id }), cx)
        });
        let panel = workspace
            .read_with(&cx, |w, cx| w.panel::<FunctionListPanel>(cx))
            .expect("the panel is registered");
        for _ in 0..200 {
            cx.run_until_parked();
            if panel.read_with(&cx, |p, _| !p.parsed.tree.is_empty()) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        (folder, editor, panel, cx)
    }

    /// FL-PANEL-2: each document keeps its own search text and Sort across switches
    /// (panel:89-121, :318-334): a second document starts with neither, and switching back
    /// restores the first document's.
    #[gpui::test]
    async fn search_text_and_sort_are_kept_per_document(cx: &mut gpui::TestAppContext) {
        let (folder, first, panel, mut cx) = shown_list(cx).await;
        let cx = &mut cx;
        let workspace = panel
            .read_with(cx, |p, _| p.workspace.upgrade())
            .expect("the workspace");
        let search = panel.read_with(cx, |p, _| p.search.clone());
        search.update_in(cx, |editor, window, cx| editor.set_text("MOV", window, cx));
        panel.update(cx, |p, _| p.sorted = true);

        let other = folder.path().join("other.py");
        std::fs::write(&other, SOURCE).expect("write");
        workspace
            .update_in(cx, |w, window, cx| {
                w.open_abs_path(other, workspace::OpenOptions::default(), window, cx)
            })
            .await
            .expect("opened");
        let state = |cx: &mut gpui::VisualTestContext| {
            panel.read_with(cx, |p, cx| (p.search_text(cx), p.sorted))
        };
        let wait_for = |want: (String, bool), cx: &mut gpui::VisualTestContext| {
            for _ in 0..200 {
                cx.run_until_parked();
                if state(cx) == want {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            assert_eq!(state(cx), want);
        };
        wait_for((String::new(), false), cx);

        workspace.update_in(cx, |w, window, cx| {
            w.activate_item(&first, true, true, window, cx);
        });
        wait_for(("MOV".to_owned(), true), cx);
    }

    /// FL-PANEL-3: while a reparse runs, a row from the previous parse does nothing, so a click
    /// never jumps by a range the document no longer has; the new rows jump.
    /// FL-PANEL-5: `MISC sortFunctionList` `yes` sorts a document the panel has not shown yet
    /// (`functionListPanel.cpp:317-322`); one it has shown keeps its own sort.
    #[gpui::test]
    async fn sort_function_list_sorts_a_new_document(cx: &mut gpui::TestAppContext) {
        let (_folder, _editor, panel, mut cx) = shown_list(cx).await;
        let cx = &mut cx;
        assert!(
            !panel.read_with(cx, |panel, _| panel.sorted),
            "off by default"
        );
        cx.update(|_, cx| {
            cx.global_mut::<crate::preferences::Preferences>().change(
                "MISC",
                Some("sortFunctionList"),
                "yes",
            )
        });
        panel.update_in(cx, |panel, window, cx| panel.reload(window, cx));
        assert!(
            !panel.read_with(cx, |panel, _| panel.sorted),
            "a shown document keeps its sort"
        );
        // The document as if never shown: its kept state goes under another key.
        panel.update_in(cx, |panel, window, cx| {
            panel.states.clear();
            panel.key = "another document".into();
            panel.reload(window, cx);
        });
        assert!(panel.read_with(cx, |panel, _| panel.sorted));
    }

    #[gpui::test]
    async fn a_row_from_before_a_reparse_never_jumps(cx: &mut gpui::TestAppContext) {
        let (_folder, editor, panel, mut cx) = shown_list(cx).await;
        let cx = &mut cx;
        let zeta = panel.read_with(cx, |panel, cx| panel.shown(cx)[1].clone());
        assert_eq!(zeta.label, "zeta()");
        let moved = "# moved down\n\n";
        editor.update_in(cx, |editor, window, cx| {
            editor.change_selections(Default::default(), window, cx, |s| {
                s.select_ranges([MultiBufferOffset(0)..MultiBufferOffset(0)])
            });
            editor.insert(moved, window, cx);
        });
        let before = caret(&editor, cx);
        let old = panel.read_with(cx, |panel, _| panel.generation);
        panel.update_in(cx, |panel, window, cx| {
            panel.reload(window, cx);
            panel.open(old, &zeta, window, cx);
        });
        assert_eq!(caret(&editor, cx), before, "the old row does not jump");

        for _ in 0..200 {
            cx.run_until_parked();
            if panel.read_with(cx, |p, _| !p.parsed.tree.is_empty() && !p.stale) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        // A row kept from the old tree still does nothing once the new one lands.
        panel.update_in(cx, |panel, window, cx| panel.open(old, &zeta, window, cx));
        assert_eq!(caret(&editor, cx), before);
        let zeta = panel.read_with(cx, |panel, cx| panel.shown(cx)[1].clone());
        panel.update_in(cx, |panel, window, cx| {
            panel.open(panel.generation, &zeta, window, cx)
        });
        let text = format!("{moved}{SOURCE}");
        assert_eq!(caret(&editor, cx), text.find("zeta").expect("in the text"));
    }

    /// FL-PANEL-3: while a reparse runs, a click on a row of the previous parse neither selects
    /// nor focuses, so Enter after the new parse lands never jumps to the row now at that index.
    #[gpui::test]
    async fn enter_after_a_reparse_never_jumps_by_index(cx: &mut gpui::TestAppContext) {
        let (_folder, editor, panel, mut cx) = shown_list(cx).await;
        let cx = &mut cx;
        // Rows: Point, move, zeta, alpha; alpha is at [2].
        let alpha = panel.read_with(cx, |panel, cx| panel.shown(cx)[2].clone());
        assert_eq!(alpha.label, "alpha()");
        // A new function before zeta puts zeta at [2].
        let at = SOURCE.find("def zeta").expect("in the source");
        editor.update_in(cx, |editor, window, cx| {
            editor.change_selections(Default::default(), window, cx, |s| {
                s.select_ranges([MultiBufferOffset(at)..MultiBufferOffset(at)])
            });
            editor.insert("def aaa():\n    pass\n\n", window, cx);
            editor.change_selections(Default::default(), window, cx, |s| {
                s.select_ranges([MultiBufferOffset(0)..MultiBufferOffset(0)])
            });
        });
        cx.run_until_parked();
        let old = panel.read_with(cx, |panel, _| panel.generation);
        panel.update_in(cx, |panel, window, cx| {
            panel.reload(window, cx);
            panel.click(old, &[2], &alpha, 1, window, cx);
            assert!(
                !panel.focus.is_focused(window),
                "a stale click does not focus"
            );
        });
        for _ in 0..200 {
            cx.run_until_parked();
            if panel.read_with(cx, |p, _| !p.stale) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panel.update_in(cx, |panel, window, cx| {
            window.focus(&panel.focus_handle(cx), cx)
        });
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        assert_eq!(caret(&editor, cx), 0, "nothing jumps");
    }

    /// FL-PANEL-3: a mouse click or double click on a row while a parse runs neither selects,
    /// focuses the list nor jumps.
    #[gpui::test]
    async fn a_stale_row_refuses_the_mouse(cx: &mut gpui::TestAppContext) {
        let (_folder, editor, panel, mut cx) = shown_list(cx).await;
        let cx = &mut cx;
        editor.update_in(cx, |editor, window, cx| {
            window.focus(&editor.focus_handle(cx), cx)
        });
        // The parse would land as soon as an event parks the executor; the flag stands for it.
        panel.update(cx, |panel, cx| {
            panel.marked = None;
            panel.stale = true;
            cx.notify();
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let zeta = cx.debug_bounds("fl-row-2").expect("zeta's row").center();
        let start = caret(&editor, cx);
        let none = gpui::Modifiers::default();
        for click_count in [1, 2] {
            cx.simulate_event(gpui::MouseDownEvent {
                position: zeta,
                modifiers: none,
                button: gpui::MouseButton::Left,
                click_count,
                first_mouse: false,
            });
            cx.simulate_event(gpui::MouseUpEvent {
                position: zeta,
                modifiers: none,
                button: gpui::MouseButton::Left,
                click_count,
            });
            cx.run_until_parked();
        }
        assert_eq!(caret(&editor, cx), start, "nothing jumps");
        assert!(
            panel.read_with(cx, |p, _| p.marked.is_none()),
            "nothing selected"
        );
        let focused = panel.update_in(cx, |p, window, cx| p.focus.contains_focused(window, cx));
        assert!(!focused, "the list takes no focus");
    }

    /// FL-PANEL-4: a single click on a row selects it and leaves the caret; a double click
    /// jumps (panel:532-534); Enter jumps to the selected row (panel:543-549).
    #[gpui::test]
    async fn a_row_jumps_on_double_click_and_enter_not_on_a_click(cx: &mut gpui::TestAppContext) {
        let (_folder, editor, panel, mut cx) = shown_list(cx).await;
        let cx = &mut cx;
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let none = gpui::Modifiers::default();
        // Rows: Point, move, zeta, alpha.
        let zeta = cx.debug_bounds("fl-row-2").expect("zeta's row").center();
        let start = caret(&editor, cx);
        cx.simulate_click(zeta, none);
        cx.run_until_parked();
        assert_eq!(caret(&editor, cx), start, "a click only selects");
        cx.simulate_event(gpui::MouseDownEvent {
            position: zeta,
            modifiers: none,
            button: gpui::MouseButton::Left,
            click_count: 2,
            first_mouse: false,
        });
        cx.simulate_event(gpui::MouseUpEvent {
            position: zeta,
            modifiers: none,
            button: gpui::MouseButton::Left,
            click_count: 2,
        });
        cx.run_until_parked();
        assert_eq!(
            caret(&editor, cx),
            SOURCE.find("zeta").expect("in the source")
        );

        cx.update(|window, cx| window.draw(cx).clear(cx));
        let alpha = cx.debug_bounds("fl-row-3").expect("alpha's row").center();
        cx.simulate_click(alpha, none);
        cx.run_until_parked();
        assert_eq!(
            caret(&editor, cx),
            SOURCE.find("zeta").expect("in the source")
        );
        panel.update_in(cx, |panel, window, cx| {
            window.focus(&panel.focus_handle(cx), cx)
        });
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        assert_eq!(
            caret(&editor, cx),
            SOURCE.find("alpha").expect("in the source")
        );
    }

    /// FL-PANEL-1: View > Function List shows the active Python file's functions as Notepad++'s
    /// python.xml finds them; a click moves the caret to the entry; Sort orders by name; the
    /// search box keeps the matching leaves; the command hides the shown panel.
    #[gpui::test]
    async fn the_function_list_lists_jumps_sorts_filters_and_hides(cx: &mut gpui::TestAppContext) {
        let app_state = crate::tests::real_app_state(cx);
        let folder = tempfile::tempdir().expect("temporary folder");
        let path = folder.path().join("shapes.py");
        std::fs::write(&path, SOURCE).expect("write");
        cx.update(|cx| crate::open_in_new_window(vec![path.clone()], app_state, cx))
            .await
            .expect("window");
        let window = cx
            .update(|cx| cx.windows()[0].downcast::<workspace::MultiWorkspace>())
            .expect("a workspace window");
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("window");
        let mut editor = None;
        for _ in 0..200 {
            cx.run_until_parked();
            editor = workspace.read_with(cx, |w, cx| w.active_item_as::<Editor>(cx));
            if editor.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let editor = editor.expect("the file is open");
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);

        let id = command("IDM_VIEW_FUNC_LIST");
        assert_eq!(crate::menus::coverage(id), crate::menus::Coverage::Tessera);
        cx.update(|window, cx| {
            window.dispatch_action(Box::new(crate::menus::NppCommand { id }), cx)
        });
        let panel = workspace
            .read_with(cx, |w, cx| w.panel::<FunctionListPanel>(cx))
            .expect("the panel is registered");
        let mut labels = Vec::new();
        for _ in 0..200 {
            cx.run_until_parked();
            labels = panel.read_with(cx, |panel, cx| {
                let mut rows = Vec::new();
                panel.rows(&panel.shown(cx), 0, &mut Vec::new(), &mut rows);
                rows.into_iter()
                    .map(|row| format!("{}{}", "  ".repeat(row.depth), row.item.label))
                    .collect::<Vec<_>>()
            });
            if !labels.is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(workspace.read_with(cx, super::super::is_shown::<FunctionListPanel>));
        assert_eq!(
            panel.read_with(cx, |p, _| p.parsed.root.clone()).as_deref(),
            Some("shapes.py")
        );
        assert_eq!(labels, ["Point", "  move(self, dx)", "zeta()", "alpha()"]);

        // A click on "zeta()" puts the caret at its name.
        let zeta = panel.read_with(cx, |panel, cx| panel.shown(cx)[1].clone());
        panel.update_in(cx, |panel, window, cx| {
            panel.open(panel.generation, &zeta, window, cx)
        });
        cx.run_until_parked();
        let caret = editor.update(cx, |editor, cx| {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            editor
                .selections
                .newest_anchor()
                .head()
                .to_offset(&snapshot)
                .0
        });
        assert_eq!(caret, SOURCE.find("zeta").expect("in the source"));

        // Sort by name, then filter.
        panel.update(cx, |panel, cx| {
            panel.sorted = true;
            cx.notify();
        });
        let names = panel.read_with(cx, |p, cx| {
            p.shown(cx)
                .iter()
                .map(|i| i.label.clone())
                .collect::<Vec<_>>()
        });
        assert_eq!(names, ["alpha()", "Point", "zeta()"]);
        let search = panel.read_with(cx, |p, _| p.search.clone());
        search.update_in(cx, |editor, window, cx| editor.set_text("MOV", window, cx));
        let names = panel.read_with(cx, |p, cx| {
            p.shown(cx)
                .iter()
                .map(|i| i.label.clone())
                .collect::<Vec<_>>()
        });
        assert_eq!(names, ["move(self, dx)"]);

        // The same command hides it.
        cx.update(|window, cx| {
            window.dispatch_action(Box::new(crate::menus::NppCommand { id }), cx)
        });
        cx.run_until_parked();
        assert!(!workspace.read_with(cx, super::super::is_shown::<FunctionListPanel>));
    }

    /// A text file has a language (normal) but no shipped parser: the panel shows no root.
    #[test]
    fn a_language_without_a_parser_shows_no_root() {
        let go = AtomicBool::new(false);
        let parsed = parse_document(
            None,
            fl::lang_from_extension("txt"),
            None,
            "a.txt",
            "def a():\n",
            &go,
        )
        .expect("not cancelled");
        assert!(parsed.root.is_none());
        assert!(parsed.tree.is_empty());
        let parsed = parse_document(None, None, None, "a", "x\n", &go).expect("not cancelled");
        assert!(parsed.root.is_none());
    }

    /// A user rule file is read through the settings door, bound like every settings read: one
    /// over the limit, or a link in its place, is refused and the shipped file is used.
    #[test]
    fn a_user_rule_file_too_big_or_linked_falls_back_to_the_shipped_one() {
        let folder = tempfile::tempdir().expect("temp");
        let settings = folder.path().canonicalize().expect("real");
        let user = settings.join("functionList");
        std::fs::create_dir(&user).expect("functionList");
        let shipped = fl::SHIPPED
            .iter()
            .find(|(file, _)| *file == "overrideMap.xml")
            .map(|(_, xml)| xml.to_string());
        let root = safe_save::settings::Root::open(&settings).expect("door");
        let read = || super::load(Some(&root), "overrideMap.xml", |xml| Some(xml.to_owned()));

        let outside = settings.join("elsewhere.xml");
        std::fs::write(&outside, "<NotepadPlus/>").expect("write");
        std::os::unix::fs::symlink(&outside, user.join("overrideMap.xml")).expect("link");
        assert_eq!(read(), shipped, "a link is refused");

        std::fs::remove_file(user.join("overrideMap.xml")).expect("remove");
        let mut big = "<NotepadPlus/>".to_string();
        big.push_str(&" ".repeat(npp_core::api::MAX_FILE_BYTES));
        std::fs::write(user.join("overrideMap.xml"), &big).expect("write");
        assert!(read() == shipped, "an oversized file is refused");

        std::fs::remove_file(user.join("overrideMap.xml")).expect("remove");
        std::fs::write(user.join("overrideMap.xml"), "<NotepadPlus/>").expect("write");
        assert_eq!(
            read().as_deref(),
            Some("<NotepadPlus/>"),
            "a plain file is read"
        );
    }

    /// Selecting Language > C++ on a `.txt` buffer overrides the file extension for Function List.
    #[gpui::test]
    async fn language_menu_override_on_txt_file_loads_cpp_function_list(
        cx: &mut gpui::TestAppContext,
    ) {
        let app_state = crate::tests::real_app_state(cx);
        let folder = tempfile::tempdir().expect("temp");
        let path = folder.path().join("notes.txt");
        std::fs::write(&path, "int greet() {\n    return 1;\n}\n").expect("write");
        cx.update(|cx| crate::open_in_new_window(vec![path.clone()], app_state, cx))
            .await
            .expect("window");
        let window = cx
            .update(|cx| cx.windows()[0].downcast::<workspace::MultiWorkspace>())
            .expect("window");
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("workspace");
        for _ in 0..200 {
            cx.run_until_parked();
            if workspace
                .read_with(cx, |w, cx| w.active_item_as::<Editor>(cx))
                .is_some()
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        let cpp = command("IDM_LANG_CPP");
        cx.update(|window, cx| {
            window.dispatch_action(Box::new(crate::menus::NppCommand { id: cpp }), cx)
        });
        cx.run_until_parked();
        let fl_cmd = command("IDM_VIEW_FUNC_LIST");
        cx.update(|window, cx| {
            window.dispatch_action(Box::new(crate::menus::NppCommand { id: fl_cmd }), cx)
        });
        let panel = workspace
            .read_with(cx, |w, cx| w.panel::<FunctionListPanel>(cx))
            .expect("panel");
        for _ in 0..200 {
            cx.run_until_parked();
            if panel.read_with(cx, |p, _| !p.parsed.tree.is_empty()) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let labels: Vec<String> = panel.read_with(cx, |p, cx| {
            p.shown(cx).iter().map(|i| i.label.clone()).collect()
        });
        assert!(
            labels.iter().any(|l| l.contains("greet")),
            "expected C++ Function List to find greet() after Language > C++ override: {labels:?}"
        );
    }

    /// UDL Function List rules are resolved through `overrideMap.xml` using the UDL name.
    #[test]
    fn udl_rule_file_is_resolved_for_user_defined_language() {
        let folder = tempfile::tempdir().expect("temp");
        let settings = folder.path().canonicalize().expect("real");
        let dir = settings.join("functionList");
        std::fs::create_dir(&dir).expect("functionList");
        std::fs::write(
            dir.join("overrideMap.xml"),
            r#"<NotepadPlus><functionList><associationMap>
                <association id="mylang.xml" userDefinedLangName="MyLang"/>
            </associationMap></functionList></NotepadPlus>"#,
        )
        .expect("overrideMap.xml");
        std::fs::write(
            dir.join("mylang.xml"),
            r#"<NotepadPlus><functionList><parser id="mylang" displayName="MyLang">
                <function mainExpr="fn\s+[a-z_]+">
                    <functionName><nameExpr expr="[a-z_]+$"/></functionName>
                </function>
            </parser></functionList></NotepadPlus>"#,
        )
        .expect("mylang.xml");
        let root = safe_save::settings::Root::open(&settings).expect("door");
        let go = AtomicBool::new(false);
        let parsed = parse_document(
            Some(&root),
            Some(fl::L_USER),
            Some("MyLang"),
            "sample.ml",
            "fn hello\nfn world\n",
            &go,
        )
        .expect("parsed");
        let labels: Vec<&str> = parsed.tree.iter().map(|i| i.label.as_str()).collect();
        assert_eq!(labels, ["hello", "world"]);
    }

    #[gpui::test]
    async fn name_sort_preserves_original_parse_order_for_equal_names(
        cx: &mut gpui::TestAppContext,
    ) {
        let (_folder, _path, window, _buffer) =
            crate::tests::one_document("test.py", b"pass\n", cx).await;
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("workspace");
        let panel = workspace
            .read_with(cx, |w, cx| w.panel::<FunctionListPanel>(cx))
            .expect("panel");
        panel.update(cx, |p, cx| {
            let item_first = Item {
                label: "dup".to_owned(),
                pos: Some(200),
                children: Vec::new(),
                leaf: true,
            };
            let item_second = Item {
                label: "dup".to_owned(),
                pos: Some(10),
                children: Vec::new(),
                leaf: true,
            };
            let tree = vec![item_first, item_second];
            let mut by_pos = tree.clone();
            fl::sort_by_position(&mut by_pos);
            p.parsed = Parsed {
                root: Some("test.py".to_owned()),
                tree: Arc::new(tree),
                by_pos: Arc::new(by_pos),
                line_starts: vec![0, 50, 150, 250],
                stopped: false,
            };
            p.sorted = false;
            p.shown_cache = None;
            cx.notify();
        });

        // Unsorted displays by position: pos 10 before pos 200.
        let unsorted_positions: Vec<Option<usize>> =
            panel.read_with(cx, |p, cx| p.shown(cx).iter().map(|i| i.pos).collect());
        assert_eq!(unsorted_positions, vec![Some(10), Some(200)]);

        // Sorted by name preserves original parse order for equal-name items: pos 200 before pos 10.
        panel.update(cx, |p, cx| {
            p.sorted = true;
            p.shown_cache = None;
            cx.notify();
        });
        let sorted_positions: Vec<Option<usize>> =
            panel.read_with(cx, |p, cx| p.shown(cx).iter().map(|i| i.pos).collect());
        assert_eq!(
            sorted_positions,
            vec![Some(200), Some(10)],
            "equal-name items must preserve original parse order when sorted by name"
        );
    }
}
