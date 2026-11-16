//! Selection-sensitive Scintilla messages, ported from Notepad++ v8.9.9's scintilla/src.
//! Offsets are UTF-8 byte offsets. Edits are sequential, each in the preceding edit's text.

use std::ops::Range;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selections {
    /// In Scintilla's selection creation order; each pair is (anchor, caret).
    pub ranges: Vec<(usize, usize)>,
    pub main: usize,
    pub rectangle: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Change {
    pub edits: Vec<(Range<usize>, String)>,
    pub selections: Selections,
}

pub const DELETES: &[&str] = &[
    "SCI_DELLINELEFT",
    "SCI_DELLINERIGHT",
    "SCI_LINEDELETE",
    "SCI_DELETEBACK",
    "SCI_DELETEBACKNOTLINE",
    "SCI_CLEAR",
];

pub const MOVES: &[&str] = &[
    "SCI_CHARLEFT",
    "SCI_CHARRIGHT",
    "SCI_CHARLEFTEXTEND",
    "SCI_CHARRIGHTEXTEND",
    "SCI_HOME",
    "SCI_HOMEEXTEND",
    "SCI_LINEEND",
    "SCI_LINEENDEXTEND",
    "SCI_VCHOME",
    "SCI_VCHOMEEXTEND",
    "SCI_WORDLEFT",
    "SCI_WORDLEFTEXTEND",
    "SCI_WORDRIGHT",
    "SCI_WORDRIGHTEXTEND",
    "SCI_WORDLEFTEND",
    "SCI_WORDLEFTENDEXTEND",
    "SCI_WORDRIGHTEND",
    "SCI_WORDRIGHTENDEXTEND",
    "SCI_WORDPARTLEFT",
    "SCI_WORDPARTLEFTEXTEND",
    "SCI_WORDPARTRIGHT",
    "SCI_WORDPARTRIGHTEXTEND",
    "SCI_SELECTALL",
    "SCI_DOCUMENTSTART",
    "SCI_DOCUMENTEND",
];

#[derive(Clone, Copy)]
pub struct Options {
    pub tab_width: usize,
    pub use_tabs: bool,
    pub tab_indents: bool,
    pub backspace_unindents: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            tab_width: 4,
            use_tabs: false,
            tab_indents: true,
            backspace_unindents: false,
        }
    }
}

pub fn apply(
    name: &str,
    text: &str,
    selections: Selections,
    options: Options,
) -> Result<Change, &'static str> {
    if options.tab_width == 0 {
        return Err("zero tab width");
    }
    if MOVES.contains(&name) {
        move_carets(name, text, selections)
    } else if name == "SCI_CANCEL" {
        // Editor.cxx:4061-4069: CancelModes, then DropAdditionalRanges only for streams.
        let mut doc = Document::new(text, selections)?;
        if !doc.change.selections.rectangle {
            let main = doc.change.selections.ranges[doc.change.selections.main];
            doc.change.selections.ranges = vec![main];
            doc.change.selections.main = 0;
        }
        Ok(doc.finish())
    } else if matches!(name, "SCI_TAB" | "SCI_BACKTAB") {
        indent(name == "SCI_TAB", text, selections, options)
    } else {
        delete(name, text, selections, options)
    }
}

struct Document {
    text: String,
    change: Change,
}

