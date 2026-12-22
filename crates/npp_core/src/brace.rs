//! Brace matching (03-editing, EDIT-BRACE-1): `Notepad_plus::findMatchingBracePos`
//! (`Notepad_plus.cpp:3186-3215`) over Scintilla's `Document::BraceMatch`
//! (`scintilla/src/Document.cxx:3059-3089`), on a document's bytes and the Lexilla style of each.

use std::ops::Range;

/// `findMatchingBracePos`'s braces (`Notepad_plus.cpp:3200`, `:3209`).
const BRACES: &[u8] = b"[](){}";

/// A document as brace matching reads it: its bytes, each byte's style, and how far the styles
/// are current (Scintilla's end-styled mark).
pub trait Styled {
    fn len(&self) -> usize;
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
    fn byte(&self, at: usize) -> u8;
    fn style(&self, at: usize) -> u8;
    fn end_styled(&self) -> usize;
    /// The bytes in `range`, which lies in the document, in one read.
    fn bytes(&self, range: Range<usize>) -> Vec<u8> {
        range.map(|at| self.byte(at)).collect()
    }
}

/// The first and the longest block [`scan`] reads.
const BLOCK: Range<usize> = 16..64 * 1024;

/// The first byte in `range`, or the last when `backward`, that is `a` or `b` and that `stop`
/// takes. The document is read in blocks that double, so a near byte costs a short read and a
/// far one few of them.
pub(crate) fn scan(
    doc: &impl Styled,
    range: Range<usize>,
    backward: bool,
    [a, b]: [u8; 2],
    mut stop: impl FnMut(usize, u8) -> bool,
) -> Option<usize> {
    let mut left = range;
    let mut size = BLOCK.start;
    while !left.is_empty() {
        let block = if backward {
            left.end.saturating_sub(size).max(left.start)..left.end
        } else {
            left.start..left.end.min(left.start + size)
        };
        let bytes = doc.bytes(block.clone());
        let mut stop = |&at: &usize| stop(block.start + at, bytes[at]);
        let mut hits = memchr::memchr2_iter(a, b, &bytes);
        let found = if backward {
            hits.rfind(|at| stop(at))
        } else {
            hits.find(|at| stop(at))
        };
        if let Some(at) = found {
            return Some(block.start + at);
        }
        if backward {
            left.end = block.start;
        } else {
            left.start = block.end;
        }
        size = (size * 2).min(BLOCK.end);
    }
    None
}

/// The brace at the caret and its match (`findMatchingBracePos`): the character before the caret
/// first, else the one after it; then `SCI_BRACEMATCH` from it. `(None, None)` with no brace at
/// the caret, `(Some(brace), None)` with an unmatched one (`braceMatch` paints it bad,
/// `:3228-3232`).
pub fn find(doc: &impl Styled, caret: usize) -> (Option<usize>, Option<usize>) {
    let len = doc.len();
    let is_brace = |at: usize| at < len && BRACES.contains(&doc.byte(at));
    let at = if caret > 0 && is_brace(caret - 1) {
        Some(caret - 1)
    } else if is_brace(caret) {
        Some(caret)
    } else {
        None
    };
    (at, at.and_then(|at| brace_match(doc, at)))
}

/// `Document::BraceMatch(position, 0, 0, false)`: the brace that closes or opens the one at `at`,
/// counting nesting, among the bytes of its own style; a byte past the end-styled mark counts
/// whatever its style. Also `<` and `>`, which Scintilla matches though Notepad++ never asks.
pub fn brace_match(doc: &impl Styled, at: usize) -> Option<usize> {
    let brace = doc.byte(at);
    let (seek, forward) = match brace {
        b'(' => (b')', true),
        b')' => (b'(', false),
        b'[' => (b']', true),
        b']' => (b'[', false),
        b'{' => (b'}', true),
        b'}' => (b'{', false),
        b'<' => (b'>', true),
        b'>' => (b'<', false),
        _ => return None,
    };
    let style = doc.style(at);
    let end_styled = doc.end_styled();
    let range = if forward { at + 1..doc.len() } else { 0..at };
    let mut depth = 1usize;
    scan(doc, range, !forward, [brace, seek], |position, byte| {
        if position > end_styled || doc.style(position) == style {
            if byte == brace {
                depth += 1;
            } else {
                depth -= 1;
            }
        }
        depth == 0
    })
}

#[cfg(test)]
mod tests;
