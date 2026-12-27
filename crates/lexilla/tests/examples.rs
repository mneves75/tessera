//! Lexilla's own test corpus (`upstream/lexilla/test/examples`, from Notepad++ v8.9.9's
//! `lexilla/test/examples`), checked the way upstream's `lexilla/test/TestLexers.cxx` checks it:
//! every example is lexed and folded whole, line by line, and with CR LF line ends, and must give
//! the `.styled` and `.folded` files next to it byte for byte. Function names follow
//! TestLexers.cxx; the only parts left out print diagnostics or write `.new` files. Tessera adds
//! one pass, `test_edit_round_trip`.

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use common::{Rng, token_soup};
use lexilla::Document;

// TestLexers.cxx:34-60
fn int_from_string(mut s: &[char]) -> i32 {
    if s.is_empty() {
        return 0;
    }
    let negate = s[0] == '-';
    if negate {
        s = &s[1..];
    }
    let mut value: i32 = 0;
    for &c in s {
        value = value
            .wrapping_mul(10)
            .wrapping_add(c as i32)
            .wrapping_sub('0' as i32);
    }
    if negate { value.wrapping_neg() } else { value }
}

// TestLexers.cxx:62-229
fn pattern_match(pattern: &[char], text: &[char]) -> bool {
    if pattern == text {
        return true;
    }
    let Some(&first) = pattern.first() else {
        return false;
    };
    if first == '\\' {
        let pattern = &pattern[1..];
        if pattern.is_empty() || text.is_empty() {
            return false;
        }
        if pattern[0] == text[0] {
            return pattern_match(&pattern[1..], &text[1..]);
        }
        return false;
    }
    if first == '*' {
        let mut pattern = &pattern[1..];
        let mut text = text;
        if pattern.first() == Some(&'*') {
            pattern = &pattern[1..];
            // "**" matches anything including "/"
            while !text.is_empty() {
                if pattern_match(pattern, text) {
                    return true;
                }
                text = &text[1..];
            }
        } else {
            while !text.is_empty() {
                if pattern_match(pattern, text) {
                    return true;
                }
                if text[0] == '/' {
                    // "/" not matched by single "*"
                    return false;
                }
                text = &text[1..];
            }
        }
        return pattern.is_empty();
    }
    if text.is_empty() {
        return false;
    }
    if first == '?' {
        if text[0] == '/' {
            return false;
        }
        return pattern_match(&pattern[1..], &text[1..]);
    }
    if first == '[' {
        let mut pattern = &pattern[1..];
        if pattern.is_empty() {
            return false;
        }
        let positive = pattern[0] != '!';
        if !positive {
            pattern = &pattern[1..];
            if pattern.is_empty() {
                return false;
            }
        }
        let mut in_set = false;
        if pattern.first() == Some(&']') {
            // First is allowed to be ']'
            if pattern[0] == text[0] {
                in_set = true;
            }
            pattern = &pattern[1..];
        }
        let mut start = '\0';
        while !pattern.is_empty() && pattern[0] != ']' {
            if pattern[0] == '-' {
                pattern = &pattern[1..];
                if let Some(&end) = pattern.first()
                    && text[0] >= start
                    && text[0] <= end
                {
                    in_set = true;
                }
            } else if pattern[0] == text[0] {
                in_set = true;
            }
            if !pattern.is_empty() {
                start = pattern[0];
                pattern = &pattern[1..];
            }
        }
        if !pattern.is_empty() {
            pattern = &pattern[1..];
        }
        if in_set != positive {
            return false;
        }
        return pattern_match(pattern, &text[1..]);
    }
    if first == '{' {
        if pattern.len() < 2 {
            return false;
        }
        let Some(end_paren) = pattern.iter().position(|&c| c == '}') else {
            // Malformed {x} pattern
            return false;
        };
        let mut paren_expression = &pattern[1..end_paren];
        let mut text = text;
        let mut in_set = false;
        let dotdot = paren_expression.windows(2).position(|w| w == ['.', '.']);
        if let Some(dotdot) = dotdot {
            // Numeric range: {10..20}
            let first_range = &paren_expression[..dotdot];
            let last_range = &paren_expression[dotdot + 2..];
            if first_range.is_empty() || last_range.is_empty() {
                return false;
            }
            let Some(end_integer) = text.iter().rposition(|c| "-0123456789".contains(*c)) else {
                return false;
            };
            let int_part = &text[..=end_integer];
            let first = int_from_string(first_range);
            let last = int_from_string(last_range);
            let value = int_from_string(int_part);
            if value >= first && value <= last {
                in_set = true;
                text = &text[int_part.len()..];
            }
        } else {
            // Alternates: {a,b,cd}
            let mut comma = paren_expression.iter().position(|&c| c == ',');
            loop {
                let final_alt = comma.is_none();
                let one_alt = match comma {
                    None => paren_expression,
                    Some(comma) => &paren_expression[..comma],
                };
                if one_alt == &text[..one_alt.len().min(text.len())] {
                    in_set = true;
                    text = &text[one_alt.len()..];
                    break;
                }
                if final_alt {
                    break;
                }
                paren_expression = &paren_expression[one_alt.len() + 1..];
                comma = paren_expression.iter().position(|&c| c == ',');
            }
        }
        if !in_set {
            return false;
        }
        return pattern_match(&pattern[end_paren + 1..], text);
    }
    if first == text[0] {
        return pattern_match(&pattern[1..], &text[1..]);
    }
    false
}