impl Document {
    fn new(text: &str, selections: Selections) -> Result<Self, &'static str> {
        if selections.main >= selections.ranges.len()
            || selections.ranges.iter().any(|&(a, c)| {
                a > text.len()
                    || c > text.len()
                    || !text.is_char_boundary(a)
                    || !text.is_char_boundary(c)
            })
        {
            return Err("invalid Scintilla selection offsets");
        }
        Ok(Self {
            text: text.into(),
            change: Change {
                edits: Vec::new(),
                selections,
            },
        })
    }

    fn replace(&mut self, range: Range<usize>, replacement: &str) {
        if range.is_empty() && replacement.is_empty() {
            return;
        }
        // SelectionRange::MoveForInsertDelete (Selection.cxx:131-143): delete first;
        // insertion at an EMPTY range does not move it. At a nonempty range's start,
        // both ends move to preserve its length. The active handler moves its own caret.
        for (anchor, caret) in &mut self.change.selections.ranges {
            for pos in [&mut *anchor, &mut *caret] {
                if *pos >= range.start {
                    *pos -= (*pos - range.start).min(range.len());
                }
            }
            let anchor_start = anchor < caret;
            let caret_start = caret < anchor;
            for (pos, move_equal) in [(anchor, anchor_start), (caret, caret_start)] {
                if *pos > range.start || (*pos == range.start && move_equal) {
                    *pos += replacement.len();
                }
            }
        }
        self.text.replace_range(range.clone(), replacement);
        self.change.edits.push((range, replacement.into()));
    }

    fn start(&self, pos: usize) -> usize {
        self.text[..pos].rfind('\n').map_or(0, |i| i + 1)
    }

    fn end(&self, pos: usize) -> usize {
        self.text[pos..]
            .find('\n')
            .map_or(self.text.len(), |i| pos + i)
    }

    fn line(&self, pos: usize) -> usize {
        self.text[..pos].bytes().filter(|&b| b == b'\n').count()
    }

    fn line_start(&self, line: usize) -> usize {
        if line == 0 {
            0
        } else {
            self.text
                .match_indices('\n')
                .nth(line - 1)
                .map_or(self.text.len(), |(i, _)| i + 1)
        }
    }

    fn column(&self, pos: usize, tab: usize) -> usize {
        self.text[self.start(pos)..pos].chars().fold(0, |col, ch| {
            if ch == '\t' {
                col + tab - col % tab
            } else {
                col + 1
            }
        })
    }

    fn indent_end(&self, line: usize) -> usize {
        let start = self.line_start(line);
        start
            + self.text[start..]
                .bytes()
                .take_while(|b| matches!(b, b' ' | b'\t'))
                .count()
    }

    // Document::SetLineIndentation (:1806-1819) deletes then inserts, so every tracked
    // position moves too, even if it used to lie inside the leading whitespace.
    fn set_indent(&mut self, line: usize, columns: usize, options: Options) -> usize {
        let end = self.indent_end(line);
        if self.column(end, options.tab_width) == columns {
            return end;
        }
        let start = self.line_start(line);
        let text = if options.use_tabs {
            "\t".repeat(columns / options.tab_width) + &" ".repeat(columns % options.tab_width)
        } else {
            " ".repeat(columns)
        };
        self.replace(start..end, &text);
        start + text.len()
    }

    fn thin_rectangle(&mut self, options: Options) -> Result<(), &'static str> {
        if self.change.selections.rectangle {
            // ThinRectangularRange projects the first row's caret x onto every row
            // (Editor.cxx:608-617,581-605). Already aligned carets, or shorter rows
            // clamped to EOL with no virtual space, need no re-projection.
            let target = self.column(self.change.selections.ranges[0].1, options.tab_width);
            if self.change.selections.ranges.iter().any(|&(_, caret)| {
                let column = self.column(caret, options.tab_width);
                column != target && !(column < target && caret == self.end(caret))
            }) {
                return Err("rectangle thinning needs Scintilla view geometry");
            }
            self.change.selections.main = self.change.selections.ranges.len() - 1;
        }
        Ok(())
    }

    fn finish(mut self) -> Change {
        // Selection::RemoveDuplicates (Selection.cxx:579-595) removes only duplicate empty
        // ranges; when a later duplicate is removed, main decrements, even if it named it.
        let mut index = 0;
        while index < self.change.selections.ranges.len() {
            if self.change.selections.ranges[index].0 == self.change.selections.ranges[index].1
                && self.change.selections.ranges[..index]
                    .contains(&self.change.selections.ranges[index])
            {
                self.change.selections.ranges.remove(index);
                let main = &mut self.change.selections.main;
                if *main >= index {
                    *main -= 1;
                }
            } else {
                index += 1;
            }
        }
        self.change
    }
}

