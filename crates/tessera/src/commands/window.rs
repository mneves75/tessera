//! Tessera's handlers for the Window menu commands no Zed action performs
//! (docs/specs/command-wave/map.md, SMALL rows). Each cites its `NppCommands.cpp` line at v8.9.9.

use std::cmp::Ordering;
use std::time::SystemTime;

use std::collections::BTreeSet;

use editor::Editor;
use gpui::{
    App, ClickEvent, Context, DismissEvent, EntityId, EventEmitter, FocusHandle, Focusable,
    WeakEntity, Window,
};
use npp_core::formats::langs::LangType;
use ui::{Button, Label, LabelSize, h_flex, prelude::*, v_flex};
use util::ResultExt as _;
use workspace::{ModalView, Pane, Workspace, item::ItemHandle};

/// The `IDM_*` names this module performs that act only on the editor and its open documents
/// (ADR 0021; `tessera-cli run` performs them).
pub(crate) const STAYS_IN: &[&str] = &[
    "IDM_WINDOW_SORT_FN_ASC",
    "IDM_WINDOW_SORT_FN_DSC",
    "IDM_WINDOW_SORT_FP_ASC",
    "IDM_WINDOW_SORT_FP_DSC",
    "IDM_WINDOW_SORT_FT_ASC",
    "IDM_WINDOW_SORT_FT_DSC",
    "IDM_WINDOW_SORT_FS_ASC",
    "IDM_WINDOW_SORT_FS_DSC",
    "IDM_WINDOW_SORT_FD_ASC",
    "IDM_WINDOW_SORT_FD_DSC",
];

/// The commands here whose handler reaches past the editor (ADR 0021; `tessera-cli run`
/// refuses them): the Windows dialog saves and closes documents.
pub(crate) const REACHES_OUT: &[&str] = &["IDM_WINDOW_WINDOWS"];

/// The column a Sort By command compares, as `BufferEquivalent::compare` reads it
/// (WindowsDlg.cpp:176), in the Windows dialog's column order (WindowsDlg.cpp:787-806).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Column {
    Name,
    Path,
    Language,
    Length,
    Modified,
}

/// One tab's sort keys.
struct Tab {
    name: String,
    /// The folder, with its trailing separator (WindowsDlg.cpp:457-468); empty when untitled.
    directory: String,
    path: String,
    language: String,
    length: usize,
    modified: Option<SystemTime>,
    dirty: bool,
    read_only: bool,
}

impl Tab {
    /// The cell of `column` (`LVN_GETDISPINFO`, WindowsDlg.cpp:440-505).
    fn cell(&self, column: Column) -> String {
        match column {
            Column::Name if self.dirty => format!("{}*", self.name),
            Column::Name if self.read_only => format!("{} [Read Only]", self.name),
            Column::Name => self.name.clone(),
            Column::Path => self.directory.clone(),
            Column::Language => self.language.clone(),
            Column::Length => self.length.to_string(),
            Column::Modified => self.modified.map_or(String::new(), local_time),
        }
    }
}

