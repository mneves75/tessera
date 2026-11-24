//! Editing keys Notepad++ shapes with `config.xml` and Zed does its own way; each listener runs
//! before Zed's and propagates to it unless the setting says otherwise.
//!
//! - Cut and Copy with no selection (EDIT-LINECOPY-1): Notepad++ takes the caret's line, as Zed
//!   does, while `ScintillaPrimaryView lineCopyCutWithoutSelection` is `yes`, its default
//!   (`Parameters.h:964`); with `no` they do nothing (`NppCommands.cpp:495-529`).
//! - Backspace in a line's leading spaces (EDIT-BKSP-1): Zed goes back to the previous tab stop,
//!   Scintilla's `SCI_SETBACKSPACEUNINDENTS` on; Notepad++ sets it from `TabSetting
//!   backspaceUnindent` (default `no`), or from a `langs.xml` language that has `tabSettings`
//!   (`setTabSettings`, `ScintillaEditView.cpp:4436-4451`). Off, Backspace deletes one character.
//! - Zed's keyboard commands that add carets (EDIT-SEL-2): with `ScintillaPrimaryView
//!   multiSelection` `no`, Scintilla's multiple selection is off (`SCI_SETMULTIPLESELECTION`,
//!   `NppBigSwitch.cpp:2122-2123`). Select Next, Select Previous and Select All Matches then select
//!   the word at the newest caret only, as `Editor::MultipleSelectAdd` does
//!   (`scintilla/src/Editor.cxx:740-746`); Add Selection Above and Below, Split Selection into
//!   Lines and Wrap Selections in Tag do nothing. A column selection, made with the mouse, stays.

use editor::{Editor, MultiBufferOffset, actions};
use gpui::{App, WeakEntity, Window};

/// Listeners on `editor`'s Cut and Copy that run before Zed's and stop them when the setting is
/// off and nothing is selected.
pub(crate) fn guard(editor: &mut Editor, weak: WeakEntity<Editor>) {
    let cut = weak.clone();
    editor
        .register_action(move |_: &actions::Cut, window, cx| pass(&cut, window, cx))
        .detach();
    let copy = weak.clone();
    editor
        .register_action(move |_: &actions::Copy, window, cx| pass(&copy, window, cx))
        .detach();
    let backspace_editor = weak.clone();
    editor
        .register_action(move |_: &actions::Backspace, window, cx| {
            backspace(&backspace_editor, window, cx)
        })
        .detach();
    one_selection(editor, weak);
}

/// Whether `multiSelection` is off (`preferences::apply` sets the global).
fn single(cx: &App) -> bool {
    cx.has_global::<editor::NoMultipleSelection>()
}

/// EDIT-SEL-2's listeners on Zed's commands that add a selection.
fn one_selection(editor: &mut Editor, weak: WeakEntity<Editor>) {
    fn refuse(_: &mut Window, cx: &mut App) {
        if !single(cx) {
            cx.propagate();
        }
    }
    editor
        .register_action(|_: &actions::AddSelectionAbove, window, cx| refuse(window, cx))
        .detach();
    editor
        .register_action(|_: &actions::AddSelectionBelow, window, cx| refuse(window, cx))
        .detach();
    editor
        .register_action(|_: &actions::SplitSelectionIntoLines, window, cx| refuse(window, cx))
        .detach();
    editor
        .register_action(|_: &actions::WrapSelectionsInTag, window, cx| refuse(window, cx))
        .detach();
    let next = weak.clone();
    editor
        .register_action(move |_: &actions::SelectNext, window, cx| word(&next, window, cx))
        .detach();
    let previous = weak.clone();
    editor
        .register_action(move |_: &actions::SelectPrevious, window, cx| word(&previous, window, cx))
        .detach();
    editor
        .register_action(move |_: &actions::SelectAllMatches, window, cx| word(&weak, window, cx))
        .detach();
}

