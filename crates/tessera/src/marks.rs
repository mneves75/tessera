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
    App, BorrowAppContext as _, ClipboardItem, Context, Entity, EntityId, Global, Hsla,
    Subscription, WeakEntity, Window,
};
use language::Buffer;
use npp_core::search::marks::{Indicator, LAYERS, MarkAll, MarkOptions, Marks};
use npp_core::search::{Direction, Error, Options, word_at};
use text::{Point, ToOffset as _, ToPoint as _};

use crate::find::{self, Engine, Selections};

/// Each layer's colour: the `bgColor` of "Find Mark Style" (31) and "Mark Style 1" to "5" (25 to
/// 21) in `stylers.model.xml:2003-2011`, drawn with alpha 100 of 255
/// (`ScintillaEditView.cpp:454-463`); the user's `stylers.xml` does not change them.
const COLOURS: [u32; LAYERS] = [
    0xFF000064, 0x00FFFF64, 0xFF800064, 0xFFFF0064, 0x8000FF64, 0x00800064,
];

pub(crate) fn colour(layer: usize) -> Hsla {
    gpui::rgba(COLOURS[layer]).into()
}

/// One run in buffer anchors. An end between the CR and the LF of a CR LF has no LF offset of
/// its own: it is kept as that break's LF offset with `mid` set, so a run over the CR alone or
/// the LF alone keeps its exact view span (`markedTextToClipboard` copies it,
/// `ScintillaEditView.cpp:4765-4787`).
#[derive(Clone)]
struct Run {
    range: Range<text::Anchor>,
    mid: [bool; 2],
}

/// A run in LF offsets, with its ends' `mid`.
type LfRun = (Range<usize>, [bool; 2]);