/// "YYYY-MM-DD HH:MM:SS" in local time (WindowsDlg.cpp:489-503).
fn local_time(time: SystemTime) -> String {
    let seconds = time
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs()) as libc::time_t;
    // SAFETY: `localtime_r` writes only into the `tm` it is given.
    let tm = unsafe {
        let mut tm = std::mem::zeroed::<libc::tm>();
        if libc::localtime_r(&seconds, &mut tm).is_null() {
            return String::new();
        }
        tm
    };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec
    )
}
/// Performs `name`; every command here is done when it returns.
pub(crate) fn run(
    name: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> super::Done {
    perform(name, workspace, window, cx);
    super::done()
}

fn perform(
    name: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    if name == "IDM_WINDOW_WINDOWS" {
        // NppCommands.cpp:4120-4126
        WindowsDialog::show(workspace, window, cx);
        return;
    }
    // NppCommands.cpp:4128-4209: each builds a WindowsDlg, sorts its list and applies it.
    let (column, descending) = match name {
        "IDM_WINDOW_SORT_FN_ASC" => (Column::Name, false),
        "IDM_WINDOW_SORT_FN_DSC" => (Column::Name, true),
        "IDM_WINDOW_SORT_FP_ASC" => (Column::Path, false),
        "IDM_WINDOW_SORT_FP_DSC" => (Column::Path, true),
        "IDM_WINDOW_SORT_FT_ASC" => (Column::Language, false),
        "IDM_WINDOW_SORT_FT_DSC" => (Column::Language, true),
        "IDM_WINDOW_SORT_FS_ASC" => (Column::Length, false),
        "IDM_WINDOW_SORT_FS_DSC" => (Column::Length, true),
        "IDM_WINDOW_SORT_FD_ASC" => (Column::Modified, false),
        "IDM_WINDOW_SORT_FD_DSC" => (Column::Modified, true),
        _ => return,
    };
    sort_tabs(column, descending, workspace, window, cx);
}

/// `WindowsDlg::sort` (WindowsDlg.cpp:1195) stable-sorts the active view's tabs; a tie on the
/// column falls back to the full path, and descending swaps the operands (WindowsDlg.cpp:161).
/// The document that was active stays active: `WDT_SORT` leaves `processed` unset
/// (NppBigSwitch.cpp:4550), so `doSort`'s `WDT_ACTIVATE` finds it at its new place
/// (WindowsDlg.cpp:1176). Zed keeps pinned tabs
/// first, so the pinned and unpinned groups are each sorted in place.
fn sort_tabs(
    column: Column,
    descending: bool,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let pane = workspace.active_pane().clone();
    let (mut tabs, pinned) = {
        let pane_ref = pane.read(cx);
        let tabs: Vec<_> = pane_ref
            .items()
            .map(|item| (item.item_id(), tab_of(item.as_ref(), workspace, cx)))
            .collect();
        (tabs, pane_ref.pinned_count())
    };
    let order = |a: &Tab, b: &Tab| compare(column, descending, a, b);
    let pinned = pinned.min(tabs.len());
    tabs[..pinned].sort_by(|(_, a), (_, b)| order(a, b));
    tabs[pinned..].sort_by(|(_, a), (_, b)| order(a, b));
    // `move_item` without activation keeps the active item active wherever it lands.
    for (index, (item, _)) in tabs.into_iter().enumerate() {
        workspace::move_item(&pane, &pane, item, index, false, window, cx);
    }
}

/// One tab's sort keys and the Windows dialog's cells (`LVN_GETDISPINFO`, WindowsDlg.cpp:440-505).
fn tab_of(item: &dyn ItemHandle, workspace: &Workspace, cx: &App) -> Tab {
    let project = workspace.project().read(cx);
    let title = item.tab_content_text(0, cx).to_string();
    let abs_path = item
        .project_path(cx)
        .and_then(|path| project.absolute_path(&path, cx));
    let buffer = item
        .act_as::<Editor>(cx)
        .and_then(|editor| editor.read(cx).buffer().read(cx).as_singleton());
    // `getLangFromID(...)->getLangName()`, langs.xml's name; a user language has no entry there.
    let npp_language = buffer
        .as_ref()
        .and_then(|buffer| crate::highlight::document_language(buffer.entity_id(), cx))
        .map(|(lang, _)| match lang {
            LangType::User => String::new(),
            lang => lang.lang_name().to_owned(),
        });
    let read_only = buffer.as_ref().is_some_and(|buffer| {
        crate::documents::global(cx).is_some_and(|documents| documents.is_read_only(buffer, cx))
    });
    let buffer = buffer.as_ref().map(|buffer| buffer.read(cx));
    Tab {
        name: abs_path
            .as_ref()
            .and_then(|path| path.file_name())
            .map_or(title.clone(), |name| name.to_string_lossy().into_owned()),
        directory: abs_path
            .as_ref()
            .and_then(|path| path.parent())
            .map_or(String::new(), |dir| {
                format!("{}/", dir.to_string_lossy().trim_end_matches('/'))
            }),
        path: abs_path.map_or(title, |path| path.to_string_lossy().into_owned()),
        language: npp_language.unwrap_or_else(|| {
            buffer
                .and_then(|buffer| buffer.language())
                .map_or(String::new(), |language| language.name().to_string())
        }),
        length: buffer.map_or(0, |buffer| buffer.len()),
        modified: buffer
            .and_then(|buffer| buffer.file())
            .and_then(|file| file.disk_state().mtime())
            .map(|mtime| mtime.timestamp_for_user()),
        dirty: buffer.is_some_and(|buffer| buffer.has_unsaved_edits()),
        read_only,
    }
}

/// `BufferEquivalent` (WindowsDlg.cpp:160-245): a tie on the column falls back to the full path,
/// and descending swaps the operands.
fn compare(column: Column, descending: bool, a: &Tab, b: &Tab) -> Ordering {
    let (a, b) = if descending { (b, a) } else { (a, b) };
    let by_column = match column {
        Column::Name => numeric_cmp(&a.name, &b.name),
        Column::Language => numeric_cmp(&a.language, &b.language),
        Column::Length => a.length.cmp(&b.length),
        Column::Modified => a
            .modified
            .unwrap_or(SystemTime::UNIX_EPOCH)
            .cmp(&b.modified.unwrap_or(SystemTime::UNIX_EPOCH)),
        Column::Path => Ordering::Equal,
    };
    by_column.then_with(|| numeric_cmp(&a.path, &b.path))
}

/// `NumericStringEquivalence::numstrcmp` (WindowsDlg.cpp:108): runs of digits compare by value,
/// and at an equal value the longer run (more leading zeros) first; other UTF-16 units compare
/// with ASCII letters folded to lower case.
fn numeric_cmp(a: &str, b: &str) -> Ordering {
    let (a, b): (Vec<u16>, Vec<u16>) = (a.encode_utf16().collect(), b.encode_utf16().collect());
    let digit = |unit: u16| (u16::from(b'0')..=u16::from(b'9')).contains(&unit);
    let lower = |unit: u16| {
        if (u16::from(b'A')..=u16::from(b'Z')).contains(&unit) {
            unit + 32
        } else {
            unit
        }
    };
    let (mut i, mut j) = (0, 0);
    loop {
        match (a.get(i), b.get(j)) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(&x), Some(&y)) if digit(x) && digit(y) => {
                let run = |s: &[u16], at: usize| {
                    at + s[at..].iter().take_while(|unit| digit(**unit)).count()
                };
                let (end_a, end_b) = (run(&a, i), run(&b, j));
                let value = |s: &[u16]| {
                    let start = s
                        .iter()
                        .take_while(|unit| **unit == u16::from(b'0'))
                        .count();
                    s[start..].to_vec()
                };
                let (value_a, value_b) = (value(&a[i..end_a]), value(&b[j..end_b]));
                let by_value = value_a
                    .len()
                    .cmp(&value_b.len())
                    .then(value_a.cmp(&value_b));
                let by_length = (end_b - j).cmp(&(end_a - i));
                match by_value.then(by_length) {
                    Ordering::Equal => (i, j) = (end_a, end_b),
                    unequal => return unequal,
                }
            }
            (Some(&x), Some(&y)) => match lower(x).cmp(&lower(y)) {
                Ordering::Equal => (i, j) = (i + 1, j + 1),
                unequal => return unequal,
            },
        }
    }
}

