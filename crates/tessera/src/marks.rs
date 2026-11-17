//! The marks of each document (M3 plan, "Marks"; SRCH-ALL-1, SRCH-MARK-2, SRCH-STYLE-1): the Mark
//! tab's layer (indicator 31) and token styles 1 to 5 (indicators 25 to 21), kept per buffer as
//! anchor ranges so edits move them. Each command rebuilds `npp_core::search::marks::Marks` over
//! the Notepad++ view, runs Notepad++'s rule there, and stores the runs back. Every full editor of
//! the buffer paints them under `HighlightKey::HighlightsTreeView(layer)`, which no linked Zed
//! crate writes (`search_seams::borrowed_keys_paint_six_layers`). Bookmark line goes to Zed's
//! bookmarks, which are Tessera's marker 20 (`IDM_SEARCH_TOGGLE_BOOKMARK` is Zed's).

use std::collections::{BTreeSet, HashMap};
use std::ops::Range;

use editor::{Editor, HighlightKey, MultiBufferOffset};
use gpui::{
    App, BorrowAppContext as _, ClipboardItem, Context, Entity, EntityId, Global, Hsla, WeakEntity,
    Window,
};
use language::Buffer;
use npp_core::search::marks::{Indicator, LAYERS, MarkAll, MarkOptions, Marks};
use npp_core::search::{Direction, Error, Options, word_at};
use text::{Point, ToOffset as _, ToPoint as _};

use crate::find::{self, Engine, Selections};

/// Each layer's colour: the `bgColor` of "Find Mark Style" (31) and "Mark Style 1" to "5" (25 to
/// 21) in `stylers.model.xml:2003-2011`, drawn with alpha 100 of 255
/// (`ScintillaEditView.cpp:454-463`). M4 reads the user's stylers.
const COLOURS: [u32; LAYERS] = [
    0xFF000064, 0x00FFFF64, 0xFF800064, 0xFFFF0064, 0x8000FF64, 0x00800064,
];

fn colour(layer: usize) -> Hsla {
    gpui::rgba(COLOURS[layer]).into()
}

/// One document's layers, in buffer anchors.
struct Stored {
    buffer: WeakEntity<Buffer>,
    layers: [Vec<Range<text::Anchor>>; LAYERS],
}

#[derive(Default)]
struct Registry {
    documents: HashMap<EntityId, Stored>,
    /// Every full editor, to paint the ones showing a document whose marks change.
    editors: Vec<WeakEntity<Editor>>,
}

impl Global for Registry {}

/// Every full editor made from now on is registered and shows its document's marks at once, as
/// a clone of a document in the other view does in Notepad++ (one Scintilla document).
pub(crate) fn init(cx: &mut App) {
    cx.default_global::<Registry>();
    cx.observe_new(|editor: &mut Editor, _, cx: &mut Context<Editor>| {
        if !editor.mode().is_full() {
            return;
        }
        let weak = cx.entity().downgrade();
        cx.update_global(|registry: &mut Registry, _| {
            registry.editors.retain(|editor| editor.upgrade().is_some());
            registry.editors.push(weak);
        });
        let Some(buffer) = editor.buffer().read(cx).as_singleton() else {
            return;
        };
        if let Some(layers) = lf_layers(&buffer, cx) {
            paint_one(editor, &layers, cx);
        }
    })
    .detach();
}

/// `buffer`'s layers in LF offsets, None when it has no marks.
fn lf_layers(buffer: &Entity<Buffer>, cx: &App) -> Option<[Vec<Range<usize>>; LAYERS]> {
    let stored = cx
        .try_global::<Registry>()?
        .documents
        .get(&buffer.entity_id())?;
    let snapshot = buffer.read(cx).text_snapshot();
    Some(stored.layers.each_ref().map(|layer| {
        layer
            .iter()
            .map(|range| range.start.to_offset(&snapshot)..range.end.to_offset(&snapshot))
            .filter(|range| !range.is_empty())
            .collect()
    }))
}

