//! Smart highlighting (03-editing, EDIT-SMART-1): after each selection change or edit, every
//! occurrence of the selected word is painted in the *Smart HighLighting* colour
//! (`NppNotification.cpp:458-511`, `SmartHighlighter::highlightView`), by
//! `npp_core::smart_highlight`'s rules. Zed's own `selection_highlight` is off
//! (`preferences::zed_settings`), so only this paints occurrences.

use std::collections::HashMap;
use std::ops::Range;

use editor::{
    DisplayPoint, Editor, EditorEvent, HighlightKey, MultiBufferOffset, display_map::DisplayRow,
};
use gpui::{App, Context, Entity, EntityId, Global, Hsla, Window};
use npp_core::search::marks::LAYERS;
use npp_core::smart_highlight::{self as smart, MAX_VISIBLE_LINES, Settings};
use text::{Bias, Point};

use crate::preferences::Preferences;

/// Rows scanned when the editor has not been laid out yet.
const UNLAID_ROWS: f64 = 100.;

/// The word each editor's layer shows and the lines it was searched over, so a scroll repaints
/// the same word over the lines that came into view.
#[derive(Default)]
struct Painted(HashMap<EntityId, Shown>);

impl Global for Painted {}

struct Shown {
    word: String,
    whole_word: bool,
    match_case: bool,
    searched: Range<usize>,
}

/// The background layer smart highlighting paints, a key no linked Zed crate writes
/// (`search_seams::borrowed_keys_paint_six_layers`): after the marks' six and the incremental
/// bar's Highlight all (`incremental::HIGHLIGHT`).
pub(crate) const KEY: HighlightKey = HighlightKey::HighlightsTreeView(LAYERS + 1);

/// *Smart HighLighting*'s `bgColor` (indicator 29, `SCE_UNIVERSAL_FOUND_STYLE_SMART`), drawn as a
/// round box with alpha 100 of 255 (`ScintillaEditView.cpp:443`, `:454`); `stylers.model.xml`'s
/// `00FF00` where the styles set none.
pub(crate) fn colour(cx: &App) -> Hsla {
    let [r, g, b] = crate::highlight::widget("Smart HighLighting", cx)
        .and_then(|style| style.bg.rgb())
        .unwrap_or([0x00, 0xFF, 0x00]);
    gpui::rgba(u32::from_be_bytes([r, g, b, 100])).into()
}

/// Every full editor of one document repaints on its own selection changes, edits, and scrolls.
pub(crate) fn init(cx: &mut App) {
    cx.observe_new(|editor: &mut Editor, window, cx: &mut Context<Editor>| {
        if !editor.mode().is_full() || editor.buffer().read(cx).as_singleton().is_none() {
            return;
        }
        let Some(window) = window else {
            return;
        };
        let handle = window.window_handle();
        cx.subscribe_self(move |_, event: &EditorEvent, cx| {
            let scrolled = match event {
                EditorEvent::SelectionsChanged { .. } | EditorEvent::BufferEdited => false,
                EditorEvent::ScrollPositionChanged { .. } => true,
                _ => return,
            };
            let editor = cx.entity();
            cx.defer(move |cx| {
                handle
                    .update(cx, |_, window, cx| {
                        if scrolled {
                            follow_scroll(&editor, window, cx);
                        } else {
                            refresh(&editor, window, cx);
                        }
                    })
                    .ok();
            });
        })
        .detach();
        let editor_id = cx.entity_id();
        cx.on_release(move |_, cx| {
            if cx.has_global::<Painted>() {
                cx.global_mut::<Painted>().0.remove(&editor_id);
            }
        })
        .detach();
    })
    .detach();
}

/// A scroll (`SCN_UPDATEUI` with `SC_UPDATE_V_SCROLL`, `NppNotification.cpp:435-486`) repaints
/// the word `editor` shows over its newly visible lines; an empty layer stays empty.
fn follow_scroll(editor: &Entity<Editor>, window: &mut Window, cx: &mut App) {
    let id = editor.entity_id();
    let Some((word, whole_word, match_case, searched)) = cx
        .try_global::<Painted>()
        .and_then(|painted| painted.0.get(&id))
        .map(|shown| {
            (
                shown.word.clone(),
                shown.whole_word,
                shown.match_case,
                shown.searched.clone(),
            )
        })
    else {
        return;
    };
    if searched == visible_range(editor, cx) {
        return;
    }
    paint(editor, &word, whole_word, match_case, window, cx);
}

/// Empties `editor`'s layer and forgets its word.
fn clear(editor: &Entity<Editor>, cx: &mut App) {
    if cx.has_global::<Painted>() {
        cx.global_mut::<Painted>().0.remove(&editor.entity_id());
    }
    editor.update(cx, |editor, cx| editor.clear_background_highlights(KEY, cx));
}

