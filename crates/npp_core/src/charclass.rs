//! Scintilla's word character classes for a UTF-8 document: `Document::WordCharacterClass`
//! (`scintilla/src/Document.cxx:2049-2100`) over `CharClassify::SetDefaultCharClasses`
//! (`CharClassify.cxx:22-34`) and the Unicode categories of `CharacterCategoryMap.cxx`.
//! Notepad++'s user word-character setting is not applied.

use crate::char_category_table::CAT_RANGES;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CharClass {
    Space,
    NewLine,
    Word,
    Punctuation,
}

/// `CharacterCategory` (`CharacterCategoryMap.h:15-23`), in order.
const LU: u32 = 0;
const NO: u32 = 10;
const PC: u32 = 11;
const SO: u32 = 21;
const ZL: u32 = 23;
const ZP: u32 = 24;

/// `CategoriseCharacter` (`CharacterCategoryMap.cxx:4193-4204`).
fn category(ch: u32) -> u32 {
    if ch > 0x10ffff {
        return 29; // ccCn
    }
    let base = ch * 32 + 31;
    let after = CAT_RANGES.partition_point(|&v| v < base);
    CAT_RANGES[after - 1] & 0x1f
}

pub(crate) fn class(ch: u32) -> CharClass {
    if ch < 0x80 {
        return match ch {
            0x0d | 0x0a => CharClass::NewLine,
            0..=0x1f | 0x20 | 0x7f => CharClass::Space,
            _ if (ch as u8).is_ascii_alphanumeric() || ch == u32::from(b'_') => CharClass::Word,
            _ => CharClass::Punctuation,
        };
    }
    match category(ch) {
        ZL | ZP => CharClass::NewLine,
        // Letters, marks and numbers.
        LU..=NO => CharClass::Word,
        // Punctuation and symbols.
        PC..=SO => CharClass::Punctuation,
        // Zs and the Other categories.
        _ => CharClass::Space,
    }
}

/// `Document::CharacterAfter` (`Document.cxx:984-1007`): the character at byte `pos`, or
/// U+FFFD one byte wide for an invalid sequence, with its width. `None` at the end.
pub(crate) fn char_after(bytes: &[u8], pos: usize) -> Option<(u32, usize)> {
    let rest = bytes.get(pos..).filter(|r| !r.is_empty())?;
    Some(decode(&rest[..rest.len().min(4)]).unwrap_or((0xfffd, 1)))
}

/// `Document::CharacterBefore` (`Document.cxx:1009-1039`). `None` at the start.
pub(crate) fn char_before(bytes: &[u8], pos: usize) -> Option<(u32, usize)> {
    if pos == 0 || pos > bytes.len() {
        return None;
    }
    for width in 1..=pos.min(4) {
        if let Some((c, w)) = decode(&bytes[pos - width..pos]).filter(|&(_, w)| w == width) {
            return Some((c, w));
        }
    }
    Some((0xfffd, 1))
}

/// The first character of `bytes` and its width, if it is valid UTF-8.
fn decode(bytes: &[u8]) -> Option<(u32, usize)> {
    let valid = match std::str::from_utf8(bytes) {
        Ok(s) => s,
        Err(e) => std::str::from_utf8(&bytes[..e.valid_up_to()]).ok()?,
    };
    valid.chars().next().map(|c| (u32::from(c), c.len_utf8()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classes() {
        let of = |c: char| class(u32::from(c));
        assert_eq!(of('a'), CharClass::Word);
        assert_eq!(of('_'), CharClass::Word);
        assert_eq!(of('*'), CharClass::Punctuation);
        assert_eq!(of('\u{7f}'), CharClass::Space);
        assert_eq!(of('\t'), CharClass::Space);
        assert_eq!(of('\n'), CharClass::NewLine);
        assert_eq!(of('é'), CharClass::Word);
        assert_eq!(of('\u{301}'), CharClass::Word);
        assert_eq!(of('٣'), CharClass::Word);
        assert_eq!(of('。'), CharClass::Punctuation);
        assert_eq!(of('→'), CharClass::Punctuation);
        assert_eq!(of('\u{fffd}'), CharClass::Punctuation);
        assert_eq!(of('\u{3000}'), CharClass::Space);
        assert_eq!(of('\u{200b}'), CharClass::Space);
        assert_eq!(of('\u{2028}'), CharClass::NewLine);
        assert_eq!(class(0x10ffff + 1), CharClass::Space);
    }

    #[test]
    fn characters_around_a_position() {
        let text = "a。b".as_bytes();
        assert_eq!(char_after(text, 1), Some((u32::from('。'), 3)));
        assert_eq!(char_before(text, 4), Some((u32::from('。'), 3)));
        assert_eq!(char_before(text, 0), None);
        assert_eq!(char_after(text, 5), None);
        assert_eq!(char_after(&[0xff, b'a'], 0), Some((0xfffd, 1)));
        assert_eq!(char_before(&[b'a', 0x80], 2), Some((0xfffd, 1)));
    }
}