fn paint_one(editor: &mut Editor, layers: &[Vec<Range<usize>>; LAYERS], cx: &mut Context<Editor>) {
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    for (layer, ranges) in layers.iter().enumerate() {
        let key = HighlightKey::HighlightsTreeView(layer);
        if ranges.is_empty() {
            editor.clear_background_highlights(key, cx);
            continue;
        }
        let anchors: Vec<_> = ranges
            .iter()
            .map(|range| {
                snapshot.anchor_after(MultiBufferOffset(range.start))
                    ..snapshot.anchor_before(MultiBufferOffset(range.end))
            })
            .collect();
        let colour = colour(layer);
        editor.highlight_background(key, &anchors, move |_, _| colour, cx);
    }
}

/// Paints `buffer`'s marks on every full editor showing it.
fn paint(buffer: &Entity<Buffer>, cx: &mut App) {
    let layers = lf_layers(buffer, cx).unwrap_or_default();
    let editors: Vec<Entity<Editor>> = cx
        .try_global::<Registry>()
        .map(|registry| {
            registry
                .editors
                .iter()
                .filter_map(WeakEntity::upgrade)
                .collect()
        })
        .unwrap_or_default();
    for editor in editors {
        let shows = editor.read(cx).buffer().read(cx).as_singleton().as_ref() == Some(buffer);
        if shows {
            editor.update(cx, |editor, cx| paint_one(editor, &layers, cx));
        }
    }
}

/// The bookmarked rows of `buffer` in `editor`'s project.
fn bookmark_rows(
    editor: &Entity<Editor>,
    buffer: &Entity<Buffer>,
    cx: &mut App,
) -> BTreeSet<usize> {
    let Some(store) = editor
        .read(cx)
        .project()
        .map(|project| project.read(cx).bookmark_store())
    else {
        return BTreeSet::new();
    };
    let snapshot = buffer.read(cx).text_snapshot();
    let range = snapshot.anchor_before(0usize)..snapshot.anchor_after(snapshot.len());
    store.update(cx, |store, cx| {
        store
            .bookmarks_for_buffer(buffer.clone(), range, &snapshot, cx)
            .iter()
            .map(|bookmark| bookmark.anchor.to_point(&snapshot).row as usize)
            .collect()
    })
}

/// Bookmarks the rows of `now` not in `before` and removes those of `before` not in `now`.
/// Zed keeps bookmarks of files only: an untitled document gets none.
fn set_bookmark_rows(
    editor: &Entity<Editor>,
    buffer: &Entity<Buffer>,
    before: &BTreeSet<usize>,
    now: &BTreeSet<usize>,
    cx: &mut App,
) {
    if before == now {
        return;
    }
    let Some(store) = editor
        .read(cx)
        .project()
        .map(|project| project.read(cx).bookmark_store())
    else {
        return;
    };
    let snapshot = buffer.read(cx).text_snapshot();
    for &row in before.symmetric_difference(now) {
        let anchor = snapshot.anchor_before(Point::new(row as u32, 0));
        store.update(cx, |store, cx| {
            store.toggle_bookmark(buffer.clone(), anchor, String::new(), cx)
        });
    }
}

