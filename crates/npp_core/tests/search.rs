//! SRCH fixtures (docs/spec/04-search.md, "Fixtures"): each `expected.json` under
//! `fixtures/search/<id>/` states its provenance and citation and the values Notepad++ gives.

use std::ops::Range;
use std::path::Path;

use npp_core::doc::{Eol, Format, UniMode, encode, view};
use npp_core::search::marks::{FOUND, Indicator, MarkOptions, Marks, copy_marked};
use npp_core::search::{
    Direction, Error, Incremental, Mode, Next, Options, Replace, Searcher, Status, convert_extended,
};
use serde_json::Value;

/// The fixtures the M3 tickets deliver; a missing or extra one fails the replay.
const EXPECTED_IDS: &[&str] = &[
    "SRCH-ALL-01",
    "SRCH-ALL-02",
    "SRCH-ALL-03",
    "SRCH-ALL-04",
    "SRCH-ALL-06",
    "SRCH-ALL-07",
    "SRCH-ALL-08",
    "SRCH-ALL-09",
    "SRCH-EMPTY-01",
    "SRCH-EMPTY-02",
    "SRCH-EMPTY-03",
    "SRCH-EMPTY-04",
    "SRCH-EMPTY-05",
    "SRCH-EMPTY-06",
    "SRCH-EMPTY-07",
    "SRCH-EMPTY-08",
    "SRCH-EXT-01",
    "SRCH-EXT-02",
    "SRCH-EXT-03",
    "SRCH-EXT-04",
    "SRCH-EXT-05",
    "SRCH-EXT-06",
    "SRCH-EXT-07",
    "SRCH-EXT-08",
    "SRCH-EXT-09",
    "SRCH-EXT-10",
    "SRCH-EXT-11",
    "SRCH-EXT-12",
    "SRCH-MARK-01",
    "SRCH-MARK-02",
    "SRCH-MARK-03",
    "SRCH-MARK-04",
    "SRCH-MARK-05",
    "SRCH-MARK-06",
    "SRCH-NUL-01",
    "SRCH-NUL-02",
    "SRCH-NUL-03",
    "SRCH-NUL-04",
    "SRCH-REPL-01",
    "SRCH-REPL-02",
    "SRCH-REPL-03",
    "SRCH-REPL-04",
    "SRCH-REPL-05",
    "SRCH-REPL-06",
    "SRCH-SMP-01",
    "SRCH-SMP-02",
    "SRCH-SMP-03",
    "SRCH-SMP-04",
    "SRCH-WORD-01",
    "SRCH-WORD-02",
];

/// Checks whose expected values are a Tessera exception rather than Notepad++'s (each marked
/// `"provenance": "exception"` with the upstream behavior it departs from in `"exception"`).
const EXCEPTION_CHECKS: &[(&str, usize)] = &[("SRCH-NUL-03", 1)];

