//! Panic-safe, length-delimited C ABI exposing Notepad++-compatible encoding detection/conversion
//! (`npp_core`), Boost regular-expression search & replace (`npp_core::search::Searcher`), line
//! operations, mixed-EOL reconciliation, and bound atomic file I/O (`safe_save`) for the native
//! SwiftUI `TesseraIOS` iOS/iPadOS application. Never depends on Zed or GPUI.

use std::borrow::Cow;
use std::ffi::{CStr, CString, c_char};
use std::ops::Range;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::slice;

use npp_core::codepage::CodePage;
use npp_core::doc::{
    Applied, Encoding, Eol, Format, LoadOptions, UniMode, bom_mode, determine_encoding, encode,
    load, view,
};
use npp_core::search::{
    Error as SearchError, Mode as SearchMode, Options as SearchOptions, Searcher,
};
use npp_core::sort::{Columns, SortKind, sort_order};
use safe_save::{
    FileBinding, SaveError, read_bound_at_most, write_atomically,
    write_atomically_checking_revision,
};
use serde::{Deserialize, Serialize};

const MAX_REGEX_MATCHES: usize = 10_000;
const MAX_IOS_DOCUMENT_BYTES: u64 = 16 * 1024 * 1024;
const MAX_IOS_REPLACE_BYTES: usize = 32 * 1024 * 1024;
const MAX_IOS_SORT_LINES: usize = 200_000;
const MAX_IOS_LINE_BREAKS: usize = 500_000;
const MAX_IOS_EOL_EXCEPTIONS: usize = 200_000;

