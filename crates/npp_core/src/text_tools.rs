//! Tessera-only text transformations, regex extraction/filtering/sorting, CSV/TSV column
//! manipulation, Canonize batch replacement, styled HTML/RTF export, and canonical hex dump
//! (`docs/specs/bbedit-features/spec.md`). Pure Rust with no Zed or GPUI dependency.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::ops::Range;

use npp_regex::{EditSource, EmptyMatch, FindFlags, SearchDocument};
use unicode_normalization::UnicodeNormalization as _;

use crate::search::{Error as SearchError, Mode, Operation, Options, Searcher};

/// Which gremlin classes [`zap_gremlins`] targets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ZapTarget {
    pub non_ascii: bool,
    pub control: bool,
    pub null_bytes: bool,
    pub zero_width: bool,
}

impl Default for ZapTarget {
    fn default() -> Self {
        Self {
            non_ascii: false,
            control: true,
            null_bytes: true,
            zero_width: true,
        }
    }
}

/// How [`zap_gremlins`] disposes of each matched gremlin.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ZapMode {
    #[default]
    Delete,
    ReplaceWithEscape,
    ReplaceWithChar(char),
}

/// Outcome of [`zap_gremlins`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ZapOutcome {
    pub text: String,
    pub count: usize,
}

fn is_zero_width_or_format(c: char) -> bool {
    matches!(
        c as u32,
        0x00AD
            | 0x061C
            | 0x180E
            | 0x200B..=0x200F
            | 0x202A..=0x202E
            | 0x2060..=0x2069
            | 0xFEFF
    )
}

fn is_gremlin(c: char, target: ZapTarget) -> bool {
    if c == '\0' {
        return target.null_bytes;
    }
    if c == '\n' || c == '\r' || c == '\t' {
        return false;
    }
    if target.zero_width && is_zero_width_or_format(c) {
        return true;
    }
    if target.control && c.is_control() {
        return true;
    }
    target.non_ascii && !c.is_ascii()
}

/// Removes or replaces non-ASCII, control, NUL, and zero-width/format characters.
pub fn zap_gremlins(input: &str, target: ZapTarget, mode: ZapMode) -> ZapOutcome {
    let mut out = String::with_capacity(input.len());
    let mut count = 0usize;
    for c in input.chars() {
        if is_gremlin(c, target) {
            count += 1;
            match mode {
                ZapMode::Delete => {}
                ZapMode::ReplaceWithChar(rep) => out.push(rep),
                ZapMode::ReplaceWithEscape => {
                    let code = c as u32;
                    if code <= 0xFF {
                        let _ = write!(out, "\\x{code:02X}");
                    } else {
                        let _ = write!(out, "\\u{{{code:04X}}}");
                    }
                }
            }
        } else {
            out.push(c);
        }
    }
    ZapOutcome { text: out, count }
}

/// All 19 pure text transform operations shared by Tessera's UI and Shortcuts `TransformText`.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransformOp {
    UpperCase = 0,
    LowerCase = 1,
    TitleCase = 2,
    WordCase = 3,
    SentenceCase = 4,
    LineCase = 5,
    AlternateCase = 6,
    StripTrailingWhitespace = 7,
    RemoveBlankLines = 8,
    RemoveLineBreaks = 9,
    EnsureLineBreakAtEof = 10,
    NormalizeLineEndings = 11,
    NormalizeSpaces = 12,
    EducateQuotes = 13,
    StraightenQuotes = 14,
    PrecomposeUnicode = 15,
    DecomposeUnicode = 16,
    StripDiacriticals = 17,
    ConvertToAscii = 18,
}

impl TransformOp {
    pub fn from_u32(value: u32) -> Option<Self> {
        Some(match value {
            0 => Self::UpperCase,
            1 => Self::LowerCase,
            2 => Self::TitleCase,
            3 => Self::WordCase,
            4 => Self::SentenceCase,
            5 => Self::LineCase,
            6 => Self::AlternateCase,
            7 => Self::StripTrailingWhitespace,
            8 => Self::RemoveBlankLines,
            9 => Self::RemoveLineBreaks,
            10 => Self::EnsureLineBreakAtEof,
            11 => Self::NormalizeLineEndings,
            12 => Self::NormalizeSpaces,
            13 => Self::EducateQuotes,
            14 => Self::StraightenQuotes,
            15 => Self::PrecomposeUnicode,
            16 => Self::DecomposeUnicode,
            17 => Self::StripDiacriticals,
            18 => Self::ConvertToAscii,
            _ => return None,
        })
    }
}

fn is_combining_mark(c: char) -> bool {
    let cp = c as u32;
    matches!(
        cp,
        0x0300..=0x036F
            | 0x1AB0..=0x1AFF
            | 0x1DC0..=0x1DFF
            | 0x20D0..=0x20FF
            | 0xFE20..=0xFE2F
    )
}

fn strip_diacriticals(input: &str) -> String {
    input
        .nfd()
        .filter(|&c| !is_combining_mark(c))
        .nfc()
        .collect()
}

fn convert_to_ascii(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for c in input.nfd() {
        if is_combining_mark(c) {
            continue;
        }
        match c {
            c if c.is_ascii() => out.push(c),
            '\u{00A0}' | '\u{2000}'..='\u{200A}' | '\u{202F}' | '\u{205F}' | '\u{3000}' => {
                out.push(' ')
            }
            '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}' => out.push('\''),
            '\u{201C}' | '\u{201D}' | '\u{201E}' | '\u{201F}' => out.push('"'),
            '\u{2013}' => out.push('-'),
            '\u{2014}' => out.push_str("--"),
            '\u{2026}' => out.push_str("..."),
            '\u{00DF}' => out.push_str("ss"),
            '\u{00C6}' => out.push_str("AE"),
            '\u{00E6}' => out.push_str("ae"),
            '\u{0152}' => out.push_str("OE"),
            '\u{0153}' => out.push_str("oe"),
            '\u{00D8}' => out.push('O'),
            '\u{00F8}' => out.push('o'),
            '\u{0141}' => out.push('L'),
            '\u{0142}' => out.push('l'),
            '\u{00D7}' => out.push('x'),
            '\u{00F7}' => out.push('/'),
            '\u{00A9}' => out.push_str("(c)"),
            '\u{00AE}' => out.push_str("(R)"),
            '\u{2122}' => out.push_str("(TM)"),
            _ => {}
        }
    }
    out
}

