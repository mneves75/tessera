//! Tessera-only inspection and workflow helpers: unified diff (`imara-diff`), CLI diagnostic
//! parsing (`tessera results`), bounded `.gz`/`.bz2` decompression, opt-in `.editorconfig`
//! indentation lookup, and sibling counterpart discovery (`docs/specs/bbedit-features/spec.md`).

use std::fmt::Write as _;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use bzip2::read::MultiBzDecoder;
use flate2::read::MultiGzDecoder;
use imara_diff::{Algorithm, BasicLineDiffPrinter, Diff, InternedInput, UnifiedDiffConfig};
use npp_regex::{EmptyMatch, FindFlags, SearchDocument};

use crate::search::Error as SearchError;

/// Summary and formatted unified diff produced by [`unified_diff`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffReport {
    pub added: usize,
    pub removed: usize,
    pub hunks: usize,
    pub unified: String,
}

/// Computes a Histogram unified diff between `old_text` and `new_text`.
pub fn unified_diff(
    old_label: &str,
    old_text: &str,
    new_label: &str,
    new_text: &str,
) -> DiffReport {
    let input = InternedInput::new(old_text, new_text);
    let mut diff = Diff::compute(Algorithm::Histogram, &input);
    diff.postprocess_lines(&input);
    let mut added = 0usize;
    let mut removed = 0usize;
    let mut hunks = 0usize;
    for hunk in diff.hunks() {
        hunks += 1;
        removed += (hunk.before.end - hunk.before.start) as usize;
        added += (hunk.after.end - hunk.after.start) as usize;
    }
    let mut unified = String::new();
    let _ = writeln!(unified, "--- {old_label}");
    let _ = writeln!(unified, "+++ {new_label}");
    if hunks == 0 {
        unified.push_str("# Files are identical.\n");
    } else {
        let printer = BasicLineDiffPrinter(&input.interner);
        let body = diff
            .unified_diff(&printer, UnifiedDiffConfig::default(), &input)
            .to_string();
        unified.push_str(&body);
    }
    DiffReport {
        added,
        removed,
        hunks,
        unified,
    }
}

/// Severity parsed from a diagnostic line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiagnosticKind {
    Error,
    Warning,
    Note,
}

/// One parsed diagnostic hit (`tessera results`, `MAC-CLI-2`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiagnosticHit {
    pub file: String,
    pub line: u32,
    pub column: Option<u32>,
    pub kind: DiagnosticKind,
    pub message: String,
}

fn contains_ascii_ci(haystack: &str, needle: &[u8]) -> bool {
    haystack
        .as_bytes()
        .windows(needle.len())
        .any(|w| w.eq_ignore_ascii_case(needle))
}

fn classify_kind(tag: &str) -> DiagnosticKind {
    let trimmed = tag.trim();
    let first = trimmed.as_bytes().first().copied();
    if first.is_some_and(|b| b.eq_ignore_ascii_case(&b'e')) || contains_ascii_ci(trimmed, b"error")
    {
        DiagnosticKind::Error
    } else if first.is_some_and(|b| b.eq_ignore_ascii_case(&b'w'))
        || contains_ascii_ci(trimmed, b"warn")
    {
        DiagnosticKind::Warning
    } else {
        DiagnosticKind::Note
    }
}

fn parse_default_diagnostic_line(line: &str) -> Option<DiagnosticHit> {
    // Handles `path:line:col: msg`, `path:line: msg`, and `path(line,col): msg`.
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    let bytes = trimmed.as_bytes();
    let mut idx = 0usize;
    // Skip Windows drive prefix like `C:\` if present.
    if bytes.len() > 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        idx = 2;
    }
    while let Some(rel) = trimmed[idx..].find(':') {
        let colon = idx + rel;
        let rest = &trimmed[colon + 1..];
        let digits_end = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits_end > 0
            && rest.as_bytes().get(digits_end) == Some(&b':')
            && let Ok(line_num) = rest[..digits_end].parse::<u32>()
            && line_num > 0
        {
            let file = trimmed[..colon].trim();
            if file.is_empty() {
                return None;
            }
            let after_line = &rest[digits_end + 1..];
            let col_digits = after_line.bytes().take_while(u8::is_ascii_digit).count();
            let (column, msg_raw) = if col_digits > 0
                && after_line.as_bytes().get(col_digits) == Some(&b':')
                && let Ok(col) = after_line[..col_digits].parse::<u32>()
            {
                (Some(col.max(1)), after_line[col_digits + 1..].trim())
            } else {
                (None, after_line.trim())
            };
            let kind = classify_kind(msg_raw.split(':').next().unwrap_or(msg_raw));
            return Some(DiagnosticHit {
                file: file.to_owned(),
                line: line_num,
                column,
                kind,
                message: msg_raw.to_owned(),
            });
        }
        idx = colon + 1;
    }
    None
}