// TestLexers.cxx:231-253
fn path_match(pattern: &str, rel_path: &str) -> bool {
    // Case-insensitive on Windows and macOS, only ASCII as upstream.
    let (pattern, rel_path) = if cfg!(any(windows, target_os = "macos")) {
        (pattern.to_ascii_lowercase(), rel_path.to_ascii_lowercase())
    } else {
        (pattern.to_owned(), rel_path.to_owned())
    };
    let pattern: Vec<char> = pattern.chars().collect();
    let rel_path: Vec<char> = rel_path.chars().collect();
    if pattern_match(&pattern, &rel_path) {
        return true;
    }
    let Some(last_slash) = rel_path.iter().rposition(|&c| c == '/') else {
        return false;
    };
    pattern_match(&pattern, &rel_path[last_slash + 1..])
}

// TestLexers.cxx:270-287
fn marked_document(doc: &Document) -> Vec<u8> {
    let styles = doc.styles(0..doc.len()).expect("styles");
    let mut out = Vec::new();
    // `char prevStyle = -1`, compared as `char`.
    let mut prev_style: i8 = -1;
    for (&ch, &style) in doc.text().iter().zip(&styles) {
        let style_now = style as i8;
        if style_now != prev_style {
            out.extend_from_slice(format!("{{{style}}}").as_bytes());
            prev_style = style_now;
        }
        out.push(ch);
    }
    out
}

// TestLexers.cxx:289-302
fn print_level(out: &mut Vec<u8>, level: i32) {
    let level_now = level & 0xFFF;
    let level_next = level >> 16;
    let level_flags = (level >> 12) & 0xF;
    let fold_symbol = if level & 0x2000 != 0 {
        '+'
    } else if level_now > 0x400 {
        '|'
    } else {
        ' '
    };
    out.extend_from_slice(
        format!(" {level_flags:x} {level_now:>3x} {level_next:>3x} {fold_symbol} ").as_bytes(),
    );
}

// TestLexers.cxx:304-323
fn folded_document(doc: &Document) -> Vec<u8> {
    let mut out = Vec::new();
    let mut line_prev: Option<usize> = None;
    let mut ch = 0u8;
    for (pos, &byte) in doc.text().iter().enumerate() {
        let line_now = doc.line_of(pos).expect("line");
        if line_prev.is_none_or(|prev| prev < line_now) {
            print_level(&mut out, doc.fold_level(line_now).expect("level"));
            line_prev = Some(line_now);
        }
        ch = byte;
        out.push(ch);
    }
    if ch == b'\n' {
        // Extra empty line
        let line = line_prev.map_or(0, |line| line + 1);
        print_level(&mut out, doc.fold_level(line).expect("level"));
    }
    out
}

// TestLexers.cxx:329-339
fn string_split(text: &str, separator: char) -> Vec<String> {
    let mut parts = if text.is_empty() {
        Vec::new()
    } else {
        vec![String::new()]
    };
    for ch in text.chars() {
        if ch == separator {
            parts.push(String::new());
        } else if let Some(last) = parts.last_mut() {
            last.push(ch);
        }
    }
    parts
}