/// DelWordOrLine (:3858-3925), LineDelete (:3226-3232), Clear (:2418-2453),
/// DelCharBack (:2497-2527), ClearSelection (:2268-2284). LF buffers, no virtual space.
fn delete(
    name: &str,
    text: &str,
    selections: Selections,
    options: Options,
) -> Result<Change, &'static str> {
    if !DELETES.contains(&name) {
        return Err("not a modelled deletion");
    }
    let mut doc = Document::new(text, selections)?;
    if name == "SCI_LINEDELETE" {
        let caret = doc.change.selections.ranges[doc.change.selections.main].1;
        let end = doc.end(caret);
        doc.replace(
            doc.start(caret)..(end + usize::from(end < doc.text.len())),
            "",
        );
    } else {
        let selection_delete = matches!(
            name,
            "SCI_CLEAR" | "SCI_DELETEBACK" | "SCI_DELETEBACKNOTLINE"
        ) && doc.change.selections.ranges.iter().any(|(a, c)| a != c);
        for r in 0..doc.change.selections.ranges.len() {
            let (anchor, caret) = doc.change.selections.ranges[r];
            // Document::BackSpace (:1773-1785), after the selection-active branch has been
            // ruled out. Notepad++'s backspaceUnindents default is false (Parameters.h:740).
            if !selection_delete
                && matches!(name, "SCI_DELETEBACK" | "SCI_DELETEBACKNOTLINE")
                && options.backspace_unindents
            {
                let column = doc.column(caret, options.tab_width);
                let line = doc.line(caret);
                let indentation = doc.column(doc.indent_end(line), options.tab_width);
                if column > 0 && column <= indentation {
                    let new_indent =
                        indentation.saturating_sub(1) / options.tab_width * options.tab_width;
                    let at = doc.set_indent(line, new_indent, options);
                    doc.change.selections.ranges[r] = (at, at);
                    continue;
                }
            }
            let range = if selection_delete {
                anchor.min(caret)..anchor.max(caret)
            } else {
                match name {
                    "SCI_DELLINELEFT" => doc.start(caret)..caret,
                    "SCI_DELLINERIGHT" => {
                        doc.change.selections.ranges[r] = (caret, caret);
                        caret..doc.end(caret)
                    }
                    "SCI_CLEAR" => {
                        let len =
                            if doc.change.selections.ranges.len() > 1 && caret == doc.end(caret) {
                                0
                            } else {
                                doc.text[caret..].chars().next().map_or(0, char::len_utf8)
                            };
                        caret..caret + len
                    }
                    "SCI_DELETEBACK" | "SCI_DELETEBACKNOTLINE" => {
                        let no_join =
                            name == "SCI_DELETEBACKNOTLINE" || doc.change.selections.rectangle;
                        let len = if no_join && caret == doc.start(caret) {
                            0
                        } else {
                            doc.text[..caret]
                                .chars()
                                .next_back()
                                .map_or(0, char::len_utf8)
                        };
                        caret - len..caret
                    }
                    _ => return Err("not a modelled deletion"),
                }
            };
            doc.replace(range, "");
        }
        if selection_delete || matches!(name, "SCI_DELETEBACK" | "SCI_DELETEBACKNOTLINE") {
            doc.thin_rectangle(options)?;
        }
    }
    Ok(doc.finish())
}

/// Editor::Indent (Editor.cxx:4197-4278), with indent size equal to the document's tab
/// width (Scintilla's default indentInChars=0). Rectangles are temporarily stream ranges.
fn indent(
    forwards: bool,
    text: &str,
    selections: Selections,
    options: Options,
) -> Result<Change, &'static str> {
    let mut doc = Document::new(text, selections)?;
    for r in 0..doc.change.selections.ranges.len() {
        let (anchor, caret) = doc.change.selections.ranges[r];
        let (anchor_line, caret_line) = (doc.line(anchor), doc.line(caret));
        if anchor_line == caret_line {
            if forwards {
                doc.replace(anchor.min(caret)..anchor.max(caret), "");
            }
            let caret = doc.change.selections.ranges[r].1;
            let indentation = doc.column(doc.indent_end(caret_line), options.tab_width);
            let column = doc.column(caret, options.tab_width);
            let at = if column <= indentation && options.tab_indents {
                let columns = if forwards {
                    indentation + options.tab_width - indentation % options.tab_width
                } else {
                    indentation.saturating_sub(options.tab_width)
                };
                doc.set_indent(caret_line, columns, options)
            } else if forwards {
                let text = if options.use_tabs {
                    "\t".into()
                } else {
                    " ".repeat(options.tab_width - column % options.tab_width)
                };
                doc.replace(caret..caret, &text);
                caret + text.len()
            } else {
                let target = column.saturating_sub(1) / options.tab_width * options.tab_width;
                let mut at = caret;
                while doc.column(at, options.tab_width) > target {
                    at -= doc.text[..at].chars().next_back().map_or(0, char::len_utf8);
                }
                at
            };
            doc.change.selections.ranges[r] = (at, at);
        } else {
            let anchor_offset = anchor - doc.line_start(anchor_line);
            let caret_offset = caret - doc.line_start(caret_line);
            let first = anchor_line.min(caret_line);
            let mut last = anchor_line.max(caret_line);
            if anchor == doc.line_start(last) || caret == doc.line_start(last) {
                last -= 1;
            }
            // Document::Indent (:1908-1920) works bottom-up and skips empty lines forwards.
            for line in (first..=last).rev() {
                let start = doc.line_start(line);
                if forwards && start == doc.end(start) {
                    continue;
                }
                let columns = doc.column(doc.indent_end(line), options.tab_width);
                doc.set_indent(
                    line,
                    if forwards {
                        columns + options.tab_width
                    } else {
                        columns.saturating_sub(options.tab_width)
                    },
                    options,
                );
            }
            doc.change.selections.ranges[r] = if anchor_line < caret_line {
                (
                    doc.line_start(anchor_line),
                    doc.line_start(caret_line + usize::from(caret_offset != 0)),
                )
            } else {
                (
                    doc.line_start(anchor_line + usize::from(anchor_offset != 0)),
                    doc.line_start(caret_line),
                )
            };
        }
    }
    doc.thin_rectangle(options)?;
    Ok(doc.finish())
}

