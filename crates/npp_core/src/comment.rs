//! Line and stream comments (EDIT-CMT-1, docs/spec/03-editing.md).
//!
//! Ports of `Notepad_plus::doBlockComment` (`Notepad_plus.cpp:5529-5834`),
//! `Notepad_plus::doStreamComment` (`:5836-5928`) and `Notepad_plus::undoStreamComment`
//! (`:9008-9217`) at v8.9.9, dispatched from `NppCommands.cpp:2201-2219`. The functions take
//! the document's text as Scintilla holds it (bytes, any of CR LF, LF and CR as line breaks)
//! and the main selection, and return the edits in the order Scintilla applies them and the
//! selection Notepad++ leaves.
//!
//! Notepad++ reads only the main selection; every path that changes anything ends in
//! `SCI_SETSEL` or `SCI_GOTOPOS`, which drop the other selections. [`Outcome::selection`] is
//! `None` where Notepad++ returns before touching the selection.
//!
//! The space after a line-comment symbol is hard coded (`Notepad_plus.cpp:5622-5627`), not a
//! setting; BaanC alone gets none.

use std::ops::Range;

use crate::charclass::{self, CharClass};

/// The three menu modes of `doBlockComment` (`comment_mode`, `Notepad_plus.h:184`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockMode {
    /// `IDM_EDIT_BLOCK_COMMENT`, `cm_toggle`.
    Toggle,
    /// `IDM_EDIT_BLOCK_COMMENT_SET`, `cm_comment`.
    Comment,
    /// `IDM_EDIT_BLOCK_UNCOMMENT`, `cm_uncomment`.
    Uncomment,
}

/// The two languages `doBlockComment` treats apart (`Notepad_plus.cpp:5626`, `:5655-5658`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Quirk {
    #[default]
    None,
    /// `L_BAANC`: no space after the symbol, comments at line start, comments empty lines.
    BaanC,
    /// `L_FORTRAN_77`: comments at line start.
    Fortran77,
}

/// A language's comment symbols, from `langs.xml` (`commentLine`, `commentStart`,
/// `commentEnd`) or a UDL's comment keywords. An empty string is a missing symbol.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Symbols<'a> {
    pub line: &'a str,
    pub start: &'a str,
    pub end: &'a str,
    pub quirk: Quirk,
}

impl Symbols<'_> {
    fn has_stream(&self) -> bool {
        !self.start.is_empty() && !self.end.is_empty()
    }
}

/// A stream selection as Scintilla stores it: the anchor stays, the caret moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selection {
    pub anchor: usize,
    pub caret: usize,
}

/// One change, at byte offsets of the text left by the edits before it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub range: Range<usize>,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Outcome {
    /// Applied in order, each at offsets of the text the previous ones left.
    pub edits: Vec<Edit>,
    /// The single selection Notepad++ sets, or `None` when it leaves the selections alone.
    pub selection: Option<Selection>,
}

/// Applies `edits` in order.
pub fn apply(text: &str, edits: &[Edit]) -> String {
    let mut bytes = text.as_bytes().to_vec();
    for edit in edits {
        bytes.splice(edit.range.clone(), edit.text.bytes());
    }
    String::from_utf8(bytes).expect("comment edits keep UTF-8 boundaries")
}

/// `doBlockComment(mode)`.
pub fn block_comment(
    text: &str,
    symbols: Symbols,
    selection: Selection,
    mode: BlockMode,
) -> Outcome {
    let mut doc = Doc::new(text, selection);
    doc.block_comment(symbols, mode);
    doc.outcome()
}

/// `doStreamComment()`, `IDM_EDIT_STREAM_COMMENT`.
pub fn stream_comment(text: &str, symbols: Symbols, selection: Selection) -> Outcome {
    let mut doc = Doc::new(text, selection);
    doc.stream_comment(symbols);
    doc.outcome()
}

/// `undoStreamComment()`, `IDM_EDIT_STREAM_UNCOMMENT` (`tryBlockComment = true`).
pub fn stream_uncomment(text: &str, symbols: Symbols, selection: Selection) -> Outcome {
    let mut doc = Doc::new(text, selection);
    doc.undo_stream_comment(symbols, true);
    doc.outcome()
}

/// The Scintilla calls the three functions make, over a byte buffer. Positions are `i64`
/// because Notepad++'s `size_t` arithmetic can go below zero, and Scintilla clamps.
struct Doc {
    bytes: Vec<u8>,
    anchor: i64,
    caret: i64,
    selection_set: bool,
    edits: Vec<Edit>,
}

