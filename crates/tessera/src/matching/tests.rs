use std::ops::Range;

use editor::{Editor, HighlightKey, MultiBufferOffset, ToOffset as _};
use gpui::{Entity, HighlightStyle, TestAppContext, WindowHandle};
use workspace::MultiWorkspace;

use crate::find::tests::{command, select, selection, send};
use crate::highlight::tests::{file, window_with};

async fn editing(
    name: &str,
    text: &str,
    cx: &mut TestAppContext,
) -> (
    tempfile::TempDir,
    WindowHandle<MultiWorkspace>,
    Entity<Editor>,
) {
    let (folder, path) = file(name, text);
    let (window, _, editor) = window_with(path, cx).await;
    cx.run_until_parked();
    (folder, window, editor)
}

/// What brace matching paints: its style and the buffer ranges.
fn lit(
    editor: &Entity<Editor>,
    cx: &mut TestAppContext,
) -> Option<(HighlightStyle, Vec<Range<usize>>)> {
    editor.update(cx, |editor, cx| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let (style, ranges) = editor.text_highlights(HighlightKey::MatchingBracket, cx)?;
        let ranges = ranges
            .iter()
            .map(|range| {
                let start: MultiBufferOffset = range.start.to_offset(&snapshot);
                let end: MultiBufferOffset = range.end.to_offset(&snapshot);
                start.0..end.0
            })
            .collect();
        Some((style, ranges))
    })
}

fn caret(
    window: WindowHandle<MultiWorkspace>,
    editor: &Entity<Editor>,
    at: usize,
    cx: &mut TestAppContext,
) {
    select(window, editor, at..at, cx);
    cx.run_until_parked();
}

/// EDIT-BRACE-1 (`braceMatch`, `Notepad_plus.cpp:3218-3250`): the brace before the caret wins
/// over the one after it and lights with its match in style 34; a lone brace lights alone in
/// style 35; no brace lights nothing. Zed's enclosing-pair highlight paints nothing: with the
/// caret inside `(b)` away from its braces, nothing is lit.
#[gpui::test]
async fn the_brace_at_the_caret_lights_with_its_match(cx: &mut TestAppContext) {
    let (_folder, window, editor) = editing("a.txt", "a(bb)(c) {\n", cx).await;
    caret(window, &editor, 5, cx);
    let (light, ranges) = lit(&editor, cx).expect("a pair");
    assert_eq!(ranges, [1..2, 4..5], "`)` before the caret, not `(` after");
    caret(window, &editor, 1, cx);
    assert_eq!(lit(&editor, cx).expect("a pair").1, [1..2, 4..5]);
    caret(window, &editor, 10, cx);
    let (bad, ranges) = lit(&editor, cx).expect("a lone brace");
    assert_eq!(ranges, std::slice::from_ref(&(9..10)));
    assert_ne!(bad, light, "styles 34 and 35 differ");
    caret(window, &editor, 0, cx);
    assert!(
        lit(&editor, cx).is_none_or(|(_, ranges)| ranges.is_empty()),
        "no brace"
    );
    // Zed would light the enclosing `(` `)` here.
    caret(window, &editor, 3, cx);
    assert!(lit(&editor, cx).is_none_or(|(_, ranges)| ranges.is_empty()));
}

/// `Document.cxx:3080`: in C, a `)` inside a string is not the match.
#[gpui::test]
async fn a_brace_of_another_style_is_skipped(cx: &mut TestAppContext) {
    let text = "int f(\")\");\n";
    let (_folder, window, editor) = editing("a.c", text, cx).await;
    caret(window, &editor, 6, cx);
    assert_eq!(lit(&editor, cx).expect("a pair").1, [5..6, 9..10]);
}

/// Go to Matching Brace moves the caret to the match of the brace beside the caret, and Select
/// All Between Matching Braces selects both braces and what lies between
/// (`NppCommands.cpp:1943-1962`): not Zed's enclosing pair.
#[gpui::test]
async fn the_commands_take_the_brace_beside_the_caret(cx: &mut TestAppContext) {
    let (_folder, window, editor) = editing("a.txt", "(a [b] c)\n", cx).await;
    caret(window, &editor, 3, cx);
    send(window, command("IDM_SEARCH_GOTOMATCHINGBRACE"), cx);
    assert_eq!(
        selection(&editor, cx),
        5..5,
        "the `[` after the caret, to its `]`"
    );
    send(window, command("IDM_SEARCH_GOTOMATCHINGBRACE"), cx);
    assert_eq!(
        selection(&editor, cx),
        3..3,
        "`b` before the caret, so the `]` after it"
    );
    caret(window, &editor, 6, cx);
    send(window, command("IDM_SEARCH_GOTOMATCHINGBRACE"), cx);
    assert_eq!(
        selection(&editor, cx),
        3..3,
        "the `]` before the caret, to its `[`"
    );
    send(window, command("IDM_SEARCH_SELECTMATCHINGBRACES"), cx);
    assert_eq!(selection(&editor, cx), 3..6);
    caret(window, &editor, 2, cx);
    send(window, command("IDM_SEARCH_SELECTMATCHINGBRACES"), cx);
    assert_eq!(
        selection(&editor, cx),
        2..2,
        "no brace beside the caret: nothing"
    );
}

