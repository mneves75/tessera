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
//! (`Buffer.cpp:1572-1660`) and `Utf8_16_Write::writeFile` (`Utf8_16.cpp:340-436`). [`decode`]
//! converts with an encoding already decided; [`load`] decides it as Notepad++ does (ENC-LOAD-1:
//! BOM, uchardet, `Utf8_16_Read::determineEncoding`, the default code page).

use std::borrow::Cow;
use std::fmt;
use std::ops::Range;

use crate::codepage::{BLOCK_SIZE, CodePage};

mod view;
pub use view::{ApplyError, View, view};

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
    /// The break's bytes: CR LF, CR or LF.
    pub fn as_str(self) -> &'static str {
        match self {
            Eol::Windows => "\r\n",
            Eol::Mac => "\r",
            Eol::Unix => "\n",
        }
    }
}

/// `fileFormat._encoding` while a file loads (`Buffer.cpp:2245-2300`): -1, `SC_CP_UTF8` (65001)
/// or a code page. 65001 is not a [`CodePage`]: it has no table, converts nothing and carries
/// nothing across blocks (`Buffer.cpp:2289-2291`), and it leaves the buffer with no code page
/// (`resolveLoadedEncoding`, `Buffer.cpp:1171-1173`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    /// -1: `Utf8_16_Read` decides (BOM, the UTF-16 statistics test, the UTF-8 check).
    Undecided,
    /// 65001: the bytes are UTF-8 as they are (uchardet's "UTF-8", ENC-EX-5).
    Utf8,
    CodePage(CodePage),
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

/// The smallest single edit from `old` to `new`, preferring the longest shared prefix.
/// Equal UTF-8 byte runs end on the same character boundaries in both strings.
/// Compare whole blocks first so a small change in a large file skips long equal spans.
pub fn one_edit(old: &str, new: &str) -> (Range<usize>, String) {
    const BLOCK: usize = 512;
    let (a, b) = (old.as_bytes(), new.as_bytes());
    let whole = a
        .as_chunks::<BLOCK>()
        .0
        .iter()
        .zip(b.as_chunks::<BLOCK>().0)
        .take_while(|(x, y)| x == y)
        .count()
        * BLOCK;
    let rest = a[whole..]
        .iter()
        .zip(&b[whole..])
        .take_while(|(x, y)| x == y)
        .count();
    let start = old.floor_char_boundary(whole + rest);

    let (a, b) = (&a[start..], &b[start..]);
    let whole = a
        .rchunks_exact(BLOCK)
        .zip(b.rchunks_exact(BLOCK))
        .take_while(|(x, y)| x == y)
        .count()
        * BLOCK;
    let rest = a[..a.len() - whole]
        .iter()
        .rev()
        .zip(b[..b.len() - whole].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let end = old.ceil_char_boundary(old.len() - whole - rest);
    let suffix = old.len() - end;
    (start..end, new[start..new.len() - suffix].to_owned())
}

/// Edits of the LF text and the exceptions after them: what an edit of the Notepad++ view (the
/// text with each break's real bytes, M3 plan "Coordinates") becomes for the editor's buffer.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Applied {
    /// Ranges of the LF text before the edits, ascending and disjoint, with their new text. An
    /// edit that changes only break bytes changes no LF text and is left out.
    pub edits: Vec<(Range<usize>, String)>,
    /// `Format::exceptions` for the edited text, against the same EOL mode.
    pub exceptions: Vec<(usize, Eol)>,
}

impl Applied {
    /// Sorted, disjoint LF edits whose new text holds no break, with `exceptions` (`Format::exceptions`
    /// before them) moved to where their breaks are after them; a break an edit replaces is gone.
    pub fn of_edits(edits: Vec<(Range<usize>, String)>, exceptions: &[(usize, Eol)]) -> Self {
        // Both inputs are in document order. An insertion at a break moves that
        // break, whereas a nonempty edit covering it removes it.
        debug_assert!(edits.iter().all(|(range, _)| range.start <= range.end));
        debug_assert!(
            edits
                .windows(2)
                .all(|pair| pair[0].0.end <= pair[1].0.start)
        );
        debug_assert!(exceptions.windows(2).all(|pair| pair[0].0 < pair[1].0));
        let mut pending = edits.iter().peekable();
        let mut shift = 0isize;
        let mut moved = Vec::with_capacity(exceptions.len());
        for &(at, eol) in exceptions {
            while let Some((range, text)) = pending.next_if(|(range, _)| range.end <= at) {
                shift += text.len() as isize - range.len() as isize;
            }
            if !pending.peek().is_some_and(|(range, _)| range.contains(&at)) {
                moved.push((at.wrapping_add_signed(shift), eol));
            }
        }
        Applied {
            edits,
            exceptions: moved,
        }
    }

