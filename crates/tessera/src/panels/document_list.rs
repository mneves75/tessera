//! The Document List panel (07-panels, DL-PANEL-1): every open document with its name,
//! extension and folder, click to switch, middle-click or the context menu's Close to close, and
//! the header sort (`npp_core::doc_list`). Sources: `VerticalFileSwitcher.cpp` (`vfs:`) at v8.9.9.

use editor::Editor;
use gpui::{
    App, Context, DismissEvent, Entity, EntityId, EventEmitter, FocusHandle, Focusable,
    MouseButton, Pixels, Point, Stateful, Subscription, WeakEntity, Window, anchored, deferred,
    prelude::*, px,
};
use npp_core::doc_list::{self as dl, Column, Direction, Row, Sort};
use ui::{ContextMenu, IconName, Label, LabelSize, h_flex, prelude::*, v_flex};
use workspace::{
    Pane, SaveIntent, Workspace,
    dock::{DockPosition, Panel, PanelEvent},
};

gpui::actions!(tessera, [ToggleDocumentList]);

pub fn register(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    let weak = cx.entity().downgrade();
    let panel = cx.new(|cx| DocumentListPanel::new(weak, window, cx));
    workspace.add_panel(panel, window, cx);
    workspace.register_action(|workspace, _: &ToggleDocumentList, window, cx| {
        super::toggle::<DocumentListPanel>(workspace, window, cx);
    });
}

/// One open document.
/// config.xml's `MISC` Document List options (`VerticalFileSwitcherListView.cpp:99-129`): the
/// Ext. and Path columns with their widths, or none when `fileSwitcherWithout…Column` is `yes`,
/// and whether the rows group by view (`fileSwitcherNoGroups` `no`).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Columns {
    ext: Option<f32>,
    path: Option<f32>,
    groups: bool,
}

impl Columns {
    fn read(cx: &App) -> Self {
        let value = |name: &str| {
            cx.try_global::<crate::preferences::Preferences>()
                .and_then(|preferences| preferences.config.value("MISC", Some(name)))
                .map(str::to_owned)
        };
        // `getBoolAttribute` defaults: the Ext. column shown, the Path column hidden, groups on
        // (`Parameters.cpp`; config.rs's MISC rows).
        let flag = |name: &str, default: bool| match value(name).as_deref() {
            Some("yes") => true,
            Some("no") => false,
            _ => default,
        };
        // Widths are logical pixels, as `DPIManagerV2::scale` makes Notepad++'s.
        let width = |name: &str| {
            value(name)
                .and_then(|raw| raw.trim().parse::<i32>().ok())
                .map_or(50.0, |width| width.max(0) as f32)
        };
        Self {
            ext: (!flag("fileSwitcherWithoutExtColumn", false))
                .then(|| width("fileSwitcherExtWidth")),
            path: (!flag("fileSwitcherWithoutPathColumn", true))
                .then(|| width("fileSwitcherPathWidth")),
            groups: !flag("fileSwitcherNoGroups", false),
        }
    }
}

#[derive(Clone)]
struct Entry {
    /// 0 for the main view (the workspace's first pane), 1 for any other: the list view's
    /// group (`VerticalFileSwitcherListView.cpp:157`).
    view: usize,
    pane: WeakEntity<Pane>,
    item: EntityId,
    row: Row,
    current: bool,
    /// The row's fill: the tab's colour as an inactive tab shows it.
    colour: Option<gpui::Hsla>,
}

struct Menu {
    menu: Entity<ContextMenu>,
    position: Point<Pixels>,
    _dismissed: Subscription,
}

pub struct DocumentListPanel {
    workspace: WeakEntity<Workspace>,
    focus: FocusHandle,
    sort: Sort,
    menu: Option<Menu>,
    position: DockPosition,
    _subscriptions: Vec<Subscription>,
}