/// The ranges painted in `colour`, as buffer offsets.
fn painted(
    window: WindowHandle<MultiWorkspace>,
    editor: &Entity<Editor>,
    colour: gpui::Hsla,
    cx: &mut TestAppContext,
) -> Vec<Range<usize>> {
    window
        .update(cx, |_, window, cx| {
            editor.update(cx, |editor, cx| {
                let snapshot = editor.display_snapshot(cx);
                editor
                    .all_text_background_highlights(window, cx)
                    .into_iter()
                    .filter(|(_, painted)| *painted == colour)
                    .map(|(range, _)| {
                        let start = range.start.to_offset(&snapshot, text::Bias::Left).0;
                        let end = range.end.to_offset(&snapshot, text::Bias::Left).0;
                        start..end
                    })
                    .collect()
            })
        })
        .expect("window")
}

/// EDIT-TAG-1 (`NppNotification.cpp:471-475`): in HTML the tag at the caret and its match paint
/// in indicator 27, its attributes in 26; not in a text file; `TagAttrHighLight` off drops the
/// attributes and `TagsMatchHighLight` off clears both.
#[gpui::test]
async fn the_tag_at_the_caret_lights_with_its_match(cx: &mut TestAppContext) {
    let text = "<p id=\"a\">x</p>\n";
    let (_folder, window, editor) = editing("a.html", text, cx).await;
    let [tag, attribute] = cx.update(|cx| super::tag_colours(cx));
    caret(window, &editor, 1, cx);
    assert_eq!(painted(window, &editor, tag, cx), [0..2, 9..10, 11..15]);
    assert_eq!(
        painted(window, &editor, attribute, cx),
        std::slice::from_ref(&(3..9))
    );
    let set = |attr: Option<&str>, raw: &str, cx: &mut TestAppContext| {
        cx.update(|cx| {
            let preferences = cx.global_mut::<crate::preferences::Preferences>();
            assert!(preferences.change("TagsMatchHighLight", attr, raw));
            crate::preferences::apply(cx);
        });
        cx.run_until_parked();
    };
    set(Some("TagAttrHighLight"), "no", cx);
    caret(window, &editor, 12, cx);
    assert_eq!(painted(window, &editor, tag, cx), [0..2, 9..10, 11..15]);
    assert!(painted(window, &editor, attribute, cx).is_empty());
    set(None, "no", cx);
    assert!(
        painted(window, &editor, tag, cx).is_empty(),
        "off clears at once"
    );

    let (_folder, window, editor) = editing("b.txt", text, cx).await;
    set(None, "yes", cx);
    caret(window, &editor, 1, cx);
    assert!(
        painted(window, &editor, tag, cx).is_empty(),
        "not in a text file"
    );
}

/// A caret after a multi-byte character reads no byte inside it: the brace check at `caret - 1`
/// lands inside `é` and finds no brace, with or without current styles.
#[gpui::test]
async fn a_caret_after_a_wide_character_finds_no_brace(cx: &mut TestAppContext) {
    let (_folder, window, editor) = editing("a.txt", "é(x)\n", cx).await;
    caret(window, &editor, 2, cx);
    assert_eq!(lit(&editor, cx).expect("a pair").1, [2..3, 4..5]);
    let snapshot = editor.update(cx, |editor, cx| {
        editor
            .buffer()
            .read(cx)
            .as_singleton()
            .expect("one document")
            .read(cx)
            .text_snapshot()
    });
    assert_eq!(
        npp_core::brace::find(&super::Unstyled(&snapshot), 2),
        (Some(2), Some(4))
    );
    assert_eq!(
        npp_core::brace::find(&super::Unstyled(&snapshot), 1),
        (None, None)
    );
}

/// VIEW-LARGE-1 (`allowBraceMach`, `Notepad_plus.cpp:3222`): a large document lights no brace
/// and scans for none until `largeFileRestriction` allows brace matching. Tag matching is not gated: Notepad++
/// calls `tagMatch` after `braceMatch` without asking (`NppNotification.cpp:469-475`).
#[gpui::test]
async fn a_large_document_lights_no_brace(cx: &mut TestAppContext) {
    let (_folder, window, editor) = editing("a.html", "<p>(x)</p>\n", cx).await;
    let buffer = editor
        .read_with(cx, |editor, cx| editor.buffer().read(cx).as_singleton())
        .expect("one buffer");
    let documents = cx
        .update(|cx| crate::documents::global(cx))
        .expect("documents");
    documents.make_large(buffer.entity_id());
    let set = |entry: &str, attr: Option<&str>, raw: &str, cx: &mut TestAppContext| {
        cx.update(|cx| {
            let preferences = cx.global_mut::<crate::preferences::Preferences>();
            assert!(preferences.change(entry, attr, raw));
            crate::preferences::apply(cx);
        });
        cx.run_until_parked();
    };
    set("TagsMatchHighLight", None, "yes", cx);
    super::SCANS.with(|scans| scans.set(0));
    caret(window, &editor, 4, cx);
    assert!(
        lit(&editor, cx).is_none_or(|(_, ranges)| ranges.is_empty()),
        "no brace in a large document"
    );
    assert_eq!(
        super::SCANS.with(|scans| scans.get()),
        0,
        "braceMatch returns before any scan (`Notepad_plus.cpp:3222-3223`)"
    );
    let [tag, _] = cx.update(|cx| super::tag_colours(cx));
    caret(window, &editor, 1, cx);
    assert!(
        !painted(window, &editor, tag, cx).is_empty(),
        "tags still match"
    );
    set("largeFileRestriction", Some("allowBraceMatch"), "yes", cx);
    caret(window, &editor, 4, cx);
    assert_eq!(lit(&editor, cx).expect("a pair").1, [3..4, 5..6]);
}
