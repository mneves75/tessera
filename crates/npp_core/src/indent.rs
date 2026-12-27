//! EDIT-INDENT-1, `PowerEditor/src/Notepad_plus.cpp:3782-4082` at v8.9.9.
use std::{num::NonZeroU32, ops::Range};

use npp_regex::{FindFlags, SearchDocument};

use crate::{doc::Eol, formats::langs::LangType};

const CONDITION: &str = "((else[ \t]+)?if|for|while)[ \t]*[(].*[)][ \t]*|else[ \t]*";
const OPEN_BRACE: &str = "[ \t]*\\{.*";
const PYTHON_COLON: &str = ":[ \t]*(#|$)";
const SCE_P_OPERATOR: u8 = 10;

pub trait Doc {
    fn line_of(&self, at: usize) -> usize;
    /// The line's contents, excluding the EOL.
    fn line_range(&self, line: usize) -> Range<usize>;
    /// SCI_GETCHARAT, with out-of-range bytes read as zero.
    fn byte_at(&self, at: usize) -> u8;
    fn text(&self, range: Range<usize>) -> String;
    /// The bytes in `0..end` in reverse order.
    fn bytes_before(&self, end: usize) -> impl Iterator<Item = u8>;
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    None,
    Basic,
    Advanced,
}

pub struct Input {
    pub mode: Mode,
    pub language: LangType,
    pub typed: char,
    pub caret: usize,
    /// The EOL representation used in the supplied document view.
    pub eol: Eol,
    pub tab_width: NonZeroU32,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Indent {
    pub line: usize,
    pub columns: usize,
    /// Insert another EOL at the caret and give the closing line this indentation first.
    pub closing_columns: Option<usize>,
}

#[derive(Clone, Copy)]
pub struct Tabs {
    pub width: NonZeroU32,
    pub hard: bool,
}

pub struct Replacement {
    pub range: Range<usize>,
    pub text: String,
}

impl Replacement {
    /// ScintillaEditView.cpp:3482-3527 adjusts both endpoints using the changed indent boundary.
    pub fn adjust(&self, at: usize) -> usize {
        let old_end = self.range.end;
        let new_end = self.range.start + self.text.len();
        if at >= old_end {
            new_end + (at - old_end)
        } else {
            at.min(new_end)
        }
    }
}

fn indentation(doc: &impl Doc, line: usize, width: usize) -> (Range<usize>, usize) {
    let mut range = doc.line_range(line);
    let mut columns = 0;
    let mut end = range.start;
    while end < range.end {
        match doc.byte_at(end) {
            b' ' => columns += 1,
            b'\t' => columns += width - columns % width,
            _ => break,
        }
        end += 1;
    }
    range.end = end;
    (range, columns)
}

/// Document.cxx:1806-1817 preserves the original bytes when the column count is unchanged.
pub fn replacement(doc: &impl Doc, line: usize, columns: usize, tabs: Tabs) -> Option<Replacement> {
    let width = tabs.width.get() as usize;
    let (range, old_columns) = indentation(doc, line, width);
    if columns == old_columns {
        return None;
    }
    let text = if tabs.hard {
        "\t".repeat(columns / width) + &" ".repeat(columns % width)
    } else {
        " ".repeat(columns)
    };
    Some(Replacement { range, text })
}

fn first_match(text: &str, pattern: &str) -> Option<Range<usize>> {
    SearchDocument::new(text)
        .find(pattern, 0, text.len() as isize, FindFlags::default())
        .ok()
        .flatten()
}

fn match_ends_line(doc: &impl Doc, line: usize, pattern: &str) -> bool {
    let text = doc.text(doc.line_range(line));
    first_match(&text, pattern).is_some_and(|found| found.end == text.len())
}

/// The previous nonempty line, where whitespace counts as text.
fn previous_line(doc: &impl Doc, line: usize) -> Option<usize> {
    (0..line).rev().find(|&row| !doc.line_range(row).is_empty())
}

fn matching_open(doc: &impl Doc, from: usize) -> Option<usize> {
    // findMachedBracePos returns -1 when the endpoints coincide.
    if from == 0 {
        return None;
    }
    let mut balance = 0;
    for (at, byte) in (0..=from).rev().zip(doc.bytes_before(from + 1)) {
        match byte {
            b'}' => balance += 1,
            b'{' if balance == 0 => return Some(at),
            b'{' => balance -= 1,
            _ => {}
        }
    }
    None
}

fn c_like(lang: LangType) -> bool {
    use LangType::*;
    matches!(
        lang,
        C | Cpp
            | Java
            | Cs
            | Objc
            | Php
            | JsEmbedded
            | Javascript
            | Jsp
            | Css
            | Perl
            | Rust
            | Powershell
            | Json
            | Json5
            | Typescript
            | Golang
            | Swift
    )
}

fn c_newline(
    doc: &impl Doc,
    input: &Input,
    previous: usize,
    columns: usize,
    width: usize,
) -> Option<(usize, Option<usize>)> {
    use LangType::*;
    let eol_len = if input.eol == Eol::Windows { 2 } else { 1 };
    let before = input
        .caret
        .checked_sub(eol_len + 1)
        .map_or(0, |at| doc.byte_at(at));
    let next = doc.byte_at(input.caret);
    if before == b'{' {
        return Some((columns + width, (next == b'}').then_some(columns)));
    }
    if next == b'{' || matches!(input.language, Perl | Rust | Powershell | Json | Json5) {
        return Some((columns, None));
    }
    if match_ends_line(doc, previous, CONDITION) {
        return Some((columns + width, None));
    }
    if columns == 0 {
        return None;
    }
    let dedent = previous > 0 && match_ends_line(doc, previous - 1, CONDITION);
    Some((columns.saturating_sub(if dedent { width } else { 0 }), None))
}

/// The indentation requested by SCN_CHARADDED, after the character is in the buffer.
pub fn char_added(
    doc: &impl Doc,
    input: Input,
    style_at: impl FnOnce(usize) -> Option<u8>,
) -> Option<Indent> {
    if input.mode == Mode::None {
        return None;
    }
    let line = doc.line_of(input.caret);
    let width = input.tab_width.get() as usize;
    let indent = |row| indentation(doc, row, width).1;
    let c_like = input.mode == Mode::Advanced && c_like(input.language);
    let enter = input.typed == if input.eol == Eol::Mac { '\r' } else { '\n' };
    let (columns, closing_columns) = if enter {
        // getLineLength excludes EOL. This guard runs before the previous-line search.
        if line
            .checked_sub(1)
            .is_some_and(|row| doc.line_range(row).is_empty())
        {
            return None;
        }
        let previous = previous_line(doc, line)?;
        let columns = indent(previous);
        if c_like {
            c_newline(doc, &input, previous, columns, width)?
        } else {
            let python = input.mode == Mode::Advanced && input.language == LangType::Python;
            let range = doc.line_range(previous);
            if python
                && first_match(&doc.text(range.clone()), PYTHON_COLON).is_some_and(|found| {
                    style_at(range.start + found.start) == Some(SCE_P_OPERATOR)
                })
            {
                (columns + width, None)
            } else if columns > 0 {
                (columns, None)
            } else {
                return None;
            }
        }
    } else if c_like && input.typed == '{' {
        let start = doc.line_range(line).start.max(1);
        let end = input.caret.checked_sub(2);
        if end.is_some_and(|end| {
            !(start..=end)
                .rev()
                .all(|at| matches!(doc.byte_at(at), b' ' | b'\t'))
        }) {
            return None;
        }
        let columns = previous_line(doc, line).map_or(0, |row| {
            indent(row)
                + if match_ends_line(doc, row, OPEN_BRACE) {
                    width
                } else {
                    0
                }
        });
        (columns, None)
    } else if c_like && input.typed == '}' {
        let open = matching_open(doc, input.caret.checked_sub(2)?)?;
        let row = doc.line_of(open);
        if row == line {
            return None;
        }
        (indent(row), None)
    } else {
        return None;
    };
    Some(Indent {
        line,
        columns,
        closing_columns,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Lines<'a>(&'a str);

    impl Doc for Lines<'_> {
        fn line_of(&self, at: usize) -> usize {
            logical_lines(&self.0[..at]).count() - 1
        }

        fn line_range(&self, line: usize) -> Range<usize> {
            let (start, text) = logical_lines(self.0)
                .nth(line)
                .expect("fixture line exists");
            start..start + text.trim_end_matches(['\r', '\n']).len()
        }

        fn byte_at(&self, at: usize) -> u8 {
            self.0.as_bytes().get(at).copied().unwrap_or(0)
        }

        fn text(&self, range: Range<usize>) -> String {
            self.0[range].to_owned()
        }

        fn bytes_before(&self, end: usize) -> impl Iterator<Item = u8> {
            self.0.as_bytes()[..end].iter().rev().copied()
        }
    }

    fn logical_lines(text: &str) -> impl Iterator<Item = (usize, &str)> {
        let mut offset = 0;
        std::iter::from_fn(move || {
            let remaining = text.get(offset..)?;
            let len = match remaining.find(['\r', '\n']) {
                Some(end) if remaining[end..].starts_with("\r\n") => end + 2,
                Some(end) => end + 1,
                None => remaining.len(),
            };
            let start = offset;
            offset += len + usize::from(!remaining[..len].ends_with(['\r', '\n']));
            Some((start, &remaining[..len]))
        })
    }

    const WIDTH: NonZeroU32 = NonZeroU32::new(4).unwrap();

    fn after(
        marked: &str,
        mode: Mode,
        language: LangType,
        typed: char,
        eol: Eol,
        style: Option<u8>,
    ) -> Option<Indent> {
        let caret = marked.find('|').expect("fixture marks the caret");
        let text = marked.replacen('|', "", 1);
        char_added(
            &Lines(&text),
            Input {
                mode,
                language,
                typed,
                caret,
                eol,
                tab_width: WIDTH,
            },
            |_| style,
        )
    }

    fn advanced(marked: &str, language: LangType, typed: char) -> Option<usize> {
        after(marked, Mode::Advanced, language, typed, Eol::Unix, None).map(|edit| edit.columns)
    }

    #[test]
    fn modes_distinguish_empty_lines_whitespace_and_plain_copy() {
        use LangType::*;
        for mode in [Mode::None, Mode::Basic, Mode::Advanced] {
            assert_eq!(
                after("\ttext\n\n|  next", mode, C, '\n', Eol::Unix, None),
                None
            );
        }
        assert_eq!(
            after("\ttext\n|", Mode::None, C, '\n', Eol::Unix, None),
            None
        );
        assert_eq!(
            after("\t{\n|", Mode::Basic, C, '\n', Eol::Unix, None)
                .expect("basic indent")
                .columns,
            4
        );
        assert_eq!(
            after("\t{\n  {|", Mode::Basic, C, '{', Eol::Unix, None),
            None
        );
        for language in [Text, User, Bash] {
            assert_eq!(advanced(" \t {\n|", language, '\n'), Some(5));
            assert_eq!(advanced("plain\n|  remaining", language, '\n'), None);
            assert_eq!(advanced(" \t \n|", language, '\n'), Some(5));
        }
    }

    #[test]
    fn c_conditions_use_first_boost_match_and_language_exceptions() {
        use LangType::*;
        for (line, extra) in [
            ("} else", true),
            ("else if (a) ", true),
            ("if (a) foo();", false),
            ("x; if (a)", true),
            ("awhile (x)", true),
            ("else thing; if (x)", false),
            ("IF (a)", true),
        ] {
            assert_eq!(
                advanced(&format!("  {line}\n|"), C, '\n'),
                Some(if extra { 6 } else { 2 }),
                "{line}"
            );
        }
        for language in [
            C, Cpp, Java, Cs, Objc, Php, JsEmbedded, Javascript, Jsp, Css, Typescript, Golang,
            Swift,
        ] {
            assert_eq!(
                advanced("if (x)\n|", language, '\n'),
                Some(4),
                "{language:?}"
            );
        }
        for language in [Perl, Rust, Powershell, Json, Json5] {
            assert_eq!(
                advanced("if (x)\n|", language, '\n'),
                Some(0),
                "{language:?}"
            );
            assert_eq!(advanced("{\n|", language, '\n'), Some(4), "{language:?}");
        }
        assert_eq!(advanced("  if (x)\n|{", C, '\n'), Some(2));
        assert_eq!(advanced("if (x)\n      run();\n|", C, '\n'), Some(2));
        assert_eq!(advanced("if (x)\n  run();\n|  tail", C, '\n'), Some(0));
        assert_eq!(advanced("run();\n|", C, '\n'), None);
    }

    #[test]
    fn paired_brace_enter_obeys_lf_crlf_and_cr() {
        for (eol, eol_text, typed) in [
            (Eol::Unix, "\n", '\n'),
            (Eol::Windows, "\r\n", '\n'),
            (Eol::Mac, "\r", '\r'),
        ] {
            assert_eq!(
                after(
                    &format!(" \t{{{eol_text}|}}"),
                    Mode::Advanced,
                    LangType::C,
                    typed,
                    eol,
                    None
                ),
                Some(Indent {
                    line: 1,
                    columns: 8,
                    closing_columns: Some(4)
                }),
            );
            assert_eq!(
                after(
                    &format!(" \t{{{eol_text}|}}"),
                    Mode::Advanced,
                    LangType::C,
                    'z',
                    eol,
                    None
                ),
                None
            );
        }
    }

    #[test]
    fn typed_braces_align_and_scan_backward_without_styles() {
        use LangType::C;
        assert_eq!(advanced("\tif (x)\n      {|", C, '{'), Some(4));
        assert_eq!(advanced("\ttext { tail\n\n      {|", C, '{'), Some(8));
        assert_eq!(advanced("\ttext {\n  x {|", C, '{'), None);
        assert_eq!(advanced("x{|", C, '{'), Some(0)); // Byte 0 is excluded.
        assert_eq!(advanced("\t{\n  {x}\n          }|", C, '}'), Some(4));
        assert_eq!(advanced("\"{\"\n  }|", C, '}'), Some(0));
        assert_eq!(advanced("  {}|", C, '}'), None);
        assert_eq!(advanced("  }|", C, '}'), None);
        assert_eq!(advanced("{}|", C, '}'), None); // Equal helper endpoints.
        assert_eq!(advanced("}|", C, '}'), None);
        assert_eq!(advanced("{\n  }|", C, '}'), Some(0));
    }

    #[test]
    fn python_uses_only_the_first_colon_match_and_its_style() {
        use LangType::Python;
        for (line, style, expected) in [
            ("if x: # comment", Some(SCE_P_OPERATOR), Some(6)),
            ("if x:  ", Some(SCE_P_OPERATOR), Some(6)),
            ("# if x:", Some(1), Some(2)),
            ("'if x: #'", Some(3), Some(2)),
            ("d = {'a': 1}", Some(SCE_P_OPERATOR), Some(2)),
        ] {
            assert_eq!(
                after(
                    &format!("  {line}\n|"),
                    Mode::Advanced,
                    Python,
                    '\n',
                    Eol::Unix,
                    style
                )
                .map(|edit| edit.columns),
                expected,
                "{line}",
            );
        }
        let text = "  'first: # ' + later:\n";
        let result = char_added(
            &Lines(text),
            Input {
                mode: Mode::Advanced,
                language: Python,
                typed: '\n',
                caret: text.len(),
                eol: Eol::Unix,
                tab_width: WIDTH,
            },
            |at| {
                assert_eq!(at, 8);
                Some(3)
            },
        );
        assert_eq!(result.expect("copy the previous indent").columns, 2);
        assert_eq!(advanced("pass\n|", Python, '\n'), None);
        assert_eq!(advanced("if x:\n{|", Python, '{'), None);
    }

    #[test]
    fn replacement_keeps_equal_columns_and_adjusts_selection_endpoints() {
        let doc = Lines("x\n \t  text");
        let hard = Tabs {
            width: WIDTH,
            hard: true,
        };
        let soft = Tabs {
            width: WIDTH,
            hard: false,
        };
        assert!(replacement(&doc, 1, 6, hard).is_none());
        let smaller = replacement(&doc, 1, 5, hard).expect("shorten indent");
        assert_eq!(smaller.range, 2..6);
        assert_eq!(smaller.text, "\t ");
        assert_eq!(
            (0..=7).map(|at| smaller.adjust(at)).collect::<Vec<_>>(),
            [0, 1, 2, 3, 4, 4, 4, 5]
        );
        let larger = replacement(&doc, 1, 7, soft).expect("lengthen indent");
        assert_eq!(larger.text, "       ");
        assert_eq!(
            (5..=7).map(|at| larger.adjust(at)).collect::<Vec<_>>(),
            [5, 9, 10]
        );
    }
}