impl Doc {
    fn new(text: &str, selection: Selection) -> Self {
        let len = text.len();
        Doc {
            bytes: text.as_bytes().to_vec(),
            anchor: selection.anchor.min(len) as i64,
            caret: selection.caret.min(len) as i64,
            selection_set: false,
            edits: Vec::new(),
        }
    }

    fn outcome(self) -> Outcome {
        Outcome {
            edits: self.edits,
            selection: self.selection_set.then_some(Selection {
                anchor: self.anchor as usize,
                caret: self.caret as usize,
            }),
        }
    }

    fn len(&self) -> i64 {
        self.bytes.len() as i64
    }

    fn clamp(&self, pos: i64) -> i64 {
        pos.clamp(0, self.len())
    }

    /// Snaps `pos` forward to a UTF-8 character boundary in `self.bytes`, as Scintilla's
    /// `MovePositionOutsideChar` does so a +1 byte nudge never lands inside a multi-byte scalar.
    fn snap_utf8_forward(&self, pos: i64) -> i64 {
        let mut at = self.clamp(pos) as usize;
        while at < self.bytes.len() && (self.bytes[at] & 0xC0) == 0x80 {
            at += 1;
        }
        at as i64
    }

    fn selection_start(&self) -> i64 {
        self.anchor.min(self.caret)
    }

    fn selection_end(&self) -> i64 {
        self.anchor.max(self.caret)
    }

    /// `SCI_SETSEL` (`Editor.cxx:6431-6443`): a negative start empties the selection at the end.
    fn set_sel(&mut self, start: i64, end: i64) {
        let end = if end < 0 { self.len() } else { end };
        let start = if start < 0 { end } else { start };
        self.anchor = self.clamp(start);
        self.caret = self.clamp(end);
        self.selection_set = true;
    }

    /// `SCI_GOTOPOS(end)` then `SCI_SETCURRENTPOS(start)`: the caret at the start.
    fn goto_then_caret(&mut self, end: i64, start: i64) {
        self.anchor = self.clamp(end);
        self.caret = self.clamp(start);
        self.selection_set = true;
    }

    /// Sets the selection as all three functions do at their end.
    fn reset_selection(&mut self, move_caret: bool, start: i64, end: i64) {
        if move_caret {
            self.goto_then_caret(end, start);
        } else {
            self.set_sel(start, end);
        }
    }

    /// `SCI_INSERTTEXT`.
    fn insert(&mut self, pos: i64, text: &str) {
        let pos = self.clamp(pos) as usize;
        self.bytes.splice(pos..pos, text.bytes());
        self.edits.push(Edit {
            range: pos..pos,
            text: text.to_owned(),
        });
    }

    /// `SCI_SETSEL(start, end)` then `SCI_REPLACESEL("")`.
    fn delete(&mut self, start: i64, end: i64) {
        self.set_sel(start, end);
        let (from, to) = (
            self.selection_start() as usize,
            self.selection_end() as usize,
        );
        if from < to {
            self.bytes.drain(from..to);
            self.edits.push(Edit {
                range: from..to,
                text: String::new(),
            });
        }
        self.anchor = from as i64;
        self.caret = from as i64;
    }

    fn line_starts(&self) -> Vec<i64> {
        let mut starts = vec![0];
        for (i, &b) in self.bytes.iter().enumerate() {
            let crlf = b == b'\r' && self.bytes.get(i + 1) == Some(&b'\n');
            if b == b'\n' || (b == b'\r' && !crlf) {
                starts.push(i as i64 + 1);
            }
        }
        starts
    }

    /// `SCI_LINEFROMPOSITION`.
    fn line_from_position(&self, pos: i64) -> usize {
        self.line_starts().partition_point(|&start| start <= pos) - 1
    }

    /// `SCI_POSITIONFROMLINE`.
    fn line_start(&self, line: usize) -> i64 {
        self.line_starts()[line]
    }

    /// `SCI_GETLINEENDPOSITION`: before the line's CR LF, LF or CR.
    fn line_end(&self, line: usize) -> i64 {
        let start = self.line_start(line) as usize;
        let rest = &self.bytes[start..];
        (start
            + rest
                .iter()
                .position(|&b| b == b'\r' || b == b'\n')
                .unwrap_or(rest.len())) as i64
    }