fn normalize_spaces(input: &str) -> String {
    input
        .chars()
        .map(|c| match c {
            '\u{00A0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200A}'
            | '\u{202F}'
            | '\u{205F}'
            | '\u{3000}' => ' ',
            other => other,
        })
        .collect()
}

fn straighten_quotes(input: &str) -> String {
    input
        .chars()
        .map(|c| match c {
            '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}' => '\'',
            '\u{201C}' | '\u{201D}' | '\u{201E}' | '\u{201F}' => '"',
            other => other,
        })
        .collect()
}

fn educate_quotes(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev: Option<char> = None;
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        let next = chars.peek().copied();
        let opening = prev.is_none_or(|p| {
            p.is_whitespace() || matches!(p, '(' | '[' | '{' | '-' | '\u{2013}' | '\u{2014}')
        });
        match c {
            '"' => out.push(if opening { '\u{201C}' } else { '\u{201D}' }),
            '\'' => {
                let apostrophe = prev.is_some_and(char::is_alphanumeric)
                    && next.is_some_and(char::is_alphanumeric);
                if apostrophe || !opening {
                    out.push('\u{2019}');
                } else {
                    out.push('\u{2018}');
                }
            }
            other => out.push(other),
        }
        prev = Some(c);
    }
    out
}

fn capitalize_word_case(input: &str, title_minor: bool) -> String {
    const MINOR: &[&str] = &[
        "a", "an", "and", "as", "at", "but", "by", "for", "if", "in", "nor", "of", "on", "or",
        "per", "the", "to", "via",
    ];
    let mut out = String::with_capacity(input.len());
    let mut word = String::new();
    let mut at_line_start = true;
    let flush = |word: &mut String, out: &mut String, at_line_start: &mut bool| {
        if word.is_empty() {
            return;
        }
        let lower = word.to_lowercase();
        if title_minor && !*at_line_start && MINOR.contains(&lower.as_str()) {
            out.push_str(&lower);
        } else {
            let mut chars = lower.chars();
            if let Some(first) = chars.next() {
                for up in first.to_uppercase() {
                    out.push(up);
                }
                out.push_str(chars.as_str());
            }
        }
        *at_line_start = false;
        word.clear();
    };
    for c in input.chars() {
        if c.is_alphanumeric() || c == '\'' || c == '\u{2019}' {
            word.push(c);
        } else {
            flush(&mut word, &mut out, &mut at_line_start);
            out.push(c);
            if c == '\n' || c == '\r' {
                at_line_start = true;
            }
        }
    }
    flush(&mut word, &mut out, &mut at_line_start);
    out
}

fn capitalize_sentences(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut cap_next = true;
    for c in input.chars() {
        if c.is_alphabetic() {
            if cap_next {
                for up in c.to_uppercase() {
                    out.push(up);
                }
                cap_next = false;
            } else {
                for lo in c.to_lowercase() {
                    out.push(lo);
                }
            }
        } else {
            out.push(c);
            if matches!(c, '.' | '!' | '?' | '\n' | '\r') {
                cap_next = true;
            }
        }
    }
    out
}

fn capitalize_lines(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut cap_next = true;
    for c in input.chars() {
        if c == '\n' || c == '\r' {
            out.push(c);
            cap_next = true;
        } else if cap_next && c.is_alphabetic() {
            for up in c.to_uppercase() {
                out.push(up);
            }
            cap_next = false;
        } else {
            out.push(c);
            if !c.is_whitespace() {
                cap_next = false;
            }
        }
    }
    out
}

fn alternate_case(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut upper = true;
    for c in input.chars() {
        if c.is_alphabetic() {
            if upper {
                for up in c.to_uppercase() {
                    out.push(up);
                }
            } else {
                for lo in c.to_lowercase() {
                    out.push(lo);
                }
            }
            upper = !upper;
        } else {
            out.push(c);
        }
    }
    out
}

fn iter_lines_preserving_eols(input: &str) -> impl Iterator<Item = (&str, &str)> {
    let bytes = input.as_bytes();
    let mut pos = 0usize;
    let mut emitted_empty = false;
    std::iter::from_fn(move || {
        if input.is_empty() {
            if emitted_empty {
                return None;
            }
            emitted_empty = true;
            return Some(("", ""));
        }
        if pos >= bytes.len() {
            return None;
        }
        match memchr::memchr2(b'\r', b'\n', &bytes[pos..]) {
            Some(rel) => {
                let at = pos + rel;
                let eol_end = if bytes[at] == b'\r' && bytes.get(at + 1) == Some(&b'\n') {
                    at + 2
                } else {
                    at + 1
                };
                let item = (&input[pos..at], &input[at..eol_end]);
                pos = eol_end;
                Some(item)
            }
            None => {
                let item = (&input[pos..], "");
                pos = bytes.len();
                Some(item)
            }
        }
    })
}

fn split_lines_preserving_eols(input: &str) -> Vec<(&str, &str)> {
    iter_lines_preserving_eols(input).collect()
}

fn detect_eol(input: &str) -> &'static str {
    let bytes = input.as_bytes();
    match memchr::memchr2(b'\r', b'\n', bytes) {
        Some(at) if bytes[at] == b'\r' => {
            if bytes.get(at + 1) == Some(&b'\n') {
                "\r\n"
            } else {
                "\r"
            }
        }
        _ => "\n",
    }
}

