//! Clickable links (03-editing, EDIT-URL-1): Notepad++'s URL indicator and its double click
//! (`Notepad_plus::addHotSpot`, `Notepad_plus.cpp:3700-3790`; `SCN_DOUBLECLICK`,
//! `NppNotification.cpp:376-430`) over `npp_core::url`, with config.xml's `URL` and
//! `uriCustomizedSchemes`. Zed's own finder is off ([`NoUrlFinder`]), so Cmd-click, a force click
//! and Open URL take no link; only a plain double click opens one.

use std::sync::Arc;

use editor::display_map::{DisplayRow, HighlightKey};
use editor::hover_links::{DoubleClickHook, NoUrlFinder};
use editor::{DisplayPoint, Editor, EditorEvent, MultiBufferOffset};
use gpui::{App, Context, HighlightStyle, UnderlineStyle, Window, px};
use npp_core::url::{self, UrlMode};
use text::{Bias, Point};

/// The underline's layer: above the 256 keys the lexer styles own (`highlight.rs` clears only
/// those), numbered after `URL_INDIC` (8).
const URL_KEY: HighlightKey = HighlightKey::ConsoleAnsiHighlight(0x1_0008);

/// The rows marked past the last one shown when the editor has not been laid out yet.
const UNLAID_ROWS: f64 = 100.;

pub fn init(cx: &mut App) {
    cx.set_global(NoUrlFinder);
    cx.set_global(DoubleClickHook(Arc::new(double_click)));
    cx.observe_new(|editor: &mut Editor, window, cx| {
        if !editor.mode().is_full() {
            return;
        }
        let Some(window) = window else { return };
        // `addHotSpot` runs after an edit and a vertical scroll (`NppNotification.cpp:447-452`,
        // `:596-603`).
        cx.subscribe_in(&cx.entity(), window, |editor, _, event, window, cx| {
            if matches!(
                event,
                EditorEvent::BufferEdited | EditorEvent::ScrollPositionChanged { .. }
            ) {
                mark(editor, window, cx);
            }
        })
        .detach();
        mark(editor, window, cx);
    })
    .detach();
}

/// config.xml's `URL` and `uriCustomizedSchemes`, or the defaults without preferences.
fn settings(cx: &App) -> (UrlMode, String) {
    let config = cx
        .try_global::<crate::preferences::Preferences>()
        .map(|preferences| &preferences.config);
    let mode = UrlMode::from_config(config.and_then(|config| config.value("URL", None)));
    let schemes = config
        .and_then(|config| config.value("uriCustomizedSchemes", None))
        .unwrap_or(npp_core::formats::config::DEFAULT_URI_SCHEMES)
        .to_owned();
    (mode, schemes)
}

/// `addHotSpot` (`Notepad_plus.cpp:3696-3778`): the links of the rows shown, from the start of
/// the first to the end of the last (`getVisibleStartAndEndPosition`,
/// `ScintillaEditView.cpp:2798-2810`), underlined unless the mode hides the mark.
fn mark(editor: &mut Editor, _window: &mut Window, cx: &mut Context<Editor>) {
    editor.clear_highlights(URL_KEY, cx);
    let (mode, schemes) = settings(cx);
    if !mode.underlined() {
        return;
    }
    let top = editor.scroll_position(cx).y.max(0.);
    let rows = editor.visible_line_count().unwrap_or(UNLAID_ROWS);
    let display = editor.display_snapshot(cx);
    let last_row = display.max_point().row().0;
    let row_of = |display_row: f64| {
        let display_row = (display_row as u32).min(last_row);
        DisplayPoint::new(DisplayRow(display_row), 0)
            .to_point(&display)
            .row
    };
    let (first, last) = (row_of(top.floor()), row_of((top + rows).ceil()));
    let buffer = display.buffer_snapshot();
    let start = buffer.point_to_offset(Point::new(first, 0));
    let end = buffer.point_to_offset(buffer.clip_point(Point::new(last, u32::MAX), Bias::Left));
    let text: String = buffer.text_for_range(start..end).collect();
    let ranges: Vec<_> = url::find(&text, &schemes)
        .into_iter()
        .map(|range| {
            buffer.anchor_after(start + range.start)..buffer.anchor_before(start + range.end)
        })
        .collect();
    if ranges.is_empty() {
        return;
    }
    let underline = UnderlineStyle {
        thickness: px(1.),
        color: None,
        wavy: false,
    };
    editor.highlight_text_key(
        URL_KEY,
        ranges,
        HighlightStyle {
            underline: Some(underline),
            ..Default::default()
        },
        false,
        cx,
    );
}

