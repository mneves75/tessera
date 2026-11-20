//! Scintilla's non-regex `Document::FindText` in a UTF-8 document
//! (`scintilla/src/Document.cxx:2352-2490`), its word test (`IsWordAt`, `:2229-2290`) and the
//! position helpers they call, over the bytes of the Notepad++ view.
//!
//! Positions are signed, as Scintilla's are: Notepad++ starts an upward search at −1. A byte
//! read outside the text is 0 (`SplitView::CharAt`, `CellBuffer.h:63-71`), and a match may end
//! there: `a` followed by NUL matches at the last `a` of a document, one byte past its end,
//! because the forward scan tests its candidate against the search end only before `memchr`
//! (`:2394-2404`).

use npp_regex::Parts;

use super::tables::{CATEGORY_RANGES, FOLD};

/// One search's bytes and how to compare them.
pub(super) struct Find<'a> {
    pub text: Parts<'a>,
    pub search: &'a [u8],
    pub match_case: bool,
    pub whole_word: bool,
}

impl Find<'_> {
    /// `Document::FindText` without `SCFIND_REGEXP`: the start of the match and its length, or
    /// `None` (−1). An empty search returns `min_pos` with length 0 (`:2354-2355`).
    pub fn run(&self, min_pos: isize, max_pos: isize) -> Option<(isize, isize)> {
        let length_find = self.search.len() as isize;
        if length_find == 0 {
            return (min_pos >= 0).then_some((min_pos, 0));
        }
        let forward = min_pos <= max_pos;
        let increment = if forward { 1 } else { -1 };
        let start_pos = self.move_outside_char(min_pos, increment, false);
        let end_pos = self.move_outside_char(max_pos, increment, false);
        let limit_pos = start_pos.max(end_pos);
        let mut pos = start_pos;
        if !forward {
            pos = self.next_position(pos, increment);
        }
        if self.match_case {
            let end_search = if start_pos <= end_pos {
                end_pos - length_find + 1
            } else {
                end_pos
            };
            let first = self.search[0];
            if forward && !is_trail(first) {
                // memchr + compare (:2393-2406): the candidate is not checked against end_search.
                while pos < end_search {
                    let Some(found) = (pos..limit_pos).find(|&at| self.at(at) == first) else {
                        break;
                    };
                    pos = found;
                    let rest =
                        (1..length_find).all(|i| self.at(pos + i) == self.search[i as usize]);
                    if rest && self.word_options(pos, length_find) {
                        return Some((pos, length_find));
                    }
                    pos += 1;
                }
            } else {
                while if forward {
                    pos < end_search
                } else {
                    pos >= end_search
                } {
                    let lead = self.at(pos);
                    if lead == first {
                        let found = pos + length_find <= limit_pos
                            && (1..length_find)
                                .all(|i| self.at(pos + i) == self.search[i as usize]);
                        if found && self.word_options(pos, length_find) {
                            return Some((pos, length_find));
                        }
                    }
                    if forward && lead < 0x80 {
                        pos += 1;
                    } else if !self.next_character(&mut pos, increment) {
                        break;
                    }
                }
            }
            return None;
        }
        // Case-insensitive UTF-8 (:2436-2490). Fold leaves room past lenSearch; the memcmp then
        // compares against zero bytes there, which a folded character never is.
        let search = fold_search(self.search);
        while if forward {
            pos < end_pos
        } else {
            pos >= end_pos
        } {
            let mut width_first = 1;
            let mut index_document = pos;
            let mut index_search = 0;
            let mut matches = true;
            while index_search < search.len() {
                let lead = self.at(index_document);
                let mut width = 1;
                let mut flat = 1;
                if lead < 0x80 {
                    if index_document + 1 > limit_pos {
                        break;
                    }
                    matches = search[index_search] == lead.to_ascii_lowercase();
                } else {
                    let bytes = self.char_bytes(index_document);
                    width = classify(&bytes).1 as isize;
                    if index_search == 0 {
                        width_first = width;
                    }
                    if index_document + width > limit_pos {
                        break;
                    }
                    let folded = fold_bytes(&bytes[..width as usize]);
                    flat = folded.len();
                    matches = search.get(index_search..index_search + flat) == Some(&folded[..]);
                }
                if !matches {
                    break;
                }
                index_document += width;
                index_search += flat;
            }
            if matches
                && index_search == search.len()
                && self.word_options(pos, index_document - pos)
            {
                return Some((pos, index_document - pos));
            }
            if forward {
                pos += width_first;
            } else if !self.next_character(&mut pos, increment) {
                break;
            }
        }
        None
    }

    fn len(&self) -> isize {
        self.text.len() as isize
    }

    /// `CellBuffer::CharAt`: 0 outside the text.
    pub fn at(&self, pos: isize) -> u8 {
        usize::try_from(pos)
            .ok()
            .and_then(|at| self.text.byte(at))
            .unwrap_or(0)
    }

    /// The lead byte at `pos` and the bytes its width claims (`UTF8BytesOfLead`), 0 past the end.
    fn char_bytes(&self, pos: isize) -> Vec<u8> {
        let lead = self.at(pos);
        (0..bytes_of_lead(lead) as isize)
            .map(|b| self.at(pos + b))
            .collect()
    }

    /// `Document::MovePositionOutsideChar` (`:833-863`) in UTF-8.
    pub fn move_outside_char(&self, pos: isize, move_dir: isize, check_line_end: bool) -> isize {
        if pos <= 0 {
            return 0;
        }
        if pos >= self.len() {
            return self.len();
        }
        if check_line_end && self.is_crlf(pos - 1) {
            return if move_dir > 0 { pos + 1 } else { pos - 1 };
        }
        if is_trail(self.at(pos))
            && let Some((start, end)) = self.in_good_utf8(pos)
        {
            return if move_dir > 0 { end } else { start };
        }
        pos
    }

    /// `Document::IsCrLf` (`:761-767`).
    fn is_crlf(&self, pos: isize) -> bool {
        pos >= 0 && pos < self.len() - 1 && self.at(pos) == b'\r' && self.at(pos + 1) == b'\n'
    }

    /// `Document::InGoodUTF8` (`:802-829`): the character around the trail byte at `pos`.
    fn in_good_utf8(&self, pos: isize) -> Option<(isize, isize)> {
        let mut trail = pos;
        while trail > 0 && pos - trail < 4 && is_trail(self.at(trail - 1)) {
            trail -= 1;
        }
        let start = if trail > 0 { trail - 1 } else { trail };
        let width = bytes_of_lead(self.at(start)) as isize;
        if width == 1 || pos - start > width - 1 {
            return None;
        }
        let bytes: Vec<u8> = (0..width).map(|b| self.at(start + b)).collect();
        let (valid, _) = classify(&bytes);
        (valid && start + width > pos).then_some((start, start + width))
    }

    /// `Document::NextPosition` (`:893-933`) in UTF-8, from a character boundary.
    fn next_position(&self, pos: isize, move_dir: isize) -> isize {
        let increment = if move_dir > 0 { 1 } else { -1 };
        if pos + increment <= 0 {
            return 0;
        }
        if pos + increment >= self.len() {
            return self.len();
        }
        if increment == 1 {
            let lead = self.at(pos);
            if lead < 0x80 {
                pos + 1
            } else {
                let (valid, width) = classify(&self.char_bytes(pos));
                if valid { pos + width as isize } else { pos + 1 }
            }
        } else {
            let pos = pos - 1;
            if is_trail(self.at(pos))
                && let Some((start, _)) = self.in_good_utf8(pos)
            {
                return start;
            }
            pos
        }
    }

    /// `Document::NextCharacter` (`:975-983`).
    fn next_character(&self, pos: &mut isize, move_dir: isize) -> bool {
        let next = self.next_position(*pos, move_dir);
        if next == *pos {
            return false;
        }
        *pos = next;
        true
    }

    /// `MatchesWordOptions` (`:2286-2290`) for whole word; Notepad++ never sets word start.
    fn word_options(&self, pos: isize, length: isize) -> bool {
        !self.whole_word || self.is_word_at(pos, pos + length)
    }

    /// `Document::IsWordAt` (`:2282-2284`).
    fn is_word_at(&self, start: isize, end: isize) -> bool {
        start < end && self.is_word_start_at(start) && self.is_word_end_at(end)
    }

    /// `Document::IsWordStartAt` (`:2247-2259`): the document start counts as a space before.
    fn is_word_start_at(&self, pos: isize) -> bool {
        if pos >= self.len() {
            return false;
        }
        if pos >= 0 {
            let here = self.character_after(pos);
            let before = if pos > 0 {
                self.character_before(pos)
            } else {
                u32::from(b' ')
            };
            return is_word_edge(word_class(here), word_class(before));
        }
        true
    }

    /// `Document::IsWordEndAt` (`:2265-2276`): the document end counts as a space after.
    fn is_word_end_at(&self, pos: isize) -> bool {
        if pos <= 0 {
            return false;
        }
        if pos <= self.len() {
            let after = if pos < self.len() {
                self.character_after(pos)
            } else {
                u32::from(b' ')
            };
            let before = self.character_before(pos);
            return is_word_edge(word_class(before), word_class(after));
        }
        true
    }

    /// `Document::CharacterAfter` (`:985-1000`): U+FFFD for a byte that does not start a valid
    /// character (`CharacterExtracted`, `:155-165`).
    fn character_after(&self, pos: isize) -> u32 {
        let lead = self.at(pos);
        if lead < 0x80 {
            return u32::from(lead);
        }
        decode(&self.char_bytes(pos)).unwrap_or(REPLACEMENT)
    }

    /// `Document::CharacterBefore` (`:1010-1035`).
    fn character_before(&self, pos: isize) -> u32 {
        let previous = self.at(pos - 1);
        if previous < 0x80 {
            return u32::from(previous);
        }
        if is_trail(previous)
            && let Some((start, end)) = self.in_good_utf8(pos - 1)
        {
            let bytes: Vec<u8> = (start..end).map(|at| self.at(at)).collect();
            return decode(&bytes).unwrap_or(REPLACEMENT);
        }
        REPLACEMENT
    }
}