/// Applies one of the 19 pure text transforms to `input`.
pub fn transform_text(input: &str, op: TransformOp) -> String {
    match op {
        TransformOp::UpperCase => input.to_uppercase(),
        TransformOp::LowerCase => input.to_lowercase(),
        TransformOp::TitleCase => capitalize_word_case(input, true),
        TransformOp::WordCase => capitalize_word_case(input, false),
        TransformOp::SentenceCase => capitalize_sentences(input),
        TransformOp::LineCase => capitalize_lines(input),
        TransformOp::AlternateCase => alternate_case(input),
        TransformOp::StripTrailingWhitespace => {
            let mut out = String::with_capacity(input.len());
            for (body, eol) in iter_lines_preserving_eols(input) {
                out.push_str(body.trim_end_matches([' ', '\t']));
                out.push_str(eol);
            }
            out
        }
        TransformOp::RemoveBlankLines => {
            let mut out = String::with_capacity(input.len());
            for (body, eol) in iter_lines_preserving_eols(input) {
                if !body.trim().is_empty() {
                    out.push_str(body);
                    out.push_str(eol);
                }
            }
            out
        }
        TransformOp::RemoveLineBreaks => {
            let mut out = String::with_capacity(input.len());
            for (idx, (body, _)) in iter_lines_preserving_eols(input).enumerate() {
                if idx > 0 && !out.ends_with(' ') && !body.is_empty() && !body.starts_with(' ') {
                    out.push(' ');
                }
                out.push_str(body);
            }
            out
        }
        TransformOp::EnsureLineBreakAtEof => {
            if input.is_empty() || input.ends_with('\n') || input.ends_with('\r') {
                input.to_owned()
            } else {
                format!("{input}{}", detect_eol(input))
            }
        }
        TransformOp::NormalizeLineEndings => {
            let eol = detect_eol(input);
            let mut out = String::with_capacity(input.len());
            for (body, sep) in iter_lines_preserving_eols(input) {
                out.push_str(body);
                if !sep.is_empty() {
                    out.push_str(eol);
                }
            }
            out
        }
        TransformOp::NormalizeSpaces => normalize_spaces(input),
        TransformOp::EducateQuotes => educate_quotes(input),
        TransformOp::StraightenQuotes => straighten_quotes(input),
        TransformOp::PrecomposeUnicode => input.nfc().collect(),
        TransformOp::DecomposeUnicode => input.nfd().collect(),
        TransformOp::StripDiacriticals => strip_diacriticals(input),
        TransformOp::ConvertToAscii => convert_to_ascii(input),
    }
}

/// Extracts every match of `query` in `input` (or formats each match with `replacement` when
/// `replacement` is non-empty: Boost format in Regex mode, unescaped in Extended mode, literal in
/// Normal mode).
pub fn extract_matches(
    input: &str,
    query: &str,
    replacement: &str,
    options: &Options,
) -> Result<Vec<String>, SearchError> {
    if query.is_empty() {
        return Ok(Vec::new());
    }
    if options.mode == Mode::Regex && !replacement.is_empty() {
        let mut doc = SearchDocument::new(input);
        let flags = FindFlags {
            match_case: options.match_case,
            whole_word: options.whole_word,
            dot_matches_newline: options.dot_matches_newline,
            empty_match: EmptyMatch::NotAfterMatch,
            allow_empty_at_start: false,
            skip_crlf_as_one: true,
        };
        let len = input.len() as isize;
        let mut pos = 0isize;
        let mut out = Vec::new();
        while pos <= len {
            let Some(found) = doc.find(query, pos, len, flags)? else {
                break;
            };
            let formatted = doc.format_all(replacement)?;
            out.push(formatted);
            pos = if found.is_empty() {
                next_char_step(input, found.end)
            } else {
                found.end as isize
            };
            if pos > len {
                break;
            }
        }
        return Ok(out);
    }
    let mut searcher = Searcher::new(input);
    let opts = Options {
        in_selection: false,
        ..options.clone()
    };
    let hits = searcher.find_all(query, &opts, 0..0)?;
    if replacement.is_empty() {
        return Ok(hits
            .into_iter()
            .filter_map(|r| input.get(r).map(str::to_owned))
            .collect());
    }
    let mut out = Vec::with_capacity(hits.len());
    for r in hits {
        if let Some(slice) = input.get(r) {
            let mut sub = Searcher::new(slice);
            let _ = sub.replace_all(query, replacement, &opts, 0..0)?;
            out.push(sub.text().to_owned());
        }
    }
    Ok(out)
}

/// One regex match with its `$0` full match and `$1..` capture groups (for Pattern Playground).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegexMatchCaptures {
    pub full: String,
    pub groups: Vec<String>,
}

/// Finds up to `limit` Boost.Regex matches in `input`, returning `$0` and non-empty `$1..$9` captures.
pub fn find_regex_captures(
    input: &str,
    pattern: &str,
    match_case: bool,
    dot_matches_newline: bool,
    limit: usize,
) -> Result<(usize, Vec<RegexMatchCaptures>), SearchError> {
    if pattern.is_empty() {
        return Ok((0, Vec::new()));
    }
    let mut doc = SearchDocument::new(input);
    let flags = FindFlags {
        match_case,
        whole_word: false,
        dot_matches_newline,
        empty_match: EmptyMatch::NotAfterMatch,
        allow_empty_at_start: false,
        skip_crlf_as_one: true,
    };
    let len = input.len() as isize;
    let mut pos = 0isize;
    let mut total = 0usize;
    let mut shown = Vec::new();
    while pos <= len {
        let Some(found) = doc.find(pattern, pos, len, flags)? else {
            break;
        };
        total += 1;
        if shown.len() < limit {
            let full = input.get(found.clone()).unwrap_or_default().to_owned();
            let mut groups = Vec::new();
            for g in 1..=9 {
                let expr = format!("${g}");
                if let Ok(val) = doc.format_all(&expr)
                    && !val.is_empty()
                {
                    groups.push(format!("${g}={val}"));
                }
            }
            shown.push(RegexMatchCaptures { full, groups });
        }
        pos = if found.is_empty() {
            next_char_step(input, found.end)
        } else {
            found.end as isize
        };
        if pos > len {
            break;
        }
    }
    Ok((total, shown))
}