/// With `multiSelection` off, the word at the newest caret becomes the only selection
/// (`MultipleSelectAdd`'s `!multipleSelection` branch); on, Zed's command runs.
fn word(editor: &WeakEntity<Editor>, window: &mut Window, cx: &mut App) {
    let Some(editor) = editor.upgrade().filter(|_| single(cx)) else {
        cx.propagate();
        return;
    };
    editor.update(cx, |editor, cx| select_word_at_newest(editor, window, cx));
}

/// The word at the newest caret, alone: what Select Next and the multi-select commands do while
/// `multiSelection` is off (EDIT-SEL-2).
pub(crate) fn select_word_at_newest(
    editor: &mut Editor,
    window: &mut Window,
    cx: &mut gpui::Context<Editor>,
) {
    let snapshot = editor.display_snapshot(cx);
    let head = editor
        .selections
        .newest::<MultiBufferOffset>(&snapshot)
        .head();
    editor.change_selections(Default::default(), window, cx, |s| {
        s.select_ranges([head..head])
    });
    // With one empty caret, Zed's Select Next selects the word under it and adds nothing.
    editor
        .select_next(
            &actions::SelectNext {
                replace_newest: false,
            },
            window,
            cx,
        )
        .ok();
}

fn backspace(editor: &WeakEntity<Editor>, window: &mut Window, cx: &mut App) {
    let Some(editor) = editor.upgrade() else {
        cx.propagate();
        return;
    };
    let in_spaces = editor.update(cx, |editor, cx| {
        let buffer = editor.buffer().read(cx).as_singleton()?;
        let snapshot = editor.display_snapshot(cx);
        let selections = editor.selections.all::<MultiBufferOffset>(&snapshot);
        let text = buffer.read(cx).snapshot();
        let in_spaces = selections.iter().all(|selection| selection.is_empty())
            && selections.iter().any(|selection| {
                let point = text.offset_to_point(selection.head().0);
                let indent = text.indent_size_for_line(point.row);
                indent.kind == language::IndentKind::Space
                    && point.column > 0
                    && point.column <= indent.len
            });
        in_spaces.then(|| buffer.entity_id())
    });
    let Some(buffer) = in_spaces else {
        cx.propagate();
        return;
    };
    if unindents(buffer, cx) {
        cx.propagate();
        return;
    }
    editor.update(cx, |editor, cx| {
        if editor.text_direction(cx) == Some(gpui::TextDirection::RightToLeft) {
            editor.select_right(&actions::SelectRight, window, cx);
        } else {
            editor.select_left(&actions::SelectLeft, window, cx);
        }
        editor.backspace(&actions::Backspace, window, cx);
    });
}

/// `SCI_SETBACKSPACEUNINDENTS` for `buffer`'s document: its `langs.xml` language's
/// `backspaceUnindent` when that language has `tabSettings`, else `TabSetting`'s.
fn unindents(buffer: gpui::EntityId, cx: &App) -> bool {
    let own = crate::highlight::document_language(buffer, cx).and_then(|(lang, _)| {
        crate::highlight::langs(cx)
            .languages
            .into_iter()
            .find(|language| language.lang == lang && language.tab.is_some())
            .map(|language| language.backspace_unindent)
    });
    own.unwrap_or_else(|| {
        cx.try_global::<crate::preferences::Preferences>()
            .and_then(|p| p.config.value("TabSetting", Some("backspaceUnindent")))
            == Some("yes")
    })
}

fn pass(editor: &WeakEntity<Editor>, _: &mut Window, cx: &mut App) {
    let line = cx
        .try_global::<crate::preferences::Preferences>()
        .and_then(|p| {
            p.config
                .value("ScintillaPrimaryView", Some("lineCopyCutWithoutSelection"))
        })
        != Some("no");
    let nothing_selected = editor.upgrade().is_some_and(|editor| {
        editor.update(cx, |editor, cx| {
            let snapshot = editor.display_snapshot(cx);
            !editor.selections.line_mode()
                && editor
                    .selections
                    .all::<MultiBufferOffset>(&snapshot)
                    .iter()
                    .all(|selection| selection.is_empty())
        })
    });
    if line || !nothing_selected {
        cx.propagate();
    }
}

