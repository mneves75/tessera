//! The Function List panel (07-panels, FL-PANEL-1): the active document's functions as
//! Notepad++'s rules find them (`npp_core::function_list`), click to jump, sort, reload and the
//! search filter. Sources: `functionListPanel.cpp` (`panel:`) at v8.9.9.

use std::{collections::HashMap, path::Path};

use editor::{
    Editor, EditorEvent, MultiBufferOffset, SelectionEffects, ToOffset as _, scroll::Autoscroll,
};
use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, Subscription, Task, WeakEntity,
    Window, prelude::*, px,
};
use npp_core::function_list::{self as fl, Item};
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
    /// The tree in Notepad++'s unsorted order, by position.
    tree: Vec<Item>,
    /// Byte offset of each line's start, for `markEntry`.
    line_starts: Vec<usize>,
}

pub struct FunctionListPanel {
    workspace: WeakEntity<Workspace>,
    focus: FocusHandle,
    search: Entity<Editor>,
    editor: Option<WeakEntity<Editor>>,
    /// The full path (or title) of the document the tree is for.
    key: String,
    parsed: Parsed,
    sorted: bool,
    /// Search text and sort per document, kept across switches (`addInStateArray`,
    /// panel:89-121, restored at :318-334).
    states: HashMap<String, (String, bool)>,
    marked: Option<Vec<usize>>,
    active: bool,
    position: DockPosition,
    parsing: Task<()>,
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
            search,
            editor: None,
            key: String::new(),
            parsed: Parsed::default(),
            sorted: false,
            states: HashMap::new(),
            marked: None,
            active: false,
            position: DockPosition::Right,
            parsing: Task::ready(()),
            _editor_events: None,
            _subscriptions: subscriptions,
        }
    }

    fn search_text(&self, cx: &App) -> String {
        self.search.read(cx).text(cx)
    }

    /// `reload` (panel:247-346): parse the active document again, keeping the previous
    /// document's search text and sort, and restoring this one's.
    pub(crate) fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
            cx.notify();
            return;
        };
        self.watch(&editor, window, cx);
        let (key, name, ext, zed_language, text) = {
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
            let key = path.map_or(title, |p| p.to_string_lossy().into_owned());
            (key, name, ext, zed_language, multi.snapshot(cx).text())
        };
        let lang = fl::lang_from_extension(&ext)
            .or_else(|| zed_language.as_deref().and_then(lang_from_zed));
        let user_dir = super::settings_root().map(|root| root.join("functionList"));
        let (search, sorted) = self.states.get(&key).cloned().unwrap_or_default();
        self.key = key;
        self.sorted = sorted;
        self.marked = None;
        self.search
            .update(cx, |editor, cx| editor.set_text(search, window, cx));
        self.parsing = cx.spawn_in(window, async move |panel, cx| {
            let parsed = cx
                .background_spawn(
                    async move { parse_document(user_dir.as_deref(), lang, &name, &text) },
                )
                .await;
            panel
                .update(cx, |panel, cx| {
                    panel.parsed = parsed;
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

    fn mark(&mut self, offset: usize, cx: &mut Context<Self>) {
        let caret = self.line_of(offset);
        self.marked = fl::mark(&self.shown(cx), caret, |pos| self.line_of(pos));
        cx.notify();
    }

    /// The items on screen: the tree, or the search's flat result (panel:582-628), each in the
    /// chosen order.
    fn shown(&self, cx: &App) -> Vec<Item> {
        let search = self.search_text(cx);
        let mut items = if search.is_empty() {
            self.parsed.tree.clone()
        } else {
            fl::filter(&self.parsed.tree, &search)
        };
        if self.sorted {
            fl::sort_by_name(&mut items);
        } else {
            fl::sort_by_position(&mut items);
        }
        items
    }

    /// `openSelection` (panel:480-505): a leaf with a position moves the caret there and
    /// centers it; the root and class nodes do nothing.
    pub(crate) fn open(&mut self, item: &Item, window: &mut Window, cx: &mut Context<Self>) {
        let (true, Some(pos)) = (item.leaf, item.pos) else {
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

    fn rows(&self, items: &[Item], depth: usize, path: &mut Vec<usize>, out: &mut Vec<Row>) {
        for (ix, item) in items.iter().enumerate() {
            path.push(ix);
            out.push(Row {
                item: item.clone(),
                depth,
                marked: self.marked.as_deref() == Some(path.as_slice()),
            });
            self.rows(&item.children, depth + 1, path, out);
            path.pop();
        }
    }
}

struct Row {
    item: Item,
    depth: usize,
    marked: bool,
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
    fl::LANG_NAMES.iter().position(|lang| *lang == npp)
}

/// A rule file from the user's `functionList/` folder, else the one Notepad++ ships
/// (`FunctionParsersManager::init` and `getParser`, functionParser.cpp:35-48, :334-338). A user
/// file that does not load falls back too.
fn load<T>(user_dir: Option<&Path>, name: &str, parse: impl Fn(&str) -> Option<T>) -> Option<T> {
    let user = user_dir
        .map(|dir| dir.join(name))
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|xml| parse(&xml));
    user.or_else(|| {
        fl::SHIPPED
            .iter()
            .find(|(file, _)| *file == name)
            .and_then(|(_, xml)| parse(xml))
    })
}

fn parse_document(user_dir: Option<&Path>, lang: Option<usize>, name: &str, text: &str) -> Parsed {
    let line_starts = std::iter::once(0)
        .chain(text.match_indices('\n').map(|(at, _)| at + 1))
        .collect();
    let rules = lang.and_then(|lang| {
        let map = load(user_dir, "overrideMap.xml", fl::parse_override_map).unwrap_or_default();
        load(user_dir, &map.rule_file(lang, None)?, fl::parse_rules)
    });
    let Some(rules) = rules else {
        return Parsed {
            line_starts,
            ..Parsed::default()
        };
    };
    Parsed {
        root: Some(name.to_owned()),
        tree: fl::build_tree(&fl::parse(&rules, text)),
        line_starts,
    }
}

impl EventEmitter<PanelEvent> for FunctionListPanel {}

impl Focusable for FunctionListPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for FunctionListPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut rows = Vec::new();
        self.rows(&self.shown(cx), 1, &mut Vec::new(), &mut rows);
        let selected = cx.theme().colors().element_selected;
        v_flex()
            .key_context("FunctionList")
            .track_focus(&self.focus)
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
                    .when_some(self.parsed.root.clone(), |this, root| {
                        this.child(Label::new(root).size(LabelSize::Small).color(Color::Muted))
                    })
                    .children(rows.into_iter().enumerate().map(|(ix, row)| {
                        let item = row.item.clone();
                        h_flex()
                            .id(("fl-row", ix))
                            .pl(px(12. * row.depth as f32))
                            .when(row.marked, |this| this.bg(selected))
                            .child(Label::new(row.item.label.clone()).size(LabelSize::Small))
                            .on_click(cx.listener(move |panel, _, window, cx| {
                                panel.open(&item, window, cx)
                            }))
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

#[cfg(test)]
mod tests {
    use super::*;
    use npp_core::menu::{CommandId, MAIN_MENU, MenuEntry};

    fn command(name: &str) -> CommandId {
        fn find(entries: &'static [MenuEntry], name: &str) -> Option<CommandId> {
            entries.iter().find_map(|entry| match entry {
                MenuEntry::Popup(_, items) => find(items, name),
                MenuEntry::Item(_, id) if id.name == name => Some(*id),
                _ => None,
            })
        }
        find(MAIN_MENU, name).expect("a menu command")
    }

    const SOURCE: &str = "class Point:\n    def move(self, dx):\n        pass\n\ndef zeta():\n    pass\n\ndef alpha():\n    pass\n";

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
        panel.update_in(cx, |panel, window, cx| panel.open(&zeta, window, cx));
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
            p.shown(cx).into_iter().map(|i| i.label).collect::<Vec<_>>()
        });
        assert_eq!(names, ["alpha()", "Point", "zeta()"]);
        let search = panel.read_with(cx, |p, _| p.search.clone());
        search.update_in(cx, |editor, window, cx| editor.set_text("MOV", window, cx));
        let names = panel.read_with(cx, |p, cx| {
            p.shown(cx).into_iter().map(|i| i.label).collect::<Vec<_>>()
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
        let parsed = parse_document(None, fl::lang_from_extension("txt"), "a.txt", "def a():\n");
        assert!(parsed.root.is_none());
        assert!(parsed.tree.is_empty());
        let parsed = parse_document(None, None, "a", "x\n");
        assert!(parsed.root.is_none());
    }
}
