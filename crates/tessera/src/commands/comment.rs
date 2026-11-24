//! Edit › Comment/Uncomment (`NppCommands.cpp:2201-2219`; docs/spec/03-editing.md, EDIT-CMT-1):
//! `npp_core::comment` over the document's Notepad++ view and main selection, with the comment
//! symbols of its language (`highlight::comment_symbols`), applied as one undoable edit through
//! the document registry (`Documents::apply_view_edits`).

use editor::{Editor, MultiBufferOffset};
use gpui::{App, Context, Window};
use npp_core::comment::{self, BlockMode, Selection, Symbols};
use workspace::Workspace;

/// The `IDM_*` names this module performs that act only on the editor and its open documents
/// (ADR 0021; `tessera-cli run` performs them).
pub(crate) const STAYS_IN: &[&str] = &[
    "IDM_EDIT_BLOCK_COMMENT",
    "IDM_EDIT_BLOCK_COMMENT_SET",
    "IDM_EDIT_BLOCK_UNCOMMENT",
    "IDM_EDIT_STREAM_COMMENT",
    "IDM_EDIT_STREAM_UNCOMMENT",
];

/// The commands here whose handler reaches past the editor (ADR 0021; `tessera-cli run` refuses
/// them).
pub(crate) const REACHES_OUT: &[&str] = &[];