#[test]
fn srch_fixtures_replay() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/search");
    let mut ids: Vec<String> = std::fs::read_dir(&root)
        .expect("fixtures/search")
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    ids.sort();
    assert_eq!(ids, EXPECTED_IDS, "the fixture set");
    let mut failures = Vec::new();
    let mut exceptions = Vec::new();
    for id in &ids {
        let path = root.join(id).join("expected.json");
        let text = std::fs::read_to_string(&path).expect("expected.json");
        let fixture: Value = serde_json::from_str(&text).expect("JSON");
        assert_eq!(fixture["id"], id.as_str(), "{id}: id");
        let provenance = fixture["provenance"].as_str().unwrap_or_default();
        assert!(
            matches!(provenance, "source-derived" | "local-reference" | "oracle"),
            "{id}: provenance {provenance:?}"
        );
        assert!(
            !fixture["citation"].as_str().unwrap_or_default().is_empty(),
            "{id}: citation"
        );
        let checks = fixture["checks"].as_array().expect("checks");
        assert!(!checks.is_empty(), "{id}: no checks");
        for (index, check) in checks.iter().enumerate() {
            match check.get("provenance").and_then(Value::as_str) {
                None => {}
                Some("exception") => {
                    assert!(
                        !check["exception"].as_str().unwrap_or_default().is_empty(),
                        "{id} check {index}: an exception names the upstream behavior"
                    );
                    exceptions.push((id.clone(), index));
                }
                Some(other) => panic!("{id} check {index}: provenance {other:?}"),
            }
            if let Err(message) = run_check(check) {
                failures.push(format!("{id} check {index}: {message}"));
            }
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
    let expected: Vec<(String, usize)> = EXCEPTION_CHECKS
        .iter()
        .map(|&(id, index)| (id.to_owned(), index))
        .collect();
    assert_eq!(exceptions, expected, "the exception checks");
}

fn run_check(check: &Value) -> Result<(), String> {
    match check["kind"].as_str() {
        Some("extended") => {
            let query: Vec<u16> = str_of(check, "query").encode_utf16().collect();
            let units: Vec<u16> = check["units"]
                .as_array()
                .expect("units")
                .iter()
                .map(|unit| unit.as_u64().expect("unit") as u16)
                .collect();
            let got = convert_extended(&query);
            (got == units)
                .then_some(())
                .ok_or(format!("units {got:?}, expected {units:?}"))
        }
        Some("find_next") => {
            let mut searcher = Searcher::new(str_of(check, "text"));
            let options = options(&check["options"]);
            let mut selection = range(&check["selection"]);
            for (index, step) in check["steps"].as_array().expect("steps").iter().enumerate() {
                let found = searcher
                    .find_next(str_of(check, "query"), &options, selection.clone())
                    .map_err(|error| format!("step {index}: {error}"))?;
                let got = found.as_ref().map(|found| {
                    (
                        found.target.clone(),
                        found.selection.clone(),
                        status(found.status),
                    )
                });
                let expected = (!step.is_null()).then(|| {
                    (
                        range(&step["target"]),
                        range(&step["selection"]),
                        str_of(step, "status"),
                    )
                });
                if got != expected {
                    return Err(format!("step {index}: got {got:?}, expected {expected:?}"));
                }
                if let Some(found) = found {
                    selection = found.selection;
                }
            }
            Ok(())
        }
        Some("count") => {
            let mut searcher = Searcher::new(str_of(check, "text"));
            let got = searcher
                .count(
                    str_of(check, "query"),
                    &options(&check["options"]),
                    range(&check["selection"]),
                )
                .map_err(|error| error.to_string())?
                .matches;
            let expected = check["count"].as_u64().expect("count") as usize;
            (got == expected)
                .then_some(())
                .ok_or(format!("count {got}, expected {expected}"))
        }
        Some("replace_all") => {
            let text = str_of(check, "text");
            let mut searcher = Searcher::new(text);
            let done = searcher
                .replace_all(
                    str_of(check, "query"),
                    str_of(check, "replacement"),
                    &options(&check["options"]),
                    range(&check["selection"]),
                )
                .map_err(|error| error.to_string())?;
            let result = str_of(check, "result");
            let count = check["count"].as_u64().expect("count") as usize;
            let after =
                (!check["selection_after"].is_null()).then(|| range(&check["selection_after"]));
            // The edits, applied to the text before Replace All, give the same result.
            let mut edited = String::new();
            let mut at = 0;
            for (range, with) in &done.edits {
                if range.start < at || range.end > text.len() || range.start > range.end {
                    return Err(format!("edits out of order: {:?}", done.edits));
                }
                edited.push_str(&text[at..range.start]);
                edited.push_str(with);
                at = range.end;
            }
            edited.push_str(&text[at..]);
            let got = (
                searcher.text(),
                done.count,
                done.selection.clone(),
                edited.as_str(),
            );
            let expected = (result, count, after, result);
            (got == expected)
                .then_some(())
                .ok_or(format!("got {got:?}, expected {expected:?}"))
        }
        Some("replace") => {
            // Replace clicked once per step, each from the selection the last one left.
            let mut searcher = Searcher::new(str_of(check, "text"));
            let options = options(&check["options"]);
            let stop = check["stop"].as_bool().unwrap_or(false);
            let mut selection = range(&check["selection"]);
            for (index, step) in check["steps"].as_array().expect("steps").iter().enumerate() {
                let before = searcher.text().to_owned();
                let done = searcher
                    .replace(
                        str_of(check, "query"),
                        str_of(check, "replacement"),
                        &options,
                        selection.clone(),
                        stop,
                    )
                    .map_err(|error| format!("step {index}: {error}"))?
                    .ok_or(format!("step {index}: an empty query"))?;
                let (outcome, after, caret, next) = match &done {
                    Replace::NotFound => ("not_found", selection.clone(), None, None),
                    Replace::Selected(found) => ("selected", found.selection.clone(), None, None),
                    Replace::Replaced { edit, caret, next } => {
                        let (range, with) = edit;
                        let edited =
                            format!("{}{with}{}", &before[..range.start], &before[range.end..]);
                        if edited != searcher.text() {
                            return Err(format!("step {index}: the edit gives {edited:?}"));
                        }
                        let (after, next) = match next {
                            Next::Stopped => (*caret..*caret, "stopped"),
                            Next::Found(found) => (found.selection.clone(), status(found.status)),
                            Next::NotFound => (*caret..*caret, "not_found"),
                            Next::Failed(error) => return Err(format!("step {index}: {error}")),
                        };
                        ("replaced", after, Some(*caret), Some(next))
                    }
                };
                let got = (
                    outcome,
                    searcher.text().to_owned(),
                    after.clone(),
                    caret,
                    next,
                );
                let expected = (
                    str_of(step, "outcome"),
                    str_of(step, "result").to_owned(),
                    range(&step["selection"]),
                    step["caret"].as_u64().map(|caret| caret as usize),
                    step["next"].as_str(),
                );
                if got != expected {
                    return Err(format!("step {index}: got {got:?}, expected {expected:?}"));
                }
                selection = after;
            }
            Ok(())
        }
        Some("mark") => {
            let text = str_of(check, "text");
            let mut searcher = Searcher::new(text);
            let mut marks = marks_before(check, text);
            let mark = MarkOptions {
                purge: check["purge"].as_bool().expect("purge"),
                bookmark_line: check["bookmark_line"].as_bool().expect("bookmark_line"),
            };
            let done = marks
                .mark_all(
                    &mut searcher,
                    str_of(check, "query"),
                    &options(&check["options"]),
                    mark,
                    range(&check["selection"]),
                )
                .map_err(|error| error.to_string())?;
            let got = (
                done.count,
                marks.layers[FOUND].runs().to_vec(),
                marks.bookmarks.iter().copied().collect::<Vec<_>>(),
                done.empty_found,
            );
            let expected = (
                check["count"].as_u64().expect("count") as usize,
                ranges(&check["marks"]),
                lines(&check["bookmarks"]),
                check["empty_found"].as_bool().expect("empty_found"),
            );
            (got == expected)
                .then_some(())
                .ok_or(format!("got {got:?}, expected {expected:?}"))
        }
        Some("clear_marks") => {
            let text = str_of(check, "text");
            let mut marks = marks_before(check, text);
            marks.clear(
                text,
                &options(&check["options"]),
                check["bookmark_line"].as_bool().expect("bookmark_line"),
                range(&check["selection"]),
            );
            let got = (
                marks.layers[FOUND].runs().to_vec(),
                marks.bookmarks.iter().copied().collect::<Vec<_>>(),
            );
            let expected = (ranges(&check["marks"]), lines(&check["bookmarks"]));
            (got == expected)
                .then_some(())
                .ok_or(format!("got {got:?}, expected {expected:?}"))
        }
        Some("copy_marked") => {
            let text = str_of(check, "text");
            let layers: Vec<Indicator> = check["layers"]
                .as_array()
                .expect("layers")
                .iter()
                .map(|layer| {
                    let mut indicator = Indicator::new(text.len());
                    for run in ranges(layer) {
                        indicator.fill(run);
                    }
                    indicator
                })
                .collect();
            let layers: Vec<&Indicator> = layers.iter().collect();
            let got = copy_marked(text, &layers, check["all"].as_bool().expect("all"));
            let expected = check["copied"].as_str().map(str::to_owned);
            (got == expected)
                .then_some(())
                .ok_or(format!("got {got:?}, expected {expected:?}"))
        }
        other => Err(format!("unknown check kind {other:?}")),
    }
}

/// The marks a check starts from: indicator 31's runs and the bookmarked lines.
fn marks_before(check: &Value, text: &str) -> Marks {
    let mut marks = Marks::new(text.len());
    for run in ranges(&check["marks_before"]) {
        marks.layers[FOUND].fill(run);
    }
    marks.bookmarks.extend(lines(&check["bookmarks_before"]));
    marks
}

fn ranges(value: &Value) -> Vec<Range<usize>> {
    value
        .as_array()
        .expect("ranges")
        .iter()
        .map(range)
        .collect()
}

fn lines(value: &Value) -> Vec<usize> {
    value
        .as_array()
        .expect("lines")
        .iter()
        .map(|line| line.as_u64().expect("line") as usize)
        .collect()
}

fn str_of<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key]
        .as_str()
        .unwrap_or_else(|| panic!("{key} is not a string"))
}