/// `SCN_DOUBLECLICK` with no modifier (`NppNotification.cpp:376-430`): on a link, the caret goes
/// where the click was and the link opens with the system; anywhere else Zed selects the word.
fn double_click(
    editor: &mut Editor,
    offset: MultiBufferOffset,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> bool {
    let (mode, schemes) = settings(cx);
    if !mode.enabled() || !editor.mode().is_full() {
        return false;
    }
    let buffer = editor.buffer().read(cx).snapshot(cx);
    let row = buffer.offset_to_point(offset).row;
    let start = buffer.point_to_offset(Point::new(row, 0));
    let end = buffer.point_to_offset(buffer.clip_point(Point::new(row, u32::MAX), Bias::Left));
    let line: String = buffer.text_for_range(start..end).collect();
    let Some(link) = url::at(&line, offset.0 - start.0, &schemes) else {
        return false;
    };
    editor.change_selections(Default::default(), window, cx, |selections| {
        selections.select_ranges([offset..offset])
    });
    cx.open_url(&line[link]);
    true
}

#[cfg(test)]
mod tests {
    use editor::Editor;
    use gpui::{
        BorrowAppContext as _, Entity, Modifiers, MouseButton, Pixels, Point, TestAppContext,
        VisualTestContext,
    };

    use super::URL_KEY;

    struct Opened {
        _folder: tempfile::TempDir,
        editor: Entity<Editor>,
        /// A point at the middle of the editor's first row: on the link, whatever the gutter's
        /// width, since the line is one long link.
        on_link: Point<Pixels>,
        cx: VisualTestContext,
    }

    async fn link_document(link: &str, url_mode: &str, cx: &mut TestAppContext) -> Opened {
        crate::tests::isolate_zed_folders();
        let text = format!("{link}{}\nplain words here\n", "a".repeat(300));
        let (folder, _path, window, _buffer) =
            crate::tests::one_document("links.txt", text.as_bytes(), cx).await;
        cx.update(|cx| {
            cx.update_global::<crate::preferences::Preferences, _>(|preferences, _| {
                assert!(preferences.change("URL", None, url_mode));
            })
        });
        let editor = window
            .read_with(cx, |multi, cx| {
                multi.workspace().read(cx).active_item_as::<Editor>(cx)
            })
            .expect("window")
            .expect("an editor");
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        // A scroll marks the rows shown again (`addHotSpot` on SC_UPDATE_V_SCROLL), now with the
        // mode set above.
        cx.update(|window, cx| {
            editor.update(cx, |editor, cx| {
                editor.set_scroll_position(gpui::point(0., 0.5), window, cx);
                editor.set_scroll_position(gpui::point(0., 0.), window, cx);
            })
        });
        cx.run_until_parked();
        let bounds = editor
            .read_with(&cx, |editor, _| editor.last_bounds().copied())
            .expect("the editor is laid out");
        let on_link = gpui::point(
            bounds.origin.x + bounds.size.width * 0.5,
            bounds.origin.y + gpui::px(4.),
        );
        Opened {
            _folder: folder,
            editor,
            on_link,
            cx,
        }
    }

    fn double_click(cx: &mut VisualTestContext, at: Point<Pixels>) {
        for click_count in [1, 2] {
            cx.simulate_event(gpui::MouseDownEvent {
                button: MouseButton::Left,
                position: at,
                modifiers: Modifiers::none(),
                click_count,
                first_mouse: false,
            });
            cx.simulate_event(gpui::MouseUpEvent {
                button: MouseButton::Left,
                position: at,
                modifiers: Modifiers::none(),
                click_count,
            });
        }
        cx.run_until_parked();
    }

    fn selection(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> std::ops::Range<usize> {
        editor.update(cx, |editor, cx| {
            let display = editor.display_snapshot(cx);
            let newest = editor
                .selections
                .newest::<editor::MultiBufferOffset>(&display);
            newest.start.0..newest.end.0
        })
    }

    fn underlined(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> Vec<String> {
        editor.update(cx, |editor, cx| {
            let buffer = editor.buffer().read(cx).snapshot(cx);
            editor
                .text_highlights(URL_KEY, cx)
                .map(|(style, ranges)| {
                    assert!(style.underline.is_some(), "the mark is an underline");
                    ranges
                        .iter()
                        .map(|range| buffer.text_for_range(range.clone()).collect())
                        .collect()
                })
                .unwrap_or_default()
        })
    }

    /// EDIT-URL-1: Notepad++ rejects a port that is not a number (`Notepad_plus.cpp:3657-3661`),
    /// so no click opens it and it is not underlined; Zed's own finder (Cmd-hover, Cmd-click)
    /// took it.
    #[gpui::test]
    async fn a_link_notepad_plus_plus_rejects_opens_on_no_click(cx: &mut TestAppContext) {
        let mut opened = link_document("http://host:abc/", "2", cx).await;
        let (on_link, cx) = (opened.on_link, &mut opened.cx);
        cx.simulate_mouse_move(on_link, None, Modifiers::command());
        cx.run_until_parked();
        cx.simulate_click(on_link, Modifiers::command());
        cx.run_until_parked();
        double_click(cx, on_link);
        assert_eq!(cx.opened_url(), None);
        assert_eq!(underlined(&opened.editor, cx), Vec::<String>::new());
    }

    /// `SCN_DOUBLECLICK` with no modifier (`NppNotification.cpp:376-430`): the link opens and the
    /// caret goes where the click was, with nothing selected; the link is underlined
    /// (`urlUnderLineFg`, the default, `INDIC_PLAIN`).
    #[gpui::test]
    async fn a_double_click_opens_an_accepted_link(cx: &mut TestAppContext) {
        let mut opened = link_document("http://example.com/", "2", cx).await;
        let link = format!("http://example.com/{}", "a".repeat(300));
        let (on_link, editor, cx) = (opened.on_link, opened.editor.clone(), &mut opened.cx);
        assert_eq!(underlined(&editor, cx), std::slice::from_ref(&link));
        double_click(cx, on_link);
        assert_eq!(cx.opened_url(), Some(link.clone()));
        let caret = selection(&editor, cx);
        assert!(
            caret.is_empty() && caret.start > 0 && caret.start <= link.len(),
            "{caret:?}"
        );
    }

    /// Only the double click opens a link: a click or a Cmd-click on it opens nothing.
    #[gpui::test]
    async fn a_click_or_cmd_click_opens_no_link(cx: &mut TestAppContext) {
        let mut opened = link_document("https://example.com/", "2", cx).await;
        let (on_link, cx) = (opened.on_link, &mut opened.cx);
        cx.simulate_click(on_link, Modifiers::none());
        cx.simulate_mouse_move(on_link, None, Modifiers::command());
        cx.run_until_parked();
        cx.simulate_click(on_link, Modifiers::command());
        cx.run_until_parked();
        assert_eq!(cx.opened_url(), None);
    }

    /// `URL` 0 (`urlDisable`): nothing is marked and a double click selects the word, as on any
    /// text (`Notepad_plus.cpp:3722-3726`).
    #[gpui::test]
    async fn a_disabled_link_is_text(cx: &mut TestAppContext) {
        let mut opened = link_document("http://example.com/", "0", cx).await;
        let (on_link, editor, cx) = (opened.on_link, opened.editor.clone(), &mut opened.cx);
        assert_eq!(underlined(&editor, cx), Vec::<String>::new());
        double_click(cx, on_link);
        assert_eq!(cx.opened_url(), None);
        assert!(!selection(&editor, cx).is_empty(), "the word is selected");
    }

    /// `URL` 1 (`urlNoUnderLineFg`): the mark is hidden (`INDIC_HIDDEN`, `:3703`), and a double
    /// click still opens the link.
    #[gpui::test]
    async fn a_link_without_underline_still_opens(cx: &mut TestAppContext) {
        let mut opened = link_document("ftp://example.com/", "1", cx).await;
        let (on_link, editor, cx) = (opened.on_link, opened.editor.clone(), &mut opened.cx);
        assert_eq!(underlined(&editor, cx), Vec::<String>::new());
        double_click(cx, on_link);
        assert_eq!(
            cx.opened_url(),
            Some(format!("ftp://example.com/{}", "a".repeat(300)))
        );
    }
}
