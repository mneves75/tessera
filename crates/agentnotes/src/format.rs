//! MiaoYan `V4.12.0` Markdown formatting actions (`Helpers/TextFormatter.swift:49-380`,
//! `Views/EditTextView.swift:384-415`): inline emphasis, links, inline/fenced code, blockquotes,
//! and task checkbox toggling, applied in a single undoable editor transaction.

use std::ops::Range;

use editor::{Editor, MultiBufferOffset};
use gpui::{Context, Window};

/// Markdown formatting operations matching MiaoYan `V4.12.0` (`TextFormatter.swift`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkdownFormat {
    /// `**text**` (`TextFormatter.swift:49-55`).
    Bold,
    /// `*text*` (`TextFormatter.swift:57-63`).
    Italic,
    /// `~~text~~` (`TextFormatter.swift:73-79`).
    Strikethrough,
    /// `` `text` `` (`TextFormatter.swift:323-336`).
    InlineCode,
    /// Fenced code block ```` ```\n...\n```\n ```` (`TextFormatter.swift:338-357`).
    CodeBlock,
    /// `[text]()` (`TextFormatter.swift:199-207`).
    Link,
    /// `> ` line prefix (`TextFormatter.swift:359-380`).
    Blockquote,
    /// `- [ ] ` / `- [x] ` line toggle (`TextFormatter.swift:221-241`).
    ToggleTask,
}

/// Computes `(replace_range, replacement, new_selection)` in byte offsets for `range` inside
/// `text`. Clamps invalid offsets safely to UTF-8 character boundaries.
pub fn format_range(
    text: &str,
    range: Range<usize>,
    kind: MarkdownFormat,
) -> (Range<usize>, String, Range<usize>) {
    let start = text.floor_char_boundary(range.start);
    let end = text.floor_char_boundary(range.end.max(start));
    match kind {
        MarkdownFormat::Bold => toggle_wrap(text, start..end, "**"),
        MarkdownFormat::Italic => toggle_wrap(text, start..end, "*"),
        MarkdownFormat::Strikethrough => toggle_wrap(text, start..end, "~~"),
        MarkdownFormat::InlineCode => toggle_wrap(text, start..end, "`"),
        MarkdownFormat::Link => format_link(text, start..end),
        MarkdownFormat::CodeBlock => format_code_block(text, start..end),
        MarkdownFormat::Blockquote => format_blockquote(text, start..end),
        MarkdownFormat::ToggleTask => format_toggle_task(text, start..end),
    }
}

