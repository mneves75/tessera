//! Edit › Column Editor... (`IDM_EDIT_COLUMNMODE`, `NppCommands.cpp:1934-1939`; docs/spec/03-editing.md,
//! EDIT-COLED-1): the "Column / Multi-Selection Editor" dialog (`columnEditor.rc`,
//! `ScintillaComponent/columnEditor.cpp:198-400`). OK inserts the text, or the numbers of
//! `npp_core::column_editor`, into every selection when there are several, or else at the caret's
//! column on every line from the caret's to the last, as one undoable edit through the document
//! registry (`Documents::apply_view_edits`).

use std::ops::Range;

use anyhow::{Context as _, anyhow};
use editor::{Editor, MultiBufferOffset};
use gpui::{
    App, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable, PromptLevel,
    SharedString, Window,
};
use language::language_settings::LanguageSettings;
use npp_core::column_editor::{
    Base, Insert, Leading, Params, caret_insertions, column_of, field_text, invalid_field_message,
    parse_field,
};
use npp_core::doc::Applied;
use ui::{h_flex, prelude::*};
use workspace::{ModalView, Workspace};

use crate::dialog;

/// `ScintillaPrimaryView columnSel2MultiEdit` (`ScintillaEditView.cpp:797-822`; EDIT-COLSEL-1).
/// On, its default, an arrow, Home or End key in a column selection makes a caret of each of
/// its lines, as Zed's selections already do. Off, the key leaves Scintilla's rectangle as one
/// caret (`Editor::HorizontalMove`, `Editor.cxx:3815-3832`; `CursorUpOrDown`, `:3420-3431`):
/// Left, Up and Home from the rectangle's start, Right, Down and End from its end; Left and
/// Right stop there, the others then move. A column selection here is several selections that
/// all keep a column goal, as Zed's column selections do.
pub(crate) fn init(cx: &mut App) {
    cx.observe_new(|editor: &mut Editor, _, cx: &mut Context<Editor>| {
        if !editor.mode().is_full() {
            return;
        }
        let weak = cx.entity().downgrade();
        let on = |end: bool, then: bool| {
            let weak = weak.clone();
            move |window: &mut Window, cx: &mut App| {
                if let Some(editor) = weak.upgrade()
                    && to_one_caret(&editor, end, window, cx)
                    && !then
                {
                    return;
                }
                cx.propagate();
            }
        };
        let left = on(false, false);
        let right = on(true, false);
        let up = on(false, true);
        let down = on(true, true);
        let home = on(false, true);
        let end = on(true, true);
        editor
            .register_action(move |_: &editor::actions::MoveLeft, window, cx| left(window, cx))
            .detach();
        editor
            .register_action(move |_: &editor::actions::MoveRight, window, cx| right(window, cx))
            .detach();
        editor
            .register_action(move |_: &zed_actions::editor::MoveUp, window, cx| up(window, cx))
            .detach();
        editor
            .register_action(move |_: &zed_actions::editor::MoveDown, window, cx| down(window, cx))
            .detach();
        editor
            .register_action(
                move |_: &editor::actions::MoveToBeginningOfLine, window, cx| home(window, cx),
            )
            .detach();
        editor
            .register_action(move |_: &editor::actions::MoveToEndOfLine, window, cx| {
                end(window, cx)
            })
            .detach();
    })
    .detach();
}

/// With `columnSel2MultiEdit` off and a column selection in `editor`, leaves one caret at the
/// selection's start, or its end with `end`; true when it did.
fn to_one_caret(editor: &Entity<Editor>, end: bool, window: &mut Window, cx: &mut App) -> bool {
    let multi_edit = crate::preferences::view_field("columnSel2MultiEdit", cx) != "no"
        && crate::preferences::view_field("multiSelection", cx) != "no";
    if multi_edit {
        return false;
    }
    editor.update(cx, |editor, cx| {
        let snapshot = editor.display_snapshot(cx);
        let all = editor.selections.all::<MultiBufferOffset>(&snapshot);
        let column = all.len() > 1
            && all
                .iter()
                .all(|s| matches!(s.goal, language::SelectionGoal::HorizontalRange { .. }));
        if !column {
            return false;
        }
        let at = if end {
            all.iter().map(|s| s.end).max()
        } else {
            all.iter().map(|s| s.start).min()
        };
        let Some(at) = at else {
            return false;
        };
        editor.change_selections(Default::default(), window, cx, |s| {
            s.select_ranges([at..at]);
        });
        true
    })
}