impl DocumentListPanel {
    fn new(workspace: WeakEntity<Workspace>, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut subscriptions = Vec::new();
        if let Some(workspace) = workspace.upgrade() {
            // Opening, closing, renaming and switching documents redraw the list (the
            // `_pDocumentListPanel` calls in Notepad_plus.cpp and NppNotification.cpp).
            subscriptions.push(cx.subscribe(&workspace, |_, _, _: &workspace::Event, cx| {
                cx.notify();
            }));
        }
        Self {
            workspace,
            focus: cx.focus_handle(),
            sort: Sort::default(),
            menu: None,
            position: DockPosition::Left,
            _subscriptions: subscriptions,
        }
    }

    /// `getTaskListInfo` (Notepad_plus.cpp:6018-6042): the active view's tabs in order, then the
    /// other views'. Each row is built from the document's full path, or its tab title when it
    /// has none, and carries its tab's colour (`TaskLstFnStatus::_docColor`).
    fn entries(&self, cx: &App) -> Vec<Entry> {
        let Some(workspace) = self.workspace.upgrade() else {
            return Vec::new();
        };
        let workspace = workspace.read(cx);
        let active_pane = workspace.active_pane().clone();
        let main = workspace.panes().first().cloned();
        let panes = std::iter::once(active_pane.clone()).chain(
            workspace
                .panes()
                .iter()
                .filter(|pane| **pane != active_pane)
                .cloned(),
        );
        let mut entries = Vec::new();
        for pane in panes {
            let pane_ref = pane.read(cx);
            let active = pane_ref.active_item().map(|item| item.item_id());
            for item in pane_ref.items() {
                let path = item.act_as::<Editor>(cx).and_then(|editor| {
                    let buffer = editor.read(cx).buffer().read(cx).as_singleton()?;
                    let buffer = buffer.read(cx);
                    Some(buffer.file()?.as_local()?.abs_path(cx))
                });
                let full = path.map_or_else(
                    || item.tab_content_text(0, cx).to_string(),
                    |path| path.to_string_lossy().into_owned(),
                );
                entries.push(Entry {
                    view: usize::from(Some(&pane) != main.as_ref()),
                    pane: pane.downgrade(),
                    item: item.item_id(),
                    row: dl::row(&full),
                    current: pane == active_pane && active == Some(item.item_id()),
                    colour: crate::commands::tab_colours::individual(item.item_id(), false, cx),
                });
            }
        }
        entries
    }