/// Applies `kind` to the primary selection of `editor` in a single undo step.
/// Returns `false` if the editor is read-only or has no singleton buffer.
pub fn apply_to_editor(
    editor: &mut Editor,
    kind: MarkdownFormat,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> bool {
    if editor.read_only(cx) {
        return false;
    }
    let Some(buffer) = editor.buffer().read(cx).as_singleton() else {
        return false;
    };
    let text = buffer.read(cx).text();
    let display_snapshot = editor.display_snapshot(cx);
    let sel = editor
        .selections
        .newest::<MultiBufferOffset>(&display_snapshot);
    let (replace, replacement, new_sel) = format_range(&text, sel.start.0..sel.end.0, kind);
    editor.finalize_last_transaction(cx);
    editor.transact(window, cx, |editor, window, cx| {
        buffer.update(cx, |buffer, cx| {
            buffer.edit([(replace, replacement)], None, cx);
        });
        editor.change_selections(Default::default(), window, cx, |s| {
            s.select_ranges([MultiBufferOffset(new_sel.start)..MultiBufferOffset(new_sel.end)]);
        });
    });
    editor.finalize_last_transaction(cx);
    true
}

fn toggle_wrap(
    text: &str,
    range: Range<usize>,
    delim: &str,
) -> (Range<usize>, String, Range<usize>) {
    let dlen = delim.len();
    let selected = &text[range.clone()];
    let is_italic = delim == "*";
    let inner_is_bold_only = is_italic
        && selected.starts_with("**")
        && selected.ends_with("**")
        && !(selected.starts_with("***") && selected.ends_with("***"));
    if !selected.is_empty()
        && selected.len() >= 2 * dlen
        && selected.starts_with(delim)
        && selected.ends_with(delim)
        && !inner_is_bold_only
    {
        let inner = &selected[dlen..selected.len() - dlen];
        let new_end = range.start + inner.len();
        return (range.clone(), inner.to_owned(), range.start..new_end);
    }
    let outer_matches = range.start >= dlen
        && text.is_char_boundary(range.start - dlen)
        && range.end + dlen <= text.len()
        && text.is_char_boundary(range.end + dlen)
        && &text[range.start - dlen..range.start] == delim
        && &text[range.end..range.end + dlen] == delim
        && (!is_italic || {
            let left_stars = text[..range.start]
                .bytes()
                .rev()
                .take_while(|&b| b == b'*')
                .count();
            let right_stars = text[range.end..].bytes().take_while(|&b| b == b'*').count();
            left_stars % 2 == 1 && right_stars % 2 == 1
        });
    if outer_matches {
        let outer = (range.start - dlen)..(range.end + dlen);
        let new_start = outer.start;
        let new_end = new_start + selected.len();
        return (outer, selected.to_owned(), new_start..new_end);
    }
    let replacement = format!("{delim}{selected}{delim}");
    let start = range.start + dlen;
    (range, replacement, start..start + selected.len())
}

fn format_link(text: &str, range: Range<usize>) -> (Range<usize>, String, Range<usize>) {
    let selected = &text[range.clone()];
    let replacement = format!("[{selected}]()");
    let caret = if selected.is_empty() {
        range.start + 1
    } else {
        range.start + selected.len() + 3
    };
    (range, replacement, caret..caret)
}

fn format_code_block(text: &str, range: Range<usize>) -> (Range<usize>, String, Range<usize>) {
    let selected = &text[range.clone()];
    let leading_nl = if range.start > 0 && !text[..range.start].ends_with('\n') {
        "\n"
    } else {
        ""
    };
    if selected.is_empty() {
        let replacement = format!("{leading_nl}```\n\n```\n");
        let caret = range.start + leading_nl.len() + 4;
        return (range, replacement, caret..caret);
    }
    let mut replacement = String::with_capacity(leading_nl.len() + selected.len() + 10);
    replacement.push_str(leading_nl);
    replacement.push_str("```\n");
    replacement.push_str(selected);
    if !selected.ends_with('\n') {
        replacement.push('\n');
    }
    replacement.push_str("```\n");
    // Place caret right after opening ``` so the user can type a language identifier.
    let caret = range.start + leading_nl.len() + 3;
    (range, replacement, caret..caret)
}

fn line_span(text: &str, range: Range<usize>) -> Range<usize> {
    let start = text[..range.start].rfind('\n').map_or(0, |idx| idx + 1);
    let end_anchor =
        if range.end > range.start && text.as_bytes().get(range.end - 1) == Some(&b'\n') {
            range.end - 1
        } else {
            range.end
        };
    let end = text[end_anchor..]
        .find('\n')
        .map_or(text.len(), |off| end_anchor + off);
    start..end
}

fn format_blockquote(text: &str, range: Range<usize>) -> (Range<usize>, String, Range<usize>) {
    let span = line_span(text, range);
    let slice = &text[span.clone()];
    let lines = slice.split('\n');
    let all_quoted = lines
        .clone()
        .all(|line| line.starts_with("> ") || line == ">");
    let mut replacement = String::with_capacity(slice.len());
    for (index, line) in lines.enumerate() {
        if index > 0 {
            replacement.push('\n');
        }
        if all_quoted {
            replacement.push_str(line.strip_prefix("> ").unwrap_or(""));
        } else {
            replacement.push_str("> ");
            replacement.push_str(line);
        }
    }
    let new_end = span.start + replacement.len();
    (span.clone(), replacement, span.start..new_end)
}

/// Finds the byte offset of the single mark character (` `, `x`, or `X`) inside a task list line
/// (`"  - [x] a"`, `"1. [ ] b"`), matching `TextFormatter.swift:221-227`.
fn task_box_offset(line: &str) -> Option<usize> {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t') {
        i += 1;
    }
    if i >= bytes.len() {
        return None;
    }
    if matches!(bytes[i], b'-' | b'*' | b'+') {
        i += 1;
    } else if bytes[i].is_ascii_digit() {
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if !matches!(bytes.get(i), Some(b'.' | b')')) {
            return None;
        }
        i += 1;
    } else {
        return None;
    }
    if bytes.get(i..i + 4) == Some(b" [ ]")
        || bytes.get(i..i + 4) == Some(b" [x]")
        || bytes.get(i..i + 4) == Some(b" [X]")
    {
        Some(i + 2)
    } else {
        None
    }
}

