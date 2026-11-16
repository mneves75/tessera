//! A document's bytes on disk and its text in the editor (docs/spec/05-encodings.md).
//!
//! The UTF-8 and UTF-16 detection and conversion below are derived from Notepad++'s
//! `PowerEditor/src/Utf8_16.cpp`, which carries this notice:
//!
//! > Copyright (C) 2002 Scott Kirkwood
//! >
//! > Permission to use, copy, modify, distribute and sell this code
//! > and its documentation for any purpose is hereby granted without fee,
//! > provided that the above copyright notice appear in all copies or
//! > any derived copies.  Scott Kirkwood makes no representations
//! > about the suitability of this software for any purpose.
//! > It is provided "as is" without express or implied warranty.
//!
//! (Modified 2006 by Jens Lorenz, and since by the Notepad++ authors.)
//!
//! The editor holds UTF-8 text with LF breaks only. Notepad++'s identity of the document lives in
//! [`Format`]: its `UniMode`, its code page when it is not Unicode, its EOL mode (ENC-EOL-1) and
//! the breaks whose bytes differ from the EOL mode, so unedited text saves byte-exact.
//!
//! Load follows `FileManager::copyFileContentToScintilla` (`Buffer.cpp:2225-2360`) in the UTF-8
//! system code page mode (ENC-SYS-1); save follows `FileManager::saveBuffer`
//! (`Buffer.cpp:1572-1660`) and `Utf8_16_Write::writeFile` (`Utf8_16.cpp:340-436`). Choosing the
//! code page (uchardet, the default code page) is the caller's.

use std::fmt;

use crate::codepage::{BLOCK_SIZE, CodePage};

/// `UniMode` (`Utf8_16.h`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UniMode {
    /// "ANSI": bytes written as they are.
    Uni8Bit,
    /// Pure ASCII, resolved to `Utf8NoBom` after load (`Buffer.cpp:1159-1175`).
    Uni7Bit,
    /// UTF-8 with BOM.
    Utf8,
    Utf16Be,
    Utf16Le,
    Utf8NoBom,
    Utf16BeNoBom,
    Utf16LeNoBom,
}

/// `EolType` (`NppConstants.h:167`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Eol {
    Windows,
    Mac,
    Unix,
}

impl Eol {
    fn as_str(self) -> &'static str {
        match self {
            Eol::Windows => "\r\n",
            Eol::Mac => "\r",
            Eol::Unix => "\n",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Format {
    pub mode: UniMode,
    /// The code page the bytes are in; only with `UniMode::Utf8NoBom` (`resolveLoadedEncoding`).
    pub code_page: Option<CodePage>,
    /// ENC-EOL-1: the first break's ending, or None when the document has no break. It is the
    /// buffer's EOL mode (`Buffer.cpp:2213`, `1154-1156`; `SCI_SETEOLMODE`,
    /// `ScintillaEditView.cpp:2473`), so every `\n` without an exception, an inserted one too, is
    /// written as it; with no break, as `Eol::Unix`, the macOS New Document default.
    pub eol: Option<Eol>,
    /// `(offset of a '\n' in the text, its ending)` for every break that differs from the EOL
    /// mode, ascending by offset.
    pub exceptions: Vec<(usize, Eol)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeError {
    /// No BOM, not UTF-16 and not UTF-8 (`uni8Bit`): the caller picks the code page (ENC-SYS-1).
    NeedsCodePage,
    /// A UTF-8 document has a byte sequence that is not UTF-8 at this offset. Notepad++ judges
    /// the first block only and passes the rest through to Scintilla; Rust text cannot hold it.
    InvalidUtf8 { offset: usize },
    /// A UTF-16 document has a lone surrogate or an odd final byte at this offset, which
    /// `Utf16_Iter` drops or turns into bytes that are not UTF-8 (`Utf8_16.cpp:716-764`).
    MalformedUtf16 { offset: usize },
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DecodeError::NeedsCodePage => {
                write!(f, "the bytes are not Unicode; a code page is needed")
            }
            DecodeError::InvalidUtf8 { offset } => write!(f, "invalid UTF-8 at byte {offset}"),
            DecodeError::MalformedUtf16 { offset } => {
                write!(f, "malformed UTF-16 at byte {offset}")
            }
        }
    }
}

impl std::error::Error for DecodeError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EncodeError {
    /// The text holds a CR, which the editor's LF-only text never does; it would reload as a break.
    CarriageReturn { offset: usize },
    /// An exception's offset is not a `\n` of the text, or the exceptions are not ascending.
    ExceptionNotABreak { offset: usize },
    /// A code page with a mode other than `Utf8NoBom`, which Notepad++ never builds.
    CodePageWithUnicodeMode(UniMode),
}

impl fmt::Display for EncodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EncodeError::CarriageReturn { offset } => write!(f, "carriage return at byte {offset}"),
            EncodeError::ExceptionNotABreak { offset } => {
                write!(
                    f,
                    "line ending exception at byte {offset} is not a line break"
                )
            }
            EncodeError::CodePageWithUnicodeMode(mode) => {
                write!(f, "a code page cannot be written in {mode:?}")
            }
        }
    }
}

