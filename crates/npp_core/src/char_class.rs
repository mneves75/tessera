//! Scintilla's character classes for word edges in a UTF-8 document: `Document::WordCharacterClass`
//! (scintilla/src/Document.cxx:2049), the default `CharClassify` table for ASCII
//! (CharClassify.cxx:22; Notepad++'s default word characters are Scintilla's,
//! ScintillaEditView.cpp:517) and the Unicode general category for the rest, from
//! `CharacterCategoryMap`'s generated `catRanges` (scintilla/src/CharacterCategoryMap.cxx at
//! Notepad++ v8.9.9), copied mechanically, and `CategoriseCharacter` (:4194).

use crate::char_category_table::CAT_RANGES;
/// Scintilla's `CharacterClass`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Class {
    Space,
    NewLine,
    Word,
    Punctuation,
}

/// `CategoriseCharacter`: the `CharacterCategory` index of `c` (0 `ccLu` … 29 `ccCn`).
fn category(c: char) -> u32 {
    let base = (c as u32) * 32 + 31;
    let after = CAT_RANGES.partition_point(|&start| start < base);
    CAT_RANGES[after - 1] & 31
}

/// The ASCII characters a view adds to Scintilla's word characters, one bit each: Notepad++'s
/// `wordCharList` (`ScintillaEditView::setWordChars`, `ScintillaEditView.cpp:1610-1654`). Only
/// ASCII counts: in a UTF-8 document Scintilla classes the rest by Unicode category whatever
/// `SCI_SETWORDCHARS` says (`Document::WordCharacterClass`, `Document.cxx:2049-2062`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WordChars(u128);

impl WordChars {
    /// `setWordChars`: the default list with `useDefault`, else the default list and each
    /// character of `charsAdded` (`addCustomWordChars`); any ASCII character may be added, a
    /// space too (the page warns about it, `preferenceDlg.cpp:6585-6625`).
    pub fn from_config(use_default: bool, added: &str) -> WordChars {
        if use_default {
            return WordChars::default();
        }
        WordChars(
            added
                .chars()
                .filter(char::is_ascii)
                .fold(0, |bits, c| bits | 1 << (c as u32)),
        )
    }

    fn has(self, c: char) -> bool {
        c.is_ascii() && self.0 & (1 << (c as u32)) != 0
    }
}

/// `Document::WordCharacterClass` for `c` with the default word characters.
pub fn class(c: char) -> Class {
    class_in(c, WordChars::default())
}

/// `Document::WordCharacterClass` for `c` with `words` added to the word characters.
pub fn class_in(c: char, words: WordChars) -> Class {
    if words.has(c) {
        return Class::Word;
    }
    if c.is_ascii() {
        return match c {
            '\r' | '\n' => Class::NewLine,
            ' ' => Class::Space,
            c if c.is_ascii_control() => Class::Space,
            c if c.is_ascii_alphanumeric() || c == '_' => Class::Word,
            _ => Class::Punctuation,
        };
    }
    match category(c) {
        // Letters, numbers and marks.
        0..=10 => Class::Word,
        // Punctuation and symbols.
        11..=21 => Class::Punctuation,
        // Line and paragraph separators.
        23 | 24 => Class::NewLine,
        // Space separators and "other".
        _ => Class::Space,
    }
}

/// The character before and after the byte offset `pos` of `text`, Scintilla's
/// `CharacterBefore` and `CharacterAfter` (Document.cxx), as code points.
fn before(text: &str, pos: usize) -> Option<char> {
    text[..pos].chars().next_back()
}

fn after(text: &str, pos: usize) -> Option<char> {
    text[pos..].chars().next()
}

/// `Document::NextWordStart` (scintilla/src/Document.cxx:2150-2185) at the byte offset `pos`:
/// backwards over spaces, then over one class; forwards over one class, then over spaces. A line
/// end is a class of its own (`CharClassify.cxx:25-26`), not a space.
pub fn next_word_start(text: &str, mut pos: usize, forwards: bool, words: WordChars) -> usize {
    let class = |c| class_in(c, words);
    if forwards {
        if let Some(first) = after(text, pos).map(&class) {
            while let Some(c) = after(text, pos).filter(|&c| class(c) == first) {
                pos += c.len_utf8();
            }
        }
        while let Some(c) = after(text, pos).filter(|&c| class(c) == Class::Space) {
            pos += c.len_utf8();
        }
    } else {
        while let Some(c) = before(text, pos).filter(|&c| class(c) == Class::Space) {
            pos -= c.len_utf8();
        }
        if let Some(first) = before(text, pos).map(&class) {
            while let Some(c) = before(text, pos).filter(|&c| class(c) == first) {
                pos -= c.len_utf8();
            }
        }
    }
    pos
}