/// The `IDM_*` names this module performs that act only on the editor and its open documents
/// (ADR 0021; `tessera-cli run` performs them).
pub(crate) const STAYS_IN: &[&str] = &["IDM_EDIT_COLUMNMODE"];

/// The commands here whose handler reaches past the editor (ADR 0021; `tessera-cli run`
/// refuses them).
pub(crate) const REACHES_OUT: &[&str] = &[];

pub(crate) fn run(
    _name: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> super::Done {
    if let Some(target) = workspace.active_item_as::<Editor>(cx) {
        dialog::open(workspace, window, cx, |window, cx| {
            ColumnEditor::new(target, window, cx)
        });
    }
    super::done()
}

/// The dialog. Its fields start as `config.xml`'s `<ColumnEditor>` keeps them, else as
/// Notepad++'s `ColumnEditorParam` defaults (`columnEditor.cpp:70-108`, EDIT-COLED-2); however it
/// closes, they are kept there for the next time and the exit write (`NppBigSwitch.cpp:2973`).
pub(crate) struct ColumnEditor {
    target: Entity<Editor>,
    numbers: bool,
    text: Entity<Editor>,
    initial: Entity<Editor>,
    increase: Entity<Editor>,
    repeat: Entity<Editor>,
    base: Base,
    leading: Leading,
    invalid: Option<SharedString>,
}

impl ColumnEditor {
    fn new(target: Entity<Editor>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let params = cx
            .try_global::<crate::preferences::Preferences>()
            .and_then(|preferences| preferences.config.column_editor.clone())
            .unwrap_or_default();
        let number = |value| field_text(params.base, value);
        Self {
            target,
            numbers: !params.text_mode,
            text: dialog::field(&params.text, window, cx),
            initial: dialog::field(&number(params.initial), window, cx),
            increase: dialog::field(&number(params.increase), window, cx),
            repeat: dialog::field(&number(params.repeat), window, cx),
            base: params.base,
            leading: params.leading,
            invalid: None,
        }
    }

    /// The fields as `ColumnEditorParam` holds them: Notepad++ stores each change as it is typed
    /// (`columnEditor.cpp:451-540`), an empty number field as none and one that does not parse
    /// not at all.
    fn remember(&self, cx: &mut App) {
        if !cx.has_global::<crate::preferences::Preferences>() {
            return;
        }
        let previous = cx
            .global::<crate::preferences::Preferences>()
            .config
            .column_editor
            .clone()
            .unwrap_or_default();
        let number = |field: &Entity<Editor>, before: Option<i32>| {
            let text = dialog::text(field, cx);
            if text.is_empty() {
                None
            } else {
                parse_field(self.base, &text).or(before)
            }
        };
        let params = Params {
            text_mode: !self.numbers,
            text: dialog::text(&self.text, cx),
            initial: number(&self.initial, previous.initial),
            increase: number(&self.increase, previous.increase),
            repeat: number(&self.repeat, previous.repeat),
            base: self.base,
            leading: self.leading,
        };
        cx.global_mut::<crate::preferences::Preferences>()
            .set_column_editor(params);
    }

    fn fields(&self, cx: &App) -> Vec<FocusHandle> {
        [&self.text, &self.initial, &self.increase, &self.repeat]
            .into_iter()
            .map(|field| field.focus_handle(cx))
            .collect()
    }

    /// The dialog's insert, or the balloon of the first field that does not parse
    /// (`columnEditor.cpp:269-299`).
    fn insert(&self, cx: &App) -> Result<Insert, String> {
        if !self.numbers {
            return Ok(Insert::Text(dialog::text(&self.text, cx)));
        }
        let parse = |field: &Entity<Editor>| {
            let text = dialog::text(field, cx);
            parse_field(self.base, &text).ok_or_else(|| invalid_field_message(self.base, &text))
        };
        Ok(Insert::Numbers {
            initial: parse(&self.initial)?,
            increase: parse(&self.increase)?,
            repeat: parse(&self.repeat)?,
            base: self.base,
            leading: self.leading,
        })
    }

    pub(crate) fn confirm(
        &mut self,
        _: &menu::Confirm,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let insert = match self.insert(cx) {
            Ok(insert) => insert,
            Err(message) => {
                self.invalid = Some(message.into());
                cx.notify();
                return;
            }
        };
        cx.emit(DismissEvent);
        if let Err(error) = write(&self.target, &insert, window, cx) {
            let answer = window.prompt(
                PromptLevel::Warning,
                &format!("{error:#}"),
                None,
                &["OK"],
                cx,
            );
            cx.background_spawn(answer).detach();
        }
    }

    fn cancel(&mut self, _: &menu::Cancel, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(DismissEvent);
    }

    fn next(&mut self, _: &menu::SelectNext, window: &mut Window, cx: &mut Context<Self>) {
        dialog::next_field(&self.fields(cx), false, window, cx);
    }

    fn previous(&mut self, _: &menu::SelectPrevious, window: &mut Window, cx: &mut Context<Self>) {
        dialog::next_field(&self.fields(cx), true, window, cx);
    }
}

/// Writes `insert` into `editor`'s document: into each selection when there are several, in
/// position order (`columnEditor.cpp:217-224`, `311-322`), which then cover what was written;
/// otherwise at the caret's column down to the last line (229-261, 325-399).
fn write(
    editor: &Entity<Editor>,
    insert: &Insert,
    window: &mut Window,
    cx: &mut App,
) -> anyhow::Result<()> {
    let buffer = editor
        .read(cx)
        .buffer()
        .read(cx)
        .as_singleton()
        .context("the Column Editor edits one document")?;
    let documents = crate::documents::global(cx).context("no document registry")?;
    let format = documents
        .format_of(&buffer, cx)
        .and_then(|(format, _)| format)
        .context("the document's format is not known")?;
    let snapshot = buffer.read(cx).text_snapshot();
    let text = snapshot.text();
    let tab = LanguageSettings::for_buffer(buffer.read(cx), cx)
        .tab_size
        .get() as usize;
    let (ranges, caret) = editor.update(cx, |editor, cx| {
        let display = editor.display_snapshot(cx);
        let all = editor.selections.all::<MultiBufferOffset>(&display);
        let ranges: Vec<Range<usize>> = all.iter().map(|s| s.start.0..s.end.0).collect();
        let caret = editor
            .selections
            .newest::<MultiBufferOffset>(&display)
            .head()
            .0;
        (ranges, caret)
    });
    let several = ranges.len() > 1;
    let edits: Vec<(Range<usize>, String)> = if several {
        ranges
            .iter()
            .cloned()
            .zip(insert.texts(ranges.len()))
            .collect()
    } else {
        let line_start = text[..caret].rfind('\n').map_or(0, |at| at + 1);
        let lines: Vec<&str> = text[line_start..].split('\n').collect();
        let column = column_of(&text[line_start..caret], tab);
        let texts = insert.texts(lines.len());
        let mut start = line_start;
        let mut edits = Vec::with_capacity(lines.len());
        for (line, (offset, inserted)) in lines
            .iter()
            .zip(caret_insertions(&lines, column, tab, &texts))
        {
            edits.push((start + offset..start + offset, inserted));
            start += line.len() + 1;
        }
        edits
    };
    // Where each selection's text lands once the edits are made.
    let mut delta = 0isize;
    let written: Vec<Range<usize>> = edits
        .iter()
        .map(|(range, inserted)| {
            let start = (range.start as isize + delta) as usize;
            delta += inserted.len() as isize - range.len() as isize;
            start..start + inserted.len()
        })
        .collect();
    let applied = Applied::of_edits(edits, &format.exceptions);
    documents
        .apply_view_edits(&buffer, &snapshot, &format, &applied, cx)
        .map_err(|refusal| anyhow!("{refusal}"))?;
    if several {
        editor.update(cx, |editor, cx| {
            editor.change_selections(Default::default(), window, cx, |s| {
                s.select_ranges(
                    written
                        .into_iter()
                        .map(|range| MultiBufferOffset(range.start)..MultiBufferOffset(range.end)),
                )
            });
        });
    }
    Ok(())
}

impl EventEmitter<DismissEvent> for ColumnEditor {}

impl ModalView for ColumnEditor {
    fn on_before_dismiss(
        &mut self,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> workspace::DismissDecision {
        self.remember(cx);
        workspace::DismissDecision::Dismiss(true)
    }
}

impl Focusable for ColumnEditor {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        if self.numbers {
            self.initial.focus_handle(cx)
        } else {
            self.text.focus_handle(cx)
        }
    }
}

impl Render for ColumnEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let base =
            |id: &'static str, label: &str, base: Base, this: &Self, cx: &mut Context<Self>| {
                let selected = match base {
                    Base::Hex => matches!(this.base, Base::Hex | Base::HexUppercase),
                    _ => this.base == base,
                };
                dialog::choice(id, label, selected).on_click(cx.listener(move |this, _, _, cx| {
                    // Hex keeps its letter case, the combo box beside it.
                    if !(base == Base::Hex && this.base == Base::HexUppercase) {
                        this.base = base;
                    }
                    cx.notify();
                }))
            };
        let leading = |id: &'static str,
                       label: &str,
                       leading: Leading,
                       this: &Self,
                       cx: &mut Context<Self>| {
            dialog::choice(id, label, this.leading == leading).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.leading = leading;
                    cx.notify();
                },
            ))
        };
        let hex = matches!(self.base, Base::Hex | Base::HexUppercase);
        dialog::frame("ColumnEditor", "Column / Multi-Selection Editor", cx)
            .on_action(cx.listener(Self::confirm))
            .on_action(cx.listener(Self::cancel))
            .on_action(cx.listener(Self::next))
            .on_action(cx.listener(Self::previous))
            .child(
                dialog::choice("col-text", "Text to Insert", !self.numbers).on_click(cx.listener(
                    |this, _, window, cx| {
                        this.numbers = false;
                        window.focus(&this.text.focus_handle(cx), cx);
                        cx.notify();
                    },
                )),
            )
            .child(dialog::boxed(&self.text, cx))
            .child(
                dialog::choice("col-num", "Number to Insert", self.numbers).on_click(cx.listener(
                    |this, _, window, cx| {
                        this.numbers = true;
                        window.focus(&this.initial.focus_handle(cx), cx);
                        cx.notify();
                    },
                )),
            )
            .child(dialog::row(
                "Format:",
                h_flex()
                    .gap_1()
                    .child(base("col-dec", "Dec", Base::Decimal, self, cx))
                    .child(base("col-hex", "Hex", Base::Hex, self, cx))
                    .child(base("col-oct", "Oct", Base::Octal, self, cx))
                    .child(base("col-bin", "Bin", Base::Binary, self, cx))
                    .when(hex, |row| {
                        row.child(
                            dialog::choice("col-hex-case", "A-F", self.base == Base::HexUppercase)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.base = if this.base == Base::HexUppercase {
                                        Base::Hex
                                    } else {
                                        Base::HexUppercase
                                    };
                                    cx.notify();
                                })),
                        )
                    }),
            ))
            .child(dialog::row(
                "Initial number:",
                dialog::boxed(&self.initial, cx),
            ))
            .child(dialog::row(
                "Increase by:",
                dialog::boxed(&self.increase, cx),
            ))
            .child(dialog::row("Repeat:", dialog::boxed(&self.repeat, cx)))
            .child(dialog::row(
                "Leading:",
                h_flex()
                    .gap_1()
                    .child(leading("col-none", "None", Leading::None, self, cx))
                    .child(leading("col-zeros", "Zeros", Leading::Zeros, self, cx))
                    .child(leading("col-spaces", "Spaces", Leading::Spaces, self, cx)),
            ))
            .children(dialog::error(self.invalid.as_ref()))
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        ui::Button::new("col-cancel", "Cancel")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                    )
                    .child(ui::Button::new("col-ok", "OK").on_click(
                        cx.listener(|this, _, window, cx| this.confirm(&menu::Confirm, window, cx)),
                    )),
            )
    }
}