/// `highlightView(notifyView, anotherView)`: clears `editor`'s layer, then paints its main
/// selection's occurrences within the visible lines (at most 400) when the rules take it, and
/// with `onAnotherView` the other panes' active editors too (`SmartHighlighter.cpp:21, 36-39, 99-180`).
pub(crate) fn refresh(editor: &Entity<Editor>, window: &mut Window, cx: &mut App) {
    let Some(preferences) = cx.try_global::<Preferences>() else {
        return;
    };
    let settings = Settings::from_config(&preferences.config);
    let find = find_rules(cx);
    let (whole_word, match_case) = settings.rules(find);
    let others = if settings.on_another_view {
        other_views(editor, cx)
    } else {
        Vec::new()
    };
    let buffer = |editor: &Entity<Editor>, cx: &App| {
        editor
            .read(cx)
            .buffer()
            .read(cx)
            .as_singleton()
            .map(|b| b.entity_id())
    };
    let own = buffer(editor, cx);
    // Another view of a different document loses its old highlight (`:105-113`, `:170-174`).
    for other in &others {
        if buffer(other, cx) != own {
            clear(other, cx);
        }
    }
    // `allowSmartHilite` (VIEW-LARGE-1, `NppNotification.cpp:458,477`).
    let allowed = own.is_none_or(|buffer| {
        crate::documents::large_file::allows(
            buffer,
            crate::documents::Documents::allow_smart_hilite,
            cx,
        )
    });
    let word = if settings.enabled && allowed {
        selected_word(editor, whole_word, window, cx)
    } else {
        None
    };
    if let Some(word) = word {
        paint(editor, &word, whole_word, match_case, window, cx);
        for other in others {
            paint(&other, &word, whole_word, match_case, window, cx);
        }
        return;
    }
    clear(editor, cx);
}

/// The Find dialog's Match whole word only and Match case (`FindHistory::_isMatchWord`,
/// `_isMatchCase`): its live values once it was opened, else `config.xml`'s.
fn find_rules(cx: &App) -> (bool, bool) {
    if let Some(dialog) = crate::find_window::dialog(cx) {
        let history = &dialog.read(cx).dialog.history;
        return (history.match_word, history.match_case);
    }
    let yes = |attr| {
        cx.try_global::<Preferences>()
            .and_then(|p| p.config.value("FindHistory", Some(attr)))
            == Some("yes")
    };
    (yes("matchWord"), yes("matchCase"))
}

/// The active editors of `editor`'s workspace's other panes (Notepad++'s other view).
fn other_views(editor: &Entity<Editor>, cx: &App) -> Vec<Entity<Editor>> {
    let Some(workspace) = editor.read(cx).workspace() else {
        return Vec::new();
    };
    workspace
        .read(cx)
        .panes()
        .iter()
        .filter_map(|pane| pane.read(cx).active_item()?.downcast::<Editor>())
        .filter(|other| other != editor)
        .collect()
}

/// The main selection's text when the rules take it, in the view's characters.
fn selected_word(
    editor: &Entity<Editor>,
    whole_word: bool,
    window: &mut Window,
    cx: &mut App,
) -> Option<String> {
    let caret = editor.update(cx, |editor, cx| {
        let display = editor.display_snapshot(cx);
        let main = editor.selections.newest::<MultiBufferOffset>(&display);
        (!main.is_empty()).then(|| main.head().0)
    })?;
    crate::find::with_view(editor, window, cx, |engine, selections| {
        let caret = engine.view.to_view(caret);
        let word = smart::word(engine.view.text(), selections.main(), caret, whole_word)
            .map(str::to_owned);
        (None, word)
    })
    .flatten()
}

/// The LF byte range of the lines on `editor`'s screen: the buffer lines of the first visible
/// display row and the `min(rows on screen, 400)` rows after it (`SmartHighlighter.cpp:21, 36-39`).
fn visible_range(editor: &Entity<Editor>, cx: &mut App) -> Range<usize> {
    editor.update(cx, |editor, cx| {
        let top = editor.scroll_position(cx).y.max(0.);
        let rows = editor.visible_line_count().unwrap_or(UNLAID_ROWS);
        let display = editor.display_snapshot(cx);
        let last_drow = display.max_point().row().0;
        let row_of = |display_row: f64| {
            let display_row = (display_row as u32).min(last_drow);
            DisplayPoint::new(DisplayRow(display_row), 0)
                .to_point(&display)
                .row
        };
        let span = rows.ceil().min(f64::from(MAX_VISIBLE_LINES));
        let first = row_of(top.floor());
        let last = row_of(top.floor() + span);
        let buffer = display.buffer_snapshot();
        let start = buffer.point_to_offset(Point::new(first, 0)).0;
        let end = buffer
            .point_to_offset(buffer.clip_point(Point::new(last, u32::MAX), Bias::Left))
            .0;
        start..end.max(start)
    })
}

/// Paints every occurrence of `word` in `editor`'s visible lines on `editor`, and remembers it.
fn paint(
    editor: &Entity<Editor>,
    word: &str,
    whole_word: bool,
    match_case: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let vis = visible_range(editor, cx);
    let hits = crate::find::with_view(editor, window, cx, |engine, _| {
        let view_range = engine.view.to_view(vis.start)..engine.view.to_view(vis.end);
        let hits = smart::occurrences(
            &mut engine.searcher,
            word,
            whole_word,
            match_case,
            view_range,
        )
        .unwrap_or_default();
        let lf: Vec<Range<usize>> = hits
            .into_iter()
            .map(|hit| engine.view.to_lf(hit.start)..engine.view.to_lf(hit.end))
            .collect();
        (None, lf)
    })
    .unwrap_or_default();
    cx.default_global::<Painted>().0.insert(
        editor.entity_id(),
        Shown {
            word: word.to_owned(),
            whole_word,
            match_case,
            searched: vis,
        },
    );
    let colour = colour(cx);
    editor.update(cx, |editor, cx| {
        if hits.is_empty() {
            editor.clear_background_highlights(KEY, cx);
            return;
        }
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let anchors: Vec<_> = hits
            .iter()
            .map(|range| {
                snapshot.anchor_after(MultiBufferOffset(range.start))
                    ..snapshot.anchor_before(MultiBufferOffset(range.end))
            })
            .collect();
        editor.highlight_background(KEY, &anchors, move |_, _| colour, cx);
    });
}

#[cfg(test)]
mod tests;
