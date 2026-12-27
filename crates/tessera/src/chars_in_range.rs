//! Find Characters in Range (SRCH-CHAR-1, M3 ticket 11): `FindCharsInRangeDlg`
//! (`WinControls/FindCharsInRange/FindCharsInRange.cpp` and `findCharsInRange.rc` at v8.9.9).
//! A workspace modal (an exception: Notepad++'s dialog is modeless) over the active document's
//! view bytes; the byte found is selected with the rest of its character
//! (`npp_core::search::chars_in_range::widen`, an exception).

use editor::{Editor, EditorEvent, MultiBufferOffset};
use gpui::{
    App, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable, PromptLevel,
    Subscription, WeakEntity, Window, actions,
};
use npp_core::search::Direction;
use npp_core::search::chars_in_range::{CharRange, find_char_in_range, widen};
use ui::{Checkbox, ToggleState, prelude::*};
use workspace::{ModalView, Workspace};

use crate::find::Selections;

actions!(
    chars_in_range,
    [
        /// The default button, Find (`ID_FINDCHAR_NEXT`, `:122-140`).
        Find,
        /// Close and Escape (`IDCANCEL`, `:114-120`).
        Close,
    ]
);

/// The three choices (`findCharsInRange.rc:28-30`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Choice {
    NonAscii,
    Ascii,
    Custom,
}

/// Search > Find characters in range... (`IDM_SEARCH_FINDCHARINRANGE`, `NppCommands.cpp:1908`).
pub(crate) fn open(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    let handle = cx.entity().downgrade();
    workspace.toggle_modal(window, cx, move |window, cx| {
        CharsInRange::new(handle, window, cx)
    });
}

pub(crate) struct CharsInRange {
    workspace: WeakEntity<Workspace>,
    focus: FocusHandle,
    choice: Choice,
    start: Entity<Editor>,
    end: Entity<Editor>,
    direction: Direction,
    wrap: bool,
    _fields: [Subscription; 2],
}

/// `EM_LIMITTEXT` on the range fields (`FindCharsInRange.cpp:31-32`).
const FIELD_LIMIT: usize = 3;

impl EventEmitter<DismissEvent> for CharsInRange {}
impl ModalView for CharsInRange {}

impl Focusable for CharsInRange {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl CharsInRange {
    /// `WM_INITDIALOG` (`:27-42`): Non-ASCII, the custom fields 0 and 255, Down, no wrap (the
    /// handler's `isWrap = true` is overwritten by `getDirectionFromUI`, `:138`, `:212-216`).
    fn new(workspace: WeakEntity<Workspace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        // Disabled until Custom range is chosen (`EnableWindow`, `:39-40`).
        let field = |text: &str, window: &mut Window, cx: &mut Context<Self>| {
            let text = text.to_owned();
            cx.new(|cx| {
                let mut field = Editor::single_line(window, cx);
                field.set_text(text, window, cx);
                field.set_read_only(true);
                field
            })
        };
        let start = field("0", window, cx);
        let end = field("255", window, cx);
        let limit = |field: &Entity<Editor>, window: &mut Window, cx: &mut Context<Self>| {
            cx.subscribe_in(
                field,
                window,
                |_, field, event: &EditorEvent, window, cx| {
                    if !matches!(event, EditorEvent::BufferEdited) {
                        return;
                    }
                    let text = field.read(cx).text(cx);
                    if text.chars().count() > FIELD_LIMIT {
                        let kept: String = text.chars().take(FIELD_LIMIT).collect();
                        field.update(cx, |field, cx| field.set_text(kept, window, cx));
                    }
                },
            )
        };
        let fields = [limit(&start, window, cx), limit(&end, window, cx)];
        CharsInRange {
            workspace,
            focus: cx.focus_handle(),
            choice: Choice::NonAscii,
            start,
            end,
            direction: Direction::Down,
            wrap: false,
            _fields: fields,
        }
    }