/// Runs `rule` on `editor`'s document: its marks over the view, its selections and its caret
/// (`SCI_GETCURRENTPOS`) in view offsets. Then stores the marks, sets the bookmarks they hold,
/// paints every editor of the document and selects what `rule` returns. None, with nothing
/// done, where `find::with_view` cannot search.
fn with_marks<R>(
    editor: &Entity<Editor>,
    window: &mut Window,
    cx: &mut App,
    rule: impl FnOnce(&mut Engine, &mut Marks, Selections, usize) -> (Option<Selections>, R),
) -> Option<R> {
    let buffer = editor.read(cx).buffer().read(cx).as_singleton()?;
    let caret = editor.update(cx, |editor, cx| {
        let display = editor.display_snapshot(cx);
        editor
            .selections
            .newest::<MultiBufferOffset>(&display)
            .head()
            .0
    });
    let stored = lf_layers(&buffer, cx).unwrap_or_default();
    let rows = bookmark_rows(editor, &buffer, cx);
    let (layers, now, result) = find::with_view(editor, window, cx, |engine, selections| {
        let mut marks = Marks::new(engine.view.text().len());
        for (layer, ranges) in stored.iter().enumerate() {
            for range in ranges {
                marks.layers[layer]
                    .fill(engine.view.to_view(range.start)..engine.view.to_view(range.end));
            }
        }
        marks.bookmarks = rows.clone();
        let caret = engine.view.to_view(caret);
        let (select, result) = rule(engine, &mut marks, selections, caret);
        let layers = marks.layers.each_ref().map(|layer| {
            layer
                .runs()
                .iter()
                .map(|run| engine.view.to_lf(run.start)..engine.view.to_lf(run.end))
                .collect::<Vec<_>>()
        });
        (select, (layers, marks.bookmarks, result))
    })?;
    let snapshot = buffer.read(cx).text_snapshot();
    let anchors = layers.map(|layer| {
        layer
            .into_iter()
            .map(|range| snapshot.anchor_after(range.start)..snapshot.anchor_before(range.end))
            .collect::<Vec<_>>()
    });
    cx.update_global(|registry: &mut Registry, _| {
        registry
            .documents
            .retain(|_, stored| stored.buffer.upgrade().is_some());
        if anchors.iter().all(Vec::is_empty) {
            registry.documents.remove(&buffer.entity_id());
        } else {
            registry.documents.insert(
                buffer.entity_id(),
                Stored {
                    buffer: buffer.downgrade(),
                    layers: anchors,
                },
            );
        }
    });
    set_bookmark_rows(editor, &buffer, &rows, &now, cx);
    paint(&buffer, cx);
    Some(result)
}

/// The Mark tab's Mark All (`FindReplaceDlg.cpp:2659-2712`) of `query` from the main selection.
pub(crate) fn mark_all(
    editor: &Entity<Editor>,
    query: &str,
    options: &Options,
    mark: MarkOptions,
    window: &mut Window,
    cx: &mut App,
) -> Option<Result<MarkAll, Error>> {
    with_marks(editor, window, cx, |engine, marks, selections, _| {
        let done = marks.mark_all(
            &mut engine.searcher,
            query,
            options,
            mark,
            selections.main(),
        );
        (None, done)
    })
}

/// Clear all marks (`IDC_CLEAR_ALL`, `:2713-2722`, `clearMarks`, `:4843-4879`).
pub(crate) fn clear_marks(
    editor: &Entity<Editor>,
    options: &Options,
    bookmark_line: bool,
    window: &mut Window,
    cx: &mut App,
) {
    with_marks(editor, window, cx, |engine, marks, selections, _| {
        marks.clear(
            engine.view.text(),
            options,
            bookmark_line,
            selections.main(),
        );
        (None, ())
    });
}

/// Copy Marked Text and Copy Styled Text (`markedTextToClipboard`, `ScintillaEditView.cpp:
/// 4739-4821`): `layer`'s runs, or with None the five styles' (`IDM_SEARCH_ALLSTYLESTOCLIP`),
/// to the pasteboard as plain text. Nothing is copied when nothing is marked.
pub(crate) fn copy(
    editor: &Entity<Editor>,
    layer: Option<usize>,
    window: &mut Window,
    cx: &mut App,
) {
    let copied = with_marks(editor, window, cx, |engine, marks, _, _| {
        let layers: Vec<&Indicator> = match layer {
            Some(layer) => vec![&marks.layers[layer]],
            None => marks.layers[1..].iter().collect(),
        };
        let all = layer.is_none();
        (
            None,
            npp_core::search::marks::copy_marked(engine.view.text(), &layers, all),
        )
    })
    .flatten();
    if let Some(text) = copied {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }
}

