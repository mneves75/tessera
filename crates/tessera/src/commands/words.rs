//! Word edges in a pane editor as Scintilla finds them, with Notepad++'s word characters
//! (`wordCharList`) and delimiter selection (`delimiterSelection`), chapter
//! `docs/spec/03-editing.md` EDIT-WORD-1. Zed's own word moves and double-click classify
//! characters by language, so Tessera performs them: the word keys run the Scintilla message the
//! macro recorder records for them, and a double-click's selection is replaced by Scintilla's.

use editor::{Editor, MultiBufferOffset};
use gpui::{
    Action, App, Entity, Global, InteractiveElement as _, Modifiers, MouseButton, MouseDownEvent,
    MouseUpEvent, WeakEntity, Window,
};
use workspace::Workspace;

/// Adds the word keys and the double-click to `workspace`'s window.
pub(crate) fn register(workspace: &mut Workspace) {
    workspace.register_action_renderer(|div, _, _, cx| {
        use editor::actions as a;
        div.capture_action(
            cx.listener(|w, action: &a::MoveToPreviousWordStart, window, cx| {
                word_key(w, action, window, cx)
            }),
        )
        .capture_action(cx.listener(|w, action: &a::MoveToNextWordEnd, window, cx| {
            word_key(w, action, window, cx)
        }))
        .capture_action(
            cx.listener(|w, action: &a::SelectToPreviousWordStart, window, cx| {
                word_key(w, action, window, cx)
            }),
        )
        .capture_action(
            cx.listener(|w, action: &a::SelectToNextWordEnd, window, cx| {
                word_key(w, action, window, cx)
            }),
        )
        .capture_action(
            cx.listener(|w, action: &a::DeleteToPreviousWordStart, window, cx| {
                word_key(w, action, window, cx)
            }),
        )
        .capture_action(
            cx.listener(|w, action: &a::DeleteToNextWordEnd, window, cx| {
                word_key(w, action, window, cx)
            }),
        )
        .capture_any_mouse_down(
            cx.listener(|w, event: &MouseDownEvent, window, cx| double_click(w, event, window, cx)),
        )
        .capture_any_mouse_up(|event: &MouseUpEvent, window, cx| release(event, window, cx))
    });
}

/// A word key in the focused pane editor performs the Scintilla message the recorder records for
/// it (`macros::scintilla_message`), with the views' word characters; a state the model cannot
/// show (carets Zed would merge) is left to Zed's action.
fn word_key(workspace: &mut Workspace, action: &dyn Action, window: &mut Window, cx: &mut App) {
    let Some(editor) = super::macros::focused_pane_editor(workspace, window, cx) else {
        return;
    };
    let Some(name) = super::macros::scintilla_message(action) else {
        return;
    };
    let name = super::macros::directional_message(name, &editor, cx);
    let done = if name.starts_with("SCI_DELWORD") {
        super::edit::play_message(name, &editor, window, cx);
        true
    } else {
        super::macros::play_model(name, &editor, window, cx).is_ok()
    };
    if done {
        editor.update(cx, |editor, cx| {
            editor.request_autoscroll(editor::scroll::Autoscroll::fit(), cx)
        });
        cx.stop_propagation();
    }
}

/// The second press of a double-click in the focused pane editor: the caret the first press left
/// is where the mouse is, so once Zed has handled the press and its release, its selection is
/// replaced by
/// Scintilla's word (`Editor.cxx:4877-4903`), or, with ⌘ alone (Notepad++'s Ctrl, CMD-MAC-1), by
/// what lies between the delimiters around the click (`NppNotification.cpp:230-375`) when there
/// are any.
fn double_click(
    workspace: &mut Workspace,
    event: &MouseDownEvent,
    window: &mut Window,
    cx: &mut App,
) {
    if event.button != MouseButton::Left || event.click_count != 2 {
        return;
    }
    let Some(editor) = super::macros::focused_pane_editor(workspace, window, cx) else {
        return;
    };
    let inside = editor
        .read(cx)
        .last_bounds()
        .is_some_and(|bounds| bounds.contains(&event.position));
    let Some(caret) = caret(&editor, cx).filter(|_| inside) else {
        return;
    };
    let delimiters = event.modifiers == Modifiers::command();
    // A plain double click on a link is the link's: it opens and leaves the caret (EDIT-URL-1).
    if !event.modifiers.modified()
        && crate::links::link_at(editor.read(cx), MultiBufferOffset(caret), cx).is_some()
    {
        return;
    }
    cx.set_global(Pending(Some((editor.downgrade(), caret, delimiters))));
}

