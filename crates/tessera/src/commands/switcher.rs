//! Switch to Next/Previous Document, Ctrl+Tab and Ctrl+Shift+Tab (`IDC_NEXT_DOC`, `IDC_PREV_DOC`;
//! `NppCommands.cpp:4037-4068`; VIEW-SWITCH-1): with `TaskList` off the next tab is activated
//! (`activateNextDoc`), with it on Notepad++'s document switcher opens (`TaskListDlg`), in last-use
//! order when `MRU` is on. The rules are `npp_core::doc_switch`'s. The main view is the window's
//! first pane and the sub view its second; the current view is the active pane.

use gpui::{
    App, Context, DismissEvent, EntityId, EventEmitter, FocusHandle, Focusable,
    ModifiersChangedEvent, SharedString, WeakEntity, Window,
};
use npp_core::doc_switch;
use ui::{Label, h_flex, prelude::*, v_flex};
use workspace::{ModalView, Pane, Workspace};

/// The `IDM_*` names this module performs that act only on the editor and its open documents
/// (ADR 0021; `tessera-cli run` performs them).
pub(crate) const STAYS_IN: &[&str] = &["IDC_PREV_DOC", "IDC_NEXT_DOC"];

/// None reaches past the editor.
pub(crate) const REACHES_OUT: &[&str] = &[];