/// Maximum diagnostic records returned by [`parse_diagnostics`] (`T1` memory budget).
pub const MAX_DIAGNOSTIC_HITS: usize = 10_000;
const MAX_DIAGNOSTIC_MESSAGE_CHARS: usize = 512;

/// Parses compiler/linter/grep output lines into [`DiagnosticHit`] records (capped at [`MAX_DIAGNOSTIC_HITS`]).
/// With `custom_pattern`, expects Boost regex groups: `$1` = file, `$2` = line, `$3` = column (optional),
/// `$4` = message (falling back to `$3` when `$4` is empty).
pub fn parse_diagnostics(
    input: &str,
    custom_pattern: Option<&str>,
) -> Result<Vec<DiagnosticHit>, SearchError> {
    let mut hits = Vec::new();
    if let Some(pattern) = custom_pattern
        && !pattern.is_empty()
    {
        // Validate regex on empty doc first so malformed patterns always error cleanly.
        let mut check = SearchDocument::new("");
        let flags = FindFlags {
            match_case: true,
            whole_word: false,
            dot_matches_newline: false,
            empty_match: EmptyMatch::None,
            allow_empty_at_start: false,
            skip_crlf_as_one: true,
        };
        let _ = check.find(pattern, 0, 0, flags)?;
        for line in input.lines() {
            if hits.len() >= MAX_DIAGNOSTIC_HITS {
                break;
            }
            let mut doc = SearchDocument::new(line);
            if doc.find(pattern, 0, line.len() as isize, flags)?.is_none() {
                continue;
            }
            let file = doc.format_all("$1").unwrap_or_default();
            let line_s = doc.format_all("$2").unwrap_or_default();
            let Ok(line_num) = line_s.trim().parse::<u32>() else {
                continue;
            };
            if file.trim().is_empty() || line_num == 0 {
                continue;
            }
            let g3 = doc.format_all("$3").unwrap_or_default();
            let g4 = doc.format_all("$4").unwrap_or_default();
            let (column, message) = if !g4.is_empty() {
                (g3.trim().parse::<u32>().ok().filter(|&c| c > 0), g4)
            } else {
                (None, g3)
            };
            let kind = classify_kind(message.split(':').next().unwrap_or(&message));
            let msg: String = message
                .trim()
                .chars()
                .take(MAX_DIAGNOSTIC_MESSAGE_CHARS)
                .collect();
            hits.push(DiagnosticHit {
                file: file.trim().to_owned(),
                line: line_num,
                column,
                kind,
                message: msg,
            });
        }
        return Ok(hits);
    }
    for line in input.lines() {
        if hits.len() >= MAX_DIAGNOSTIC_HITS {
            break;
        }
        if let Some(mut hit) = parse_default_diagnostic_line(line) {
            if hit.message.chars().count() > MAX_DIAGNOSTIC_MESSAGE_CHARS {
                hit.message = hit
                    .message
                    .chars()
                    .take(MAX_DIAGNOSTIC_MESSAGE_CHARS)
                    .collect();
            }
            hits.push(hit);
        }
    }
    Ok(hits)
}

/// Supported transparent single-file compression formats (`MAC-INSPECT-1`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompressedKind {
    Gzip,
    Bzip2,
}

/// Detects `.gz` or `.bz2` from file extension AND magic bytes.
pub fn detect_compressed(path: &Path, bytes: &[u8]) -> Option<CompressedKind> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "gz" if bytes.len() >= 2 && bytes[0] == 0x1F && bytes[1] == 0x8B => {
            Some(CompressedKind::Gzip)
        }
        "bz2" if bytes.len() >= 3 && &bytes[..3] == b"BZh" => Some(CompressedKind::Bzip2),
        _ => None,
    }
}