fn is_space_or_tab(ch: u8) -> bool {
    ch == b' ' || ch == b'\t'
}

// TestLexers.cxx:367-540
#[derive(Default)]
struct PropertyMap {
    properties: BTreeMap<String, String>,
}

impl PropertyMap {
    fn evaluate(&self, text: &str) -> String {
        if text.contains(' ') {
            if let Some(expressions) = text.strip_prefix("= ") {
                let parts = string_split(expressions, ';');
                if parts.len() > 1 {
                    if parts[1..].iter().any(|part| *part != parts[0]) {
                        return "0".to_owned();
                    }
                    return "1".to_owned();
                }
            }
            String::new()
        } else {
            self.get(text).unwrap_or_default()
        }
    }

    fn expand(&self, mut with_vars: String) -> String {
        const MAX_VARS: usize = 100;
        let mut var_start = with_vars.rfind("$(");
        for _ in 0..MAX_VARS {
            let Some(start) = var_start else {
                break;
            };
            let Some(end) = with_vars[start + 2..].find(')').map(|end| end + start + 2) else {
                break;
            };
            let value = self.evaluate(&with_vars[start + 2..end]);
            with_vars.replace_range(start..=end, &value);
            var_start = with_vars.rfind("$(");
        }
        with_vars
    }

    fn file_patterns(key: &str) -> Vec<String> {
        let Some(pattern_start) = key.find('*') else {
            return Vec::new();
        };
        string_split(&key[pattern_start..], ';')
            .into_iter()
            // Only accept patterns in the form *.xyz
            .filter(|pattern| pattern.starts_with("*.") && pattern.len() > 2)
            .map(|pattern| pattern[1..].to_owned())
            .collect()
    }

    fn process_line(&mut self, text: &str, if_is_true: bool) -> bool {
        // If clause ends with first non-indented line
        if !if_is_true && (text.is_empty() || is_space_or_tab(text.as_bytes()[0])) {
            return false;
        }
        let mut if_is_true = true;
        if let Some(condition) = text.strip_prefix("if ") {
            let value = self.expand(condition.to_owned());
            if value == "0" || value.is_empty() {
                if_is_true = false;
            }
        } else if let Some(pattern) = text.strip_prefix("match ") {
            if let Some(file_name_ext) = self.get("FileNameExt") {
                let pattern = pattern.trim_end_matches([' ', '\t']);
                if_is_true = path_match(pattern, &file_name_ext);
            } else {
                if_is_true = false;
            }
        } else {
            let text = text.trim_start_matches([' ', '\t']);
            if text.starts_with('#') {
                return if_is_true;
            }
            if let Some(equals) = text.find('=') {
                self.properties
                    .insert(text[..equals].to_owned(), text[equals + 1..].to_owned());
            }
        }
        if_is_true
    }

    fn read_from_file(&mut self, path: &Path) {
        // A missing file reads as empty, as an `std::ifstream` that failed to open does.
        let content = std::fs::read(path).unwrap_or_default();
        let content = String::from_utf8(content).expect("SciTE.properties is UTF-8");
        let mut lines: Vec<&str> = content.split('\n').collect();
        // `std::getline` yields no empty line after a final line feed.
        if content.ends_with('\n') || content.is_empty() {
            lines.pop();
        }
        let mut if_is_true = true;
        let mut logical_line = String::new();
        for line in lines {
            // Accidentally have \r\n line ends on Unix system
            let line = line.strip_suffix('\r').unwrap_or(line);
            logical_line.push_str(line);
            if logical_line.ends_with('\\') {
                logical_line.pop();
            } else {
                if_is_true = self.process_line(&logical_line, if_is_true);
                logical_line.clear();
            }
        }
    }

    fn get(&self, key: &str) -> Option<String> {
        self.properties.get(key).cloned()
    }

    fn get_for_file(&self, key_prefix: &str, file_name: &str) -> Option<String> {
        for (key, value) in &self.properties {
            if let Some(key_suffix) = key.strip_prefix(key_prefix) {
                if file_name.ends_with(key_suffix) {
                    return Some(value.clone());
                } else if key.contains(';') {
                    // lexer.*.html;*.php;*.asp=hypertext
                    for ext in Self::file_patterns(key) {
                        if file_name.ends_with(&ext) {
                            return Some(value.clone());
                        }
                    }
                }
            }
        }
        None
    }