    /// `SCI_REPLACESEL` of `range` (LF text) with `text` as a plugin sends it, whose breaks keep
    /// their own bytes (Scintilla inserts text as given, `Editor.cxx` `ClearSelection` then
    /// `InsertString`): each becomes a `\n` and, when it differs from the EOL mode `mode`, an
    /// exception (PLUG-HOST-1).
    pub fn replacing(
        range: Range<usize>,
        text: &str,
        exceptions: &[(usize, Eol)],
        mode: Eol,
    ) -> Self {
        let (lf, mut inserted) = normalize_breaks(text.to_owned(), mode);
        for (at, _) in &mut inserted {
            *at += range.start;
        }
        let mut applied = Applied::of_edits(vec![(range, lf)], exceptions);
        applied.exceptions.extend(inserted);
        applied.exceptions.sort_by_key(|&(at, _)| at);
        applied
    }
}

/// The LF-text offset that `to_view` maps to view offset `view`, for LF text of `len` bytes; none
/// when `view` falls inside a two-byte break or past the end.
pub fn lf_offset(to_view: impl Fn(usize) -> usize, len: usize, view: usize) -> Option<usize> {
    let (mut low, mut high) = (0, len);
    while low < high {
        let mid = (low + high) / 2;
        if to_view(mid) < view {
            low = mid + 1;
        } else {
            high = mid;
        }
    }
    (to_view(low) == view).then_some(low)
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
    if bytes.is_ascii() {
        return if memchr::memchr(0, bytes).is_some() {
            UniMode::Uni8Bit
        } else {
            UniMode::Uni7Bit
        };
    }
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

/// Validates UTF-8 and normalizes line breaks in one L1-cache-resident pass over `bytes`,
/// avoiding a second copy and a second UTF-8 validation pass.
fn decode_utf8_normalized(
    bytes: &[u8],
    base_offset: usize,
    base: Eol,
) -> Result<(String, Vec<(usize, Eol)>), DecodeError> {
    const CHUNK: usize = 32 * 1024;
    let mut out = String::with_capacity(bytes.len());
    let mut exceptions = Vec::new();
    let mut pos = 0;
    while pos < bytes.len() {
        let mut end = (pos + CHUNK).min(bytes.len());
        // Never split a CR LF pair across chunks (`b'\r'` is ASCII, so it is always a valid
        // UTF-8 boundary and never cuts a multi-byte sequence).
        if end < bytes.len() && end > pos + 1 && bytes[end - 1] == b'\r' {
            end -= 1;
        }
        let valid = match simdutf8::compat::from_utf8(&bytes[pos..end]) {
            Ok(valid) => valid,
            Err(error)
                if end < bytes.len() && error.error_len().is_none() && error.valid_up_to() > 0 =>
            {
                // A valid multi-byte UTF-8 sequence straddles `end`; carry its prefix to the
                // next iteration so full validation sees the complete sequence (and reports exact
                // byte offsets on any trailing malformed byte).
                end = pos + error.valid_up_to();
                simdutf8::compat::from_utf8(&bytes[pos..end]).map_err(|err| {
                    DecodeError::InvalidUtf8 {
                        offset: base_offset + pos + err.valid_up_to(),
                    }
                })?
            }
            Err(error) => {
                return Err(DecodeError::InvalidUtf8 {
                    offset: base_offset + pos + error.valid_up_to(),
                });
            }
        };
        if base == Eol::Unix && memchr::memchr(b'\r', valid.as_bytes()).is_none() {
            out.push_str(valid);
        } else {
            append_normalized(valid, base, &mut out, &mut exceptions);
        }
        pos = end;
    }
    Ok((out, exceptions))
}

fn append_normalized(text: &str, base: Eol, out: &mut String, exceptions: &mut Vec<(usize, Eol)>) {
    let bytes = text.as_bytes();
    let mut seg = 0;
    let mut skip_nl = usize::MAX;
    for at in memchr::memchr2_iter(b'\r', b'\n', bytes) {
        if at == skip_nl {
            continue;
        }
        out.push_str(&text[seg..at]);
        if bytes[at] == b'\r' {
            if bytes.get(at + 1) == Some(&b'\n') {
                if base != Eol::Windows {
                    exceptions.push((out.len(), Eol::Windows));
                }
                // Keep the `\n` at `at + 1` as the first byte of the next copied slice so each
                // CRLF costs one `push_str` and zero extra `push('\n')`.
                seg = at + 1;
                skip_nl = at + 1;
            } else {
                if base != Eol::Mac {
                    exceptions.push((out.len(), Eol::Mac));
                }
                out.push('\n');
                seg = at + 1;
            }
        } else {
            if base != Eol::Unix {
                exceptions.push((out.len(), Eol::Unix));
            }
            // Keep the `\n` at `at` as the first byte of the next copied slice.
            seg = at;
        }
    }
    out.push_str(&text[seg..]);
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
            memchr::memchr2(b'\r', b'\n', scanned)
                .and_then(|at| eol_form(scanned[at..].iter().map(|&byte| u16::from(byte))))
        };
        if found.is_some() {
            return found;
        }
        carry = code_page.map_or(0, |page| page.chunk_carry(block));
    }
    None
}

