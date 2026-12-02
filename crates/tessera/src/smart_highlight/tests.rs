use std::ops::Range;

use editor::Editor;
use gpui::{Entity, TestAppContext, WindowHandle};
use workspace::MultiWorkspace;

use crate::find::tests::{command, open, select, send};
use crate::preferences::Preferences;

/// Every background `editor` paints, as (row, column) ranges, and whether each is the smart
/// highlighting colour.
fn painted(
    window: WindowHandle<MultiWorkspace>,
    editor: &Entity<Editor>,
    cx: &mut TestAppContext,
) -> Vec<(Range<(u32, u32)>, bool)> {
    window
        .update(cx, |_, window, cx| {
            let colour = super::colour(cx);
            editor.update(cx, |editor, cx| {
                editor
                    .all_text_background_highlights(window, cx)
                    .into_iter()
                    .map(|(range, painted)| {
                        (
                            (range.start.row().0, range.start.column())
                                ..(range.end.row().0, range.end.column()),
                            painted == colour,
                        )
                    })
                    .collect()
            })
        })
        .expect("window")
}

/// What smart highlighting paints on `editor`, checking that nothing else paints occurrences.
fn smart(
    window: WindowHandle<MultiWorkspace>,
    editor: &Entity<Editor>,
    cx: &mut TestAppContext,
) -> Vec<Range<(u32, u32)>> {
    let all = painted(window, editor, cx);
    assert!(
        all.iter().all(|(_, smart)| *smart),
        "only smart highlighting paints occurrences: {all:?}"
    );
    all.into_iter().map(|(range, _)| range).collect()
}

fn set(entry: &str, attr: Option<&str>, raw: &str, cx: &mut TestAppContext) {
    cx.update(|cx| {
        assert!(cx.global_mut::<Preferences>().change(entry, attr, raw));
        crate::preferences::apply(cx);
    });
}

fn choose(
    window: WindowHandle<MultiWorkspace>,
    editor: &Entity<Editor>,
    range: Range<usize>,
    cx: &mut TestAppContext,
) {
    select(window, editor, range, cx);
    cx.run_until_parked();
}

/// EDIT-SMART-1 with Notepad++'s defaults (`SmartHighLight` yes, whole word, any case): a
/// selected word paints every whole-word occurrence in any case, Zed's own selection highlight
/// paints nothing, and part of a word or an empty selection paints nothing.
#[gpui::test]
async fn a_selected_word_lights_its_occurrences(cx: &mut TestAppContext) {
    let (window, _, editor, _folder) = open(b"foo Foo foobar\r\nfoo\r\n", cx).await;
    choose(window, &editor, 0..3, cx);
    assert_eq!(
        smart(window, &editor, cx),
        [(0, 0)..(0, 3), (0, 4)..(0, 7), (1, 0)..(1, 3)]
    );
    choose(window, &editor, 0..2, cx);
    assert!(smart(window, &editor, cx).is_empty(), "part of a word");
    choose(window, &editor, 8..14, cx);
    assert_eq!(smart(window, &editor, cx), [(0, 8)..(0, 14)]);
    choose(window, &editor, 2..2, cx);
    assert!(smart(window, &editor, cx).is_empty(), "nothing selected");
}

/// `matchCase` and `wholeWordOnly` off: case counts and part of a word lights inside words;
/// `SmartHighLight` no paints nothing.
#[gpui::test]
async fn its_own_options_apply(cx: &mut TestAppContext) {
    let (window, _, editor, _folder) = open(b"foo Foo foobar\n", cx).await;
    set("SmartHighLight", Some("matchCase"), "yes", cx);
    set("SmartHighLight", Some("wholeWordOnly"), "no", cx);
    choose(window, &editor, 0..3, cx);
    assert_eq!(
        smart(window, &editor, cx),
        [(0, 0)..(0, 3), (0, 8)..(0, 11)]
    );
    choose(window, &editor, 1..3, cx);
    assert_eq!(
        smart(window, &editor, cx),
        [(0, 1)..(0, 3), (0, 5)..(0, 7), (0, 9)..(0, 11)]
    );
    set("SmartHighLight", None, "no", cx);
    choose(window, &editor, 0..3, cx);
    assert!(smart(window, &editor, cx).is_empty());
}

/// `useFindSettings`: the Find dialog's Match whole word only and Match case
/// (`config.xml`'s `FindHistory` before the dialog opens) replace the element's own.
#[gpui::test]
async fn find_settings_can_stand_in(cx: &mut TestAppContext) {
    let (window, _, editor, _folder) = open(b"foo Foo foobar\n", cx).await;
    set("SmartHighLight", Some("useFindSettings"), "yes", cx);
    set("FindHistory", Some("matchCase"), "yes", cx);
    choose(window, &editor, 0..3, cx);
    assert_eq!(
        smart(window, &editor, cx),
        [(0, 0)..(0, 3), (0, 8)..(0, 11)]
    );
}