/// HorizontalMove/SelectionMove (Editor.cxx:3708-3855), VCHomePosition
/// (Document.cxx:581-591). No view-dependent vertical, wrapped or display-line moves.
fn move_carets(name: &str, text: &str, selections: Selections) -> Result<Change, &'static str> {
    let mut doc = Document::new(text, selections)?;
    if name == "SCI_SELECTALL" {
        // Editor.cxx:2449-2451: SetSelection(0, Length), caret first; drop other ranges.
        doc.change.selections = Selections {
            ranges: vec![(text.len(), 0)],
            main: 0,
            rectangle: false,
        };
    } else if name.starts_with("SCI_DOCUMENT") {
        let at = if name.starts_with("SCI_DOCUMENTSTART") {
            0
        } else {
            text.len()
        };
        doc.change.selections = Selections {
            ranges: vec![(at, at)],
            main: 0,
            rectangle: false,
        };
    } else if doc.change.selections.rectangle {
        // HorizontalMove (:3814-3833): a normal move/extend leaves rectangle mode and
        // collapses to its limits, NOT to each row's caret. Only Home/VC/End move further.
        let left = name.contains("LEFT") || name.contains("HOME");
        let limit = doc
            .change
            .selections
            .ranges
            .iter()
            .flat_map(|&(a, c)| [a, c]);
        let at = if left { limit.min() } else { limit.max() }.expect("validated nonempty");
        let at = match name {
            "SCI_HOME" => doc.start(at),
            "SCI_VCHOME" => vc_home(&doc, at),
            "SCI_LINEEND" => doc.end(at),
            _ => at,
        };
        doc.change.selections = Selections {
            ranges: vec![(at, at)],
            main: 0,
            rectangle: false,
        };
    } else {
        for r in 0..doc.change.selections.ranges.len() {
            let (anchor, caret) = doc.change.selections.ranges[r];
            let base = name.strip_suffix("EXTEND").unwrap_or(name);
            let extends = base != name;
            let at = match base {
                "SCI_CHARLEFT" if !extends && anchor != caret => anchor.min(caret),
                "SCI_CHARRIGHT" if !extends && anchor != caret => anchor.max(caret),
                "SCI_CHARLEFT" => previous(text, caret),
                "SCI_CHARRIGHT" => next(text, caret),
                "SCI_HOME" => doc.start(caret),
                "SCI_LINEEND" => doc.end(caret),
                "SCI_VCHOME" => vc_home(&doc, caret),
                "SCI_WORDLEFT" => crate::char_class::next_word_start(text, caret, false),
                "SCI_WORDRIGHT" => crate::char_class::next_word_start(text, caret, true),
                "SCI_WORDLEFTEND" => crate::char_class::next_word_end(text, caret, false),
                "SCI_WORDRIGHTEND" => crate::char_class::next_word_end(text, caret, true),
                "SCI_WORDPARTLEFT" => word_part(text, caret, false),
                "SCI_WORDPARTRIGHT" => word_part(text, caret, true),
                _ => return Err("not a modelled movement"),
            };
            let moved = (if extends { anchor } else { at }, at);
            if extends {
                // SelectionMove calls TrimOtherSelections BEFORE assigning the new range;
                // Trim (Selection.cxx:213-246) retains direction and can empty another range.
                for (i, other) in doc.change.selections.ranges.iter_mut().enumerate() {
                    if i != r {
                        trim(other, moved);
                    }
                }
            }
            doc.change.selections.ranges[r] = moved;
        }
    }
    Ok(doc.finish())
}

fn vc_home(doc: &Document, caret: usize) -> usize {
    let first = doc.indent_end(doc.line(caret));
    if caret == first {
        doc.start(caret)
    } else {
        first
    }
}

fn previous(text: &str, pos: usize) -> usize {
    pos - text[..pos].chars().next_back().map_or(0, char::len_utf8)
}

fn next(text: &str, pos: usize) -> usize {
    pos + text[pos..].chars().next().map_or(0, char::len_utf8)
}