fn next_char_step(text: &str, offset: usize) -> isize {
    if offset >= text.len() {
        return (text.len() + 1) as isize;
    }
    if text.as_bytes().get(offset..offset + 2) == Some(b"\r\n") {
        return (offset + 2) as isize;
    }
    let ch_len = text[offset..].chars().next().map_or(1, char::len_utf8);
    (offset + ch_len) as isize
}

/// Which lines [`process_lines_containing`] keeps or removes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineAction {
    ExtractMatching,
    DeleteMatching,
    ExtractNonMatching,
    DeleteNonMatching,
}

/// Filters lines in `input` that match (or do not match) `query` under `options`.
pub fn process_lines_containing(
    input: &str,
    query: &str,
    options: &Options,
    action: LineAction,
) -> Result<String, SearchError> {
    if query.is_empty() {
        return Ok(match action {
            LineAction::ExtractMatching | LineAction::DeleteNonMatching => String::new(),
            LineAction::DeleteMatching | LineAction::ExtractNonMatching => input.to_owned(),
        });
    }
    let keep_matching = matches!(
        action,
        LineAction::ExtractMatching | LineAction::DeleteNonMatching
    );
    let opts = Options {
        in_selection: false,
        wrap: false,
        ..options.clone()
    };
    let mut out = String::with_capacity(input.len());
    // Reuse one `Searcher` across all lines so Boost compiles any regex once and we avoid
    // per-line FFI allocations; `EditSource::Undo` resets continuation state between lines.
    let mut searcher = Searcher::new("");
    let mut prev_len = 0usize;
    for (body, eol) in iter_lines_preserving_eols(input) {
        if body.is_empty() && eol.is_empty() && input.is_empty() {
            continue;
        }
        let matched = if body.is_empty() {
            false
        } else {
            searcher.edit(0..prev_len, body, EditSource::Undo)?;
            prev_len = body.len();
            searcher
                .find(query, 0, body.len() as isize, &opts, Operation::All)?
                .is_some_and(|range| range.end <= body.len())
        };
        if matched == keep_matching {
            out.push_str(body);
            out.push_str(eol);
        }
    }
    Ok(out)
}

/// Options for [`process_duplicate_lines`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DedupOptions {
    pub case_sensitive: bool,
    pub ignore_leading_whitespace: bool,
    pub ignore_empty_lines: bool,
    pub match_numbers_numerically: bool,
    /// When true, removes every line that appears more than once (leaving only unique lines).
    pub remove_all_matches: bool,
    /// Optional Boost regex pattern whose first capture (or `$0`) defines the dedup key.
    pub key_pattern: Option<String>,
}

fn extract_regex_key_reused(
    doc: &mut SearchDocument,
    prev_len: &mut usize,
    line: &str,
    pattern: &str,
    match_case: bool,
) -> Result<String, SearchError> {
    doc.replace(0..*prev_len, line, EditSource::Undo)?;
    *prev_len = line.len();
    let flags = FindFlags {
        match_case,
        whole_word: false,
        dot_matches_newline: false,
        empty_match: EmptyMatch::All,
        allow_empty_at_start: true,
        skip_crlf_as_one: true,
    };
    let Some(found) = doc.find(pattern, 0, line.len() as isize, flags)? else {
        return Ok(String::new());
    };
    // Prefer capture group 1 when present, otherwise the whole match.
    if let Ok(group1) = doc.format_all("$1")
        && !group1.is_empty()
    {
        return Ok(group1);
    }
    Ok(line.get(found).unwrap_or_default().to_owned())
}

fn normalize_numeric_key(s: &str) -> String {
    let trimmed = s.trim();
    if let Ok(val) = trimmed.parse::<f64>()
        && val.is_finite()
    {
        return format!("__num:{:.12}", if val == 0.0 { 0.0 } else { val });
    }
    s.to_owned()
}

/// Deduplicates lines in `input`, with optional Boost regex key extraction.
pub fn process_duplicate_lines(input: &str, opts: &DedupOptions) -> Result<String, SearchError> {
    let lines = split_lines_preserving_eols(input);
    let mut keys: Vec<Option<String>> = Vec::with_capacity(lines.len());
    let mut counts: HashMap<String, usize> = HashMap::new();
    let mut regex_doc = opts
        .key_pattern
        .as_deref()
        .filter(|p| !p.is_empty())
        .map(|_| (SearchDocument::new(""), 0usize));

    for &(body, _) in &lines {
        if opts.ignore_empty_lines && body.trim().is_empty() {
            keys.push(None);
            continue;
        }
        let raw = if let Some((doc, prev_len)) = regex_doc.as_mut()
            && let Some(pat) = opts.key_pattern.as_deref()
        {
            extract_regex_key_reused(doc, prev_len, body, pat, opts.case_sensitive)?
        } else if opts.ignore_leading_whitespace {
            body.trim_start().to_owned()
        } else {
            body.to_owned()
        };
        let mut key = if opts.case_sensitive {
            raw
        } else {
            raw.to_lowercase()
        };
        if opts.match_numbers_numerically {
            key = normalize_numeric_key(&key);
        }
        *counts.entry(key.clone()).or_insert(0) += 1;
        keys.push(Some(key));
    }

    let mut seen: HashSet<String> = HashSet::new();
    let mut out = String::with_capacity(input.len());
    for ((body, eol), key) in lines.into_iter().zip(keys) {
        match key {
            None => {
                out.push_str(body);
                out.push_str(eol);
            }
            Some(k) => {
                let keep = if opts.remove_all_matches {
                    counts.get(&k).copied().unwrap_or(0) == 1
                } else {
                    seen.insert(k)
                };
                if keep {
                    out.push_str(body);
                    out.push_str(eol);
                }
            }
        }
    }
    Ok(out)
}