/// The Windows dialog's columns, in order (WindowsDlg.cpp:787-806).
const COLUMNS: [(Column, &str); 5] = [
    (Column::Name, "Name"),
    (Column::Path, "Path"),
    (Column::Language, "Type"),
    (Column::Length, "Size"),
    (Column::Modified, "Modified time"),
];

/// Window > Windows... (`IDM_WINDOW_WINDOWS`, `WindowsDlg`): the active view's documents with
/// name, path, type, size and modified time; a header click sorts; Activate, Save, Close
/// window(s) and Sort tabs act on the selected rows (`WindowsDlg.rc`, `IDD_WINDOWS`).
pub(crate) struct WindowsDialog {
    workspace: WeakEntity<Workspace>,
    pane: WeakEntity<Pane>,
    focus: FocusHandle,
    /// `_idxMap`: the view's documents in the list's order.
    order: Vec<EntityId>,
    selected: BTreeSet<EntityId>,
    anchor: Option<EntityId>,
    /// `_currentColumn` and `_reverseSort`: the column sorted, if any, and its direction.
    sorted: Option<(Column, bool)>,
    /// `_lastSort`: a second click on it reverses.
    last: Option<Column>,
}

impl WindowsDialog {
    fn show(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
        let weak = cx.entity().downgrade();
        let pane = workspace.active_pane().clone();
        let current = pane.read(cx).active_item().map(|item| item.item_id());
        let order: Vec<EntityId> = pane.read(cx).items().map(|item| item.item_id()).collect();
        workspace.toggle_modal(window, cx, |_, cx| WindowsDialog {
            workspace: weak,
            pane: pane.downgrade(),
            focus: cx.focus_handle(),
            order,
            // `resetSelection` (WindowsDlg.cpp:1003-1022): the current tab.
            selected: current.into_iter().collect(),
            anchor: current,
            sorted: None,
            last: None,
        });
    }

    /// The rows in the list's order with their keys; documents closed meanwhile leave the list
    /// and new ones join its end (`refreshMap`, WindowsDlg.cpp:1250-1267).
    fn rows(&mut self, cx: &App) -> Vec<(EntityId, Tab)> {
        let (Some(pane), Some(workspace)) = (self.pane.upgrade(), self.workspace.upgrade()) else {
            return Vec::new();
        };
        let workspace = workspace.read(cx);
        let items: Vec<Box<dyn ItemHandle>> =
            pane.read(cx).items().map(|i| i.boxed_clone()).collect();
        self.order
            .retain(|id| items.iter().any(|item| item.item_id() == *id));
        for item in &items {
            if !self.order.contains(&item.item_id()) {
                self.order.push(item.item_id());
            }
        }
        self.selected.retain(|id| self.order.contains(id));
        self.order
            .iter()
            .filter_map(|id| {
                let item = items.iter().find(|item| item.item_id() == *id)?;
                Some((*id, tab_of(item.as_ref(), workspace, cx)))
            })
            .collect()
    }