/// The release that ends the double-click: the selection is set once Zed has handled it, since
/// Zed's ⌘-click puts the caret back at the mouse on release (`handle_click_hovered_link`).
fn release(event: &MouseUpEvent, window: &mut Window, cx: &mut App) {
    if event.button != MouseButton::Left {
        return;
    }
    let Some((editor, caret, delimiters)) = cx.try_global::<Pending>().and_then(|p| p.0.clone())
    else {
        return;
    };
    cx.set_global(Pending(None));
    window.defer(cx, move |window, cx| {
        let Some(editor) = editor.upgrade() else {
            return;
        };
        let Some((anchor, head)) = selection_for(&editor, caret, delimiters, cx) else {
            return;
        };
        editor.update(cx, |editor, cx| {
            editor.change_selections(Default::default(), window, cx, |s| {
                s.select_ranges([MultiBufferOffset(anchor)..MultiBufferOffset(head)])
            })
        });
    });
}

/// A double-click's editor, click offset and whether it selects between delimiters, from its
/// second press to its release.
#[derive(Default)]
struct Pending(Option<(WeakEntity<Editor>, usize, bool)>);

impl Global for Pending {}

/// The only caret's offset, when there is one caret and nothing is selected.
fn caret(editor: &Entity<Editor>, cx: &mut App) -> Option<usize> {
    editor.update(cx, |editor, cx| {
        let snapshot = editor.display_snapshot(cx);
        match editor
            .selections
            .all::<MultiBufferOffset>(&snapshot)
            .as_slice()
        {
            [only] if only.is_empty() => Some(only.head().0),
            _ => None,
        }
    })
}

/// The anchor and caret a double-click at `click` leaves.
fn selection_for(
    editor: &Entity<Editor>,
    click: usize,
    delimiters: bool,
    cx: &App,
) -> Option<(usize, usize)> {
    let buffer = editor.read(cx).buffer().read(cx).as_singleton()?;
    let text = buffer.read(cx).text();
    let click = click.min(text.len());
    if delimiters {
        let (open, close, whole) = crate::preferences::delimiters(cx);
        let (base, scope) = if whole {
            (0, text.as_str())
        } else {
            // `SCI_GETCURLINE`: the clicked line, its line end included.
            let start = text[..click].rfind('\n').map_or(0, |i| i + 1);
            let end = text[click..]
                .find('\n')
                .map_or(text.len(), |i| click + i + 1);
            (start, &text[start..end])
        };
        if let Some((anchor, head)) =
            npp_core::char_class::delimited(scope, click - base, open, close)
        {
            return Some((base + anchor, base + head));
        }
    }
    let word = npp_core::char_class::word_around(&text, click, crate::preferences::word_chars(cx));
    Some((word.start, word.end))
}

#[cfg(test)]
mod tests {
    use editor::{Editor, actions as a};
    use gpui::{
        Entity, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point,
        TestAppContext, WindowHandle, point, px,
    };
    use workspace::MultiWorkspace;

    use crate::find::tests::{open, select, selection};

    fn key(
        window: WindowHandle<MultiWorkspace>,
        action: impl gpui::Action,
        cx: &mut TestAppContext,
    ) {
        window
            .update(cx, |_, window, cx| {
                window.dispatch_action(Box::new(action), cx)
            })
            .expect("window");
        cx.run_until_parked();
    }

    fn set(entry: &str, attr: &str, value: &str, cx: &mut TestAppContext) {
        cx.update(|cx| {
            cx.global_mut::<crate::preferences::Preferences>()
                .change(entry, Some(attr), value);
            crate::preferences::apply(cx);
        });
    }

    fn text(editor: &Entity<Editor>, cx: &mut TestAppContext) -> String {
        editor.update(cx, |editor, cx| editor.text(cx))
    }