/// The file's bytes as LF-only text and the format that writes them back.
///
/// `encoding` is the one uchardet found or the user chose (`fileFormat._encoding`); a BOM
/// overrides it (`Buffer.cpp:2252-2257`). `Encoding::Utf8` takes the bytes as UTF-8 without the
/// first-block check (`Buffer.cpp:2289-2291`). `Encoding::Undecided` lets `determine_encoding`
/// decide over the first block, and bytes that are not Unicode are `DecodeError::NeedsCodePage`.
pub fn decode(bytes: &[u8], encoding: Encoding) -> Result<(String, Format), DecodeError> {
    decode_with_lossless(bytes, encoding).map(|(text, format, _)| (text, format))
}

fn decode_with_lossless(
    bytes: &[u8],
    encoding: Encoding,
) -> Result<(String, Format, bool), DecodeError> {
    let finish_utf8 = |slice: &[u8], base_offset: usize, mode: UniMode| {
        let eol = eol_mode(bytes, mode, None);
        let (text, exceptions) =
            decode_utf8_normalized(slice, base_offset, eol.unwrap_or(Eol::Unix))?;
        Ok((
            text,
            Format {
                mode,
                code_page: None,
                eol,
                exceptions,
            },
            true,
        ))
    };

    let (converted, mode, code_page, lossless) = match bom_mode(bytes) {
        UniMode::Utf8 => return finish_utf8(&bytes[3..], 3, UniMode::Utf8),
        UniMode::Utf16Be => (utf16(&bytes[2..], 2, true)?, UniMode::Utf16Be, None, true),
        UniMode::Utf16Le => (utf16(&bytes[2..], 2, false)?, UniMode::Utf16Le, None, true),
        _ => match encoding {
            Encoding::CodePage(page) => {
                let (converted, lossless) = page.decode_lossless(bytes);
                (converted, UniMode::Utf8NoBom, Some(page), lossless)
            }
            Encoding::Utf8 => return finish_utf8(bytes, 0, UniMode::Utf8NoBom),
            Encoding::Undecided => {
                match determine_encoding(&bytes[..bytes.len().min(BLOCK_SIZE)]) {
                    UniMode::Utf16LeNoBom => {
                        (utf16(bytes, 0, false)?, UniMode::Utf16LeNoBom, None, true)
                    }
                    // Pure ASCII takes the system code page, 65001, which resolves to UTF-8 without
                    // BOM (`Buffer.cpp:2321-2322`, `1159-1175`); an empty file is UTF-8 (`2205`).
                    UniMode::Uni7Bit | UniMode::Utf8NoBom => {
                        return finish_utf8(bytes, 0, UniMode::Utf8NoBom);
                    }
                    _ => return Err(DecodeError::NeedsCodePage),
                }
            }
        },
    };

    let eol = eol_mode(bytes, mode, code_page);
    let (text, exceptions) = normalize_breaks(converted, eol.unwrap_or(Eol::Unix));
    let format = Format {
        mode,
        code_page,
        eol,
        exceptions,
    };
    Ok((text, format, lossless))
}

fn normalize_breaks(converted: String, base: Eol) -> (String, Vec<(usize, Eol)>) {
    if base == Eol::Unix && memchr::memchr(b'\r', converted.as_bytes()).is_none() {
        return (converted, Vec::new());
    }
    let mut out = String::with_capacity(converted.len());
    let mut exceptions = Vec::new();
    append_normalized(&converted, base, &mut out, &mut exceptions);
    (out, exceptions)
}

/// The bytes `saveBuffer` writes for this LF-only text in this format.
pub fn encode(text: &str, format: &Format) -> Result<Vec<u8>, EncodeError> {
    encoded_bytes(text, format).map(Cow::into_owned)
}

