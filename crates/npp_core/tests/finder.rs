//! The search results panel's text and styles (SRCH-FINDER-1). Expected values are derived by
//! hand from Notepad++ v8.9.9: `Finder::addSearchLine`, `addFileNameTitle`, `addFileHitCount`,
//! `addSearchResultInfo`, `foundLine` (`ScintillaComponent/FindReplaceDlg.cpp:5735-5966`), the
//! Find All branch of `processRange` (`:3602-3649`), `WcharMbcsConvertor::char2wchar` and
//! `wchar2char` (`MISC/Common/Common.cpp:476-600`), `nbDigitsFromNbLines` (`:1549-1569`) and
//! `ColouriseSearchResultLine` (`lexilla/lexers/LexSearchResult.cxx:58-107`): provenance source-derived.

// Hit lists of one range are lists, not ranges to expand.
#![allow(clippy::single_range_in_vec_init)]

use std::ops::Range;

use npp_core::search::finder::{FileHits, Kind, Line, Style, Summary, finder_block};
use npp_core::search::{Mode, Options};

fn summary<'a>(query: &'a str, options: &'a Options, searched: usize) -> Summary<'a> {
    Summary {
        query,
        options,
        selection: false,
        line_filter: false,
        searched,
        grouping: ",",
    }
}

fn hit(number: usize, segments: &[(usize, usize)], hits: &[Range<usize>]) -> Line {
    Line {
        kind: Kind::Hit(number),
        segments: segments.to_vec(),
        hits: hits.to_vec(),
    }
}

fn header(kind: Kind) -> Line {
    Line {
        kind,
        segments: Vec::new(),
        hits: Vec::new(),
    }
}

/// The style runs that fall inside `line` of `text`, relative to the line's start.
fn styles_of(block: &npp_core::search::finder::Block, line: &str) -> Vec<(Range<usize>, Style)> {
    let at = block.text.find(line).expect("the line is in the text");
    block
        .styles()
        .into_iter()
        .filter(|(range, _)| range.start >= at && range.end <= at + line.len())
        .map(|(range, style)| (range.start - at..range.end - at, style))
        .collect()
}

#[test]
fn finder_text_matches_format() {
    let options = Options::default();
    let files = [
        FileHits {
            name: "C:\\a.txt",
            view: "ab\r\nx ab ab\r\n",
            hits: &[0..2, 6..8, 9..11],
        },
        FileHits {
            name: "b.txt",
            view: "nothing",
            hits: &[],
        },
        FileHits {
            name: "new 1",
            view: "zab",
            hits: &[1..3],
        },
    ];
    let block = finder_block(&summary("ab", &options, 3), &files, true);
    // The header gets its counts before its CR LF (`:5771`, `:5776`, `:5883`); each file title gets
    // ` (n hits)` (`:5799-5807`). a.txt has 3 lines, so no padding; a repeated line adds a
    // segment to the line before (`:5934-5943`); b.txt has no hit, so no title.
    assert_eq!(
        block.text,
        "Search \"ab\" (4 hits in 2 files of 3 searched) [Normal]\r\n\
         \x20 C:\\a.txt (3 hits)\r\n\
         \tLine 1: ab\r\n\
         \tLine 2: x ab ab\r\n\
         \x20 new 1 (1 hit)\r\n\
         \tLine 1: zab\r\n"
    );
    assert_eq!(
        block.lines,
        [
            header(Kind::Search),
            header(Kind::File),
            hit(1, &[(9, 11)], &[0..2]),
            hit(2, &[(11, 13), (14, 16)], &[6..8, 9..11]),
            header(Kind::File),
            hit(1, &[(10, 12)], &[1..3]),
        ]
    );
    // LexSearchResult: up to the first digit default, the number up to ':', each segment
    // [first, second) as a hit, the rest default; titles by their first character.
    assert_eq!(
        styles_of(&block, "\tLine 2: x ab ab\r\n"),
        [
            (0..6, Style::Default),
            (6..7, Style::LineNumber),
            (7..11, Style::Default),
            (11..13, Style::Hit),
            (13..14, Style::Default),
            (14..16, Style::Hit),
            (16..18, Style::Default),
        ]
    );
    assert_eq!(
        styles_of(&block, "  new 1 (1 hit)\r\n"),
        [(0..17, Style::FileHeader)]
    );
    assert_eq!(
        styles_of(
            &block,
            "Search \"ab\" (4 hits in 2 files of 3 searched) [Normal]\r\n"
        )
        .len(),
        1
    );
    assert_eq!(block.styles()[0].1, Style::SearchHeader);

    // Without one entry per found line, the repeated line is written again (`:5944-5946`).
    let every = finder_block(&summary("ab", &options, 3), &files, false);
    assert!(
        every
            .text
            .contains("\tLine 2: x ab ab\r\n\tLine 2: x ab ab\r\n  new 1")
    );
    assert_eq!(every.lines[3], hit(2, &[(11, 13)], &[6..8]));
    assert_eq!(every.lines[4], hit(2, &[(14, 16)], &[9..11]));
}