/// `Document::NextWordEnd` (scintilla/src/Document.cxx:2194-2233): forwards over spaces, then
/// over one class; backwards over one class unless it is space, then over spaces.
pub fn next_word_end(text: &str, mut pos: usize, forwards: bool, words: WordChars) -> usize {
    let class = |c| class_in(c, words);
    if forwards {
        while let Some(c) = after(text, pos).filter(|&c| class(c) == Class::Space) {
            pos += c.len_utf8();
        }
        if let Some(first) = after(text, pos).map(&class) {
            while let Some(c) = after(text, pos).filter(|&c| class(c) == first) {
                pos += c.len_utf8();
            }
        }
    } else if let Some(first) = before(text, pos).map(&class) {
        if first != Class::Space {
            while let Some(c) = before(text, pos).filter(|&c| class(c) == first) {
                pos -= c.len_utf8();
            }
        }
        while let Some(c) = before(text, pos).filter(|&c| class(c) == Class::Space) {
            pos -= c.len_utf8();
        }
    }
    pos
}

/// What a double-click selects with the character after the byte offset `pos` under the mouse
/// (`Editor::ButtonDownWithModifiers`, `Editor.cxx:4877-4903`): the run of that character's
/// class on both sides (`Document::ExtendWordSelect`, `Document.cxx:2115-2141`); at a line's end,
/// the run of the class before it; at an empty line's start, nothing.
pub fn word_around(text: &str, pos: usize, words: WordChars) -> std::ops::Range<usize> {
    let class = |c| class_in(c, words);
    let line_end = after(text, pos).is_none_or(|c| c == '\n' || c == '\r');
    let Some(kind) = (if line_end {
        before(text, pos)
    } else {
        after(text, pos)
    })
    .filter(|&c| !(line_end && (c == '\n' || c == '\r')))
    .map(&class) else {
        return pos..pos;
    };
    let mut start = pos;
    while let Some(c) = before(text, start).filter(|&c| class(c) == kind) {
        start -= c.len_utf8();
    }
    let mut end = pos;
    while let Some(c) = after(text, end).filter(|&c| class(c) == kind) {
        end += c.len_utf8();
    }
    start..end
}