    /// The entries in the header's order; with groups, the main view's first, each group
    /// sorted on its own, as a grouped list view sorts.
    fn shown(&self, cx: &App) -> Vec<Entry> {
        let entries = self.entries(cx);
        let groups = if Columns::read(cx).groups {
            vec![0, 1]
        } else {
            vec![usize::MAX]
        };
        groups
            .into_iter()
            .flat_map(|group| {
                let members: Vec<Entry> = entries
                    .iter()
                    .filter(|entry| group == usize::MAX || entry.view == group)
                    .cloned()
                    .collect();
                let rows: Vec<Row> = members.iter().map(|entry| entry.row.clone()).collect();
                dl::order(&rows, self.sort)
                    .into_iter()
                    .map(|ix| members[ix].clone())
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    /// `activateDoc` (vfs:603-619): a click shows that document in its view.
    fn activate(&self, entry: &Entry, window: &mut Window, cx: &mut App) {
        let Some(pane) = entry.pane.upgrade() else {
            return;
        };
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let Some(item) = pane
            .read(cx)
            .items()
            .find(|item| item.item_id() == entry.item)
            .map(|item| item.boxed_clone())
        else {
            return;
        };
        workspace.update(cx, |workspace, cx| {
            workspace.activate_item(item.as_ref(), true, true, window, cx);
        });
    }

    /// `closeDoc` (vfs:621-631): closes that document as its tab's Close does, asking about
    /// unsaved changes.
    fn close(entry: &Entry, window: &mut Window, cx: &mut App) {
        let Some(pane) = entry.pane.upgrade() else {
            return;
        };
        pane.update(cx, |pane, cx| {
            pane.close_item_by_id(entry.item, SaveIntent::Close, window, cx)
                .detach_and_log_err(cx);
        });
    }

    /// A right click switches to the document, then shows the tab context menu (vfs:383-420,
    /// NppNotification.cpp:1026-1112); Tessera's menu has its first entry, Close.
    fn deploy_menu(
        &mut self,
        entry: Entry,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.activate(&entry, window, cx);
        let menu = ContextMenu::build(window, cx, move |menu, _, _| {
            menu.entry("Close", None, move |window, cx| {
                Self::close(&entry, window, cx)
            })
        });
        window.focus(&menu.focus_handle(cx), cx);
        let dismissed = cx.subscribe(&menu, |panel, _, _: &DismissEvent, cx| {
            panel.menu = None;
            cx.notify();
        });
        self.menu = Some(Menu {
            menu,
            position,
            _dismissed: dismissed,
        });
        cx.notify();
    }

    fn header(&self, label: &'static str, column: Column, cx: &mut Context<Self>) -> Stateful<Div> {
        let arrow = match (self.sort.column == column, self.sort.direction) {
            (true, Direction::Up) => " ▲",
            (true, Direction::Down) => " ▼",
            _ => "",
        };
        div()
            .id(label)
            .child(
                Label::new(format!("{label}{arrow}"))
                    .size(LabelSize::Small)
                    .color(Color::Muted),
            )
            // vfs:434-448: a header click sorts by that column.
            .on_click(cx.listener(move |panel, _, _, cx| {
                panel.sort = panel.sort.click(column);
                cx.notify();
            }))
    }
}

/// A column cell: name takes the room left, extension and folder their configured widths.
fn cell(text: String, column: Column, columns: Columns) -> Div {
    let cell = div().overflow_hidden().whitespace_nowrap();
    let cell = match column {
        Column::Name => cell.flex_1(),
        Column::Ext => cell.w(px(columns.ext.unwrap_or_default())),
        Column::Path => cell.w(px(columns.path.unwrap_or_default())),
    };
    cell.child(Label::new(text).size(LabelSize::Small).truncate())
}

impl EventEmitter<PanelEvent> for DocumentListPanel {}

impl Focusable for DocumentListPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for DocumentListPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let selected = cx.theme().colors().element_selected;
        let focus = cx.theme().colors().border_focused;
        let entries = self.shown(cx);
        let columns = Columns::read(cx);
        let border = cx.theme().colors().border;
        v_flex()
            .key_context("DocumentList")
            .track_focus(&self.focus)
            .size_full()
            .p_2()
            .gap_1()
            .child(
                h_flex()
                    .gap_2()
                    .child(self.header("Name", Column::Name, cx).flex_1())
                    .when_some(columns.ext, |this, width| {
                        this.child(self.header("Ext.", Column::Ext, cx).w(px(width)))
                    })
                    .when_some(columns.path, |this, width| {
                        this.child(self.header("Path", Column::Path, cx).w(px(width)))
                    }),
            )
            .child(
                v_flex()
                    .id("dl-rows")
                    .flex_1()
                    .overflow_y_scroll()
                    .children(entries.iter().cloned().enumerate().map(|(ix, entry)| {
                        let (click, middle, right) = (entry.clone(), entry.clone(), entry.clone());
                        // The sub view's group starts under a rule (the list view's group header).
                        let starts_group =
                            columns.groups && ix > 0 && entries[ix - 1].view != entry.view;
                        h_flex()
                            .id(("dl-row", ix))
                            .gap_2()
                            .when(starts_group, |this| this.border_t_1().border_color(border))
                            // vfs:169-205: a tab colour fills the row, the current one too,
                            // which keeps its focus frame.
                            .when(entry.current, |this| this.bg(selected))
                            .when_some(entry.colour, |this, colour| {
                                this.bg(colour)
                                    .when(entry.current, |this| this.border_1().border_color(focus))
                            })
                            .child(cell(entry.row.name, Column::Name, columns))
                            .when(columns.ext.is_some(), |this| {
                                this.child(cell(entry.row.ext.clone(), Column::Ext, columns))
                            })
                            .when(columns.path.is_some(), |this| {
                                this.child(cell(entry.row.path.clone(), Column::Path, columns))
                            })
                            .on_click(cx.listener(move |panel, _, window, cx| {
                                panel.activate(&click, window, cx);
                            }))
                            // vfs:305-333: a middle click closes the document.
                            .on_mouse_up(
                                MouseButton::Middle,
                                cx.listener(move |_, _, window, cx| {
                                    Self::close(&middle, window, cx);
                                }),
                            )
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(
                                    move |panel, event: &gpui::MouseDownEvent, window, cx| {
                                        panel.deploy_menu(
                                            right.clone(),
                                            event.position,
                                            window,
                                            cx,
                                        );
                                    },
                                ),
                            )
                    })),
            )
            .children(self.menu.as_ref().map(|menu| {
                deferred(anchored().position(menu.position).child(menu.menu.clone()))
                    .with_priority(3)
            }))
    }
}