    /// `LVN_COLUMNCLICK` (WindowsDlg.cpp:520-541): the column sorts ascending, a second click in
    /// a row reverses it, and a third sorts ascending again; the sort is stable.
    pub(crate) fn click_header(&mut self, column: Column, cx: &mut Context<Self>) {
        let reverse = self.last == Some(column);
        self.last = (!reverse).then_some(column);
        self.sorted = Some((column, reverse));
        self.sort(cx);
        cx.notify();
    }

    fn sort(&mut self, cx: &App) {
        let Some((column, reverse)) = self.sorted else {
            return;
        };
        let mut rows = self.rows(cx);
        rows.sort_by(|(_, a), (_, b)| compare(column, reverse, a, b));
        self.order = rows.into_iter().map(|(id, _)| id).collect();
    }

    /// A click selects one row, ⌘-click adds or removes one, Shift-click selects a range;
    /// a double click activates (`NM_DBLCLK`, WindowsDlg.cpp:548-552).
    pub(crate) fn click_row(
        &mut self,
        id: EntityId,
        toggle: bool,
        range: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if range
            && let Some(anchor) = self.anchor
            && let (Some(a), Some(b)) = (
                self.order.iter().position(|row| *row == anchor),
                self.order.iter().position(|row| *row == id),
            )
        {
            let (lo, hi) = (a.min(b), a.max(b));
            if !toggle {
                self.selected.clear();
            }
            self.selected.extend(self.order[lo..=hi].iter().copied());
        } else if toggle {
            if !self.selected.remove(&id) {
                self.selected.insert(id);
            }
            self.anchor = Some(id);
        } else {
            self.selected = BTreeSet::from([id]);
            self.anchor = Some(id);
        }
        let _ = window;
        cx.notify();
    }

    pub(crate) fn select_all(
        &mut self,
        _: &editor::actions::SelectAll,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.rows(cx);
        self.selected = self.order.iter().copied().collect();
        cx.notify();
    }

    pub(crate) fn copy(
        &mut self,
        _: &editor::actions::Copy,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.copy_selected(true, cx);
    }

    pub(crate) fn copy_selected(&mut self, paths: bool, cx: &mut Context<Self>) {
        let rows = self.rows(cx);
        let lines: Vec<String> = rows
            .into_iter()
            .filter(|(id, _)| self.selected.contains(id))
            .map(|(_, tab)| {
                if paths && !tab.path.is_empty() {
                    tab.path
                } else {
                    tab.name
                }
            })
            .collect();
        if !lines.is_empty() {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(lines.join("\n")));
        }
    }

    /// The selected rows' items, in the list's order.
    fn selected_items(&mut self, cx: &App) -> Vec<Box<dyn ItemHandle>> {
        let Some(pane) = self.pane.upgrade() else {
            return Vec::new();
        };
        self.rows(cx);
        self.order
            .iter()
            .filter(|id| self.selected.contains(id))
            .filter_map(|id| pane.read(cx).items().find(|item| item.item_id() == *id))
            .map(|item| item.boxed_clone())
            .collect()
    }

    /// Activate (`activateCurrent`, WindowsDlg.cpp:1056-1070): with one row selected, shows that
    /// document and closes the dialog.
    pub(crate) fn activate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let items = self.selected_items(cx);
        let [item] = items.as_slice() else {
            return;
        };
        if let Some(workspace) = self.workspace.upgrade() {
            workspace.update(cx, |workspace, cx| {
                workspace.activate_item(item.as_ref(), true, true, window, cx)
            });
        }
        cx.emit(DismissEvent);
    }

    /// Save (`doSave`, WindowsDlg.cpp:1024-1043; `WDT_SAVE`, NppBigSwitch.cpp:4515-4524): each
    /// selected document as File > Save saves it, one after another.
    pub(crate) fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let items = self.selected_items(cx);
        let (Some(workspace), Some(pane)) = (self.workspace.upgrade(), self.pane.upgrade()) else {
            return;
        };
        let project = workspace.read(cx).project().clone();
        window
            .spawn(cx, async move |cx| {
                for item in items {
                    crate::documents::save_document(project.clone(), pane.clone(), item, cx)
                        .await?;
                }
                anyhow::Ok(())
            })
            .detach_and_log_err(cx);
    }

    /// Close window(s) (`doClose`, WindowsDlg.cpp:1072-1135; `WDT_CLOSE`, NppBigSwitch.cpp:
    /// 4526-4548): each selected document closes as its tab's Close does, asking about unsaved
    /// changes; the list drops the closed ones, and the dialog closes with the last.
    pub(crate) fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let items = self.selected_items(cx);
        let Some(pane) = self.pane.upgrade() else {
            return;
        };
        let closing: Vec<_> = pane.update(cx, |pane, cx| {
            items
                .iter()
                .map(|item| {
                    pane.close_item_by_id(item.item_id(), workspace::SaveIntent::Close, window, cx)
                })
                .collect()
        });
        cx.spawn_in(window, async move |this, cx| {
            for close in closing {
                close.await.log_err();
            }
            this.update(cx, |this, cx| {
                if this.rows(cx).is_empty() {
                    cx.emit(DismissEvent);
                }
                cx.notify();
            })
        })
        .detach_and_log_err(cx);
    }

    /// Sort tabs (WindowsDlg.cpp:381-397, `doSortToTabs`; `WDT_SORT`, NppBigSwitch.cpp:4550-4570):
    /// the view's tabs take the list's order, by name when no column was sorted. Zed keeps pinned
    /// tabs first, so the pinned and unpinned groups each take it in place.
    pub(crate) fn sort_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sorted.is_none() {
            self.sorted = Some((Column::Name, false));
            self.last = Some(Column::Name);
            self.sort(cx);
        }
        self.rows(cx);
        let Some(pane) = self.pane.upgrade() else {
            return;
        };
        let pinned = pane.read(cx).pinned_count();
        let (first, rest): (Vec<EntityId>, Vec<EntityId>) = {
            let pane_ref = pane.read(cx);
            let is_pinned = |id: &EntityId| {
                pane_ref
                    .items()
                    .position(|item| item.item_id() == *id)
                    .is_some_and(|index| index < pinned)
            };
            self.order.iter().partition(|id| is_pinned(id))
        };
        for (index, id) in first.into_iter().chain(rest).enumerate() {
            workspace::move_item(&pane, &pane, id, index, false, window, cx);
        }
        cx.notify();
    }

    /// `doCount` (WindowsDlg.cpp:1137-1150): the title with the number of documents.
    fn title(count: usize) -> String {
        format!("Windows - Total documents: {count}")
    }

    fn dismiss(&mut self, _: &menu::Cancel, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(DismissEvent);
    }

    fn confirm(&mut self, _: &menu::Confirm, window: &mut Window, cx: &mut Context<Self>) {
        self.activate(window, cx);
    }
}