pub(crate) fn run(
    name: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> super::Done {
    if let Some(editor) = workspace.active_item_as::<Editor>(cx) {
        perform(name, &editor, window, cx);
    }
    super::done()
}

fn perform(name: &str, editor: &gpui::Entity<Editor>, window: &mut Window, cx: &mut App) {
    let Some(buffer) = editor.read(cx).buffer().read(cx).as_singleton() else {
        return;
    };
    let Some(documents) = crate::documents::global(cx) else {
        return;
    };
    // `buf->isReadOnly()` returns before anything, the selection included (`Notepad_plus.cpp:5533`).
    let Some((Some(format), false)) = documents.format_of(&buffer, cx) else {
        return;
    };
    let Some((line, start, end, quirk)) = crate::highlight::comment_symbols(buffer.entity_id(), cx)
    else {
        return;
    };
    let symbols = Symbols {
        line: &line,
        start: &start,
        end: &end,
        quirk,
    };
    let based_on = buffer.read(cx).text_snapshot();
    let Ok(view) = npp_core::doc::view(&based_on.text(), &format) else {
        return;
    };
    let (anchor, caret) = editor.update(cx, |editor, cx| {
        let display = editor.display_snapshot(cx);
        let newest = editor.selections.newest::<MultiBufferOffset>(&display);
        (newest.tail().0, newest.head().0)
    });
    let selection = Selection {
        anchor: view.to_view(anchor),
        caret: view.to_view(caret),
    };
    let text = view.text();
    let outcome = match name {
        "IDM_EDIT_BLOCK_COMMENT" => {
            comment::block_comment(text, symbols, selection, BlockMode::Toggle)
        }
        "IDM_EDIT_BLOCK_COMMENT_SET" => {
            comment::block_comment(text, symbols, selection, BlockMode::Comment)
        }
        "IDM_EDIT_BLOCK_UNCOMMENT" => {
            comment::block_comment(text, symbols, selection, BlockMode::Uncomment)
        }
        "IDM_EDIT_STREAM_COMMENT" => comment::stream_comment(text, symbols, selection),
        _ => comment::stream_uncomment(text, symbols, selection),
    };
    let after = comment::apply(text, &outcome.edits);
    let ranges = comment::disjoint(text, &outcome.edits);
    if !ranges.is_empty() {
        let edits: Vec<_> = ranges
            .iter()
            .map(|(range, text)| (range.clone(), text.as_str()))
            .collect();
        let applied = match view.apply(&edits) {
            Ok(applied) => applied,
            Err(error) => {
                log::error!("Comment: the view edits do not apply: {error:?}");
                return;
            }
        };
        // One undo step: the registry closes the transactions on both sides.
        if let Err(refusal) = documents.apply_view_edits(&buffer, &based_on, &format, &applied, cx)
        {
            log::error!("Comment: the buffer refused the edits: {refusal:?}");
            return;
        }
    }
    // `SCI_SETSEL` drops the other selections; offsets are the edited view's.
    if let Some(selection) = outcome.selection {
        let (anchor, caret) = (
            lf_offset(&after, selection.anchor),
            lf_offset(&after, selection.caret),
        );
        editor.update(cx, |editor, cx| {
            editor.change_selections(Default::default(), window, cx, |s| {
                s.select_ranges([MultiBufferOffset(anchor)..MultiBufferOffset(caret)])
            });
        });
    }
}

/// The LF offset of `at` in `view`: every CR of a CR LF before it is one byte fewer, a caret
/// between the two being on the `\n`.
pub(super) fn lf_offset(view: &str, at: usize) -> usize {
    let bytes = view.as_bytes();
    let mut at = at.min(bytes.len());
    while at < bytes.len() && !view.is_char_boundary(at) {
        at += 1;
    }
    let pairs = (0..at)
        .filter(|&i| bytes[i] == b'\r' && bytes.get(i + 1) == Some(&b'\n'))
        .count();
    at - pairs
}

#[cfg(test)]
mod tests {
    use editor::{Editor, MultiBufferOffset};
    use gpui::{Entity, VisualTestContext};

    use crate::commands::edit::tests::send;
    use crate::highlight::tests::{file, window_with};

    fn select(editor: &Entity<Editor>, range: std::ops::Range<usize>, cx: &mut VisualTestContext) {
        editor.update_in(cx, |editor, window, cx| {
            editor.change_selections(Default::default(), window, cx, |s| {
                s.select_ranges([MultiBufferOffset(range.start)..MultiBufferOffset(range.end)])
            })
        });
    }

    fn text(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> String {
        editor.update(cx, |editor, cx| editor.text(cx))
    }

    /// Toggle Single Line Comment on a C document with CR LF breaks: langs.xml's `//` and the
    /// hard-coded space go before each line's indent, the selection's empty last line is left
    /// out (`Notepad_plus.cpp:5600-5700`); the breaks stay CR LF and one Undo takes it back.
    #[gpui::test]
    async fn toggle_comments_each_line_as_one_undo(cx: &mut gpui::TestAppContext) {
        let (_folder, path) = file("a.c", "x\r\n  y\r\n");
        let (window, workspace, editor) = window_with(path, cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        select(&editor, 0..6, cx);
        send("IDM_EDIT_BLOCK_COMMENT", &workspace, cx);
        assert_eq!(text(&editor, cx), "// x\n  // y\n");
        let (_, eol, _) = cx.update(|_, cx| {
            let buffer = editor
                .read(cx)
                .buffer()
                .read(cx)
                .as_singleton()
                .expect("a buffer");
            crate::commands::document_format(&buffer, cx)
        });
        assert_eq!(eol, npp_core::doc::Eol::Windows);
        send("IDM_EDIT_BLOCK_COMMENT", &workspace, cx);
        assert_eq!(text(&editor, cx), "x\n  y\n", "toggle uncomments");
        editor.update_in(cx, |editor, window, cx| {
            editor.undo(&editor::actions::Undo, window, cx)
        });
        assert_eq!(text(&editor, cx), "// x\n  // y\n", "one Undo per command");
    }

    /// Block Comment wraps the selection in langs.xml's `commentStart`/`commentEnd`
    /// (`doStreamComment`, `:5836-5928`) and Block Uncomment removes them with their inner
    /// spaces (`undoStreamComment`, `:9008-9217`). (`<!--` right after `>` would not be found:
    /// the symbols match only at a word start.)
    #[gpui::test]
    async fn block_comment_wraps_and_unwraps(cx: &mut gpui::TestAppContext) {
        let (_folder, path) = file("a.html", "x hi y\n");
        let (window, workspace, editor) = window_with(path, cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        select(&editor, 2..4, cx);
        send("IDM_EDIT_STREAM_COMMENT", &workspace, cx);
        assert_eq!(text(&editor, cx), "x <!-- hi --> y\n");
        send("IDM_EDIT_STREAM_UNCOMMENT", &workspace, cx);
        assert_eq!(text(&editor, cx), "x hi y\n");
    }

    #[test]
    fn lf_offset_snaps_mid_utf8_offset_to_char_boundary() {
        let view = "a\né";
        let snapped = super::lf_offset(view, 3);
        assert!(view.is_char_boundary(snapped), "offset {snapped} mid-char");
        assert_eq!(snapped, 4);
    }

    #[gpui::test]
    async fn toggle_overlapping_html_comment_and_uncomment_multibyte_do_not_panic(
        cx: &mut gpui::TestAppContext,
    ) {
        let (_folder, path) = file("a.html", "é\n<!-->");
        let (window, workspace, editor) = window_with(path, cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        let end = text(&editor, cx).len();
        select(&editor, end..end, cx);
        send("IDM_EDIT_BLOCK_COMMENT", &workspace, cx);
        assert_eq!(text(&editor, cx), "é\n<!-- <!--> -->");

        let (_folder2, path2) = file("b.c", "a\n//é");
        let (window2, workspace2, editor2) = window_with(path2, cx).await;
        let cx2 = &mut VisualTestContext::from_window(window2.into(), cx);
        select(&editor2, 0..3, cx2);
        send("IDM_EDIT_BLOCK_UNCOMMENT", &workspace2, cx2);
        assert_eq!(text(&editor2, cx2), "a\né");
    }
}