    /// `std::stoi`: leading blanks, an optional sign, then digits; `None` with no digits.
    fn get_value(&self, key: &str) -> Option<i32> {
        let value = self.get(key)?;
        let trimmed = value.trim_start();
        let (sign, digits) = match trimmed.as_bytes().first() {
            Some(b'-') => (-1, &trimmed[1..]),
            Some(b'+') => (1, &trimmed[1..]),
            _ => (1, trimmed),
        };
        let end = digits
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(digits.len());
        let number: i32 = digits[..end].parse().ok()?;
        Some(sign * number)
    }
}

// TestLexers.cxx:566-585
fn windows_to_unix(s: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        if s[i] == b'\r' && s.get(i + 1) == Some(&b'\n') {
            out.push(b'\n');
            i += 2;
        } else {
            out.push(s[i]);
            i += 1;
        }
    }
    out
}

fn unix_to_windows(s: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len() + s.len() / 16);
    for &byte in s {
        if byte == b'\n' {
            out.push(b'\r');
        }
        out.push(byte);
    }
    out
}

const BOM: &[u8] = b"\xEF\xBB\xBF";

/// A failed check, as upstream prints it: `path:line: message`.
struct Failures(Vec<String>);

impl Failures {
    fn check_same(&mut self, expected: &[u8], actual: &[u8], item: &str, path: &Path) -> bool {
        if expected == actual {
            return true;
        }
        let same = expected
            .iter()
            .zip(actual)
            .take_while(|(a, b)| a == b)
            .count();
        let line = expected[..same].iter().filter(|&&b| b == b'\n').count() + 1;
        let kind = if expected.is_empty() {
            "new"
        } else {
            "different"
        };
        self.0
            .push(format!("{}:{line}: has {kind} {item}", path.display()));
        false
    }

    fn fail(&mut self, path: &Path, message: &str) -> bool {
        self.0.push(format!("{}:1: {message}", path.display()));
        false
    }
}

// TestLexers.cxx:589-603
fn style_line_by_line(doc: &mut Document) {
    let lines = doc.line_of(doc.len()).expect("line");
    let mut start_line = 0;
    for line in 0..=lines {
        let end_line = if line + 1 < doc.line_count() {
            doc.line_start(line + 1).expect("line start")
        } else {
            doc.len()
        };
        doc.colourise(start_line..end_line).expect("colourise");
        start_line = end_line;
    }
}

// TestLexers.cxx:683-757, kept for its side effects on the lexer the whole-file pass uses.
fn test_ilexer(doc: &mut Document) {
    let _ = doc.set_property("unknown", "unknown").expect("PropertySet");
    let _ = doc.set_keywords(9, "unknown").expect("WordListSet");
    let bases = doc.substyle_bases().expect("GetSubStyleBases");
    if !bases.is_empty() {
        for base in bases {
            let first = doc
                .allocate_substyles(base, 3)
                .expect("AllocateSubStyles")
                .expect("a substyle for every base");
            doc.set_identifiers(first, "int nullptr")
                .expect("SetIdentifiers");
        }
        doc.free_substyles().expect("FreeSubStyles");
    }
}

// TestLexers.cxx:759-832
fn set_properties(
    doc: &mut Document,
    language: &str,
    properties: &PropertyMap,
    path: &Path,
    failures: &mut Failures,
) -> bool {
    let file_name = path
        .file_name()
        .expect("file name")
        .to_string_lossy()
        .into_owned();

    for base in doc.substyle_bases().expect("GetSubStyleBases") {
        // substyles.cpp.11=2
        if let Some(count) = properties.get(&format!("substyles.{language}.{base}")) {
            let count: u8 = count.trim().parse().unwrap_or(0);
            let first = doc
                .allocate_substyles(base, count)
                .expect("AllocateSubStyles");
            // substylewords.11.1.$(file.patterns.cpp)=std map string vector
            for kw in 0..count {
                let key = format!("substylewords.{base}.{}.*", kw + 1);
                if let (Some(words), Some(first)) =
                    (properties.get_for_file(&key, &file_name), first)
                {
                    doc.set_identifiers(first + kw, &words)
                        .expect("SetIdentifiers");
                }
            }
        }
    }

    // Set keywords, keywords2, ... keywords9, for this file
    for kw in 0..10 {
        let choice = if kw == 0 {
            "keywords.*".to_owned()
        } else {
            format!("keywords{}.*", kw + 1)
        };
        if let Some(words) = properties.get_for_file(&choice, &file_name) {
            // New lexer object has all word lists empty so check null effect from setting empty
            if doc.set_keywords(kw, "").expect("WordListSet").is_some() {
                return failures.fail(
                    path,
                    &format!("does not return -1 for null WordListSet({kw})"),
                );
            }
            let changed = doc.set_keywords(kw, &words).expect("WordListSet");
            if words.is_empty() && changed.is_some() {
                return failures.fail(
                    path,
                    &format!("does not return -1 for WordListSet({kw}) to same empty"),
                );
            }
            if !words.is_empty() && changed.is_none() {
                return failures.fail(path, &format!("returns -1 for WordListSet({kw})"));
            }
        }
    }

    // Set parameters of lexer
    for (key, value) in &properties.properties {
        if !key.starts_with("lexer.*")
            && !key.starts_with("keywords")
            && !key.starts_with("substyle")
        {
            doc.set_property(key, value).expect("PropertySet");
        }
    }
    true
}