/// Decompresses single- or multi-member `bytes` with a strict output cap (`max_bytes`) to stop
/// decompression bombs (`T1`).
pub fn decompress_bounded(
    bytes: &[u8],
    kind: CompressedKind,
    max_bytes: usize,
) -> Result<Vec<u8>, String> {
    let cap = max_bytes as u64 + 1;
    let mut out = Vec::new();
    let res = match kind {
        CompressedKind::Gzip => MultiGzDecoder::new(bytes).take(cap).read_to_end(&mut out),
        CompressedKind::Bzip2 => MultiBzDecoder::new(bytes).take(cap).read_to_end(&mut out),
    };
    res.map_err(|e| format!("failed to decompress archive: {e}"))?;
    if out.len() > max_bytes {
        return Err(format!(
            "decompressed size exceeds {} MiB limit",
            max_bytes >> 20
        ));
    }
    Ok(out)
}

/// Indentation style read from `.editorconfig` (never mutates EOL or encoding).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndentStyle {
    Spaces,
    Tabs,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct IndentConfig {
    pub style: Option<IndentStyle>,
    pub tab_size: Option<u32>,
}

/// One EditorConfig glob against a name, by character: `?` takes one character, whatever its
/// UTF-8 length.
fn glob_match_slice(pat: &[char], text: &[char]) -> bool {
    if pat.len() > 256 || text.len() > 4096 {
        return false;
    }
    let mut dp = vec![false; text.len() + 1];
    dp[0] = true;
    let mut i = 0usize;
    while i < pat.len() {
        let mut next = vec![false; text.len() + 1];
        if i + 1 < pat.len() && pat[i] == '*' && pat[i + 1] == '*' {
            while i < pat.len() && pat[i] == '*' {
                i += 1;
            }
            if i < pat.len() && pat[i] == '/' {
                i += 1;
                let mut seen = false;
                for j in 0..=text.len() {
                    if dp[j] {
                        next[j] = true;
                        seen = true;
                    }
                    if seen && j < text.len() && text[j] == '/' {
                        next[j + 1] = true;
                    }
                }
            } else {
                next[0] = dp[0];
                for j in 0..text.len() {
                    next[j + 1] = dp[j + 1] || next[j];
                }
            }
        } else if pat[i] == '*' {
            i += 1;
            next[0] = dp[0];
            for j in 0..text.len() {
                next[j + 1] = dp[j + 1] || (next[j] && text[j] != '/');
            }
        } else if pat[i] == '?' {
            i += 1;
            for j in 0..text.len() {
                if dp[j] && text[j] != '/' {
                    next[j + 1] = true;
                }
            }
        } else {
            let b = pat[i];
            i += 1;
            for j in 0..text.len() {
                if dp[j] && text[j] == b {
                    next[j + 1] = true;
                }
            }
        }
        dp = next;
    }
    dp[text.len()]
}

fn editorconfig_glob_matches(pattern: &str, rel_path: &str) -> bool {
    const MAX_BRACE_ALTERNATIVES: usize = 32;
    let pat = pattern.trim();
    if pat == "*" || pat == "**" {
        return true;
    }
    let (norm_pat, target) = if pat.contains('/') {
        (
            pat.trim_start_matches('/'),
            rel_path.trim_start_matches('/'),
        )
    } else {
        (pat, rel_path.rsplit('/').next().unwrap_or(rel_path))
    };
    if norm_pat.len() > 256 || target.len() > 4096 {
        return false;
    }
    let target_chars: Vec<char> = target.chars().collect();
    if let Some(open) = norm_pat.find('{')
        && let Some(rel_close) = norm_pat[open + 1..].find('}')
    {
        let close = open + 1 + rel_close;
        let prefix = &norm_pat[..open];
        let suffix = &norm_pat[close + 1..];
        return norm_pat[open + 1..close]
            .split(',')
            .take(MAX_BRACE_ALTERNATIVES)
            .any(|alt| {
                let expanded = format!("{prefix}{}{suffix}", alt.trim());
                glob_match_slice(&expanded.chars().collect::<Vec<_>>(), &target_chars)
            });
    }
    glob_match_slice(&norm_pat.chars().collect::<Vec<_>>(), &target_chars)
}

