//! Cut and Copy with no selection (EDIT-LINECOPY-1): Notepad++ takes the caret's line, as Zed
//! does, while `config.xml`'s `ScintillaPrimaryView lineCopyCutWithoutSelection` is `yes`, its
//! default (`Parameters.h:964`); with `no` they do nothing (`NppCommands.cpp:495-529`).

use editor::{Editor, MultiBufferOffset, actions};
use gpui::{App, WeakEntity, Window};

/// Listeners on `editor`'s Cut and Copy that run before Zed's and stop them when the setting is
/// off and nothing is selected.
pub(crate) fn guard(editor: &mut Editor, weak: WeakEntity<Editor>) {
    let cut = weak.clone();
    editor
        .register_action(move |_: &actions::Cut, window, cx| pass(&cut, window, cx))
        .detach();
    editor
        .register_action(move |_: &actions::Copy, window, cx| pass(&weak, window, cx))
        .detach();
}

fn pass(editor: &WeakEntity<Editor>, _: &mut Window, cx: &mut App) {
    let line = cx
        .try_global::<crate::preferences::Preferences>()
        .and_then(|p| {
            p.config
                .value("ScintillaPrimaryView", Some("lineCopyCutWithoutSelection"))
        })
        != Some("no");
    let nothing_selected = editor.upgrade().is_some_and(|editor| {
        editor.update(cx, |editor, cx| {
            let snapshot = editor.display_snapshot(cx);
            !editor.selections.line_mode()
                && editor
                    .selections
                    .all::<MultiBufferOffset>(&snapshot)
                    .iter()
                    .all(|selection| selection.is_empty())
        })
    });
    if line || !nothing_selected {
        cx.propagate();
    }
}

#[cfg(test)]
mod tests {
    use editor::MultiBufferOffset;
    use gpui::{Focusable as _, TestAppContext, VisualTestContext};

    use crate::highlight::tests::{file, window_with};

    /// `lineCopyCutWithoutSelection="no"`: Cut with nothing selected does nothing; at the
    /// default it cuts the caret's line with its EOL (`NppCommands.cpp:495-512`).
    #[gpui::test]
    async fn cut_without_a_selection_follows_config_xml(cx: &mut TestAppContext) {
        let (_folder, path) = file("x.txt", "ab\ncd\n");
        let (window, _, editor) = window_with(path, cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        editor.update_in(cx, |editor, window, cx| {
            let start = MultiBufferOffset(0);
            editor.change_selections(Default::default(), window, cx, |s| {
                s.select_ranges([start..start])
            });
            window.focus(&editor.focus_handle(cx), cx);
        });
        cx.update(|_, cx| {
            cx.global_mut::<crate::preferences::Preferences>().change(
                "ScintillaPrimaryView",
                Some("lineCopyCutWithoutSelection"),
                "no",
            )
        });
        let text = |cx: &mut VisualTestContext| editor.read_with(cx, |editor, cx| editor.text(cx));
        cx.dispatch_action(editor::actions::Cut);
        cx.run_until_parked();
        assert_eq!(text(cx), "ab\ncd\n", "off: nothing selected, nothing cut");
        cx.update(|_, cx| {
            cx.global_mut::<crate::preferences::Preferences>().change(
                "ScintillaPrimaryView",
                Some("lineCopyCutWithoutSelection"),
                "yes",
            )
        });
        cx.dispatch_action(editor::actions::Cut);
        cx.run_until_parked();
        assert_eq!(text(cx), "cd\n", "on: the line and its EOL");
    }
}