impl Panel for DocumentListPanel {
    fn persistent_name() -> &'static str {
        "DocumentList"
    }

    fn panel_key() -> &'static str {
        "DocumentList"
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
        Some(IconName::FileDoc)
    }

    fn icon_tooltip(&self, _window: &Window, _cx: &App) -> Option<&'static str> {
        Some("Document List")
    }

    fn toggle_action(&self) -> Box<dyn gpui::Action> {
        Box::new(ToggleDocumentList)
    }

    fn activation_priority(&self) -> u32 {
        10
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::super::command;
    use super::*;

    fn names(panel: &Entity<DocumentListPanel>, cx: &mut gpui::VisualTestContext) -> Vec<String> {
        panel.read_with(cx, |panel, cx| {
            panel
                .shown(cx)
                .into_iter()
                .map(|e| {
                    let mark = if e.current { "*" } else { "" };
                    format!("{mark}{}|{}|{}", e.row.name, e.row.ext, e.row.path)
                })
                .collect()
        })
    }

    /// A window holding zeta.rs and alpha.txt from a temporary folder, as `main` opens files.
    async fn window_with_two_files(
        cx: &mut gpui::TestAppContext,
    ) -> (
        tempfile::TempDir,
        PathBuf,
        gpui::WindowHandle<workspace::MultiWorkspace>,
        Entity<Workspace>,
    ) {
        let app_state = crate::tests::real_app_state(cx);
        let folder = tempfile::tempdir().expect("temporary folder");
        let folder_path = folder.path().canonicalize().expect("canonical");
        let first = folder_path.join("zeta.rs");
        let second = folder_path.join("alpha.txt");
        std::fs::write(&first, "fn main() {}\n").expect("write");
        std::fs::write(&second, "notes\n").expect("write");
        cx.update(|cx| {
            crate::open_in_new_window(vec![first.clone(), second.clone()], app_state, cx)
        })
        .await
        .expect("window");
        let window = cx
            .update(|cx| cx.windows()[0].downcast::<workspace::MultiWorkspace>())
            .expect("a workspace window");
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("window");
        for _ in 0..200 {
            cx.run_until_parked();
            let open = workspace.read_with(cx, |w, cx| w.active_pane().read(cx).items_len());
            if open == 2 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        (folder, folder_path, window, workspace)
    }

    /// DL-PANEL-2: config.xml's `MISC` Document List options (`VerticalFileSwitcherListView.cpp:99-129`):
    /// the defaults show Ext. at 50 and hide Path; `…Without…Column` and the widths change them;
    /// with groups the main view's documents come first, each group sorted on its own.
    #[gpui::test]
    async fn the_misc_options_set_the_columns_and_groups(cx: &mut gpui::TestAppContext) {
        let (_folder, _path, window, workspace) = window_with_two_files(cx).await;
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        let columns = |cx: &mut gpui::VisualTestContext| cx.update(|_, cx| Columns::read(cx));
        assert_eq!(
            columns(cx),
            Columns {
                ext: Some(50.0),
                path: None,
                groups: true
            }
        );
        let set = |attr: &str, raw: &str, cx: &mut gpui::VisualTestContext| {
            cx.update(|_, cx| {
                cx.global_mut::<crate::preferences::Preferences>()
                    .change("MISC", Some(attr), raw)
            });
        };
        set("fileSwitcherWithoutExtColumn", "yes", cx);
        set("fileSwitcherWithoutPathColumn", "no", cx);
        set("fileSwitcherPathWidth", "120", cx);
        assert_eq!(
            columns(cx),
            Columns {
                ext: None,
                path: Some(120.0),
                groups: true
            }
        );
        // The active tab moves to a second view, which becomes active.
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.split_and_move(
                workspace.active_pane().clone(),
                workspace::SplitDirection::Right,
                window,
                cx,
            )
        });
        cx.run_until_parked();
        let panel = workspace
            .read_with(cx, |w, cx| w.panel::<DocumentListPanel>(cx))
            .expect("the panel is registered");
        let split_is_active = workspace.read_with(cx, |w, _| w.active_pane() != &w.panes()[0]);
        assert!(split_is_active, "the moved tab's view is active");
        let views = panel.read_with(cx, |panel, cx| {
            panel
                .shown(cx)
                .iter()
                .map(|entry| entry.view)
                .collect::<Vec<_>>()
        });
        assert_eq!(views, vec![0, 1], "grouped by view");
        // Without groups the active view's documents lead, and the order is the sort's alone.
        set("fileSwitcherNoGroups", "yes", cx);
        let views = panel.read_with(cx, |panel, cx| {
            panel
                .shown(cx)
                .iter()
                .map(|entry| entry.view)
                .collect::<Vec<_>>()
        });
        assert_eq!(views, vec![1, 0], "the active view first");
    }

    /// DL-PANEL-1: View > Document List shows every open document with its name, extension and
    /// folder, the current one marked; a click switches to a document; a header click sorts;
    /// the context menu's Close closes the document; the command hides the shown panel.
    #[gpui::test]
    async fn the_document_list_lists_switches_sorts_closes_and_hides(
        cx: &mut gpui::TestAppContext,
    ) {
        let (_folder, folder_path, window, workspace) = window_with_two_files(cx).await;
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);

        let id = command("IDM_VIEW_DOCLIST");
        assert_eq!(crate::menus::coverage(id), crate::menus::Coverage::Tessera);
        cx.update(|window, cx| {
            window.dispatch_action(Box::new(crate::menus::NppCommand { id }), cx)
        });
        cx.run_until_parked();
        assert!(workspace.read_with(cx, super::super::is_shown::<DocumentListPanel>));
        let panel = workspace
            .read_with(cx, |w, cx| w.panel::<DocumentListPanel>(cx))
            .expect("the panel is registered");
        let dir = format!("{}/", folder_path.display());
        // The rows follow the tabs' order.
        let (tabs, active) = workspace.read_with(cx, |w, cx| {
            let pane = w.active_pane().read(cx);
            let tabs: Vec<String> = pane
                .items()
                .map(|item| item.tab_content_text(0, cx).to_string())
                .collect();
            (tabs, pane.active_item_index())
        });
        let mut expected: Vec<String> = tabs
            .iter()
            .map(|tab| {
                if tab.ends_with("zeta.rs") {
                    format!("zeta|.rs|{dir}")
                } else {
                    format!("alpha|.txt|{dir}")
                }
            })
            .collect();
        expected[active] = format!("*{}", expected[active]);
        assert_eq!(names(&panel, cx), expected);

        // A click on the other document switches to it.
        let other = 1 - active;
        let entry = panel.read_with(cx, |p, cx| p.shown(cx)[other].clone());
        panel.update_in(cx, |p, window, cx| p.activate(&entry, window, cx));
        cx.run_until_parked();
        assert_eq!(
            workspace.read_with(cx, |w, cx| w.active_pane().read(cx).active_item_index()),
            other
        );
        assert!(names(&panel, cx)[other].starts_with('*'));

        // Name, Up: alpha first.
        panel.update(cx, |p, cx| {
            p.sort = p.sort.click(Column::Name);
            cx.notify();
        });
        assert!(names(&panel, cx)[0].contains("alpha|.txt"));

        // The context menu's Close closes zeta.rs.
        let zeta = panel.read_with(cx, |p, cx| {
            p.shown(cx)
                .into_iter()
                .find(|e| e.row.name == "zeta")
                .expect("listed")
        });
        panel.update_in(cx, |p, window, cx| {
            p.deploy_menu(zeta, Point::default(), window, cx)
        });
        cx.run_until_parked();
        assert!(
            names(&panel, cx)
                .iter()
                .any(|n| n == &format!("*zeta|.rs|{dir}"))
        );
        let menu = panel
            .read_with(cx, |p, _| p.menu.as_ref().map(|m| m.menu.clone()))
            .expect("the context menu is shown");
        menu.update_in(cx, |menu, window, cx| {
            menu.select_first(&menu::SelectFirst, window, cx);
            menu.confirm(&menu::Confirm, window, cx);
        });
        cx.run_until_parked();
        assert_eq!(names(&panel, cx), [format!("*alpha|.txt|{dir}")]);
        assert!(panel.read_with(cx, |p, _| p.menu.is_none()));

        // The same command hides it.
        cx.update(|window, cx| {
            window.dispatch_action(Box::new(crate::menus::NppCommand { id }), cx)
        });
        cx.run_until_parked();
        assert!(!workspace.read_with(cx, super::super::is_shown::<DocumentListPanel>));
    }

    /// DL-COLOUR-1 (`VerticalFileSwitcher.cpp:169-205`, `NppCommands.cpp:1307-1325`): a row is
    /// filled with its tab's colour as an inactive tab shows it, the current row too; a row whose
    /// tab has none keeps the panel's look, and Remove Color takes the fill off.
    #[gpui::test]
    async fn a_coloured_tab_fills_its_row(cx: &mut gpui::TestAppContext) {
        let (_folder, _path, window, workspace) = window_with_two_files(cx).await;
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        let weak = workspace.downgrade();
        let panel = cx.update(|window, cx| cx.new(|cx| DocumentListPanel::new(weak, window, cx)));
        let rows = |cx: &mut gpui::VisualTestContext| {
            panel.read_with(cx, |panel, cx| {
                panel
                    .shown(cx)
                    .into_iter()
                    .map(|entry| (entry.row.name, entry.item, entry.current, entry.colour))
                    .collect::<Vec<_>>()
            })
        };
        let listed = rows(cx);
        assert!(
            listed.iter().all(|(.., colour)| colour.is_none()),
            "{listed:?}"
        );
        let (zeta, alpha) = (
            listed.iter().find(|row| row.0 == "zeta").expect("zeta").1,
            listed.iter().find(|row| row.0 == "alpha").expect("alpha").1,
        );

        for item in [zeta, alpha] {
            cx.update(|_, cx| crate::commands::tab_colours::set_colour(item, Some(2), cx));
            let fill = cx.update(|_, cx| crate::commands::tab_colours::individual(item, false, cx));
            assert!(fill.is_some());
            let listed = rows(cx);
            let row = listed.iter().find(|row| row.1 == item).expect("listed");
            assert_eq!(row.3, fill, "{listed:?}");
            cx.update(|_, cx| crate::commands::tab_colours::set_colour(item, None, cx));
        }
        assert!(
            listed.iter().any(|row| row.2),
            "one row is current: {listed:?}"
        );
        let listed = rows(cx);
        assert!(
            listed.iter().all(|(.., colour)| colour.is_none()),
            "{listed:?}"
        );
    }
}