/// One document's layers, in buffer anchors, and the snapshot they were last joined at.
struct Stored {
    buffer: WeakEntity<Buffer>,
    layers: [Vec<Run>; LAYERS],
    since: text::BufferSnapshot,
    _edits: Subscription,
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
    crate::smart_highlight::init(cx);
    crate::matching::init(cx);
    crate::edge::init(cx);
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

/// `buffer`'s runs in LF offsets, as stored, None when it has no marks.
fn stored_runs(buffer: &Entity<Buffer>, cx: &App) -> Option<[Vec<LfRun>; LAYERS]> {
    let stored = cx
        .try_global::<Registry>()?
        .documents
        .get(&buffer.entity_id())?;
    let snapshot = buffer.read(cx).text_snapshot();
    Some(stored.layers.each_ref().map(|layer| {
        layer
            .iter()
            .map(|run| {
                (
                    run.range.start.to_offset(&snapshot)..run.range.end.to_offset(&snapshot),
                    run.mid,
                )
            })
            .collect()
    }))
}

/// `buffer`'s layers in LF offsets, for painting, None when it has no marks.
fn lf_layers(buffer: &Entity<Buffer>, cx: &App) -> Option<[Vec<Range<usize>>; LAYERS]> {
    Some(stored_runs(buffer, cx)?.map(|layer| {
        layer
            .into_iter()
            .map(|(range, _)| range)
            .filter(|range| range.start < range.end)
            .collect()
    }))
}

/// The view offset of a stored end: `lf`'s, or the LF of the CR LF there when `mid` and that
/// break is still a CR LF.
fn view_offset(view: &npp_core::doc::View, lf: usize, mid: bool) -> usize {
    let at = view.to_view(lf);
    let bytes = view.text().as_bytes();
    if mid && bytes.get(at) == Some(&b'\r') && bytes.get(at + 1) == Some(&b'\n') {
        at + 1
    } else {
        at
    }
}

#[cfg(test)]
thread_local! {
    static JOIN_PROBES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// After an edit that deleted text, two runs it brought together become one, as Scintilla
/// merges equal runs a deletion joins (`RunStyles::DeleteRange`, `RunStyles.cxx:235-253`), so
/// what is typed at the join is inside the run (`InsertSpace`, `:199-224`). An edit replacing
/// the text between two runs is Scintilla's deletion, then its insertion: its new text joins
/// them too.
fn join_runs(buffer: &Entity<Buffer>, cx: &mut App) {
    let snapshot = buffer.read(cx).text_snapshot();
    let joined = cx.update_global(|registry: &mut Registry, _| {
        let Some(stored) = registry.documents.get_mut(&buffer.entity_id()) else {
            return false;
        };
        let deletions: Vec<Range<usize>> = snapshot
            .edits_since::<usize>(stored.since.version())
            .filter(|edit| !edit.old.is_empty())
            .map(|edit| edit.new)
            .collect();
        stored.since = snapshot.clone();
        if deletions.is_empty() {
            return false;
        }
        let mut joined = false;
        for layer in &mut stored.layers {
            for edit in &deletions {
                let start_of = |run: &Run| {
                    #[cfg(test)]
                    JOIN_PROBES.with(|p| p.set(p.get() + 1));
                    run.range.start.to_offset(&snapshot)
                };
                let offsets = |run: &Run| {
                    #[cfg(test)]
                    JOIN_PROBES.with(|p| p.set(p.get() + 1));
                    run.range.start.to_offset(&snapshot)..run.range.end.to_offset(&snapshot)
                };
                let left_idx = layer.partition_point(|run| start_of(run) < edit.start);
                let left = left_idx.checked_sub(1).filter(|&i| {
                    let run = &layer[i];
                    let range = offsets(run);
                    !run.mid[1] && range.end == edit.start && range.start < range.end
                });
                let right_start = layer.partition_point(|run| start_of(run) < edit.end);
                let mut right = None;
                for (offset, run) in layer[right_start..].iter().enumerate() {
                    let range = offsets(run);
                    if range.start > edit.end {
                        break;
                    }
                    if !run.mid[0] && range.start == edit.end && range.start < range.end {
                        right = Some(right_start + offset);
                        break;
                    }
                }
                if let (Some(left), Some(right)) = (left, right)
                    && left != right
                {
                    let removed = layer.remove(right);
                    let left = &mut layer[if right < left { left - 1 } else { left }];
                    left.range.end = removed.range.end;
                    left.mid[1] = removed.mid[1];
                    joined = true;
                }
            }
        }
        joined
    });
    if joined {
        paint(buffer, cx);
    }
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
pub(crate) fn bookmark_rows(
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

/// Bookmarks the rows of `now` not in `before` and removes those of `before` not in `now`:
/// every bookmark of a removed row with `every` (`SCI_MARKERDELETEALL`), one otherwise
/// (`SCI_MARKERDELETE`). Zed keeps bookmarks of files only: an untitled document gets none.
pub(crate) fn set_bookmark_rows(
    editor: &Entity<Editor>,
    buffer: &Entity<Buffer>,
    every: bool,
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
        let removing = before.contains(&row);
        store.update(cx, |store, cx| {
            if !removing {
                store.toggle_bookmark(buffer.clone(), anchor, String::new(), cx);
                return;
            }
            // Two land on one row after lines join. Clearing the whole document deletes each
            // marker (`FindReplaceDlg.cpp:4869-4875`, `Document.cxx:497-501`); clearing In
            // selection deletes one per line (`:4845-4866`).
            while store.find_bookmark(buffer, anchor, cx).is_some() {
                store.toggle_bookmark(buffer.clone(), anchor, String::new(), cx);
                if !every {
                    break;
                }
            }
        });
    }
}

/// Runs `rule` on `editor`'s document: its marks over the view, its selections and its caret
/// (`SCI_GETCURRENTPOS`) in view offsets. Then stores the marks, sets the bookmarks they hold,
/// paints every editor of the document and selects what `rule` returns. A row whose bookmark
/// `rule` removed loses every bookmark on it with `every`, one otherwise. None, with nothing
/// done, where `find::with_view` cannot search.
fn with_marks<R>(
    editor: &Entity<Editor>,
    every: bool,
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
    let stored = stored_runs(&buffer, cx).unwrap_or_default();
    let rows = bookmark_rows(editor, &buffer, cx);
    let (layers, now, result) = find::with_view(editor, window, cx, |engine, selections| {
        let mut marks = Marks::new(engine.view.text().len());
        for (layer, runs) in stored.iter().enumerate() {
            for (range, mid) in runs {
                let start = view_offset(&engine.view, range.start, mid[0]);
                let end = view_offset(&engine.view, range.end, mid[1]);
                if start < end {
                    marks.layers[layer].fill(start..end);
                }
            }
        }
        marks.bookmarks = rows.clone();
        let caret = engine.view.to_view(caret);
        let (select, result) = rule(engine, &mut marks, selections, caret);
        let layers = marks.layers.each_ref().map(|layer| {
            layer
                .runs()
                .iter()
                .map(|run| {
                    let mid = |at: usize| engine.view.to_view(engine.view.to_lf(at)) != at;
                    (
                        engine.view.to_lf(run.start)..engine.view.to_lf(run.end),
                        [mid(run.start), mid(run.end)],
                    )
                })
                .collect::<Vec<LfRun>>()
        });
        (select, (layers, marks.bookmarks, result))
    })?;
    let snapshot = buffer.read(cx).text_snapshot();
    let anchors = layers.map(|layer| {
        layer
            .into_iter()
            .map(|(range, mid)| Run {
                // An end inside a CR LF is the break itself, after the text before it: what is
                // typed there goes before the break, so the end moves with it (a run over only
                // the CR keeps it, `RunStyles::InsertSpace`, `RunStyles.cxx:199-224`).
                range: snapshot.anchor_after(range.start)..if mid[1] {
                    snapshot.anchor_after(range.end)
                } else {
                    snapshot.anchor_before(range.end)
                },
                mid,
            })
            .collect::<Vec<_>>()
    });
    let edits = cx.subscribe(&buffer, |buffer, event: &language::BufferEvent, cx| {
        if matches!(event, language::BufferEvent::Edited { .. }) {
            join_runs(&buffer, cx);
        }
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
                    since: snapshot,
                    _edits: edits,
                },
            );
        }
    });
    set_bookmark_rows(editor, &buffer, every, &rows, &now, cx);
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
    with_marks(editor, true, window, cx, |engine, marks, selections, _| {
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
    with_marks(
        editor,
        !options.in_selection,
        window,
        cx,
        |engine, marks, selections, _| {
            marks.clear(
                engine.view.text(),
                options,
                bookmark_line,
                selections.main(),
            );
            (None, ())
        },
    );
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
    let copied = with_marks(editor, true, window, cx, |engine, marks, _, _| {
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
    with_marks(editor, true, window, cx, |_, marks, _, caret| {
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
/// `style` everywhere, matching case and whole words as `config.xml`'s `MarkAll` `matchCase` and
/// `wholeWordOnly` say (`_markAllCaseSensitive`, `_markAllWordOnly`, `FindReplaceDlg.cpp:
/// 3326-3327`; `Parameters.cpp:6270-6273`, defaults off and on, `Parameters.h:775-776`).
pub(crate) fn mark_token(editor: &Entity<Editor>, style: usize, window: &mut Window, cx: &mut App) {
    let (match_case, whole_word) = cx
        .try_global::<crate::preferences::Preferences>()
        .map(|preferences| {
            let on = |attr| preferences.config.value("MarkAll", Some(attr)) == Some("yes");
            (on("matchCase"), on("wholeWordOnly"))
        })
        .unwrap_or((false, true));
    with_marks(
        editor,
        true,
        window,
        cx,
        |engine, marks, mut selections, _| {
            let (text, expanded) = selections.take_text(engine, usize::MAX);
            if !text.is_empty()
                && let Err(error) =
                    marks.mark_token(&mut engine.searcher, style, &text, match_case, whole_word)
            {
                log::error!("Style all occurrences of token: {error}");
            }
            (expanded.then_some(selections), ())
        },
    );
}

/// Style one token (`IDM_SEARCH_MARKONEEXT1`…`5`, `NppCommands.cpp:1748-1779`): the main
/// selection, or the caret's word, filled in `style`.
pub(crate) fn mark_one(editor: &Entity<Editor>, style: usize, window: &mut Window, cx: &mut App) {
    with_marks(
        editor,
        true,
        window,
        cx,
        |engine, marks, selections, caret| {
            let mut range = selections.main();
            if range.is_empty() {
                range = word_at(engine.view.text(), caret);
            }
            marks.layers[style].fill(range);
            (None, ())
        },
    );
}

/// Clear style 1 to 5 (`IDM_SEARCH_UNMARKALLEXT1`…`5`, `:1781-1801`), or with None all five
/// (`IDM_SEARCH_CLEARALLMARKS`, `:1853-1861`), never the Mark tab's layer.
pub(crate) fn clear_style(
    editor: &Entity<Editor>,
    style: Option<usize>,
    window: &mut Window,
    cx: &mut App,
) {
    with_marks(editor, true, window, cx, |_, marks, _, _| {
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

    /// `config.xml`'s `MarkAll` `matchCase` and `wholeWordOnly` (`FindReplaceDlg.cpp:3326-3327`)
    /// rule Style all occurrences of token: matching case and any part of a word, `foobar`'s
    /// `foo` is marked and `Foo` is not.
    #[gpui::test]
    async fn style_all_token_follows_the_mark_all_options(cx: &mut TestAppContext) {
        let (window, _, editor, _folder) = open(b"foo bar foo\nfoobar Foo\n", cx).await;
        cx.update(|cx| {
            let preferences = cx.global_mut::<crate::preferences::Preferences>();
            assert!(preferences.change("MarkAll", Some("matchCase"), "yes"));
            assert!(preferences.change("MarkAll", Some("wholeWordOnly"), "no"));
        });
        select(window, &editor, 0..3, cx);
        send(window, command("IDM_SEARCH_MARKALLEXT1"), cx);
        assert_eq!(super::tests::runs(&editor, 1, cx), [0..3, 8..11, 12..15]);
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

    fn mark_all_of(
        window: WindowHandle<MultiWorkspace>,
        query: &str,
        set: impl FnOnce(&mut npp_core::search::dialog::Dialog),
        cx: &mut TestAppContext,
    ) {
        send(window, command("IDM_SEARCH_MARK"), cx);
        let state = crate::find_window::tests::state(cx);
        state.update(cx, |state, _| set(&mut state.dialog));
        crate::find_window::tests::type_query(query, cx);
        crate::find_window::tests::in_find_window(crate::find_window::MarkAll, cx);
    }

    fn edit(editor: &Entity<Editor>, range: Range<usize>, text: &str, cx: &mut TestAppContext) {
        let buffer = cx
            .read(|cx| editor.read(cx).buffer().read(cx).as_singleton())
            .expect("one document");
        buffer.update(cx, |buffer, cx| buffer.edit([(range, text)], None, cx));
        cx.run_until_parked();
    }

    /// Two marked runs an edit joins become one, as Scintilla merges them when the text between
    /// is deleted (`RunStyles::DeleteRange`, `RunStyles.cxx:235-253`), so text typed at the join
    /// is inside the run and marked (`InsertSpace`, `:199-224`); so is text replacing the gap in
    /// one edit, which Scintilla makes as a deletion, then an insertion. Text typed at the end of
    /// a run with no run after it stays unmarked.
    #[gpui::test]
    async fn joined_runs_mark_text_typed_at_the_join(cx: &mut TestAppContext) {
        let (window, _, editor, _folder) = open(b"cat cat cat\n", cx).await;
        mark_all_of(window, "cat", |_| {}, cx);
        assert_eq!(runs(&editor, FOUND, cx), [0..3, 4..7, 8..11]);
        edit(&editor, 3..4, "", cx);
        edit(&editor, 3..3, "x", cx);
        assert_eq!(runs(&editor, FOUND, cx), [0..7, 8..11]);
        edit(&editor, 7..8, "yy", cx);
        assert_eq!(runs(&editor, FOUND, cx), [0..12]);
        assert_eq!(painted(window, &editor, FOUND, cx), [(0, 0)..(0, 12)]);
        edit(&editor, 12..12, "z", cx);
        assert_eq!(
            runs(&editor, FOUND, cx),
            [0..12],
            "typed after the last run"
        );
    }

    /// Clear all marks with Bookmark line over the whole document deletes every bookmark
    /// (`clearMarks`, `FindReplaceDlg.cpp:4869-4875`; `SCI_MARKERDELETEALL`, `Document.cxx:
    /// 497-501`), two on one line after a join included.
    #[gpui::test]
    async fn clear_all_marks_removes_every_bookmark(cx: &mut TestAppContext) {
        use npp_core::search::dialog::Check;
        let (window, _, editor, _folder) = open(b"a\nb\n", cx).await;
        mark_all_of(
            window,
            "[ab]",
            |dialog| {
                dialog.set_mode(npp_core::search::Mode::Regex);
                dialog.toggle(Check::BookmarkLine, true);
            },
            cx,
        );
        assert_eq!(bookmarks(&editor, cx), [0, 1]);
        edit(&editor, 1..2, "", cx);
        crate::find_window::tests::in_find_window(crate::find_window::ClearMarks, cx);
        assert_eq!(bookmark_count(&editor, cx), 0);
    }

    /// Clear all marks with In selection and Bookmark line deletes one bookmark from each line
    /// of the selection (`SCI_MARKERDELETE`, `FindReplaceDlg.cpp:4845-4866`): of the two a join
    /// left on one line, one stays.
    #[gpui::test]
    async fn scoped_clear_removes_one_bookmark_of_a_joined_line(cx: &mut TestAppContext) {
        use npp_core::search::dialog::Check;
        let (window, _, editor, _folder) = open(b"a\nb\n", cx).await;
        mark_all_of(
            window,
            "[ab]",
            |dialog| {
                dialog.set_mode(npp_core::search::Mode::Regex);
                dialog.toggle(Check::BookmarkLine, true);
            },
            cx,
        );
        edit(&editor, 1..2, "", cx);
        assert_eq!(bookmark_count(&editor, cx), 2);
        select(window, &editor, 0..2, cx);
        send(window, command("IDM_SEARCH_MARK"), cx);
        let state = crate::find_window::tests::state(cx);
        state.update(cx, |state, _| state.dialog.toggle(Check::InSelection, true));
        assert!(cx.read(|cx| state.read(cx).dialog.checked(Check::InSelection)));
        crate::find_window::tests::in_find_window(crate::find_window::ClearMarks, cx);
        assert_eq!(bookmark_count(&editor, cx), 1);
    }

    /// Text typed just before a mark that covers only the CR of a CR LF goes before it, and the
    /// mark stays on the CR (`RunStyles::InsertSpace`, `RunStyles.cxx:199-224`).
    #[gpui::test]
    async fn typing_before_a_cr_only_mark_keeps_it(cx: &mut TestAppContext) {
        use npp_core::search::dialog::Check;
        let (window, _, editor, _folder) = open(b"ab\r\ncd", cx).await;
        mark_all_of(
            window,
            "\\r",
            |dialog| {
                dialog.set_mode(npp_core::search::Mode::Extended);
                dialog.toggle(Check::Purge, true);
            },
            cx,
        );
        edit(&editor, 2..2, "x", cx);
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("kept".to_owned()));
        crate::find_window::tests::in_find_window(crate::find_window::CopyMarked, cx);
        assert_eq!(clipboard(cx), "\r");
    }

    /// Copy Marked Text copies the exact view span of each run (`markedTextToClipboard`,
    /// `ScintillaEditView.cpp:4765-4787`): a mark over the CR of a CR LF alone copies "\r", one
    /// over its LF alone copies "\n".
    #[gpui::test]
    async fn copy_keeps_marks_inside_a_crlf(cx: &mut TestAppContext) {
        use npp_core::search::dialog::Check;
        let (window, _, editor, _folder) = open(b"ab\r\ncd", cx).await;
        let extended = |dialog: &mut npp_core::search::dialog::Dialog| {
            dialog.set_mode(npp_core::search::Mode::Extended);
            dialog.toggle(Check::Purge, true);
        };
        for (query, copied) in [("\\r", "\r"), ("\\n", "\n")] {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string("kept".to_owned()));
            mark_all_of(window, query, extended, cx);
            crate::find_window::tests::in_find_window(crate::find_window::CopyMarked, cx);
            assert_eq!(clipboard(cx), copied, "{query}");
        }
        let _ = editor;
    }

    /// How many bookmarks `editor`'s document holds, two on one row counted twice.
    fn bookmark_count(editor: &Entity<Editor>, cx: &mut TestAppContext) -> usize {
        cx.update(|cx| {
            let buffer = editor
                .read(cx)
                .buffer()
                .read(cx)
                .as_singleton()
                .expect("one document");
            let store = editor
                .read(cx)
                .project()
                .expect("a project")
                .read(cx)
                .bookmark_store();
            let snapshot = buffer.read(cx).text_snapshot();
            let range = snapshot.anchor_before(0usize)..snapshot.anchor_after(snapshot.len());
            store.update(cx, |store, cx| {
                store
                    .bookmarks_for_buffer(buffer.clone(), range, &snapshot, cx)
                    .len()
            })
        })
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

    /// Deleting between two of 5,000 marked runs rejoins them by binary search without scanning
    /// every stored run.
    #[gpui::test]
    async fn join_runs_touches_only_runs_overlapping_deleted_range(cx: &mut TestAppContext) {
        let text = "ab ".repeat(5_000);
        let (window, _, editor, _folder) = open(text.as_bytes(), cx).await;
        mark_all_of(window, "ab", |_| {}, cx);
        assert_eq!(runs(&editor, FOUND, cx).len(), 5_000);
        super::JOIN_PROBES.with(|p| p.set(0));
        // Delete the space between run 2500 (7500..7502) and run 2501 (7503..7505).
        edit(&editor, 7502..7503, "", cx);
        let probes = super::JOIN_PROBES.with(|p| p.get());
        assert_eq!(runs(&editor, FOUND, cx).len(), 4_999);
        assert!(
            probes <= 128,
            "expected binary search (<= 128 probes), got {probes}"
        );
    }
}