    /// The range as `getRangeFromUI` reads it (`:218-253`); a custom field that is not a
    /// number is `GetDlgItemInt`'s failure.
    fn range(&self, cx: &App) -> CharRange {
        match self.choice {
            Choice::NonAscii => CharRange::NonAscii,
            Choice::Ascii => CharRange::Ascii,
            Choice::Custom => {
                let number = |field: &Entity<Editor>| field.read(cx).text(cx).trim().parse::<u32>();
                match (number(&self.start), number(&self.end)) {
                    (Ok(start), Ok(end)) => CharRange::Custom(start, end),
                    _ => CharRange::Custom(1, 0),
                }
            }
        }
    }

    /// Find (`:122-140`, `findCharInRange`, `:156-210`) in the active document.
    fn find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(bounds) = self.range(cx).bounds() else {
            let (title, text) = crate::localization::message(
                cx,
                "FindCharRangeValueError",
                "Range Value problem",
                "You should type between 0 and 255.",
                0,
                None,
            );
            let answer = window.prompt(PromptLevel::Warning, &title, Some(&text), &["OK"], cx);
            cx.background_spawn(answer).detach();
            return;
        };
        let Some(editor) = self
            .workspace
            .upgrade()
            .and_then(|workspace| workspace.read(cx).active_item_as::<Editor>(cx))
        else {
            return;
        };
        let caret = editor.update(cx, |editor, cx| {
            let display = editor.display_snapshot(cx);
            editor
                .selections
                .newest::<MultiBufferOffset>(&display)
                .head()
                .0
        });
        let (direction, wrap) = (self.direction, self.wrap);
        crate::find::with_view(&editor, window, cx, |engine, _| {
            let view = engine.view.text();
            let caret = engine.view.to_view(caret);
            let found = find_char_in_range(view.as_bytes(), caret, bounds, direction, wrap)
                .map(|found| widen(view, found));
            (
                found.map(|(anchor, caret)| Selections::one(anchor..caret)),
                (),
            )
        });
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        cx.emit(DismissEvent);
    }

    fn choice(
        &self,
        id: &'static str,
        label: &'static str,
        choice: Choice,
        cx: &mut Context<Self>,
    ) -> Checkbox {
        let this = cx.entity().downgrade();
        Checkbox::new(id, ToggleState::from(self.choice == choice))
            .label(label)
            .on_click(move |_, _, cx| {
                this.update(cx, |this, cx| this.set_choice(choice, cx)).ok();
            })
    }

    /// A choice (`:98-111`): the range fields are editable only with Custom range.
    fn set_choice(&mut self, choice: Choice, cx: &mut Context<Self>) {
        self.choice = choice;
        let read_only = choice != Choice::Custom;
        for field in [&self.start, &self.end] {
            field.update(cx, |field, cx| {
                field.set_read_only(read_only);
                cx.notify();
            });
        }
        cx.notify();
    }

    fn direction(
        &self,
        id: &'static str,
        label: &'static str,
        direction: Direction,
        cx: &mut Context<Self>,
    ) -> Checkbox {
        let this = cx.entity().downgrade();
        Checkbox::new(id, ToggleState::from(self.direction == direction))
            .label(label)
            .on_click(move |_, _, cx| {
                this.update(cx, |this, cx| {
                    this.direction = direction;
                    cx.notify();
                })
                .ok();
            })
    }
}