#[cfg(test)]
mod tests {
    use editor::MultiBufferOffset;
    use gpui::{Focusable as _, TestAppContext, VisualTestContext};

    use crate::highlight::tests::{file, window_with};

    /// Backspace in leading spaces deletes one space at Notepad++'s default `backspaceUnindent`
    /// `no`, and goes back to the previous tab stop with `yes` (`ScintillaEditView.cpp:4449`).
    #[gpui::test]
    async fn backspace_in_indentation_follows_config_xml(cx: &mut TestAppContext) {
        let (_folder, path) = file("x.txt", "        a\n");
        let (window, _, editor) = window_with(path, cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        editor.update_in(cx, |editor, window, cx| {
            let at = MultiBufferOffset(8);
            editor.change_selections(Default::default(), window, cx, |s| {
                s.select_ranges([at..at])
            });
            window.focus(&editor.focus_handle(cx), cx);
        });
        let text = |cx: &mut VisualTestContext| editor.read_with(cx, |editor, cx| editor.text(cx));
        cx.dispatch_action(editor::actions::Backspace);
        cx.run_until_parked();
        assert_eq!(text(cx), "       a\n", "default: one space");
        cx.update(|_, cx| {
            cx.global_mut::<crate::preferences::Preferences>().change(
                "TabSetting",
                Some("backspaceUnindent"),
                "yes",
            )
        });
        cx.dispatch_action(editor::actions::Backspace);
        cx.run_until_parked();
        let left = text(cx);
        assert_eq!(
            left.len() - left.trim_start().len(),
            4,
            "yes: to the tab stop: {left:?}"
        );
    }

    #[gpui::test]
    async fn backspace_in_rtl_leading_spaces_deletes_preceding_space(cx: &mut TestAppContext) {
        let (_folder, path) = file("rtl.txt", "    abc\n");
        let (window, _, editor) = window_with(path, cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        editor.update_in(cx, |editor, window, cx| {
            editor.set_text_direction(Some(gpui::TextDirection::RightToLeft), cx);
            let at = MultiBufferOffset(4);
            editor.change_selections(Default::default(), window, cx, |s| {
                s.select_ranges([at..at])
            });
            window.focus(&editor.focus_handle(cx), cx);
        });
        cx.dispatch_action(editor::actions::Backspace);
        cx.run_until_parked();
        let text = editor.read_with(cx, |editor, cx| editor.text(cx));
        assert_eq!(
            text, "   abc\n",
            "RTL backspace in leading spaces must delete the preceding space, not 'a'"
        );
    }

    /// `lineCopyCutWithoutSelection="no"`: Cut with nothing selected does nothing; at the
    /// default it cuts the caret's line with its EOL (`NppCommands.cpp:495-512`).
    #[gpui::test]
    async fn cut_without_a_selection_follows_config_xml(cx: &mut TestAppContext) {
        let (_folder, path) = file("x.txt", "ab\ncd\n");
        let (window, _, editor) = window_with(path, cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        editor.update_in(cx, |editor, window, cx| {
            let start = MultiBufferOffset(0);
            editor.change_selections(Default::default(), window, cx, |s| {
                s.select_ranges([start..start])
            });
            window.focus(&editor.focus_handle(cx), cx);
        });
        cx.update(|_, cx| {
            cx.global_mut::<crate::preferences::Preferences>().change(
                "ScintillaPrimaryView",
                Some("lineCopyCutWithoutSelection"),
                "no",
            )
        });
        let text = |cx: &mut VisualTestContext| editor.read_with(cx, |editor, cx| editor.text(cx));
        cx.dispatch_action(editor::actions::Cut);
        cx.run_until_parked();
        assert_eq!(text(cx), "ab\ncd\n", "off: nothing selected, nothing cut");
        cx.update(|_, cx| {
            cx.global_mut::<crate::preferences::Preferences>().change(
                "ScintillaPrimaryView",
                Some("lineCopyCutWithoutSelection"),
                "yes",
            )
        });
        cx.dispatch_action(editor::actions::Cut);
        cx.run_until_parked();
        assert_eq!(text(cx), "cd\n", "on: the line and its EOL");
    }

    /// EDIT-SEL-2: with `multiSelection` on, Zed's Select Next, Select All Matches, Add Selection
    /// Below and Split Selection into Lines add carets; with `no` none adds one, and Select Next
    /// and Select All Matches select the word at the caret (`Editor.cxx:740-746`).
    #[gpui::test]
    #[allow(clippy::single_range_in_vec_init)]
    async fn multi_selection_off_adds_no_caret_from_the_keyboard(cx: &mut TestAppContext) {
        let (_folder, path) = file("x.txt", "foo x foo\nfoo bar\n");
        let (window, _, editor) = window_with(path, cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        let select = |range: std::ops::Range<usize>, cx: &mut VisualTestContext| {
            editor.update_in(cx, |editor, window, cx| {
                let range = MultiBufferOffset(range.start)..MultiBufferOffset(range.end);
                editor.change_selections(Default::default(), window, cx, |s| {
                    s.select_ranges([range])
                });
                window.focus(&editor.focus_handle(cx), cx);
            });
        };
        let selections = |cx: &mut VisualTestContext| {
            editor.update(cx, |editor, cx| {
                let snapshot = editor.display_snapshot(cx);
                editor
                    .selections
                    .all::<MultiBufferOffset>(&snapshot)
                    .iter()
                    .map(|s| s.start.0..s.end.0)
                    .collect::<Vec<_>>()
            })
        };
        let run = |action: Box<dyn gpui::Action>, cx: &mut VisualTestContext| {
            cx.update(|window, cx| window.dispatch_action(action, cx));
            cx.run_until_parked();
        };
        let next = || {
            Box::new(editor::actions::SelectNext {
                replace_newest: false,
            }) as Box<dyn gpui::Action>
        };
        let below =
            || Box::new(editor::actions::AddSelectionBelow::default()) as Box<dyn gpui::Action>;
        select(0..3, cx);
        run(next(), cx);
        assert_eq!(selections(cx), [0..3, 6..9], "on: Select Next adds");
        select(0..3, cx);
        run(Box::new(editor::actions::SelectAllMatches), cx);
        assert_eq!(selections(cx).len(), 3, "on: Select All Matches adds");
        select(0..0, cx);
        run(below(), cx);
        assert_eq!(selections(cx).len(), 2, "on: Add Selection Below adds");
        select(0..12, cx);
        run(
            Box::<editor::actions::SplitSelectionIntoLines>::default(),
            cx,
        );
        assert_eq!(
            selections(cx).len(),
            2,
            "on: Split Selection into Lines adds"
        );

        cx.update(|_, cx| {
            crate::preferences::set_view_field("multiSelection", "no", cx);
        });
        select(0..3, cx);
        run(next(), cx);
        assert_eq!(selections(cx), [0..3], "off: the word at the caret");
        select(6..6, cx);
        run(Box::new(editor::actions::SelectAllMatches), cx);
        assert_eq!(selections(cx), [6..9], "off: the word at the caret");
        select(4..9, cx);
        run(Box::<editor::actions::SelectPrevious>::default(), cx);
        assert_eq!(selections(cx), [6..9], "off: the word at the newest caret");
        select(0..0, cx);
        run(below(), cx);
        assert_eq!(selections(cx), [0..0], "off: Add Selection Below adds none");
        select(0..12, cx);
        run(
            Box::<editor::actions::SplitSelectionIntoLines>::default(),
            cx,
        );
        assert_eq!(
            selections(cx),
            [0..12],
            "off: Split Selection into Lines adds none"
        );
    }
}
