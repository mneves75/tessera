//! The Clipboard History panel (07-panels, CH-*): the text Tessera copied, newest first
//! (`npp_core::clipboard_history`); a double click inserts an entry at the caret. The pasteboard
//! is read once after each copy Tessera performs, never in the background. Sources:
//! `clipboardHistoryPanel.cpp` (`ch:`) at v8.9.9.

use editor::{Editor, actions as editor_actions};
use gpui::{
    App, ClickEvent, Context, EventEmitter, FocusHandle, Focusable, Global, Subscription,
    WeakEntity, Window, prelude::*, px,
};
use npp_core::clipboard_history as ch;
use ui::{IconName, Label, LabelSize, prelude::*, v_flex};
use workspace::{
    Workspace,
    dock::{DockPosition, Panel, PanelEvent},
};

gpui::actions!(tessera, [ToggleClipboardHistory]);

/// The copies, kept for the app's life from the panel's first showing: Notepad++ joins the
/// clipboard chain when the panel's dialog is created (ch:317-321).
#[derive(Default)]
pub(crate) struct History {
    entries: Vec<String>,
}

impl Global for History {}

pub fn register(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    let weak = cx.entity().downgrade();
    let panel = cx.new(|cx| ClipboardHistoryPanel::new(weak, cx));
    workspace.add_panel(panel, window, cx);
    workspace.register_action(|workspace, _: &ToggleClipboardHistory, window, cx| {
        super::toggle::<ClipboardHistoryPanel>(workspace, window, cx);
    });
    // The capture phase runs before the editor writes the pasteboard, so the read waits for the
    // end of the dispatch.
    workspace.register_action_renderer(|div, _, _, _| {
        div.capture_action(|_: &editor_actions::Copy, window, cx| record_after(window, cx))
            .capture_action(|_: &editor_actions::Cut, window, cx| record_after(window, cx))
            .capture_action(|_: &editor_actions::CopyAndTrim, window, cx| record_after(window, cx))
    });
}

fn record_after(window: &mut Window, cx: &mut App) {
    if cx.has_global::<History>() {
        window.defer(cx, |_, cx| record_clipboard(cx));
    }
}

/// Adds the pasteboard's text to the history (CH-ADD-1, WM_DRAWCLIPBOARD at ch:342-354). Called
/// only right after Tessera wrote the pasteboard; does nothing before the panel was first shown.
pub(crate) fn record_clipboard(cx: &mut App) {
    if !cx.has_global::<History>() {
        return;
    }
    let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
        return;
    };
    cx.update_global::<History, _>(|history, _| ch::add(&mut history.entries, &text));
}

pub struct ClipboardHistoryPanel {
    workspace: WeakEntity<Workspace>,
    focus: FocusHandle,
    selected: Option<usize>,
    position: DockPosition,
    _history: Subscription,
}

impl ClipboardHistoryPanel {
    fn new(workspace: WeakEntity<Workspace>, cx: &mut Context<Self>) -> Self {
        Self {
            workspace,
            focus: cx.focus_handle(),
            selected: None,
            position: DockPosition::Right,
            _history: cx.observe_global::<History>(|_, cx| cx.notify()),
        }
    }

    fn entries(cx: &App) -> &[String] {
        cx.try_global::<History>()
            .map_or(&[], |history| history.entries.as_slice())
    }

    /// A double click replaces the active document's selection with entry `ix` and gives the
    /// document focus (`onDoubleClick`, ch:254-311). The insert is an edit, so undo and the save
    /// path stay the editor's.
    fn insert(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = Self::entries(cx).get(ix).cloned() else {
            return;
        };
        let Some(editor) = self
            .workspace
            .upgrade()
            .and_then(|workspace| workspace.read(cx).active_item_as::<Editor>(cx))
        else {
            return;
        };
        editor.update(cx, |editor, cx| editor.insert(&text, window, cx));
        window.focus(&editor.focus_handle(cx), cx);
    }
}

impl EventEmitter<PanelEvent> for ClipboardHistoryPanel {}

impl Focusable for ClipboardHistoryPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ClipboardHistoryPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let selected = cx.theme().colors().element_selected;
        let labels: Vec<String> = Self::entries(cx).iter().map(|e| ch::label(e)).collect();
        v_flex()
            .key_context("ClipboardHistory")
            .track_focus(&self.focus)
            .size_full()
            .p_2()
            .child(
                v_flex()
                    .id("ch-rows")
                    .flex_1()
                    .overflow_y_scroll()
                    .children(labels.into_iter().enumerate().map(|(ix, label)| {
                        div()
                            .id(("ch-row", ix))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .when(self.selected == Some(ix), |this| this.bg(selected))
                            .child(Label::new(label).size(LabelSize::Small).truncate())
                            .on_click(cx.listener(move |panel, event: &ClickEvent, window, cx| {
                                panel.selected = Some(ix);
                                if event.click_count() == 2 {
                                    panel.insert(ix, window, cx);
                                }
                                cx.notify();
                            }))
                    })),
            )
    }
}