impl EventEmitter<DismissEvent> for WindowsDialog {}

impl Focusable for WindowsDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ModalView for WindowsDialog {}

impl Render for WindowsDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.rows(cx);
        let selected = self.selected.len();
        let highlight = cx.theme().colors().element_selected;
        let width = |column: Column| match column {
            Column::Name => rems(9.),
            Column::Path => rems(16.),
            Column::Language | Column::Length => rems(5.),
            Column::Modified => rems(9.),
        };
        // `updateColumnNames` (WindowsDlg.cpp:827-930): ⇵ unsorted, ▽ ascending, △ descending.
        let header = h_flex().children(COLUMNS.map(|(column, title)| {
            let mark = match self.sorted {
                Some((sorted, false)) if sorted == column => "▽",
                Some((sorted, true)) if sorted == column => "△",
                _ => "⇵",
            };
            div()
                .id(("windows-header", column as usize))
                .debug_selector(move || format!("windows-header-{}", column as usize))
                .w(width(column))
                .flex_none()
                .child(Label::new(format!("{mark} {title}")).size(LabelSize::Small))
                .on_click(cx.listener(move |this, _, _, cx| this.click_header(column, cx)))
        }));
        let list = v_flex()
            .id("windows-list")
            .h(rems(16.))
            .overflow_y_scroll()
            .children(rows.iter().enumerate().map(|(index, (id, tab))| {
                let id = *id;
                h_flex()
                    .id(("windows-row", index))
                    .debug_selector(move || format!("windows-row-{index}"))
                    .when(self.selected.contains(&id), |row| row.bg(highlight))
                    .children(COLUMNS.map(|(column, _)| {
                        div()
                            .w(width(column))
                            .flex_none()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(Label::new(tab.cell(column)).size(LabelSize::Small))
                    }))
                    .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        this.click_row(
                            id,
                            event.modifiers().platform,
                            event.modifiers().shift,
                            window,
                            cx,
                        );
                        if event.click_count() == 2 {
                            this.activate(window, cx);
                        }
                    }))
            }));
        // `updateButtonState` (WindowsDlg.cpp:719-737).
        let buttons = v_flex()
            .gap_1()
            .child(
                Button::new("windows-activate", "Activate")
                    .disabled(selected != 1)
                    .on_click(cx.listener(|this, _, window, cx| this.activate(window, cx))),
            )
            .child(
                Button::new("windows-save", "Save")
                    .disabled(selected == 0)
                    .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
            )
            .child(
                Button::new("windows-close", "Close window(s)")
                    .disabled(selected == 0)
                    .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
            )
            .child(
                Button::new("windows-sort", "Sort tabs")
                    .on_click(cx.listener(|this, _, window, cx| this.sort_tabs(window, cx))),
            )
            .child(
                Button::new("windows-copy-names", "Copy Name(s)")
                    .disabled(selected == 0)
                    .on_click(cx.listener(|this, _, _, cx| this.copy_selected(false, cx))),
            )
            .child(
                Button::new("windows-copy-paths", "Copy Path(s)")
                    .disabled(selected == 0)
                    .on_click(cx.listener(|this, _, _, cx| this.copy_selected(true, cx))),
            )
            .child(
                Button::new("windows-ok", "OK")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
            );
        v_flex()
            .key_context("WindowsDialog")
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::dismiss))
            .on_action(cx.listener(Self::confirm))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::copy))
            .elevation_3(cx)
            .p_3()
            .gap_2()
            .child(Label::new(Self::title(rows.len())).size(LabelSize::Large))
            .child(
                h_flex()
                    .gap_2()
                    .items_start()
                    .child(v_flex().child(header).child(list))
                    .child(buttons),
            )
    }
}

