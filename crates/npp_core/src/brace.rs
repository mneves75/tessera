//! Brace matching (03-editing, EDIT-BRACE-1): `Notepad_plus::findMatchingBracePos`
//! (`Notepad_plus.cpp:3186-3215`) over Scintilla's `Document::BraceMatch`
//! (`scintilla/src/Document.cxx:3059-3089`), on a document's bytes and the Lexilla style of each.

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
    let mut depth = 1usize;
    let mut position = at;
    loop {
        position = if forward {
            position + 1
        } else {
            position.checked_sub(1)?
        };
        if position >= doc.len() {
            return None;
        }
        if position > end_styled || doc.style(position) == style {
            let byte = doc.byte(position);
            if byte == brace {
                depth += 1;
            } else if byte == seek {
                depth -= 1;
                if depth == 0 {
                    return Some(position);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