impl std::error::Error for EncodeError {}

/// `Utf8_16_Read::determineEncodingFromBOM` (`Utf8_16.cpp:275-297`): `Uni8Bit` when no BOM.
pub fn bom_mode(bytes: &[u8]) -> UniMode {
    match bytes {
        [0xFE, 0xFF, ..] => UniMode::Utf16Be,
        [0xFF, 0xFE, ..] => UniMode::Utf16Le,
        [0xEF, 0xBB, 0xBF, ..] => UniMode::Utf8,
        _ => UniMode::Uni8Bit,
    }
}

/// `Utf8_16_Read::determineEncoding` (`Utf8_16.cpp:222-266`) over the first block. UTF-16 BE
/// without BOM is never detected.
pub fn determine_encoding(block: &[u8]) -> UniMode {
    match bom_mode(block) {
        UniMode::Uni8Bit => {}
        mode => return mode,
    }
    if block.len() > 1
        && block.len().is_multiple_of(2)
        && block[0] != 0
        && block[1] == 0
        && is_text_unicode_statistics(block)
    {
        return UniMode::Utf16LeNoBom;
    }
    utf8_7bits_8bits(block)
}

/// `IsTextUnicode(..., IS_TEXT_UNICODE_STATISTICS)` as Wine 10.0's `RtlIsTextUnicode` computes
/// it (ENC-LOAD-2, archived `compat/IsTextUnicode.cpp`): with only the statistics test asked for,
/// the answer is whether more than half of the first 256 units are at most 0xFF.
///
/// Derived from Wine 10.0 `dlls/ntdll/rtlstr.c`, Copyright the Wine project authors, licensed
/// under the GNU Lesser General Public License 2.1 or later, which this GPL-3.0-or-later project
/// may incorporate.
fn is_text_unicode_statistics(bytes: &[u8]) -> bool {
    if bytes.len() < 2 {
        return false;
    }
    let mut size = bytes.len();
    if bytes[size - 1] == 0 {
        size -= 1;
    }
    let units = (size / 2).min(256);
    let ascii = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .take(units)
        .filter(|unit| unit[1] == 0)
        .count();
    ascii > units / 2
}

/// `Utf8_16_Read::utf8_7bits_8bits` (`Utf8_16.cpp:45-102`): a NUL or a bad sequence means 8 bits.
fn utf8_7bits_8bits(bytes: &[u8]) -> UniMode {
    let mut ascii_only = true;
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        let length = match byte {
            0 => return UniMode::Uni8Bit,
            0x01..=0x7F => 1,
            _ if byte & 0xE0 == 0xC0 => 2,
            _ if byte & 0xF0 == 0xE0 => 3,
            _ if byte & 0xF8 == 0xF0 => 4,
            _ => return UniMode::Uni8Bit,
        };
        if length > 1 {
            ascii_only = false;
            let Some(tail) = bytes.get(index + 1..index + length) else {
                return UniMode::Uni8Bit;
            };
            if tail.iter().any(|&b| b & 0xC0 != 0x80) {
                return UniMode::Uni8Bit;
            }
        }
        index += length;
    }
    if ascii_only {
        UniMode::Uni7Bit
    } else {
        UniMode::Utf8NoBom
    }
}