#[test]
fn the_header_names_the_options_and_scope() {
    let regex = Options {
        mode: Mode::Regex,
        dot_matches_newline: true,
        match_case: true,
        whole_word: true,
        ..Options::default()
    };
    let one = [FileHits {
        name: "f",
        view: "ab",
        hits: &[0..1],
    }];
    // CR and LF leave the typed text (`:5764-5765`).
    let block = finder_block(&summary("a\r\nb", &regex, 1), &one, true);
    assert!(
        block
            .text
            .starts_with("Search \"ab\" (1 hit in 1 file of 1 searched) [RegEx.: Case/Word]\r\n")
    );
    let extended = Options {
        mode: Mode::Extended,
        match_case: true,
        ..Options::default()
    };
    let mut scope = summary("a", &extended, 1);
    scope.selection = true;
    scope.line_filter = true;
    assert!(finder_block(&scope, &one, true).text.starts_with(
        "Search \"a\" (1 hit in 1 selection of 1 searched) [Extended: Case] - Line Filter Mode: \
         only display the filtered results\r\n"
    ));
    let word = Options {
        whole_word: true,
        ..Options::default()
    };
    let none = [FileHits {
        name: "f",
        view: "ab",
        hits: &[],
    }];
    let mut empty = summary("q", &word, 1);
    empty.selection = true;
    assert_eq!(
        finder_block(&empty, &none, true).text,
        "Search \"q\" (0 hits in 0 selections of 1 searched) [Normal: Word]\r\n"
    );
}

#[test]
fn header_counts_are_grouped_but_file_counts_are_not() {
    let view = "a".repeat(1234);
    let hits: Vec<Range<usize>> = (0..1234).map(|i| i..i + 1).collect();
    let options = Options::default();
    let file = [FileHits {
        name: "f",
        view: &view,
        hits: &hits,
    }];
    let block = finder_block(&summary("a", &options, 1), &file, true);
    // `commafyInt` for the header (`:5811-5813`), `std::to_wstring` for the file (`:5747-5749`).
    assert!(block.text.starts_with(
        "Search \"a\" (1,234 hits in 1 file of 1 searched) [Normal]\r\n  f (1234 hits)\r\n"
    ));
    assert_eq!(block.lines.len(), 3);
    assert_eq!(block.lines[2].segments.len(), 1234);
    let mut dots = summary("a", &options, 1);
    dots.grouping = ".";
    assert!(
        finder_block(&dots, &file, true)
            .text
            .contains("(1.234 hits")
    );
    dots.grouping = "";
    assert!(finder_block(&dots, &file, true).text.contains("(1234 hits"));
}