/// Sorts lines in `input` by a Boost regex capture group (`$1`, falling back to `$0`).
pub fn sort_lines_by_regex(
    input: &str,
    pattern: &str,
    descending: bool,
    match_case: bool,
    numeric: bool,
) -> Result<String, SearchError> {
    if input.is_empty() {
        return Ok(String::new());
    }
    let eol = detect_eol(input);
    let trailing_eol = input.ends_with('\n') || input.ends_with('\r');
    let mut rows: Vec<(&str, String, Option<f64>)> = Vec::new();
    let mut regex_doc = (!pattern.is_empty()).then(|| (SearchDocument::new(""), 0usize));
    for (body, sep) in iter_lines_preserving_eols(input) {
        if body.is_empty() && sep.is_empty() && trailing_eol {
            continue;
        }
        let raw_key = if let Some((doc, prev_len)) = regex_doc.as_mut() {
            extract_regex_key_reused(doc, prev_len, body, pattern, match_case)?
        } else {
            body.to_owned()
        };
        let cmp_key = if match_case {
            raw_key.clone()
        } else {
            raw_key.to_lowercase()
        };
        let num = numeric
            .then(|| raw_key.trim().parse::<f64>().ok())
            .flatten();
        rows.push((body, cmp_key, num));
    }
    rows.sort_by(|a, b| {
        let ord = match (a.2, b.2) {
            (Some(na), Some(nb)) => na.total_cmp(&nb).then_with(|| a.1.cmp(&b.1)),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => a.1.cmp(&b.1),
        };
        if descending { ord.reverse() } else { ord }
    });
    let mut out = String::with_capacity(input.len());
    for (idx, (body, _, _)) in rows.iter().enumerate() {
        if idx > 0 {
            out.push_str(eol);
        }
        out.push_str(body);
    }
    if trailing_eol && !rows.is_empty() {
        out.push_str(eol);
    }
    Ok(out)
}

/// Delimiter-aware column operation for CSV / TSV text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ColumnOp {
    /// Keep only these 1-based column indices in the given order.
    Extract(Vec<usize>),
    /// Delete these 1-based column indices.
    Delete(Vec<usize>),
    /// Reorder columns according to these 1-based indices (missing columns appended in order).
    Rearrange(Vec<usize>),
}

/// Splits RFC 4180 delimited input into logical `(fields, trailing_eol)` records, keeping quoted
/// newlines inside a single field.
fn parse_delimited_records(input: &str, delim: char) -> Vec<(Vec<String>, &'static str)> {
    let mut records = Vec::new();
    let mut fields = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut chars = input.chars().peekable();
    let mut started_record = false;

    while let Some(c) = chars.next() {
        started_record = true;
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    current.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                current.push(c);
            }
            continue;
        }
        if c == '"' && current.is_empty() {
            in_quotes = true;
        } else if c == delim {
            fields.push(std::mem::take(&mut current));
        } else if c == '\r' || c == '\n' {
            let eol = if c == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
                "\r\n"
            } else if c == '\r' {
                "\r"
            } else {
                "\n"
            };
            if fields.is_empty() && current.is_empty() {
                records.push((Vec::new(), eol));
            } else {
                fields.push(std::mem::take(&mut current));
                records.push((std::mem::take(&mut fields), eol));
            }
            started_record = false;
        } else {
            current.push(c);
        }
    }
    if started_record || !fields.is_empty() || !current.is_empty() {
        fields.push(current);
        records.push((fields, ""));
    }
    records
}

fn format_delimited_field(field: &str, delim: char) -> String {
    if field.contains(delim) || field.contains('"') || field.contains('\n') || field.contains('\r')
    {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field.to_owned()
    }
}

/// Applies a delimiter-aware (CSV/TSV) column operation record by record (preserving quoted multiline fields).
pub fn csv_columns(input: &str, delim: char, op: &ColumnOp) -> String {
    let mut out = String::with_capacity(input.len());
    for (cols, eol) in parse_delimited_records(input, delim) {
        if cols.is_empty() {
            out.push_str(eol);
            continue;
        }
        let selected: Vec<&str> = match op {
            ColumnOp::Extract(indices) => indices
                .iter()
                .filter_map(|&one_based| one_based.checked_sub(1).and_then(|i| cols.get(i)))
                .map(String::as_str)
                .collect(),
            ColumnOp::Delete(indices) => {
                let drop_set: HashSet<usize> =
                    indices.iter().filter_map(|&i| i.checked_sub(1)).collect();
                cols.iter()
                    .enumerate()
                    .filter_map(|(i, v)| (!drop_set.contains(&i)).then_some(v.as_str()))
                    .collect()
            }
            ColumnOp::Rearrange(indices) => {
                let mut used = HashSet::new();
                let mut picked = Vec::with_capacity(cols.len());
                for &one_based in indices {
                    if let Some(i) = one_based.checked_sub(1)
                        && let Some(val) = cols.get(i)
                        && used.insert(i)
                    {
                        picked.push(val.as_str());
                    }
                }
                for (i, val) in cols.iter().enumerate() {
                    if !used.contains(&i) {
                        picked.push(val.as_str());
                    }
                }
                picked
            }
        };
        for (idx, field) in selected.iter().enumerate() {
            if idx > 0 {
                out.push(delim);
            }
            out.push_str(&format_delimited_field(field, delim));
        }
        out.push_str(eol);
    }
    out
}