/// `onAnotherView`: the other view's document is lit too, here a clone of the same one, which
/// otherwise is not (`SmartHighlighter.cpp:166-178`).
#[gpui::test]
async fn another_view_is_lit_on_request(cx: &mut TestAppContext) {
    let (window, workspace, editor, _folder) = open(b"foo bar foo\n", cx).await;
    send(window, command("IDM_VIEW_CLONE_TO_ANOTHER_VIEW"), cx);
    let clone = cx.read(|cx| {
        workspace
            .read(cx)
            .panes()
            .iter()
            .filter_map(|pane| pane.read(cx).active_item()?.downcast::<Editor>())
            .find(|other| *other != editor)
            .expect("a clone in the other view")
    });
    choose(window, &editor, 0..3, cx);
    assert_eq!(smart(window, &editor, cx).len(), 2);
    assert!(smart(window, &clone, cx).is_empty(), "off by default");
    set("SmartHighLight", Some("onAnotherView"), "yes", cx);
    choose(window, &editor, 8..11, cx);
    assert_eq!(smart(window, &clone, cx), [(0, 0)..(0, 3), (0, 8)..(0, 11)]);
}

/// VIEW-LARGE-1 (`allowSmartHilite`, `NppNotification.cpp:458,477`): a large document lights no
/// occurrence until `largeFileRestriction` allows smart highlighting.
#[gpui::test]
async fn a_large_document_lights_no_occurrence(cx: &mut TestAppContext) {
    let (window, _, editor, _folder) = open(b"foo bar foo\n", cx).await;
    let buffer = editor
        .read_with(cx, |editor, cx| editor.buffer().read(cx).as_singleton())
        .expect("one buffer");
    let documents = cx
        .update(|cx| crate::documents::global(cx))
        .expect("documents");
    documents.make_large(buffer.entity_id());
    choose(window, &editor, 0..3, cx);
    assert!(smart(window, &editor, cx).is_empty(), "large: nothing lit");
    set("largeFileRestriction", Some("allowSmartHilite"), "yes", cx);
    choose(window, &editor, 8..11, cx);
    assert_eq!(smart(window, &editor, cx).len(), 2, "allowed: both lit");
}

/// EDIT-SMART-1 with folds: a fold over 50,000 lines on screen adds none of them to the search;
/// the lines searched are the ones shown.
#[gpui::test]
async fn a_fold_on_screen_searches_only_the_lines_shown(cx: &mut TestAppContext) {
    let line = "foo bar\n";
    let text = line.repeat(100_000);
    let (window, _, editor, _folder) = open(text.as_bytes(), cx).await;
    window
        .update(cx, |_, window, cx| {
            editor.update(cx, |editor, cx| {
                let hidden = text::Point::new(5, 0)..text::Point::new(50_005, 0);
                editor.fold_ranges(vec![hidden], false, window, cx);
            })
        })
        .expect("window");
    cx.run_until_parked();
    choose(window, &editor, 0..3, cx);
    let searched = cx.update(|cx| {
        cx.global::<super::Painted>().0[&editor.entity_id()]
            .searched
            .clone()
    });
    let shown = editor
        .read_with(cx, |editor, _| editor.visible_line_count())
        .expect("laid out");
    let total: usize = searched.iter().map(|range| range.len()).sum();
    assert!(
        total <= (shown.ceil() as usize + 3) * line.len(),
        "searched {total} bytes for {shown} lines on screen"
    );
    let hidden = 6 * line.len()..50_005 * line.len();
    assert!(
        searched
            .iter()
            .all(|range| range.end <= hidden.start || range.start >= hidden.end),
        "no folded line is searched: {searched:?}"
    );
    assert!(
        searched.iter().any(|range| range.end > 50_006 * line.len()),
        "the lines after the fold are searched: {searched:?}"
    );
    // Display row 5 holds the fold; the rows after it show the lines after the fold.
    let lit = smart(window, &editor, cx);
    assert!(lit.iter().any(|range| range.start.0 > 5), "{lit:?}");
}

/// `SmartHighlighter.cpp:21, 36-39`: on a 200,000-line document, smart highlight searches and
/// anchors at most the visible lines (<= 400) and refreshes when scrolling.
#[gpui::test]
async fn a_200k_line_document_anchors_only_visible_matches_and_updates_on_scroll(
    cx: &mut TestAppContext,
) {
    let text = "foo bar\n".repeat(200_000);
    let (window, _, editor, _folder) = open(text.as_bytes(), cx).await;
    choose(window, &editor, 0..3, cx);
    let top_matches = smart(window, &editor, cx);
    assert!(
        !top_matches.is_empty() && top_matches.len() <= 400,
        "only visible matches anchored at top, got {}",
        top_matches.len()
    );
    assert!(top_matches.iter().all(|r| r.start.0 < 400));

    window
        .update(cx, |_, window, cx| {
            editor.update(cx, |editor, cx| {
                editor.set_scroll_position(gpui::point(0., 100_000.), window, cx);
            });
        })
        .expect("window");
    cx.run_until_parked();
    let mid_matches = smart(window, &editor, cx);
    assert!(
        !mid_matches.is_empty() && mid_matches.len() <= 400,
        "only visible matches anchored at middle, got {}",
        mid_matches.len()
    );
    assert!(
        mid_matches.iter().any(|r| r.start.0 >= 100_000),
        "scroll refreshes smart highlights for the new viewport: {mid_matches:?}"
    );
    assert!(
        mid_matches.iter().all(|r| r.start.0 >= 99_600),
        "old top matches are cleared on scroll"
    );
}