#[cfg(test)]
mod tests {
    use std::cmp::Ordering;

    use fs::Fs as _;
    use gpui::TestAppContext;

    use super::super::file::tests::{fake_fs, run, tabs, window_on, window_on_disk};
    use super::{Column, WindowsDialog};
    use editor::Editor;
    use gpui::{Entity, VisualTestContext};
    use workspace::Workspace;

    #[test]
    fn numeric_compare_is_notepad_plus_plus_numstrcmp() {
        use super::numeric_cmp;
        assert_eq!(numeric_cmp("b2", "B10"), Ordering::Less);
        assert_eq!(numeric_cmp("a", "B"), Ordering::Less);
        assert_eq!(numeric_cmp("file", "file1"), Ordering::Less);
        // Same value: the longer run of digits first.
        assert_eq!(numeric_cmp("x007", "x7"), Ordering::Less);
        assert_eq!(numeric_cmp("x7", "x7"), Ordering::Equal);
        // Only ASCII letters are folded: 'É' (0xC9) stays before 'é' (0xE9).
        assert_eq!(numeric_cmp("É", "é"), Ordering::Less);
        // A digit sorts before a letter by code unit.
        assert_eq!(numeric_cmp("1", "a"), Ordering::Less);
    }

    /// Each Sort By order, written from WindowsDlg.cpp's comparator. The files are created in
    /// the order listed, so their modification times rise in that order.
    #[gpui::test]
    async fn sort_by_orders_the_tabs_as_notepad_plus_plus(cx: &mut TestAppContext) {
        let files = [
            ("c.md", "cc"),
            ("z/a.rs", "aaaaa"),
            ("b10.txt", "b"),
            ("B2.txt", "bbb"),
        ];
        let fs = fake_fs(cx, &[]).await;
        fs.create_dir("/root/z".as_ref()).await.expect("folder");
        for (name, text) in files {
            fs.insert_file(format!("/root/{name}"), text.as_bytes().to_vec())
                .await;
        }
        let (window, workspace) = window_on(cx, fs, &files).await;
        let by_path = ["B2.txt", "b10.txt", "c.md", "a.rs"];
        let by_path_down = ["a.rs", "c.md", "b10.txt", "B2.txt"];
        let cases: [(&str, [&str; 4]); 10] = [
            (
                "IDM_WINDOW_SORT_FN_ASC",
                ["a.rs", "B2.txt", "b10.txt", "c.md"],
            ),
            (
                "IDM_WINDOW_SORT_FN_DSC",
                ["c.md", "b10.txt", "B2.txt", "a.rs"],
            ),
            ("IDM_WINDOW_SORT_FP_ASC", by_path),
            ("IDM_WINDOW_SORT_FP_DSC", by_path_down),
            // The test registry knows only Plain Text: the .md and .rs tabs have no language
            // name, which sorts first, and each tie falls back to the path.
            (
                "IDM_WINDOW_SORT_FT_ASC",
                ["c.md", "a.rs", "B2.txt", "b10.txt"],
            ),
            (
                "IDM_WINDOW_SORT_FT_DSC",
                ["b10.txt", "B2.txt", "a.rs", "c.md"],
            ),
            (
                "IDM_WINDOW_SORT_FS_ASC",
                ["b10.txt", "c.md", "B2.txt", "a.rs"],
            ),
            (
                "IDM_WINDOW_SORT_FS_DSC",
                ["a.rs", "B2.txt", "c.md", "b10.txt"],
            ),
            (
                "IDM_WINDOW_SORT_FD_ASC",
                ["c.md", "a.rs", "b10.txt", "B2.txt"],
            ),
            (
                "IDM_WINDOW_SORT_FD_DSC",
                ["B2.txt", "b10.txt", "a.rs", "c.md"],
            ),
        ];
        assert_eq!(cases.len(), super::STAYS_IN.len());
        let active = |cx: &mut TestAppContext| {
            workspace.read_with(cx, |workspace, cx| {
                let item = workspace.active_item(cx).expect("an active tab");
                item.tab_content_text(0, cx).to_string()
            })
        };
        assert_eq!(active(cx), "B2.txt", "the last file opened is active");
        for (name, order) in cases {
            run(cx, window, &workspace, name);
            assert_eq!(tabs(cx, &workspace), order, "{name}");
            assert_eq!(active(cx), "B2.txt", "{name} keeps the active document");
        }

        // A pinned tab stays first.
        workspace.update(cx, |workspace, cx| {
            workspace
                .active_pane()
                .update(cx, |pane, _| pane.set_pinned_count(1))
        });
        run(cx, window, &workspace, "IDM_WINDOW_SORT_FN_ASC");
        assert_eq!(tabs(cx, &workspace), ["B2.txt", "a.rs", "b10.txt", "c.md"]);
    }