const REPLACEMENT: u32 = 0xFFFD;

fn is_trail(byte: u8) -> bool {
    (0x80..=0xBF).contains(&byte)
}

/// `UTF8BytesOfLead` (`UniConversion.cxx`): 1 below C2 and above F4.
fn bytes_of_lead(lead: u8) -> usize {
    match lead {
        0xC2..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF4 => 4,
        _ => 1,
    }
}

/// `UTF8Classify` (`UniConversion.cxx:339-405`): whether `bytes` (as many as the lead claims)
/// are one valid character, and the width it reports. The noncharacters U+FFFE, U+FFFF, U+FDD0
/// to U+FDEF and each plane's FFFE and FFFF are invalid with their full width.
fn classify(bytes: &[u8]) -> (bool, usize) {
    let lead = bytes[0];
    if lead < 0x80 {
        return (true, 1);
    }
    let width = bytes_of_lead(lead);
    if width == 1 || width > bytes.len() || !is_trail(bytes[1]) {
        return (false, 1);
    }
    match std::str::from_utf8(&bytes[..width]) {
        Ok(text) => {
            let c = u32::from(text.chars().next().unwrap_or('\0'));
            let nonchar = (c & 0xFFFE) == 0xFFFE || (0xFDD0..=0xFDEF).contains(&c);
            (!nonchar, width)
        }
        // A bad third or fourth byte falls through the C switch to an invalid width of 1.
        Err(_) => (false, 1),
    }
}