fn read_regular_file_capped(path: &Path, max_bytes: usize) -> Option<String> {
    #[cfg(unix)]
    let file = {
        use std::os::unix::fs::OpenOptionsExt as _;
        std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
            .ok()?
    };
    #[cfg(not(unix))]
    let file = std::fs::File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > max_bytes as u64 {
        return None;
    }
    let mut buf = Vec::new();
    file.take(max_bytes as u64 + 1).read_to_end(&mut buf).ok()?;
    if buf.len() > max_bytes {
        return None;
    }
    String::from_utf8(buf).ok()
}

/// Parses one `.editorconfig` file for `file_name`, returning `(is_root, indent_config)`.
pub fn parse_editorconfig(content: &str, file_name: &str) -> (bool, IndentConfig) {
    let mut is_root = false;
    let mut in_matching = false;
    let mut seen_section = false;
    let mut config = IndentConfig::default();

    for raw in content.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(section) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            seen_section = true;
            in_matching = editorconfig_glob_matches(section, file_name);
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let key = k.trim().to_ascii_lowercase();
        let val = v.trim().to_ascii_lowercase();
        if !seen_section {
            if key == "root" && val == "true" {
                is_root = true;
            }
            continue;
        }
        if !in_matching {
            continue;
        }
        match key.as_str() {
            "indent_style" => match val.as_str() {
                "space" => config.style = Some(IndentStyle::Spaces),
                "tab" => config.style = Some(IndentStyle::Tabs),
                _ => {}
            },
            "indent_size" | "tab_width" => {
                if let Ok(n) = val.parse::<u32>()
                    && (1..=16).contains(&n)
                {
                    config.tab_size = Some(n);
                }
            }
            _ => {}
        }
    }
    (is_root, config)
}

/// Walks upward from `file_path` (at most `max_depth` ancestors) merging `.editorconfig` indent rules.
pub fn editorconfig_for_path(file_path: &Path, max_depth: usize) -> IndentConfig {
    let Some(file_name) = file_path.file_name().and_then(|n| n.to_str()) else {
        return IndentConfig::default();
    };
    let mut layers = Vec::new();
    let mut dir = file_path.parent();
    for _ in 0..max_depth {
        let Some(current) = dir else {
            break;
        };
        let candidate = current.join(".editorconfig");
        if let Some(content) = read_regular_file_capped(&candidate, 64 * 1024) {
            let rel = file_path
                .strip_prefix(current)
                .ok()
                .and_then(|p| p.to_str())
                .unwrap_or(file_name);
            let (is_root, cfg) = parse_editorconfig(&content, rel);
            layers.push(cfg);
            if is_root {
                break;
            }
        }
        dir = current.parent();
    }
    let mut merged = IndentConfig::default();
    for cfg in layers.into_iter().rev() {
        if cfg.style.is_some() {
            merged.style = cfg.style;
        }
        if cfg.tab_size.is_some() {
            merged.tab_size = cfg.tab_size;
        }
    }
    merged
}