fn range(value: &Value) -> Range<usize> {
    let pair = value.as_array().expect("[start, end]");
    pair[0].as_u64().expect("start") as usize..pair[1].as_u64().expect("end") as usize
}

fn status(status: Status) -> &'static str {
    match status {
        Status::Found => "found",
        Status::EndReached => "end_reached",
        Status::TopReached => "top_reached",
    }
}

fn options(value: &Value) -> Options {
    let flag = |key: &str| value[key].as_bool().unwrap_or(false);
    Options {
        mode: match value["mode"].as_str().unwrap_or("normal") {
            "normal" => Mode::Normal,
            "extended" => Mode::Extended,
            "regex" => Mode::Regex,
            other => panic!("mode {other:?}"),
        },
        match_case: flag("match_case"),
        whole_word: flag("whole_word"),
        wrap: flag("wrap"),
        direction: match value["direction"].as_str().unwrap_or("down") {
            "down" => Direction::Down,
            "up" => Direction::Up,
            other => panic!("direction {other:?}"),
        },
        dot_matches_newline: flag("dot_matches_newline"),
        in_selection: flag("in_selection"),
        ..Options::default()
    }
}

fn find_one(text: &str, query: &str, options: &Options) -> Option<Range<usize>> {
    let len = text.len() as isize;
    Searcher::new(text)
        .find(
            query,
            0,
            len,
            options,
            npp_core::search::Operation::FindNext,
        )
        .expect("plain search")
}