fn trim(other: &mut (usize, usize), range: (usize, usize)) {
    let (mut start, mut end) = (other.0.min(other.1), other.0.max(other.1));
    let (from, to) = (range.0.min(range.1), range.0.max(range.1));
    if from <= end && to >= start {
        if (start > from && end < to) || (start < from && end > to) {
            end = start;
        } else if start <= from {
            end = from;
        } else {
            start = to;
        }
        *other = if other.0 > other.1 {
            (end, start)
        } else {
            (start, end)
        };
    }
}

/// Document::WordPartLeft/Right (:2924-3022), whose case/digit/punctuation helpers are
/// ASCII-only (CharacterType.h). All adjacent non-ASCII scalars form a single part.
fn word_part(text: &str, mut pos: usize, forwards: bool) -> usize {
    let at = |p: usize| text[p..].chars().next().unwrap_or('\0');
    let group = |c: char| match c {
        c if !c.is_ascii() => 0,
        c if c.is_ascii_lowercase() => 1,
        c if c.is_ascii_uppercase() => 2,
        c if c.is_ascii_digit() => 3,
        c if c.is_ascii_punctuation() => 4,
        ' ' | '\t'..='\r' => 5,
        _ => 6,
    };
    if forwards {
        while pos < text.len() && at(pos) == '_' {
            pos = next(text, pos);
        }
        let kind = group(at(pos));
        if kind == 2 && group(at(next(text, pos))) == 1 {
            pos = next(text, pos);
            while pos < text.len() && group(at(pos)) == 1 {
                pos = next(text, pos);
            }
        } else if kind == 6 {
            pos = next(text, pos);
        } else {
            while pos < text.len() && group(at(pos)) == kind {
                pos = next(text, pos);
            }
        }
        if kind == 2 && group(at(pos)) == 1 && group(at(previous(text, pos))) == 2 {
            pos = previous(text, pos);
        }
    } else if pos > 0 {
        pos = previous(text, pos);
        while pos > 0 && at(pos) == '_' {
            pos = previous(text, pos);
        }
        if pos > 0 {
            let kind = group(at(pos));
            pos = previous(text, pos);
            if kind == 6 {
                return next(text, pos);
            }
            while pos > 0 && group(at(pos)) == kind {
                pos = previous(text, pos);
            }
            let same = group(at(pos)) == kind || (kind == 1 && group(at(pos)) == 2);
            if !same {
                pos = next(text, pos);
            }
        }
    }
    pos
}

#[cfg(test)]
mod tests {
    use super::*;

    fn selections(ranges: &[(usize, usize)], main: usize, rectangle: bool) -> Selections {
        Selections {
            ranges: ranges.to_vec(),
            main,
            rectangle,
        }
    }

    fn run(name: &str, text: &str, sels: Selections) -> (String, Selections) {
        let change = apply(name, text, sels, Options::default()).expect("model");
        let mut text = text.to_owned();
        for (range, replacement) in change.edits {
            text.replace_range(range, &replacement);
        }
        (text, change.selections)
    }

    // Editor.cxx:3870-3906: left deletion preserves anchor 3, which DeleteChars moves to 2;
    // caret 1 moves to 0. ClearSelection (:2268-2284) then deletes [0,2), leaving only d.
    #[test]
    fn line_left_then_clear_preserves_the_anchor() {
        let (text, sels) = run("SCI_DELLINELEFT", "abcd", selections(&[(3, 1)], 0, false));
        assert_eq!((&*text, &sels.ranges), ("bcd", &vec![(2, 0)]));
        assert_eq!(run("SCI_CLEAR", &text, sels).0, "d");
    }

    // Editor.cxx:3874 collapses each rightward range before deleting to LineEndPosition.
    // LineDelete (:3226-3232) uses ONLY the main caret's line, regardless of selected text.
    #[test]
    fn line_deletes_at_every_caret_and_in_rectangles() {
        for rectangle in [false, true] {
            let input = selections(&[(2, 1), (6, 5)], 0, rectangle);
            assert_eq!(
                run("SCI_DELLINELEFT", "abc\ndef", input.clone()),
                ("bc\nef".into(), selections(&[(1, 0), (4, 3)], 0, rectangle))
            );
            assert_eq!(
                run("SCI_DELLINERIGHT", "abc\ndef", input.clone()),
                ("a\nd".into(), selections(&[(1, 1), (3, 3)], 0, rectangle))
            );
            assert_eq!(
                run("SCI_LINEDELETE", "abc\ndef", input),
                ("def".into(), selections(&[(0, 0), (2, 1)], 0, rectangle))
            );
        }
    }