pub(crate) fn run(
    name: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> super::Done {
    let back = name == "IDC_PREV_DOC";
    // Within the switcher Ctrl+Tab and Ctrl+Shift+Tab move its selection (`TaskList.cpp:279-289`).
    if let Some(open) = workspace.active_modal::<Switcher>(cx) {
        open.update(cx, |switcher, cx| switcher.step(back, cx));
        return super::done();
    }
    let views = views(workspace);
    let counts: Vec<usize> = views.iter().map(|pane| pane.read(cx).items_len()).collect();
    if !doc_switch::switches(&counts) {
        return super::done();
    }
    let current = views[0].read(cx).active_item_index();
    if !config_yes("TaskList", cx) {
        let to = doc_switch::next_doc(&counts, current, back);
        activate(&views[to.view], to.index, window, cx);
        return super::done();
    }
    let recent: Vec<Vec<Option<usize>>> = views
        .iter()
        .map(|pane| {
            let pane = pane.read(cx);
            pane.items()
                .map(|item| {
                    pane.activation_history()
                        .iter()
                        .find(|entry| entry.entity_id == item.item_id())
                        .map(|entry| entry.timestamp)
                })
                .collect()
        })
        .collect();
    let list = doc_switch::list(&recent, current, config_yes("MRU", cx), back);
    let rows: Vec<Row> = list
        .entries
        .iter()
        .filter_map(|entry| {
            let pane = &views[entry.view];
            let item = pane.read(cx).items().nth(entry.index)?;
            Some(Row {
                pane: pane.downgrade(),
                item: item.item_id(),
                // `getFullPathName`: the file's path, or the untitled tab's name.
                label: item
                    .tab_tooltip_text(cx)
                    .unwrap_or_else(|| item.tab_content_text(0, cx)),
                dirty: item.is_dirty(cx),
            })
        })
        .collect();
    workspace.toggle_modal(window, cx, move |_, cx| Switcher {
        focus: cx.focus_handle(),
        rows,
        selected: list.selected,
    });
    super::done()
}

/// The visible views, the current one first: the active pane, then the window's other panes.
fn views(workspace: &Workspace) -> Vec<gpui::Entity<Pane>> {
    let active = workspace.active_pane().clone();
    std::iter::once(active.clone())
        .chain(
            workspace
                .panes()
                .iter()
                .filter(|pane| **pane != active)
                .cloned(),
        )
        .collect()
}

fn config_yes(entry: &str, cx: &App) -> bool {
    cx.try_global::<crate::preferences::Preferences>()
        .and_then(|preferences| preferences.config.value(entry, None).map(|v| v == "yes"))
        // `_doTaskList` and `_styleMRU` start true (`Parameters.h:766`, `:782`).
        .unwrap_or(true)
}

/// `activateBuffer` on that view (`Notepad_plus.cpp:4421`, `NPPM_ACTIVATEDOC`).
fn activate(pane: &gpui::Entity<Pane>, index: usize, window: &mut Window, cx: &mut App) {
    pane.update(cx, |pane, cx| {
        pane.activate_item(index, true, true, window, cx)
    });
}

struct Row {
    pane: WeakEntity<Pane>,
    item: EntityId,
    label: SharedString,
    dirty: bool,
}

/// The document switcher (`TaskListDlg`): the list while Ctrl is held; releasing it activates
/// the selected row (`TaskList.cpp:239-244`), as a click does; Escape dismisses it, and so does
/// the window losing focus (`TaskListDlg.cpp:129-140`).
pub(crate) struct Switcher {
    focus: FocusHandle,
    rows: Vec<Row>,
    selected: usize,
}

impl EventEmitter<DismissEvent> for Switcher {}

impl ModalView for Switcher {}

impl Focusable for Switcher {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Switcher {
    fn step(&mut self, back: bool, cx: &mut Context<Self>) {
        self.selected = doc_switch::step(self.selected, self.rows.len(), back);
        cx.notify();
    }

    /// `ID_PICKEDUP` (`TaskListDlg.cpp:194-201`).
    fn pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(row) = self.rows.get(self.selected)
            && let Some(pane) = row.pane.upgrade()
        {
            let index = pane
                .read(cx)
                .items()
                .position(|item| item.item_id() == row.item);
            if let Some(index) = index {
                activate(&pane, index, window, cx);
            }
        }
        cx.emit(DismissEvent);
    }
}

impl Render for Switcher {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.focus.contains_focused(window, cx) {
            window.focus(&self.focus, cx);
        }
        let selected = self.selected;
        let (hover, active) = {
            let colors = cx.theme().colors();
            (colors.ghost_element_hover, colors.ghost_element_selected)
        };
        v_flex()
            .key_context("DocSwitcher")
            .track_focus(&self.focus)
            .elevation_3(cx)
            .p_1()
            .w(px(480.))
            .on_modifiers_changed(
                cx.listener(|this, event: &ModifiersChangedEvent, window, cx| {
                    if !event.modifiers.control && !event.modifiers.platform {
                        this.pick(window, cx);
                    }
                }),
            )
            .on_action(cx.listener(|this, _: &menu::SelectNext, _, cx| this.step(false, cx)))
            .on_action(cx.listener(|this, _: &menu::SelectPrevious, _, cx| this.step(true, cx)))
            .on_action(cx.listener(|this, _: &menu::Confirm, window, cx| this.pick(window, cx)))
            .on_action(cx.listener(|_, _: &menu::Cancel, _, cx| cx.emit(DismissEvent)))
            .children(self.rows.iter().enumerate().map(|(at, row)| {
                h_flex()
                    .id(at)
                    .px_2()
                    .py_0p5()
                    .rounded_sm()
                    .when(at == selected, |this| this.bg(active))
                    .hover(|this| this.bg(hover))
                    .child(Label::new(row.label.clone()))
                    .when(row.dirty, |this| this.child(Label::new("*")))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.selected = at;
                        this.pick(window, cx);
                    }))
            }))
    }
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;

    use super::super::file::tests::{run, tabs, window_with_files};
    use crate::preferences::Preferences;

    fn set(cx: &mut TestAppContext, entry: &str, value: &str) {
        cx.update(|cx| {
            cx.global_mut::<Preferences>().change(entry, None, value);
        });
    }

    fn active(cx: &mut TestAppContext, workspace: &gpui::Entity<workspace::Workspace>) -> usize {
        workspace.read_with(cx, |workspace, cx| {
            workspace.active_pane().read(cx).active_item_index()
        })
    }

    /// `NppCommands.cpp:4037-4068` with `TaskList` off: `activateNextDoc` steps through the tabs
    /// and wraps (`Notepad_plus.cpp:4397-4422`).
    #[gpui::test]
    async fn without_the_task_list_ctrl_tab_goes_to_the_next_tab(cx: &mut TestAppContext) {
        let (window, workspace) =
            window_with_files(cx, &[("a.txt", "a"), ("b.txt", "b"), ("c.txt", "c")]).await;
        set(cx, "TaskList", "no");
        assert_eq!(tabs(cx, &workspace).len(), 3);
        let start = active(cx, &workspace);
        run(cx, window, &workspace, "IDC_NEXT_DOC");
        assert_eq!(active(cx, &workspace), (start + 1) % 3);
        run(cx, window, &workspace, "IDC_PREV_DOC");
        run(cx, window, &workspace, "IDC_PREV_DOC");
        assert_eq!(active(cx, &workspace), (start + 2) % 3);
    }

    /// `TaskListDlg`: with `TaskList` on, Ctrl+Tab opens the list on the document used before
    /// this one when `MRU` is on (`NppBigSwitch.cpp:1344-1348`), a second Ctrl+Tab moves on, and
    /// picking activates the row (`TaskListDlg.cpp:194-201`).
    #[gpui::test]
    async fn the_task_list_opens_in_mru_order_and_picks(cx: &mut TestAppContext) {
        let (window, workspace) =
            window_with_files(cx, &[("a.txt", "a"), ("b.txt", "b"), ("c.txt", "c")]).await;
        // Use order: 0, then 2, then 1, so MRU lists 1, 2, 0.
        for index in [0, 2, 1] {
            window
                .update(cx, |_, window, cx| {
                    workspace.update(cx, |workspace, cx| {
                        workspace.active_pane().update(cx, |pane, cx| {
                            pane.activate_item(index, true, true, window, cx)
                        })
                    })
                })
                .expect("window");
        }
        run(cx, window, &workspace, "IDC_NEXT_DOC");
        let switcher = workspace
            .read_with(cx, |workspace, cx| {
                workspace.active_modal::<super::Switcher>(cx)
            })
            .expect("the switcher opens");
        let selected = |cx: &mut TestAppContext| {
            switcher.read_with(cx, |switcher, _| {
                switcher.rows[switcher.selected].label.clone()
            })
        };
        assert!(selected(cx).ends_with("c.txt"), "{}", selected(cx));
        run(cx, window, &workspace, "IDC_NEXT_DOC");
        assert!(selected(cx).ends_with("a.txt"), "{}", selected(cx));
        window
            .update(cx, |_, window, cx| {
                switcher.update(cx, |switcher, cx| switcher.pick(window, cx))
            })
            .expect("window");
        cx.run_until_parked();
        assert_eq!(active(cx, &workspace), 0);

        // MRU off: the tabs in order, opening past the active one.
        set(cx, "MRU", "no");
        run(cx, window, &workspace, "IDC_PREV_DOC");
        let switcher = workspace
            .read_with(cx, |workspace, cx| {
                workspace.active_modal::<super::Switcher>(cx)
            })
            .expect("the switcher opens");
        let label = switcher.read_with(cx, |switcher, _| {
            switcher.rows[switcher.selected].label.clone()
        });
        assert!(label.ends_with("c.txt"), "{label}");
    }
}