    /// `SCI_GETLINEINDENTPOSITION` (`Document.cxx:1820-1828`).
    fn line_indent(&self, line: usize) -> i64 {
        let start = self.line_start(line) as usize;
        let spaces = self.bytes[start..]
            .iter()
            .take_while(|&&b| b == b' ' || b == b'\t')
            .count();
        (start + spaces) as i64
    }

    /// `getGenericText` into a C string: the bytes up to the first NUL, empty out of range.
    fn c_text(&self, from: i64, to: i64) -> Vec<u8> {
        let (from, to) = (self.clamp(from) as usize, self.clamp(to) as usize);
        let range = self.bytes.get(from..to).unwrap_or_default();
        range.iter().take_while(|&&b| b != 0).copied().collect()
    }

    /// `SCI_SEARCHINTARGET` with `SCFIND_WORDSTART` and no `SCFIND_MATCHCASE`
    /// (`Document.cxx:2352-2560`). Backward (`to < from`), a match ends at or before `from`;
    /// forward, it starts at or after `from`.
    fn search(&self, needle: &str, from: i64, to: i64) -> Option<i64> {
        let needle = needle.as_bytes();
        let n = needle.len() as i64;
        let matches = |p: i64| {
            p >= 0
                && p + n <= self.len()
                && self.bytes[p as usize..(p + n) as usize].eq_ignore_ascii_case(needle)
                && self.is_word_start_at(p)
        };
        if to < from {
            (to..=from - n).rev().find(|&p| matches(p))
        } else {
            (from..=to - n).find(|&p| matches(p))
        }
    }

    /// `Document::IsWordStartAt` (`Document.cxx:2248-2259`).
    fn is_word_start_at(&self, pos: i64) -> bool {
        let Some((here, _)) = charclass::char_after(&self.bytes, pos as usize) else {
            return false;
        };
        let here = charclass::class(here);
        let before = charclass::char_before(&self.bytes, pos as usize)
            .map_or(CharClass::Space, |(c, _)| charclass::class(c));
        here != before && matches!(here, CharClass::Word | CharClass::Punctuation)
    }

    fn block_comment(&mut self, symbols: Symbols, mode: BlockMode) {
        let advanced = if symbols.line.is_empty() {
            if !symbols.has_stream() {
                return;
            }
            match mode {
                BlockMode::Comment | BlockMode::Toggle => true,
                BlockMode::Uncomment => {
                    self.undo_stream_comment(symbols, false);
                    return;
                }
            }
        } else {
            false
        };

        let spec = BlockSpec::new(symbols, advanced);
        let mut sel = BlockSelection::from_doc(self);
        let mut uncomments = 0;

        for i in sel.start_line..=sel.end_line {
            let line_start = self.line_start(i);
            let mut line_indent = self.line_indent(i);
            let line_end = self.line_end(i);
            if line_indent == line_end && !spec.comment_empty_lines {
                continue;
            }
            if spec.avoid_indent {
                line_indent = line_start;
            }
            let bounds = LineBounds {
                index: i,
                start: line_start,
                indent: line_indent,
                end: line_end,
            };
            let line = self.c_text(bounds.indent, bounds.end);
            if mode != BlockMode::Comment
                && self.try_uncomment_on_line(&bounds, &line, &spec, &mut sel)
            {
                uncomments += 1;
                continue;
            }
            if mode != BlockMode::Uncomment {
                self.insert_block_comment_on_line(&bounds, &spec, &mut sel);
            }
        }

        self.reset_selection(sel.move_caret, sel.start, sel.end);
        if mode == BlockMode::Uncomment && uncomments == 0 {
            self.undo_stream_comment(symbols, false);
        }
    }

    fn try_uncomment_on_line(
        &mut self,
        bounds: &LineBounds,
        line: &[u8],
        spec: &BlockSpec<'_>,
        sel: &mut BlockSelection,
    ) -> bool {
        if !spec.advanced {
            self.try_uncomment_line(bounds, line, spec, sel)
        } else {
            self.try_uncomment_stream_line(bounds, line, spec, sel)
        }
    }