// TestLexers.cxx:605-681
fn test_crlf(
    path: &Path,
    s: &[u8],
    language: &str,
    properties: &PropertyMap,
    disable_per_line: bool,
    failures: &mut Failures,
) -> bool {
    let mut success = true;
    // Convert all line ends to \r\n to check if styles change between \r and \n
    let text_unix = windows_to_unix(s);
    let original_is_unix = text_unix == s;
    let text = unix_to_windows(&text_unix);

    let new_doc = |text: &[u8], failures: &mut Failures| {
        let mut doc = Document::new(language, text).expect("lexer");
        set_properties(&mut doc, language, properties, path, failures);
        doc
    };

    // One lexer serves both passes upstream (plexCRLF); a document here owns its lexer, so each
    // pass gets a lexer configured the same way.
    let mut doc = new_doc(&text, failures);
    doc.colourise(0..doc.len()).expect("colourise");
    let styled_text = marked_document(&doc);
    let folded_text = folded_document(&doc);

    let styles = doc.styles(0..doc.len()).expect("styles");
    let mut prev_style: i32 = -1;
    let mut line = 1;
    for (pos, (&ch, &style)) in doc.text().iter().zip(&styles).enumerate() {
        let style_now = i32::from(style);
        if ch == b'\n' {
            if style_now != prev_style {
                failures.0.push(format!(
                    "{}:{line}: different styles between \\r and \\n at {pos}: {prev_style}, {style_now}",
                    path.display()
                ));
                success = false;
            }
            line += 1;
        }
        prev_style = style_now;
    }

    // Lex and fold with \n line ends then check result is same
    let mut doc_unix = new_doc(&text_unix, failures);
    doc_unix.colourise(0..doc_unix.len()).expect("colourise");
    let styled_text_unix = unix_to_windows(&marked_document(&doc_unix));
    let folded_text_unix = unix_to_windows(&folded_document(&doc_unix));
    if styled_text != styled_text_unix {
        success = failures.fail(
            path,
            "has different styles with \\n versus \\r\\n line ends",
        );
    }
    if folded_text != folded_text_unix {
        success = failures.fail(path, "has different folds with \\n versus \\r\\n line ends");
    }

    // Test line by line lexing/folding with Unix \n line ends
    if !disable_per_line && !original_is_unix {
        style_line_by_line(&mut doc_unix);
        let styled = unix_to_windows(&marked_document(&doc_unix));
        let folded = unix_to_windows(&folded_document(&doc_unix));
        success &= failures.check_same(&styled_text_unix, &styled, "per-line styles \\n", path);
        success &= failures.check_same(&folded_text_unix, &folded, "per-line folds \\n", path);
    }
    success
}