impl Render for CharsInRange {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.focus.contains_focused(window, cx) {
            window.focus(&self.focus, cx);
        }
        let custom = self.choice == Choice::Custom;
        let this = cx.entity().downgrade();
        let field = |editor: &Entity<Editor>, cx: &mut Context<Self>| {
            div()
                .w_12()
                .px_1()
                .border_1()
                .border_color(cx.theme().colors().border)
                .when(!custom, |this| this.opacity(0.5))
                .child(editor.clone())
        };
        v_flex()
            .key_context("CharsInRange")
            .track_focus(&self.focus)
            .elevation_3(cx)
            .p_3()
            .gap_2()
            .w_96()
            .on_action(cx.listener(|this, _: &Find, window, cx| this.find(window, cx)))
            .on_action(cx.listener(|this, _: &Close, _, cx| this.close(cx)))
            .child(Label::new("Find Characters in Range..."))
            .child(self.choice(
                "chars-non-ascii",
                "Non-ASCII characters (128–255)",
                Choice::NonAscii,
                cx,
            ))
            .child(self.choice("chars-ascii", "ASCII characters (0–127)", Choice::Ascii, cx))
            .child(
                h_flex()
                    .gap_2()
                    .child(self.choice("chars-custom", "Custom range (0–255):", Choice::Custom, cx))
                    .child(field(&self.start, cx))
                    .child(Label::new("-"))
                    .child(field(&self.end, cx)),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(Label::new("Direction"))
                    .child(self.direction("chars-up", "Up", Direction::Up, cx))
                    .child(self.direction("chars-down", "Down", Direction::Down, cx))
                    .child(
                        Checkbox::new("chars-wrap", ToggleState::from(self.wrap))
                            .label("Wrap around")
                            .on_click(move |toggled, _, cx| {
                                let on = *toggled == ToggleState::Selected;
                                this.update(cx, |this, cx| {
                                    this.wrap = on;
                                    cx.notify();
                                })
                                .ok();
                            }),
                    ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .justify_end()
                    .child(
                        Button::new("chars-find", "Find")
                            .on_click(|_, window, cx| window.dispatch_action(Box::new(Find), cx)),
                    )
                    .child(
                        Button::new("chars-close", "Close")
                            .on_click(|_, window, cx| window.dispatch_action(Box::new(Close), cx)),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Entity, TestAppContext, WindowHandle};
    use npp_core::search::Direction;
    use workspace::{MultiWorkspace, Workspace};

    use super::{CharsInRange, Choice};
    use crate::find::tests::{command, open, select, selection, send};

    fn dialog(workspace: &Entity<Workspace>, cx: &mut TestAppContext) -> Entity<CharsInRange> {
        cx.read(|cx| workspace.read(cx).active_modal::<CharsInRange>(cx))
            .expect("the dialog is open")
    }

    fn find(
        window: WindowHandle<MultiWorkspace>,
        dialog: &Entity<CharsInRange>,
        cx: &mut TestAppContext,
    ) {
        window
            .update(cx, |_, window, cx| {
                dialog.update(cx, |dialog, cx| dialog.find(window, cx))
            })
            .expect("window");
        cx.run_until_parked();
    }

    /// Search > Find characters in range... opens the dialog on Non-ASCII, Down, no wrap
    /// (`WM_INITDIALOG`, `FindCharsInRange.cpp:27-42`). Find selects the next byte from 128 to
    /// 255 from the caret (`findCharInRange`, `:156-210`), widened to its character (an
    /// exception); without Wrap around the last one stays selected, with it the search starts
    /// again at the top (`:182-200`). Up selects backwards from the caret.
    #[gpui::test]
    async fn non_ascii_range_wraps(cx: &mut TestAppContext) {
        // a é CR LF b ü: é is bytes 1..3, ü 5..7 in the LF text.
        let (window, workspace, editor, _folder) = open("aé\r\nbü".as_bytes(), cx).await;
        select(window, &editor, 0..0, cx);
        send(window, command("IDM_SEARCH_FINDCHARINRANGE"), cx);
        let dialog = dialog(&workspace, cx);
        let (choice, direction, wrap) = cx.read(|cx| {
            let dialog = dialog.read(cx);
            (dialog.choice, dialog.direction, dialog.wrap)
        });
        assert_eq!(
            (choice, direction, wrap),
            (Choice::NonAscii, Direction::Down, false)
        );
        find(window, &dialog, cx);
        assert_eq!(selection(&editor, cx), 1..3, "é, both bytes");
        find(window, &dialog, cx);
        assert_eq!(selection(&editor, cx), 5..7, "ü");
        find(window, &dialog, cx);
        assert_eq!(selection(&editor, cx), 5..7, "no wrap: nothing happens");
        dialog.update(cx, |dialog, _| dialog.wrap = true);
        find(window, &dialog, cx);
        assert_eq!(selection(&editor, cx), 1..3, "wrapped to the top");

        dialog.update(cx, |dialog, _| dialog.direction = Direction::Up);
        find(window, &dialog, cx);
        assert_eq!(
            selection(&editor, cx),
            1..3,
            "up from the byte before the caret: é"
        );
        find(window, &dialog, cx);
        assert_eq!(selection(&editor, cx), 5..7, "wrapped to the bottom");
        let reversed = editor.update(cx, |editor, cx| {
            let display = editor.display_snapshot(cx);
            editor
                .selections
                .newest::<editor::MultiBufferOffset>(&display)
                .reversed
        });
        assert!(reversed, "the caret before the anchor");
    }

    /// A custom range past 255 or reversed searches nothing and says "You should type between 0
    /// and 255." (`getRangeFromUI`, `:218-253`; `:128-136`); ASCII finds the next byte from 0 to
    /// 127, a CR LF whole.
    #[gpui::test]
    async fn custom_range_is_checked(cx: &mut TestAppContext) {
        let (window, workspace, editor, _folder) = open("é\r\nb".as_bytes(), cx).await;
        select(window, &editor, 0..0, cx);
        send(window, command("IDM_SEARCH_FINDCHARINRANGE"), cx);
        let dialog = dialog(&workspace, cx);
        dialog.update(cx, |dialog, cx| dialog.set_choice(Choice::Custom, cx));
        for (start, end) in [("0", "256"), ("9", "8"), ("", "255"), ("x", "1")] {
            window
                .update(cx, |_, window, cx| {
                    dialog.update(cx, |dialog, cx| {
                        dialog
                            .start
                            .update(cx, |field, cx| field.set_text(start, window, cx));
                        dialog
                            .end
                            .update(cx, |field, cx| field.set_text(end, window, cx));
                    })
                })
                .expect("window");
            find(window, &dialog, cx);
            assert!(cx.has_pending_prompt(), "{start}-{end}");
            cx.simulate_prompt_answer("OK");
            assert_eq!(selection(&editor, cx), 0..0, "nothing searched");
        }
        dialog.update(cx, |dialog, cx| dialog.set_choice(Choice::Ascii, cx));
        find(window, &dialog, cx);
        assert_eq!(
            selection(&editor, cx),
            2..3,
            "the CR LF, one break in the LF text"
        );
    }

    /// The range fields are editable only with "Custom range" and hold at most three characters
    /// (`EnableWindow`, `EM_LIMITTEXT`, `FindCharsInRange.cpp:31-40`, `:98-111`).
    #[gpui::test]
    async fn range_fields_are_custom_only_and_three_digits(cx: &mut TestAppContext) {
        let (window, workspace, _editor, _folder) = open(b"a", cx).await;
        send(window, command("IDM_SEARCH_FINDCHARINRANGE"), cx);
        let dialog = dialog(&workspace, cx);
        let read_only = |cx: &mut TestAppContext| {
            cx.read(|cx| {
                let dialog = dialog.read(cx);
                [&dialog.start, &dialog.end].map(|field| field.read(cx).read_only(cx))
            })
        };
        assert_eq!(read_only(cx), [true, true], "Non-ASCII");
        dialog.update(cx, |dialog, cx| dialog.set_choice(Choice::Custom, cx));
        assert_eq!(read_only(cx), [false, false], "Custom");
        window
            .update(cx, |_, window, cx| {
                dialog.update(cx, |dialog, cx| {
                    dialog
                        .start
                        .update(cx, |field, cx| field.set_text("1234", window, cx));
                })
            })
            .expect("window");
        cx.run_until_parked();
        let text = cx.read(|cx| dialog.read(cx).start.read(cx).text(cx));
        assert_eq!(text, "123");
        dialog.update(cx, |dialog, cx| dialog.set_choice(Choice::Ascii, cx));
        assert_eq!(read_only(cx), [true, true], "ASCII");
    }
}
