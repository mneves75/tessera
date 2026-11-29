//! Shared Text Tools & Macros (plan R5 / U15, KTD10): line operations, column editor, case and
//! quote transforms, and simple keyboard macro recording/replay backed by `npp_core`.

use std::collections::HashSet;

use editor::{Editor, MultiBufferOffset};
use gpui::{App, BorrowAppContext as _, Context, Global, Window};
use npp_core::{
    column_editor::{self, Base, Leading},
    sort::{Columns, SortKind, sort_order},
};

/// Text transformation commands available across Tessera and Agents Notes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextTransform {
    SortAscending,
    SortDescending,
    SortIgnoreCase,
    ReverseLines,
    RemoveDuplicateLines,
    RemoveEmptyLines,
    TrimTrailingSpaces,
    JoinLines,
    Uppercase,
    Lowercase,
    TitleCase,
    SentenceCase,
    StraightToCurlyQuotes,
    CurlyToStraightQuotes,
}

/// Applies `transform` to `input` as a pure function.
pub fn apply_transform(input: &str, transform: TextTransform) -> String {
    match transform {
        TextTransform::SortAscending => sort_lines(input, SortKind::Lexicographic, false),
        TextTransform::SortDescending => sort_lines(input, SortKind::Lexicographic, true),
        TextTransform::SortIgnoreCase => {
            sort_lines(input, SortKind::LexicographicIgnoreCase, false)
        }
        TextTransform::ReverseLines => sort_lines(input, SortKind::Reverse, false),
        TextTransform::RemoveDuplicateLines => {
            let mut seen = HashSet::new();
            let trailing_nl = input.ends_with('\n');
            let kept: Vec<&str> = input.lines().filter(|line| seen.insert(*line)).collect();
            join_preserving_nl(&kept, trailing_nl)
        }
        TextTransform::RemoveEmptyLines => {
            let trailing_nl = input.ends_with('\n');
            let kept: Vec<&str> = input
                .lines()
                .filter(|line| !line.trim().is_empty())
                .collect();
            join_preserving_nl(&kept, trailing_nl)
        }
        TextTransform::TrimTrailingSpaces => {
            let trailing_nl = input.ends_with('\n');
            let trimmed: Vec<&str> = input
                .lines()
                .map(|line| line.trim_end_matches([' ', '\t']))
                .collect();
            join_preserving_nl(&trimmed, trailing_nl)
        }
        TextTransform::JoinLines => input
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join(" "),
        TextTransform::Uppercase => input.to_uppercase(),
        TextTransform::Lowercase => input.to_lowercase(),
        TextTransform::TitleCase => title_case(input),
        TextTransform::SentenceCase => sentence_case(input),
        TextTransform::StraightToCurlyQuotes => straight_to_curly(input),
        TextTransform::CurlyToStraightQuotes => curly_to_straight(input),
    }
}

fn sort_lines(input: &str, kind: SortKind, descending: bool) -> String {
    let trailing_nl = input.ends_with('\n');
    let lines: Vec<&str> = input.lines().collect();
    let Ok(order) = sort_order(&lines, kind, descending, Columns::default()) else {
        return input.to_owned();
    };
    let ordered: Vec<&str> = order.into_iter().map(|i| lines[i]).collect();
    join_preserving_nl(&ordered, trailing_nl)
}

fn join_preserving_nl(lines: &[&str], trailing_nl: bool) -> String {
    let mut out = lines.join("\n");
    if trailing_nl && !out.is_empty() {
        out.push('\n');
    }
    out
}

fn title_case(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut start_of_word = true;
    for ch in input.chars() {
        if ch.is_alphabetic() {
            if start_of_word {
                out.extend(ch.to_uppercase());
                start_of_word = false;
            } else {
                out.extend(ch.to_lowercase());
            }
        } else {
            out.push(ch);
            start_of_word = !ch.is_alphanumeric() && ch != '\'';
        }
    }
    out
}

fn sentence_case(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut cap_next = true;
    for ch in input.chars() {
        if ch.is_alphabetic() {
            if cap_next {
                out.extend(ch.to_uppercase());
                cap_next = false;
            } else {
                out.extend(ch.to_lowercase());
            }
        } else {
            out.push(ch);
            if matches!(ch, '.' | '!' | '?' | '\n') {
                cap_next = true;
            }
        }
    }
    out
}