    fn try_uncomment_line(
        &mut self,
        bounds: &LineBounds,
        line: &[u8],
        spec: &BlockSpec<'_>,
        sel: &mut BlockSelection,
    ) -> bool {
        let n = if spec.baan {
            spec.comment_len
        } else {
            spec.comment_len - 1
        };
        if !strnicmp(line, spec.comment.as_bytes(), n) {
            return false;
        }
        let has_space = line
            .get((spec.comment_len - 1) as usize)
            .copied()
            .unwrap_or(0)
            == b' ';
        let len = if has_space || spec.baan {
            spec.comment_len
        } else {
            spec.comment_len - 1
        };
        self.delete(bounds.indent, bounds.indent + len);
        sel.adjust_delete_prefix(self, bounds, len);
        true
    }

    fn try_uncomment_stream_line(
        &mut self,
        bounds: &LineBounds,
        line: &[u8],
        spec: &BlockSpec<'_>,
        sel: &mut BlockSelection,
    ) -> bool {
        let l = line.len() as i64;
        let min_len = (spec.adv_start_len - 1) + (spec.adv_end_len - 1);
        // `substr` past the end throws in Notepad++ (`:5725`); a line too short to hold
        // both delimiters without overlapping is left alone here.
        let ends = l >= min_len
            && strnicmp(
                &line[(l - spec.adv_end_len + 1) as usize..],
                spec.symbols.end.as_bytes(),
                spec.adv_end_len - 1,
            );
        if !strnicmp(line, spec.adv_start.as_bytes(), spec.adv_start_len - 1) || !ends {
            return false;
        }
        let at = |k: i64| line.get(k as usize).copied().unwrap_or(0);
        let start_len = if at(spec.adv_start_len - 1) == b' '
            && spec.adv_start_len + (spec.adv_end_len - 1) <= l
        {
            spec.adv_start_len
        } else {
            spec.adv_start_len - 1
        };
        let end_len = if l >= spec.adv_end_len
            && at(l - spec.adv_end_len) == b' '
            && start_len + spec.adv_end_len <= l
        {
            spec.adv_end_len
        } else {
            spec.adv_end_len - 1
        };
        self.delete(bounds.indent, bounds.indent + start_len);
        self.delete(bounds.end - start_len - end_len, bounds.end - start_len);
        sel.adjust_delete_wrapped(self, bounds, start_len, end_len);
        true
    }

    fn insert_block_comment_on_line(
        &mut self,
        bounds: &LineBounds,
        spec: &BlockSpec<'_>,
        sel: &mut BlockSelection,
    ) {
        if !spec.advanced {
            self.insert(bounds.indent, &spec.comment);
            sel.adjust_insert_prefix(bounds.index, bounds.indent, spec.comment_len);
        } else {
            self.insert(bounds.indent, &spec.adv_start);
            self.insert(bounds.end + spec.adv_start_len, &spec.adv_end);
            sel.adjust_insert_wrapped(
                bounds.index,
                bounds.indent,
                bounds.end,
                spec.adv_start_len,
                spec.adv_end_len,
            );
        }
    }

    fn stream_comment(&mut self, symbols: Symbols) {
        if !symbols.has_stream() {
            if !symbols.line.is_empty() {
                self.block_comment(symbols, BlockMode::Comment);
            }
            return;
        }
        let start_comment = format!("{} ", symbols.start);
        let end_comment = format!(" {}", symbols.end);
        let start_comment_length = start_comment.len() as i64;
        let mut selection_start = self.selection_start();
        let mut selection_end = self.selection_end();
        let move_caret = self.caret < selection_end;
        if selection_end <= selection_start {
            let line = self.line_from_position(selection_start);
            selection_start = self.line_indent(line);
            selection_end = self.line_end(line);
        }
        self.insert(selection_start, &start_comment);
        selection_end += start_comment_length;
        selection_start += start_comment_length;
        self.insert(selection_end, &end_comment);
        self.reset_selection(move_caret, selection_start, selection_end);
    }