/// Jump down and Jump up (`IDM_SEARCH_GONEXTMARKER*`, `GOPREVMARKER*`, `NppCommands.cpp:
/// 1803-1851`; `goToNextIndicator` and `goToPreviousIndicator`, `Notepad_plus.cpp:6045-6143`):
/// from the caret, `layer`'s next or previous run is selected, wrapping.
pub(crate) fn jump(
    editor: &Entity<Editor>,
    layer: usize,
    direction: Direction,
    window: &mut Window,
    cx: &mut App,
) {
    with_marks(editor, window, cx, |_, marks, _, caret| {
        let indicator = &marks.layers[layer];
        let found = match direction {
            Direction::Down => indicator.next(caret),
            Direction::Up => indicator.previous(caret),
        };
        (
            found.map(|(anchor, caret)| Selections::one(anchor..caret)),
            (),
        )
    });
}

/// Style all occurrences of token (`IDM_SEARCH_MARKALLEXT1`…`5`, `NppCommands.cpp:1721-1745`):
/// the selected text, a caret's word selected first (`getSelectedTextToWChar(true)`), marked in
/// `style` everywhere with `_markAllCaseSensitive` off and `_markAllWordOnly` on
/// (`Parameters.h:775-776`; M7 reads them from `config.xml`).
pub(crate) fn mark_token(editor: &Entity<Editor>, style: usize, window: &mut Window, cx: &mut App) {
    with_marks(editor, window, cx, |engine, marks, mut selections, _| {
        let (text, expanded) = selections.take_text(engine, usize::MAX);
        if !text.is_empty()
            && let Err(error) = marks.mark_token(&mut engine.searcher, style, &text, false, true)
        {
            log::error!("Style all occurrences of token: {error}");
        }
        (expanded.then_some(selections), ())
    });
}

/// Style one token (`IDM_SEARCH_MARKONEEXT1`…`5`, `NppCommands.cpp:1748-1779`): the main
/// selection, or the caret's word, filled in `style`.
pub(crate) fn mark_one(editor: &Entity<Editor>, style: usize, window: &mut Window, cx: &mut App) {
    with_marks(editor, window, cx, |engine, marks, selections, caret| {
        let mut range = selections.main();
        if range.is_empty() {
            range = word_at(engine.view.text(), caret);
        }
        marks.layers[style].fill(range);
        (None, ())
    });
}

/// Clear style 1 to 5 (`IDM_SEARCH_UNMARKALLEXT1`…`5`, `:1781-1801`), or with None all five
/// (`IDM_SEARCH_CLEARALLMARKS`, `:1853-1861`), never the Mark tab's layer.
pub(crate) fn clear_style(
    editor: &Entity<Editor>,
    style: Option<usize>,
    window: &mut Window,
    cx: &mut App,
) {
    with_marks(editor, window, cx, |_, marks, _, _| {
        match style {
            Some(style) => marks.layers[style].clear_all(),
            None => marks.clear_styles(),
        }
        (None, ())
    });
}

#[cfg(test)]
// A run list of one is what these assertions mean, not a misspelt range.
#[allow(clippy::single_range_in_vec_init)]
pub(crate) mod tests {
    use std::ops::Range;

    use editor::MultiBufferOffset;
    use npp_core::search::marks::FOUND;

    use crate::find::tests::{command, open, select, selection, send};

    fn clipboard(cx: &mut TestAppContext) -> String {
        cx.read_from_clipboard()
            .and_then(|item| item.text())
            .unwrap_or_default()
    }