impl Panel for ClipboardHistoryPanel {
    fn persistent_name() -> &'static str {
        "ClipboardHistory"
    }

    fn panel_key() -> &'static str {
        "ClipboardHistory"
    }

    fn position(&self, _window: &Window, _cx: &App) -> DockPosition {
        self.position
    }

    fn position_is_valid(&self, position: DockPosition) -> bool {
        matches!(position, DockPosition::Left | DockPosition::Right)
    }

    fn set_position(&mut self, position: DockPosition, _: &mut Window, cx: &mut Context<Self>) {
        self.position = position;
        cx.notify();
    }

    fn default_size(&self, _window: &Window, _cx: &App) -> gpui::Pixels {
        px(240.)
    }

    fn icon(&self, _window: &Window, _cx: &App) -> Option<IconName> {
        Some(IconName::Copy)
    }

    fn icon_tooltip(&self, _window: &Window, _cx: &App) -> Option<&'static str> {
        Some("Clipboard History")
    }

    fn toggle_action(&self) -> Box<dyn gpui::Action> {
        Box::new(ToggleClipboardHistory)
    }

    fn activation_priority(&self) -> u32 {
        15
    }

    fn set_active(&mut self, active: bool, _window: &mut Window, cx: &mut Context<Self>) {
        if active && !cx.has_global::<History>() {
            cx.set_global(History::default());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::command;
    use super::*;

    fn history(cx: &mut gpui::VisualTestContext) -> Vec<String> {
        cx.update(|_, cx| ClipboardHistoryPanel::entries(cx).to_vec())
    }

    /// CH-PANEL-1, CH-ADD-1, CH-INS-1: copies before the panel's first showing are not kept;
    /// after it, each copy goes on top once; inserting an entry replaces the selection; the
    /// command hides the panel.
    #[gpui::test]
    async fn clipboard_history_keeps_copies_and_inserts_them(cx: &mut gpui::TestAppContext) {
        let app_state = crate::tests::real_app_state(cx);
        let folder = tempfile::tempdir().expect("temporary folder");
        let file = folder
            .path()
            .canonicalize()
            .expect("canonical")
            .join("a.txt");
        std::fs::write(&file, "alpha beta\n").expect("write");
        cx.update(|cx| crate::open_in_new_window(vec![file.clone()], app_state, cx))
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
        let editor = editor.expect("a.txt is open");
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        let copy = |range: std::ops::Range<usize>, cx: &mut gpui::VisualTestContext| {
            editor.update_in(cx, |editor, window, cx| {
                editor.change_selections(Default::default(), window, cx, |s| {
                    s.select_ranges([editor::MultiBufferOffset(range.start)
                        ..editor::MultiBufferOffset(range.end)])
                });
                window.focus(&editor.focus_handle(cx), cx);
            });
            cx.dispatch_action(editor_actions::Copy);
            cx.run_until_parked();
        };

        copy(0..5, cx);
        assert!(history(cx).is_empty(), "not kept before the first showing");

        let id = command("IDM_EDIT_CLIPBOARDHISTORY_PANEL");
        assert_eq!(crate::menus::coverage(id), crate::menus::Coverage::Tessera);
        cx.update(|window, cx| {
            window.dispatch_action(Box::new(crate::menus::NppCommand { id }), cx)
        });
        cx.run_until_parked();
        assert!(workspace.read_with(cx, super::super::is_shown::<ClipboardHistoryPanel>));

        copy(0..5, cx);
        copy(6..10, cx);
        copy(0..5, cx);
        assert_eq!(history(cx), ["alpha", "beta"]);

        // Insert "beta" over the selected "alpha".
        let panel = workspace
            .read_with(cx, |w, cx| w.panel::<ClipboardHistoryPanel>(cx))
            .expect("the panel is registered");
        editor.update_in(cx, |editor, window, cx| {
            editor.change_selections(Default::default(), window, cx, |s| {
                s.select_ranges([editor::MultiBufferOffset(0)..editor::MultiBufferOffset(5)])
            });
        });
        panel.update_in(cx, |panel, window, cx| panel.insert(1, window, cx));
        cx.run_until_parked();
        assert_eq!(
            editor.read_with(cx, |editor, cx| editor.text(cx)),
            "beta beta\n"
        );

        cx.update(|window, cx| {
            window.dispatch_action(Box::new(crate::menus::NppCommand { id }), cx)
        });
        cx.run_until_parked();
        assert!(!workspace.read_with(cx, super::super::is_shown::<ClipboardHistoryPanel>));
    }
}