/// Expand LF text once for saving and for the search view. Only CRLF adds a
/// byte, so only that ending needs to be recorded in the view's offset map.
fn expanded_text<'a>(
    text: &'a str,
    format: &Format,
    mut record_pair: impl FnMut(usize),
) -> Result<Cow<'a, str>, EncodeError> {
    let bytes = text.as_bytes();
    if let Some(offset) = memchr::memchr(b'\r', bytes) {
        return Err(EncodeError::CarriageReturn { offset });
    }
    let base = format.eol.unwrap_or(Eol::Unix);
    if base == Eol::Unix && format.exceptions.is_empty() {
        return Ok(Cow::Borrowed(text));
    }
    let extra = if base == Eol::Windows {
        text.len() / 16
    } else {
        format.exceptions.len()
    };
    let mut expanded = String::with_capacity(text.len() + extra);
    if base == Eol::Windows && format.exceptions.is_empty() {
        let mut start = 0;
        for offset in memchr::memchr_iter(b'\n', bytes) {
            record_pair(offset);
            expanded.push_str(&text[start..offset]);
            expanded.push('\r');
            // Leave `\n` at `offset` to lead the next copied slice.
            start = offset;
        }
        expanded.push_str(&text[start..]);
        return Ok(Cow::Owned(expanded));
    }
    let mut exceptions = format.exceptions.iter().peekable();
    let mut start = 0;
    for offset in memchr::memchr_iter(b'\n', bytes) {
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
        match ending {
            Eol::Windows => {
                record_pair(offset);
                expanded.push('\r');
                start = offset;
            }
            Eol::Unix => {
                start = offset;
            }
            Eol::Mac => {
                expanded.push('\r');
                start = offset + 1;
            }
        }
    }
    expanded.push_str(&text[start..]);
    if let Some(&(offset, _)) = exceptions.next() {
        return Err(EncodeError::ExceptionNotABreak { offset });
    }
    Ok(Cow::Owned(expanded))
}

/// Compare a load with the actual bytes a save would write, borrowing plain UTF-8.
fn encoded_bytes<'a>(text: &'a str, format: &Format) -> Result<Cow<'a, [u8]>, EncodeError> {
    let expanded = expanded_text(text, format, |_| {})?;
    if let Some(page) = format.code_page {
        if format.mode != UniMode::Utf8NoBom {
            return Err(EncodeError::CodePageWithUnicodeMode(format.mode));
        }
        return Ok(Cow::Owned(page.encode(&expanded)));
    }
    let utf16 = |bom: &[u8], big_endian: bool| {
        let mut bytes = Vec::with_capacity(bom.len() + expanded.len() * 2);
        bytes.extend_from_slice(bom);
        let raw = expanded.as_bytes();
        let mut i = 0;
        while i < raw.len() {
            let b = raw[i];
            if b < 0x80 {
                if big_endian {
                    bytes.extend_from_slice(&[0, b]);
                } else {
                    bytes.extend_from_slice(&[b, 0]);
                }
                i += 1;
            } else {
                let Some(ch) = expanded[i..].chars().next() else {
                    break;
                };
                i += ch.len_utf8();
                let mut units = [0u16; 2];
                for unit in ch.encode_utf16(&mut units) {
                    let pair = if big_endian {
                        unit.to_be_bytes()
                    } else {
                        unit.to_le_bytes()
                    };
                    bytes.extend_from_slice(&pair);
                }
            }
        }
        bytes
    };
    Ok(Cow::Owned(match format.mode {
        // `uniUTF8_NoBOM` is written as `uni8Bit`, a straight copy (`Buffer.cpp:1573-1574`).
        UniMode::Uni8Bit | UniMode::Uni7Bit | UniMode::Utf8NoBom => match expanded {
            Cow::Borrowed(text) => return Ok(Cow::Borrowed(text.as_bytes())),
            Cow::Owned(text) => text.into_bytes(),
        },
        UniMode::Utf8 => [&[0xEF, 0xBB, 0xBF][..], expanded.as_bytes()].concat(),
        UniMode::Utf16Be => utf16(&[0xFE, 0xFF], true),
        UniMode::Utf16Le => utf16(&[0xFF, 0xFE], false),
        UniMode::Utf16BeNoBom => utf16(&[], true),
        UniMode::Utf16LeNoBom => utf16(&[], false),
    }))
}

/// What `FileManager::loadFileData` reads besides the bytes (ENC-LOAD-1, ENC-SYS-1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoadOptions {
    /// The encoding already set on the buffer (`loadedFileFormat._encoding`): a reload starts
    /// from the buffer's own (`Buffer.cpp:1095`), Encoding > Character sets from the chosen one.
    /// `Encoding::Undecided` for a plain open.
    pub encoding: Encoding,
    /// Preferences > MISC > Autodetect character encoding (`nppGui._detectEncoding`).
    pub autodetect: bool,
    /// `defaultCodepage()` (`Parameters.h:1706-1715`), injected by the caller and never read from
    /// this Mac's locale here (ENC-SYS-1).
    pub default_code_page: CodePage,
}