fn straight_to_curly(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut open_double = true;
    let mut prev: Option<char> = None;
    for ch in input.chars() {
        match ch {
            '"' => {
                out.push(if open_double { '“' } else { '”' });
                open_double = !open_double;
            }
            '\'' => {
                let is_open =
                    prev.is_none_or(|p| p.is_whitespace() || matches!(p, '(' | '[' | '—'));
                out.push(if is_open { '‘' } else { '’' });
            }
            other => out.push(other),
        }
        prev = Some(ch);
    }
    out
}

fn curly_to_straight(input: &str) -> String {
    input
        .chars()
        .map(|ch| match ch {
            '“' | '”' => '"',
            '‘' | '’' => '\'',
            other => other,
        })
        .collect()
}

/// Inserts sequential numbers down a column of `input` using `npp_core::column_editor::number_column`.
pub fn column_insert_numbers(
    input: &str,
    column: usize,
    initial: i32,
    increase: i32,
    repeat: i32,
    base: Base,
    leading: Leading,
) -> String {
    let trailing_nl = input.ends_with('\n');
    let lines: Vec<&str> = input.lines().collect();
    let numbers =
        column_editor::number_column(initial, increase, repeat, lines.len(), base, leading);
    let mut out = Vec::with_capacity(lines.len());
    for (line, num) in lines.into_iter().zip(numbers) {
        let mut chars: Vec<char> = line.chars().collect();
        let col = column.min(chars.len());
        let mut built = String::with_capacity(line.len() + num.len());
        built.extend(chars.drain(..col));
        built.push_str(&num);
        built.extend(chars);
        out.push(built);
    }
    let refs: Vec<&str> = out.iter().map(String::as_str).collect();
    join_preserving_nl(&refs, trailing_nl)
}

/// Inserts fixed `text` down `column` on every line of `input`.
pub fn column_insert_text(input: &str, column: usize, insert: &str) -> String {
    let trailing_nl = input.ends_with('\n');
    let mut out = Vec::new();
    for line in input.lines() {
        let mut chars: Vec<char> = line.chars().collect();
        let col = column.min(chars.len());
        let mut built = String::with_capacity(line.len() + insert.len());
        built.extend(chars.drain(..col));
        built.push_str(insert);
        built.extend(chars);
        out.push(built);
    }
    let refs: Vec<&str> = out.iter().map(String::as_str).collect();
    join_preserving_nl(&refs, trailing_nl)
}

/// One step recorded in a keyboard macro.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MacroStep {
    Insert(String),
    Transform(TextTransform),
}

/// Session macro recorder (plan R5): record, stop and replay sequences of editor operations.
#[derive(Default)]
pub struct MacroRecorder {
    recording: bool,
    steps: Vec<MacroStep>,
}

impl Global for MacroRecorder {}

impl MacroRecorder {
    pub fn start(&mut self) {
        self.steps.clear();
        self.recording = true;
    }

    pub fn stop(&mut self) {
        self.recording = false;
    }

    pub fn is_recording(&self) -> bool {
        self.recording
    }

    pub fn record(&mut self, step: MacroStep) {
        if self.recording {
            self.steps.push(step);
        }
    }

    pub fn steps(&self) -> &[MacroStep] {
        &self.steps
    }

    pub fn replay(&self, editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
        for step in &self.steps {
            match step {
                MacroStep::Insert(text) => editor.insert(text, window, cx),
                MacroStep::Transform(t) => {
                    if apply_to_editor(editor, *t, window, cx).is_err() {
                        return;
                    }
                }
            }
        }
    }
}

/// The editor is read-only, so a command left its text as it was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReadOnly;

impl std::fmt::Display for ReadOnly {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("A nota é somente leitura: nada foi alterado.")
    }
}

impl std::error::Error for ReadOnly {}

