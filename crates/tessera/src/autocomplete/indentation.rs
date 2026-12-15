//! EDIT-INDENT-1 at the pane editor's text-input and Newline seams.

use std::ops::Range;

use npp_core::{
    doc::Eol,
    formats::langs::LangType,
    indent::{self, Tabs},
};

use super::{Snapshot, caret, macro_playing, singleton};
use crate::{highlight, preferences};

use editor::{Editor, MultiBufferOffset};
use gpui::{App, Context, Entity, Window};
use language::Buffer;
use text::Selection;

impl indent::Doc for Snapshot<'_> {
    fn line_of(&self, at: usize) -> usize {
        self.0.offset_to_point(at).row as usize
    }

    fn line_range(&self, line: usize) -> Range<usize> {
        let row = line as u32;
        self.0.point_to_offset(text::Point::new(row, 0))
            ..self
                .0
                .point_to_offset(text::Point::new(row, self.0.line_len(row)))
    }

    fn byte_at(&self, at: usize) -> u8 {
        npp_core::auto_insert::Doc::byte_at(self, at)
    }

    fn text(&self, range: Range<usize>) -> String {
        self.0.text_for_range(range).collect()
    }

    fn bytes_before(&self, end: usize) -> impl Iterator<Item = u8> {
        self.0
            .reversed_bytes_in_range(0..end)
            .flat_map(|chunk| chunk.iter().rev().copied())
    }
}

fn advanced(cx: &App) -> bool {
    cx.try_global::<preferences::Preferences>()
        .and_then(|preferences| preferences.config.value("MaintainIndent", None))
        == Some("2")
}

fn enabled(cx: &App) -> bool {
    !crate::commands::recording(cx) && !macro_playing(cx)
}

fn plan(
    editor: &Editor,
    buffer: &Entity<Buffer>,
    ch: char,
    cx: &mut App,
) -> Option<(indent::Indent, Tabs)> {
    let language = highlight::document_language(buffer.entity_id(), cx).map(|(lang, _)| lang);
    let tab = language.and_then(|lang| highlight::language_tabs(lang, cx));
    let tabs = preferences::tab_settings(&cx.global::<preferences::Preferences>().config, tab);
    let snapshot = buffer.read(cx).text_snapshot();
    let at = caret(editor, cx);
    // Zed stores LF for all document EOL formats.
    let input = indent::Input {
        mode: indent::Mode::Advanced,
        language: language.unwrap_or(LangType::Text),
        typed: ch,
        caret: at,
        eol: Eol::Unix,
        tab_width: tabs.width,
    };
    let plan = indent::char_added(&Snapshot(&snapshot), input, |at| {
        highlight::indent_style(buffer, at, cx)
    })?;
    Some((plan, tabs))
}

pub(super) fn brace(editor: &mut Editor, ch: char, window: &mut Window, cx: &mut Context<Editor>) {
    if advanced(cx)
        && enabled(cx)
        && !editor.read_only(cx)
        && let Some(buffer) = singleton(editor, cx)
        && let Some((indent, tabs)) = plan(editor, &buffer, ch, cx)
    {
        set_line(
            editor,
            &buffer,
            (indent.line, indent.columns),
            tabs,
            false,
            window,
            cx,
        );
    }
}

/// `Editor::NewLine` inserts every LF before running one indentation pass per
/// insertion at the current main caret.
pub(super) fn newline(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) -> bool {
    let Some(buffer) = singleton(editor, cx).filter(|_| advanced(cx)) else {
        return false;
    };
    if editor.read_only(cx) {
        return true;
    }
    let group = editor.selections.count() > 1
        || !editor
            .selections
            .newest::<MultiBufferOffset>(&editor.display_snapshot(cx))
            .is_empty();
    if group {
        editor.finalize_last_transaction(cx);
        editor.transact(window, cx, |editor, window, cx| {
            apply_newline(editor, &buffer, true, window, cx);
        });
        editor.finalize_last_transaction(cx);
    } else {
        apply_newline(editor, &buffer, false, window, cx);
    }
    true
}

fn apply_newline(
    editor: &mut Editor,
    buffer: &Entity<Buffer>,
    grouped: bool,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    let mut notifications = 0;
    let mut first = None;
    editor.transact(window, cx, |editor, window, cx| {
        let insertions = insert_newline(editor, window, cx);
        if enabled(cx) {
            notifications = insertions;
            // The brace pair's extra LF shares the undo step of the typed LF.
            first = prepare_newline_indent(editor, buffer, window, cx);
        }
    });
    for notification in 0..notifications {
        let requested = if notification == 0 {
            first.take()
        } else {
            // Further notifications run in the outer undo group, using the
            // buffer and main caret left by the preceding pass.
            prepare_newline_indent(editor, buffer, window, cx)
        };
        let Some((indent, tabs)) = requested else {
            continue;
        };
        if let Some(columns) = indent.closing_columns {
            set_line(
                editor,
                buffer,
                (indent.line + 1, columns),
                tabs,
                grouped,
                window,
                cx,
            );
        }
        set_line(
            editor,
            buffer,
            (indent.line, indent.columns),
            tabs,
            grouped,
            window,
            cx,
        );
    }
}