#[test]
fn long_lines_are_cut_twice() {
    // 3000 bytes: the line is read to 2044 bytes (`:3623-3627`), the result line cut at 2041
    // and ended with " ...\r\n" (`:5949-5959`). The hit at 100 joins the first entry since its
    // segment ends before 2048; the one at 2990 lies past the read part, keeps its byte
    // offsets (2999, 3000 after the 9-byte prefix, `Common.cpp:502`, `:581`) and, ending past
    // 2048, gets an entry of its own (`:5935-5936`).
    let view = "a".repeat(3000);
    let options = Options::default();
    let file = [FileHits {
        name: "f",
        view: &view,
        hits: &[0..1, 100..101, 2990..2991],
    }];
    let block = finder_block(&summary("a", &options, 1), &file, true);
    let line = format!("\tLine 1: {} ...\r\n", "a".repeat(2032));
    assert_eq!(line.len(), 2047);
    assert_eq!(
        block.text,
        format!(
            "Search \"a\" (3 hits in 1 file of 1 searched) [Normal]\r\n  f (3 hits)\r\n{line}{line}"
        )
    );
    assert_eq!(
        block.lines[2],
        hit(1, &[(9, 10), (109, 110)], &[0..1, 100..101])
    );
    assert_eq!(block.lines[3], hit(1, &[(2999, 3000)], &[2990..2991]));
    // A segment starting past the line's end is not painted.
    let second = block.text.rfind(&line).expect("second entry");
    assert!(
        !block
            .styles()
            .iter()
            .any(|(range, style)| range.start >= second && *style == Style::Hit)
    );
}

#[test]
fn a_cut_line_of_two_byte_characters_ends_on_a_character() {
    // 1100 é (2200 bytes) and 9 LFs: 10 lines, so "\tLine  1: " (10 bytes, one space of
    // padding, `:5914-5919`). The read keeps 2044 bytes = 1022 é. The hit at bytes 10..12 (the
    // 6th é) becomes UTF-16 5..6, then 15..16 with the prefix, then UTF-8 20..22. The result is
    // 2056 bytes; 2041 falls inside an é, so the cut backs off to 2040: the prefix and 1015 é.
    let view = format!("{}{}", "é".repeat(1100), "\n".repeat(9));
    let options = Options::default();
    let file = [FileHits {
        name: "f",
        view: &view,
        hits: &[10..12],
    }];
    let block = finder_block(&summary("é", &options, 1), &file, true);
    let line = format!("\tLine  1: {} ...\r\n", "é".repeat(1015));
    assert!(block.text.ends_with(&format!("  f (1 hit)\r\n{line}")));
    assert_eq!(block.lines[2], hit(1, &[(20, 22)], &[10..12]));
    assert_eq!(
        styles_of(&block, &line)[..4],
        [
            (0..7, Style::Default),
            (7..8, Style::LineNumber),
            (8..20, Style::Default),
            (20..22, Style::Hit),
        ]
    );
}

#[test]
fn marks_follow_the_text_through_utf16() {
    let options = Options::default();
    let block = |view: &str, hits: &[Range<usize>]| {
        let files = [FileHits {
            name: "f",
            view,
            hits,
        }];
        finder_block(&summary("x", &options, 1), &files, true)
    };
    // é before the hit: bytes 2..3, UTF-16 1..2, with the prefix 10..11, UTF-8 11..12.
    let b = block("éa", &[2..3]);
    assert!(b.text.ends_with("\tLine 1: éa\r\n"));
    assert_eq!(b.lines[2].segments, [(11, 12)]);
    // U+1F600 is 4 bytes and 2 UTF-16 units: bytes 4..5, units 2..3, 11..12, UTF-8 13..14.
    let b = block("\u{1F600}a", &[4..5]);
    assert_eq!(b.lines[2].segments, [(13, 14)]);
    // A hit across the line end: its end (4) is past the line's 2 bytes, so neither end is
    // converted (`Common.cpp:502`); with the prefix 10..13, and 13 is not below the 13 units
    // of the result line (`:581`): the segment covers "b\r\n".
    let b = block("ab\ncd", &[1..4]);
    assert!(b.text.ends_with("\tLine 1: ab\r\n"));
    assert_eq!(b.lines[2].segments, [(10, 13)]);
    assert_eq!(
        styles_of(&b, "\tLine 1: ab\r\n")[2..],
        [(7..10, Style::Default), (10..13, Style::Hit)]
    );
    // An empty line is not read (`ScintillaEditView.cpp:2757-2761`): 0..0, then 9..9.
    let b = block("a\n\nb", &[2..2]);
    assert!(b.text.ends_with("\tLine 2: \r\n"));
    assert_eq!(b.lines[2].segments, [(9, 9)]);
    // Lone CR is a line end (Scintilla's default line ends).
    let b = block("a\rb\r\nc", &[5..6]);
    assert!(b.text.ends_with("\tLine 3: c\r\n"));
    assert_eq!(b.lines[2].segments, [(9, 10)]);
}

