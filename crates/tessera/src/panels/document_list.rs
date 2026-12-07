//! The Document List panel (07-panels, DL-PANEL-1): every open document with its status icon,
//! name, extension and folder; click to switch, Command and Shift clicks to select several,
//! middle-click to close, the tab's context menu on one row and Notepad++'s multi-file menu on
//! several, and the header sort (`npp_core::doc_list`). Sources: `VerticalFileSwitcher.cpp`
//! (`vfs:`) and `VerticalFileSwitcherListView.cpp` (`vfslv:`) at v8.9.9.

use editor::Editor;
use gpui::{
    AnyElement, App, ClipboardItem, Context, DismissEvent, Entity, EntityId, EventEmitter,
    FocusHandle, Focusable, MouseButton, Pixels, Point, Stateful, Subscription, WeakEntity, Window,
    anchored, deferred, prelude::*, px,
};
use npp_core::doc_list::{self as dl, Column, Direction, Row, Sort, Status};
use ui::{
    ContextMenu, Icon, IconName, IconPosition, IconSize, Label, LabelSize, Tooltip, h_flex,
    prelude::*, v_flex,
};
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

/// One open document.
#[derive(Clone)]
struct Entry {
    /// 0 for the main view (the workspace's first pane), 1 for any other: the list view's
    /// group (`VerticalFileSwitcherListView.cpp:157`).
    view: usize,
    pane: WeakEntity<Pane>,
    item: EntityId,
    row: Row,
    /// The full path, or the untitled tab's name (`TaskLstFnStatus::_fn`): the tooltip
    /// (`LVN_GETINFOTIP`, vfs:422-431) and Copy Selected Pathnames.
    full: String,
    /// The file name (`Buffer::getFileName`): Copy Selected Names.
    file_name: String,
    status: Status,
    current: bool,
    /// The row's fill: the tab's colour as an inactive tab shows it.
    colour: Option<gpui::Hsla>,
}

/// A line of the list: a group's header or a document's row.
enum Listed {
    Group(usize),
    Row(Entry),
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
    /// The selected rows; empty means the current document's alone, as `activateItem`
    /// (vfslv:319-335) leaves it whenever the current document changes.
    selected: Vec<EntityId>,
    /// `ListView_GetSelectionMark`: the row a plain or Command click last chose.
    mark: Option<EntityId>,
    /// The two groups' collapsed state (`LVGS_COLLAPSIBLE`, vfslv:61-75).
    collapsed: [bool; 2],
    _subscriptions: Vec<Subscription>,
}

impl DocumentListPanel {
    fn new(workspace: WeakEntity<Workspace>, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut subscriptions = Vec::new();
        if let Some(workspace) = workspace.upgrade() {
            // Opening, closing, renaming and switching documents redraw the list (the
            // `_pDocumentListPanel` calls in Notepad_plus.cpp and NppNotification.cpp); a new
            // current document is selected alone (`activateItem`, vfslv:319-335).
            subscriptions.push(cx.subscribe(
                &workspace,
                |panel, _, event: &workspace::Event, cx| {
                    if matches!(event, workspace::Event::ActiveItemChanged) {
                        panel.selected.clear();
                        panel.mark = None;
                    }
                    cx.notify();
                },
            ));
        }
        Self {
            workspace,
            focus: cx.focus_handle(),
            sort: Sort::default(),
            menu: None,
            position: DockPosition::Left,
            selected: Vec::new(),
            mark: None,
            collapsed: [false; 2],
            _subscriptions: subscriptions,
        }
    }