/// Options for [`canonize`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CanonizeOptions {
    pub use_regex: bool,
    pub match_case: bool,
    pub whole_word: bool,
}

/// Batch search-and-replace driven by a 2-column tab-separated (or `=>`-separated) lookup table.
/// Blank lines and `#` comment lines in `table` are skipped.
pub fn canonize(input: &str, table: &str, opts: CanonizeOptions) -> Result<String, SearchError> {
    let mut searcher = Searcher::new(input);
    let search_opts = Options {
        mode: if opts.use_regex {
            Mode::Regex
        } else {
            Mode::Normal
        },
        match_case: opts.match_case,
        whole_word: opts.whole_word,
        wrap: true,
        ..Options::default()
    };
    for raw_line in table.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let pair = raw_line
            .split_once('\t')
            .or_else(|| raw_line.split_once("=>"));
        let Some((find, replace)) = pair else {
            continue;
        };
        let find = if raw_line.contains('\t') {
            find
        } else {
            find.trim()
        };
        let replace = if raw_line.contains('\t') {
            replace
        } else {
            replace.trim()
        };
        if find.is_empty() {
            continue;
        }
        let res = searcher.replace_all(find, replace, &search_opts, 0..0)?;
        if let Some(err) = res.stopped {
            return Err(err);
        }
    }
    Ok(searcher.text().to_owned())
}

/// Adds `prefix` and `suffix` to every line in `input`.
pub fn prefix_suffix_lines(input: &str, prefix: &str, suffix: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for (body, eol) in iter_lines_preserving_eols(input) {
        if body.is_empty() && eol.is_empty() && !input.is_empty() {
            continue;
        }
        out.push_str(prefix);
        out.push_str(body);
        out.push_str(suffix);
        out.push_str(eol);
    }
    out
}

/// Word-boundary hard wrap at `width` columns, optionally preserving `>` quote prefixes.
pub fn hard_wrap(input: &str, width: usize, preserve_quote_prefix: bool) -> String {
    let width = width.max(1);
    let eol = detect_eol(input);
    let trailing_eol = input.ends_with('\n') || input.ends_with('\r');
    let mut out_lines: Vec<String> = Vec::new();
    for (body, sep) in iter_lines_preserving_eols(input) {
        if body.is_empty() && sep.is_empty() && trailing_eol {
            continue;
        }
        let (prefix, rest) = if preserve_quote_prefix {
            let trimmed = body.trim_start_matches([' ', '\t']);
            let quote_len = trimmed
                .bytes()
                .take_while(|&b| b == b'>' || b == b' ')
                .count();
            if trimmed.starts_with('>') {
                let lead_ws = body.len() - trimmed.len();
                (&body[..lead_ws + quote_len], &body[lead_ws + quote_len..])
            } else {
                ("", body)
            }
        } else {
            ("", body)
        };
        let words: Vec<&str> = rest.split_whitespace().collect();
        if words.is_empty() {
            out_lines.push(prefix.trim_end().to_owned());
            continue;
        }
        let mut line = String::from(prefix);
        for word in words {
            let need_space = !line.is_empty() && line.len() > prefix.len();
            let projected = line.chars().count() + usize::from(need_space) + word.chars().count();
            if need_space && projected > width {
                out_lines.push(line);
                line = String::from(prefix);
                line.push_str(word);
            } else {
                if need_space {
                    line.push(' ');
                }
                line.push_str(word);
            }
        }
        out_lines.push(line);
    }
    let mut out = out_lines.join(eol);
    if trailing_eol && !out_lines.is_empty() {
        out.push_str(eol);
    }
    out
}

/// Re-indents `pasted` so its minimum non-blank indentation matches `target_indent`.
pub fn paste_match_indentation(target_indent: &str, pasted: &str) -> String {
    let lines = split_lines_preserving_eols(pasted);
    let min_indent = lines
        .iter()
        .filter(|(body, _)| !body.trim().is_empty())
        .map(|(body, _)| body.len() - body.trim_start_matches([' ', '\t']).len())
        .min()
        .unwrap_or(0);
    let mut out = String::with_capacity(pasted.len());
    for (idx, (body, eol)) in lines.iter().enumerate() {
        if body.trim().is_empty() {
            out.push_str(eol);
            continue;
        }
        let stripped = body.get(min_indent..).unwrap_or(body);
        if idx > 0 {
            out.push_str(target_indent);
        }
        out.push_str(stripped);
        out.push_str(eol);
    }
    out
}

/// One styled syntax span for [`styled_html_export`] and [`styled_rtf_export`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StyleRun {
    pub range: Range<usize>,
    /// RGB hex as `0xRRGGBB`.
    pub fg_rgb: u32,
    pub bold: bool,
    pub italic: bool,
}

fn push_html_escaped(out: &mut String, s: &str) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
}

/// Exports `text` with syntax `runs` as self-contained inline-styled HTML `<pre>`.
pub fn styled_html_export(text: &str, runs: &[StyleRun], default_fg: u32, bg: u32) -> String {
    let mut out = String::with_capacity(text.len() * 2);
    let _ = write!(
        out,
        "<pre style=\"font-family:monospace;color:#{default_fg:06X};background:#{bg:06X};padding:8px;\">"
    );
    let mut cursor = 0usize;
    for run in runs {
        let start = text.floor_char_boundary(run.range.start).max(cursor);
        let end = text.ceil_char_boundary(run.range.end).max(start);
        if start > cursor {
            push_html_escaped(&mut out, &text[cursor..start]);
            cursor = start;
        }
        if end > start {
            let mut style = format!("color:#{:06X};", run.fg_rgb & 0xFF_FFFF);
            if run.bold {
                style.push_str("font-weight:bold;");
            }
            if run.italic {
                style.push_str("font-style:italic;");
            }
            let _ = write!(out, "<span style=\"{style}\">");
            push_html_escaped(&mut out, &text[start..end]);
            out.push_str("</span>");
            cursor = end;
        }
    }
    if cursor < text.len() {
        push_html_escaped(&mut out, &text[cursor..]);
    }
    out.push_str("</pre>");
    out
}