    // Clear and DelCharBack (:2418-2453,2497-2527) call ClearSelection if ANY range is
    // nonempty: the empty range is preserved, not used to delete a neighbouring character.
    #[test]
    fn selection_deletes_do_not_apply_zed_bracket_or_indent_rules() {
        for name in ["SCI_CLEAR", "SCI_DELETEBACK", "SCI_DELETEBACKNOTLINE"] {
            for rectangle in [false, true] {
                assert_eq!(
                    run(name, "ab\ncd", selections(&[(2, 1), (4, 5)], 1, rectangle)),
                    ("a\nc".into(), selections(&[(1, 1), (3, 3)], 1, rectangle))
                );
                assert_eq!(
                    // A short first row clamps the rectangle's left edge at its EOL.
                    run(name, "a\nbcd", selections(&[(1, 1), (3, 4)], 1, rectangle)),
                    ("a\nbd".into(), selections(&[(1, 1), (3, 3)], 1, rectangle))
                );
            }
            // Two ranges on ONE line are a stream selection, never a rectangle.
            assert_eq!(
                run(name, "abc", selections(&[(0, 0), (1, 2)], 1, false)),
                ("ac".into(), selections(&[(0, 0), (1, 1)], 1, false))
            );
        }
    }

    // Clear (:2437) never eats an EOL with multiple empty carets; BackSpace (:2503) never
    // joins lines for a rectangle or DELETEBACKNOTLINE. UTF-8 deletes one scalar, not a cluster.
    #[test]
    fn empty_carets_and_unicode_deletion() {
        assert_eq!(
            run(
                "SCI_CLEAR",
                "ab\ncd",
                selections(&[(2, 2), (5, 5)], 1, false)
            )
            .0,
            "ab\ncd"
        );
        for name in ["SCI_DELETEBACK", "SCI_DELETEBACKNOTLINE"] {
            assert_eq!(
                run(name, "ab\ncd", selections(&[(3, 3)], 0, true)).0,
                "ab\ncd"
            );
        }
        assert_eq!(
            run(
                "SCI_DELETEBACK",
                "e\u{301}x",
                selections(&[(3, 3)], 0, false)
            )
            .0,
            "ex"
        );
        assert_eq!(
            run(
                "SCI_DELETEBACKNOTLINE",
                "ab\ncd",
                selections(&[(3, 3)], 0, false)
            )
            .0,
            "ab\ncd"
        );
        assert_eq!(
            run("SCI_DELETEBACK", "ab\ncd", selections(&[(3, 3)], 0, false)).0,
            "abcd"
        );
        for name in DELETES {
            assert_eq!(run(name, "", selections(&[(0, 0)], 0, false)).0, "");
        }
    }

    #[test]
    fn invalid_offsets_are_rejected() {
        for sels in [
            selections(&[], 0, false),
            selections(&[(0, 9)], 0, false),
            selections(&[(1, 1)], 0, false),
            selections(&[(0, 0)], 1, false),
        ] {
            assert!(apply("SCI_CLEAR", "é", sels, Options::default()).is_err());
        }
    }

    fn with_options(
        name: &str,
        text: &str,
        ranges: &[(usize, usize)],
        rectangle: bool,
        options: Options,
    ) -> (String, Selections) {
        let change = apply(
            name,
            text,
            selections(ranges, ranges.len() - 1, rectangle),
            options,
        )
        .expect("model");
        let mut text = text.to_owned();
        for (range, replacement) in change.edits {
            text.replace_range(range, &replacement);
        }
        (text, change.selections)
    }

    // Editor.cxx:4210-4248: delete the one-line selection, then insert a tab or enough
    // spaces to the next tab stop. Backtab beyond indentation moves only. Each rectangle
    // row is treated as a stream range (:4201); the flag is restored (:4276).
    #[test]
    fn tabs_at_multiple_carets_and_rectangles() {
        for rectangle in [false, true] {
            for (use_tabs, expected, carets) in [
                (false, "a   d\ne   h", vec![(4, 4), (10, 10)]),
                (true, "a\td\ne\th", vec![(2, 2), (6, 6)]),
            ] {
                assert_eq!(
                    with_options(
                        "SCI_TAB",
                        "abcd\nefgh",
                        &[(3, 1), (6, 8)],
                        rectangle,
                        Options {
                            use_tabs,
                            ..Default::default()
                        }
                    ),
                    (expected.into(), selections(&carets, 1, rectangle))
                );
            }
            assert_eq!(
                with_options(
                    "SCI_BACKTAB",
                    "    ab\n    cd",
                    &[(5, 6), (12, 13)],
                    rectangle,
                    Options::default()
                ),
                (
                    "    ab\n    cd".into(),
                    selections(&[(4, 4), (11, 11)], 1, rectangle)
                )
            );
        }
    }