    fn undo_stream_comment(&mut self, symbols: Symbols, try_block_comment: bool) {
        if !symbols.has_stream() {
            if !symbols.line.is_empty() && try_block_comment {
                self.block_comment(symbols, BlockMode::Uncomment);
            }
            return;
        }
        let (start, end) = (symbols.start, symbols.end);
        loop {
            let selection_start = self.selection_start();
            let selection_end = self.selection_end();
            let move_caret = self.caret < selection_end;
            let doc_length = self.len();

            let start_before = self.search(start, selection_start, 0);
            let end_before = self.search(end, selection_start, 0);
            let start_after = self.search(start, selection_start, doc_length);
            let end_after = self.search(end, selection_start, doc_length);
            let around = |sb: Option<i64>, eb: Option<i64>, sa: Option<i64>, ea: Option<i64>| {
                let (s, e) = (sb?, ea?);
                let no_end_between = eb.is_none_or(|eb| s >= eb);
                let no_start_between = sa.is_none_or(|sa| e <= sa);
                (no_end_between && no_start_between).then_some((s, e))
            };

            let found = around(start_before, end_before, start_after, end_after).or_else(|| {
                let start_before_end = self.search(start, selection_end, 0);
                let end_before_end = self.search(end, selection_end, 0);
                let start_after_end = self.search(start, selection_end, doc_length);
                let end_after_end = self.search(end, selection_end, doc_length);
                around(
                    start_before_end,
                    end_before_end,
                    start_after_end,
                    end_after_end,
                )
                .or_else(|| {
                    let inside = start_after.is_some_and(|p| p < selection_end)
                        && end_before_end.is_some_and(|p| p > selection_start);
                    // The end found after the selection start, as `:9144-9145` takes it.
                    if inside {
                        start_after.zip(end_after)
                    } else {
                        None
                    }
                })
            });
            let Some((pos_start_comment, mut pos_end_comment)) = found else {
                return;
            };

            let mut start_comment_length = start.len() as i64;
            let mut end_comment_length = end.len() as i64;
            if self.c_text(pos_end_comment - 1, pos_end_comment).first() == Some(&b' ') {
                end_comment_length += 1;
                pos_end_comment -= 1;
            }
            self.delete(pos_end_comment, pos_end_comment + end_comment_length);
            let after_start = pos_start_comment + start_comment_length;
            if self.c_text(after_start, after_start + 1).first() == Some(&b' ') {
                start_comment_length += 1;
            }
            self.delete(pos_start_comment, pos_start_comment + start_comment_length);

            let selection_start_move = if selection_start > pos_start_comment {
                if selection_start >= pos_start_comment + start_comment_length {
                    -start_comment_length
                } else {
                    -(selection_start - pos_start_comment)
                }
            } else {
                0
            };
            let selection_end_move = if selection_end >= pos_end_comment + end_comment_length {
                -(start_comment_length + end_comment_length)
            } else if selection_end <= pos_end_comment {
                -start_comment_length
            } else {
                -(start_comment_length + (selection_end - pos_end_comment))
            };
            self.reset_selection(
                move_caret,
                selection_start + selection_start_move,
                selection_end + selection_end_move,
            );
        }
    }
}

struct LineBounds {
    index: usize,
    start: i64,
    indent: i64,
    end: i64,
}

struct BlockSpec<'a> {
    symbols: Symbols<'a>,
    advanced: bool,
    baan: bool,
    comment: String,
    comment_len: i64,
    adv_start: String,
    adv_start_len: i64,
    adv_end: String,
    adv_end_len: i64,
    avoid_indent: bool,
    comment_empty_lines: bool,
}

impl<'a> BlockSpec<'a> {
    fn new(symbols: Symbols<'a>, advanced: bool) -> Self {
        let baan = symbols.quirk == Quirk::BaanC;
        let comment = if baan {
            symbols.line.to_owned()
        } else {
            format!("{} ", symbols.line)
        };
        let comment_len = comment.len() as i64;
        let adv_start = format!("{} ", symbols.start);
        let adv_end = format!(" {}", symbols.end);
        let (adv_start_len, adv_end_len) = (adv_start.len() as i64, adv_end.len() as i64);
        Self {
            symbols,
            advanced,
            baan,
            comment,
            comment_len,
            adv_start,
            adv_start_len,
            adv_end,
            adv_end_len,
            avoid_indent: matches!(symbols.quirk, Quirk::Fortran77 | Quirk::BaanC),
            comment_empty_lines: baan,
        }
    }
}

struct BlockSelection {
    start: i64,
    end: i64,
    move_caret: bool,
    start_line: usize,
    end_line: usize,
}

impl BlockSelection {
    fn from_doc(doc: &Doc) -> Self {
        let start = doc.selection_start();
        let end = doc.selection_end();
        let move_caret = doc.caret < end;
        let start_line = doc.line_from_position(start);
        let mut end_line = doc.line_from_position(end);
        if end_line > start_line && end == doc.line_start(end_line) {
            end_line -= 1;
        }
        Self {
            start,
            end,
            move_caret,
            start_line,
            end_line,
        }
    }