/// The aliases `EncodingMapper::getEncodingFromString` matches, in its table's order
/// (`EncodingMapper.cpp:23-73`); the four `-1` rows have no aliases and are left out.
const ENCODING_ALIASES: [(u32, &str); 46] = [
    (1250, "windows-1250"),
    (1251, "windows-1251"),
    (1252, "windows-1252"),
    (1253, "windows-1253"),
    (1254, "windows-1254"),
    (1255, "windows-1255"),
    (1256, "windows-1256"),
    (1257, "windows-1257"),
    (1258, "windows-1258"),
    (
        28591,
        "latin1 ISO_8859-1 ISO-8859-1 CP819 IBM819 csISOLatin1 iso-ir-100 l1",
    ),
    (
        28592,
        "latin2 ISO_8859-2 ISO-8859-2 csISOLatin2 iso-ir-101 l2",
    ),
    (
        28593,
        "latin3 ISO_8859-3 ISO-8859-3 csISOLatin3 iso-ir-109 l3",
    ),
    (
        28594,
        "latin4 ISO_8859-4 ISO-8859-4 csISOLatin4 iso-ir-110 l4",
    ),
    (
        28595,
        "cyrillic ISO_8859-5 ISO-8859-5 csISOLatinCyrillic iso-ir-144",
    ),
    (
        28596,
        "arabic ISO_8859-6 ISO-8859-6 csISOLatinArabic iso-ir-127 ASMO-708 ECMA-114",
    ),
    (
        28597,
        "greek ISO_8859-7 ISO-8859-7 csISOLatinGreek greek8 iso-ir-126 ELOT_928 ECMA-118",
    ),
    (
        28598,
        "hebrew ISO_8859-8 ISO-8859-8 csISOLatinHebrew iso-ir-138",
    ),
    (
        28599,
        "latin5 ISO_8859-9 ISO-8859-9 csISOLatin5 iso-ir-148 l5",
    ),
    (28603, "ISO_8859-13 ISO-8859-13"),
    (
        28604,
        "iso-celtic latin8 ISO_8859-14 ISO-8859-14 18 iso-ir-199",
    ),
    (28605, "Latin-9 ISO_8859-15 ISO-8859-15"),
    (437, "IBM437 cp437 437 csPC8CodePage437"),
    (720, "IBM720 cp720 oem720 720"),
    (737, "IBM737 cp737 oem737 737"),
    (775, "IBM775 cp775 oem775 775"),
    (850, "IBM850 cp850 oem850 850"),
    (852, "IBM852 cp852 oem852 852"),
    (855, "IBM855 cp855 oem855 855 csIBM855"),
    (857, "IBM857 cp857 oem857 857"),
    (858, "IBM858 cp858 oem858 858"),
    (860, "IBM860 cp860 oem860 860"),
    (861, "IBM861 cp861 oem861 861"),
    (862, "IBM862 cp862 oem862 862"),
    (863, "IBM863 cp863 oem863 863"),
    (865, "IBM865 cp865 oem865 865"),
    (866, "IBM866 cp866 oem866 866"),
    (869, "IBM869 cp869 oem869 869"),
    (950, "big5 csBig5"),
    (936, "gb2312 gbk csGB2312 gb18030"),
    (932, "Shift_JIS MS_Kanji csShiftJIS csWindows31J"),
    (949, "windows-949 korean"),
    (51949, "euc-kr csEUCKR"),
    (874, "tis-620"),
    (10007, "x-mac-cyrillic xmaccyrillic"),
    (21866, "koi8_u"),
    (20866, "koi8_r csKOI8R"),
];

/// `isInListA` (`EncodingMapper.cpp:75-103`): `name` is one of the space-separated words,
/// compared as `_stricmp` does.
fn is_in_list(name: &str, list: &str) -> bool {
    list.split(' ')
        .any(|word| !word.is_empty() && word.eq_ignore_ascii_case(name))
}

/// `EncodingMapper::getEncodingFromString` (`EncodingMapper.cpp:131-147`).
pub fn encoding_from_name(name: &str) -> Encoding {
    if is_in_list(name, "utf-8 utf8") {
        return Encoding::Utf8;
    }
    ENCODING_ALIASES
        .iter()
        .find(|(_, aliases)| is_in_list(name, aliases))
        .map_or(Encoding::Undecided, |&(number, _)| {
            // Every EncodingMapper page is one of the 46 tables (`mapped_pages_have_tables`).
            Encoding::CodePage(CodePage::new(number).expect("EncodingMapper names a table page"))
        })
}