    // :4219 rounds indentation 2 up to 4, but disabling tabIndents inserts at column 1.
    // :4238 subtracts one indent step, not a rounded tab stop. Document::Indent
    // (:1908-1920) excludes empty lines forwards and an unselected final line (:4257).
    #[test]
    fn tab_settings_and_multiline_endpoints() {
        for tab_indents in [true, false] {
            assert_eq!(
                with_options(
                    "SCI_TAB",
                    "  ab",
                    &[(1, 1)],
                    false,
                    Options {
                        tab_indents,
                        ..Default::default()
                    }
                )
                .0,
                if tab_indents { "    ab" } else { "     ab" }
            );
        }
        assert_eq!(
            with_options(
                "SCI_TAB",
                "abcd",
                &[(1, 3)],
                false,
                Options {
                    tab_width: 2,
                    ..Default::default()
                }
            )
            .0,
            "a d"
        );
        assert_eq!(
            with_options(
                "SCI_BACKTAB",
                "      ab",
                &[(2, 2)],
                false,
                Options::default()
            ),
            ("  ab".into(), selections(&[(2, 2)], 0, false))
        );
        assert_eq!(
            with_options("SCI_TAB", "a\n\nb\nc", &[(0, 5)], false, Options::default()),
            ("    a\n\n    b\nc".into(), selections(&[(0, 13)], 0, false))
        );
        assert_eq!(
            with_options(
                "SCI_BACKTAB",
                "    a\n    b\nc",
                &[(11, 0)],
                false,
                Options::default()
            ),
            ("a\nb\nc".into(), selections(&[(4, 0)], 0, false))
        );
        assert!(
            apply(
                "SCI_TAB",
                "",
                selections(&[(0, 0)], 0, false),
                Options {
                    tab_width: 0,
                    ..Default::default()
                }
            )
            .is_err()
        );
    }

    // Document::BackSpace (:1773-1785) with backspaceUnindents chooses PreviousTab of
    // indentation 6 -> 4, not of caret column 2. With its N++ default false delete one space.
    #[test]
    fn backspace_respects_unindent_setting() {
        for rectangle in [false, true] {
            for name in ["SCI_DELETEBACK", "SCI_DELETEBACKNOTLINE"] {
                assert_eq!(
                    with_options(
                        name,
                        "      ab\n      cd",
                        &[(2, 2), (11, 11)],
                        rectangle,
                        Options {
                            backspace_unindents: true,
                            ..Default::default()
                        }
                    ),
                    (
                        "    ab\n    cd".into(),
                        selections(&[(4, 4), (11, 11)], 1, rectangle)
                    )
                );
            }
        }
    }

    // Editor.cxx:4064-4068 and Selection::DropAdditionalRanges (:475): main index 0
    // deliberately is not last, and rectangle mode suppresses dropping any range.
    #[test]
    fn cancel_preserves_main_direction_and_rectangles() {
        for rectangle in [false, true] {
            let input = selections(&[(2, 1), (5, 4)], 0, rectangle);
            assert_eq!(
                run("SCI_CANCEL", "ab\ncd", input.clone()),
                (
                    "ab\ncd".into(),
                    if rectangle {
                        input
                    } else {
                        selections(&[(2, 1)], 0, false)
                    }
                )
            );
        }
    }