#[test]
fn find_previous_ends_before_the_caret() {
    // Up starts at selection end - 1 (FindReplaceDlg.cpp:3029-3033) and FindText's limit is the
    // larger end (Document.cxx:2379-2384), so a match must end before the caret: from a caret at
    // the end, the "ab" touching it is skipped and the wrap search reports the top reached.
    for match_case in [false, true] {
        let options = Options {
            direction: Direction::Up,
            wrap: true,
            match_case,
            ..Options::default()
        };
        let mut searcher = Searcher::new("ab ab");
        let mut selection = 5..5;
        let mut got = Vec::new();
        for _ in 0..3 {
            let found = searcher
                .find_next("ab", &options, selection.clone())
                .expect("plain")
                .expect("a match");
            got.push((found.selection.clone(), found.status));
            selection = found.selection;
        }
        assert_eq!(
            got,
            vec![
                (0..2, Status::Found),
                (3..5, Status::TopReached),
                (0..2, Status::Found),
            ],
            "match case {match_case}"
        );
    }
}

#[test]
fn case_folding_follows_scintilla() {
    // CaseFolderUnicode::Fold (CaseFolder.cxx:54-60) folds the query; each document character is
    // folded alone and the match length is the document's (Document.cxx:2436-2490). Folds from
    // CaseConvert.cxx: ß and U+1E9E to "ss", U+212A to "k", U+0130 to "i" U+0307.
    let options = Options::default();
    assert_eq!(find_one("Straße", "SS", &options), Some(4..6));
    assert_eq!(find_one("Strasse", "ß", &options), Some(4..6));
    assert_eq!(find_one("\u{212A}m", "k", &options), Some(0..3));
    assert_eq!(find_one("\u{130}", "i", &options), None);
    assert_eq!(find_one("\u{130}", "i\u{307}", &options), Some(0..2));
    assert_eq!(find_one("ÉCOLE", "école", &options), Some(0..6));
    let exact = Options {
        match_case: true,
        ..Options::default()
    };
    assert_eq!(find_one("ÉCOLE", "école", &exact), None);
}