    /// `getTaskListInfo` (Notepad_plus.cpp:6018-6042): the active view's tabs in order, then the
    /// other views'. Each row is built from the document's full path, or its tab title when it
    /// has none, and carries its tab's colour (`TaskLstFnStatus::_docColor`) and its status.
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
                let buffer = item
                    .act_as::<Editor>(cx)
                    .and_then(|editor| editor.read(cx).buffer().read(cx).as_singleton());
                let path = buffer
                    .as_ref()
                    .and_then(|buffer| Some(buffer.read(cx).file()?.as_local()?.abs_path(cx)));
                let title = || item.tab_content_text(0, cx).to_string();
                let full = path
                    .as_ref()
                    .map_or_else(title, |path| path.to_string_lossy().into_owned());
                let file_name = path
                    .as_ref()
                    .and_then(|path| path.file_name())
                    .map_or_else(title, |name| name.to_string_lossy().into_owned());
                let status = dl::status(
                    buffer
                        .as_ref()
                        .is_some_and(|buffer| crate::commands::monitored(buffer.entity_id(), cx)),
                    buffer.as_ref().is_some_and(|buffer| {
                        buffer.read(cx).capability() != language::Capability::ReadWrite
                    }),
                    item.is_dirty(cx),
                );
                entries.push(Entry {
                    view: usize::from(Some(&pane) != main.as_ref()),
                    pane: pane.downgrade(),
                    item: item.item_id(),
                    row: dl::row(&full),
                    full,
                    file_name,
                    status,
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

    /// What the list draws: with groups, each group's header (`LVGS_COLLAPSIBLE`,
    /// vfslv:61-75) and, unless it is folded, its rows; without, the rows alone.
    fn listed(&self, entries: Vec<Entry>, columns: Columns) -> Vec<Listed> {
        let mut listed = Vec::new();
        let mut last = None;
        for entry in entries {
            let group = entry.view.min(1);
            if columns.groups {
                if last != Some(group) {
                    listed.push(Listed::Group(group));
                    last = Some(group);
                }
                if self.collapsed[group] {
                    continue;
                }
            }
            listed.push(Listed::Row(entry));
        }
        listed
    }

    /// The selected rows in the list's order: the current document's when none was chosen.
    fn selection(&self, shown: &[Entry]) -> Vec<Entry> {
        shown
            .iter()
            .filter(|entry| {
                if self.selected.is_empty() {
                    entry.current
                } else {
                    self.selected.contains(&entry.item)
                }
            })
            .cloned()
            .collect()
    }

    /// `NM_CLICK` (vfs:362-381): a plain click selects the row alone and switches to its
    /// document; with Command or Shift (Notepad++'s Ctrl and Shift) it changes the selection
    /// only.
    fn click(
        &mut self,
        entry: &Entry,
        toggle: bool,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus, cx);
        let shown = self.shown(cx);
        let order: Vec<EntityId> = shown.iter().map(|entry| entry.item).collect();
        let selected: Vec<EntityId> = self
            .selection(&shown)
            .iter()
            .map(|entry| entry.item)
            .collect();
        let mark = self.mark.or_else(|| {
            shown
                .iter()
                .find(|entry| entry.current)
                .map(|entry| entry.item)
        });
        let (selected, mark) = dl::click(&order, &selected, mark, entry.item, toggle, extend);
        if !toggle && !extend {
            self.activate(entry, window, cx);
        }
        self.selected = selected;
        self.mark = mark;
        cx.notify();
    }

    /// `activateDoc` (vfs:603-619): shows that document in its view.
    fn activate(&self, entry: &Entry, window: &mut Window, cx: &mut App) {
        let Some(pane) = entry.pane.upgrade() else {
            return;
        };
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        if workspace
            .read(cx)
            .active_item(cx)
            .is_some_and(|item| item.item_id() == entry.item)
        {
            return;
        }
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

    /// `VK_RETURN` (vfs:473-488): Enter switches to the selection mark's document.
    fn enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.shown(cx);
        let entry = match self.mark {
            Some(mark) => shown.iter().find(|entry| entry.item == mark),
            None => shown.iter().find(|entry| entry.current),
        };
        if let Some(entry) = entry.cloned() {
            self.activate(&entry, window, cx);
        }
    }

    /// Up and Down (DL-KEY-2), the list view's own keys: the row before or after the mark among
    /// the rows shown is selected alone and marked; nothing switches until Enter.
    fn step(&mut self, down: bool, cx: &mut Context<Self>) {
        let shown = self.shown(cx);
        let mark = self.mark.or_else(|| {
            shown
                .iter()
                .find(|entry| entry.current)
                .map(|entry| entry.item)
        });
        let order: Vec<EntityId> = self
            .listed(shown, Columns::read(cx))
            .into_iter()
            .filter_map(|listed| match listed {
                Listed::Row(entry) => Some(entry.item),
                Listed::Group(_) => None,
            })
            .collect();
        if let Some(row) = dl::step(&order, mark, down) {
            self.selected = vec![row];
            self.mark = Some(row);
            cx.notify();
        }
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

    /// `IDM_DOCLIST_FILESCLOSE` and `IDM_DOCLIST_FILESCLOSEOTHERS` (`NppCommands.cpp:366-380`):
    /// `fileCloseAllGiven` of the selected rows, or of the others, in the list's order.
    fn close_rows(&mut self, others: bool, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.shown(cx);
        let chosen: Vec<EntityId> = self
            .selection(&shown)
            .iter()
            .map(|entry| entry.item)
            .collect();
        let tabs: Vec<crate::commands::close::Tab> = shown
            .iter()
            .filter(|entry| chosen.contains(&entry.item) != others)
            .filter_map(|entry| {
                let pane = entry.pane.upgrade()?;
                let item = pane
                    .read(cx)
                    .items()
                    .find(|item| item.item_id() == entry.item)?
                    .boxed_clone();
                Some((pane, item))
            })
            .collect();
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let project = workspace.read(cx).project().clone();
        crate::commands::close::close_given(tabs, project, window, cx);
        self.selected.clear();
        self.mark = None;
    }

    /// `IDM_DOCLIST_COPYNAMES` and `IDM_DOCLIST_COPYPATHS` (`NppCommands.cpp:382-392`): the
    /// selected rows' file names or full paths, through `buf2Clipboard`.
    fn copy_rows(&mut self, paths: bool, cx: &mut Context<Self>) {
        let shown = self.shown(cx);
        let rows = self.selection(&shown);
        let text = dl::clipboard_text(rows.iter().map(|entry| {
            if paths {
                entry.full.as_str()
            } else {
                entry.file_name.as_str()
            }
        }));
        if !text.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    /// `NM_RCLICK` (vfs:383-420, NppNotification.cpp:1062-1151): a right click on a row outside
    /// the selection selects it alone; with one row selected it switches to that document and
    /// shows the tab's context menu (VIEW-TABCM-1), with several the multi-file menu.
    fn deploy_menu(
        &mut self,
        entry: Entry,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shown = self.shown(cx);
        if !self
            .selection(&shown)
            .iter()
            .any(|row| row.item == entry.item)
        {
            self.selected = vec![entry.item];
            self.mark = Some(entry.item);
        }
        let menu = if self.selection(&shown).len() > 1 {
            let panel = cx.entity().downgrade();
            ContextMenu::build(window, cx, move |menu, _, _| {
                let item =
                    |menu: ContextMenu,
                     label: &'static str,
                     run: fn(&mut Self, &mut Window, &mut Context<Self>)| {
                        let panel = panel.clone();
                        menu.entry(label, None, move |window, cx| {
                            panel.update(cx, |panel, cx| run(panel, window, cx)).ok();
                        })
                    };
                let menu = item(menu, "Close Selected files", |p, w, cx| {
                    p.close_rows(false, w, cx)
                });
                let menu = item(menu, "Close Other files", |p, w, cx| {
                    p.close_rows(true, w, cx)
                });
                let menu = item(menu, "Copy Selected Names", |p, _, cx| {
                    p.copy_rows(false, cx)
                });
                item(menu, "Copy Selected Pathnames", |p, _, cx| {
                    p.copy_rows(true, cx)
                })
            })
        } else {
            self.activate(&entry, window, cx);
            let Some(pane) = entry.pane.upgrade() else {
                return;
            };
            let Some(ix) = pane
                .read(cx)
                .items()
                .position(|item| item.item_id() == entry.item)
            else {
                return;
            };
            let Some(build) = cx
                .try_global::<workspace::TabMenu>()
                .map(|menu| menu.0.clone())
            else {
                return;
            };
            build(pane, ix, window, cx)
        };
        self.show_menu(menu, position, window, cx);
    }

    /// Empty-area and header context menu (`_hGlobalMenu`, vfs:512-520): toggles the `Ext.` and
    /// `Path` columns and persists the choice through `config.xml`'s `MISC` flags.
    fn deploy_columns_menu(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let columns = Columns::read(cx);
        let show_ext = columns.ext.is_some();
        let show_path = columns.path.is_some();
        let panel = cx.entity().downgrade();
        let menu = ContextMenu::build(window, cx, move |menu, _, _| {
            let ext_panel = panel.clone();
            let path_panel = panel.clone();
            menu.toggleable_entry("Ext.", show_ext, IconPosition::Start, None, move |_, cx| {
                Self::toggle_column("fileSwitcherWithoutExtColumn", show_ext, cx);
                let _ = ext_panel.update(cx, |_, cx| cx.notify());
            })
            .toggleable_entry(
                "Path",
                show_path,
                IconPosition::Start,
                None,
                move |_, cx| {
                    Self::toggle_column("fileSwitcherWithoutPathColumn", show_path, cx);
                    let _ = path_panel.update(cx, |_, cx| cx.notify());
                },
            )
        });
        self.show_menu(menu, position, window, cx);
    }

    fn toggle_column(attr: &'static str, currently_shown: bool, cx: &mut App) {
        if !cx.has_global::<crate::preferences::Preferences>() {
            return;
        }
        let raw = if currently_shown { "yes" } else { "no" };
        cx.global_mut::<crate::preferences::Preferences>()
            .change("MISC", Some(attr), raw);
        crate::preferences::apply(cx);
        crate::preferences::save(cx);
    }

    fn show_menu(
        &mut self,
        menu: Entity<ContextMenu>,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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

/// The row's icon (vfslv:247): Notepad++'s saved, unsaved, read-only and monitored images.
fn status_icon(status: Status) -> Icon {
    let (name, color) = match status {
        Status::Saved => (IconName::File, Color::Muted),
        Status::Unsaved => (IconName::Circle, Color::Modified),
        Status::ReadOnly => (IconName::FileLock, Color::Muted),
        Status::Monitored => (IconName::Eye, Color::Accent),
    };
    Icon::new(name).size(IconSize::XSmall).color(color)
}

impl EventEmitter<PanelEvent> for DocumentListPanel {}

impl Focusable for DocumentListPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for DocumentListPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let selected_bg = cx.theme().colors().element_selected;
        let focus = cx.theme().colors().border_focused;
        let entries = self.shown(cx);
        let chosen: Vec<EntityId> = self
            .selection(&entries)
            .iter()
            .map(|entry| entry.item)
            .collect();
        let columns = Columns::read(cx);
        let border = cx.theme().colors().border;
        let mut rows: Vec<AnyElement> = Vec::new();
        for (ix, listed) in self.listed(entries, columns).into_iter().enumerate() {
            let entry = match listed {
                Listed::Group(group) => {
                    let chevron = if self.collapsed[group] {
                        IconName::ChevronRight
                    } else {
                        IconName::ChevronDown
                    };
                    rows.push(
                        h_flex()
                            .id(("dl-group", group))
                            .when(ix > 0, |this| this.border_t_1().border_color(border))
                            .child(
                                Icon::new(chevron)
                                    .size(IconSize::XSmall)
                                    .color(Color::Muted),
                            )
                            .on_click(cx.listener(move |panel, _, _, cx| {
                                panel.collapsed[group] = !panel.collapsed[group];
                                cx.notify();
                            }))
                            .into_any_element(),
                    );
                    continue;
                }
                Listed::Row(entry) => entry,
            };
            let (click, middle, right) = (entry.clone(), entry.clone(), entry.clone());
            let tip = entry.full.clone();
            let is_selected = chosen.contains(&entry.item);
            rows.push(
                h_flex()
                    .id(("dl-row", ix))
                    .gap_2()
                    // vfs:169-205: a tab colour fills the row, a selected one too, which keeps
                    // its focus frame.
                    .when(is_selected, |this| this.bg(selected_bg))
                    .when_some(entry.colour, |this, colour| {
                        this.bg(colour)
                            .when(is_selected, |this| this.border_1().border_color(focus))
                    })
                    .child(status_icon(entry.status))
                    .child(cell(entry.row.name, Column::Name, columns))
                    .when(columns.ext.is_some(), |this| {
                        this.child(cell(entry.row.ext.clone(), Column::Ext, columns))
                    })
                    .when(columns.path.is_some(), |this| {
                        this.child(cell(entry.row.path.clone(), Column::Path, columns))
                    })
                    // `LVN_GETINFOTIP` (vfs:422-431): the full path.
                    .tooltip(Tooltip::text(tip))
                    .on_click(
                        cx.listener(move |panel, event: &gpui::ClickEvent, window, cx| {
                            let modifiers = event.modifiers();
                            panel.click(&click, modifiers.platform, modifiers.shift, window, cx);
                        }),
                    )
                    // vfs:305-333: a middle click closes the document.
                    .on_mouse_up(
                        MouseButton::Middle,
                        cx.listener(move |_, _, window, cx| {
                            Self::close(&middle, window, cx);
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |panel, event: &gpui::MouseDownEvent, window, cx| {
                            panel.deploy_menu(right.clone(), event.position, window, cx);
                            cx.stop_propagation();
                        }),
                    )
                    .into_any_element(),
            );
        }
        v_flex()
            .key_context("DocumentList")
            .track_focus(&self.focus)
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|panel, event: &gpui::MouseDownEvent, window, cx| {
                    panel.deploy_columns_menu(event.position, window, cx);
                }),
            )
            .on_key_down(
                cx.listener(|panel, event: &gpui::KeyDownEvent, window, cx| {
                    if event.keystroke.modifiers.modified() {
                        return;
                    }
                    match event.keystroke.key.as_str() {
                        "enter" => panel.enter(window, cx),
                        "up" => panel.step(false, cx),
                        "down" => panel.step(true, cx),
                        _ => return,
                    }
                    cx.stop_propagation();
                }),
            )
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
                    .children(rows)
                    // `NM_DBLCLK` on no item (vfs:351-360): a new document.
                    .child(
                        div()
                            .id("dl-empty")
                            .flex_1()
                            .min_h(px(24.))
                            .debug_selector(|| "dl-empty".into())
                            .on_click(|event, window, cx| {
                                if event.click_count() >= 2 {
                                    window.dispatch_action(
                                        Box::new(crate::menus::NppCommand {
                                            id: super::command("IDM_FILE_NEW"),
                                        }),
                                        cx,
                                    );
                                }
                            }),
                    ),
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

    fn panel_of(
        workspace: &Entity<Workspace>,
        cx: &mut gpui::VisualTestContext,
    ) -> Entity<DocumentListPanel> {
        workspace
            .read_with(cx, |w, cx| w.panel::<DocumentListPanel>(cx))
            .expect("the panel is registered")
    }

    fn active_index(workspace: &Entity<Workspace>, cx: &mut gpui::VisualTestContext) -> usize {
        workspace.read_with(cx, |w, cx| w.active_pane().read(cx).active_item_index())
    }

    #[gpui::test]
    async fn clicking_the_current_row_keeps_document_list_keyboard_navigation(
        cx: &mut gpui::TestAppContext,
    ) {
        let (_folder, _path, window, workspace) = window_with_two_files(cx).await;
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        let id = command("IDM_VIEW_DOCLIST");
        cx.update(|window, cx| {
            drop(crate::keymap::load(cx));
            window.dispatch_action(Box::new(crate::menus::NppCommand { id }), cx);
        });
        cx.run_until_parked();
        let panel = panel_of(&workspace, cx);
        panel.update_in(cx, |panel, window, cx| {
            let shown = panel.shown(cx);
            panel.click(&shown[0], false, false, window, cx);
        });
        cx.run_until_parked();
        let before = active_index(&workspace, cx);
        panel.update_in(cx, |panel, window, cx| {
            let shown = panel.shown(cx);
            assert!(shown[0].current, "the first row is current");
            panel.click(&shown[0], false, false, window, cx);
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("down enter");
        cx.run_until_parked();
        assert_ne!(
            active_index(&workspace, cx),
            before,
            "the list activates the second document"
        );
    }

    /// DL-ICON-1, DL-TIP-1 and DL-GROUP-1: each row carries its document's status (vfslv:247)
    /// and full path (`LVN_GETINFOTIP`, vfs:422-431); a group's header folds its rows
    /// (`LVGS_COLLAPSIBLE`, vfslv:61-75).
    #[gpui::test]
    async fn rows_show_their_status_and_path_and_a_group_folds(cx: &mut gpui::TestAppContext) {
        let (_folder, folder_path, window, workspace) = window_with_two_files(cx).await;
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        let panel = panel_of(&workspace, cx);
        let rows = |cx: &mut gpui::VisualTestContext| {
            panel.read_with(cx, |panel, cx| {
                panel
                    .shown(cx)
                    .into_iter()
                    .map(|e| (e.row.name, e.full, e.status, e.current))
                    .collect::<Vec<_>>()
            })
        };
        for (name, full, status, _) in rows(cx) {
            let ext = if name == "zeta" { "rs" } else { "txt" };
            let expected = folder_path.join(format!("{name}.{ext}"));
            assert_eq!(full, expected.to_string_lossy());
            assert_eq!(status, Status::Saved);
        }
        let editor = workspace
            .read_with(cx, |w, cx| w.active_item_as::<Editor>(cx))
            .expect("an editor");
        editor.update_in(cx, |editor, window, cx| editor.insert("x", window, cx));
        cx.run_until_parked();
        let listed = rows(cx);
        let current = listed.iter().find(|row| row.3).expect("a current row");
        assert_eq!(current.2, Status::Unsaved, "{listed:?}");

        let shape = |cx: &mut gpui::VisualTestContext| {
            panel.read_with(cx, |panel, cx| {
                panel
                    .listed(panel.shown(cx), Columns::read(cx))
                    .into_iter()
                    .map(|line| match line {
                        Listed::Group(group) => format!("group {group}"),
                        Listed::Row(entry) => entry.row.name,
                    })
                    .collect::<Vec<_>>()
            })
        };
        assert_eq!(shape(cx).len(), 3, "{:?}", shape(cx));
        assert_eq!(shape(cx)[0], "group 0");
        panel.update(cx, |panel, _| panel.collapsed[0] = true);
        assert_eq!(shape(cx), ["group 0"]);
    }

    /// DL-SEL-1 and DL-MENU-2: a Command click adds a row without switching to it; a right click
    /// on the selection shows Close Selected files, Close Other files, Copy Selected Names and
    /// Copy Selected Pathnames (NppNotification.cpp:1066-1082), which act on the selected rows.
    #[gpui::test]
    async fn several_rows_select_and_the_multi_file_menu_acts_on_them(
        cx: &mut gpui::TestAppContext,
    ) {
        let (_folder, _path, window, workspace) = window_with_two_files(cx).await;
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        let panel = panel_of(&workspace, cx);
        let before = active_index(&workspace, cx);
        let other = panel.read_with(cx, |p, cx| {
            p.shown(cx)
                .into_iter()
                .find(|e| !e.current)
                .expect("a second row")
        });
        panel.update_in(cx, |p, window, cx| p.click(&other, true, false, window, cx));
        cx.run_until_parked();
        assert_eq!(active_index(&workspace, cx), before, "no switch");
        let fulls = panel.read_with(cx, |p, cx| {
            let shown = p.shown(cx);
            p.selection(&shown)
                .into_iter()
                .map(|e| e.full)
                .collect::<Vec<_>>()
        });
        assert_eq!(fulls.len(), 2);

        let choose = |nth: usize, cx: &mut gpui::VisualTestContext| {
            panel.update_in(cx, |p, window, cx| {
                p.deploy_menu(other.clone(), Point::default(), window, cx)
            });
            cx.run_until_parked();
            let menu = panel
                .read_with(cx, |p, _| p.menu.as_ref().map(|m| m.menu.clone()))
                .expect("the menu is shown");
            menu.update_in(cx, |menu, window, cx| {
                menu.select_first(&menu::SelectFirst, window, cx);
                for _ in 0..nth {
                    menu.select_next(&menu::SelectNext, window, cx);
                }
                menu.confirm(&menu::Confirm, window, cx);
            });
            cx.run_until_parked();
        };
        choose(3, cx);
        let copied = cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()));
        assert_eq!(
            copied.as_deref(),
            Some(dl::clipboard_text(fulls.iter().map(String::as_str)).as_str())
        );
        assert_eq!(
            active_index(&workspace, cx),
            before,
            "the menu switched nothing"
        );
        let listed: Vec<EntityId> = panel.read_with(cx, |p, cx| {
            p.shown(cx).into_iter().map(|e| e.item).collect()
        });
        choose(0, cx);
        let left: Vec<String> = panel.read_with(cx, |p, cx| {
            p.shown(cx)
                .into_iter()
                .filter(|e| listed.contains(&e.item))
                .map(|e| e.full)
                .collect()
        });
        assert_eq!(left, Vec::<String>::new(), "both selected documents closed");
    }

    /// DL-MENU-1, DL-KEY-1 and DL-NEW-1: one row's right click shows the tab's whole context
    /// menu; Enter switches to the selection mark's document (vfs:473-488); a double click on the
    /// empty area opens a new document (vfs:351-360).
    #[gpui::test]
    async fn one_row_has_the_tab_menu_enter_switches_and_the_empty_area_opens_a_document(
        cx: &mut gpui::TestAppContext,
    ) {
        let (_folder, _path, window, workspace) = window_with_two_files(cx).await;
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        let id = command("IDM_VIEW_DOCLIST");
        cx.update(|window, cx| {
            window.dispatch_action(Box::new(crate::menus::NppCommand { id }), cx)
        });
        cx.run_until_parked();
        let panel = panel_of(&workspace, cx);
        let before = active_index(&workspace, cx);
        let other = panel.read_with(cx, |p, cx| {
            p.shown(cx)
                .into_iter()
                .find(|e| !e.current)
                .expect("a second row")
        });

        panel.update_in(cx, |p, window, cx| {
            p.deploy_menu(other.clone(), Point::default(), window, cx)
        });
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(
            cx.debug_bounds("MENU_ITEM-Save As...").is_some(),
            "the tab's menu"
        );
        assert_ne!(
            active_index(&workspace, cx),
            before,
            "the right click switched"
        );
        cx.update(|window, cx| window.dispatch_action(Box::new(menu::Cancel), cx));
        cx.run_until_parked();

        // A Command click marks the first document's row; Enter switches back to it.
        let first = panel.read_with(cx, |p, cx| {
            p.shown(cx)
                .into_iter()
                .find(|e| !e.current)
                .expect("the first row")
        });
        panel.update_in(cx, |p, window, cx| {
            p.click(&first, true, false, window, cx);
            window.focus(&p.focus_handle(cx), cx);
        });
        cx.run_until_parked();
        assert_ne!(active_index(&workspace, cx), before);
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        assert_eq!(active_index(&workspace, cx), before, "Enter switched");

        // DL-KEY-2: Down and Up move the selection, clamped at the ends, switching nothing
        // until Enter.
        let order: Vec<EntityId> =
            panel.read_with(cx, |p, cx| p.shown(cx).iter().map(|e| e.item).collect());
        let selection = |cx: &mut gpui::VisualTestContext| {
            panel.read_with(cx, |p, cx| {
                let chosen: Vec<EntityId> =
                    p.selection(&p.shown(cx)).iter().map(|e| e.item).collect();
                (chosen, p.mark)
            })
        };
        cx.update(|_, cx| drop(crate::keymap::load(cx)));
        panel.update_in(cx, |p, window, cx| {
            p.selected = vec![order[0]];
            p.mark = Some(order[0]);
            window.focus(&p.focus_handle(cx), cx);
            cx.notify();
        });
        let at_first = active_index(&workspace, cx);
        cx.simulate_keystrokes("down");
        assert_eq!(selection(cx), (vec![order[1]], Some(order[1])));
        cx.simulate_keystrokes("down");
        assert_eq!(
            selection(cx),
            (vec![order[1]], Some(order[1])),
            "the last stays"
        );
        assert_eq!(
            active_index(&workspace, cx),
            at_first,
            "an arrow switches nothing"
        );
        cx.simulate_keystrokes("up up");
        assert_eq!(
            selection(cx),
            (vec![order[0]], Some(order[0])),
            "the first stays"
        );
        cx.simulate_keystrokes("down enter");
        cx.run_until_parked();
        let switched = panel.read_with(cx, |p, cx| {
            p.shown(cx).into_iter().find(|e| e.current).map(|e| e.item)
        });
        assert_eq!(switched, Some(order[1]), "Enter switched to the marked row");

        cx.update(|window, cx| window.draw(cx).clear(cx));
        let empty = cx
            .debug_bounds("dl-empty")
            .expect("the empty area is drawn")
            .center();
        for button in [true, false] {
            if button {
                cx.simulate_event(gpui::MouseDownEvent {
                    button: MouseButton::Left,
                    position: empty,
                    modifiers: gpui::Modifiers::none(),
                    click_count: 2,
                    first_mouse: false,
                });
            } else {
                cx.simulate_event(gpui::MouseUpEvent {
                    button: MouseButton::Left,
                    position: empty,
                    modifiers: gpui::Modifiers::none(),
                    click_count: 2,
                });
            }
        }
        cx.run_until_parked();
        let open = workspace.read_with(cx, |w, cx| {
            w.panes()
                .iter()
                .map(|pane| pane.read(cx).items_len())
                .sum::<usize>()
        });
        assert_eq!(open, 3, "a new document");
    }

    /// Empty-area right-click menu toggles `Ext.` and `Path` columns and persists through
    /// `config.xml`'s `MISC` flags (`fileSwitcherWithoutExtColumn`, `fileSwitcherWithoutPathColumn`).
    #[gpui::test]
    async fn empty_area_context_menu_toggles_ext_and_path_columns(cx: &mut gpui::TestAppContext) {
        let (_folder, _path, window, workspace) = window_with_two_files(cx).await;
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        let id = command("IDM_VIEW_DOCLIST");
        cx.update(|window, cx| {
            window.dispatch_action(Box::new(crate::menus::NppCommand { id }), cx)
        });
        cx.run_until_parked();
        let panel = panel_of(&workspace, cx);
        cx.update(|window, cx| window.draw(cx).clear(cx));

        let empty = cx
            .debug_bounds("dl-empty")
            .expect("the empty area is drawn")
            .center();
        cx.simulate_event(gpui::MouseDownEvent {
            button: MouseButton::Right,
            position: empty,
            modifiers: gpui::Modifiers::none(),
            click_count: 1,
            first_mouse: false,
        });
        cx.run_until_parked();

        // First item is "Ext." (shown -> toggles to hidden); second item is "Path" (hidden -> toggles to shown).
        let menu = panel
            .read_with(cx, |p, _| p.menu.as_ref().map(|m| m.menu.clone()))
            .expect("empty-area column menu is shown");
        menu.update_in(cx, |menu, window, cx| {
            menu.select_first(&menu::SelectFirst, window, cx);
            menu.select_next(&menu::SelectNext, window, cx);
            menu.confirm(&menu::Confirm, window, cx);
        });
        cx.run_until_parked();
        assert_eq!(
            cx.update(|_, cx| Columns::read(cx)),
            Columns {
                ext: Some(50.0),
                path: Some(50.0),
                groups: true,
            },
            "Path column enabled"
        );
        assert_eq!(
            cx.update(|_, cx| {
                cx.global::<crate::preferences::Preferences>()
                    .config
                    .value("MISC", Some("fileSwitcherWithoutPathColumn"))
                    .map(str::to_owned)
            })
            .as_deref(),
            Some("no")
        );

        // Right-click empty area again and toggle "Ext." off.
        cx.simulate_event(gpui::MouseDownEvent {
            button: MouseButton::Right,
            position: empty,
            modifiers: gpui::Modifiers::none(),
            click_count: 1,
            first_mouse: false,
        });
        cx.run_until_parked();
        let menu = panel
            .read_with(cx, |p, _| p.menu.as_ref().map(|m| m.menu.clone()))
            .expect("empty-area column menu re-opens");
        menu.update_in(cx, |menu, window, cx| {
            menu.select_first(&menu::SelectFirst, window, cx);
            menu.confirm(&menu::Confirm, window, cx);
        });
        cx.run_until_parked();
        assert_eq!(
            cx.update(|_, cx| Columns::read(cx)),
            Columns {
                ext: None,
                path: Some(50.0),
                groups: true,
            },
            "Ext. column disabled"
        );
        assert_eq!(
            cx.update(|_, cx| {
                cx.global::<crate::preferences::Preferences>()
                    .config
                    .value("MISC", Some("fileSwitcherWithoutExtColumn"))
                    .map(str::to_owned)
            })
            .as_deref(),
            Some("yes")
        );
    }
}
