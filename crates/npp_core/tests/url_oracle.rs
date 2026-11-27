//! URL-ORACLE-1: Notepad++'s own URL detection tests (`PowerEditor/Test/UrlDetection` at v8.9.9)
//! run against [`npp_core::url::find`]. Each `verifyUrlDetection_*` file holds pairs of lines,
//! `u <text> u` and right below it `m <mask> m`, one `0`/`1` per character of the text
//! (`readMe.txt`); `verifyUrlDetection.lua` moves the caret one character at a time and reads
//! `URL_INDIC` there. `<file>.expected.result` records what Notepad++ itself did: `OK` where it
//! matched the mask, `KO` with its own mask on the `ko` line where it did not. Notepad++'s
//! result is the expectation: the `ko` mask where one is recorded, the file's mask otherwise.
//!
//! The oracle is read from the clone that `TESSERA_NPP_ORACLE` names; without it the test is
//! skipped, so a build does not need the clone.

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use npp_core::formats::config::DEFAULT_URI_SCHEMES;
use npp_core::url::find;

/// `verifyUrlDetection.lua:1-2`.
const FILES: [&str; 2] = ["verifyUrlDetection_1a", "verifyUrlDetection_1b"];

fn read_utf8(path: &PathBuf) -> String {
    let bytes = fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
    String::from_utf8(bytes.to_vec()).expect("UTF-8")
}

/// The mask Tessera gives the text of a `u … u` line, as the Lua script reads it: one digit per
/// character from after `u ` up to ` u`.
fn tessera_mask(line: &str) -> String {
    let ranges = find(line, DEFAULT_URI_SCHEMES);
    let inner = &line[2..line.len() - 2];
    let digits: String = inner
        .char_indices()
        .map(|(i, _)| {
            let at = i + 2;
            if ranges.iter().any(|r| r.contains(&at)) {
                '1'
            } else {
                '0'
            }
        })
        .collect();
    format!("m {digits} m")
}

fn is_pair_line(line: &str, mark: char) -> bool {
    let open = format!("{mark} ");
    let close = format!(" {mark}");
    line.len() > 4 && line.starts_with(&open) && line.ends_with(&close)
}

#[test]
fn notepad_plus_plus_url_detection_tests() {
    let Some(root) = std::env::var_os("TESSERA_NPP_ORACLE").map(PathBuf::from) else {
        eprintln!(
            "skipped: set TESSERA_NPP_ORACLE to the Notepad++ v8.9.9 clone to run the oracle"
        );
        return;
    };
    let dir = root.join("PowerEditor/Test/UrlDetection");
    let mut total = 0;
    let mut failures = Vec::new();
    for file in FILES {
        let input = read_utf8(&dir.join(file));
        let recorded = read_utf8(&dir.join(format!("{file}.expected.result")));
        let recorded: Vec<&str> = recorded.lines().collect();
        // What Notepad++ did where it missed the mask: the `ko` line after `KO`, `ok`.
        let mut notepad_mask: HashMap<&str, &str> = HashMap::new();
        for (i, line) in recorded.iter().enumerate() {
            if let Some(text) = line.strip_prefix("KO\t") {
                let ko = recorded
                    .get(i + 2)
                    .and_then(|l| l.strip_prefix("ko\t"))
                    .unwrap_or_else(|| panic!("{file}.expected.result: KO without ko at {i}"));
                notepad_mask.insert(text, ko);
            }
        }
        let lines: Vec<&str> = input.lines().collect();
        for pair in lines.windows(2) {
            let (text, mask) = (pair[0], pair[1]);
            if !is_pair_line(text, 'u') || !is_pair_line(mask, 'm') {
                continue;
            }
            assert!(
                recorded.iter().any(|l| l.get(3..) == Some(text)),
                "{file}: {text} has no recorded result"
            );
            total += 1;
            let expected = notepad_mask.get(text).copied().unwrap_or(mask);
            let got = tessera_mask(text);
            if got != expected {
                failures.push(format!(
                    "{file}: {text}\n  expected {expected}\n  got      {got}"
                ));
            }
        }
    }
    eprintln!(
        "URL detection oracle: {} of {total} pass",
        total - failures.len()
    );
    assert!(total >= 140, "found only {total} cases");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