/// `FileManager::detectCodepage` (`Buffer.cpp:1934-1946`): uchardet's answer, except TIS-620,
/// which uchardet gives for UTF-8 too often.
fn detect_codepage(block: &[u8]) -> Encoding {
    match uchardet::detect(block) {
        Some(name) if !name.eq_ignore_ascii_case("TIS-620") => encoding_from_name(&name),
        _ => Encoding::Undecided,
    }
}

/// ENC-EX-5: the length of a UTF-8 sequence that the end of `block` cuts short, else 0.
fn cut_utf8_tail(block: &[u8]) -> usize {
    let continuations = block
        .iter()
        .rev()
        .take(3)
        .take_while(|&&byte| byte & 0xC0 == 0x80)
        .count();
    let Some(&lead) = block
        .len()
        .checked_sub(continuations + 1)
        .map(|at| &block[at])
    else {
        return 0;
    };
    let expected = match lead {
        _ if lead & 0xE0 == 0xC0 => 2,
        _ if lead & 0xF0 == 0xE0 => 3,
        _ if lead & 0xF8 == 0xF0 => 4,
        _ => return 0,
    };
    let available = continuations + 1;
    if available < expected { available } else { 0 }
}

/// The file's bytes as text and format, in `FileManager::copyFileContentToScintilla`'s order
/// (`Buffer.cpp:2225-2360`) for the UTF-8 system code page (ENC-SYS-1), over the first block:
///
/// 1. A BOM decides and clears any encoding (`Buffer.cpp:2252-2257`).
/// 2. With no encoding set and autodetect on, uchardet (`Buffer.cpp:2258-2262`, `1934-1946`).
/// 3. Still none: `Utf8_16_Read::determineEncoding` (`Buffer.cpp:2303-2304`, `Utf8_16.cpp:222`),
///    the UTF-16 LE statistics test and then the UTF-8 check; pure ASCII takes the system code
///    page, 65001 (`Buffer.cpp:2316-2331`).
/// 4. Not Unicode: the default code page (`Buffer.cpp:2333-2339`).
///
/// ENC-EX-5: when the file continues past block one and block one is UTF-8 up to a sequence its
/// end cuts, that sequence is left out of uchardet's input and of the UTF-8 check.
///
/// Notepad++ loads lossy conversions too (an invalid byte becomes the code page's default
/// character, ENC-CP-1); [`Loaded::lossless`] says whether saving the unedited text would write
/// the same bytes, so the caller can keep such a file from being rewritten (data safety, as
/// ENC-EX-7). It never changes the encoding chosen.
pub fn load(bytes: &[u8], options: &LoadOptions) -> Result<Loaded, DecodeError> {
    let (text, format, lossless) = decide(bytes, options)?;
    Ok(Loaded {
        text,
        format,
        lossless,
    })
}

/// What [`load`] read: LF-only text, the format that writes it back, and whether that writes the
/// input bytes exactly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Loaded {
    pub text: String,
    pub format: Format,
    pub lossless: bool,
}

fn decide(bytes: &[u8], options: &LoadOptions) -> Result<(String, Format, bool), DecodeError> {
    let block = &bytes[..bytes.len().min(BLOCK_SIZE)];
    // Step 1, and an empty file, which is read before any detection (`Buffer.cpp:2244`).
    if block.is_empty() || bom_mode(block) != UniMode::Uni8Bit {
        return decode_with_lossless(bytes, Encoding::Undecided);
    }
    let tail = if bytes.len() > BLOCK_SIZE {
        cut_utf8_tail(block)
    } else {
        0
    };
    let cut = tail > 0 && utf8_7bits_8bits(&block[..block.len() - tail]) != UniMode::Uni8Bit;
    let judged = if cut {
        &block[..block.len() - tail]
    } else {
        block
    };

    // Step 2.
    let encoding = match options.encoding {
        Encoding::Undecided if options.autodetect => detect_codepage(judged),
        encoding => encoding,
    };
    if encoding != Encoding::Undecided {
        return decode_with_lossless(bytes, encoding);
    }
    // Step 3; the UTF-16 test cannot pass on a block whose prefix holds no NUL, so ENC-EX-5 only
    // changes the UTF-8 check's answer.
    match decode_with_lossless(bytes, Encoding::Undecided) {
        Err(DecodeError::NeedsCodePage) if cut => decode_with_lossless(bytes, Encoding::Utf8),
        // Step 4.
        Err(DecodeError::NeedsCodePage) => {
            decode_with_lossless(bytes, Encoding::CodePage(options.default_code_page))
        }
        decided => decided,
    }
}