fn push_rtf_escaped(out: &mut String, s: &str) {
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '{' => out.push_str("\\{"),
            '}' => out.push_str("\\}"),
            '\n' => out.push_str("\\line\n"),
            '\r' => {}
            '\t' => out.push_str("\\tab "),
            c if c.is_ascii() => out.push(c),
            c => {
                let mut buf = [0u16; 2];
                for unit in c.encode_utf16(&mut buf) {
                    let signed = *unit as i16;
                    let _ = write!(out, "\\u{signed}?");
                }
            }
        }
    }
}

/// Exports `text` with syntax `runs` as self-contained RTF 1.x.
pub fn styled_rtf_export(text: &str, runs: &[StyleRun], default_fg: u32) -> String {
    let mut palette: Vec<u32> = vec![default_fg & 0xFF_FFFF];
    let mut color_index = |rgb: u32| -> usize {
        let rgb = rgb & 0xFF_FFFF;
        if let Some(pos) = palette.iter().position(|&c| c == rgb) {
            pos + 1
        } else {
            palette.push(rgb);
            palette.len()
        }
    };
    let indexed: Vec<(Range<usize>, usize, bool, bool)> = runs
        .iter()
        .map(|r| (r.range.clone(), color_index(r.fg_rgb), r.bold, r.italic))
        .collect();

    let mut out = String::with_capacity(text.len() * 2 + 128);
    out.push_str("{\\rtf1\\ansi\\deff0{\\fonttbl{\\f0\\fmodern Menlo;}}{\\colortbl;");
    for rgb in &palette {
        let r = (rgb >> 16) & 0xFF;
        let g = (rgb >> 8) & 0xFF;
        let b = rgb & 0xFF;
        let _ = write!(out, "\\red{r}\\green{g}\\blue{b};");
    }
    out.push_str("}\\f0\\fs22\\cf1 ");
    let mut cursor = 0usize;
    for (range, cf, bold, italic) in indexed {
        let start = text.floor_char_boundary(range.start).max(cursor);
        let end = text.ceil_char_boundary(range.end).max(start);
        if start > cursor {
            push_rtf_escaped(&mut out, &text[cursor..start]);
            cursor = start;
        }
        if end > start {
            out.push('{');
            let _ = write!(out, "\\cf{cf}");
            if bold {
                out.push_str("\\b");
            }
            if italic {
                out.push_str("\\i");
            }
            out.push(' ');
            push_rtf_escaped(&mut out, &text[start..end]);
            out.push('}');
            cursor = end;
        }
    }
    if cursor < text.len() {
        push_rtf_escaped(&mut out, &text[cursor..]);
    }
    out.push('}');
    out
}

