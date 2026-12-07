//! Shared Clipboard History panel (plan R5 / U15, KTD10): tracks copies performed inside the
//! app using `npp_core::clipboard_history` and inserts any past entry at the active editor's caret.
//! Cross-platform: uses GPUI clipboard hooks with no AppKit dependency.

use std::cell::Cell;

use editor::{Editor, actions as editor_actions};
use gpui::{
    Action, App, Context, EventEmitter, FocusHandle, Focusable, Global, WeakEntity, Window,
    actions, px,
};
use npp_core::clipboard_history as ch;
use theme::ActiveTheme as _;
use ui::{Button, ButtonStyle, Color, IconName, Label, LabelSize, h_flex, prelude::*, v_flex};
use workspace::{
    Workspace,
    dock::{DockPosition, Panel, PanelEvent},
};

actions!(tessera_features, [ToggleClipboardHistory]);

/// Copies recorded in this app session, newest first.
#[derive(Default)]
pub struct History {
    entries: Vec<String>,
}

impl Global for History {}

impl History {
    pub fn record(&mut self, text: &str) {
        if !text.is_empty() {
            ch::add(&mut self.entries, text);
        }
    }

    pub fn entries(&self) -> &[String] {
        &self.entries
    }
}

thread_local! {
    static REENTRANT_COPY: Cell<bool> = const { Cell::new(false) };
}

struct ReentrantCopyGuard;

impl Drop for ReentrantCopyGuard {
    fn drop(&mut self) {
        REENTRANT_COPY.set(false);
    }
}

/// Registers the shared Clipboard History panel and copy/cut capture hooks on `workspace`.
pub fn register(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    if !cx.has_global::<History>() {
        cx.set_global(History::default());
    }
    let weak = cx.entity().downgrade();
    let panel = cx.new(|cx| ClipboardHistoryPanel::new(weak, cx));
    workspace.add_panel(panel, window, cx);
    workspace.register_action(|workspace, _: &ToggleClipboardHistory, window, cx| {
        workspace.toggle_panel_focus::<ClipboardHistoryPanel>(window, cx);
    });
    workspace.register_action_renderer(|div, _, _, _| {
        div.capture_action(|action: &editor_actions::Copy, window, cx| {
            capture_copy(action, window, cx);
        })
        .capture_action(|action: &editor_actions::Cut, window, cx| {
            capture_copy(action, window, cx);
        })
        .capture_action(|action: &editor_actions::CopyAndTrim, window, cx| {
            capture_copy(action, window, cx);
        })
    });
}

fn capture_copy(action: &dyn Action, window: &mut Window, cx: &mut App) {
    if REENTRANT_COPY.get() || !cx.has_global::<History>() {
        return;
    }
    let Some(focused) = window.focused(cx) else {
        return;
    };
    // GPUI exposes no pasteboard change count. Zed's Copy and Cut write a fresh item with the
    // selections' metadata, so an item equal to the one before means the action wrote nothing
    // (a Cut a read-only editor refused) and the text there is not this app's copy.
    let before = cx.read_from_clipboard();
    REENTRANT_COPY.set(true);
    let guard = ReentrantCopyGuard;
    focused.dispatch_action(action, window, cx);
    drop(guard);
    cx.stop_propagation();
    let after = cx.read_from_clipboard();
    if after != before
        && let Some(text) = after.and_then(|item| item.text())
    {
        cx.update_global::<History, _>(|history, _| history.record(&text));
    }
}

pub struct ClipboardHistoryPanel {
    workspace: WeakEntity<Workspace>,
    focus: FocusHandle,
    position: DockPosition,
}

impl EventEmitter<PanelEvent> for ClipboardHistoryPanel {}

impl Focusable for ClipboardHistoryPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ClipboardHistoryPanel {
    pub fn new(workspace: WeakEntity<Workspace>, cx: &mut Context<Self>) -> Self {
        Self {
            workspace,
            focus: cx.focus_handle(),
            position: DockPosition::Right,
        }
    }