/// The number of the next untitled document, "new N": the lowest from 1 that no visible untitled
/// document uses (`FileManager::nextUntitledNewNumber`, `Buffer.cpp:1747-1790`).
pub fn next_untitled_number(used: &[usize]) -> usize {
    (1..)
        .find(|number| !used.contains(number))
        .expect("a free number")
}

/// The folder config.xml's `openSaveDir` starts the open and save panels in
/// (`CustomFileDialog.cpp:988`; `Notepad_plus::setWorkingDir`, `Notepad_plus.cpp:7345-7358`;
/// `NppParameters::setWorkingDir`, `Parameters.cpp:3184-3196`): `value` 1 is `lastUsedDirPath`,
/// 2 is `defaultDirPath` with `%NAME%` expanded from `env` (`ExpandEnvironmentStrings`,
/// `Parameters.cpp:6880`), and 0, or an empty path, is None: the current document's folder.
pub fn open_save_folder(
    value: &str,
    default_dir: &str,
    last_used: &str,
    env: impl Fn(&str) -> Option<String>,
) -> Option<String> {
    let folder = match value {
        "1" => last_used.to_owned(),
        "2" => expand_environment(default_dir, env),
        _ => String::new(),
    };
    (!folder.is_empty()).then_some(folder)
}

/// `ExpandEnvironmentStrings`: each `%NAME%` whose variable is set is replaced by its value;
/// any other `%` stays as written.
pub fn expand_environment(text: &str, env: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('%') {
            Some(0) => {
                out.push('%');
                rest = after;
            }
            Some(end) => {
                let name = &after[..end];
                match env(name) {
                    Some(value) => out.push_str(&value),
                    None => {
                        out.push('%');
                        out.push_str(name);
                        out.push('%');
                    }
                }
                rest = &after[end + 1..];
            }
            None => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// `Buffer::normalizeTabName` (`Buffer.cpp:365-400`): the name *useContentAsTabName* gives an
/// untitled tab from its first line (`NppIO.cpp:2213-2222`). Spaces are trimmed (a line of
/// spaces only keeps them, as `trim` does), `\\/:*?"<>|`, tab, CR and LF are removed, the
/// name is cut to 63 UTF-16 units, and spaces are trimmed again.
pub fn content_tab_name(first_line: &str) -> String {
    fn trim(name: &str) -> &str {
        if name.chars().all(|c| c == ' ') {
            return name;
        }
        name.trim_matches(' ')
    }
    const INVALID: &[char] = &[
        '\\', '/', ':', '*', '?', '"', '<', '>', '|', '\t', '\r', '\n',
    ];
    let kept: String = trim(first_line)
        .chars()
        .filter(|c| !INVALID.contains(c))
        .collect();
    // `langNameLenMax - 1` (NppConstants.h:358), in UTF-16 units.
    let mut units = 0;
    let cut: String = kept
        .chars()
        .take_while(|c| {
            units += c.len_utf16();
            units <= 63
        })
        .collect();
    trim(&cut).to_owned()
}

/// `Notepad_plus::setTitle` (`Notepad_plus.cpp:4360-4394`): `*` while the document is unsaved,
/// what the title shows of it (its file name with `titleBar short`, else its full path), then the
/// app's name, then ` - ` and `-titleAdd=`'s text when there is one (`:4387-4392`).
pub fn window_title(dirty: bool, shown: &str, add: &str) -> String {
    let dirty = if dirty { "*" } else { "" };
    if add.is_empty() {
        format!("{dirty}{shown} - Tessera")
    } else {
        format!("{dirty}{shown} - Tessera - {add}")
    }
}

#[cfg(test)]
mod tests {

    /// PLUG-HOST-1: a replacement's breaks keep their bytes; one like the mode needs no exception.
    #[test]
    fn replacing_keeps_inserted_breaks_and_moves_old_exceptions() {
        // LF text "ab\ncd\nef" in a CR LF document whose second break is a lone LF (offset 5).
        let applied = Applied::replacing(0..1, "X\nY\r\nZ\r", &[(5, Eol::Unix)], Eol::Windows);
        assert_eq!(applied.edits, vec![(0..1, "X\nY\nZ\n".to_string())]);
        // Inserted: an LF at 1 and a CR at 5; the old exception moves from 5 to 5 + 6 - 1 = 10.
        assert_eq!(
            applied.exceptions,
            vec![(1, Eol::Unix), (5, Eol::Mac), (10, Eol::Unix)]
        );
    }

    #[test]
    fn lf_offset_inverts_the_view_and_refuses_inside_a_break() {
        // LF "a\nb" viewed as "a\r\nb": 0→0, 1→1, 2→3, 3→4.
        let to_view = |at: usize| if at >= 2 { at + 1 } else { at };
        assert_eq!(lf_offset(to_view, 3, 0), Some(0));
        assert_eq!(lf_offset(to_view, 3, 1), Some(1));
        assert_eq!(lf_offset(to_view, 3, 2), None);
        assert_eq!(lf_offset(to_view, 3, 3), Some(2));
        assert_eq!(lf_offset(to_view, 3, 4), Some(3));
        assert_eq!(lf_offset(to_view, 3, 5), None);
    }

    /// Insertions before a break move it, one at the break's own offset too (text inserted at a
    /// line's end goes before its break); a replaced break is gone.
    #[test]
    fn applied_moves_exceptions_past_insertions() {
        let exceptions = [(3, Eol::Windows), (7, Eol::Mac)];
        let applied = Applied::of_edits(
            vec![(1..1, "xy".to_string()), (3..3, "z".to_string())],
            &exceptions,
        );
        assert_eq!(applied.exceptions, [(6, Eol::Windows), (10, Eol::Mac)]);
        let applied = Applied::of_edits(vec![(2..4, "q".to_string())], &exceptions);
        assert_eq!(applied.exceptions, [(6, Eol::Mac)]);
    }

    use super::*;

    #[test]
    fn untitled_reuses_lowest_free_number() {
        assert_eq!(next_untitled_number(&[]), 1);
        assert_eq!(next_untitled_number(&[1, 2, 3]), 4);
        // Closing "new 2" frees 2 for the next new document.
        assert_eq!(next_untitled_number(&[3, 1]), 2);
        assert_eq!(next_untitled_number(&[2]), 1);
    }

    #[test]
    fn expand_environment_advances_past_closing_percent_of_unset_var() {
        let env = |name: &str| (name == "HOME").then(|| "/Users/test".to_owned());
        assert_eq!(expand_environment("%UNKNOWN%HOME%", env), "%UNKNOWN%HOME%");
        assert_eq!(
            expand_environment("%UNKNOWN%%HOME%", env),
            "%UNKNOWN%/Users/test"
        );
        assert_eq!(expand_environment("%%HOME%", env), "%/Users/test");
    }

    #[test]
    fn mapped_pages_have_tables() {
        // EncodingMapper's 46 code pages are exactly the 46 tables (ENC-CP-1).
        let mut mapped: Vec<u32> = ENCODING_ALIASES.iter().map(|&(number, _)| number).collect();
        mapped.sort_unstable();
        let tables: Vec<u32> = CodePage::all().map(CodePage::number).collect();
        assert_eq!(mapped, tables);
    }

    /// `normalizeTabName` (Buffer.cpp:365-400).
    #[test]
    fn content_tab_names_are_normalized() {
        assert_eq!(content_tab_name("  hello: world?\r\n"), "hello world");
        assert_eq!(content_tab_name("a/b\\c|d"), "abcd");
        assert_eq!(content_tab_name("   "), "   ");
        assert_eq!(content_tab_name(""), "");
        assert_eq!(content_tab_name(&"x".repeat(80)), "x".repeat(63));
        // 62 units, then a two-unit character that does not fit.
        assert_eq!(
            content_tab_name(&format!("{}😀", "y".repeat(62))),
            "y".repeat(62)
        );
        assert_eq!(
            content_tab_name(&format!("{} z", "w".repeat(62))),
            "w".repeat(62)
        );
    }

    /// `openSaveDir` (Parameters.cpp:6871-6886, 3184-3196; Notepad_plus.cpp:7345-7358).
    #[test]
    fn open_save_folder_follows_open_save_dir() {
        let env = |name: &str| (name == "HOME").then(|| "/Users/u".to_owned());
        assert_eq!(open_save_folder("0", "/d", "/l", env), None);
        assert_eq!(
            open_save_folder("1", "/d", "/l", env).as_deref(),
            Some("/l")
        );
        assert_eq!(open_save_folder("1", "/d", "", env), None);
        assert_eq!(
            open_save_folder("2", "%HOME%/Docs", "/l", env).as_deref(),
            Some("/Users/u/Docs")
        );
        assert_eq!(open_save_folder("2", "", "/l", env), None);
        assert_eq!(expand_environment("%NOPE%/a%", env), "%NOPE%/a%");
        assert_eq!(expand_environment("100%%HOME%", env), "100%/Users/u");
    }
}