fn utf8(bytes: &[u8], base: usize) -> Result<String, DecodeError> {
    String::from_utf8(bytes.to_vec()).map_err(|error| DecodeError::InvalidUtf8 {
        offset: base + error.utf8_error().valid_up_to(),
    })
}

/// `Utf16_Iter` (`Utf8_16.cpp:684-764`), refusing what it would drop or make invalid.
fn utf16(bytes: &[u8], base: usize, big_endian: bool) -> Result<String, DecodeError> {
    if !bytes.len().is_multiple_of(2) {
        return Err(DecodeError::MalformedUtf16 {
            offset: base + bytes.len() - 1,
        });
    }
    let units = bytes.as_chunks::<2>().0.iter().map(|&pair| {
        if big_endian {
            u16::from_be_bytes(pair)
        } else {
            u16::from_le_bytes(pair)
        }
    });
    let mut text = String::with_capacity(bytes.len());
    let mut offset = base;
    for unit in char::decode_utf16(units) {
        let character = unit.map_err(|_| DecodeError::MalformedUtf16 { offset })?;
        offset += 2 * character.len_utf16();
        text.push(character);
    }
    Ok(text)
}

/// `getEOLFormatForm` (`Buffer.cpp:69-93`) over one block: the first CR or LF decides, and a CR
/// that ends the block is Mac.
fn eol_form(mut units: impl Iterator<Item = u16>) -> Option<Eol> {
    while let Some(unit) = units.next() {
        match unit {
            0x0D => {
                return Some(if units.next() == Some(0x0A) {
                    Eol::Windows
                } else {
                    Eol::Mac
                });
            }
            0x0A => return Some(Eol::Unix),
            _ => {}
        }
    }
    None
}

/// The EOL mode as load finds it: `getEOLFormatForm` on each block in turn until one has a break
/// (`Buffer.cpp:2300-2301`, `2312`, `2327`, `2339`), on the raw bytes of a code page file (the
/// carry included) and on the converted text of a Unicode one. A CR LF split by a block boundary
/// is therefore Mac.
fn eol_mode(bytes: &[u8], mode: UniMode, code_page: Option<CodePage>) -> Option<Eol> {
    let skip = match mode {
        UniMode::Utf8 => 3,
        UniMode::Utf16Be | UniMode::Utf16Le => 2,
        _ => 0,
    };
    let big_endian = matches!(mode, UniMode::Utf16Be | UniMode::Utf16BeNoBom);
    let wide = big_endian || matches!(mode, UniMode::Utf16Le | UniMode::Utf16LeNoBom);
    let (mut offset, mut carry) = (0, 0);
    while offset < bytes.len() {
        let start = offset - carry;
        offset = (start + BLOCK_SIZE).min(bytes.len());
        let block = &bytes[start..offset];
        let scanned = if start == 0 { &block[skip..] } else { block };
        let found = if wide {
            eol_form(scanned.as_chunks::<2>().0.iter().map(|&pair| {
                if big_endian {
                    u16::from_be_bytes(pair)
                } else {
                    u16::from_le_bytes(pair)
                }
            }))
        } else {
            eol_form(scanned.iter().map(|&byte| u16::from(byte)))
        };
        if found.is_some() {
            return found;
        }
        carry = code_page.map_or(0, |page| page.decode_chunk(block).1);
    }
    None
}

