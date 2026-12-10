//! Panic-safe, length-delimited C ABI exposing Notepad++-compatible encoding detection/conversion
//! (`npp_core`), Boost regular-expression search & replace (`npp_regex`), and line operations for
//! the native SwiftUI `TesseraIOS` iOS/iPadOS application. Never depends on Zed or GPUI.

use std::borrow::Cow;
use std::ffi::{CStr, CString, c_char};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::slice;

use npp_core::codepage::CodePage;
use npp_core::doc::{Encoding, Eol, Format, LoadOptions, UniMode, encode, load};
use npp_core::sort::{Columns, SortKind, sort_order};
use npp_regex::{EditSource, EmptyMatch, FindFlags, SearchDocument};
use serde::{Deserialize, Serialize};

const MAX_REGEX_MATCHES: usize = 10_000;

#[derive(Serialize)]
struct DecodeResponse<'a> {
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    encoding: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    eol: Option<&'a str>,
    exceptions: Vec<(usize, &'a str)>,
    #[serde(skip_serializing_if = "Option::is_none")]
    lossless: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct MatchRange {
    utf16_start: usize,
    utf16_end: usize,
    byte_start: usize,
    byte_end: usize,
}

#[derive(Serialize)]
struct SearchResponse {
    ok: bool,
    matches: Vec<MatchRange>,
    truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

#[derive(Serialize)]
struct ReplaceResponse {
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    count: usize,
    truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

#[derive(Serialize)]
struct TransformResponse {
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

#[derive(Serialize)]
struct StatsResponse {
    lines: usize,
    words: usize,
    chars: usize,
    bytes: usize,
}

#[derive(Deserialize)]
struct RawException(usize, String);

fn to_c_json<T: Serialize>(value: &T) -> *mut c_char {
    let Ok(json) = serde_json::to_string(value) else {
        return std::ptr::null_mut();
    };
    match CString::new(json) {
        Ok(cstr) => cstr.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

fn cstr_to_str<'a>(ptr: *const c_char) -> Result<&'a str, &'static str> {
    if ptr.is_null() {
        return Err("null string pointer");
    }
    // SAFETY: Caller passes a valid NUL-terminated short C identifier/enum string.
    let cstr = unsafe { CStr::from_ptr(ptr) };
    cstr.to_str().map_err(|_| "invalid UTF-8 string")
}

/// # Safety
/// When `len > 0`, `ptr` must point to `len` readable bytes for the duration of this call.
unsafe fn bytes_to_str<'a>(ptr: *const u8, len: usize) -> Result<&'a str, &'static str> {
    if len == 0 {
        return Ok("");
    }
    if ptr.is_null() {
        return Err("null byte buffer");
    }
    // SAFETY: Caller guarantees `ptr` is valid for `len` bytes for this call's lifetime.
    let bytes = unsafe { slice::from_raw_parts(ptr, len) };
    std::str::from_utf8(bytes).map_err(|_| "invalid UTF-8 buffer")
}

fn encoding_label(mode: UniMode, code_page: Option<CodePage>) -> String {
    if let Some(cp) = code_page {
        return format!("cp{}", cp.number());
    }
    match mode {
        UniMode::Utf8 => "UTF-8 BOM".to_owned(),
        UniMode::Utf16Be => "UTF-16 BE".to_owned(),
        UniMode::Utf16Le => "UTF-16 LE".to_owned(),
        UniMode::Utf16BeNoBom => "UTF-16 BE No BOM".to_owned(),
        UniMode::Utf16LeNoBom => "UTF-16 LE No BOM".to_owned(),
        UniMode::Utf8NoBom | UniMode::Uni7Bit | UniMode::Uni8Bit => "UTF-8".to_owned(),
    }
}

fn parse_encoding(label: &str) -> Result<(UniMode, Option<CodePage>), String> {
    match label {
        "UTF-8" => Ok((UniMode::Utf8NoBom, None)),
        "UTF-8 BOM" => Ok((UniMode::Utf8, None)),
        "UTF-16 LE" => Ok((UniMode::Utf16Le, None)),
        "UTF-16 BE" => Ok((UniMode::Utf16Be, None)),
        "UTF-16 LE No BOM" => Ok((UniMode::Utf16LeNoBom, None)),
        "UTF-16 BE No BOM" => Ok((UniMode::Utf16BeNoBom, None)),
        "Windows-1252" => Ok((
            UniMode::Utf8NoBom,
            Some(CodePage::new(1252).map_err(|e| format!("{e:?}"))?),
        )),
        other => {
            if let Some(digits) = other.strip_prefix("cp")
                && let Ok(num) = digits.parse::<u32>()
            {
                let cp = CodePage::new(num)
                    .map_err(|e| format!("unsupported code page {num}: {e:?}"))?;
                return Ok((UniMode::Utf8NoBom, Some(cp)));
            }
            Err(format!("unsupported encoding: {other}"))
        }
    }
}

fn parse_eol(eol: &str) -> Result<Eol, String> {
    match eol {
        "LF" => Ok(Eol::Unix),
        "CRLF" => Ok(Eol::Windows),
        "CR" => Ok(Eol::Mac),
        other => Err(format!("unsupported EOL mode: {other}")),
    }
}

fn eol_label(eol: Option<Eol>) -> &'static str {
    match eol.unwrap_or(Eol::Unix) {
        Eol::Unix => "LF",
        Eol::Windows => "CRLF",
        Eol::Mac => "CR",
    }
}

fn default_load_options() -> Result<LoadOptions, String> {
    let default_code_page =
        CodePage::new(1252).map_err(|e| format!("failed to load cp1252 table: {e:?}"))?;
    Ok(LoadOptions {
        encoding: Encoding::Undecided,
        autodetect: true,
        default_code_page,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedDocument {
    pub text: String,
    pub encoding: String,
    pub eol: &'static str,
    pub exceptions: Vec<(usize, &'static str)>,
    pub lossless: bool,
}

pub fn decode_document_bytes(bytes: &[u8]) -> Result<DecodedDocument, String> {
    let options = default_load_options()?;
    let loaded = load(bytes, &options).map_err(|err| format!("{err:?}"))?;
    let encoding = encoding_label(loaded.format.mode, loaded.format.code_page);
    let eol = eol_label(loaded.format.eol);
    let exceptions = loaded
        .format
        .exceptions
        .into_iter()
        .map(|(offset, kind)| (offset, eol_label(Some(kind))))
        .collect();
    Ok(DecodedDocument {
        text: loaded.text,
        encoding,
        eol,
        exceptions,
        lossless: loaded.lossless,
    })
}

pub fn encode_document_text(
    text: &str,
    encoding: &str,
    eol: &str,
    exceptions: Vec<(usize, Eol)>,
) -> Result<Vec<u8>, String> {
    let (mode, code_page) = parse_encoding(encoding)?;
    let parsed_eol = parse_eol(eol)?;
    let normalized: Cow<'_, str> = if exceptions.is_empty() && text.contains('\r') {
        Cow::Owned(text.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        Cow::Borrowed(text)
    };
    let format = Format {
        mode,
        code_page,
        eol: Some(parsed_eol),
        exceptions,
    };
    encode(&normalized, &format).map_err(|err| format!("{err:?}"))
}

fn parse_exceptions_json(raw: Option<&str>) -> Result<Vec<(usize, Eol)>, String> {
    let Some(raw) = raw else {
        return Ok(Vec::new());
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let items: Vec<RawException> =
        serde_json::from_str(trimmed).map_err(|err| format!("invalid exceptions JSON: {err}"))?;
    let mut out = Vec::with_capacity(items.len());
    for RawException(offset, label) in items {
        out.push((offset, parse_eol(&label)?));
    }
    Ok(out)
}

fn byte_to_utf16_offset_table(text: &str) -> Vec<usize> {
    let mut table = vec![0usize; text.len() + 1];
    let mut utf16 = 0usize;
    for (idx, ch) in text.char_indices() {
        let ch_utf16 = ch.len_utf16();
        for slot in &mut table[idx..idx + ch.len_utf8()] {
            *slot = utf16;
        }
        utf16 += ch_utf16;
    }
    table[text.len()] = utf16;
    table
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RegexMatchSpan {
    pub utf16_start: usize,
    pub utf16_end: usize,
    pub byte_start: usize,
    pub byte_end: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegexSearchOutcome {
    pub matches: Vec<RegexMatchSpan>,
    pub truncated: bool,
}

pub fn regex_search(
    text: &str,
    pattern: &str,
    match_case: bool,
    dot_matches_newline: bool,
) -> Result<RegexSearchOutcome, String> {
    if pattern.is_empty() {
        return Ok(RegexSearchOutcome {
            matches: Vec::new(),
            truncated: false,
        });
    }
    let mut doc = SearchDocument::new(text);
    let flags = FindFlags {
        match_case,
        dot_matches_newline,
        empty_match: EmptyMatch::NotAfterMatch,
        allow_empty_at_start: true,
        ..FindFlags::default()
    };
    let utf16_table = byte_to_utf16_offset_table(text);
    let total = text.len() as isize;
    let mut cursor = 0isize;
    let mut out = Vec::new();
    let mut truncated = false;
    while cursor <= total {
        let Some(range) = doc
            .find(pattern, cursor, total, flags)
            .map_err(|err| format!("{err:?}"))?
        else {
            break;
        };
        if out.len() >= MAX_REGEX_MATCHES {
            truncated = true;
            break;
        }
        out.push(RegexMatchSpan {
            utf16_start: utf16_table[range.start],
            utf16_end: utf16_table[range.end],
            byte_start: range.start,
            byte_end: range.end,
        });
        if range.start == range.end {
            let next = text[range.end..]
                .chars()
                .next()
                .map(|c| range.end + c.len_utf8());
            match next {
                Some(n) => cursor = n as isize,
                None => break,
            }
        } else {
            cursor = range.end as isize;
        }
    }
    Ok(RegexSearchOutcome {
        matches: out,
        truncated,
    })
}

pub fn regex_replace_all(
    text: &str,
    pattern: &str,
    replacement: &str,
    match_case: bool,
    dot_matches_newline: bool,
) -> Result<(String, usize, bool), String> {
    if pattern.is_empty() {
        return Ok((text.to_owned(), 0, false));
    }
    let mut doc = SearchDocument::new(text);
    let flags = FindFlags {
        match_case,
        dot_matches_newline,
        empty_match: EmptyMatch::NotAfterMatch,
        allow_empty_at_start: true,
        ..FindFlags::default()
    };
    let mut cursor = 0isize;
    let mut count = 0usize;
    let mut truncated = false;
    loop {
        let total = doc.parts().len() as isize;
        if cursor > total {
            break;
        }
        let Some(range) = doc
            .find(pattern, cursor, total, flags)
            .map_err(|err| format!("{err:?}"))?
        else {
            break;
        };
        if count >= MAX_REGEX_MATCHES {
            truncated = true;
            break;
        }
        let formatted = doc
            .format_all(replacement)
            .map_err(|err| format!("{err:?}"))?;
        let inserted_len = formatted.len();
        doc.replace(range.clone(), &formatted, EditSource::User)
            .map_err(|err| format!("{err:?}"))?;
        count += 1;
        let next_pos = range.start + inserted_len;
        if range.is_empty() && inserted_len == 0 {
            let after = doc.parts().slices(next_pos..doc.parts().len());
            let advance = after
                .0
                .chars()
                .next()
                .or_else(|| after.1.chars().next())
                .map(|c| c.len_utf8());
            match advance {
                Some(step) => cursor = (next_pos + step) as isize,
                None => break,
            }
        } else {
            cursor = next_pos as isize;
        }
    }
    Ok((doc.text().to_owned(), count, truncated))
}

pub fn transform_lines(text: &str, op: &str) -> Result<String, String> {
    let ends_with_newline = text.ends_with('\n');
    let body = text.strip_suffix('\n').unwrap_or(text);
    let lines: Vec<&str> = if body.is_empty() && !ends_with_newline {
        Vec::new()
    } else {
        body.split('\n').collect()
    };

    let reassembled: Vec<String> = match op {
        "sort_asc" | "sort_desc" | "sort_ci_asc" => {
            let (kind, desc) = match op {
                "sort_desc" => (SortKind::Lexicographic, true),
                "sort_ci_asc" => (SortKind::LexicographicIgnoreCase, false),
                _ => (SortKind::Lexicographic, false),
            };
            let order = sort_order(&lines, kind, desc, Columns::default())
                .map_err(|err| format!("sort error at line {}", err.0 + 1))?;
            order.into_iter().map(|idx| lines[idx].to_owned()).collect()
        }
        "trim_trailing" => lines
            .into_iter()
            .map(|line| line.trim_end_matches([' ', '\t', '\r']).to_owned())
            .collect(),
        "dedup_consecutive" => {
            let mut out = Vec::with_capacity(lines.len());
            for line in lines {
                if out.last().map(String::as_str) != Some(line) {
                    out.push(line.to_owned());
                }
            }
            out
        }
        "remove_empty" => lines
            .into_iter()
            .filter(|line| !line.trim().is_empty())
            .map(ToOwned::to_owned)
            .collect(),
        other => return Err(format!("unknown line transform: {other}")),
    };

    let mut joined = reassembled.join("\n");
    if ends_with_newline && !reassembled.is_empty() {
        joined.push('\n');
    }
    Ok(joined)
}

/// # Safety
/// `ptr` must either be null or have been returned by a `tessera_ios_*_json` function in this crate and not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tessera_ios_string_free(ptr: *mut c_char) {
    if !ptr.is_null() {
        // SAFETY: `ptr` was allocated via `CString::into_raw` by this crate and is freed once.
        unsafe {
            drop(CString::from_raw(ptr));
        }
    }
}

/// # Safety
/// `ptr` and `len` must match a previous non-null allocation returned by `tessera_ios_encode` and not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tessera_ios_bytes_free(ptr: *mut u8, len: usize) {
    if !ptr.is_null() && len > 0 {
        // SAFETY: `ptr` and `len` came from `Box::into_raw(Vec::into_boxed_slice)` in `tessera_ios_encode`.
        unsafe {
            drop(Box::from_raw(std::ptr::slice_from_raw_parts_mut(ptr, len)));
        }
    }
}

/// # Safety
/// When `len > 0`, `bytes` must point to `len` readable bytes for the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tessera_ios_decode_json(bytes: *const u8, len: usize) -> *mut c_char {
    let result = catch_unwind(AssertUnwindSafe(|| {
        if len > 0 && bytes.is_null() {
            return DecodeResponse {
                ok: false,
                text: None,
                encoding: None,
                eol: None,
                exceptions: Vec::new(),
                lossless: None,
                error: Some("null input buffer".to_owned()),
            };
        }
        let raw = if len == 0 {
            &[]
        } else {
            // SAFETY: Caller passes a readable buffer of `len` bytes for the duration of this call.
            unsafe { slice::from_raw_parts(bytes, len) }
        };
        match decode_document_bytes(raw) {
            Ok(doc) => DecodeResponse {
                ok: true,
                text: Some(doc.text),
                encoding: Some(doc.encoding),
                eol: Some(doc.eol),
                exceptions: doc.exceptions,
                lossless: Some(doc.lossless),
                error: None,
            },
            Err(error) => DecodeResponse {
                ok: false,
                text: None,
                encoding: None,
                eol: None,
                exceptions: Vec::new(),
                lossless: None,
                error: Some(error),
            },
        }
    }));

    match result {
        Ok(resp) => to_c_json(&resp),
        Err(_) => to_c_json(&DecodeResponse {
            ok: false,
            text: None,
            encoding: None,
            eol: None,
            exceptions: Vec::new(),
            lossless: None,
            error: Some("internal decode panic".to_owned()),
        }),
    }
}

/// # Safety
/// When `text_len > 0`, `text_bytes` must point to `text_len` readable UTF-8 bytes;
/// `encoding` and `eol` must be valid NUL-terminated UTF-8 strings; `exceptions_json` must be
/// null or a valid NUL-terminated JSON string; `out_len` must be null or writable `usize` storage.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tessera_ios_encode(
    text_bytes: *const u8,
    text_len: usize,
    encoding: *const c_char,
    eol: *const c_char,
    exceptions_json: *const c_char,
    out_len: *mut usize,
) -> *mut u8 {
    let result = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Caller guarantees `text_bytes` covers `text_len` readable bytes for this call.
        let text = unsafe { bytes_to_str(text_bytes, text_len) }?;
        let encoding = cstr_to_str(encoding)?;
        let eol = cstr_to_str(eol)?;
        let exceptions_raw = if exceptions_json.is_null() {
            None
        } else {
            Some(cstr_to_str(exceptions_json)?)
        };
        let exceptions = parse_exceptions_json(exceptions_raw)?;
        encode_document_text(text, encoding, eol, exceptions)
    }));

    if let Some(out) = (!out_len.is_null()).then_some(out_len) {
        match result {
            Ok(Ok(bytes)) => {
                let len = bytes.len();
                let mut boxed = bytes.into_boxed_slice();
                let ptr = boxed.as_mut_ptr();
                std::mem::forget(boxed);
                // SAFETY: `out_len` was checked non-null and is caller-owned writable storage.
                unsafe {
                    *out = len;
                }
                return ptr;
            }
            _ => {
                // SAFETY: `out_len` was checked non-null and is caller-owned writable storage.
                unsafe {
                    *out = 0;
                }
            }
        }
    }
    std::ptr::null_mut()
}

/// # Safety
/// `text_bytes`/`text_len` and `pattern_bytes`/`pattern_len` must point to readable UTF-8 bytes
/// when non-empty.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tessera_ios_regex_search_json(
    text_bytes: *const u8,
    text_len: usize,
    pattern_bytes: *const u8,
    pattern_len: usize,
    match_case: bool,
    dot_matches_newline: bool,
) -> *mut c_char {
    let result = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Caller guarantees both slices are readable for this call.
        let (Ok(text), Ok(pattern)) = (unsafe {
            (
                bytes_to_str(text_bytes, text_len),
                bytes_to_str(pattern_bytes, pattern_len),
            )
        }) else {
            return SearchResponse {
                ok: false,
                matches: Vec::new(),
                truncated: false,
                error: Some("invalid UTF-8 buffer".to_owned()),
            };
        };
        match regex_search(text, pattern, match_case, dot_matches_newline) {
            Ok(outcome) => SearchResponse {
                ok: true,
                matches: outcome
                    .matches
                    .into_iter()
                    .map(|span| MatchRange {
                        utf16_start: span.utf16_start,
                        utf16_end: span.utf16_end,
                        byte_start: span.byte_start,
                        byte_end: span.byte_end,
                    })
                    .collect(),
                truncated: outcome.truncated,
                error: None,
            },
            Err(error) => SearchResponse {
                ok: false,
                matches: Vec::new(),
                truncated: false,
                error: Some(error),
            },
        }
    }));

    match result {
        Ok(resp) => to_c_json(&resp),
        Err(_) => to_c_json(&SearchResponse {
            ok: false,
            matches: Vec::new(),
            truncated: false,
            error: Some("internal regex search panic".to_owned()),
        }),
    }
}