/// Opaque handle holding `safe_save::FileBinding` for a document opened or saved from iOS.
pub struct TesseraBoundFile(FileBinding);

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
struct WriteResponse {
    ok: bool,
    lossy_encoding: bool,
    directory_not_writable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

#[derive(Serialize)]
struct ReconcileResponse<'a> {
    ok: bool,
    exceptions: Vec<(usize, &'a str)>,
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
struct ReplaceResponse<'a> {
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    exceptions: Vec<(usize, &'a str)>,
    count: usize,
    truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

#[derive(Serialize)]
struct TransformResponse<'a> {
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    exceptions: Vec<(usize, &'a str)>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

#[derive(Serialize)]
struct RangeEditResponse<'a> {
    ok: bool,
    widen_before: usize,
    widen_after: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    exceptions: Vec<(usize, &'a str)>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct MultiRangeSegmentJson<'a> {
    byte_start: usize,
    byte_end: usize,
    text: String,
    local_exceptions: Vec<(usize, &'a str)>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct MultiRangeEditResponse<'a> {
    ok: bool,
    segments: Vec<MultiRangeSegmentJson<'a>>,
    exceptions: Vec<(usize, &'a str)>,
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
        return if cp.number() == 1252 {
            "Windows-1252".to_owned()
        } else {
            format!("cp{}", cp.number())
        };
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

fn ensure_raw_line_breaks_within_ios_limit(bytes: &[u8]) -> Result<(), String> {
    let too_many = || {
        Err(format!(
            "document exceeds the {MAX_IOS_LINE_BREAKS} line break iOS memory limit"
        ))
    };
    let mut breaks = 0usize;
    let wide = match bom_mode(bytes) {
        UniMode::Utf16Be => Some((&bytes[2..], true)),
        UniMode::Utf16Le => Some((&bytes[2..], false)),
        UniMode::Utf8 => None,
        _ => match determine_encoding(&bytes[..bytes.len().min(65_536)]) {
            UniMode::Utf16LeNoBom => Some((bytes, false)),
            _ => None,
        },
    };
    if let Some((slice, big_endian)) = wide {
        let mut units = slice.as_chunks::<2>().0.iter().map(|&pair| {
            if big_endian {
                u16::from_be_bytes(pair)
            } else {
                u16::from_le_bytes(pair)
            }
        });
        let mut pending = units.next();
        while let Some(unit) = pending {
            if unit == 0x000D {
                let next = units.next();
                pending = if next == Some(0x000A) {
                    units.next()
                } else {
                    next
                };
                breaks += 1;
            } else {
                if unit == 0x000A {
                    breaks += 1;
                }
                pending = units.next();
            }
            if breaks > MAX_IOS_LINE_BREAKS {
                return too_many();
            }
        }
    } else {
        let mut i = 0usize;
        while i < bytes.len() {
            match bytes[i] {
                b'\r' => {
                    if bytes.get(i + 1) == Some(&b'\n') {
                        i += 2;
                    } else {
                        i += 1;
                    }
                    breaks += 1;
                }
                b'\n' => {
                    i += 1;
                    breaks += 1;
                }
                _ => i += 1,
            }
            if breaks > MAX_IOS_LINE_BREAKS {
                return too_many();
            }
        }
    }
    Ok(())
}

fn ensure_exceptions_within_ios_limit(count: usize) -> Result<(), String> {
    if count > MAX_IOS_EOL_EXCEPTIONS {
        return Err(format!(
            "document exceeds the {MAX_IOS_EOL_EXCEPTIONS} mixed line-ending iOS memory limit ({count})"
        ));
    }
    Ok(())
}

fn ensure_text_and_exceptions_within_ios_limit(
    text: &str,
    exceptions_len: usize,
) -> Result<(), String> {
    ensure_exceptions_within_ios_limit(exceptions_len)?;
    let mut breaks = 0usize;
    for &b in text.as_bytes() {
        if b == b'\n' {
            breaks += 1;
            if breaks > MAX_IOS_LINE_BREAKS {
                return Err(format!(
                    "document exceeds the {MAX_IOS_LINE_BREAKS} line break iOS memory limit"
                ));
            }
        }
    }
    Ok(())
}

pub fn decode_document_bytes(bytes: &[u8]) -> Result<DecodedDocument, String> {
    ensure_raw_line_breaks_within_ios_limit(bytes)?;
    let options = default_load_options()?;
    let loaded = load(bytes, &options).map_err(|err| format!("{err:?}"))?;
    ensure_exceptions_within_ios_limit(loaded.format.exceptions.len())?;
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
    ensure_exceptions_within_ios_limit(items.len())?;
    let mut out = Vec::with_capacity(items.len());
    for RawException(offset, label) in items {
        out.push((offset, parse_eol(&label)?));
    }
    Ok(out)
}

/// Updates mixed-EOL `exceptions` across an ordinary text edit from `old_text` to `new_text` so
/// untouched line breaks retain their original `\r\n`/`\n`/`\r` endings on save.
pub fn reconcile_eol_exceptions(
    old_text: &str,
    new_text: &str,
    exceptions: &[(usize, Eol)],
) -> Vec<(usize, Eol)> {
    if exceptions.is_empty() || old_text == new_text {
        return exceptions.to_vec();
    }
    let old_bytes = old_text.as_bytes();
    let new_bytes = new_text.as_bytes();
    let mut prefix = old_bytes
        .iter()
        .zip(new_bytes.iter())
        .take_while(|(a, b)| a == b)
        .count();
    while prefix > 0 && (!old_text.is_char_boundary(prefix) || !new_text.is_char_boundary(prefix)) {
        prefix -= 1;
    }

    let max_suffix = (old_bytes.len() - prefix).min(new_bytes.len() - prefix);
    let mut suffix = old_bytes[prefix..]
        .iter()
        .rev()
        .zip(new_bytes[prefix..].iter().rev())
        .take(max_suffix)
        .take_while(|(a, b)| a == b)
        .count();
    while suffix > 0
        && (!old_text.is_char_boundary(old_text.len() - suffix)
            || !new_text.is_char_boundary(new_text.len() - suffix))
    {
        suffix -= 1;
    }

    let edit_range = prefix..(old_text.len() - suffix);
    let replacement = new_text[prefix..(new_text.len() - suffix)].to_owned();
    Applied::of_edits(vec![(edit_range, replacement)], exceptions).exceptions
}

fn reopen_fidelity_warning(
    mode: UniMode,
    code_page: Option<CodePage>,
    encoding: &str,
    expected_text: &str,
    exceptions_empty: bool,
    encoded: &[u8],
) -> Result<Option<String>, String> {
    if encoded.is_empty()
        || (code_page.is_none()
            && matches!(mode, UniMode::Utf8 | UniMode::Utf16Le | UniMode::Utf16Be))
    {
        return Ok(None);
    }
    if matches!(mode, UniMode::Utf16LeNoBom | UniMode::Utf16BeNoBom)
        && determine_encoding(encoded) != mode
    {
        let bom_target = match mode {
            UniMode::Utf16LeNoBom => "UTF-16 LE",
            UniMode::Utf16BeNoBom => "UTF-16 BE",
            _ => "UTF-16",
        };
        return Ok(Some(format!(
            "Saving in {encoding} cannot be autodetected when reopened without a BOM. Add a BOM ({bom_target}) or convert to UTF-8 to keep the file reopenable."
        )));
    }
    let options = default_load_options()?;
    let reopened = load(encoded, &options).map_err(|err| format!("{err:?}"))?;
    let expected_normalized: Cow<'_, str> = if exceptions_empty && expected_text.contains('\r') {
        Cow::Owned(expected_text.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        Cow::Borrowed(expected_text)
    };
    if !reopened.lossless || reopened.text != expected_normalized.as_ref() {
        let detected = encoding_label(reopened.format.mode, reopened.format.code_page);
        return Ok(Some(format!(
            "Saving in {encoding} would reopen as {detected} with different text on iOS. Convert to UTF-8 (or UTF-8 BOM) to preserve exact text."
        )));
    }
    Ok(None)
}

/// Checks whether `text` encodes losslessly in `encoding`, returning `Some(message)` when characters
/// would be converted into replacement/fallback bytes.
pub fn check_encode_lossless(text: &str, encoding: &str) -> Result<Option<String>, String> {
    let (_, code_page) = parse_encoding(encoding)?;
    let Some(cp) = code_page else {
        return Ok(None);
    };
    let normalized: Cow<'_, str> = if text.contains('\r') {
        Cow::Owned(text.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        Cow::Borrowed(text)
    };
    let encoded = cp.encode(&normalized);
    if cp.decode(&encoded) == normalized {
        return Ok(None);
    }
    let mut buf = [0u8; 4];
    let mut unrepresentable = 0usize;
    let mut first_char: Option<char> = None;
    for ch in normalized.chars() {
        let slice: &str = ch.encode_utf8(&mut buf);
        if cp.decode(&cp.encode(slice)) != slice {
            unrepresentable += 1;
            if first_char.is_none() {
                first_char = Some(ch);
            }
        }
    }
    let count = unrepresentable.max(1);
    let first_hex = u32::from(first_char.unwrap_or('\u{FFFD}'));
    Ok(Some(format!(
        "{count} character(s) (first: U+{first_hex:04X}) cannot be represented in {encoding} and would be lost."
    )))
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegexReplaceOutcome {
    pub text: String,
    pub exceptions: Vec<(usize, Eol)>,
    pub count: usize,
    pub truncated: bool,
}

fn search_options(match_case: bool, dot_matches_newline: bool) -> SearchOptions {
    SearchOptions {
        mode: SearchMode::Regex,
        match_case,
        dot_matches_newline,
        ..SearchOptions::default()
    }
}

fn build_view_format(eol: &str, exceptions: &[(usize, Eol)]) -> Result<Format, String> {
    Ok(Format {
        mode: UniMode::Utf8NoBom,
        code_page: None,
        eol: Some(parse_eol(eol)?),
        exceptions: exceptions.to_vec(),
    })
}

fn parse_eol_and_exceptions(
    eol: *const c_char,
    exceptions_json: *const c_char,
) -> Result<(String, Vec<(usize, Eol)>), String> {
    let eol_label_str = if eol.is_null() {
        "LF"
    } else {
        cstr_to_str(eol)?
    };
    let exceptions_raw = if exceptions_json.is_null() {
        None
    } else {
        Some(cstr_to_str(exceptions_json)?)
    };
    Ok((
        eol_label_str.to_owned(),
        parse_exceptions_json(exceptions_raw)?,
    ))
}

fn format_exceptions(exceptions: Vec<(usize, Eol)>) -> Vec<(usize, &'static str)> {
    exceptions
        .into_iter()
        .map(|(offset, kind)| (offset, eol_label(Some(kind))))
        .collect()
}

pub fn regex_search(
    text: &str,
    pattern: &str,
    match_case: bool,
    dot_matches_newline: bool,
    eol: &str,
    exceptions: &[(usize, Eol)],
) -> Result<RegexSearchOutcome, String> {
    if pattern.is_empty() {
        return Ok(RegexSearchOutcome {
            matches: Vec::new(),
            truncated: false,
        });
    }
    let format = build_view_format(eol, exceptions)?;
    let doc_view = view(text, &format).map_err(|err| format!("{err:?}"))?;
    let mut searcher = Searcher::new(doc_view.text());
    let (ranges, truncated) = searcher
        .find_up_to(
            pattern,
            &search_options(match_case, dot_matches_newline),
            0..0,
            MAX_REGEX_MATCHES,
        )
        .map_err(|err| err.to_string())?;
    let lf_spans: Vec<(usize, usize)> = ranges
        .into_iter()
        .map(|view_range| {
            (
                doc_view.to_lf(view_range.start),
                doc_view.to_lf(view_range.end),
            )
        })
        .collect();
    let mut endpoints = Vec::with_capacity(lf_spans.len() * 2);
    for &(byte_start, byte_end) in &lf_spans {
        endpoints.push(byte_start);
        endpoints.push(byte_end);
    }
    endpoints.sort_unstable();
    endpoints.dedup();

    let mut utf16_by_endpoint = Vec::with_capacity(endpoints.len());
    let mut cursor_byte = 0usize;
    let mut cursor_utf16 = 0usize;
    for &target in &endpoints {
        cursor_utf16 += text[cursor_byte..target]
            .chars()
            .map(char::len_utf16)
            .sum::<usize>();
        cursor_byte = target;
        utf16_by_endpoint.push(cursor_utf16);
    }

    let mut matches = Vec::with_capacity(lf_spans.len());
    for (byte_start, byte_end) in lf_spans {
        let start_idx = endpoints.binary_search(&byte_start).unwrap_or(0);
        let end_idx = endpoints.binary_search(&byte_end).unwrap_or(0);
        matches.push(RegexMatchSpan {
            utf16_start: utf16_by_endpoint[start_idx],
            utf16_end: utf16_by_endpoint[end_idx],
            byte_start,
            byte_end,
        });
    }
    Ok(RegexSearchOutcome { matches, truncated })
}

#[expect(clippy::too_many_arguments)]
pub fn regex_replace_all(
    text: &str,
    pattern: &str,
    replacement: &str,
    match_case: bool,
    dot_matches_newline: bool,
    encoding: &str,
    eol: &str,
    exceptions: &[(usize, Eol)],
) -> Result<RegexReplaceOutcome, String> {
    if pattern.is_empty() {
        return Ok(RegexReplaceOutcome {
            text: text.to_owned(),
            exceptions: exceptions.to_vec(),
            count: 0,
            truncated: false,
        });
    }
    let format = build_view_format(eol, exceptions)?;
    let doc_view = view(text, &format).map_err(|err| format!("{err:?}"))?;
    let mut searcher = Searcher::new(doc_view.text());
    let outcome = searcher
        .replace_up_to(
            pattern,
            replacement,
            &search_options(match_case, dot_matches_newline),
            0..0,
            MAX_REGEX_MATCHES,
            MAX_IOS_REPLACE_BYTES,
        )
        .map_err(|err| err.to_string())?;
    let truncated = match outcome.stopped {
        Some(SearchError::GrowthLimit(_)) => true,
        Some(err) => return Err(err.to_string()),
        None => false,
    };
    let view_edits: Vec<(Range<usize>, &str)> = outcome
        .edits
        .iter()
        .map(|(range, rep)| (range.clone(), rep.as_str()))
        .collect();
    let applied = doc_view.apply(&view_edits).map_err(|err| err.to_string())?;
    let mut updated = String::with_capacity(text.len());
    let mut prev = 0usize;
    for (range, rep) in &applied.edits {
        updated.push_str(&text[prev..range.start]);
        updated.push_str(rep);
        prev = range.end;
    }
    updated.push_str(&text[prev..]);
    ensure_text_and_exceptions_within_ios_limit(&updated, applied.exceptions.len())?;
    ensure_encoded_within_ios_limit(&updated, encoding, eol, &applied.exceptions)?;
    Ok(RegexReplaceOutcome {
        text: updated,
        exceptions: applied.exceptions,
        count: outcome.count,
        truncated,
    })
}

fn ensure_encoded_within_ios_limit(
    text: &str,
    encoding: &str,
    eol: &str,
    exceptions: &[(usize, Eol)],
) -> Result<(), String> {
    let encoded = encode_document_text(text, encoding, eol, exceptions.to_vec())?;
    if encoded.len() as u64 > MAX_IOS_DOCUMENT_BYTES {
        return Err(format!(
            "result exceeds the {} MiB iOS save limit ({} bytes in {encoding})",
            MAX_IOS_DOCUMENT_BYTES / (1024 * 1024),
            encoded.len()
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineTransformOutcome {
    pub text: String,
    pub exceptions: Vec<(usize, Eol)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RangeEditOutcome {
    pub widen_before: usize,
    pub widen_after: usize,
    pub text: String,
    pub exceptions: Vec<(usize, Eol)>,
}

fn replace_breaks_with(segment: &str, target: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    let mut chars = segment.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' {
            let _ = chars.next_if_eq(&'\n');
            out.push_str(target);
        } else if c == '\n' {
            out.push_str(target);
        } else {
            out.push(c);
        }
    }
    out
}

/// Reconciles an incremental byte-range edit (`byte_start..byte_end` in LF bytes), widening across
/// adjacent lone CR (`before`) and lone LF (`after`) breaks so edits that delete text between or
/// type around `\r` and `\n` coalesce into `\r\n` like `npp_core::doc::view::View::apply`.
/// When `preserve_breaks` is `false` (typing / Return), inserted breaks normalize to `eol`; when
/// `true` (paste), pasted `\r\n`/`\r`/`\n` breaks that differ from `eol` become exceptions.
#[allow(clippy::too_many_arguments)]
pub fn reconcile_range_edit(
    byte_start: usize,
    byte_end: usize,
    replacement: &str,
    eol: &str,
    exceptions: &[(usize, Eol)],
    preserve_breaks: bool,
    has_break_before: bool,
    has_break_after: bool,
) -> Result<RangeEditOutcome, String> {
    if byte_start > byte_end {
        return Err(format!("invalid byte range {byte_start}..{byte_end}"));
    }
    if has_break_before && byte_start == 0 {
        return Err("has_break_before cannot be set at byte_start 0".to_owned());
    }
    let base_eol = parse_eol(eol)?;
    let exception_at = |offset: usize| -> Option<Eol> {
        exceptions
            .iter()
            .find(|&&(at, _)| at == offset)
            .map(|&(_, kind)| kind)
    };
    let before_eol = has_break_before.then(|| exception_at(byte_start - 1).unwrap_or(base_eol));
    let after_eol = has_break_after.then(|| exception_at(byte_end).unwrap_or(base_eol));
    let widen_before = usize::from(before_eol == Some(Eol::Mac));
    let widen_after = usize::from(after_eol == Some(Eol::Unix));

    let effective_replacement = if preserve_breaks {
        Cow::Borrowed(replacement)
    } else if replacement.contains(['\r', '\n']) {
        Cow::Owned(replace_breaks_with(replacement, base_eol.as_str()))
    } else {
        Cow::Borrowed(replacement)
    };

    let widened_start = byte_start - widen_before;
    let widened_end = byte_end + widen_after;
    let applied = if widen_before == 0 && widen_after == 0 {
        Applied::replacing(
            widened_start..widened_end,
            &effective_replacement,
            exceptions,
            base_eol,
        )
    } else {
        let mut widened =
            String::with_capacity(widen_before + effective_replacement.len() + widen_after);
        if widen_before == 1 {
            widened.push('\r');
        }
        widened.push_str(&effective_replacement);
        if widen_after == 1 {
            widened.push('\n');
        }
        Applied::replacing(widened_start..widened_end, &widened, exceptions, base_eol)
    };

    let normalized = applied
        .edits
        .into_iter()
        .next()
        .map(|(_, rep)| rep)
        .unwrap_or_default();
    ensure_exceptions_within_ios_limit(applied.exceptions.len())?;
    Ok(RangeEditOutcome {
        widen_before,
        widen_after,
        text: normalized,
        exceptions: applied.exceptions,
    })
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MultiRangeEditInput {
    pub byte_start: usize,
    pub byte_end: usize,
    pub replacement: String,
    #[serde(default)]
    pub preserve_breaks: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MultiRangeSegment {
    pub byte_start: usize,
    pub byte_end: usize,
    pub text: String,
    pub local_exceptions: Vec<(usize, Eol)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MultiRangeEditOutcome {
    pub segments: Vec<MultiRangeSegment>,
    pub exceptions: Vec<(usize, Eol)>,
}

fn normalize_view_segment(segment: &str, base: Eol) -> (String, Vec<(usize, Eol)>) {
    let mut lf = String::with_capacity(segment.len());
    let mut breaks = Vec::new();
    let mut chars = segment.chars().peekable();
    while let Some(c) = chars.next() {
        let ending = match c {
            '\r' if chars.next_if_eq(&'\n').is_some() => Eol::Windows,
            '\r' => Eol::Mac,
            '\n' => Eol::Unix,
            other => {
                lf.push(other);
                continue;
            }
        };
        if ending != base {
            breaks.push((lf.len(), ending));
        }
        lf.push('\n');
    }
    (lf, breaks)
}

/// Reconciles ascending disjoint LF byte-range edits simultaneously against `text`'s view bytes so
/// adjacent edits across lone CR / lone LF breaks coalesce across the whole multi-range edit.
pub fn reconcile_multi_range_edit(
    text: &str,
    eol: &str,
    exceptions: &[(usize, Eol)],
    edits: &[MultiRangeEditInput],
) -> Result<MultiRangeEditOutcome, String> {
    let base_eol = parse_eol(eol)?;
    if edits.is_empty() {
        return Ok(MultiRangeEditOutcome {
            segments: Vec::new(),
            exceptions: exceptions.to_vec(),
        });
    }
    let format = build_view_format(eol, exceptions)?;
    let doc_view = view(text, &format).map_err(|err| format!("{err:?}"))?;
    let view_text = doc_view.text();
    let view_bytes = view_text.as_bytes();

    let mut segments: Vec<(Range<usize>, String)> = Vec::new();
    let mut last_lf_end = 0usize;
    let mut last_view_end = 0usize;
    for edit in edits {
        if edit.byte_start < last_lf_end
            || edit.byte_start > edit.byte_end
            || edit.byte_end > text.len()
            || !text.is_char_boundary(edit.byte_start)
            || !text.is_char_boundary(edit.byte_end)
        {
            return Err(format!(
                "invalid multi-range edit {start}..{end}",
                start = edit.byte_start,
                end = edit.byte_end
            ));
        }
        last_lf_end = edit.byte_end;
        let view_range = doc_view.to_view(edit.byte_start)..doc_view.to_view(edit.byte_end);
        let with: Cow<'_, str> = if edit.preserve_breaks {
            Cow::Borrowed(&edit.replacement)
        } else if edit.replacement.contains(['\r', '\n']) {
            Cow::Owned(replace_breaks_with(&edit.replacement, base_eol.as_str()))
        } else {
            Cow::Borrowed(&edit.replacement)
        };
        let start = if view_range.start > 0 && view_bytes[view_range.start - 1] == b'\r' {
            view_range.start - 1
        } else {
            view_range.start
        };
        let end = if view_bytes.get(view_range.end) == Some(&b'\n') {
            view_range.end + 1
        } else {
            view_range.end
        };
        match segments.last_mut() {
            Some((segment, seg_text)) if start <= segment.end => {
                seg_text.push_str(&view_text[last_view_end..view_range.start]);
                seg_text.push_str(&with);
                segment.end = segment.end.max(end);
            }
            _ => {
                if let Some((segment, seg_text)) = segments.last_mut() {
                    seg_text.push_str(&view_text[last_view_end..segment.end]);
                }
                let mut seg_text = String::with_capacity(with.len() + 2);
                seg_text.push_str(&view_text[start..view_range.start]);
                seg_text.push_str(&with);
                segments.push((start..end, seg_text));
            }
        }
        last_view_end = view_range.end;
    }
    if let Some((segment, seg_text)) = segments.last_mut() {
        seg_text.push_str(&view_text[last_view_end..segment.end]);
    }

    let mut out_segments = Vec::with_capacity(segments.len());
    let mut out_exceptions = Vec::with_capacity(exceptions.len());
    let mut old_iter = exceptions.iter().peekable();
    let mut delta: isize = 0;

    for (view_range, seg_view_text) in &segments {
        let lf_start = doc_view.to_lf(view_range.start);
        let lf_end = doc_view.to_lf(view_range.end);
        while let Some(&&(at, ending)) = old_iter.peek() {
            if at >= lf_start {
                break;
            }
            out_exceptions.push(((at as isize + delta) as usize, ending));
            old_iter.next();
        }
        let mut old_local_exceptions = Vec::new();
        while let Some(&(at, ending)) = old_iter.next_if(|&&(at, _)| at < lf_end) {
            old_local_exceptions.push((at - lf_start, ending));
        }

        let (new_lf, local_exceptions) = normalize_view_segment(seg_view_text, base_eol);
        let new_lf_start = (lf_start as isize + delta) as usize;
        out_exceptions.extend(
            local_exceptions
                .iter()
                .map(|&(at, ending)| (new_lf_start + at, ending)),
        );
        delta += new_lf.len() as isize - (lf_end - lf_start) as isize;

        if new_lf != text[lf_start..lf_end] || local_exceptions != old_local_exceptions {
            out_segments.push(MultiRangeSegment {
                byte_start: lf_start,
                byte_end: lf_end,
                text: new_lf,
                local_exceptions,
            });
        }
    }
    out_exceptions.extend(old_iter.map(|&(at, ending)| ((at as isize + delta) as usize, ending)));
    ensure_exceptions_within_ios_limit(out_exceptions.len())?;

    Ok(MultiRangeEditOutcome {
        segments: out_segments,
        exceptions: out_exceptions,
    })
}

pub fn transform_lines(
    text: &str,
    op: &str,
    encoding: &str,
    eol: &str,
    exceptions: &[(usize, Eol)],
) -> Result<LineTransformOutcome, String> {
    let base_eol = parse_eol(eol)?;
    let ends_with_newline = text.ends_with('\n');
    let newline_count = text.as_bytes().iter().filter(|&&b| b == b'\n').count();
    let total_lines = newline_count + usize::from(!text.is_empty() && !ends_with_newline);

    let mut prev_emitted_brk: Option<Eol> = None;

    if matches!(op, "sort_asc" | "sort_desc" | "sort_ci_asc") {
        if total_lines > MAX_IOS_SORT_LINES {
            return Err(format!(
                "line sort exceeds the {MAX_IOS_SORT_LINES} line iOS limit ({total_lines} lines)"
            ));
        }
        let mut lines: Vec<(&str, Eol)> = Vec::with_capacity(total_lines);
        let mut exc_iter = exceptions.iter().peekable();
        let mut line_start = 0usize;
        for (nl_idx, _) in text.match_indices('\n') {
            let ending = exc_iter
                .next_if(|&&(at, _)| at == nl_idx)
                .map_or(base_eol, |&(_, kind)| kind);
            lines.push((&text[line_start..nl_idx], ending));
            line_start = nl_idx + 1;
        }
        if line_start < text.len() {
            lines.push((&text[line_start..], base_eol));
        }

        let (kind, desc) = match op {
            "sort_desc" => (SortKind::Lexicographic, true),
            "sort_ci_asc" => (SortKind::LexicographicIgnoreCase, false),
            _ => (SortKind::Lexicographic, false),
        };
        let strs: Vec<&str> = lines.iter().map(|&(s, _)| s).collect();
        let order = sort_order(&strs, kind, desc, Columns::default())
            .map_err(|err| format!("sort error at line {}", err.0 + 1))?;

        let mut out_text = String::with_capacity(text.len());
        let mut out_exceptions = Vec::new();
        let count = order.len();
        for (out_idx, src_idx) in order.into_iter().enumerate() {
            let (line, brk) = lines[src_idx];
            let write_break = out_idx + 1 < count || ends_with_newline;
            emit_transformed_line(
                line,
                brk,
                write_break,
                base_eol,
                &mut prev_emitted_brk,
                &mut out_text,
                &mut out_exceptions,
            );
        }
        ensure_text_and_exceptions_within_ios_limit(&out_text, out_exceptions.len())?;
        ensure_encoded_within_ios_limit(&out_text, encoding, eol, &out_exceptions)?;
        return Ok(LineTransformOutcome {
            text: out_text,
            exceptions: out_exceptions,
        });
    }

    if !matches!(op, "trim_trailing" | "dedup_consecutive" | "remove_empty") {
        return Err(format!("unknown line transform: {op}"));
    }

    let mut out_text = String::with_capacity(text.len());
    let mut out_exceptions = Vec::new();
    let mut pending: Option<(&str, Eol)> = None;
    let mut prev_kept: Option<&str> = None;

    let mut exc_iter = exceptions.iter().peekable();
    let mut line_start = 0usize;
    for (nl_idx, _) in text.match_indices('\n') {
        let ending = exc_iter
            .next_if(|&&(at, _)| at == nl_idx)
            .map_or(base_eol, |&(_, kind)| kind);
        stream_line_op(
            op,
            &text[line_start..nl_idx],
            ending,
            base_eol,
            &mut prev_kept,
            &mut pending,
            &mut prev_emitted_brk,
            &mut out_text,
            &mut out_exceptions,
        );
        line_start = nl_idx + 1;
    }
    if line_start < text.len() {
        stream_line_op(
            op,
            &text[line_start..],
            base_eol,
            base_eol,
            &mut prev_kept,
            &mut pending,
            &mut prev_emitted_brk,
            &mut out_text,
            &mut out_exceptions,
        );
    }
    if let Some((last_line, last_brk)) = pending {
        emit_transformed_line(
            last_line,
            last_brk,
            ends_with_newline,
            base_eol,
            &mut prev_emitted_brk,
            &mut out_text,
            &mut out_exceptions,
        );
    }
    ensure_text_and_exceptions_within_ios_limit(&out_text, out_exceptions.len())?;
    ensure_encoded_within_ios_limit(&out_text, encoding, eol, &out_exceptions)?;
    Ok(LineTransformOutcome {
        text: out_text,
        exceptions: out_exceptions,
    })
}

fn emit_transformed_line(
    line: &str,
    mut brk: Eol,
    write_break: bool,
    base_eol: Eol,
    prev_emitted_brk: &mut Option<Eol>,
    out_text: &mut String,
    out_exceptions: &mut Vec<(usize, Eol)>,
) {
    out_text.push_str(line);
    if write_break {
        // An empty line terminated by lone LF right after a lone CR would otherwise encode as
        // `\r\n` on disk and collapse into one line upon reopen.
        if line.is_empty() && *prev_emitted_brk == Some(Eol::Mac) && brk == Eol::Unix {
            brk = Eol::Windows;
        }
        if brk != base_eol {
            out_exceptions.push((out_text.len(), brk));
        }
        out_text.push('\n');
        *prev_emitted_brk = Some(brk);
    } else {
        *prev_emitted_brk = None;
    }
}

#[expect(clippy::too_many_arguments)]
fn stream_line_op<'a>(
    op: &str,
    raw_line: &'a str,
    brk: Eol,
    base_eol: Eol,
    prev_kept: &mut Option<&'a str>,
    pending: &mut Option<(&'a str, Eol)>,
    prev_emitted_brk: &mut Option<Eol>,
    out_text: &mut String,
    out_exceptions: &mut Vec<(usize, Eol)>,
) {
    let next = match op {
        "trim_trailing" => (raw_line.trim_end_matches([' ', '\t', '\r']), brk),
        "dedup_consecutive" => {
            if *prev_kept == Some(raw_line) {
                return;
            }
            *prev_kept = Some(raw_line);
            (raw_line, brk)
        }
        "remove_empty" => {
            if raw_line.bytes().all(|b| b == b' ' || b == b'\t') {
                return;
            }
            (raw_line, brk)
        }
        _ => unreachable!(),
    };
    if let Some((line, prev_brk)) = pending.replace(next) {
        emit_transformed_line(
            line,
            prev_brk,
            true,
            base_eol,
            prev_emitted_brk,
            out_text,
            out_exceptions,
        );
    }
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
/// `binding` must be null or a pointer produced by `tessera_ios_read_bound_json` /
/// `tessera_ios_write_bound_json` and not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tessera_ios_binding_free(binding: *mut TesseraBoundFile) {
    if !binding.is_null() {
        // SAFETY: `binding` was allocated via `Box::into_raw(Box::new(...))` and is freed once.
        unsafe {
            drop(Box::from_raw(binding));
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
/// When `path_len > 0`, `path_bytes` must point to `path_len` readable UTF-8 bytes;
/// `out_binding` must be non-null writable storage for `TesseraBoundFile *`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tessera_ios_read_bound_json(
    path_bytes: *const u8,
    path_len: usize,
    out_binding: *mut *mut TesseraBoundFile,
) -> *mut c_char {
    if !out_binding.is_null() {
        // SAFETY: Caller passes writable storage for `out_binding`; initialized to null before work.
        unsafe {
            *out_binding = std::ptr::null_mut();
        }
    }
    let result = catch_unwind(AssertUnwindSafe(|| {
        if out_binding.is_null() {
            return DecodeResponse {
                ok: false,
                text: None,
                encoding: None,
                eol: None,
                exceptions: Vec::new(),
                lossless: None,
                error: Some("null out_binding pointer".to_owned()),
            };
        }
        // SAFETY: Caller guarantees `path_bytes` covers `path_len` readable bytes for this call.
        let Ok(path_str) = (unsafe { bytes_to_str(path_bytes, path_len) }) else {
            return DecodeResponse {
                ok: false,
                text: None,
                encoding: None,
                eol: None,
                exceptions: Vec::new(),
                lossless: None,
                error: Some("invalid UTF-8 file path".to_owned()),
            };
        };
        let (bytes, binding) = match read_bound_at_most(Path::new(path_str), MAX_IOS_DOCUMENT_BYTES)
        {
            Ok(pair) => pair,
            Err(err) => {
                return DecodeResponse {
                    ok: false,
                    text: None,
                    encoding: None,
                    eol: None,
                    exceptions: Vec::new(),
                    lossless: None,
                    error: Some(err.to_string()),
                };
            }
        };
        match decode_document_bytes(&bytes) {
            Ok(doc) => {
                // SAFETY: `out_binding` was checked non-null; Box transfers ownership cleanly to caller.
                unsafe {
                    *out_binding = Box::into_raw(Box::new(TesseraBoundFile(binding)));
                }
                DecodeResponse {
                    ok: true,
                    text: Some(doc.text),
                    encoding: Some(doc.encoding),
                    eol: Some(doc.eol),
                    exceptions: doc.exceptions,
                    lossless: Some(doc.lossless),
                    error: None,
                }
            }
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
            error: Some("internal bound read panic".to_owned()),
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

enum WriteFailure {
    LossyEncoding(String),
    DirectoryNotWritable(String),
    Other(String),
}

fn map_save_error(err: SaveError) -> WriteFailure {
    match &err {
        SaveError::DirectoryNotWritable { .. } => {
            WriteFailure::DirectoryNotWritable(err.to_string())
        }
        _ => WriteFailure::Other(err.to_string()),
    }
}

/// # Safety
/// `path_bytes`/`path_len` and `text_bytes`/`text_len` must point to readable UTF-8 bytes when non-empty;
/// `binding_inout` must be null or writable `TesseraBoundFile *` storage whose pointee (if non-null)
/// is exclusively borrowed for the duration of this call; `encoding`, `eol`, and optional `exceptions_json`
/// must be valid NUL-terminated UTF-8 strings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tessera_ios_write_bound_json(
    path_bytes: *const u8,
    path_len: usize,
    binding_inout: *mut *mut TesseraBoundFile,
    text_bytes: *const u8,
    text_len: usize,
    encoding: *const c_char,
    eol: *const c_char,
    exceptions_json: *const c_char,
    allow_lossy: bool,
) -> *mut c_char {
    let result = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Caller guarantees `path_bytes` and `text_bytes` are valid for this call.
        let path_str = unsafe { bytes_to_str(path_bytes, path_len) }
            .map_err(|e| WriteFailure::Other(e.to_owned()))?;
        // SAFETY: Checked above.
        let text = unsafe { bytes_to_str(text_bytes, text_len) }
            .map_err(|e| WriteFailure::Other(e.to_owned()))?;
        let encoding = cstr_to_str(encoding).map_err(|e| WriteFailure::Other(e.to_owned()))?;
        let eol = cstr_to_str(eol).map_err(|e| WriteFailure::Other(e.to_owned()))?;
        if !allow_lossy
            && let Some(lossy_msg) =
                check_encode_lossless(text, encoding).map_err(WriteFailure::Other)?
        {
            return Err(WriteFailure::LossyEncoding(lossy_msg));
        }
        let exceptions_raw = if exceptions_json.is_null() {
            None
        } else {
            Some(cstr_to_str(exceptions_json).map_err(|e| WriteFailure::Other(e.to_owned()))?)
        };
        let exceptions = parse_exceptions_json(exceptions_raw).map_err(WriteFailure::Other)?;
        ensure_text_and_exceptions_within_ios_limit(text, exceptions.len())
            .map_err(WriteFailure::Other)?;
        let exceptions_empty = exceptions.is_empty();
        let encoded =
            encode_document_text(text, encoding, eol, exceptions).map_err(WriteFailure::Other)?;
        if encoded.len() as u64 > MAX_IOS_DOCUMENT_BYTES {
            return Err(WriteFailure::Other(format!(
                "result exceeds the {} MiB iOS save limit ({} bytes in {encoding})",
                MAX_IOS_DOCUMENT_BYTES / (1024 * 1024),
                encoded.len()
            )));
        }
        if !allow_lossy {
            let (mode, code_page) = parse_encoding(encoding).map_err(WriteFailure::Other)?;
            if let Some(reopen_msg) =
                reopen_fidelity_warning(mode, code_page, encoding, text, exceptions_empty, &encoded)
                    .map_err(WriteFailure::Other)?
            {
                return Err(WriteFailure::LossyEncoding(reopen_msg));
            }
        }
        let path = Path::new(path_str);

        let existing = if binding_inout.is_null() {
            std::ptr::null_mut()
        } else {
            // SAFETY: Caller passes valid writable pointer storage when non-null.
            unsafe { *binding_inout }
        };

        if !existing.is_null() {
            // SAFETY: `*binding_inout` is valid and uniquely accessed during this FFI call.
            let holder = unsafe { &mut *existing };
            let saved =
                write_atomically_checking_revision(path, &encoded, &holder.0, holder.0.revision())
                    .map_err(map_save_error)?;
            holder.0 = saved.binding;
        } else {
            let dest = FileBinding::destination(path)
                .map_err(|err| WriteFailure::Other(err.to_string()))?;
            let saved = write_atomically(path, &encoded, &dest).map_err(map_save_error)?;
            if !binding_inout.is_null() {
                // SAFETY: Caller owns writable `*binding_inout` and frees via `tessera_ios_binding_free`.
                unsafe {
                    *binding_inout = Box::into_raw(Box::new(TesseraBoundFile(saved.binding)));
                }
            }
        }
        Ok::<(), WriteFailure>(())
    }));

    match result {
        Ok(Ok(())) => to_c_json(&WriteResponse {
            ok: true,
            lossy_encoding: false,
            directory_not_writable: false,
            error: None,
        }),
        Ok(Err(WriteFailure::LossyEncoding(error))) => to_c_json(&WriteResponse {
            ok: false,
            lossy_encoding: true,
            directory_not_writable: false,
            error: Some(error),
        }),
        Ok(Err(WriteFailure::DirectoryNotWritable(error))) => to_c_json(&WriteResponse {
            ok: false,
            lossy_encoding: false,
            directory_not_writable: true,
            error: Some(error),
        }),
        Ok(Err(WriteFailure::Other(error))) => to_c_json(&WriteResponse {
            ok: false,
            lossy_encoding: false,
            directory_not_writable: false,
            error: Some(error),
        }),
        Err(_) => to_c_json(&WriteResponse {
            ok: false,
            lossy_encoding: false,
            directory_not_writable: false,
            error: Some("internal bound write panic".to_owned()),
        }),
    }
}

/// # Safety
/// `old_text_bytes`/`old_text_len` and `new_text_bytes`/`new_text_len` must point to readable UTF-8 bytes
/// when non-empty; `exceptions_json` must be null or a valid NUL-terminated JSON string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tessera_ios_reconcile_exceptions_json(
    old_text_bytes: *const u8,
    old_text_len: usize,
    new_text_bytes: *const u8,
    new_text_len: usize,
    exceptions_json: *const c_char,
) -> *mut c_char {
    let result = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Caller guarantees both UTF-8 slices are valid for this call.
        let old_text =
            unsafe { bytes_to_str(old_text_bytes, old_text_len) }.map_err(str::to_owned)?;
        // SAFETY: Checked above.
        let new_text =
            unsafe { bytes_to_str(new_text_bytes, new_text_len) }.map_err(str::to_owned)?;
        let exceptions_raw = if exceptions_json.is_null() {
            None
        } else {
            Some(cstr_to_str(exceptions_json).map_err(str::to_owned)?)
        };
        let exceptions = parse_exceptions_json(exceptions_raw)?;
        let updated = reconcile_eol_exceptions(old_text, new_text, &exceptions)
            .into_iter()
            .map(|(offset, kind)| (offset, eol_label(Some(kind))))
            .collect::<Vec<_>>();
        Ok::<_, String>(updated)
    }));

    match result {
        Ok(Ok(exceptions)) => to_c_json(&ReconcileResponse {
            ok: true,
            exceptions,
            error: None,
        }),
        Ok(Err(error)) => to_c_json(&ReconcileResponse {
            ok: false,
            exceptions: Vec::new(),
            error: Some(error),
        }),
        Err(_) => to_c_json(&ReconcileResponse {
            ok: false,
            exceptions: Vec::new(),
            error: Some("internal exception reconcile panic".to_owned()),
        }),
    }
}

/// # Safety
/// `text_bytes`/`text_len` and `pattern_bytes`/`pattern_len` must point to readable UTF-8 bytes
/// when non-empty; `eol` and optional `exceptions_json` must be valid NUL-terminated UTF-8 strings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tessera_ios_regex_search_json(
    text_bytes: *const u8,
    text_len: usize,
    pattern_bytes: *const u8,
    pattern_len: usize,
    eol: *const c_char,
    exceptions_json: *const c_char,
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
        let (eol_str, exceptions) = match parse_eol_and_exceptions(eol, exceptions_json) {
            Ok(pair) => pair,
            Err(error) => {
                return SearchResponse {
                    ok: false,
                    matches: Vec::new(),
                    truncated: false,
                    error: Some(error),
                };
            }
        };
        match regex_search(
            text,
            pattern,
            match_case,
            dot_matches_newline,
            &eol_str,
            &exceptions,
        ) {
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
/// must point to readable UTF-8 bytes when non-empty; `eol` and optional `exceptions_json` must be
/// valid NUL-terminated UTF-8 strings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tessera_ios_regex_replace_json(
    text_bytes: *const u8,
    text_len: usize,
    pattern_bytes: *const u8,
    pattern_len: usize,
    replacement_bytes: *const u8,
    replacement_len: usize,
    encoding: *const c_char,
    eol: *const c_char,
    exceptions_json: *const c_char,
    match_case: bool,
    dot_matches_newline: bool,
) -> *mut c_char {
    let result = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Caller guarantees all three slices are readable for this call.
        let (Ok(text), Ok(pattern), Ok(replacement), Ok(encoding_str)) = (unsafe {
            (
                bytes_to_str(text_bytes, text_len),
                bytes_to_str(pattern_bytes, pattern_len),
                bytes_to_str(replacement_bytes, replacement_len),
                cstr_to_str(encoding),
            )
        }) else {
            return ReplaceResponse {
                ok: false,
                text: None,
                exceptions: Vec::new(),
                count: 0,
                truncated: false,
                error: Some("invalid UTF-8 buffer".to_owned()),
            };
        };
        let (eol_str, exceptions) = match parse_eol_and_exceptions(eol, exceptions_json) {
            Ok(pair) => pair,
            Err(error) => {
                return ReplaceResponse {
                    ok: false,
                    text: None,
                    exceptions: Vec::new(),
                    count: 0,
                    truncated: false,
                    error: Some(error),
                };
            }
        };
        match regex_replace_all(
            text,
            pattern,
            replacement,
            match_case,
            dot_matches_newline,
            encoding_str,
            &eol_str,
            &exceptions,
        ) {
            Ok(outcome) => ReplaceResponse {
                ok: true,
                text: Some(outcome.text),
                exceptions: format_exceptions(outcome.exceptions),
                count: outcome.count,
                truncated: outcome.truncated,
                error: None,
            },
            Err(error) => ReplaceResponse {
                ok: false,
                text: None,
                exceptions: Vec::new(),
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
            exceptions: Vec::new(),
            count: 0,
            truncated: false,
            error: Some("internal regex replace panic".to_owned()),
        }),
    }
}

/// # Safety
/// When `text_len > 0`, `text_bytes` must point to readable UTF-8 bytes; `op`, `eol`, and
/// optional `exceptions_json` must be valid NUL-terminated UTF-8 strings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tessera_ios_transform_lines_json(
    text_bytes: *const u8,
    text_len: usize,
    op: *const c_char,
    encoding: *const c_char,
    eol: *const c_char,
    exceptions_json: *const c_char,
) -> *mut c_char {
    let result = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Caller guarantees `text_bytes` covers `text_len` bytes for this call.
        let (Ok(text), Ok(op), Ok(encoding_str)) = (
            unsafe { bytes_to_str(text_bytes, text_len) },
            cstr_to_str(op),
            cstr_to_str(encoding),
        ) else {
            return TransformResponse {
                ok: false,
                text: None,
                exceptions: Vec::new(),
                error: Some("invalid string pointer or UTF-8".to_owned()),
            };
        };
        let (eol_str, exceptions) = match parse_eol_and_exceptions(eol, exceptions_json) {
            Ok(pair) => pair,
            Err(error) => {
                return TransformResponse {
                    ok: false,
                    text: None,
                    exceptions: Vec::new(),
                    error: Some(error),
                };
            }
        };
        match transform_lines(text, op, encoding_str, &eol_str, &exceptions) {
            Ok(outcome) => TransformResponse {
                ok: true,
                text: Some(outcome.text),
                exceptions: format_exceptions(outcome.exceptions),
                error: None,
            },
            Err(error) => TransformResponse {
                ok: false,
                text: None,
                exceptions: Vec::new(),
                error: Some(error),
            },
        }
    }));

    match result {
        Ok(resp) => to_c_json(&resp),
        Err(_) => to_c_json(&TransformResponse {
            ok: false,
            text: None,
            exceptions: Vec::new(),
            error: Some("internal transform panic".to_owned()),
        }),
    }
}

/// Reconciles an incremental byte-range edit returning `{ "ok": true, "widen_before": N, "widen_after": N, "text": normalized_replacement, "exceptions": [...] }`.
///
/// # Safety
/// When `replacement_len > 0`, `replacement_bytes` must reference readable UTF-8 bytes;
/// `eol` and optional `exceptions_json` must be valid NUL-terminated UTF-8 strings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tessera_ios_reconcile_range_edit_json(
    byte_start: usize,
    byte_end: usize,
    replacement_bytes: *const u8,
    replacement_len: usize,
    eol: *const c_char,
    exceptions_json: *const c_char,
    preserve_breaks: bool,
    has_break_before: bool,
    has_break_after: bool,
) -> *mut c_char {
    let result = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Caller guarantees `replacement_bytes` covers `replacement_len` bytes for this call.
        let Ok(replacement) = (unsafe { bytes_to_str(replacement_bytes, replacement_len) }) else {
            return RangeEditResponse {
                ok: false,
                widen_before: 0,
                widen_after: 0,
                text: None,
                exceptions: Vec::new(),
                error: Some("invalid UTF-8 replacement buffer".to_owned()),
            };
        };
        let (eol_str, exceptions) = match parse_eol_and_exceptions(eol, exceptions_json) {
            Ok(pair) => pair,
            Err(error) => {
                return RangeEditResponse {
                    ok: false,
                    widen_before: 0,
                    widen_after: 0,
                    text: None,
                    exceptions: Vec::new(),
                    error: Some(error),
                };
            }
        };
        match reconcile_range_edit(
            byte_start,
            byte_end,
            replacement,
            &eol_str,
            &exceptions,
            preserve_breaks,
            has_break_before,
            has_break_after,
        ) {
            Ok(outcome) => RangeEditResponse {
                ok: true,
                widen_before: outcome.widen_before,
                widen_after: outcome.widen_after,
                text: Some(outcome.text),
                exceptions: format_exceptions(outcome.exceptions),
                error: None,
            },
            Err(error) => RangeEditResponse {
                ok: false,
                widen_before: 0,
                widen_after: 0,
                text: None,
                exceptions: Vec::new(),
                error: Some(error),
            },
        }
    }));

    match result {
        Ok(resp) => to_c_json(&resp),
        Err(_) => to_c_json(&RangeEditResponse {
            ok: false,
            widen_before: 0,
            widen_after: 0,
            text: None,
            exceptions: Vec::new(),
            error: Some("internal edit panic".to_owned()),
        }),
    }
}

/// # Safety
/// `text_bytes`/`text_len` must cover readable UTF-8 bytes when non-empty; `eol`, optional
/// `exceptions_json`, and `edits_json` must be valid NUL-terminated UTF-8 strings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tessera_ios_reconcile_multi_range_edit_json(
    text_bytes: *const u8,
    text_len: usize,
    eol: *const c_char,
    exceptions_json: *const c_char,
    edits_json: *const c_char,
) -> *mut c_char {
    let result = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Caller guarantees `text_bytes` covers `text_len` readable bytes for this call.
        let Ok(text) = (unsafe { bytes_to_str(text_bytes, text_len) }) else {
            return MultiRangeEditResponse {
                ok: false,
                segments: Vec::new(),
                exceptions: Vec::new(),
                error: Some("invalid UTF-8 text buffer".to_owned()),
            };
        };
        let (eol_str, exceptions) = match parse_eol_and_exceptions(eol, exceptions_json) {
            Ok(pair) => pair,
            Err(error) => {
                return MultiRangeEditResponse {
                    ok: false,
                    segments: Vec::new(),
                    exceptions: Vec::new(),
                    error: Some(error),
                };
            }
        };
        let edits_raw = match cstr_to_str(edits_json) {
            Ok(raw) => raw,
            Err(error) => {
                return MultiRangeEditResponse {
                    ok: false,
                    segments: Vec::new(),
                    exceptions: Vec::new(),
                    error: Some(error.to_owned()),
                };
            }
        };
        let edits: Vec<MultiRangeEditInput> = match serde_json::from_str(edits_raw) {
            Ok(parsed) => parsed,
            Err(error) => {
                return MultiRangeEditResponse {
                    ok: false,
                    segments: Vec::new(),
                    exceptions: Vec::new(),
                    error: Some(format!("invalid edits JSON: {error}")),
                };
            }
        };
        match reconcile_multi_range_edit(text, &eol_str, &exceptions, &edits) {
            Ok(outcome) => MultiRangeEditResponse {
                ok: true,
                segments: outcome
                    .segments
                    .into_iter()
                    .map(|seg| MultiRangeSegmentJson {
                        byte_start: seg.byte_start,
                        byte_end: seg.byte_end,
                        text: seg.text,
                        local_exceptions: format_exceptions(seg.local_exceptions),
                    })
                    .collect(),
                exceptions: format_exceptions(outcome.exceptions),
                error: None,
            },
            Err(error) => MultiRangeEditResponse {
                ok: false,
                segments: Vec::new(),
                exceptions: Vec::new(),
                error: Some(error),
            },
        }
    }));

    match result {
        Ok(resp) => to_c_json(&resp),
        Err(_) => to_c_json(&MultiRangeEditResponse {
            ok: false,
            segments: Vec::new(),
            exceptions: Vec::new(),
            error: Some("internal multi-range edit panic".to_owned()),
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
    use std::fs;

    use tempfile::tempdir;

    use super::*;

    #[test]
    fn boost_regex_search_and_replace_captures_unicode_and_preserves_nul() {
        let outcome =
            regex_search("café 42 foo\0 99", r"([0-9]+)", true, false, "LF", &[]).expect("search");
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

        let replaced = regex_replace_all(
            "a=1\0b=2",
            r"([a-z])=([0-9])",
            r"$1:$2",
            true,
            false,
            "UTF-8",
            "LF",
            &[],
        )
        .expect("replace");
        assert!(!replaced.truncated);
        assert_eq!(replaced.count, 2);
        assert_eq!(replaced.text, "a:1\0b:2");
    }

    #[test]
    fn replace_all_stops_revisiting_zero_width_lookahead() {
        let outcome =
            regex_replace_all("a", "(?=a)", "x", true, false, "UTF-8", "LF", &[]).expect("replace");
        assert!(!outcome.truncated);
        assert_eq!(outcome.count, 1);
        assert_eq!(outcome.text, "xa");
    }

    #[test]
    fn replace_all_preserves_untouched_mixed_eols_across_disjoint_matches() {
        let decoded = decode_document_bytes(b"x\r\nkeep\nx\r\n").expect("decode");
        let exceptions: Vec<(usize, Eol)> = decoded
            .exceptions
            .iter()
            .map(|(off, label)| (*off, parse_eol(label).expect("eol")))
            .collect();
        let outcome = regex_replace_all(
            &decoded.text,
            "x",
            "YY",
            true,
            false,
            &decoded.encoding,
            decoded.eol,
            &exceptions,
        )
        .expect("replace");
        assert_eq!(outcome.count, 2);
        let reencoded = encode_document_text(
            &outcome.text,
            &decoded.encoding,
            decoded.eol,
            outcome.exceptions,
        )
        .expect("encode");
        assert_eq!(reencoded, b"YY\r\nkeep\nYY\r\n");
    }

    #[test]
    fn regex_search_and_replace_use_real_document_eols() {
        let search = regex_search("a\nb\n", r"\r\n", true, false, "CRLF", &[]).expect("search");
        assert_eq!(search.matches.len(), 2);
        assert_eq!(search.matches[0].utf16_start, 1);
        assert_eq!(search.matches[0].utf16_end, 2);

        let replaced = regex_replace_all("foo", "foo", r"a\r\nb", true, false, "UTF-8", "LF", &[])
            .expect("replace");
        assert_eq!(replaced.count, 1);
        assert_eq!(replaced.text, "a\nb");
        assert_eq!(replaced.exceptions, vec![(1, Eol::Windows)]);
        let encoded = encode_document_text(&replaced.text, "UTF-8", "LF", replaced.exceptions)
            .expect("encode cleanly without raw CR");
        assert_eq!(encoded, b"a\r\nb");
    }

    #[test]
    fn regex_search_enforces_limit_early() {
        let big = "a".repeat(MAX_REGEX_MATCHES + 250);
        let outcome = regex_search(&big, "a", true, false, "LF", &[]).expect("search");
        assert!(outcome.truncated);
        assert_eq!(outcome.matches.len(), MAX_REGEX_MATCHES);
        assert_eq!(outcome.matches[0].utf16_start, 0);
        assert_eq!(
            outcome.matches[MAX_REGEX_MATCHES - 1].utf16_end,
            MAX_REGEX_MATCHES
        );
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
    fn reconcile_preserves_untouched_mixed_line_endings_across_edits() {
        let raw = b"alpha\r\nbeta\ngamma\rdelta";
        let decoded = decode_document_bytes(raw).expect("decode");
        assert_eq!(decoded.eol, "CRLF");
        let initial: Vec<(usize, Eol)> = decoded
            .exceptions
            .iter()
            .map(|(off, label)| (*off, parse_eol(label).expect("eol")))
            .collect();
        let edited = "alphaXYZ\nbeta\ngamma\ndelta";
        let updated = reconcile_eol_exceptions(&decoded.text, edited, &initial);
        let reencoded =
            encode_document_text(edited, &decoded.encoding, decoded.eol, updated).expect("encode");
        assert_eq!(reencoded, b"alphaXYZ\r\nbeta\ngamma\rdelta");
    }

    #[test]
    fn windows_1252_uses_canonical_label() {
        let cp1252 = CodePage::new(1252).expect("cp1252");
        assert_eq!(
            encoding_label(UniMode::Utf8NoBom, Some(cp1252)),
            "Windows-1252"
        );
    }

    #[test]
    fn bound_read_and_write_refuse_external_replacement() {
        let dir = tempdir().expect("tempdir");
        let file_path = dir.path().join("doc.txt");
        fs::write(&file_path, b"one\r\ntwo\nthree\r").expect("seed");
        let path_str = file_path.to_str().expect("utf8 path");

        let mut binding: *mut TesseraBoundFile = std::ptr::null_mut();
        // SAFETY: `path_str` and `&mut binding` are valid for the call duration.
        let read_ptr =
            unsafe { tessera_ios_read_bound_json(path_str.as_ptr(), path_str.len(), &mut binding) };
        assert!(!binding.is_null());
        // SAFETY: `read_ptr` came from `tessera_ios_read_bound_json`.
        let read_json: serde_json::Value = serde_json::from_str(
            unsafe { CStr::from_ptr(read_ptr) }
                .to_str()
                .expect("utf8 json"),
        )
        .expect("json");
        // SAFETY: Freed once.
        unsafe { tessera_ios_string_free(read_ptr) };
        assert_eq!(read_json["ok"], true);
        assert_eq!(read_json["eol"], "CRLF");

        let encoding = CString::new("UTF-8").expect("cstr");
        let eol = CString::new("LF").expect("cstr");
        let body = "updated\n";
        // SAFETY: Valid buffers, binding, and NUL-terminated C identifiers.
        let write_ok_ptr = unsafe {
            tessera_ios_write_bound_json(
                path_str.as_ptr(),
                path_str.len(),
                &mut binding,
                body.as_ptr(),
                body.len(),
                encoding.as_ptr(),
                eol.as_ptr(),
                std::ptr::null(),
                false,
            )
        };
        // SAFETY: Valid C string from `tessera_ios_write_bound_json`.
        let write_ok: serde_json::Value = serde_json::from_str(
            unsafe { CStr::from_ptr(write_ok_ptr) }
                .to_str()
                .expect("utf8"),
        )
        .expect("json");
        // SAFETY: Freed once.
        unsafe { tessera_ios_string_free(write_ok_ptr) };
        assert_eq!(write_ok["ok"], true);
        assert_eq!(fs::read(&file_path).expect("read"), b"updated\n");

        // External swap replaces inode with a new file; stale binding must refuse.
        let swap_path = dir.path().join("replacement.txt");
        fs::write(&swap_path, b"external").expect("swap");
        fs::rename(&swap_path, &file_path).expect("rename");

        let next_body = "clobber\n";
        // SAFETY: Valid buffers and stale `binding`.
        let write_err_ptr = unsafe {
            tessera_ios_write_bound_json(
                path_str.as_ptr(),
                path_str.len(),
                &mut binding,
                next_body.as_ptr(),
                next_body.len(),
                encoding.as_ptr(),
                eol.as_ptr(),
                std::ptr::null(),
                false,
            )
        };
        // SAFETY: Valid C string.
        let write_err: serde_json::Value = serde_json::from_str(
            unsafe { CStr::from_ptr(write_err_ptr) }
                .to_str()
                .expect("utf8"),
        )
        .expect("json");
        // SAFETY: Freed once.
        unsafe { tessera_ios_string_free(write_err_ptr) };
        // SAFETY: Freed once.
        unsafe { tessera_ios_binding_free(binding) };
        assert_eq!(write_err["ok"], false);
        assert_eq!(
            fs::read(&file_path).expect("external preserved"),
            b"external"
        );
    }

    #[test]
    fn write_bound_refuses_lossy_encoding_until_allowed() {
        let dir = tempdir().expect("tempdir");
        let file_path = dir.path().join("cp1252.txt");
        fs::write(&file_path, b"hello\n").expect("seed");
        let path_str = file_path.to_str().expect("utf8 path");

        let mut binding: *mut TesseraBoundFile = std::ptr::null_mut();
        // SAFETY: valid path and binding out pointer.
        let read_ptr =
            unsafe { tessera_ios_read_bound_json(path_str.as_ptr(), path_str.len(), &mut binding) };
        assert!(!binding.is_null());
        // SAFETY: freed once.
        unsafe { tessera_ios_string_free(read_ptr) };

        let encoding = CString::new("Windows-1252").expect("cstr");
        let eol = CString::new("LF").expect("cstr");
        let emoji_body = "hello 😀\n";

        // SAFETY: valid buffers and binding.
        let refused_ptr = unsafe {
            tessera_ios_write_bound_json(
                path_str.as_ptr(),
                path_str.len(),
                &mut binding,
                emoji_body.as_ptr(),
                emoji_body.len(),
                encoding.as_ptr(),
                eol.as_ptr(),
                std::ptr::null(),
                false,
            )
        };
        // SAFETY: valid JSON C string.
        let refused: serde_json::Value = serde_json::from_str(
            unsafe { CStr::from_ptr(refused_ptr) }
                .to_str()
                .expect("utf8"),
        )
        .expect("json");
        // SAFETY: freed once.
        unsafe { tessera_ios_string_free(refused_ptr) };
        assert_eq!(refused["ok"], false);
        assert_eq!(refused["lossyEncoding"], true);
        assert_eq!(
            fs::read(&file_path).expect("original untouched"),
            b"hello\n"
        );

        // Confirming lossy save proceeds and writes replacement byte.
        // SAFETY: valid buffers and binding.
        let allowed_ptr = unsafe {
            tessera_ios_write_bound_json(
                path_str.as_ptr(),
                path_str.len(),
                &mut binding,
                emoji_body.as_ptr(),
                emoji_body.len(),
                encoding.as_ptr(),
                eol.as_ptr(),
                std::ptr::null(),
                true,
            )
        };
        // SAFETY: valid JSON C string.
        let allowed: serde_json::Value = serde_json::from_str(
            unsafe { CStr::from_ptr(allowed_ptr) }
                .to_str()
                .expect("utf8"),
        )
        .expect("json");
        // SAFETY: freed once.
        unsafe { tessera_ios_string_free(allowed_ptr) };
        // SAFETY: freed once.
        unsafe { tessera_ios_binding_free(binding) };
        assert_eq!(allowed["ok"], true);
        assert_eq!(fs::read(&file_path).expect("written"), b"hello ?\n");
    }

    #[test]
    fn line_transforms_sort_trim_dedup_and_strip_blank() {
        assert_eq!(
            transform_lines("b  \na\t\na\n\n", "trim_trailing", "UTF-8", "LF", &[])
                .expect("trim")
                .text,
            "b\na\na\n\n"
        );
        assert_eq!(
            transform_lines("c\na\nb\n", "sort_asc", "UTF-8", "LF", &[])
                .expect("sort")
                .text,
            "a\nb\nc\n"
        );
        assert_eq!(
            transform_lines("a\na\nb\n", "dedup_consecutive", "UTF-8", "LF", &[])
                .expect("dedup")
                .text,
            "a\nb\n"
        );
        assert_eq!(
            transform_lines("a\n\n  \nb\n", "remove_empty", "UTF-8", "LF", &[])
                .expect("remove")
                .text,
            "a\nb\n"
        );
        // Desktop predicate trims only ASCII space/tab, preserving non-breaking spaces (U+00A0).
        assert_eq!(
            transform_lines("a\n\u{00A0}\n \t \nb\n", "remove_empty", "UTF-8", "LF", &[])
                .expect("preserve nbsp")
                .text,
            "a\n\u{00A0}\nb\n"
        );

        let mixed = transform_lines(
            "a \nb\nc ",
            "trim_trailing",
            "UTF-8",
            "CRLF",
            &[(4, Eol::Unix)],
        )
        .expect("mixed trim");
        assert_eq!(mixed.text, "a\nb\nc");
        assert_eq!(mixed.exceptions, vec![(3, Eol::Unix)]);
        let bytes =
            encode_document_text(&mixed.text, "UTF-8", "CRLF", mixed.exceptions).expect("encode");
        assert_eq!(bytes, b"a\r\nb\nc");
    }

    #[test]
    fn line_sort_rejects_excessive_line_count_before_allocation() {
        let many_lines = "\n".repeat(MAX_IOS_SORT_LINES + 5);
        let err = transform_lines(&many_lines, "sort_asc", "UTF-8", "LF", &[])
            .expect_err("expected sort line limit");
        assert!(err.contains("line iOS limit"), "unexpected error: {err}");
        // Streaming remove_empty does not allocate per-line vectors and handles huge blank files cleanly.
        let stripped =
            transform_lines(&many_lines, "remove_empty", "UTF-8", "LF", &[]).expect("remove_empty");
        assert!(stripped.text.is_empty());
    }

    #[test]
    fn regex_replace_all_rejects_expansion_exceeding_save_limit() {
        // 5,000 lines * 1,800 B = 9 MiB (< 10,000 matches); doubling each line to ~18 MiB sits
        // under the 32 MiB search cap yet exceeds the 16 MiB iOS save limit.
        let line = format!("{}\n", "a".repeat(1_799));
        let nine_mib = line.repeat(5_000);
        let err = regex_replace_all(&nine_mib, "^.+$", "$0$0", true, false, "UTF-8", "LF", &[])
            .expect_err("expected 16 MiB encoded save limit rejection");
        assert!(err.contains("save limit"), "unexpected error: {err}");
    }

    #[test]
    fn read_bound_rejects_oversize_ios_file() {
        let dir = tempdir().expect("tempdir");
        let oversize = dir.path().join("huge.txt");
        let file = fs::File::create(&oversize).expect("create");
        file.set_len(MAX_IOS_DOCUMENT_BYTES + 1).expect("set_len");
        let path_str = oversize.to_str().expect("utf8 path");
        let mut binding: *mut TesseraBoundFile = std::ptr::null_mut();
        // SAFETY: Valid UTF-8 path and writable `out_binding` storage.
        let ptr =
            unsafe { tessera_ios_read_bound_json(path_str.as_ptr(), path_str.len(), &mut binding) };
        assert!(binding.is_null());
        // SAFETY: Valid JSON C string allocated by `tessera_ios_read_bound_json`.
        let parsed: serde_json::Value =
            serde_json::from_str(unsafe { CStr::from_ptr(ptr) }.to_str().expect("utf8"))
                .expect("json");
        // SAFETY: Freed once.
        unsafe { tessera_ios_string_free(ptr) };
        assert_eq!(parsed["ok"], false);
        assert!(
            parsed["error"].as_str().is_some_and(|msg| !msg.is_empty()),
            "expected size-limit error, got {parsed:?}"
        );
    }

    #[test]
    fn regex_replace_all_aborts_cleanly_at_output_size_budget() {
        let input = "a".repeat(5_000);
        let growth = "x".repeat(10_000);
        let err = regex_replace_all(&input, "a", &growth, true, false, "UTF-8", "LF", &[])
            .expect_err("expected byte output budget rejection");
        assert!(err.contains("byte output limit"), "unexpected error: {err}");
    }

    #[test]
    fn reconcile_range_edit_handles_return_vs_paste_and_adjacent_mixed_breaks() {
        // Text `"a\n\nb"` with LF default and second break marked Mac (`\r`): deleting first break
        // keeps the Mac exception shifted onto offset 1 (`"a\rb"`).
        let deleted_first =
            reconcile_range_edit(1, 2, "", "LF", &[(2, Eol::Mac)], false, false, true)
                .expect("delete first");
        assert_eq!(deleted_first.widen_before, 0);
        assert_eq!(deleted_first.widen_after, 0);
        assert_eq!(deleted_first.text, "");
        assert_eq!(deleted_first.exceptions, vec![(1, Eol::Mac)]);

        // Text `"a\rb\nc\n"` (LF default, `(1, Mac)`): deleting `"b"` (`2..3`) sits between a
        // lone CR (`1`) and a lone LF (`3`) and must coalesce into a single `\r\n` break.
        let coalesced = reconcile_range_edit(2, 3, "", "LF", &[(1, Eol::Mac)], false, true, true)
            .expect("coalesce cr + lf");
        assert_eq!(coalesced.widen_before, 1);
        assert_eq!(coalesced.widen_after, 1);
        assert_eq!(coalesced.text, "\n");
        assert_eq!(coalesced.exceptions, vec![(1, Eol::Windows)]);
        let encoded =
            encode_document_text("a\nc\n", "UTF-8", "LF", coalesced.exceptions).expect("encode");
        assert_eq!(encoded, b"a\r\nc\n");

        // Keyboard Return (`preserve_breaks = false`) in a CRLF document inserts configured EOL
        // without creating a stray LF exception.
        let typed_return = reconcile_range_edit(1, 1, "\n", "CRLF", &[], false, false, false)
            .expect("return in CRLF");
        assert_eq!(typed_return.text, "\n");
        assert!(typed_return.exceptions.is_empty());

        // Pasting `"x\r\ny\rz"` (`preserve_breaks = true`) normalizes raw CR and keeps break exceptions.
        let pasted = reconcile_range_edit(1, 2, "x\r\ny\rz", "LF", &[], true, false, false)
            .expect("paste mixed");
        assert_eq!(pasted.text, "x\ny\nz");
        assert!(!pasted.text.contains('\r'));
        assert_eq!(pasted.exceptions, vec![(2, Eol::Windows), (4, Eol::Mac)]);
    }

    #[test]
    fn write_bound_rejects_utf16_expansion_past_ios_limit() {
        let dir = tempdir().expect("tempdir");
        let file_path = dir.path().join("expand.txt");
        let original = b"seed\n";
        fs::write(&file_path, original).expect("seed");
        let big_ascii = "a".repeat((MAX_IOS_DOCUMENT_BYTES as usize / 2) + 128);
        let path_str = file_path.to_str().expect("utf8 path");
        let encoding = CString::new("UTF-16 LE").expect("cstr");
        let eol = CString::new("LF").expect("cstr");
        let mut binding: *mut TesseraBoundFile = std::ptr::null_mut();
        // SAFETY: Valid pointers and buffers for this FFI call.
        let ptr = unsafe {
            tessera_ios_write_bound_json(
                path_str.as_ptr(),
                path_str.len(),
                &mut binding,
                big_ascii.as_ptr(),
                big_ascii.len(),
                encoding.as_ptr(),
                eol.as_ptr(),
                std::ptr::null(),
                false,
            )
        };
        // SAFETY: Valid JSON C string returned by `tessera_ios_write_bound_json`.
        let parsed: serde_json::Value =
            serde_json::from_str(unsafe { CStr::from_ptr(ptr) }.to_str().expect("utf8"))
                .expect("json");
        // SAFETY: Freed once.
        unsafe { tessera_ios_string_free(ptr) };
        assert_eq!(parsed["ok"], false);
        assert!(
            parsed["error"]
                .as_str()
                .is_some_and(|msg| msg.contains("limit")),
            "expected write size limit error, got {parsed:?}"
        );
        assert!(binding.is_null());
        assert_eq!(fs::read(&file_path).expect("read"), original);
    }

    #[test]
    fn line_transforms_preserve_blank_lines_across_cr_lf_adjacency_round_trip() {
        let to_eols = |raw: &[(usize, &'static str)]| -> Vec<(usize, Eol)> {
            raw.iter()
                .map(|&(at, label)| (at, parse_eol(label).expect("valid eol")))
                .collect()
        };

        // Trimming `"a\r \nb"` removes `" "` between `\r` and `\n`, which must emit an extra `\r`
        // (promoting the empty line break to `\r\n`) so reloading preserves all 3 lines.
        let trimmed_doc = decode_document_bytes(b"a\r \nb").expect("decode trim source");
        let trimmed_eols = to_eols(&trimmed_doc.exceptions);
        let trimmed = transform_lines(
            &trimmed_doc.text,
            "trim_trailing",
            &trimmed_doc.encoding,
            trimmed_doc.eol,
            &trimmed_eols,
        )
        .expect("trim");
        assert_eq!(trimmed.text, "a\n\nb");
        let trimmed_bytes = encode_document_text(
            &trimmed.text,
            &trimmed_doc.encoding,
            trimmed_doc.eol,
            trimmed.exceptions,
        )
        .expect("encode trimmed");
        assert_eq!(trimmed_bytes, b"a\r\r\nb");
        let reloaded_trimmed = decode_document_bytes(&trimmed_bytes).expect("reload trimmed");
        assert_eq!(reloaded_trimmed.text, "a\n\nb");

        // Sorting `b"\n0\r1\n"` descending moves the trailing blank LF line immediately after `"0\r"`,
        // which must promote its break to CRLF so the blank line survives encode -> decode.
        let sort_doc = decode_document_bytes(b"\n0\r1\n").expect("decode sort source");
        let sort_eols = to_eols(&sort_doc.exceptions);
        let sorted = transform_lines(
            &sort_doc.text,
            "sort_desc",
            &sort_doc.encoding,
            sort_doc.eol,
            &sort_eols,
        )
        .expect("sort desc");
        assert_eq!(sorted.text, "1\n0\n\n");
        let sorted_bytes = encode_document_text(
            &sorted.text,
            &sort_doc.encoding,
            sort_doc.eol,
            sorted.exceptions,
        )
        .expect("encode sorted");
        assert_eq!(sorted_bytes, b"1\n0\r\r\n");
        let reloaded_sorted = decode_document_bytes(&sorted_bytes).expect("reload sorted");
        assert_eq!(reloaded_sorted.text, "1\n0\n\n");
    }

    #[test]
    fn regex_replace_all_preserves_embedded_nul_in_capture() {
        let outcome = regex_replace_all("a\0b", "(a.b)", "$1", true, true, "UTF-8", "LF", &[])
            .expect("replace succeeds");
        assert_eq!(outcome.text.as_bytes(), b"a\0b");
        assert_eq!(outcome.count, 1);
    }

    #[test]
    fn reconcile_multi_range_edit_coalesces_cr_lf_across_disjoint_ranges() {
        // Disk bytes: `\rX\nY` (`\nX\nY` with `(0, CR)` in LF default).
        // Deleting `\r` (0..1) and `X` (1..2) simultaneously must coalesce and leave `\nY` (`Y`? NO, `\nY`!).
        let outcome = reconcile_multi_range_edit(
            "\nX\nY",
            "LF",
            &[(0, Eol::Mac)],
            &[
                MultiRangeEditInput {
                    byte_start: 0,
                    byte_end: 1,
                    replacement: String::new(),
                    preserve_breaks: false,
                },
                MultiRangeEditInput {
                    byte_start: 1,
                    byte_end: 2,
                    replacement: String::new(),
                    preserve_breaks: false,
                },
            ],
        )
        .expect("reconcile");
        assert_eq!(outcome.exceptions, Vec::<(usize, Eol)>::new());
        assert_eq!(
            outcome.segments,
            vec![MultiRangeSegment {
                byte_start: 0,
                byte_end: 3,
                text: "\n".to_owned(),
                local_exceptions: Vec::new(),
            }]
        );

        // Deleting `X` (1..2) and `Y` (3..4) joins `\r` and `\n` into `\r\n`.
        let joined = reconcile_multi_range_edit(
            "\nX\nY",
            "LF",
            &[(0, Eol::Mac)],
            &[
                MultiRangeEditInput {
                    byte_start: 1,
                    byte_end: 2,
                    replacement: String::new(),
                    preserve_breaks: false,
                },
                MultiRangeEditInput {
                    byte_start: 3,
                    byte_end: 4,
                    replacement: String::new(),
                    preserve_breaks: false,
                },
            ],
        )
        .expect("reconcile join");
        assert_eq!(joined.exceptions, vec![(0, Eol::Windows)]);
        assert_eq!(
            joined.segments,
            vec![MultiRangeSegment {
                byte_start: 0,
                byte_end: 4,
                text: "\n".to_owned(),
                local_exceptions: vec![(0, Eol::Windows)],
            }]
        );
    }

    #[test]
    fn write_bound_reports_directory_not_writable_in_read_only_dir() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = tempdir().expect("tempdir");
        let file_path = dir.path().join("doc.txt");
        fs::write(&file_path, b"hello\n").expect("seed");
        let mut cur_binding: *mut TesseraBoundFile = std::ptr::null_mut();
        let path_str = file_path.to_str().expect("utf8 path");
        // SAFETY: Valid pointers for read_bound.
        let read_ptr = unsafe {
            tessera_ios_read_bound_json(path_str.as_ptr(), path_str.len(), &mut cur_binding)
        };
        // SAFETY: Freed once.
        unsafe { tessera_ios_string_free(read_ptr) };
        assert!(!cur_binding.is_null());

        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o555)).expect("chmod 0o555");
        let encoding = CString::new("UTF-8").expect("cstr");
        let eol = CString::new("LF").expect("cstr");
        let new_text = "updated\n";
        // SAFETY: Valid buffers and exclusive `cur_binding` slot.
        let write_ptr = unsafe {
            tessera_ios_write_bound_json(
                path_str.as_ptr(),
                path_str.len(),
                &mut cur_binding,
                new_text.as_ptr(),
                new_text.len(),
                encoding.as_ptr(),
                eol.as_ptr(),
                std::ptr::null(),
                false,
            )
        };
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).expect("restore 0o755");
        // SAFETY: Valid JSON string returned by write_bound.
        let parsed: serde_json::Value =
            serde_json::from_str(unsafe { CStr::from_ptr(write_ptr) }.to_str().expect("utf8"))
                .expect("json");
        // SAFETY: Freed once.
        unsafe {
            tessera_ios_string_free(write_ptr);
            tessera_ios_binding_free(cur_binding);
        }
        assert_eq!(parsed["ok"], false);
        assert_eq!(parsed["directoryNotWritable"], true);
        assert_eq!(fs::read(&file_path).expect("read"), b"hello\n");
    }

    #[test]
    fn decode_rejects_excessive_line_breaks_before_allocating_metadata() {
        let too_many_breaks = vec![b'\n'; MAX_IOS_LINE_BREAKS + 10];
        let err = decode_document_bytes(&too_many_breaks).expect_err("rejects break flood");
        assert!(err.contains("line break"), "unexpected error: {err}");

        // Alternating `\r\n` + `\n` keeps total breaks below MAX_IOS_LINE_BREAKS while producing
        // `> MAX_IOS_EOL_EXCEPTIONS` mixed-EOL exception records.
        let mut mixed = b"\r\n".to_vec();
        for i in 0..=MAX_IOS_EOL_EXCEPTIONS {
            if i % 2 == 0 {
                mixed.extend_from_slice(b"a\n");
            } else {
                mixed.extend_from_slice(b"b\r");
            }
        }
        let exc_err = decode_document_bytes(&mixed).expect_err("rejects excessive exceptions");
        assert!(
            exc_err.contains("mixed line-ending"),
            "unexpected exception limit error: {exc_err}"
        );
    }

    #[test]
    fn write_bound_rejects_line_breaks_past_reopen_limit() {
        let dir = tempdir().expect("tempdir");
        let file_path = dir.path().join("too-many-lines.txt");
        let original = b"keep-me\n";
        fs::write(&file_path, original).expect("seed");
        let too_many = "\n".repeat(MAX_IOS_LINE_BREAKS + 1);
        let path_str = file_path.to_str().expect("utf8 path");
        let encoding = CString::new("UTF-8").expect("cstr");
        let eol = CString::new("LF").expect("cstr");
        let mut binding: *mut TesseraBoundFile = std::ptr::null_mut();
        // SAFETY: Valid buffers and pointers for write_bound.
        let ptr = unsafe {
            tessera_ios_write_bound_json(
                path_str.as_ptr(),
                path_str.len(),
                &mut binding,
                too_many.as_ptr(),
                too_many.len(),
                encoding.as_ptr(),
                eol.as_ptr(),
                std::ptr::null(),
                false,
            )
        };
        // SAFETY: Valid JSON C string returned by `tessera_ios_write_bound_json`.
        let parsed: serde_json::Value =
            serde_json::from_str(unsafe { CStr::from_ptr(ptr) }.to_str().expect("utf8"))
                .expect("json");
        // SAFETY: Freed once.
        unsafe { tessera_ios_string_free(ptr) };
        assert_eq!(parsed["ok"], false);
        assert!(
            parsed["error"]
                .as_str()
                .is_some_and(|msg| msg.contains("line break")),
            "unexpected line break limit error: {parsed:?}"
        );
        assert!(binding.is_null());
        assert_eq!(fs::read(&file_path).expect("read"), original);
    }

    #[test]
    fn write_bound_guards_bomless_utf16_reopen_autodetection() {
        let dir = tempdir().expect("tempdir");
        let file_path = dir.path().join("bomless-utf16.txt");
        let ascii_utf16 = encode(
            "ab",
            &Format {
                mode: UniMode::Utf16LeNoBom,
                code_page: None,
                eol: Some(Eol::Unix),
                exceptions: Vec::new(),
            },
        )
        .expect("encode ascii");
        fs::write(&file_path, &ascii_utf16).expect("seed");
        let decoded = decode_document_bytes(&ascii_utf16).expect("decode seed");
        assert_eq!(decoded.encoding, "UTF-16 LE No BOM");

        let path_str = file_path.to_str().expect("utf8 path");
        let encoding_bomless = CString::new("UTF-16 LE No BOM").expect("cstr");
        let eol = CString::new("LF").expect("cstr");

        // ASCII edit remains autodetectable as UTF-16 LE No BOM and saves cleanly.
        let mut binding: *mut TesseraBoundFile = std::ptr::null_mut();
        let ascii_edit = "cd";
        // SAFETY: Valid buffers and pointers.
        let ok_ptr = unsafe {
            tessera_ios_write_bound_json(
                path_str.as_ptr(),
                path_str.len(),
                &mut binding,
                ascii_edit.as_ptr(),
                ascii_edit.len(),
                encoding_bomless.as_ptr(),
                eol.as_ptr(),
                std::ptr::null(),
                false,
            )
        };
        // SAFETY: Valid JSON returned by write_bound.
        let ok_parsed: serde_json::Value =
            serde_json::from_str(unsafe { CStr::from_ptr(ok_ptr) }.to_str().expect("utf8"))
                .expect("json");
        // SAFETY: Freed once.
        unsafe { tessera_ios_string_free(ok_ptr) };
        assert_eq!(ok_parsed["ok"], true);

        // Prepending U+0100 makes the leading byte 0x00, defeating Notepad++'s BOM-less detector.
        let non_ascii = "Āab";
        // SAFETY: Valid buffers and exclusive binding.
        let blocked_ptr = unsafe {
            tessera_ios_write_bound_json(
                path_str.as_ptr(),
                path_str.len(),
                &mut binding,
                non_ascii.as_ptr(),
                non_ascii.len(),
                encoding_bomless.as_ptr(),
                eol.as_ptr(),
                std::ptr::null(),
                false,
            )
        };
        // SAFETY: Valid JSON returned by write_bound.
        let blocked_parsed: serde_json::Value = serde_json::from_str(
            unsafe { CStr::from_ptr(blocked_ptr) }
                .to_str()
                .expect("utf8"),
        )
        .expect("json");
        // SAFETY: Freed once.
        unsafe { tessera_ios_string_free(blocked_ptr) };
        assert_eq!(blocked_parsed["ok"], false);
        assert_eq!(blocked_parsed["lossyEncoding"], true);
        assert_eq!(fs::read(&file_path).expect("unchanged bytes"), b"c\0d\0");

        // Promoting to UTF-16 LE (with BOM) saves and reopens losslessly.
        let encoding_bom = CString::new("UTF-16 LE").expect("cstr");
        // SAFETY: Valid buffers and exclusive binding.
        let bom_ptr = unsafe {
            tessera_ios_write_bound_json(
                path_str.as_ptr(),
                path_str.len(),
                &mut binding,
                non_ascii.as_ptr(),
                non_ascii.len(),
                encoding_bom.as_ptr(),
                eol.as_ptr(),
                std::ptr::null(),
                false,
            )
        };
        // SAFETY: Valid JSON returned by write_bound.
        let bom_parsed: serde_json::Value =
            serde_json::from_str(unsafe { CStr::from_ptr(bom_ptr) }.to_str().expect("utf8"))
                .expect("json");
        // SAFETY: Freed once.
        unsafe {
            tessera_ios_string_free(bom_ptr);
            tessera_ios_binding_free(binding);
        }
        assert_eq!(bom_parsed["ok"], true);
        let reopened =
            decode_document_bytes(&fs::read(&file_path).expect("read bom")).expect("reopen");
        assert_eq!(reopened.encoding, "UTF-16 LE");
        assert_eq!(reopened.text, non_ascii);
        assert!(reopened.lossless);
    }

    #[test]
    fn write_bound_checks_reopen_fidelity_on_final_encoded_bytes() {
        let dir = tempdir().expect("tempdir");

        // 1. BOM-less UTF-16 LE with CRLF keeps 3/5 ASCII units (`A\r\nĀĀ`), which fails an LF-only
        // preflight (2/4 ASCII units) yet cleanly autodetects and reopens on the real CRLF bytes.
        let utf16_path = dir.path().join("crlf-bomless.txt");
        let seed_utf16 = encode(
            "AB\nĀĀ",
            &Format {
                mode: UniMode::Utf16LeNoBom,
                code_page: None,
                eol: Some(Eol::Windows),
                exceptions: Vec::new(),
            },
        )
        .expect("encode seed");
        fs::write(&utf16_path, &seed_utf16).expect("seed");
        let mut binding: *mut TesseraBoundFile = std::ptr::null_mut();
        let path_str = utf16_path.to_str().expect("utf8 path");
        let enc_bomless = CString::new("UTF-16 LE No BOM").expect("cstr");
        let eol_crlf = CString::new("CRLF").expect("cstr");
        let edited = "A\nĀĀ";
        // SAFETY: Valid buffers and pointers.
        let ok_ptr = unsafe {
            tessera_ios_write_bound_json(
                path_str.as_ptr(),
                path_str.len(),
                &mut binding,
                edited.as_ptr(),
                edited.len(),
                enc_bomless.as_ptr(),
                eol_crlf.as_ptr(),
                std::ptr::null(),
                false,
            )
        };
        // SAFETY: Valid JSON returned by write_bound.
        let ok_parsed: serde_json::Value =
            serde_json::from_str(unsafe { CStr::from_ptr(ok_ptr) }.to_str().expect("utf8"))
                .expect("json");
        // SAFETY: Freed once.
        unsafe {
            tessera_ios_string_free(ok_ptr);
            tessera_ios_binding_free(binding);
        }
        assert_eq!(
            ok_parsed["ok"], true,
            "expected CRLF UTF-16 LE No BOM save to pass: {ok_parsed:?}"
        );
        let reopened_utf16 =
            decode_document_bytes(&fs::read(&utf16_path).expect("read crlf")).expect("reopen");
        assert_eq!(reopened_utf16.encoding, "UTF-16 LE No BOM");
        assert_eq!(reopened_utf16.eol, "CRLF");
        assert_eq!(reopened_utf16.text, edited);

        // 2. Windows-1252 text whose bytes form a UTF-8 BOM (`ï»¿hello` -> EF BB BF ...) is refused
        // when `allow_lossy` is false, and succeeds cleanly once converted to UTF-8.
        let legacy_path = dir.path().join("ambiguous-1252.txt");
        let seed_legacy = b"plain\n";
        fs::write(&legacy_path, seed_legacy).expect("seed legacy");
        let legacy_path_str = legacy_path.to_str().expect("utf8 path");
        let enc_1252 = CString::new("Windows-1252").expect("cstr");
        let eol_lf = CString::new("LF").expect("cstr");
        let ambiguous = "ï»¿hello\n";
        let mut legacy_binding: *mut TesseraBoundFile = std::ptr::null_mut();
        // SAFETY: Valid buffers and pointers.
        let blocked_ptr = unsafe {
            tessera_ios_write_bound_json(
                legacy_path_str.as_ptr(),
                legacy_path_str.len(),
                &mut legacy_binding,
                ambiguous.as_ptr(),
                ambiguous.len(),
                enc_1252.as_ptr(),
                eol_lf.as_ptr(),
                std::ptr::null(),
                false,
            )
        };
        // SAFETY: Valid JSON returned by write_bound.
        let blocked_parsed: serde_json::Value = serde_json::from_str(
            unsafe { CStr::from_ptr(blocked_ptr) }
                .to_str()
                .expect("utf8"),
        )
        .expect("json");
        // SAFETY: Freed once.
        unsafe { tessera_ios_string_free(blocked_ptr) };
        assert_eq!(blocked_parsed["ok"], false);
        assert_eq!(blocked_parsed["lossyEncoding"], true);
        assert_eq!(fs::read(&legacy_path).expect("unchanged"), seed_legacy);

        let enc_utf8 = CString::new("UTF-8").expect("cstr");
        // SAFETY: Valid buffers and pointers.
        let utf8_ptr = unsafe {
            tessera_ios_write_bound_json(
                legacy_path_str.as_ptr(),
                legacy_path_str.len(),
                &mut legacy_binding,
                ambiguous.as_ptr(),
                ambiguous.len(),
                enc_utf8.as_ptr(),
                eol_lf.as_ptr(),
                std::ptr::null(),
                false,
            )
        };
        // SAFETY: Valid JSON returned by write_bound.
        let utf8_parsed: serde_json::Value =
            serde_json::from_str(unsafe { CStr::from_ptr(utf8_ptr) }.to_str().expect("utf8"))
                .expect("json");
        // SAFETY: Freed once.
        unsafe {
            tessera_ios_string_free(utf8_ptr);
            tessera_ios_binding_free(legacy_binding);
        }
        assert_eq!(utf8_parsed["ok"], true);
        let reopened_legacy =
            decode_document_bytes(&fs::read(&legacy_path).expect("read utf8")).expect("reopen");
        assert_eq!(reopened_legacy.text, ambiguous);
    }

    #[test]
    fn regex_search_handles_overlapping_backward_lookbehind_matches() {
        let text = "😀 aaaa";
        let outcome =
            regex_search(text, r"(?<=\Ka)a", false, false, "LF", &[]).expect("search succeeds");
        assert!(!outcome.truncated);
        assert_eq!(outcome.matches.len(), 3);
        let utf16_ranges: Vec<(usize, usize)> = outcome
            .matches
            .iter()
            .map(|m| (m.utf16_start, m.utf16_end))
            .collect();
        // `😀` (2 UTF-16 units) + `' '` (1) => `(?<=\Ka)a` emits overlapping 2-unit spans starting at UTF-16 index 3.
        assert_eq!(utf16_ranges, vec![(3, 5), (4, 6), (5, 7)]);
    }
}