    fn adjust_delete_prefix(&mut self, doc: &Doc, bounds: &LineBounds, len: i64) {
        if bounds.index == self.start_line {
            if self.start > bounds.indent + len {
                self.start -= len;
            } else if self.start > bounds.indent {
                self.start = bounds.indent;
            }
        }
        if bounds.index == self.end_line {
            if self.end > bounds.indent + len {
                self.end -= len;
            } else if self.end > bounds.indent {
                self.end = bounds.indent;
                if bounds.indent == bounds.start && bounds.index != self.start_line {
                    self.end = doc.snap_utf8_forward(self.end + 1);
                }
            }
        } else {
            self.end -= len;
        }
    }

    fn adjust_delete_wrapped(
        &mut self,
        doc: &Doc,
        bounds: &LineBounds,
        start_len: i64,
        end_len: i64,
    ) {
        if bounds.index == self.start_line {
            if self.start > bounds.end - end_len {
                self.start = bounds.end - start_len - end_len;
            } else if self.start > bounds.indent + start_len {
                self.start -= start_len;
            } else if self.start > bounds.indent {
                self.start = bounds.indent;
            }
        }
        if bounds.index == self.end_line {
            if self.end > bounds.end {
                self.end -= start_len + end_len;
            } else if self.end > bounds.end - end_len {
                self.end = bounds.end - start_len - end_len;
            } else if self.end > bounds.indent + start_len {
                self.end -= start_len;
            } else if self.end > bounds.indent {
                self.end = bounds.indent;
                if bounds.indent == bounds.start && bounds.index != self.start_line {
                    self.end = doc.snap_utf8_forward(self.end + 1);
                }
            }
        } else {
            self.end -= start_len + end_len;
        }
    }

    fn adjust_insert_prefix(&mut self, line_idx: usize, line_indent: i64, len: i64) {
        if line_idx == self.start_line && self.start >= line_indent {
            self.start += len;
        }
        if line_idx == self.end_line {
            if self.end >= line_indent {
                self.end += len;
            }
        } else {
            self.end += len;
        }
    }

    fn adjust_insert_wrapped(
        &mut self,
        line_idx: usize,
        line_indent: i64,
        line_end: i64,
        start_len: i64,
        end_len: i64,
    ) {
        if line_idx == self.start_line && self.start >= line_indent {
            self.start += start_len;
        }
        if line_idx == self.end_line {
            if self.end > line_end {
                self.end += start_len + end_len;
            } else if self.end >= line_indent {
                self.end += start_len;
            }
        } else {
            self.end += start_len + end_len;
        }
    }
}

/// `extractSymbol(first, second, list)` (`Notepad_plus.cpp:5497-5527`): the word after the first
/// `first second` pair in a UDL's encoded Comments list (`SCE_USER_KWLIST_COMMENTS`), up to a
/// space, at most 127 bytes. `00` is the line symbol, `03` and `04` the stream symbols
/// (`:5560-5566`).
pub fn extract_symbol(first: u8, second: u8, list: &str) -> String {
    let bytes = list.as_bytes();
    let mut extracted = Vec::new();
    let mut found = false;
    let mut i = 0;
    while i < bytes.len() && extracted.len() < 127 {
        if found {
            if bytes[i] == b' ' {
                break;
            }
            extracted.push(bytes[i]);
        } else if bytes[i] == first && bytes.get(i + 1) == Some(&second) {
            found = true;
            i += 1;
        }
        i += 1;
    }
    String::from_utf8_lossy(&extracted).into_owned()
}