/// The character `bytes` encode, when `CharacterExtracted` would accept it.
fn decode(bytes: &[u8]) -> Option<u32> {
    let (valid, width) = classify(bytes);
    if !valid {
        return None;
    }
    std::str::from_utf8(&bytes[..width])
        .ok()
        .and_then(|text| text.chars().next())
        .map(u32::from)
}

/// `CaseFolderUnicode::Fold` of the search string (`CaseFolder.cxx:54-60`): one byte goes
/// through the ASCII table (`MakeLowerCase`, which leaves bytes above 7F alone), more through
/// the converter.
fn fold_search(search: &[u8]) -> Vec<u8> {
    if let [byte] = search {
        return vec![byte.to_ascii_lowercase()];
    }
    fold_bytes(search)
}

/// `CaseConverter::CaseConvertString` with the fold table (`CaseConvert.cxx:633-676`): each valid
/// character is replaced by its folded form when it has one; an invalid byte is copied alone.
fn fold_bytes(mixed: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(mixed.len());
    let mut at = 0;
    while at < mixed.len() {
        let lead = mixed[at];
        let mut width = 1;
        let mut converted = None;
        if lead < 0x80 {
            converted = folded(u32::from(lead));
        } else {
            let bytes: Vec<u8> = (0..bytes_of_lead(lead))
                .map(|b| mixed.get(at + b).copied().unwrap_or(0))
                .collect();
            // An invalid character (a noncharacter too) is copied one byte at a time, so its
            // bytes come out unchanged.
            if let (true, w) = classify(&bytes) {
                width = w;
                converted = decode(&bytes).and_then(folded);
            }
        }
        match converted {
            Some(text) => out.extend_from_slice(text.as_bytes()),
            None => out.extend_from_slice(&mixed[at..at + width]),
        }
        at += width;
    }
    out
}