fn format_toggle_task(text: &str, range: Range<usize>) -> (Range<usize>, String, Range<usize>) {
    let span = line_span(text, range.clone());
    let line = &text[span.clone()];
    if let Some(rel_box) = task_box_offset(line) {
        let abs = span.start + rel_box;
        let replacement = if text.as_bytes()[abs] == b' ' {
            "x".to_owned()
        } else {
            " ".to_owned()
        };
        return (abs..abs + 1, replacement, range);
    }
    let insert = "- [ ] ".to_owned();
    let new_start = range.start + insert.len();
    let new_end = range.end + insert.len();
    (span.start..span.start, insert, new_start..new_end)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply_str(text: &str, range: Range<usize>, kind: MarkdownFormat) -> (String, Range<usize>) {
        let (rep, s, sel) = format_range(text, range, kind);
        let mut out = text.to_owned();
        out.replace_range(rep, &s);
        (out, sel)
    }

    proptest::proptest! {
        #[test]
        fn wrapping_a_plain_selection_twice_restores_text_and_selection(
            selected in "[a-z éá中🦀\n]{0,48}", prefix in "[a-zé中🦀]{0,8}", suffix in "[a-zé中🦀]{0,8}"
        ) {
            let text = format!("{prefix}{selected}{suffix}");
            let range = prefix.len()..prefix.len() + selected.len();
            for kind in [MarkdownFormat::Bold, MarkdownFormat::Italic,
                         MarkdownFormat::InlineCode, MarkdownFormat::Strikethrough] {
                let (wrapped, inner) = apply_str(&text, range.clone(), kind);
                proptest::prop_assert_eq!(&wrapped[inner.clone()], selected.as_str());
                let (restored, selection) = apply_str(&wrapped, inner, kind);
                proptest::prop_assert_eq!(&restored, &text);
                proptest::prop_assert_eq!(&selection, &range);
            }
        }

        #[test]
        fn formatting_clips_out_of_bounds_and_partial_utf8_offsets(
            text in "[xé中🦀\n]{0,40}", start in 0usize..180, end in 0usize..180
        ) {
            let expected = |at| text.char_indices().map(|(pos, _)| pos)
                .chain([text.len()]).take_while(|&pos| pos <= at).last().expect("offset zero");
            let (replaced, _, _) = format_range(&text, start..end, MarkdownFormat::Bold);
            proptest::prop_assert_eq!(replaced, expected(start)..expected(end.max(start)));
        }
    }

    #[test]
    fn inline_emphasis_wraps_and_toggles_off_with_utf8() {
        let (bolded, sel) = apply_str(
            "olá ação fim",
            "olá ".len().."olá ação".len(),
            MarkdownFormat::Bold,
        );
        assert_eq!(bolded, "olá **ação** fim");
        assert_eq!(&bolded[sel.clone()], "ação");

        // Running Bold again with the inner text still selected unwraps it cleanly.
        let (unbolded, sel2) = apply_str(&bolded, sel, MarkdownFormat::Bold);
        assert_eq!(unbolded, "olá ação fim");
        assert_eq!(&unbolded[sel2], "ação");

        // Empty selection inserts delimiters and centers caret inside.
        let (empty, caret) = apply_str("ab", 1..1, MarkdownFormat::Italic);
        assert_eq!(empty, "a**b");
        assert_eq!(caret, 2..2);

        let (strike, _) = apply_str("x", 0..1, MarkdownFormat::Strikethrough);
        assert_eq!(strike, "~~x~~");
        let (code, _) = apply_str("x", 0..1, MarkdownFormat::InlineCode);
        assert_eq!(code, "`x`");
    }

    #[test]
    fn link_and_code_block_place_caret_ergonomically() {
        let (with_sel, caret) = apply_str("docs", 0..4, MarkdownFormat::Link);
        assert_eq!(with_sel, "[docs]()");
        assert_eq!(caret, 7..7);

        let (empty_link, caret) = apply_str("", 0..0, MarkdownFormat::Link);
        assert_eq!(empty_link, "[]()");
        assert_eq!(caret, 1..1);

        let (block, caret) = apply_str("let x = 1;", 0..10, MarkdownFormat::CodeBlock);
        assert_eq!(block, "```\nlet x = 1;\n```\n");
        assert_eq!(caret, 3..3);

        let (empty_block, caret) = apply_str("", 0..0, MarkdownFormat::CodeBlock);
        assert_eq!(empty_block, "```\n\n```\n");
        assert_eq!(caret, 4..4);

        // Mid-line fenced code block inserts a leading newline so the fence starts on its own line.
        let (mid_block, mid_caret) = apply_str("prefix code", 7..11, MarkdownFormat::CodeBlock);
        assert_eq!(mid_block, "prefix \n```\ncode\n```\n");
        assert_eq!(mid_caret, 11..11);

        // Italic on bold text wraps to ***bold*** instead of stripping one bold star.
        let (bold_italic, sel_bi) = apply_str("**bold**", 0..8, MarkdownFormat::Italic);
        assert_eq!(bold_italic, "***bold***");
        assert_eq!(&bold_italic[sel_bi], "**bold**");
        let (inner_bi, sel_ibi) = apply_str("**bold**", 2..6, MarkdownFormat::Italic);
        assert_eq!(inner_bi, "***bold***");
        assert_eq!(&inner_bi[sel_ibi], "bold");
        // Unwrapping italic from ***bold*** restores **bold**.
        let (back_to_bold, _) = apply_str("***bold***", 3..7, MarkdownFormat::Italic);
        assert_eq!(back_to_bold, "**bold**");
    }

    #[test]
    fn blockquote_and_task_toggle_lines() {
        let (quoted, sel) = apply_str("um\ndois\ntrês", 0..7, MarkdownFormat::Blockquote);
        assert_eq!(quoted, "> um\n> dois\ntrês");
        let (unquoted, _) = apply_str(&quoted, sel, MarkdownFormat::Blockquote);
        assert_eq!(unquoted, "um\ndois\ntrês");

        let (added, sel) = apply_str("comprar café", 0..0, MarkdownFormat::ToggleTask);
        assert_eq!(added, "- [ ] comprar café");
        let (checked, sel2) = apply_str(&added, sel, MarkdownFormat::ToggleTask);
        assert_eq!(checked, "- [x] comprar café");
        let (unchecked, _) = apply_str(&checked, sel2, MarkdownFormat::ToggleTask);
        assert_eq!(unchecked, "- [ ] comprar café");

        let (numbered, _) = apply_str("  1. [ ] item", 4..4, MarkdownFormat::ToggleTask);
        assert_eq!(numbered, "  1. [x] item");
    }
}
