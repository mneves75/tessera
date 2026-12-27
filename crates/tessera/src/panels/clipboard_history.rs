//! The Clipboard History panel (07-panels, CH-*): the text Tessera copied, newest first
//! (`npp_core::clipboard_history`); a double click inserts an entry at the caret. The pasteboard
//! is read once, right after each copy Tessera performs, never in the background. Sources:
//! `clipboardHistoryPanel.cpp` (`ch:`) at v8.9.9.

use editor::{Editor, actions as editor_actions};
use std::cell::Cell;

use gpui::{
    Action, App, ClickEvent, ClipboardItem, Context, EventEmitter, FocusHandle, Focusable, Global,
    Subscription, WeakEntity, Window, prelude::*, px,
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
    workspace.register_action_renderer(|div, _, _, _| {
        div.capture_action(|action: &editor_actions::Copy, window, cx| {
            copy_then_record(action, window, cx)
        })
        .capture_action(|action: &editor_actions::Cut, window, cx| {
            copy_then_record(action, window, cx)
        })
        .capture_action(|action: &editor_actions::CopyAndTrim, window, cx| {
            copy_then_record(action, window, cx)
        })
    });
}

thread_local! {
    /// Set while `copy_then_record` hands its action on, so the second capture lets it pass.
    static HANDING_ON: Cell<bool> = const { Cell::new(false) };
}

struct HandingOnGuard;

impl HandingOnGuard {
    fn enter() -> Option<Self> {
        if HANDING_ON.get() {
            return None;
        }
        HANDING_ON.set(true);
        Some(Self)
    }
}

impl Drop for HandingOnGuard {
    fn drop(&mut self) {
        HANDING_ON.set(false);
    }
}

/// The capture phase runs before the editor writes the pasteboard. This takes the action, hands
/// it to the focused element itself (where Zed's editor writes) and reads the pasteboard as soon
/// as that dispatch returns, in the same turn, so nothing queued after the copy is read
/// (CH-ADD-2).
fn copy_then_record(action: &dyn Action, window: &mut Window, cx: &mut App) {
    if !cx.has_global::<History>() {
        return;
    }
    let Some(focused) = window.focused(cx) else {
        return;
    };
    let Some(_guard) = HandingOnGuard::enter() else {
        return;
    };
    let before = pasteboard_stamp(cx);
    focused.dispatch_action(action, window, cx);
    drop(_guard);
    cx.stop_propagation();
    record_if_written(before, cx);
}

/// Writes `item` to the pasteboard and records it, as a copy Tessera performs (the AI panel's
/// Copy).
pub(crate) fn copy(item: ClipboardItem, cx: &mut App) {
    let before = pasteboard_stamp(cx);
    cx.write_to_clipboard(item);
    record_if_written(before, cx);
}

/// Adds the pasteboard's text to the history (CH-ADD-1, WM_DRAWCLIPBOARD at ch:342-354), only
/// when Tessera's one write is the only change since `before` and nothing changes it while it
/// is read (CH-ADD-2): a command that wrote nothing, such as Cut in a read-only document, and a
/// copy another app made around Tessera's are never read. Does nothing before the panel was
/// first shown.
fn record_if_written(before: Stamp, cx: &mut App) {
    if !cx.has_global::<History>() {
        return;
    }
    let after = pasteboard_stamp(cx);
    if !written_once(&before, &after) {
        return;
    }
    let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
        return;
    };
    if pasteboard_stamp(cx) != after {
        return;
    }
    cx.update_global::<History, _>(|history, _| ch::add(&mut history.entries, &text));
}

/// What tells one pasteboard state from the next without reading its contents.
#[cfg(not(test))]
type Stamp = isize;

/// Whether exactly one write happened between the stamps: GPUI's macOS text write clears the
/// pasteboard once (`clearContents`), which raises `changeCount` by one.
#[cfg(not(test))]
fn written_once(before: &Stamp, after: &Stamp) -> bool {
    pasteboard::written_once(*before, *after)
}