/// The fold table's entry for `character` (`CaseConverter::Find`, `:625-632`).
pub(super) fn folded(character: u32) -> Option<&'static str> {
    FOLD.binary_search_by_key(&character, |&(c, _)| c)
        .ok()
        .map(|index| FOLD[index].1)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CharacterClass {
    Space,
    NewLine,
    Word,
    Punctuation,
}

/// The word around `caret` (`ScintillaEditView::getWordRange`, `ScintillaEditView.cpp:3891-3897`):
/// `SCI_WORDSTARTPOSITION` and `SCI_WORDENDPOSITION` with word characters only, which extend
/// over word characters each way (`Document::ExtendWordSelect`, `Document.cxx:2115-2141`). Empty
/// when neither side of the caret is a word character.
pub fn word_at(view: &str, caret: usize) -> std::ops::Range<usize> {
    let is_word = |character: char| word_class(u32::from(character)) == CharacterClass::Word;
    let start = view[..caret]
        .char_indices()
        .rev()
        .take_while(|&(_, character)| is_word(character))
        .last()
        .map_or(caret, |(at, _)| at);
    let end = view[caret..]
        .char_indices()
        .find(|&(_, character)| !is_word(character))
        .map_or(view.len(), |(at, _)| caret + at);
    start..end
}

/// `IsWordEdge` (`Document.cxx:2237-2240`).
fn is_word_edge(class: CharacterClass, next: CharacterClass) -> bool {
    class != next && matches!(class, CharacterClass::Word | CharacterClass::Punctuation)
}

/// `Document::WordCharacterClass` (`:2049-2110`) with Notepad++'s default word characters, which
/// are Scintilla's (`CharClassify::SetDefaultCharClasses`, `CharClassify.cxx:22-34`).
fn word_class(character: u32) -> CharacterClass {
    if character < 0x80 {
        return match character as u8 {
            b'\r' | b'\n' => CharacterClass::NewLine,
            0x00..=0x1F | 0x7F | b' ' => CharacterClass::Space,
            byte if byte.is_ascii_alphanumeric() || byte == b'_' => CharacterClass::Word,
            _ => CharacterClass::Punctuation,
        };
    }
    // CharacterCategory order (CharacterCategoryMap.h): Lu Ll Lt Lm Lo Mn Mc Me Nd Nl No are
    // words, Pc..So punctuation, Zs a space, Zl Zp line ends, Cc Cf Cs Co Cn spaces.
    match category(character) {
        0..=10 => CharacterClass::Word,
        11..=21 => CharacterClass::Punctuation,
        23 | 24 => CharacterClass::NewLine,
        _ => CharacterClass::Space,
    }
}

/// `CategoriseCharacter` (`CharacterCategoryMap.cxx:4193-4204`).
fn category(character: u32) -> u32 {
    if character > 0x10FFFF {
        return 29; // ccCn
    }
    let base = character * 32 + 31;
    let after = CATEGORY_RANGES.partition_point(|&value| value < base);
    CATEGORY_RANGES[after - 1] & 0x1F
}

#[cfg(test)]
mod tests {
    use super::word_at;

    #[test]
    fn word_at_extends_over_word_characters_only() {
        let view = "foo_bar, ça.x\r\n";
        assert_eq!(word_at(view, 0), 0..7, "start of a word");
        assert_eq!(word_at(view, 3), 0..7, "inside, '_' is a word character");
        assert_eq!(word_at(view, 7), 0..7, "just after it");
        assert_eq!(word_at(view, 8), 8..8, "between ',' and ' '");
        assert_eq!(word_at(view, 9), 9..12, "a two-byte letter");
        assert_eq!(word_at(view, 13), 13..14, "'.' ends the word before");
        assert_eq!(word_at(view, 15), 15..15, "inside CR LF");
        assert_eq!(word_at(view, view.len()), view.len()..view.len());
    }
}