#[cfg(test)]
mod tests {
    use gpui::VisualTestContext;

    use super::*;
    use crate::commands::edit::tests::{editor_window, marked, send, set_marked};

    fn dialog_of(
        workspace: &Entity<Workspace>,
        cx: &mut VisualTestContext,
    ) -> Entity<ColumnEditor> {
        workspace
            .read_with(cx, |workspace, cx| {
                workspace.active_modal::<ColumnEditor>(cx)
            })
            .expect("the Column Editor is open")
    }

    fn fill(field: &Entity<Editor>, text: &str, cx: &mut VisualTestContext) {
        field.update_in(cx, |field, window, cx| field.set_text(text, window, cx));
    }

    fn undo(editor: &Entity<Editor>, cx: &mut VisualTestContext) {
        editor.update_in(cx, |editor, window, cx| {
            editor.undo(&editor::actions::Undo, window, cx)
        });
        cx.run_until_parked();
    }

    /// One caret at column 1: numbers 1, 2, 3 with leading zeros... down to the empty last line,
    /// which is padded to the column (`columnEditor.cpp:335-399`); one Undo takes it all back.
    #[gpui::test]
    async fn numbers_go_down_from_the_caret_as_one_undo(cx: &mut gpui::TestAppContext) {
        let (window, workspace, editor) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        set_marked(&editor, "aˇb\ncd\n", cx);
        send("IDM_EDIT_COLUMNMODE", &workspace, cx);
        let dialog = dialog_of(&workspace, cx);
        dialog.update_in(cx, |dialog, window, cx| {
            dialog.numbers = true;
            dialog.leading = Leading::Zeros;
            dialog.base = Base::Binary;
            let (initial, increase) = (dialog.initial.clone(), dialog.increase.clone());
            initial.update(cx, |field, cx| field.set_text("1", window, cx));
            increase.update(cx, |field, cx| field.set_text("1", window, cx));
            dialog.confirm(&menu::Confirm, window, cx);
        });
        cx.run_until_parked();
        assert_eq!(
            editor.update(cx, |editor, cx| editor.text(cx)),
            "a01b\nc10d\n 11"
        );
        assert!(
            workspace.read_with(cx, |workspace, cx| workspace
                .active_modal::<ColumnEditor>(cx)
                .is_none()),
            "OK closes the dialog"
        );
        undo(&editor, cx);
        assert_eq!(editor.update(cx, |editor, cx| editor.text(cx)), "ab\ncd\n");
    }