    /// Style all occurrences of token, 1st style (`IDM_SEARCH_MARKALLEXT1`, `NppCommands.cpp:
    /// 1721-1745`): the caret's word is selected and every whole-word, any-case occurrence fills
    /// style 1, painted on every editor of the document, one made afterwards too. Style one token
    /// (`MARKONEEXT2`, `:1748-1779`) fills the selection; Clear 1st Style (`UNMARKALLEXT1`,
    /// `:1781-1801`) clears style 1 only; Clear all Styles (`CLEARALLMARKS`, `:1853-1861`)
    /// clears the five and never the Mark tab's layer.
    #[gpui::test]
    async fn style_all_token_marks_every_view(cx: &mut TestAppContext) {
        let (window, workspace, editor, _folder) = open(b"foo bar foo\nfoobar Foo\n", cx).await;
        let buffer = cx
            .read(|cx| editor.read(cx).buffer().read(cx).as_singleton())
            .expect("one document");
        let project = cx.read(|cx| workspace.read(cx).project().clone());
        let other = window
            .update(cx, |_, window, cx| {
                cx.new(|cx| Editor::for_buffer(buffer.clone(), Some(project.clone()), window, cx))
            })
            .expect("window");
        select(window, &editor, 1..1, cx);
        send(window, command("IDM_SEARCH_MARKALLEXT1"), cx);
        assert_eq!(selection(&editor, cx), 0..3, "the caret's word is selected");
        assert_eq!(super::tests::runs(&editor, 1, cx), [0..3, 8..11, 19..22]);
        let painted = [(0, 0)..(0, 3), (0, 8)..(0, 11), (1, 7)..(1, 10)];
        assert_eq!(super::tests::painted(window, &editor, 1, cx), painted);
        assert_eq!(super::tests::painted(window, &other, 1, cx), painted);
        let later = window
            .update(cx, |_, window, cx| {
                cx.new(|cx| Editor::for_buffer(buffer.clone(), Some(project), window, cx))
            })
            .expect("window");
        assert_eq!(super::tests::painted(window, &later, 1, cx), painted);

        select(window, &editor, 4..7, cx);
        send(window, command("IDM_SEARCH_MARKONEEXT2"), cx);
        assert_eq!(super::tests::runs(&editor, 2, cx), [4..7]);
        assert_eq!(
            super::tests::painted(window, &other, 2, cx),
            [(0, 4)..(0, 7)]
        );
        send(window, command("IDM_SEARCH_UNMARKALLEXT1"), cx);
        assert!(super::tests::painted(window, &other, 1, cx).is_empty());
        assert_eq!(super::tests::runs(&editor, 2, cx), [4..7], "style 2 stays");

        // A Mark tab mark survives Clear all Styles.
        send(window, command("IDM_SEARCH_MARK"), cx);
        crate::find_window::tests::type_query("bar", cx);
        crate::find_window::tests::in_find_window(crate::find_window::MarkAll, cx);
        assert_eq!(super::tests::runs(&editor, FOUND, cx), [4..7, 15..18]);
        send(window, command("IDM_SEARCH_CLEARALLMARKS"), cx);
        assert!(super::tests::runs(&editor, 2, cx).is_empty());
        assert!(super::tests::painted(window, &later, 2, cx).is_empty());
        assert_eq!(super::tests::runs(&editor, FOUND, cx), [4..7, 15..18]);
    }

    /// Jump Down and Jump Up, 3rd style (`IDM_SEARCH_GONEXTMARKER3`, `GOPREVMARKER3`,
    /// `NppCommands.cpp:1803-1851`; `goToNextIndicator`, `goToPreviousIndicator`,
    /// `Notepad_plus.cpp:6045-6143`) select the next and previous run from the caret, wrapping
    /// at each end; Jump Up leaves the caret at the run's start.
    #[gpui::test]
    async fn jump_wraps(cx: &mut TestAppContext) {
        let (window, _, editor, _folder) = open(b"x a b a\n", cx).await;
        select(window, &editor, 2..2, cx);
        send(window, command("IDM_SEARCH_MARKALLEXT3"), cx);
        assert_eq!(super::tests::runs(&editor, 3, cx), [2..3, 6..7]);
        select(window, &editor, 0..0, cx);
        send(window, command("IDM_SEARCH_GONEXTMARKER3"), cx);
        assert_eq!(selection(&editor, cx), 2..3);
        send(window, command("IDM_SEARCH_GONEXTMARKER3"), cx);
        assert_eq!(selection(&editor, cx), 6..7);
        send(window, command("IDM_SEARCH_GONEXTMARKER3"), cx);
        assert_eq!(selection(&editor, cx), 2..3, "wrapped to the first");
        send(window, command("IDM_SEARCH_GOPREVMARKER3"), cx);
        assert_eq!(selection(&editor, cx), 2..3, "the run the caret ended");
        assert_eq!(caret(&editor, cx), 2, "the caret at its start");
        send(window, command("IDM_SEARCH_GOPREVMARKER3"), cx);
        assert_eq!(selection(&editor, cx), 6..7, "wrapped to the last");
        // Another style has nothing to jump to.
        send(window, command("IDM_SEARCH_GONEXTMARKER4"), cx);
        assert_eq!(selection(&editor, cx), 6..7);
    }