/// Canonical hex + ASCII dump of `bytes`, keeping total formatted output within `max_output_bytes`.
pub fn hex_dump(bytes: &[u8], bytes_per_line: usize, max_output_bytes: usize) -> String {
    let width = bytes_per_line.clamp(4, 32);
    // Each rendered row is: 8 hex offset + 2 spaces + 3*width hex + 1 mid-space + 2 (" |") + width ASCII + 2 ("|\n").
    let row_bytes = width * 4 + 15;
    let footer_reserve = 96usize;
    let budget = max_output_bytes.saturating_sub(footer_reserve);
    let max_rows = (budget / row_bytes).max(1);
    let limit = bytes.len().min(max_rows.saturating_mul(width));
    let mut out = String::with_capacity((limit / width + 2) * row_bytes + footer_reserve);
    for (row_idx, chunk) in bytes[..limit].chunks(width).enumerate() {
        let offset = row_idx * width;
        let _ = write!(out, "{offset:08x}  ");
        for i in 0..width {
            if i == width / 2 {
                out.push(' ');
            }
            if let Some(&b) = chunk.get(i) {
                let _ = write!(out, "{b:02x} ");
            } else {
                out.push_str("   ");
            }
        }
        out.push_str(" |");
        for &b in chunk {
            let ch = if (0x20..=0x7E).contains(&b) {
                b as char
            } else {
                '.'
            };
            out.push(ch);
        }
        out.push_str("|\n");
    }
    if bytes.len() > limit {
        let _ = writeln!(
            out,
            "\n... truncated at {limit} of {} bytes ...",
            bytes.len()
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zap_gremlins_deletes_and_escapes_control_nul_and_zero_width() {
        let input = "a\0b\u{200B}c\x07d\né";
        let del = zap_gremlins(input, ZapTarget::default(), ZapMode::Delete);
        assert_eq!(del.text, "abcd\né");
        assert_eq!(del.count, 3);
        let esc = zap_gremlins(
            input,
            ZapTarget {
                non_ascii: true,
                ..ZapTarget::default()
            },
            ZapMode::ReplaceWithEscape,
        );
        assert_eq!(esc.text, "a\\x00b\\u{200B}c\\x07d\n\\xE9");
        assert_eq!(esc.count, 4);
    }

    #[test]
    fn transform_text_covers_case_quotes_whitespace_and_unicode() {
        assert_eq!(
            transform_text("the lord of the rings", TransformOp::TitleCase),
            "The Lord of the Rings"
        );
        assert_eq!(
            transform_text("hello. world! next?", TransformOp::SentenceCase),
            "Hello. World! Next?"
        );
        assert_eq!(
            transform_text("  hello\nworld", TransformOp::LineCase),
            "  Hello\nWorld"
        );
        assert_eq!(transform_text("abcd", TransformOp::AlternateCase), "AbCd");
        assert_eq!(
            transform_text("\"hello\" it's 'ok'", TransformOp::EducateQuotes),
            "\u{201C}hello\u{201D} it\u{2019}s \u{2018}ok\u{2019}"
        );
        assert_eq!(
            transform_text("café — \"hi\"\u{00A0}x", TransformOp::ConvertToAscii),
            "cafe -- \"hi\" x"
        );
        assert_eq!(
            transform_text("a  \r\n\r\nb\t\r\n", TransformOp::RemoveBlankLines),
            "a  \r\nb\t\r\n"
        );
        assert_eq!(
            transform_text("a  \n  \nb\t", TransformOp::StripTrailingWhitespace),
            "a\n\nb"
        );
    }

    #[test]
    fn extract_and_filter_lines_with_boost_regex() {
        let opts = Options {
            mode: Mode::Regex,
            match_case: true,
            ..Options::default()
        };
        let input = "id=10 name=foo\nplain\nid=20 name=bar\n";
        let extracted =
            extract_matches(input, r"id=(\d+) name=(\w+)", "$2:$1", &opts).expect("regex");
        assert_eq!(extracted, vec!["foo:10", "bar:20"]);

        let kept = process_lines_containing(input, r"^id=\d+", &opts, LineAction::ExtractMatching)
            .expect("extract");
        assert_eq!(kept, "id=10 name=foo\nid=20 name=bar\n");

        let dropped =
            process_lines_containing(input, r"^id=\d+", &opts, LineAction::DeleteMatching)
                .expect("delete");
        assert_eq!(dropped, "plain\n");

        // Matches that extend past EOF via Scintilla's synthetic NUL must be rejected.
        let ext_opts = Options {
            mode: Mode::Extended,
            match_case: true,
            ..Options::default()
        };
        let past_eof =
            process_lines_containing("ba\n", r"a\0", &ext_opts, LineAction::ExtractMatching)
                .expect("extended");
        assert_eq!(past_eof, "");
    }

    #[test]
    fn duplicate_lines_and_regex_sort_respect_keys_and_numeric_mode() {
        let input = "k=10 alpha\nk=2 beta\nk=10 gamma\nk=02 delta\n";
        let deduped = process_duplicate_lines(
            input,
            &DedupOptions {
                case_sensitive: false,
                match_numbers_numerically: true,
                key_pattern: Some(r"k=(\d+)".into()),
                ..DedupOptions::default()
            },
        )
        .expect("dedup");
        assert_eq!(deduped, "k=10 alpha\nk=2 beta\n");

        let sorted = sort_lines_by_regex("b:10\na:2\nc:1\nd:15a\n", r":(\S+)", false, true, true)
            .expect("sort");
        assert_eq!(sorted, "c:1\na:2\nb:10\nd:15a\n");
    }

    #[test]
    fn csv_columns_canonize_and_hard_wrap_handle_edge_cases() {
        let csv = "a,\"b,1\nline2\",c\n1,\"2\"\"x\",3\n";
        assert_eq!(
            csv_columns(csv, ',', &ColumnOp::Rearrange(vec![3, 1])),
            "c,a,\"b,1\nline2\"\n3,1,\"2\"\"x\"\n"
        );
        assert_eq!(
            csv_columns(csv, ',', &ColumnOp::Delete(vec![2])),
            "a,c\n1,3\n"
        );
        assert_eq!(
            csv_columns(csv, ',', &ColumnOp::Extract(vec![2])),
            "\"b,1\nline2\"\n\"2\"\"x\"\n"
        );

        let table = "# comment\nfoo\tbar\n(\\d+)\t#$1\n";
        let out = canonize(
            "foo 42",
            table,
            CanonizeOptions {
                use_regex: true,
                match_case: true,
                whole_word: false,
            },
        )
        .expect("canonize");
        assert_eq!(out, "bar #42");

        // Regression: after an earlier rule leaves a gap boundary right after `b`, a plain
        // exact rule whose rare anchor/guard both fall after index 0 must still verify byte 0.
        let gap_out = canonize(
            "x!2",
            "x\tb\na!2\tZ\n",
            CanonizeOptions {
                use_regex: false,
                match_case: true,
                whole_word: false,
            },
        )
        .expect("canonize gap");
        assert_eq!(gap_out, "b!2");

        let wrapped = hard_wrap("> one two three four five", 12, true);
        assert_eq!(wrapped, "> one two\n> three four\n> five");
    }

    #[test]
    fn styled_exports_and_hex_dump_format_special_chars_and_bounds() {
        // Include a mid-codepoint run over 'é' (2 UTF-8 bytes) and an empty gap run.
        let runs = vec![
            StyleRun {
                range: 0..4,
                fg_rgb: 0xFF00AA,
                bold: true,
                italic: false,
            },
            StyleRun {
                range: 5..6,
                fg_rgb: 0x00FF00,
                bold: false,
                italic: false,
            },
        ];
        let html = styled_html_export("<hi>&é", &runs, 0x112233, 0xFFFFFF);
        assert!(html.contains("color:#FF00AA;font-weight:bold;"));
        assert!(html.contains("&lt;hi&gt;</span>&amp;<span"));
        assert!(html.contains("é</span>"));

        let rtf_runs = vec![StyleRun {
            range: 0..5,
            fg_rgb: 0xFF00AA,
            bold: true,
            italic: false,
        }];
        let rtf = styled_rtf_export("a\\{b}\né", &rtf_runs, 0x000000);
        assert!(rtf.contains("{\\rtf1"));
        assert!(rtf.contains("\\red255\\green0\\blue170;"));
        assert!(rtf.contains("\\\\\\{b\\}"));
        assert!(rtf.contains("\\u233?"));

        let dump = hex_dump(b"Hello\x00World!", 8, 150);
        assert!(dump.contains("00000000  48 65 6c 6c  6f 00 57 6f"));
        assert!(dump.contains("|Hello.Wo|"));
        assert!(dump.contains("truncated at 8 of 12 bytes"));
        assert!(dump.len() <= 160);
    }
}