#[test]
fn invalid_regex_is_an_error() {
    // −2 from the wrapper (BoostRegExSearch.cxx:349-354) is FIND_INVALID_REGULAR_EXPRESSION.
    let options = Options {
        mode: Mode::Regex,
        ..Options::default()
    };
    let mut searcher = Searcher::new("ab");
    assert!(matches!(
        searcher.find_next("(", &options, 0..0),
        Err(npp_core::search::Error::InvalidRegex(_))
    ));
    assert!(matches!(
        searcher.count("(", &options, 0..0),
        Err(npp_core::search::Error::InvalidRegex(_))
    ));
}

/// Count notes a zero-length Regex match for the status line's reason (`ProcessCountAll`,
/// `FindReplaceDlg.cpp:3785-3788`); Normal mode never does.
#[test]
fn count_notes_a_zero_length_regex_match() {
    let regex = Options {
        mode: Mode::Regex,
        wrap: true,
        ..Options::default()
    };
    let mut searcher = Searcher::new("a\nb\n");
    let count = searcher.count("^", &regex, 0..0).expect("count");
    assert_eq!((count.matches, count.empty_found), (3, true));
    let count = searcher.count("a", &regex, 0..0).expect("count");
    assert_eq!((count.matches, count.empty_found), (1, false));
}

/// Find All (`processAll(ProcessFindAll)`, `FindReplaceDlg.cpp:3341-3420`, `:3602-3649`) searches
/// the whole document whatever the direction and Wrap around (`isEntire`), or the selection only
/// with In selection; a zero-length match is a hit like any other.
#[test]
fn find_all_takes_the_whole_document_or_the_selection() {
    let up = Options {
        direction: Direction::Up,
        ..Options::default()
    };
    let mut searcher = Searcher::new("ab ab\nab");
    let hits = searcher.find_all("ab", &up, 3..5).expect("find all");
    assert_eq!(hits, [0..2, 3..5, 6..8]);
    let in_selection = Options {
        in_selection: true,
        ..Options::default()
    };
    let hits = searcher
        .find_all("ab", &in_selection, 2..8)
        .expect("find all");
    assert_eq!(hits, [3..5, 6..8]);
    let regex = Options {
        mode: Mode::Regex,
        ..Options::default()
    };
    let hits = searcher.find_all("^", &regex, 0..0).expect("find all");
    assert_eq!(hits, [0..0, 6..6]);
    assert!(matches!(
        searcher.find_all("(", &regex, 0..0),
        Err(Error::InvalidRegex(_))
    ));
}

#[test]
fn random_searches_never_panic() {
    ends(random_searches);
}