    /// Several selections: the text replaces each, and each then covers what it wrote
    /// (`columnEditor.cpp:217-224`).
    #[gpui::test]
    async fn text_replaces_every_selection(cx: &mut gpui::TestAppContext) {
        let (window, workspace, editor) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        set_marked(&editor, "aˇb\nc«dˇ»e\n", cx);
        send("IDM_EDIT_COLUMNMODE", &workspace, cx);
        let dialog = dialog_of(&workspace, cx);
        dialog.update(cx, |dialog, _| dialog.numbers = false);
        fill(
            &dialog.read_with(cx, |dialog, _| dialog.text.clone()),
            "XY",
            cx,
        );
        dialog.update_in(cx, |dialog, window, cx| {
            dialog.confirm(&menu::Confirm, window, cx)
        });
        cx.run_until_parked();
        assert_eq!(marked(&editor, cx), "a«XYˇ»b\nc«XYˇ»e\n");
        undo(&editor, cx);
        assert_eq!(editor.update(cx, |editor, cx| editor.text(cx)), "ab\ncde\n");
    }

    /// A field that does not parse in its base keeps the dialog open with Notepad++'s balloon,
    /// and the document is untouched (`columnEditor.cpp:276-283`, `793-821`).
    #[gpui::test]
    async fn a_bad_field_keeps_the_dialog_open(cx: &mut gpui::TestAppContext) {
        let (window, workspace, editor) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        set_marked(&editor, "ˇab\n", cx);
        send("IDM_EDIT_COLUMNMODE", &workspace, cx);
        let dialog = dialog_of(&workspace, cx);
        dialog.update_in(cx, |dialog, window, cx| {
            dialog.numbers = true;
            dialog.base = Base::Octal;
            let initial = dialog.initial.clone();
            initial.update(cx, |field, cx| field.set_text("9", window, cx));
            dialog.confirm(&menu::Confirm, window, cx);
        });
        cx.run_until_parked();
        assert_eq!(
            dialog.read_with(cx, |dialog, _| dialog.invalid.clone()),
            Some("Entered string \"9\":\nOct numbers only use 0-7!".into())
        );
        assert_eq!(dialog_of(&workspace, cx), dialog, "still open");
        assert_eq!(editor.update(cx, |editor, cx| editor.text(cx)), "ab\n");
    }