/// `edits`, each at offsets of the text the previous ones left (as [`Outcome::edits`]), as
/// ranges of `text` before any of them, ascending and disjoint. Notepad++'s edits run forwards
/// (each after the previous one's new text) or backwards (each before the previous one's
/// range); any other order becomes the one edit between the first and last changed bytes.
pub fn disjoint(text: &str, edits: &[Edit]) -> Vec<(Range<usize>, String)> {
    let forwards = edits
        .windows(2)
        .all(|pair| pair[1].range.start >= pair[0].range.start + pair[0].text.len());
    if forwards {
        let mut delta = 0isize;
        return edits
            .iter()
            .map(|edit| {
                let start = (edit.range.start as isize - delta) as usize;
                let range = start..start + edit.range.len();
                delta += edit.text.len() as isize - edit.range.len() as isize;
                (range, edit.text.clone())
            })
            .collect();
    }
    let backwards = edits
        .windows(2)
        .all(|pair| pair[1].range.end <= pair[0].range.start);
    if backwards {
        return edits
            .iter()
            .rev()
            .map(|edit| (edit.range.clone(), edit.text.clone()))
            .collect();
    }
    let after = apply(text, edits);
    let (old, new) = (text.as_bytes(), after.as_bytes());
    let mut prefix = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    while !text.is_char_boundary(prefix) || !after.is_char_boundary(prefix) {
        prefix -= 1;
    }
    let mut suffix = old[prefix..]
        .iter()
        .rev()
        .zip(new[prefix..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    while !text.is_char_boundary(old.len() - suffix) || !after.is_char_boundary(new.len() - suffix)
    {
        suffix -= 1;
    }
    if prefix == old.len() && prefix == new.len() {
        return Vec::new();
    }
    vec![(
        prefix..old.len() - suffix,
        after[prefix..new.len() - suffix].to_string(),
    )]
}

/// `_strnicmp(a, b, n) == 0` on C strings.
fn strnicmp(a: &[u8], b: &[u8], n: i64) -> bool {
    for i in 0..n.max(0) as usize {
        let (x, y) = (
            a.get(i).copied().unwrap_or(0),
            b.get(i).copied().unwrap_or(0),
        );
        if !x.eq_ignore_ascii_case(&y) {
            return false;
        }
        if x == 0 {
            return true;
        }
    }
    true
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod regression_tests {
    use super::*;

    const HTML: Symbols<'static> = Symbols {
        line: "",
        start: "<!--",
        end: "-->",
        quirk: Quirk::None,
    };

    const CSS: Symbols<'static> = Symbols {
        line: "",
        start: "/*",
        end: "*/",
        quirk: Quirk::None,
    };

    const C_LINE: Symbols<'static> = Symbols {
        line: "//",
        start: "/*",
        end: "*/",
        quirk: Quirk::None,
    };

    #[test]
    fn overlapping_stream_delimiters_do_not_panic_or_corrupt_previous_line() {
        // "é\n<!-->" (HTML): line 2 is 5 bytes, shorter than "<!--" (4) + "-->" (3) = 7.
        let text = "é\n<!-->";
        let caret = text.len();
        for mode in [BlockMode::Toggle, BlockMode::Uncomment] {
            let outcome = block_comment(
                text,
                HTML,
                Selection {
                    anchor: caret,
                    caret,
                },
                mode,
            );
            let after = apply(text, &outcome.edits);
            assert!(
                after.starts_with("é\n"),
                "{mode:?}: corrupted line 1: {after:?}"
            );
            if mode == BlockMode::Toggle {
                assert_eq!(after, "é\n<!-- <!--> -->");
            } else {
                assert_eq!(after, text);
            }
        }

        // CSS "a\n/*/" (3 bytes < 2 + 2 = 4).
        let css = "a\n/*/";
        let out = block_comment(
            css,
            CSS,
            Selection {
                anchor: css.len(),
                caret: css.len(),
            },
            BlockMode::Toggle,
        );
        assert_eq!(apply(css, &out.edits), "a\n/* /*/ */");

        // Shared single space: "é\n<!-- -->" (8 bytes, start_len + end_len must cap at 8).
        let shared = "é\n<!-- -->";
        let out = block_comment(
            shared,
            HTML,
            Selection {
                anchor: shared.len(),
                caret: shared.len(),
            },
            BlockMode::Toggle,
        );
        assert_eq!(apply(shared, &out.edits), "é\n");
    }

    #[test]
    fn uncomment_selection_nudge_keeps_utf8_char_boundaries() {
        // Selection ends inside "//" at the start of line 2 ("//é").
        let text = "a\n//é";
        let out = block_comment(
            text,
            C_LINE,
            Selection {
                anchor: 0,
                caret: 3,
            },
            BlockMode::Uncomment,
        );
        let after = apply(text, &out.edits);
        assert_eq!(after, "a\né");
        let sel = out.selection.expect("selection set");
        assert!(
            after.is_char_boundary(sel.anchor) && after.is_char_boundary(sel.caret),
            "selection {sel:?} not on UTF-8 boundaries of {after:?}"
        );
        assert_eq!(sel.caret, after.len());
    }
}
