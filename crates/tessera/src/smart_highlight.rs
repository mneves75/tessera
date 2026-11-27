//! Smart highlighting (03-editing, EDIT-SMART-1): after each selection change or edit, every
//! occurrence of the selected word is painted in the *Smart HighLighting* colour
//! (`NppNotification.cpp:458-511`, `SmartHighlighter::highlightView`), by
//! `npp_core::smart_highlight`'s rules. Zed's own `selection_highlight` is off
//! (`preferences::zed_settings`), so only this paints occurrences.

use std::ops::Range;

use editor::{Editor, EditorEvent, HighlightKey, MultiBufferOffset};
use gpui::{App, Context, Entity, Hsla, Window};
use npp_core::search::marks::LAYERS;
use npp_core::smart_highlight::{self as smart, Settings};

use crate::preferences::Preferences;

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

/// Every full editor of one document repaints on its own selection changes and edits.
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
            if matches!(
                event,
                EditorEvent::SelectionsChanged { .. } | EditorEvent::BufferEdited
            ) {
                let editor = cx.entity();
                cx.defer(move |cx| {
                    handle
                        .update(cx, |_, window, cx| refresh(&editor, window, cx))
                        .ok();
                });
            }
        })
        .detach();
    })
    .detach();
}

/// `highlightView(notifyView, anotherView)`: clears `editor`'s layer, then paints its main
/// selection's occurrences when the rules take it, and with `onAnotherView` the other panes'
/// active editors too (`SmartHighlighter.cpp:99-180`).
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
            other.update(cx, |other, cx| other.clear_background_highlights(KEY, cx));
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
    let Some(word) = word else {
        editor.update(cx, |editor, cx| editor.clear_background_highlights(KEY, cx));
        return;
    };
    paint(editor, &word, whole_word, match_case, window, cx);
    for other in others {
        paint(&other, &word, whole_word, match_case, window, cx);
    }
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

/// Paints every occurrence of `word` in `editor`'s document on `editor`.
fn paint(
    editor: &Entity<Editor>,
    word: &str,
    whole_word: bool,
    match_case: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let hits = crate::find::with_view(editor, window, cx, |engine, _| {
        let hits = smart::occurrences(&mut engine.searcher, word, whole_word, match_case)
            .unwrap_or_default();
        let lf: Vec<Range<usize>> = hits
            .into_iter()
            .map(|hit| engine.view.to_lf(hit.start)..engine.view.to_lf(hit.end))
            .collect();
        (None, lf)
    })
    .unwrap_or_default();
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