/// # Safety
/// `text_bytes`/`text_len`, `pattern_bytes`/`pattern_len`, and `replacement_bytes`/`replacement_len`
/// must point to readable UTF-8 bytes when non-empty.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tessera_ios_regex_replace_json(
    text_bytes: *const u8,
    text_len: usize,
    pattern_bytes: *const u8,
    pattern_len: usize,
    replacement_bytes: *const u8,
    replacement_len: usize,
    match_case: bool,
    dot_matches_newline: bool,
) -> *mut c_char {
    let result = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Caller guarantees all three slices are readable for this call.
        let (Ok(text), Ok(pattern), Ok(replacement)) = (unsafe {
            (
                bytes_to_str(text_bytes, text_len),
                bytes_to_str(pattern_bytes, pattern_len),
                bytes_to_str(replacement_bytes, replacement_len),
            )
        }) else {
            return ReplaceResponse {
                ok: false,
                text: None,
                count: 0,
                truncated: false,
                error: Some("invalid UTF-8 buffer".to_owned()),
            };
        };
        match regex_replace_all(text, pattern, replacement, match_case, dot_matches_newline) {
            Ok((updated, count, truncated)) => ReplaceResponse {
                ok: true,
                text: Some(updated),
                count,
                truncated,
                error: None,
            },
            Err(error) => ReplaceResponse {
                ok: false,
                text: None,
                count: 0,
                truncated: false,
                error: Some(error),
            },
        }
    }));

    match result {
        Ok(resp) => to_c_json(&resp),
        Err(_) => to_c_json(&ReplaceResponse {
            ok: false,
            text: None,
            count: 0,
            truncated: false,
            error: Some("internal regex replace panic".to_owned()),
        }),
    }
}

