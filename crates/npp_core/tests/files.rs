//! Find in Files and Replace in Files on one file's bytes (SRCH-FIF-1): the file is loaded as
//! opening it would, searched whole (`isEntire`, `Notepad_plus.cpp:2049-2180`, `:2266-2400`),
//! and written back in its own format; a lossy load is never rewritten. Provenance:
//! source-derived.

use npp_core::codepage::CodePage;
use npp_core::doc::{Encoding, LoadOptions};
use npp_core::search::files::{Rewrite, replace, search};
use npp_core::search::finder::{HitLine, HitLines};
use npp_core::search::{Direction, Mode, Options};

fn load() -> LoadOptions {
    LoadOptions {
        encoding: Encoding::Undecided,
        autodetect: true,
        default_code_page: CodePage::new(1252).expect("1252 has a table"),
    }
}

/// A Windows-1252 file is decoded before the search, so "café" finds its 0xE9; the hits are in
/// the UTF-8 view with the file's own breaks. Direction and In selection do not narrow it.
#[test]
fn cp1252_file_is_found() {
    let options = Options {
        direction: Direction::Up,
        in_selection: true,
        ..Options::default()
    };
    let found = search(
        b"caf\xE9 au lait\r\nnot here\r\ncaf\xE9\r\n",
        &load(),
        "café",
        &options,
    )
    .expect("the file loads")
    .expect("the search runs");
    assert_eq!(
        found.lines,
        HitLines {
            total_lines: 4,
            lines: vec![
                HitLine {
                    number: 1,
                    start: 0,
                    bytes: b"caf\xc3\xa9 au lait".to_vec(),
                },
                HitLine {
                    number: 3,
                    start: 25,
                    bytes: b"caf\xc3\xa9".to_vec(),
                },
            ],
        }
    );
    assert_eq!(found.hits, [0..5, 25..30]);
}

/// Replace in Files writes the replacement in the file's code page with its breaks where they
/// were: CR LF stays CR LF, the lone LF stays.
#[test]
fn replace_keeps_the_file_format() {
    let rewrite = replace(
        b"caf\xE9\r\nx\ncaf\xE9",
        &load(),
        "café",
        "thé",
        &Options::default(),
    )
    .expect("replace");
    assert_eq!(
        rewrite,
        Rewrite::Replaced {
            bytes: b"th\xE9\r\nx\nth\xE9".to_vec(),
            count: 2
        }
    );
    let regex = Options {
        mode: Mode::Regex,
        ..Options::default()
    };
    // A replacement may remove a break; the others keep their bytes.
    let rewrite = replace(b"a\r\nb\nc", &load(), "a\\r\\n", "", &regex).expect("replace");
    assert_eq!(
        rewrite,
        Rewrite::Replaced {
            bytes: b"b\nc".to_vec(),
            count: 1
        }
    );
    assert_eq!(
        replace(b"abc", &load(), "z", "y", &Options::default()),
        Ok(Rewrite::Unchanged)
    );
}

/// A file that does not load back to its own bytes is never rewritten, even with a match.
#[test]
fn lossy_file_is_not_rewritten() {
    // ENC-EX-1: in Shift-JIS the trailing lead byte 82 loads as U+30FB, which saves as 81 45.
    let shift_jis = LoadOptions {
        encoding: Encoding::Undecided,
        autodetect: false,
        default_code_page: CodePage::new(932).expect("932 has a table"),
    };
    let bytes = b"ab ab\x82";
    let found = search(bytes, &shift_jis, "ab", &Options::default())
        .expect("the file loads")
        .expect("the search runs");
    assert_eq!(found.hits.len(), 2, "the lossy file is still searched");
    assert_eq!(
        replace(bytes, &shift_jis, "ab", "x", &Options::default()),
        Ok(Rewrite::Skipped)
    );
}

/// CFG-DEV-11: a replacement the file's code page cannot hold is never written with another
/// character in its place (ENC-SAVE-1's refuse-don't-substitute rule for saves, MAC-SAVE-1):
/// the file is `Unencodable` and left as it is. Notepad++ saves it with the code page's best fit
/// or default character (`Notepad_plus.cpp:2139`, `Buffer.cpp:1623-1638`).
#[test]
fn a_replacement_the_code_page_cannot_hold_is_not_written() {
    let bytes = b"caf\xE9 \x80\r\n";
    assert_eq!(
        replace(bytes, &load(), "café", "✓", &Options::default()),
        Ok(Rewrite::Unencodable)
    );
    // One it can hold is written.
    assert_eq!(
        replace(bytes, &load(), "café", "thé", &Options::default()),
        Ok(Rewrite::Replaced {
            bytes: b"th\xE9 \x80\r\n".to_vec(),
            count: 1
        })
    );
}