    fn rows(
        dialog: &Entity<WindowsDialog>,
        cx: &mut VisualTestContext,
        column: Column,
    ) -> Vec<String> {
        dialog.update(cx, |dialog, cx| {
            dialog
                .rows(cx)
                .iter()
                .map(|(_, tab)| tab.cell(column))
                .collect()
        })
    }

    fn select(dialog: &Entity<WindowsDialog>, name: &str, cx: &mut VisualTestContext) {
        dialog.update_in(cx, |dialog, window, cx| {
            let id = dialog
                .rows(cx)
                .iter()
                .find(|(_, tab)| tab.name == name)
                .map(|(id, _)| *id)
                .expect("a row");
            dialog.click_row(id, false, false, window, cx);
        });
    }

    fn active_title(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> String {
        workspace.read_with(cx, |workspace, cx| {
            let item = workspace.active_item(cx).expect("an active tab");
            let title = item.tab_content_text(0, cx).to_string();
            title.rsplit('/').next().unwrap_or_default().to_owned()
        })
    }

    /// WIN-DLG-1..4: Window > Windows... lists the active view's documents with their cells;
    /// a header click sorts, again reverses; Sort tabs gives the tabs the list's order; Save
    /// writes a selected document through File > Save's path; Close window(s) closes it; Activate
    /// shows one and closes the dialog (WindowsDlg.cpp, NppBigSwitch.cpp:4508-4570).
    #[gpui::test]
    async fn the_windows_dialog_lists_sorts_saves_closes_and_activates(cx: &mut TestAppContext) {
        let folder = tempfile::tempdir().expect("temporary folder");
        let root = folder.path().canonicalize().expect("canonical");
        let paths: Vec<_> = [("b10.txt", "bb"), ("a.txt", "aaaa"), ("c.txt", "c")]
            .iter()
            .map(|(name, text)| {
                let path = root.join(name);
                std::fs::write(&path, text).expect("write");
                path
            })
            .collect();
        let (window, workspace) = window_on_disk(cx, &paths).await;
        run(cx, window, &workspace, "IDM_WINDOW_WINDOWS");
        let dialog = workspace
            .read_with(cx, |workspace, cx| {
                workspace.active_modal::<WindowsDialog>(cx)
            })
            .expect("the dialog opens");
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        assert_eq!(
            rows(&dialog, cx, Column::Name),
            ["b10.txt", "a.txt", "c.txt"]
        );
        let folder_cell = format!("{}/", root.display());
        assert_eq!(rows(&dialog, cx, Column::Path), [folder_cell.as_str(); 3]);
        assert_eq!(rows(&dialog, cx, Column::Length), ["2", "4", "1"]);
        assert_eq!(rows(&dialog, cx, Column::Language), ["normal"; 3]);
        assert!(rows(&dialog, cx, Column::Modified)[0].starts_with("20"));
        // The current tab is selected.
        let selected = dialog.read_with(cx, |dialog, _| dialog.selected.len());
        assert_eq!(selected, 1);

        dialog.update(cx, |dialog, cx| dialog.click_header(Column::Length, cx));
        assert_eq!(
            rows(&dialog, cx, Column::Name),
            ["c.txt", "b10.txt", "a.txt"]
        );
        dialog.update(cx, |dialog, cx| dialog.click_header(Column::Length, cx));
        assert_eq!(
            rows(&dialog, cx, Column::Name),
            ["a.txt", "b10.txt", "c.txt"]
        );
        dialog.update_in(cx, |dialog, window, cx| dialog.sort_tabs(window, cx));
        cx.run_until_parked();
        let titles = workspace.read_with(cx, |workspace, cx| {
            workspace
                .active_pane()
                .read(cx)
                .items()
                .map(|item| item.tab_content_text(0, cx).to_string())
                .collect::<Vec<_>>()
        });
        let names: Vec<_> = titles
            .iter()
            .map(|title| title.rsplit('/').next().unwrap_or_default())
            .collect();
        assert_eq!(names, ["a.txt", "b10.txt", "c.txt"]);

        // Save: an edited document is written through the save path, and loses its star.
        let editor = workspace.read_with(cx, |workspace, cx| {
            workspace
                .items_of_type::<Editor>(cx)
                .find(|editor| editor.read(cx).text(cx) == "aaaa")
                .expect("a.txt")
        });
        editor.update_in(cx, |editor, window, cx| editor.insert("x", window, cx));
        assert_eq!(rows(&dialog, cx, Column::Name)[0], "a.txt*");
        select(&dialog, "a.txt", cx);
        dialog.update_in(cx, |dialog, window, cx| dialog.save(window, cx));
        // The bytes land on a writer thread; Zed marks the buffer saved in a later turn of the
        // executor, so wait for both.
        let a = root.join("a.txt");
        for _ in 0..400 {
            cx.run_until_parked();
            if std::fs::read_to_string(&a).expect("read") != "aaaa"
                && rows(&dialog, cx, Column::Name)[0] == "a.txt"
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(std::fs::read_to_string(&a).expect("read").len(), 5);
        assert_eq!(rows(&dialog, cx, Column::Name)[0], "a.txt");

        // Close window(s) closes the selected document; the list keeps its order.
        select(&dialog, "c.txt", cx);
        dialog.update_in(cx, |dialog, window, cx| dialog.close(window, cx));
        cx.run_until_parked();
        assert_eq!(rows(&dialog, cx, Column::Name), ["a.txt", "b10.txt"]);

        // Activate shows the one selected document and closes the dialog.
        select(&dialog, "b10.txt", cx);
        dialog.update_in(cx, |dialog, window, cx| dialog.activate(window, cx));
        cx.run_until_parked();
        assert_eq!(active_title(&workspace, cx), "b10.txt");
        let open = workspace.read_with(cx, |workspace, cx| {
            workspace.active_modal::<WindowsDialog>(cx).is_some()
        });
        assert!(!open, "Activate closes the dialog");
    }

    #[gpui::test]
    async fn the_windows_dialog_supports_shift_select_all_and_copy(cx: &mut TestAppContext) {
        let folder = tempfile::tempdir().expect("temporary folder");
        let root = folder.path().canonicalize().expect("canonical");
        let paths: Vec<_> = [("one.txt", "1"), ("two.txt", "2"), ("three.txt", "3")]
            .iter()
            .map(|(name, text)| {
                let path = root.join(name);
                std::fs::write(&path, text).expect("write");
                path
            })
            .collect();
        let (window, workspace) = window_on_disk(cx, &paths).await;
        run(cx, window, &workspace, "IDM_WINDOW_WINDOWS");
        let dialog = workspace
            .read_with(cx, |workspace, cx| {
                workspace.active_modal::<WindowsDialog>(cx)
            })
            .expect("the dialog opens");
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        let ids: Vec<_> = dialog.update(cx, |dialog, cx| {
            dialog.rows(cx).into_iter().map(|(id, _)| id).collect()
        });
        assert_eq!(ids.len(), 3);

        // Click first row, then Shift-click third row: all 3 rows selected.
        dialog.update_in(cx, |dialog, window, cx| {
            dialog.click_row(ids[0], false, false, window, cx);
            dialog.click_row(ids[2], false, true, window, cx);
        });
        assert_eq!(dialog.read_with(cx, |d, _| d.selected.len()), 3);

        // Copy Name(s) and Copy Path(s).
        dialog.update(cx, |dialog, cx| dialog.copy_selected(false, cx));
        let names = cx
            .read(|cx| cx.read_from_clipboard().and_then(|i| i.text()))
            .expect("clipboard names");
        assert_eq!(names, "one.txt\ntwo.txt\nthree.txt");

        dialog.update(cx, |dialog, cx| dialog.copy_selected(true, cx));
        let copied_paths = cx
            .read(|cx| cx.read_from_clipboard().and_then(|i| i.text()))
            .expect("clipboard paths");
        let expected_paths = paths
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(copied_paths, expected_paths);

        // Single-select, then SelectAll (⌘A) and Copy (⌘C).
        dialog.update_in(cx, |dialog, window, cx| {
            dialog.click_row(ids[1], false, false, window, cx);
            assert_eq!(dialog.selected.len(), 1);
            dialog.select_all(&editor::actions::SelectAll, window, cx);
            assert_eq!(dialog.selected.len(), 3);
            dialog.copy(&editor::actions::Copy, window, cx);
        });
        let copied = cx
            .read(|cx| cx.read_from_clipboard().and_then(|i| i.text()))
            .expect("clipboard cmd-c");
        assert_eq!(copied, expected_paths);
    }
}
