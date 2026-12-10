//! Panic-safe C ABI exposing Notepad++-compatible encoding detection/conversion (`npp_core`),
//! Boost regular-expression search & replace (`npp_regex`), and line operations for the native
//! SwiftUI `TesseraIOS` iOS/iPadOS application. Never depends on Zed or GPUI.

use std::ffi::{CStr, CString, c_char};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::slice;

use npp_core::codepage::CodePage;
use npp_core::doc::{Encoding, Eol, Format, LoadOptions, UniMode, encode, load};
use npp_core::sort::{Columns, SortKind, sort_order};
use npp_regex::{EditSource, EmptyMatch, FindFlags, SearchDocument};
use serde::Serialize;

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
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

#[derive(Serialize)]
struct ReplaceResponse {
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    count: usize,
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

fn to_c_json<T: Serialize>(value: &T) -> *mut c_char {
    let Ok(mut json) = serde_json::to_string(value) else {
        return std::ptr::null_mut();
    };
    json.retain(|ch| ch != '\0');
    match CString::new(json) {
        Ok(cstr) => cstr.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

fn cstr_to_str<'a>(ptr: *const c_char) -> Result<&'a str, &'static str> {
    if ptr.is_null() {
        return Err("null string pointer");
    }
    // SAFETY: Caller passes a valid NUL-terminated C string for the duration of the FFI call.
    let cstr = unsafe { CStr::from_ptr(ptr) };
    cstr.to_str().map_err(|_| "invalid UTF-8 string")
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

pub fn decode_document_bytes(bytes: &[u8]) -> Result<(String, String, &'static str, bool), String> {
    let options = default_load_options()?;
    let loaded = load(bytes, &options).map_err(|err| format!("{err:?}"))?;
    let encoding = encoding_label(loaded.format.mode, loaded.format.code_page);
    let eol = eol_label(loaded.format.eol);
    Ok((loaded.text, encoding, eol, loaded.lossless))
}

pub fn encode_document_text(text: &str, encoding: &str, eol: &str) -> Result<Vec<u8>, String> {
    let (mode, code_page) = parse_encoding(encoding)?;
    let parsed_eol = parse_eol(eol)?;
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let format = Format {
        mode,
        code_page,
        eol: Some(parsed_eol),
        exceptions: Vec::new(),
    };
    encode(&normalized, &format).map_err(|err| format!("{err:?}"))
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

pub fn regex_search(
    text: &str,
    pattern: &str,
    match_case: bool,
    dot_matches_newline: bool,
) -> Result<Vec<(usize, usize, usize, usize)>, String> {
    if pattern.is_empty() {
        return Ok(Vec::new());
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
    while cursor <= total && out.len() < MAX_REGEX_MATCHES {
        let Some(range) = doc
            .find(pattern, cursor, total, flags)
            .map_err(|err| format!("{err:?}"))?
        else {
            break;
        };
        out.push((
            utf16_table[range.start],
            utf16_table[range.end],
            range.start,
            range.end,
        ));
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
    Ok(out)
}

pub fn regex_replace_all(
    text: &str,
    pattern: &str,
    replacement: &str,
    match_case: bool,
    dot_matches_newline: bool,
) -> Result<(String, usize), String> {
    if pattern.is_empty() {
        return Ok((text.to_owned(), 0));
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
    while count < MAX_REGEX_MATCHES {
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
    Ok((doc.text().to_owned(), count))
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
            Ok((text, encoding, eol, lossless)) => DecodeResponse {
                ok: true,
                text: Some(text),
                encoding: Some(encoding),
                eol: Some(eol),
                lossless: Some(lossless),
                error: None,
            },
            Err(error) => DecodeResponse {
                ok: false,
                text: None,
                encoding: None,
                eol: None,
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
            lossless: None,
            error: Some("internal decode panic".to_owned()),
        }),
    }
}

/// # Safety
/// `text`, `encoding`, and `eol` must be valid NUL-terminated UTF-8 strings; `out_len` must be null or point to writable `usize` storage.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tessera_ios_encode(
    text: *const c_char,
    encoding: *const c_char,
    eol: *const c_char,
    out_len: *mut usize,
) -> *mut u8 {
    let result = catch_unwind(AssertUnwindSafe(|| {
        let text = cstr_to_str(text)?;
        let encoding = cstr_to_str(encoding)?;
        let eol = cstr_to_str(eol)?;
        encode_document_text(text, encoding, eol)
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
/// `text` and `pattern` must be valid NUL-terminated UTF-8 strings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tessera_ios_regex_search_json(
    text: *const c_char,
    pattern: *const c_char,
    match_case: bool,
    dot_matches_newline: bool,
) -> *mut c_char {
    let result = catch_unwind(AssertUnwindSafe(|| {
        let text = match cstr_to_str(text) {
            Ok(s) => s,
            Err(e) => {
                return SearchResponse {
                    ok: false,
                    matches: Vec::new(),
                    error: Some(e.to_owned()),
                };
            }
        };
        let pattern = match cstr_to_str(pattern) {
            Ok(s) => s,
            Err(e) => {
                return SearchResponse {
                    ok: false,
                    matches: Vec::new(),
                    error: Some(e.to_owned()),
                };
            }
        };
        match regex_search(text, pattern, match_case, dot_matches_newline) {
            Ok(ranges) => SearchResponse {
                ok: true,
                matches: ranges
                    .into_iter()
                    .map(
                        |(utf16_start, utf16_end, byte_start, byte_end)| MatchRange {
                            utf16_start,
                            utf16_end,
                            byte_start,
                            byte_end,
                        },
                    )
                    .collect(),
                error: None,
            },
            Err(error) => SearchResponse {
                ok: false,
                matches: Vec::new(),
                error: Some(error),
            },
        }
    }));

    match result {
        Ok(resp) => to_c_json(&resp),
        Err(_) => to_c_json(&SearchResponse {
            ok: false,
            matches: Vec::new(),
            error: Some("internal regex search panic".to_owned()),
        }),
    }
}

/// # Safety
/// `text`, `pattern`, and `replacement` must be valid NUL-terminated UTF-8 strings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tessera_ios_regex_replace_json(
    text: *const c_char,
    pattern: *const c_char,
    replacement: *const c_char,
    match_case: bool,
    dot_matches_newline: bool,
) -> *mut c_char {
    let result = catch_unwind(AssertUnwindSafe(|| {
        let (Ok(text), Ok(pattern), Ok(replacement)) = (
            cstr_to_str(text),
            cstr_to_str(pattern),
            cstr_to_str(replacement),
        ) else {
            return ReplaceResponse {
                ok: false,
                text: None,
                count: 0,
                error: Some("invalid string pointer or UTF-8".to_owned()),
            };
        };
        match regex_replace_all(text, pattern, replacement, match_case, dot_matches_newline) {
            Ok((updated, count)) => ReplaceResponse {
                ok: true,
                text: Some(updated),
                count,
                error: None,
            },
            Err(error) => ReplaceResponse {
                ok: false,
                text: None,
                count: 0,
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
            error: Some("internal regex replace panic".to_owned()),
        }),
    }
}

/// # Safety
/// `text` and `op` must be valid NUL-terminated UTF-8 strings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tessera_ios_transform_lines_json(
    text: *const c_char,
    op: *const c_char,
) -> *mut c_char {
    let result = catch_unwind(AssertUnwindSafe(|| {
        let (Ok(text), Ok(op)) = (cstr_to_str(text), cstr_to_str(op)) else {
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
/// `text` must be null or a valid NUL-terminated UTF-8 string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tessera_ios_text_stats_json(text: *const c_char) -> *mut c_char {
    let result = catch_unwind(AssertUnwindSafe(|| {
        let text = cstr_to_str(text).unwrap_or("");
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
    fn boost_regex_search_and_replace_captures_unicode() {
        let matches = regex_search("café 42 foo 99", r"([0-9]+)", true, false).expect("search");
        assert_eq!(matches.len(), 2);
        assert_eq!(matches[0], (5, 7, 6, 8));

        let (replaced, count) =
            regex_replace_all("a=1 b=2", r"([a-z])=([0-9])", r"$1:$2", true, false)
                .expect("replace");
        assert_eq!(count, 2);
        assert_eq!(replaced, "a:1 b:2");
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