fn random_searches() {
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    const TEXT: &[&str] = &[
        "a",
        "B",
        "é",
        "\u{1F600}",
        "\r\n",
        "\n",
        "\r",
        "\0",
        " ",
        "ß",
        "_",
        "\u{FFFE}",
        "\u{FDD0}",
    ];
    const QUERY: &[&str] = &[
        "a",
        "b",
        "\\0",
        "\\0é",
        "é\\0",
        "\\r\\n",
        "\\x",
        "\\u",
        "^",
        "$",
        ".",
        "\\b",
        "x*",
        "(",
        "\u{1F600}",
        "ss",
        "\\",
        "a\\0",
        "(?<=\\K.)",
        "(?<=\\Ka)",
        "(?=.\\K)",
    ];
    const WITH: &[&str] = &["", "x", "\\0y", "$&", "\\U$&\\E", "\r\n", "é"];
    for round in 0..4_000 {
        let text: String = (0..next() % 10)
            .map(|_| TEXT[(next() % TEXT.len() as u64) as usize])
            .collect();
        let query: String = (0..1 + next() % 3)
            .map(|_| QUERY[(next() % QUERY.len() as u64) as usize])
            .collect();
        let bits = next();
        let options = Options {
            mode: [Mode::Normal, Mode::Extended, Mode::Regex][(bits % 3) as usize],
            match_case: bits & 4 != 0,
            whole_word: bits & 8 != 0,
            wrap: bits & 16 != 0,
            direction: if bits & 32 != 0 {
                Direction::Up
            } else {
                Direction::Down
            },
            dot_matches_newline: bits & 64 != 0,
            in_selection: bits & 128 != 0,
            incremental: [Incremental::Not, Incremental::First, Incremental::Next]
                [((bits >> 8) % 3) as usize],
        };
        let edges: Vec<usize> = (0..=text.len())
            .filter(|&at| text.is_char_boundary(at))
            .collect();
        let a = edges[(next() % edges.len() as u64) as usize];
        let b = edges[(next() % edges.len() as u64) as usize];
        let selection = a.min(b)..a.max(b);
        let context = format!("round {round}: {query:?} on {text:?} {options:?} {selection:?}");
        let mut searcher = Searcher::new(&text);
        // Find Previous with a \K lookbehind never ends in Notepad++: the wrapper's backward
        // search restarts from the match start, which \K puts before the search start
        // (BoostRegExSearch.cxx:413-425, vendored). Not exercised here; see the M3 open points.
        let hangs_upstream = options.mode == Mode::Regex
            && options.direction == Direction::Up
            && query.contains("\\K");
        if !hangs_upstream
            && let Ok(Some(found)) = searcher.find_next(&query, &options, selection.clone())
        {
            assert!(found.selection.start <= found.selection.end, "{context}");
            assert!(found.selection.end <= text.len(), "{context}");
            let current = searcher.text();
            assert!(
                current.is_char_boundary(found.selection.start)
                    && current.is_char_boundary(found.selection.end),
                "{context}: selection {:?} splits a character",
                found.selection
            );
            assert!(found.target.start <= found.target.end, "{context}");
        }
        let _ = searcher.count(&query, &options, selection.clone());
        let with = WITH[(next() % WITH.len() as u64) as usize];
        if let Ok(done) = searcher.replace_all(&query, with, &options, selection) {
            // The edits, applied to the old text, give the searcher's text.
            let mut edited = String::new();
            let mut at = 0;
            for (range, with) in &done.edits {
                assert!(at <= range.start && range.start <= range.end, "{context}");
                assert!(range.end <= text.len(), "{context}");
                edited.push_str(&text[at..range.start]);
                edited.push_str(with);
                at = range.end;
            }
            edited.push_str(&text[at..]);
            assert_eq!(edited, searcher.text(), "{context} with {with:?}");
        }
    }
}

#[test]
fn replace_all_stopped_keeps_its_replacements() {
    // One cheap match, then Boost's complexity limit on the run of a's: searchInTarget reports
    // it as FIND_INVALID_REGULAR_EXPRESSION (−2) and processRange stops, keeping the replacement.
    let text = format!("c{}", "a".repeat(40));
    let options = Options {
        mode: Mode::Regex,
        wrap: true,
        ..Options::default()
    };
    let mut searcher = Searcher::new(&text);
    let done = searcher
        .replace_all("c|(a+)+b", "x", &options, 0..0)
        .expect("one replacement before the failure");
    assert_eq!(done.count, 1);
    assert_eq!(done.edits, vec![(0..1, "x".to_owned())]);
    assert!(
        matches!(done.stopped, Some(Error::InvalidRegex(_))),
        "{:?}",
        done.stopped
    );
    assert_eq!(searcher.text(), format!("x{}", "a".repeat(40)));
    // A failure before any replacement is an error.
    let mut searcher = Searcher::new(&text[1..]);
    assert!(
        searcher
            .replace_all("c|(a+)+b", "x", &options, 0..0)
            .is_err()
    );
}