// TestLexers.cxx:835-927
fn test_file(path: &Path, properties: &PropertyMap, failures: &mut Failures) -> Option<String> {
    let file_name = path.file_name()?.to_string_lossy().into_owned();
    let Some(language) = properties.get_for_file("lexer.*", &file_name) else {
        failures.fail(path, "has no language");
        return None;
    };

    let mut text = std::fs::read(path).expect("example");
    if text.starts_with(BOM) {
        text.drain(..BOM.len());
    }
    let mut doc = match Document::new(&language, &text) {
        Ok(doc) => doc,
        Err(error) => {
            failures.fail(path, &format!("has no lexer for {language}: {error}"));
            return None;
        }
    };
    test_ilexer(&mut doc);
    if !set_properties(&mut doc, &language, properties, path, failures) {
        return Some(language);
    }

    let mut styled_path = path.as_os_str().to_owned();
    styled_path.push(".styled");
    let styled_text = std::fs::read(PathBuf::from(styled_path)).unwrap_or_default();
    let mut folded_path = path.as_os_str().to_owned();
    folded_path.push(".folded");
    let folded_text = std::fs::read(PathBuf::from(folded_path)).unwrap_or_default();

    // Upstream can repeat Lex and Fold separately (testlexers.repeat.lex, .fold); here they run
    // together, as LexInterface::Colourise runs them, so a repeat count is refused, not ignored.
    // No SciTE.properties in the corpus sets one.
    let repeat_lex = properties.get_value("testlexers.repeat.lex").unwrap_or(1);
    let repeat_fold = properties.get_value("testlexers.repeat.fold").unwrap_or(1);
    if repeat_lex != 1 || repeat_fold != 1 {
        failures.fail(
            path,
            "sets a testlexers.repeat count this port does not run",
        );
        return Some(language);
    }
    doc.colourise(0..doc.len()).expect("colourise");

    let mut success = failures.check_same(&styled_text, &marked_document(&doc), "styles", path);
    success &= failures.check_same(&folded_text, &folded_document(&doc), "folds", path);

    let disable_per_line = properties
        .get_value("testlexers.per.line.disable")
        .unwrap_or(0)
        != 0;

    // Test line by line lexing/folding
    if success && !disable_per_line {
        let mut per_line = Document::new(&language, &text).expect("lexer");
        if !set_properties(&mut per_line, &language, properties, path, failures) {
            return Some(language);
        }
        style_line_by_line(&mut per_line);
        success = failures.check_same(
            &styled_text,
            &marked_document(&per_line),
            "per-line styles",
            path,
        ) && failures.check_same(
            &folded_text,
            &folded_document(&per_line),
            "per-line folds",
            path,
        );
    }

    if success && !disable_per_line {
        success = test_edit_round_trip(
            path,
            &text,
            &language,
            properties,
            &styled_text,
            &folded_text,
            failures,
        );
    }

    if success {
        test_crlf(
            path,
            &text,
            &language,
            properties,
            disable_per_line,
            failures,
        );
    }
    Some(language)
}

/// Edits that undo themselves, each restyled as Scintilla restyles after an edit (from the
/// end-styled mark's line, Document.cxx:1446-1449, 2652-2659): after each pair the document holds
/// the example again and must give the `.styled` and `.folded` files. The expected values come
/// from upstream's corpus, not from this crate, so a style, line state, level or line start
/// that an edit leaves stale shows here. Sound only for files whose per-line restart is exact,
/// which the per-line pass checks first.
///
/// Every byte's style and every line's fold level is compared, except the last line's level in
/// `LAST_LEVEL_KEPT`.
fn test_edit_round_trip(
    path: &Path,
    text: &[u8],
    language: &str,
    properties: &PropertyMap,
    styled_text: &[u8],
    folded_text: &[u8],
    failures: &mut Failures,
) -> bool {
    let mut doc = Document::new(language, text).expect("lexer");
    if !set_properties(&mut doc, language, properties, path, failures) {
        return false;
    }
    doc.colourise(0..doc.len()).expect("colourise");
    let seed = path
        .file_name()
        .expect("file name")
        .as_encoded_bytes()
        .iter()
        .fold(0xCBF2_9CE4_8422_2325_u64, |hash, &byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01B3)
        });
    let mut rng = Rng::new(seed);
    for round in 0..12 {
        let start = rng.below(doc.len() + 1);
        let end = (start + rng.below(24)).min(doc.len());
        let removed = doc.text()[start..end].to_vec();
        // Line ends of every kind, tokens that open lexer states, and raw bytes.
        let insertion: Vec<u8> = match round % 3 {
            0 => b"\r\n\r\n\n\r"[rng.below(4)..].to_vec(),
            1 => {
                let count = 1 + rng.below(3);
                token_soup(&mut rng, count).into_bytes()
            }
            _ => (0..rng.below(8))
                .map(|_| rng.next().to_le_bytes()[0])
                .collect(),
        };
        doc.edit(start..end, &insertion).expect("edit");
        doc.style_to(doc.len()).expect("restyle");
        doc.edit(start..start + insertion.len(), &removed)
            .expect("inverse edit");
        doc.style_to(doc.len()).expect("restyle");
        assert_eq!(doc.text(), text);
        let item = format!("styles after edit {round} ({start}..{end}, {insertion:?})");
        let folds = format!("folds after edit {round} ({start}..{end}, {insertion:?})");
        let keeps_last_level = LAST_LEVEL_KEPT.iter().any(|(file, _)| path.ends_with(file));
        let compared = |folded: &[u8]| {
            let cut = if keeps_last_level {
                folded
                    .iter()
                    .rposition(|&b| b == b'\n')
                    .map_or(0, |at| at + 1)
            } else {
                folded.len()
            };
            folded[..cut].to_vec()
        };
        if !failures.check_same(styled_text, &marked_document(&doc), &item, path)
            || !failures.check_same(
                &compared(folded_text),
                &compared(&folded_document(&doc)),
                &folds,
                path,
            )
        {
            return false;
        }
    }
    true
}