/// The file's bytes as LF-only text and the format that writes them back.
///
/// `code_page` is the one uchardet found or the user chose (`fileFormat._encoding`); a BOM
/// overrides it (`Buffer.cpp:2252-2257`). Without one, `determine_encoding` decides over the
/// first block, and bytes that are not Unicode are `DecodeError::NeedsCodePage`.
pub fn decode(bytes: &[u8], code_page: Option<CodePage>) -> Result<(String, Format), DecodeError> {
    let (converted, mode, code_page) = match bom_mode(bytes) {
        UniMode::Utf8 => (utf8(&bytes[3..], 3)?, UniMode::Utf8, None),
        UniMode::Utf16Be => (utf16(&bytes[2..], 2, true)?, UniMode::Utf16Be, None),
        UniMode::Utf16Le => (utf16(&bytes[2..], 2, false)?, UniMode::Utf16Le, None),
        _ => match code_page {
            Some(page) => (page.decode(bytes), UniMode::Utf8NoBom, Some(page)),
            None => match determine_encoding(&bytes[..bytes.len().min(BLOCK_SIZE)]) {
                UniMode::Utf16LeNoBom => (utf16(bytes, 0, false)?, UniMode::Utf16LeNoBom, None),
                // Pure ASCII takes the system code page, 65001, which resolves to UTF-8 without
                // BOM (`Buffer.cpp:2321-2322`, `1159-1175`); an empty file is UTF-8 (`2205`).
                UniMode::Uni7Bit | UniMode::Utf8NoBom => {
                    (utf8(bytes, 0)?, UniMode::Utf8NoBom, None)
                }
                _ => return Err(DecodeError::NeedsCodePage),
            },
        },
    };

    let mut text = String::with_capacity(converted.len());
    let mut breaks: Vec<(usize, Eol)> = Vec::new();
    let mut characters = converted.chars().peekable();
    while let Some(character) = characters.next() {
        let ending = match character {
            '\r' if characters.next_if_eq(&'\n').is_some() => Eol::Windows,
            '\r' => Eol::Mac,
            '\n' => Eol::Unix,
            _ => {
                text.push(character);
                continue;
            }
        };
        breaks.push((text.len(), ending));
        text.push('\n');
    }

    let eol = eol_mode(bytes, mode, code_page);
    let base = eol.unwrap_or(Eol::Unix);
    let exceptions = breaks.into_iter().filter(|&(_, e)| e != base).collect();

    let format = Format {
        mode,
        code_page,
        eol,
        exceptions,
    };
    Ok((text, format))
}

/// The bytes `saveBuffer` writes for this LF-only text in this format.
pub fn encode(text: &str, format: &Format) -> Result<Vec<u8>, EncodeError> {
    if let Some(offset) = text.find('\r') {
        return Err(EncodeError::CarriageReturn { offset });
    }
    let base = format.eol.unwrap_or(Eol::Unix);
    let mut expanded = String::with_capacity(text.len() + text.len() / 8);
    let mut exceptions = format.exceptions.iter().peekable();
    let mut start = 0;
    for (offset, _) in text.match_indices('\n') {
        expanded.push_str(&text[start..offset]);
        let ending = match exceptions.next_if(|&&(at, _)| at == offset) {
            Some(&(_, ending)) => ending,
            None => base,
        };
        if let Some(&&(at, _)) = exceptions.peek()
            && at <= offset
        {
            return Err(EncodeError::ExceptionNotABreak { offset: at });
        }
        expanded.push_str(ending.as_str());
        start = offset + 1;
    }
    expanded.push_str(&text[start..]);
    if let Some(&(offset, _)) = exceptions.next() {
        return Err(EncodeError::ExceptionNotABreak { offset });
    }

    if let Some(page) = format.code_page {
        if format.mode != UniMode::Utf8NoBom {
            return Err(EncodeError::CodePageWithUnicodeMode(format.mode));
        }
        return Ok(page.encode(&expanded));
    }
    let utf16 = |bom: &[u8], big_endian: bool| {
        let mut bytes = bom.to_vec();
        for unit in expanded.encode_utf16() {
            let pair = if big_endian {
                unit.to_be_bytes()
            } else {
                unit.to_le_bytes()
            };
            bytes.extend_from_slice(&pair);
        }
        bytes
    };
    Ok(match format.mode {
        // `uniUTF8_NoBOM` is written as `uni8Bit`, a straight copy (`Buffer.cpp:1573-1574`).
        UniMode::Uni8Bit | UniMode::Uni7Bit | UniMode::Utf8NoBom => expanded.into_bytes(),
        UniMode::Utf8 => [&[0xEF, 0xBB, 0xBF][..], expanded.as_bytes()].concat(),
        UniMode::Utf16Be => utf16(&[0xFE, 0xFF], true),
        UniMode::Utf16Le => utf16(&[0xFF, 0xFE], false),
        UniMode::Utf16BeNoBom => utf16(&[], true),
        UniMode::Utf16LeNoBom => utf16(&[], false),
    })
}