    pub fn insert_entry(&self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = cx
            .try_global::<History>()
            .and_then(|h| h.entries().get(index).cloned())
        else {
            return;
        };
        if let Some(workspace) = self.workspace.upgrade() {
            let editor = workspace.read(cx).active_item_as::<Editor>(cx);
            if let Some(editor) = editor {
                editor.update(cx, |editor, cx| {
                    editor.insert(&text, window, cx);
                });
            }
        }
    }
}

impl Render for ClipboardHistoryPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors();
        let entries: Vec<String> = cx
            .try_global::<History>()
            .map(|h| h.entries().to_vec())
            .unwrap_or_default();

        let body = if entries.is_empty() {
            Label::new("Nenhuma cópia nesta sessão.")
                .color(Color::Muted)
                .into_any_element()
        } else {
            let mut list = v_flex()
                .id("clipboard-history-list")
                .gap_1()
                .flex_1()
                .overflow_y_scroll();
            for (ix, entry) in entries.iter().enumerate() {
                let preview = ch::label(entry).replace('\n', " ↵ ");
                list = list.child(
                    h_flex()
                        .id(("clip-entry", ix))
                        .justify_between()
                        .gap_2()
                        .px_2()
                        .py_1()
                        .rounded_sm()
                        .border_1()
                        .border_color(colors.border_variant)
                        .child(Label::new(preview).truncate())
                        .child(
                            Button::new(("clip-insert", ix), "Inserir")
                                .style(ButtonStyle::Subtle)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.insert_entry(ix, window, cx);
                                })),
                        ),
                );
            }
            list.into_any_element()
        };

        v_flex()
            .id("clipboard-history-panel")
            .track_focus(&self.focus)
            .size_full()
            .p_3()
            .gap_2()
            .bg(colors.panel_background)
            .child(Label::new("Histórico de cópias").size(LabelSize::Large))
            .child(body)
    }
}

impl Panel for ClipboardHistoryPanel {
    fn persistent_name() -> &'static str {
        "Histórico de cópias"
    }

    fn panel_key() -> &'static str {
        "clipboard_history_shared"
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

    fn default_size(&self, _window: &Window, _cx: &App) -> Pixels {
        px(260.0)
    }

    fn icon(&self, _window: &Window, _cx: &App) -> Option<IconName> {
        Some(IconName::Copy)
    }

    fn icon_tooltip(&self, _window: &Window, _cx: &App) -> Option<&'static str> {
        Some("Histórico de cópias")
    }

    fn toggle_action(&self) -> Box<dyn Action> {
        Box::new(ToggleClipboardHistory)
    }

    fn activation_priority(&self) -> u32 {
        4
    }
}

#[cfg(test)]
#[allow(
    clippy::single_range_in_vec_init,
    reason = "a one-range slice selects exactly that range"
)]
mod tests {
    use super::*;

    #[test]
    fn history_keeps_newest_first_and_ignores_empty() {
        let mut h = History::default();
        h.record("");
        h.record("um");
        h.record("dois");
        h.record("um");
        assert_eq!(h.entries(), ["um", "dois"]);
    }

    /// A Cut the read-only editor refuses leaves another app's text on the pasteboard, which
    /// history must not take in; a Copy that writes is still recorded.
    #[gpui::test]
    fn a_cut_that_writes_nothing_records_nothing(cx: &mut gpui::TestAppContext) {
        let (editor, cx) = crate::test_support::editor_with("nota", cx);
        crate::test_support::select(&editor, &[0..4], cx);
        cx.update(|window, cx| {
            let mut history = History::default();
            history.record("anterior");
            cx.set_global(history);
            editor.update(cx, |editor, _| editor.set_read_only(true));
            window.focus(&editor.focus_handle(cx), cx);
        });
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("de outro app".into()));

        cx.update(|window, cx| capture_copy(&editor_actions::Cut, window, cx));
        assert_eq!(
            cx.read_from_clipboard().and_then(|i| i.text()).as_deref(),
            Some("de outro app")
        );
        assert_eq!(
            cx.update(|_, cx| cx.global::<History>().entries().to_vec()),
            ["anterior"]
        );

        cx.update(|window, cx| capture_copy(&editor_actions::Copy, window, cx));
        assert_eq!(
            cx.update(|_, cx| cx.global::<History>().entries().to_vec()),
            ["nota", "anterior"]
        );
    }
}