fn prepare_newline_indent(
    editor: &mut Editor,
    buffer: &Entity<Buffer>,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> Option<(indent::Indent, Tabs)> {
    let (indent, tabs) = plan(editor, buffer, '\n', cx)?;
    if indent.closing_columns.is_some() {
        let main = editor
            .selections
            .newest::<MultiBufferOffset>(&editor.display_snapshot(cx));
        let at = main.head();
        editor.edit([(at..at, "\n")], cx);
        // SCI_INSERTTEXT leaves only the main caret before the inserted EOL
        // (scintilla/src/Editor.cxx:6709-6722).
        editor.change_selections(Default::default(), window, cx, |s| {
            s.select(vec![main]);
        });
    }
    Some((indent, tabs))
}

fn insert_newline(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) -> usize {
    let selections = editor
        .selections
        .all::<MultiBufferOffset>(&editor.display_snapshot(cx));
    // Newline replaces each selection with one byte. Selections are in document order.
    let mut shift = 0isize;
    let carets = selections
        .iter()
        .map(|selection| {
            let at = selection.start.0.saturating_add_signed(shift) + 1;
            shift += 1 - (selection.end.0 - selection.start.0) as isize;
            selection.map(|_| MultiBufferOffset(at))
        })
        .collect();
    editor.edit(
        selections
            .iter()
            .map(|selection| (selection.start..selection.end, "\n")),
        cx,
    );
    editor.change_selections(Default::default(), window, cx, |s| s.select(carets));
    selections.len()
}

fn set_line(
    editor: &mut Editor,
    buffer: &Entity<Buffer>,
    (line, columns): (usize, usize),
    tabs: Tabs,
    grouped: bool,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    let mut selections = editor
        .selections
        .all::<MultiBufferOffset>(&editor.display_snapshot(cx));
    // Like find::selections_of, use selection creation order for Scintilla indices.
    selections.sort_by_key(|selection| selection.id);
    let multiple = selections.len() > 1;
    let replacement = |selection: &Selection<MultiBufferOffset>, cx: &App| {
        let snapshot = buffer.read(cx).text_snapshot();
        let doc = Snapshot(&snapshot);
        let target = if multiple {
            indent::Doc::line_of(&doc, selection.start.0)
        } else {
            line
        };
        indent::replacement(&doc, target, columns, tabs)
    };
    let Some((first, edit)) = selections
        .iter()
        .enumerate()
        .find_map(|(i, selection)| replacement(selection, cx).map(|edit| (i, edit)))
    else {
        return;
    };
    // SCI_SETLINEINDENTATION makes its own UndoGroup; a grouped Enter already has one open.
    if !grouped {
        editor.finalize_last_transaction(cx);
    }
    editor.transact(window, cx, |editor, window, cx| {
        apply_indent(editor, &mut selections, first, edit, multiple, cx);
        for i in first + 1..selections.len() {
            if let Some(edit) = replacement(&selections[i], cx) {
                apply_indent(editor, &mut selections, i, edit, multiple, cx);
            }
        }
        editor.change_selections(Default::default(), window, cx, |s| s.select(selections));
    });
    if !grouped {
        editor.finalize_last_transaction(cx);
    }
}

fn apply_indent(
    editor: &mut Editor,
    selections: &mut [Selection<MultiBufferOffset>],
    index: usize,
    edit: indent::Replacement,
    multiple: bool,
    cx: &mut Context<Editor>,
) {
    let mut adjusted = selections[index].map(|pos| MultiBufferOffset(edit.adjust(pos.0)));
    if multiple {
        // Scintilla moves every range during the deletion and insertion. It then
        // sets only this range's start and end, in that order.
        let start = edit.range.start;
        let deleted = edit.range.len();
        let inserted = edit.text.len();
        let after_delete =
            |pos: MultiBufferOffset| pos.0 - pos.0.saturating_sub(start).min(deleted);
        for selection in &mut *selections {
            let left = after_delete(selection.start);
            let right = after_delete(selection.end);
            let move_left = left > start || (left == start && left < right);
            selection.start = MultiBufferOffset(left + inserted * usize::from(move_left));
            selection.end = MultiBufferOffset(right + inserted * usize::from(right > start));
        }
        let moved = selections[index];
        // StartSet can collapse a reversed range before EndSet chooses its endpoint.
        adjusted.reversed = moved.reversed && moved.start < moved.end && adjusted.start < moved.end;
    }
    selections[index] = adjusted;
    editor.edit(
        [(
            MultiBufferOffset(edit.range.start)..MultiBufferOffset(edit.range.end),
            edit.text,
        )],
        cx,
    );
}