    fn caret(editor: &Entity<Editor>, cx: &mut TestAppContext) -> usize {
        editor.update(cx, |editor, cx| {
            let display = editor.display_snapshot(cx);
            editor
                .selections
                .newest::<MultiBufferOffset>(&display)
                .head()
                .0
        })
    }

    /// Copy Styled Text (`IDM_SEARCH_STYLE1TOCLIP`…, `ALLSTYLESTOCLIP`, `NppCommands.cpp:
    /// 1863-1891`; `markedTextToClipboard`, `ScintillaEditView.cpp:4739-4821`) copies the view's
    /// bytes, CR LF included. One run is copied bare; with all styles the runs come sorted by
    /// start and, one holding a break, are joined by `\r\n----\r\n` with a final CR LF.
    #[gpui::test]
    async fn copy_styled_separators(cx: &mut TestAppContext) {
        let (window, _, editor, _folder) = open(b"ab\r\ncd\r\n", cx).await;
        select(window, &editor, 1..4, cx);
        send(window, command("IDM_SEARCH_MARKONEEXT1"), cx);
        select(window, &editor, 4..4, cx);
        send(window, command("IDM_SEARCH_MARKONEEXT2"), cx);
        assert_eq!(
            super::tests::runs(&editor, 2, cx),
            [3..5],
            "the caret's word"
        );
        send(window, command("IDM_SEARCH_STYLE1TOCLIP"), cx);
        assert_eq!(clipboard(cx), "b\r\nc");
        send(window, command("IDM_SEARCH_STYLE2TOCLIP"), cx);
        assert_eq!(clipboard(cx), "cd");
        send(window, command("IDM_SEARCH_ALLSTYLESTOCLIP"), cx);
        assert_eq!(clipboard(cx), "b\r\nc\r\n----\r\ncd\r\n");
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("kept".to_owned()));
        send(window, command("IDM_SEARCH_STYLE5TOCLIP"), cx);
        assert_eq!(clipboard(cx), "kept", "nothing styled, nothing copied");
    }

    use editor::Editor;
    use gpui::{AppContext as _, Entity, TestAppContext, WindowHandle};
    use workspace::MultiWorkspace;

    /// `editor`'s document's runs of `layer` in LF offsets, as stored.
    pub(crate) fn runs(
        editor: &Entity<Editor>,
        layer: usize,
        cx: &mut TestAppContext,
    ) -> Vec<Range<usize>> {
        cx.read(|cx| {
            let buffer = editor.read(cx).buffer().read(cx).as_singleton()?;
            super::lf_layers(&buffer, cx).map(|layers| layers[layer].clone())
        })
        .unwrap_or_default()
    }

    /// What `editor` paints in `layer`'s colour, as (row, column) pairs.
    pub(crate) fn painted(
        window: WindowHandle<MultiWorkspace>,
        editor: &Entity<Editor>,
        layer: usize,
        cx: &mut TestAppContext,
    ) -> Vec<Range<(u32, u32)>> {
        let colour = super::colour(layer);
        window
            .update(cx, |_, window, cx| {
                editor.update(cx, |editor, cx| {
                    editor
                        .all_text_background_highlights(window, cx)
                        .into_iter()
                        .filter(|(_, painted)| *painted == colour)
                        .map(|(range, _)| {
                            (range.start.row().0, range.start.column())
                                ..(range.end.row().0, range.end.column())
                        })
                        .collect()
                })
            })
            .expect("window")
    }

    /// The bookmarked rows of `editor`'s document.
    pub(crate) fn bookmarks(editor: &Entity<Editor>, cx: &mut TestAppContext) -> Vec<usize> {
        cx.update(|cx| {
            let buffer = editor
                .read(cx)
                .buffer()
                .read(cx)
                .as_singleton()
                .expect("one document");
            super::bookmark_rows(editor, &buffer, cx)
                .into_iter()
                .collect()
        })
    }
}