/// Notepad++'s delimiter selection, Ctrl+double-click (`NppNotification.cpp:230-375`): in `text`
/// (the clicked line, or the whole document with "Allow on several lines"), what lies between
/// the delimiters around the byte offset `click`, delimiters left out. With one character for
/// both, the nearest one at or before the click and at or after it, a `"` after a backslash not
/// counting (`:274-323`); with two, the innermost matched pair holding the click (`:325-358`).
/// Bytes are compared, as Notepad++ compares `char`s. The result is the anchor and the caret
/// (`SCI_SETANCHOR` after the left one, `SCI_SETCURRENTPOS` on the right one, `:360-372`): a
/// click on a lone `"` gets the anchor past the caret, the quote selected backwards.
pub fn delimited(text: &str, click: usize, open: u8, close: u8) -> Option<(usize, usize)> {
    let bytes = text.as_bytes();
    let escaped = |i: usize, d: u8| d == b'"' && i > 0 && bytes[i - 1] == b'\\';
    if open == close {
        // `:279-281`: a click at or past the end finds nothing.
        if click >= bytes.len() {
            return None;
        }
        let left = (0..=click)
            .rev()
            .find(|&i| bytes[i] == open && !escaped(i, open))?;
        let right = (click..bytes.len()).find(|&i| bytes[i] == close && !escaped(i, close))?;
        return Some((left + 1, right));
    }
    let mut opens = Vec::new();
    let mut found: Option<(usize, usize)> = None;
    for (i, &b) in bytes.iter().enumerate() {
        if b == open {
            opens.push(i);
        } else if b == close
            && let Some(left) = opens.pop()
            && left <= click
            && i >= click
            && found.is_none_or(|(l, _)| left > l)
        {
            found = Some((left, i));
        }
    }
    found.map(|(left, right)| (left + 1, right))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Positions derived by hand from Document.cxx:2150-2233 on "foo bar.baz  q" (word, space,
    /// punctuation and a run of two spaces), across a line end, and over non-ASCII classes.
    #[test]
    fn word_edges_as_scintilla_finds_them() {
        const WORDS: &str = "foo bar.baz  q";
        for (text, pos, forwards, start, end) in [
            (WORDS, 14, false, 13, 11),
            (WORDS, 13, false, 8, 11),
            (WORDS, 8, false, 7, 7),
            (WORDS, 7, false, 4, 3),
            (WORDS, 4, false, 0, 3),
            (WORDS, 2, false, 0, 0),
            (WORDS, 0, true, 4, 3),
            (WORDS, 3, true, 4, 7),
            (WORDS, 7, true, 8, 8),
            (WORDS, 8, true, 13, 11),
            (WORDS, 11, true, 13, 14),
            (WORDS, 14, true, 14, 14),
            ("ab\ncd", 3, false, 2, 2),
            ("ab\ncd", 2, true, 3, 3),
            ("ab\n\ncd", 4, false, 2, 2),
            ("é—x", 0, true, 2, 2),
            ("é—x", 6, false, 5, 5),
        ] {
            assert_eq!(
                super::next_word_start(text, pos, forwards, WordChars::default()),
                start,
                "start {text:?} {pos} {forwards}"
            );
            assert_eq!(
                super::next_word_end(text, pos, forwards, WordChars::default()),
                end,
                "end {text:?} {pos} {forwards}"
            );
        }
    }

    /// One character of each class, ASCII and not: letters, digits and marks are word
    /// characters, dashes and symbols punctuation, no-break space and format characters space.
    #[test]
    fn classes_as_scintilla_does() {
        for (c, class) in [
            ('a', Class::Word),
            ('_', Class::Word),
            ('-', Class::Punctuation),
            ('\t', Class::Space),
            ('\n', Class::NewLine),
            ('é', Class::Word),
            ('\u{301}', Class::Word),
            ('٣', Class::Word),
            ('\u{2014}', Class::Punctuation),
            ('€', Class::Punctuation),
            ('\u{a0}', Class::Space),
            ('\u{200b}', Class::Space),
            ('\u{2028}', Class::NewLine),
            ('\u{10428}', Class::Word),
        ] {
            assert_eq!(super::class(c), class, "{c:?}");
        }
    }

    /// `wordCharList`: with `useDefault` the added characters do nothing; without it each ASCII
    /// one is a word character for word moves and double-click selection.
    #[test]
    fn added_word_characters() {
        let custom = WordChars::from_config(false, "-é");
        let text = "foo-bar baz";
        assert_eq!(word_around(text, 1, WordChars::default()), 0..3);
        assert_eq!(word_around(text, 1, custom), 0..7);
        assert_eq!(
            word_around(text, 1, WordChars::from_config(true, "-")),
            0..3
        );
        assert_eq!(next_word_start(text, 0, true, WordChars::default()), 3);
        assert_eq!(next_word_start(text, 0, true, custom), 8);
        assert_eq!(next_word_end(text, 11, false, custom), 7);
        assert_eq!(
            class_in('é', custom),
            Class::Word,
            "by its category, as before"
        );
        assert_eq!(
            class_in(' ', WordChars::from_config(false, " ")),
            Class::Word
        );
        // A double-click on punctuation or space selects that run; at a line's end, the run
        // before it; on an empty line, nothing.
        assert_eq!(word_around("a  ++b", 3, WordChars::default()), 3..5);
        assert_eq!(word_around("a  ++b", 2, WordChars::default()), 1..3);
        assert_eq!(word_around("ab\ncd", 2, WordChars::default()), 0..2);
        assert_eq!(word_around("ab\n\ncd", 3, WordChars::default()), 3..3);
    }

    /// Ctrl+double-click: the innermost pair around the click, or the nearest same delimiters,
    /// an escaped `"` skipped; nothing without both.
    #[test]
    fn delimiter_selection() {
        let text = "(size_t i = function(); i < n)";
        assert_eq!(delimited(text, 5, b'(', b')'), Some((1, 29)));
        assert_eq!(delimited(text, 21, b'(', b')'), Some((21, 21)));
        assert_eq!(delimited("say \"a\\\"b\" now", 7, b'"', b'"'), Some((5, 9)));
        assert_eq!(delimited("no quotes", 3, b'"', b'"'), None);
        assert_eq!(delimited("(open", 2, b'(', b')'), None);
        assert_eq!(delimited("x", 1, b'"', b'"'), None);
    }
}