/// # Safety
/// When `text_len > 0`, `text_bytes` must point to readable UTF-8 bytes; `op` must be a valid
/// NUL-terminated UTF-8 string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tessera_ios_transform_lines_json(
    text_bytes: *const u8,
    text_len: usize,
    op: *const c_char,
) -> *mut c_char {
    let result = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Caller guarantees `text_bytes` covers `text_len` bytes for this call.
        let (Ok(text), Ok(op)) = (
            unsafe { bytes_to_str(text_bytes, text_len) },
            cstr_to_str(op),
        ) else {
            return TransformResponse {
                ok: false,
                text: None,
                error: Some("invalid string pointer or UTF-8".to_owned()),
            };
        };
        match transform_lines(text, op) {
            Ok(updated) => TransformResponse {
                ok: true,
                text: Some(updated),
                error: None,
            },
            Err(error) => TransformResponse {
                ok: false,
                text: None,
                error: Some(error),
            },
        }
    }));

    match result {
        Ok(resp) => to_c_json(&resp),
        Err(_) => to_c_json(&TransformResponse {
            ok: false,
            text: None,
            error: Some("internal transform panic".to_owned()),
        }),
    }
}

/// # Safety
/// When `text_len > 0`, `text_bytes` must point to readable UTF-8 bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tessera_ios_text_stats_json(
    text_bytes: *const u8,
    text_len: usize,
) -> *mut c_char {
    let result = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Caller guarantees `text_bytes` covers `text_len` bytes for this call.
        let text = unsafe { bytes_to_str(text_bytes, text_len) }.unwrap_or("");
        let lines = if text.is_empty() {
            1
        } else {
            text.as_bytes().iter().filter(|&&b| b == b'\n').count() + 1
        };
        StatsResponse {
            lines,
            words: text.split_whitespace().count(),
            chars: text.chars().count(),
            bytes: text.len(),
        }
    }));

    match result {
        Ok(stats) => to_c_json(&stats),
        Err(_) => to_c_json(&StatsResponse {
            lines: 1,
            words: 0,
            chars: 0,
            bytes: 0,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boost_regex_search_and_replace_captures_unicode_and_preserves_nul() {
        let outcome = regex_search("café 42 foo\0 99", r"([0-9]+)", true, false).expect("search");
        assert!(!outcome.truncated);
        assert_eq!(outcome.matches.len(), 2);
        assert_eq!(
            outcome.matches[0],
            RegexMatchSpan {
                utf16_start: 5,
                utf16_end: 7,
                byte_start: 6,
                byte_end: 8,
            }
        );

        let (replaced, count, truncated_replace) =
            regex_replace_all("a=1\0b=2", r"([a-z])=([0-9])", r"$1:$2", true, false)
                .expect("replace");
        assert!(!truncated_replace);
        assert_eq!(count, 2);
        assert_eq!(replaced, "a:1\0b:2");
    }

    #[test]
    fn mixed_eol_and_embedded_nul_survive_ffi_round_trip() {
        let raw = b"\xEF\xBB\xBFalpha\0one\r\nbeta\ngamma\r";
        // SAFETY: `raw` is valid for `raw.len()` bytes; pointer freed via `tessera_ios_string_free`.
        let c_json = unsafe { tessera_ios_decode_json(raw.as_ptr(), raw.len()) };
        assert!(!c_json.is_null());
        // SAFETY: `c_json` was allocated cleanly by `tessera_ios_decode_json`.
        let json_str = unsafe { CStr::from_ptr(c_json) }
            .to_str()
            .expect("valid json utf8")
            .to_owned();
        // SAFETY: `c_json` is freed once here.
        unsafe { tessera_ios_string_free(c_json) };

        let parsed: serde_json::Value = serde_json::from_str(&json_str).expect("decode json");
        assert_eq!(parsed["ok"], true);
        let text = parsed["text"].as_str().expect("text");
        assert_eq!(text, "alpha\0one\nbeta\ngamma\n");
        let encoding = CString::new(parsed["encoding"].as_str().expect("enc")).expect("cstr");
        let eol = CString::new(parsed["eol"].as_str().expect("eol")).expect("cstr");
        let exceptions_json =
            CString::new(serde_json::to_string(&parsed["exceptions"]).expect("exc")).expect("cstr");
        let mut out_len = 0usize;
        // SAFETY: valid UTF-8 byte buffer, NUL-terminated C strings, and writable `out_len`.
        let out_ptr = unsafe {
            tessera_ios_encode(
                text.as_ptr(),
                text.len(),
                encoding.as_ptr(),
                eol.as_ptr(),
                exceptions_json.as_ptr(),
                &mut out_len,
            )
        };
        assert!(!out_ptr.is_null());
        // SAFETY: `out_ptr` is valid for `out_len` bytes until freed below.
        let round_tripped = unsafe { slice::from_raw_parts(out_ptr, out_len) }.to_vec();
        // SAFETY: `out_ptr`/`out_len` freed once here.
        unsafe { tessera_ios_bytes_free(out_ptr, out_len) };
        assert_eq!(round_tripped, raw);
    }

    #[test]
    fn line_transforms_sort_trim_dedup_and_strip_blank() {
        assert_eq!(
            transform_lines("b  \na\t\na\n\n", "trim_trailing").expect("trim"),
            "b\na\na\n\n"
        );
        assert_eq!(
            transform_lines("c\na\nb\n", "sort_asc").expect("sort"),
            "a\nb\nc\n"
        );
        assert_eq!(
            transform_lines("a\na\nb\n", "dedup_consecutive").expect("dedup"),
            "a\nb\n"
        );
        assert_eq!(
            transform_lines("a\n\n  \nb\n", "remove_empty").expect("remove"),
            "a\nb\n"
        );
    }
}