    /// EDIT-COLED-2: the dialog opens on `config.xml`'s `<ColumnEditor>`, else on Number to
    /// Insert with empty fields; however it closes, its fields are kept there for the next time
    /// and the exit write (`columnEditor.cpp:70-108`, `451-540`, `Parameters.cpp:5554-5644`).
    #[gpui::test]
    async fn the_fields_are_kept_in_config_xml(cx: &mut gpui::TestAppContext) {
        let (window, workspace, editor) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        set_marked(&editor, "ˇab\n", cx);
        send("IDM_EDIT_COLUMNMODE", &workspace, cx);
        let dialog = dialog_of(&workspace, cx);
        assert!(
            dialog.read_with(cx, |dialog, _| dialog.numbers),
            "Number to Insert"
        );
        dialog.update_in(cx, |dialog, window, cx| {
            dialog.base = Base::HexUppercase;
            dialog.leading = Leading::Spaces;
            let (initial, repeat) = (dialog.initial.clone(), dialog.repeat.clone());
            initial.update(cx, |field, cx| field.set_text("1A", window, cx));
            repeat.update(cx, |field, cx| field.set_text("zz", window, cx));
            dialog.cancel(&menu::Cancel, window, cx);
        });
        cx.run_until_parked();
        let written = cx.update(|_, cx| {
            String::from_utf8(
                cx.global::<crate::preferences::Preferences>()
                    .config
                    .to_bytes(),
            )
            .expect("utf-8")
        });
        assert!(
            written.contains(
                r#"<number initial="26" increase="-1" repeat="-1" formatChoice="hexuc" leadingChoice="spaces" />"#
            ),
            "{written}"
        );
        send("IDM_EDIT_COLUMNMODE", &workspace, cx);
        let dialog = dialog_of(&workspace, cx);
        let shown = dialog.read_with(cx, |dialog, cx| {
            (
                dialog::text(&dialog.initial, cx),
                dialog::text(&dialog.repeat, cx),
                dialog.base,
                dialog.leading,
            )
        });
        assert_eq!(
            shown,
            (
                "1A".to_owned(),
                String::new(),
                Base::HexUppercase,
                Leading::Spaces
            )
        );
    }

