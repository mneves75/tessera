//! The edge's background mode (03-editing, EDIT-EDGE-1): with one `edgeMultiColumnPos` column and
//! `isEdgeBgMode`, the text of each line from that column on is painted in *Edge colour*
//! (`EDGE_BACKGROUND`, `NppBigSwitch.cpp:3919-3926`), by `npp_core::view_style::edge_start`.
//! The line mode is Zed's wrap guides (`preferences::zed_settings`).

use editor::{Editor, EditorEvent, HighlightKey, MultiBufferOffset};
use gpui::{App, Context, Entity, Hsla};
use npp_core::search::marks::LAYERS;
use text::Point;
use workspace::MultiWorkspace;

use crate::preferences::Preferences;

/// The background layer the edge paints: after the marks', the incremental bar's and smart
/// highlighting's (`smart_highlight::KEY`).
pub(crate) const KEY: HighlightKey = HighlightKey::HighlightsTreeView(LAYERS + 2);

/// *Edge colour*'s `fgColor` (`SCI_SETEDGECOLOUR`), light grey where unset (`colors.h:39`).
pub(crate) fn colour(cx: &App) -> Hsla {
    let [r, g, b] = crate::highlight::widget("Edge colour", cx)
        .and_then(|style| style.fg.rgb())
        .unwrap_or([0xC0, 0xC0, 0xC0]);
    gpui::rgb(u32::from_be_bytes([0, r, g, b])).into()
}

pub(crate) fn init(cx: &mut App) {
    cx.observe_new(|editor: &mut Editor, _, cx: &mut Context<Editor>| {
        if !editor.mode().is_full() || editor.buffer().read(cx).as_singleton().is_none() {
            return;
        }
        cx.subscribe_self(|_, event: &EditorEvent, cx| {
            if matches!(event, EditorEvent::BufferEdited) {
                let editor = cx.entity();
                cx.defer(move |cx| paint(&editor, cx));
            }
        })
        .detach();
        let editor = cx.entity();
        cx.defer(move |cx| paint(&editor, cx));
    })
    .detach();
}

/// Every open document editor, in every window.
pub(crate) fn editors(cx: &App) -> Vec<Entity<Editor>> {
    cx.windows()
        .into_iter()
        .filter_map(|window| window.downcast::<MultiWorkspace>())
        .filter_map(|window| window.read(cx).ok())
        .flat_map(|multi| multi.workspace().read(cx).items_of_type::<Editor>(cx))
        .collect()
}

/// Paints every open editor again, after `config.xml` changed.
pub(crate) fn refresh_all(cx: &mut App) {
    for editor in editors(cx) {
        paint(&editor, cx);
    }
}

/// The edge column, when the background mode is on.
fn column(cx: &App) -> Option<usize> {
    let config = &cx.try_global::<Preferences>()?.config;
    crate::preferences::edge_background(config)
        .then(|| crate::preferences::edge_columns(config).first().copied())
        .flatten()
}

fn paint(editor: &Entity<Editor>, cx: &mut App) {
    let Some(buffer) = editor.read(cx).buffer().read(cx).as_singleton() else {
        return;
    };
    let Some(column) = column(cx) else {
        editor.update(cx, |editor, cx| editor.clear_background_highlights(KEY, cx));
        return;
    };
    let snapshot = buffer.read(cx).snapshot();
    let tab = snapshot.settings_at(0, cx).tab_size.get() as usize;
    let mut ranges = Vec::new();
    for row in 0..=snapshot.max_point().row {
        let start = Point::new(row, 0);
        let end = Point::new(row, snapshot.line_len(row));
        let line: String = snapshot.text_for_range(start..end).collect();
        if let Some(at) = npp_core::view_style::edge_start(&line, column, tab) {
            let start = snapshot.point_to_offset(start);
            ranges.push(start + at..start + line.len());
        }
    }
    let colour = colour(cx);
    editor.update(cx, |editor, cx| {
        if ranges.is_empty() {
            editor.clear_background_highlights(KEY, cx);
            return;
        }
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let anchors: Vec<_> = ranges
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
mod tests {
    use crate::find::tests::open;
    use gpui::TestAppContext;

    /// EDIT-EDGE-1: one column in background mode paints each line's text from that column on;
    /// turning the mode off clears it.
    #[gpui::test]
    async fn the_background_mode_paints_past_the_column(cx: &mut TestAppContext) {
        let (window, _, editor, _folder) = open(b"abcdef\nab\n\tabc\n", cx).await;
        let set = |raw: &str, mode: &str, cx: &mut TestAppContext| {
            cx.update(|cx| {
                let preferences = cx.global_mut::<crate::preferences::Preferences>();
                let attr = Some("edgeMultiColumnPos");
                assert!(preferences.change("ScintillaPrimaryView", attr, raw));
                assert!(preferences.change("ScintillaPrimaryView", Some("isEdgeBgMode"), mode));
                crate::preferences::apply(cx);
            });
            cx.run_until_parked();
        };
        let painted = |cx: &mut TestAppContext| {
            window
                .update(cx, |_, window, cx| {
                    let colour = super::colour(cx);
                    editor.update(cx, |editor, cx| {
                        editor
                            .all_text_background_highlights(window, cx)
                            .into_iter()
                            .filter(|(_, painted)| *painted == colour)
                            .map(|(range, _)| {
                                (range.start.row().0, range.start.column())
                                    ..(range.end.row().0, range.end.column())
                            })
                            .collect::<Vec<_>>()
                    })
                })
                .expect("window")
        };
        assert!(painted(cx).is_empty(), "no edge by default");
        set("4", "yes", cx);
        // Display columns: the tab of row 2 reaches column 4, so `abc` is past the edge.
        assert_eq!(painted(cx), [(0, 4)..(0, 6), (2, 4)..(2, 7)]);
        set("4 8", "yes", cx);
        assert!(painted(cx).is_empty(), "two columns are lines");
        set("4", "no", cx);
        assert!(painted(cx).is_empty());
    }
}