/// Files whose last line keeps a fold level from the intermediate lex after an edit and its
/// inverse. The level moves with its line as Scintilla moves per-line data
/// (PerLine.cxx:217-246), and the folder then keeps part of it:
const LAST_LEVEL_KEPT: [(&str, &str); 5] = [
    // The folder ends by setting the line after the last one it folds to `levelPrev` plus the
    // flags and next-level bits it reads there (LexBaan.cxx:994-995, LexHTML.cxx:2749-2750,
    // LexPerl.cxx:1950-1951); the edit left those bits, and Bug2219's white flag, on the line.
    (
        "baan/example.bc",
        "LexBaan.cxx:994-995 keeps the read flags",
    ),
    (
        "hypertext/Bug2219.html",
        "LexHTML.cxx:2749-2750 keeps the read flags",
    ),
    (
        "perl/389_NUL_Here.pl",
        "LexPerl.cxx:1950-1951 keeps the read flags",
    ),
    ("perl/x.pl", "LexPerl.cxx:1950-1951 keeps the read flags"),
    // The folder sets a level only on a line holding a character it visits
    // (LexJSON.cxx:479-498); the empty line after the final line end has none.
    (
        "json/processed_esc_0.json",
        "LexJSON.cxx:479-498 never sets the empty last line",
    ),
];

// TestLexers.cxx:929-971
#[test]
fn upstream_examples_match_styled() {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("upstream/lexilla/test/examples");
    let mut directories = Vec::new();
    let mut stack = vec![examples.clone()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).expect("examples directory") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                directories.push(path.clone());
                stack.push(path);
            }
        }
    }
    directories.sort();

    let mut failures = Failures(Vec::new());
    let mut languages = BTreeSet::new();
    let mut files = 0;
    for directory in &directories {
        let mut entries: Vec<PathBuf> = std::fs::read_dir(directory)
            .expect("examples directory")
            .map(|entry| entry.expect("entry").path())
            .filter(|path| !path.is_dir())
            .filter(|path| {
                let extension = path
                    .extension()
                    .map(|ext| ext.to_string_lossy().into_owned());
                !matches!(
                    extension.as_deref(),
                    Some("properties" | "styled" | "new" | "folded")
                )
            })
            .collect();
        entries.sort();
        for path in entries {
            let mut properties = PropertyMap::default();
            properties.properties.insert(
                "FileNameExt".to_owned(),
                path.file_name()
                    .expect("file name")
                    .to_string_lossy()
                    .into_owned(),
            );
            properties.read_from_file(&directory.join("SciTE.properties"));
            if let Some(language) = test_file(&path, &properties, &mut failures) {
                languages.insert(language);
            }
            files += 1;
        }
    }

    println!(
        "{files} examples in {} folders, {} lexers: {}",
        directories.len(),
        languages.len(),
        languages.iter().cloned().collect::<Vec<_>>().join(" ")
    );
    assert!(files > 0, "no examples under {}", examples.display());
    assert!(failures.0.is_empty(), "{}", failures.0.join("\n"));
}