/// The general pasteboard's `changeCount`, which every write raises, whoever writes.
#[cfg(not(test))]
fn pasteboard_stamp(_cx: &App) -> Stamp {
    // SAFETY: `+[NSPasteboard generalPasteboard]` takes no argument and returns the shared
    // pasteboard, which lives as long as the app; this runs on the main thread, where actions
    // are dispatched.
    let pasteboard: *mut objc2::runtime::AnyObject =
        unsafe { objc2::msg_send![objc2::class!(NSPasteboard), generalPasteboard] };
    pasteboard::change_count(pasteboard)
}

/// GPUI's test platform keeps its own clipboard, which `changeCount` does not see; only Tessera
/// writes it, so its text stands for the count.
#[cfg(test)]
type Stamp = Option<String>;

#[cfg(test)]
fn pasteboard_stamp(cx: &App) -> Stamp {
    cx.read_from_clipboard().and_then(|item| item.text())
}

#[cfg(test)]
fn written_once(before: &Stamp, after: &Stamp) -> bool {
    before != after
}

mod pasteboard {
    use objc2::runtime::AnyObject;

    /// `-[NSPasteboard changeCount]` of `pasteboard`, a live `NSPasteboard`.
    pub(super) fn change_count(pasteboard: *mut AnyObject) -> isize {
        if pasteboard.is_null() {
            return 0;
        }
        // SAFETY: `pasteboard` is a non-null NSPasteboard; `changeCount` returns an NSInteger.
        unsafe { objc2::msg_send![pasteboard, changeCount] }
    }

    /// Whether `after` is one write past `before`.
    #[cfg_attr(test, allow(dead_code))]
    pub(super) fn written_once(before: isize, after: isize) -> bool {
        after == before.wrapping_add(1)
    }

    #[cfg(test)]
    mod tests {
        use objc2::runtime::AnyObject;
        use objc2::{class, msg_send};

        /// A write as GPUI makes it (`clearContents`, then `setString` or `setData` for each
        /// type) raises the count by exactly one, and reading it reads no contents; a second
        /// writer raises it again. A uniquely named pasteboard keeps the user's clipboard
        /// untouched.
        #[test]
        fn a_write_raises_the_change_count() {
            // SAFETY: AppKit's NSPasteboard and NSString class methods with their documented
            // signatures; the unique pasteboard is released before returning.
            unsafe {
                let pasteboard: *mut AnyObject =
                    msg_send![class!(NSPasteboard), pasteboardWithUniqueName];
                let before = super::change_count(pasteboard);
                let _: isize = msg_send![pasteboard, clearContents];
                let text: *mut AnyObject =
                    msg_send![class!(NSString), stringWithUTF8String: c"copied".as_ptr()];
                let kind: *mut AnyObject = msg_send![
                    class!(NSString),
                    stringWithUTF8String: c"public.utf8-plain-text".as_ptr()
                ];
                let written: bool = msg_send![pasteboard, setString: text, forType: kind];
                assert!(written);
                let written: bool = msg_send![pasteboard, setString: text, forType: kind];
                assert!(written);
                let after = super::change_count(pasteboard);
                assert!(super::written_once(before, after), "{before} then {after}");
                let _: isize = msg_send![pasteboard, clearContents];
                assert!(!super::written_once(
                    before,
                    super::change_count(pasteboard)
                ));
                let _: () = msg_send![pasteboard, releaseGlobally];
            }
        }
    }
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
    use gpui::Entity;

    fn history(cx: &mut gpui::VisualTestContext) -> Vec<String> {
        cx.update(|_, cx| ClipboardHistoryPanel::entries(cx).to_vec())
    }

    /// Opens `a.txt` holding `text` in a new window and waits for its editor.
    async fn open_text(
        cx: &mut gpui::TestAppContext,
        text: &str,
    ) -> (
        tempfile::TempDir,
        Entity<Workspace>,
        Entity<Editor>,
        gpui::VisualTestContext,
    ) {
        let app_state = crate::tests::real_app_state(cx);
        let folder = tempfile::tempdir().expect("temporary folder");
        let file = folder
            .path()
            .canonicalize()
            .expect("canonical")
            .join("a.txt");
        std::fs::write(&file, text).expect("write");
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
        let cx = gpui::VisualTestContext::from_window(window.into(), cx);
        (folder, workspace, editor, cx)
    }