#[test]
fn replace_all_edits_apply_to_the_lf_text() {
    let lf = "ab\ncd\n\nefa\nb";
    let format = Format {
        mode: UniMode::Utf8NoBom,
        code_page: None,
        eol: Some(Eol::Windows),
        exceptions: vec![(5, Eol::Unix), (6, Eol::Mac)],
    };
    let regex = Options {
        mode: Mode::Regex,
        wrap: true,
        ..Options::default()
    };
    let extended = Options {
        mode: Mode::Extended,
        wrap: true,
        ..Options::default()
    };
    let cases: &[(&str, &str, &Options)] = &[
        ("\\r", "", &regex),
        ("\\n", "\\r", &regex),
        ("$", ";", &regex),
        ("^", "> ", &regex),
        ("^|a", "#", &regex),
        ("\\R", "\\n", &regex),
        ("\\r\\n", "\\n", &extended),
        ("\\n", "\\r\\n", &extended),
    ];
    for &(query, with, options) in cases {
        let view = view(lf, &format).expect("valid");
        let mut searcher = Searcher::new(view.text());
        let done = searcher
            .replace_all(query, with, options, 0..0)
            .unwrap_or_else(|error| panic!("{query:?}: {error}"));
        assert!(done.stopped.is_none(), "{query:?}");
        assert!(done.count > 0, "{query:?} replaced nothing");
        let edits: Vec<(Range<usize>, &str)> = done
            .edits
            .iter()
            .map(|(range, with)| (range.clone(), with.as_str()))
            .collect();
        let applied = view
            .apply(&edits)
            .unwrap_or_else(|error| panic!("{query:?}: {error}"));
        let mut new_lf = String::new();
        let mut at = 0;
        for (range, with) in &applied.edits {
            new_lf.push_str(&lf[at..range.start]);
            new_lf.push_str(with);
            at = range.end;
        }
        new_lf.push_str(&lf[at..]);
        let saved = encode(
            &new_lf,
            &Format {
                exceptions: applied.exceptions.clone(),
                ..format.clone()
            },
        )
        .unwrap_or_else(|error| panic!("{query:?}: {error}"));
        assert_eq!(saved, searcher.text().as_bytes(), "{query:?} -> {with:?}");
    }
}

/// Runs `f` on its own thread and fails if it has not returned in 20 seconds.
fn ends<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || send.send(f()));
    receive
        .recv_timeout(std::time::Duration::from_secs(20))
        .expect("the search loop never ended")
}

#[test]
fn queries_end_at_their_first_nul() {
    // processFindNext and processRange take lstrlen of the typed text and stop on an empty one
    // (FindReplaceDlg.cpp:2978, :3011, :3502-3510); the replacement too (:3526).
    for mode in [Mode::Normal, Mode::Extended, Mode::Regex] {
        let options = Options {
            mode,
            wrap: true,
            ..Options::default()
        };
        let (count, found, replaced, cut, cut_with) = ends(move || {
            let mut searcher = Searcher::new("ab");
            let count = searcher
                .count("\0x", &options, 0..0)
                .expect("count")
                .matches;
            let found = searcher.find_next("\0x", &options, 0..0).expect("find");
            let replaced = searcher
                .replace_all("\0x", "y", &options, 0..0)
                .expect("replace")
                .count;
            let cut = searcher
                .count("a\0b", &options, 0..0)
                .expect("count")
                .matches;
            searcher
                .replace_all("a", "x\0y", &options, 0..0)
                .expect("replace");
            (count, found, replaced, cut, searcher.text().to_owned())
        });
        assert_eq!((count, found, replaced), (0, None, 0), "{mode:?}");
        assert_eq!((cut, cut_with.as_str()), (1, "xb"), "{mode:?}");
    }
}

#[test]
fn a_search_that_repeats_ends_the_loop() {
    // A \K lookbehind match ending at the search start is non-empty, so the wrapper accepts it
    // again from the same start (BoostRegExSearch.cxx:377-396): Notepad++ never leaves
    // processRange. Tessera stops when a search returns the same match from the same range
    // over unchanged text.
    let options = Options {
        mode: Mode::Regex,
        wrap: true,
        ..Options::default()
    };
    let (count, replaced, text) = ends(move || {
        let mut searcher = Searcher::new("ab");
        let count = searcher
            .count("(?<=\\K.)", &options, 0..0)
            .expect("count")
            .matches;
        let done = searcher
            .replace_all("(?<=\\K.)", "x", &options, 0..0)
            .expect("replace");
        (count, done.count, searcher.text().to_owned())
    });
    assert_eq!((count, replaced, text.as_str()), (2, 2, "xb"));
}

#[test]
fn a_rewrite_cycle_ends_the_loop() {
    // a <-> b at one position: the first match (0..1, not a stall) gives bb, then the stalls
    // see b (-> ab), a (-> bb), and b again with the same range and match: a state seen
    // before, which Notepad++ would repeat forever.
    let options = Options {
        mode: Mode::Regex,
        wrap: true,
        ..Options::default()
    };
    let (count, text) = ends(move || {
        let mut searcher = Searcher::new("ab");
        let done = searcher
            .replace_all("(?<=\\K(?:(a)|b))", "(?1b:a)", &options, 0..0)
            .expect("replace");
        (done.count, searcher.text().to_owned())
    });
    assert_eq!((count, text.as_str()), (3, "bb"));
}