/// Finds a sibling counterpart file (e.g. `foo.h` <-> `foo.c`/`foo.cpp`, `foo.ts` <-> `foo.test.ts`).
pub fn find_counterpart(path: &Path, siblings: &[PathBuf]) -> Option<PathBuf> {
    let file_name = path.file_name()?.to_str()?;
    let (stem, ext) = file_name.rsplit_once('.')?;
    let ext_low = ext.to_ascii_lowercase();

    let candidates: Vec<String> = match ext_low.as_str() {
        "h" | "hh" | "hpp" | "hxx" => ["c", "cc", "cpp", "cxx", "m", "mm"]
            .into_iter()
            .map(|e| format!("{stem}.{e}"))
            .collect(),
        "c" | "cc" | "cpp" | "cxx" | "m" | "mm" => ["h", "hpp", "hh", "hxx"]
            .into_iter()
            .map(|e| format!("{stem}.{e}"))
            .collect(),
        "ts" | "tsx" | "js" | "jsx" => {
            if let Some(base) = stem
                .strip_suffix(".test")
                .or_else(|| stem.strip_suffix(".spec"))
            {
                vec![format!("{base}.{ext_low}")]
            } else {
                vec![
                    format!("{stem}.test.{ext_low}"),
                    format!("{stem}.spec.{ext_low}"),
                ]
            }
        }
        "rs" => {
            if let Some(base) = stem.strip_suffix("_test") {
                vec![format!("{base}.rs")]
            } else {
                vec![format!("{stem}_test.rs")]
            }
        }
        "py" => {
            if let Some(base) = stem.strip_prefix("test_") {
                vec![format!("{base}.py")]
            } else if let Some(base) = stem.strip_suffix("_test") {
                vec![format!("{base}.py")]
            } else {
                vec![format!("test_{stem}.py"), format!("{stem}_test.py")]
            }
        }
        _ => return None,
    };

    for candidate in &candidates {
        if let Some(found) = siblings.iter().find(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case(candidate))
        }) {
            return Some(found.clone());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_diagnostics_handles_default_and_custom_boost_regex() {
        let sample = "/work/a.rs:12:5: error[E0308]: mismatched types\n\
                      /work/b.py:4: warning: unused import\n\
                      noise line\n";
        let hits = parse_diagnostics(sample, None).expect("default parse");
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].file, "/work/a.rs");
        assert_eq!(hits[0].line, 12);
        assert_eq!(hits[0].column, Some(5));
        assert_eq!(hits[0].kind, DiagnosticKind::Error);
        assert_eq!(hits[1].kind, DiagnosticKind::Warning);

        let custom = parse_diagnostics(
            "FILE=/tmp/x.c LINE=99 MSG=boom\n",
            Some(r"FILE=(\S+)\s+LINE=(\d+)\s+MSG=(.*)"),
        )
        .expect("custom regex");
        assert_eq!(custom.len(), 1);
        assert_eq!(custom[0].file, "/tmp/x.c");
        assert_eq!(custom[0].line, 99);
        assert_eq!(custom[0].message, "boom");

        assert!(parse_diagnostics("x", Some("(")).is_err());
    }

    #[test]
    fn parse_and_walk_editorconfig_respects_root_and_ignores_eol() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(
            dir.path().join(".editorconfig"),
            "root = true\n[*]\nindent_style = space\nindent_size = 4\nend_of_line = crlf\n[src/*.rs]\nindent_size = 3\n[src/**/*.rs]\nindent_size = 2\n",
        )
        .expect("write root");
        let sub = dir.path().join("src");
        let nested = sub.join("nested");
        std::fs::create_dir_all(&nested).expect("mkdir");
        std::fs::write(sub.join(".editorconfig"), "[*.rs]\nindent_style = tab\n")
            .expect("write sub");

        let cfg = editorconfig_for_path(&sub.join("main.rs"), 8);
        assert_eq!(cfg.style, Some(IndentStyle::Tabs));
        assert_eq!(cfg.tab_size, Some(2));

        // Single `*` in `src/*.rs` must not match nested paths, while `src/**/*.rs` does.
        let nested_cfg = editorconfig_for_path(&nested.join("leaf.rs"), 8);
        assert_eq!(nested_cfg.style, Some(IndentStyle::Tabs));
        assert_eq!(nested_cfg.tab_size, Some(2));
        assert!(!editorconfig_glob_matches("src/*.rs", "src/nested/leaf.rs"));
        assert!(editorconfig_glob_matches("src/*.rs", "src/main.rs"));
        assert!(editorconfig_glob_matches(
            "src/**/*.rs",
            "src/nested/leaf.rs"
        ));
    }

    #[test]
    fn find_counterpart_matches_c_ts_and_rust_pairs() {
        let siblings = vec![
            PathBuf::from("/p/foo.cpp"),
            PathBuf::from("/p/foo.h"),
            PathBuf::from("/p/app.test.ts"),
            PathBuf::from("/p/app.ts"),
        ];
        assert_eq!(
            find_counterpart(Path::new("/p/foo.h"), &siblings),
            Some(PathBuf::from("/p/foo.cpp"))
        );
        assert_eq!(
            find_counterpart(Path::new("/p/app.ts"), &siblings),
            Some(PathBuf::from("/p/app.test.ts"))
        );
        assert_eq!(
            find_counterpart(Path::new("/p/app.test.ts"), &siblings),
            Some(PathBuf::from("/p/app.ts"))
        );
    }
}