    /// EDIT-WORD-1: the word keys move as `SCI_WORDRIGHTEND` and `SCI_WORDLEFT` do, the hyphen a
    /// class of its own (`Document::NextWordEnd`, `Document.cxx:2194-2233`; Zed's move skips it);
    /// with `-` added to `wordCharList` it is part of the word, for the moves and Delete Word too.
    #[gpui::test]
    async fn word_keys_follow_the_word_characters(cx: &mut TestAppContext) {
        let (window, _workspace, editor, _folder) = open(b"foo-bar baz\n", cx).await;
        select(window, &editor, 3..3, cx);
        key(window, a::MoveToNextWordEnd, cx);
        assert_eq!(selection(&editor, cx), 4..4, "over the hyphen alone");
        key(window, a::SelectToPreviousWordStart, cx);
        assert_eq!(selection(&editor, cx), 3..4);

        set("wordCharList", "useDefault", "no", cx);
        set("wordCharList", "charsAdded", "-", cx);
        select(window, &editor, 0..0, cx);
        key(window, a::MoveToNextWordEnd, cx);
        assert_eq!(selection(&editor, cx), 7..7, "foo-bar is one word");
        key(window, a::DeleteToPreviousWordStart::default(), cx);
        assert_eq!(text(&editor, cx), " baz\n");
    }

    /// A point on row 0 of `editor` where a click leaves the caret at `offset`.
    fn point_at(
        editor: &Entity<Editor>,
        offset: usize,
        visual: &mut gpui::VisualTestContext,
    ) -> Point<Pixels> {
        visual.run_until_parked();
        let bounds = visual
            .read(|cx| editor.read(cx).last_bounds().copied())
            .expect("the editor is drawn");
        for dx in (0..2000).step_by(2) {
            let position = bounds.origin + point(px(dx as f32), px(8.));
            visual.simulate_click(position, Modifiers::none());
            let caret = editor.update(visual, |editor, cx| {
                let display = editor.display_snapshot(cx);
                editor
                    .selections
                    .newest::<editor::MultiBufferOffset>(&display)
                    .head()
                    .0
            });
            if caret == offset {
                return position;
            }
        }
        panic!("no point leaves the caret at {offset}");
    }

    fn double_click(
        window: WindowHandle<MultiWorkspace>,
        position: Point<Pixels>,
        modifiers: Modifiers,
        cx: &mut TestAppContext,
    ) {
        let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
        visual.simulate_event(MouseDownEvent {
            button: MouseButton::Left,
            position,
            modifiers,
            click_count: 2,
            first_mouse: false,
        });
        visual.simulate_event(MouseUpEvent {
            button: MouseButton::Left,
            position,
            modifiers,
            click_count: 2,
        });
        visual.run_until_parked();
    }

    /// A double-click selects the clicked character's run (`Editor.cxx:4877-4903`) with the added
    /// word characters; ⌘ (Notepad++'s Ctrl) selects between the delimiters around the click
    /// (`NppNotification.cpp:230-375`), on the clicked line unless "Allow on several lines".
    #[gpui::test]
    async fn double_click_selects_words_and_delimited_text(cx: &mut TestAppContext) {
        let (window, _workspace, editor, _folder) = open(b"foo-bar [x y] baz\n", cx).await;
        set("wordCharList", "useDefault", "no", cx);
        set("wordCharList", "charsAdded", "-", cx);
        let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
        let on_foo = point_at(&editor, 1, &mut visual);
        double_click(window, on_foo, Modifiers::none(), cx);
        assert_eq!(selection(&editor, cx), 0..7, "foo-bar");

        set("delimiterSelection", "leftmostDelimiter", "91", cx);
        set("delimiterSelection", "rightmostDelimiter", "93", cx);
        let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
        let on_x = point_at(&editor, 9, &mut visual);
        double_click(window, on_x, Modifiers::command(), cx);
        assert_eq!(selection(&editor, cx), 9..12, "x y, the brackets left out");

        // No pair around the click keeps the word.
        let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
        let on_baz = point_at(&editor, 15, &mut visual);
        double_click(window, on_baz, Modifiers::command(), cx);
        assert_eq!(selection(&editor, cx), 14..17, "baz");
    }
}