/// Applies `transform` to each non-empty selection in `editor` on its own text, or to the entire
/// document when every selection is empty, as one undo step, recording the step if a
/// [`MacroRecorder`] is active. A read-only editor is left as it was.
pub fn apply_to_editor(
    editor: &mut Editor,
    transform: TextTransform,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> Result<(), ReadOnly> {
    if editor.read_only(cx) {
        return Err(ReadOnly);
    }
    if cx.has_global::<MacroRecorder>() && cx.global::<MacroRecorder>().is_recording() {
        cx.update_global::<MacroRecorder, _>(|rec, _| rec.record(MacroStep::Transform(transform)));
    }
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let mut ranges: Vec<_> = editor
        .selections
        .all::<MultiBufferOffset>(&editor.display_snapshot(cx))
        .into_iter()
        .map(|selection| selection.start..selection.end)
        .filter(|range| !range.is_empty())
        .collect();
    if ranges.is_empty() {
        ranges.push(MultiBufferOffset(0)..snapshot.len());
    }
    let edits: Vec<_> = ranges
        .into_iter()
        .filter_map(|range| {
            let selected: String = snapshot.text_for_range(range.clone()).collect();
            let replaced = apply_transform(&selected, transform);
            (replaced != selected).then_some((range, replaced))
        })
        .collect();
    if !edits.is_empty() {
        editor.transact(window, cx, |editor, _, cx| editor.edit(edits, cx));
    }
    Ok(())
}

pub fn init_macros(cx: &mut App) {
    if !cx.has_global::<MacroRecorder>() {
        cx.set_global(MacroRecorder::default());
    }
}

#[cfg(test)]
#[allow(
    clippy::single_range_in_vec_init,
    reason = "a one-range slice selects exactly that range"
)]
mod tests {
    use super::*;

    #[test]
    fn line_case_quote_and_column_transforms_work() {
        assert_eq!(
            apply_transform("b\na\nc\n", TextTransform::SortAscending),
            "a\nb\nc\n"
        );
        assert_eq!(
            apply_transform("a\nb\na\n", TextTransform::RemoveDuplicateLines),
            "a\nb\n"
        );
        assert_eq!(
            apply_transform("ola mundo", TextTransform::TitleCase),
            "Ola Mundo"
        );
        assert_eq!(
            apply_transform("OLA. MUNDO!", TextTransform::SentenceCase),
            "Ola. Mundo!"
        );
        assert_eq!(
            apply_transform("\"oi\"", TextTransform::StraightToCurlyQuotes),
            "“oi”"
        );
        assert_eq!(
            apply_transform("“oi” ‘x’", TextTransform::CurlyToStraightQuotes),
            "\"oi\" 'x'"
        );
        assert_eq!(
            column_insert_numbers("a\nb\nc\n", 0, 1, 1, 1, Base::Decimal, Leading::Zeros),
            "1a\n2b\n3c\n"
        );
        assert_eq!(column_insert_text("a\nb\n", 0, "- "), "- a\n- b\n");
    }

    /// Each selection gets its own transformed text, all in one undo step.
    #[gpui::test]
    fn a_transform_rewrites_each_selection_with_its_own_text(cx: &mut gpui::TestAppContext) {
        let (editor, cx) = crate::test_support::editor_with("alfa beta gama", cx);
        crate::test_support::select(&editor, &[0..4, 10..14], cx);
        let outcome = editor.update_in(cx, |editor, window, cx| {
            apply_to_editor(editor, TextTransform::Uppercase, window, cx)
        });
        assert_eq!(editor.update(cx, |e, cx| e.text(cx)), "ALFA beta GAMA");
        assert_eq!(outcome, Ok(()));
        editor.update_in(cx, |editor, window, cx| {
            editor.undo(&editor::actions::Undo, window, cx);
        });
        assert_eq!(editor.update(cx, |e, cx| e.text(cx)), "alfa beta gama");
    }

    /// A read-only note is refused, for the whole note and for a selection.
    #[gpui::test]
    fn a_read_only_note_refuses_transforms(cx: &mut gpui::TestAppContext) {
        let (editor, cx) = crate::test_support::editor_with("b\na\n", cx);
        editor.update(cx, |editor, _| editor.set_read_only(true));
        let whole = editor.update_in(cx, |editor, window, cx| {
            apply_to_editor(editor, TextTransform::SortAscending, window, cx)
        });
        assert_eq!(editor.update(cx, |e, cx| e.text(cx)), "b\na\n");
        assert_eq!(whole, Err(ReadOnly));
        crate::test_support::select(&editor, &[0..1], cx);
        let selected = editor.update_in(cx, |editor, window, cx| {
            apply_to_editor(editor, TextTransform::Uppercase, window, cx)
        });
        assert_eq!(editor.update(cx, |e, cx| e.text(cx)), "b\na\n");
        assert_eq!(selected, Err(ReadOnly));
    }
}