    fn select(
        editor: &Entity<Editor>,
        range: std::ops::Range<usize>,
        cx: &mut gpui::VisualTestContext,
    ) {
        editor.update_in(cx, |editor, window, cx| {
            editor.change_selections(Default::default(), window, cx, |s| {
                s.select_ranges([
                    editor::MultiBufferOffset(range.start)..editor::MultiBufferOffset(range.end)
                ])
            });
            window.focus(&editor.focus_handle(cx), cx);
        });
    }

    fn toggle_panel(cx: &mut gpui::VisualTestContext) {
        let id = command("IDM_EDIT_CLIPBOARDHISTORY_PANEL");
        cx.update(|window, cx| {
            window.dispatch_action(Box::new(crate::menus::NppCommand { id }), cx)
        });
        cx.run_until_parked();
    }

    /// CH-ADD-2: a Cut that writes nothing (a read-only document) records nothing, so another
    /// app's text on the pasteboard is never listed.
    #[gpui::test]
    async fn a_command_that_writes_nothing_records_nothing(cx: &mut gpui::TestAppContext) {
        let (_folder, _workspace, editor, mut cx) = open_text(cx, "alpha beta\n").await;
        let cx = &mut cx;
        toggle_panel(cx);
        cx.update(|_, cx| {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string("other app".into()))
        });
        editor.update(cx, |editor, _| editor.set_read_only(true));
        select(&editor, 0..5, cx);
        cx.dispatch_action(editor_actions::Cut);
        cx.run_until_parked();
        assert_eq!(
            cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text())),
            Some("other app".to_string()),
            "the read-only Cut wrote nothing"
        );
        assert!(history(cx).is_empty(), "another app's text is not listed");
    }

    /// CH-ADD-2: the pasteboard is read in the copy's own dispatch, so a write queued right
    /// after it (another source) is never what gets recorded.
    #[gpui::test]
    async fn a_write_after_the_copy_is_not_recorded(cx: &mut gpui::TestAppContext) {
        let (_folder, _workspace, editor, mut cx) = open_text(cx, "alpha beta\n").await;
        let cx = &mut cx;
        toggle_panel(cx);
        select(&editor, 0..5, cx);
        cx.update(|window, cx| {
            window.dispatch_action(Box::new(editor_actions::Copy), cx);
            cx.defer(|cx| {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string("other app".into()))
            });
        });
        cx.run_until_parked();
        assert_eq!(history(cx), ["alpha"]);
    }

    /// CH-PANEL-1, CH-ADD-1, CH-INS-1: copies before the panel's first showing are not kept;
    /// after it, each copy goes on top once; inserting an entry replaces the selection; the
    /// command hides the panel.
    #[gpui::test]
    async fn clipboard_history_keeps_copies_and_inserts_them(cx: &mut gpui::TestAppContext) {
        let (_folder, workspace, editor, mut cx) = open_text(cx, "alpha beta\n").await;
        let cx = &mut cx;
        let copy = |range: std::ops::Range<usize>, cx: &mut gpui::VisualTestContext| {
            select(&editor, range, cx);
            cx.dispatch_action(editor_actions::Copy);
            cx.run_until_parked();
        };

        copy(0..5, cx);
        assert!(history(cx).is_empty(), "not kept before the first showing");

        let id = command("IDM_EDIT_CLIPBOARDHISTORY_PANEL");
        assert_eq!(crate::menus::coverage(id), crate::menus::Coverage::Tessera);
        toggle_panel(cx);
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

        toggle_panel(cx);
        assert!(!workspace.read_with(cx, super::super::is_shown::<ClipboardHistoryPanel>));
    }

    #[test]
    fn handing_on_guard_resets_on_panic() {
        let panicked = std::panic::catch_unwind(|| {
            let _guard = super::HandingOnGuard::enter().expect("enters");
            assert!(super::HANDING_ON.get());
            panic!("simulated dispatch panic");
        });
        assert!(panicked.is_err());
        assert!(
            !super::HANDING_ON.get(),
            "HANDING_ON must reset on panic so clipboard capture stays active"
        );
    }
}