    /// EDIT-COLSEL-1: on, Down moves every line's caret of a column selection; off, Left leaves
    /// one caret at the rectangle's start and Down one caret below its end
    /// (`ScintillaEditView.cpp:797-822`, `Editor.cxx:3815-3832`, `:3420-3431`).
    #[gpui::test]
    async fn a_column_selection_becomes_carets_as_config_says(cx: &mut gpui::TestAppContext) {
        use gpui::BorrowAppContext as _;
        let (window, _workspace, editor) = editor_window(cx).await;
        cx.update(|cx| {
            crate::keymap::load(cx);
        });
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        let column = |cx: &mut VisualTestContext| {
            editor.update_in(cx, |editor, window, cx| {
                editor.set_text("abcd\nefgh\nijkl\nmnop\n", window, cx);
                editor.change_selections(Default::default(), window, cx, |s| {
                    s.select_ranges([
                        MultiBufferOffset(1)..MultiBufferOffset(3),
                        MultiBufferOffset(6)..MultiBufferOffset(8),
                    ]);
                    s.move_with(&mut |_, s| {
                        s.goal = language::SelectionGoal::HorizontalRange {
                            start: 1.0,
                            end: 3.0,
                        }
                    });
                });
            });
        };
        let carets = |cx: &mut VisualTestContext| {
            editor.update(cx, |editor, cx| {
                let snapshot = editor.display_snapshot(cx);
                editor
                    .selections
                    .all::<MultiBufferOffset>(&snapshot)
                    .iter()
                    .map(|s| (s.start.0, s.end.0))
                    .collect::<Vec<_>>()
            })
        };
        let press = |keys: &str, cx: &mut VisualTestContext| {
            cx.simulate_keystrokes(keys);
            cx.run_until_parked();
        };
        column(cx);
        press("down", cx);
        assert_eq!(carets(cx).len(), 2, "on: a caret on each line");
        cx.update(|_, cx| {
            cx.update_global::<crate::preferences::Preferences, _>(|preferences, _| {
                assert!(preferences.change(
                    "ScintillaPrimaryView",
                    Some("columnSel2MultiEdit"),
                    "no"
                ));
            })
        });
        column(cx);
        press("left", cx);
        assert_eq!(carets(cx), vec![(1, 1)], "off: Left at the start");
        column(cx);
        press("down", cx);
        assert_eq!(carets(cx), vec![(13, 13)], "off: Down from the end");
    }
}