#[test]
fn a_finite_rewrite_chain_runs_to_its_end() {
    // Ten stall steps a -> b -> ... -> k, each a different text: Notepad++ makes all ten
    // replacements and ends when kZ no longer matches (FindReplaceDlg.cpp:3806).
    let options = Options {
        mode: Mode::Regex,
        wrap: true,
        ..Options::default()
    };
    let (count, text) = ends(move || {
        let mut searcher = Searcher::new("aZ");
        let done = searcher
            .replace_all(
                "(?<=\\K(?:(a)|(b)|(c)|(d)|(e)|(f)|(g)|(h)|(i)|(j)))",
                "(?1b)(?2c)(?3d)(?4e)(?5f)(?6g)(?7h)(?8i)(?9j)(?10k)",
                &options,
                0..0,
            )
            .expect("replace");
        (done.count, searcher.text().to_owned())
    });
    assert_eq!((count, text.as_str()), (10, "kZ"));
}

#[test]
fn a_growing_stall_run_ends() {
    // (?<=\\K.) -> xx on ab: each stall puts one more x before b and never returns to a state;
    // Notepad++ never ends. Tessera stops the run (a resource limit): whatever the count, each
    // replacement added one x.
    let options = Options {
        mode: Mode::Regex,
        wrap: true,
        ..Options::default()
    };
    let (count, stopped, text) = ends(move || {
        let mut searcher = Searcher::new("ab");
        let done = searcher
            .replace_all("(?<=\\K.)", "xx", &options, 0..0)
            .expect("replace");
        (done.count, done.stopped, searcher.text().to_owned())
    });
    // The first replacement (0..1) is not a stall; each later one grows the text by one byte,
    // and the run stops at exactly 1,000,000 growing steps (GROWING_STALLS).
    assert_eq!(count, 1_000_001);
    assert_eq!(
        stopped,
        Some(Error::GrowthLimit(count)),
        "the stop is reported"
    );
    assert_eq!(text, format!("{}b", "x".repeat(count + 1)));
}

#[test]
fn replace_all_of_a_million_adjacent_matches_is_fast() {
    // a -> b over 1,000,000 a's: a million edits, each next to the last. Scintilla keeps the
    // text in a gap buffer (scintilla/src/SplitVector.h, CellBuffer), so each costs about the
    // same; a generous bound, not a tuned one.
    const N: usize = 1_000_000;
    let options = Options {
        wrap: true,
        ..Options::default()
    };
    let (count, took, text) = ends(move || {
        let mut searcher = Searcher::new(&"a".repeat(N));
        let begun = std::time::Instant::now();
        let done = searcher
            .replace_all("a", "b", &options, 0..0)
            .expect("replace");
        let took = begun.elapsed();
        (done.count, took, searcher.text().to_owned())
    });
    assert_eq!(count, N);
    assert!(text.len() == N && text.bytes().all(|byte| byte == b'b'));
    assert!(took < std::time::Duration::from_secs(5), "took {took:?}");
}

#[test]
fn a_long_growing_stall_run_finishes() {
    // (?<!x{5000})(?<=\K.) -> xx on ab: 0..1 gives xxb; stalls at starts 2..4999 each add an x;
    // at 5000 the negative lookbehind fails, and b (5000..5001, ending the range) is the last
    // match: 5000 replacements, then x repeated 5002 times (FindReplaceDlg.cpp:3806).
    let options = Options {
        mode: Mode::Regex,
        wrap: true,
        ..Options::default()
    };
    let (count, stopped, text) = ends(move || {
        let mut searcher = Searcher::new("ab");
        let done = searcher
            .replace_all("(?<!x{5000})(?<=\\K.)", "xx", &options, 0..0)
            .expect("replace");
        (done.count, done.stopped, searcher.text().to_owned())
    });
    assert_eq!((count, stopped), (5000, None));
    assert_eq!(text, "x".repeat(5002));
}