/// Two searches in the panel, the newer in front (`beginNewFilesSearch`, `:6106-6124`):
/// "ab" over "ab ab\nx\nab" then "x" over "x".
fn two_searches() -> npp_core::search::finder::Block {
    let options = Options::default();
    let older = finder_block(
        &summary("x", &options, 1),
        &[FileHits {
            name: "b.txt",
            view: "x",
            hits: &[0..1],
        }],
        true,
    );
    let mut panel = finder_block(
        &summary("ab", &options, 1),
        &[FileHits {
            name: "a.txt",
            view: "ab ab\nx\nab",
            hits: &[0..2, 3..5, 8..10],
        }],
        true,
    );
    panel.append(older);
    panel
}

/// Next Search Result and Previous Search Result (`Finder::gotoNextFoundResult`,
/// `FindReplaceDlg.cpp:903-1085`, `getCurrentPosInLineInfo`, `:815-879`,
/// `anchorWithNoHeaderLines`, `:881-901`): occurrence by occurrence within the caret's search,
/// skipping titles and wrapping inside that search only. Lines: 0 search, 1 title,
/// 2 "\tLine 1: ab ab" (segments 9..11, 12..14), 3 "\tLine 3: ab" (9..11), 4 the older search.
#[test]
fn next_found_result_walks_the_caret_search() {
    use npp_core::search::Direction::{Down, Up};
    use npp_core::search::finder::Cursor;
    let panel = two_searches();
    let at = |line, column| Cursor {
        line,
        column,
        selection: false,
    };
    // From the search header the titles are skipped: the first occurrence.
    assert_eq!(panel.next_result(at(0, 0), Down), Some((2, 0)));
    // Inside the first segment with it selected: the second; at the end of the line: line 3.
    let selected = Cursor {
        line: 2,
        column: 11,
        selection: true,
    };
    assert_eq!(panel.next_result(selected, Down), Some((2, 1)));
    assert_eq!(panel.next_result(at(2, 14), Down), Some((3, 0)));
    // Past the last occurrence of the search it wraps to that search's first, not the next
    // search's.
    assert_eq!(panel.next_result(at(3, 11), Down), Some((2, 0)));
    // A caret at a segment's start, nothing selected, is between: Previous takes the one
    // before; in front of the line's first, the line before's last, wrapping to the end.
    assert_eq!(panel.next_result(at(2, 12), Up), Some((2, 0)));
    assert_eq!(panel.next_result(at(3, 0), Up), Some((2, 1)));
    assert_eq!(panel.next_result(at(2, 0), Up), Some((3, 0)));
    // The older search keeps to itself.
    assert_eq!(panel.next_result(at(6, 0), Down), Some((6, 0)));
}

/// Enter on a found line (`Finder::gotoFoundLine(0)`, `:640-685`): the occurrence whose segment
/// holds the caret, ends included, else the first; a title or the header opens nothing.
#[test]
fn enter_takes_the_hit_under_the_caret() {
    let panel = two_searches();
    assert_eq!(panel.hit_at(2, 13), Some(1));
    assert_eq!(panel.hit_at(2, 11), Some(0));
    assert_eq!(panel.hit_at(2, 3), Some(0));
    assert_eq!(panel.hit_at(1, 3), None);
    assert_eq!(panel.hit_at(0, 3), None);
    assert_eq!(panel.hit_at(40, 0), None);
    assert!(panel.text.starts_with("Search \"ab\""));
    assert_eq!(panel.lines.len(), 7);
}