    // Editor::SelectionMove (:3708-3751) moves from the caret except CharLeft/Right,
    // which collapse a nonempty selection to its edge. Indent is 0 in both lines;
    // word start/end at columns 0/2/3/5 follow Document.cxx:2150-2233. WordPart's
    // spaces are a separate run (:2924-3022). Each EXTEND keeps anchor columns 1.
    #[test]
    fn every_horizontal_message_with_multiple_ranges_and_a_rectangle() {
        let text = "ab cd\nef gh";
        for name in MOVES {
            let base = name.strip_suffix("EXTEND").unwrap_or(name);
            let extends = base != *name;
            let targets = match base {
                "SCI_CHARLEFT" => (1, 7),
                "SCI_CHARRIGHT" => (2, 8),
                "SCI_HOME" | "SCI_VCHOME" | "SCI_WORDLEFT" | "SCI_WORDLEFTEND"
                | "SCI_WORDPARTLEFT" => (0, 6),
                "SCI_LINEEND" | "SCI_WORDRIGHTEND" => (5, 11),
                "SCI_WORDRIGHT" | "SCI_WORDPARTRIGHT" => (3, 9),
                "SCI_SELECTALL" | "SCI_DOCUMENTSTART" | "SCI_DOCUMENTEND" => (0, 0),
                _ => panic!("missing hand-derived oracle for {name}"),
            };
            let targets = match (*name, extends) {
                ("SCI_CHARLEFTEXTEND", true) => (1, 7),
                ("SCI_CHARRIGHTEXTEND", true) => (3, 9),
                _ => targets,
            };
            let stream = match *name {
                "SCI_SELECTALL" => selections(&[(11, 0)], 0, false),
                "SCI_DOCUMENTSTART" => selections(&[(0, 0)], 0, false),
                "SCI_DOCUMENTEND" => selections(&[(11, 11)], 0, false),
                _ if extends => selections(&[(1, targets.0), (7, targets.1)], 0, false),
                _ => selections(&[(targets.0, targets.0), (targets.1, targets.1)], 0, false),
            };
            assert_eq!(
                run(name, text, selections(&[(1, 2), (7, 8)], 0, false)),
                (text.into(), stream),
                "{name}"
            );
            // HorizontalMove (:3814-3833) leaves rectangle mode at its low/high limit;
            // only non-extended Home/VC/End go on to the corresponding line edge.
            let at = match *name {
                "SCI_HOME" | "SCI_VCHOME" | "SCI_DOCUMENTSTART" => 0,
                "SCI_LINEEND" | "SCI_DOCUMENTEND" => 11,
                _ if name.contains("LEFT") || name.contains("HOME") => 1,
                _ => 8,
            };
            let expected = if *name == "SCI_SELECTALL" {
                (11, 0)
            } else {
                (at, at)
            };
            assert_eq!(
                run(name, text, selections(&[(1, 2), (7, 8)], 0, true)),
                (text.into(), selections(&[expected], 0, false)),
                "rectangle {name}"
            );
        }
    }

    // Document::WordPartRight (:2978-3022): HTTPServer stops before S, Server before
    // 2, digits before _, the separator is skipped, then all adjacent non-ASCII scalars.
    // WordPartLeft (:2928-2975) includes the capital before a lower-case run.
    #[test]
    fn subwords_use_scintillas_ascii_case_and_non_ascii_runs() {
        let text = "HTTPServer2_é漢";
        for (from, to) in [(0, 4), (4, 10), (10, 11), (11, 17)] {
            assert_eq!(
                run(
                    "SCI_WORDPARTRIGHT",
                    text,
                    selections(&[(from, from)], 0, false)
                )
                .1
                .ranges,
                [(to, to)]
            );
        }
        for (from, to) in [(17, 12), (12, 10), (10, 4), (4, 0)] {
            assert_eq!(
                run(
                    "SCI_WORDPARTLEFT",
                    text,
                    selections(&[(from, from)], 0, false)
                )
                .1
                .ranges,
                [(to, to)]
            );
        }
    }

    // RemoveDuplicates (:579-595) removes later empty duplicates and decrements main
    // when >= that index: main 2 becomes 1, NOT the earlier duplicate's index 0.
    #[test]
    fn colliding_carets_follow_scintillas_main_index_rule() {
        assert_eq!(
            run(
                "SCI_HOME",
                "ab\ncd",
                selections(&[(1, 1), (4, 4), (2, 2)], 2, false)
            )
            .1,
            selections(&[(0, 0), (3, 3)], 1, false)
        );
    }

    // SetLineIndentation deletes then inserts (Document.cxx:1806-1819); insertion at
    // an empty selection stays put (Selection.cxx:131-143). The second Tab sees column
    // zero after the first changed indentation, and increases 4 to 8, moving the first to 0.
    #[test]
    fn indentation_updates_other_empty_carets_as_scintilla_does() {
        assert_eq!(
            with_options(
                "SCI_TAB",
                "  ab",
                &[(1, 1), (2, 2)],
                false,
                Options::default()
            ),
            ("        ab".into(), selections(&[(0, 0), (8, 8)], 1, false))
        );
    }

    // The first row's Tab reaches column 8; the second reaches column 4 while text
    // continues beyond it. ThinRectangularRange (:608-617,581-605) must re-project
    // x=first-caret onto row two. Reject rather than guess from logical columns.
    #[test]
    fn rectangle_thinning_that_needs_geometry_is_rejected() {
        assert!(
            apply(
                "SCI_TAB",
                "      a\nbcdefghijk",
                selections(&[(1, 1), (9, 9)], 1, true),
                Options::default()
            )
            .is_err_and(|reason| reason.contains("geometry"))
        );
    }
}
