//! Find Characters in Range (SRCH-CHAR-1). Expected values are derived by hand from
//! `WinControls/FindCharsInRange/FindCharsInRange.cpp` at v8.9.9 (provenance: source-derived).

use npp_core::search::Direction::{Down, Up};
use npp_core::search::chars_in_range::{CharRange, find_char_in_range};

// a, é (C3 A9), CR, LF, b: bytes 0..6.
const VIEW: &[u8] = "aé\r\nb".as_bytes();
const NON_ASCII: (u8, u8) = (128, 255);
const ASCII: (u8, u8) = (0, 127);

#[test]
fn non_ascii_range_wraps() {
    // Down from 0: 'a' is skipped, C3 at 1 is selected 1..2 (anchor 1, caret 2). The next
    // search starts at the caret and finds the trail byte A9 at 2: one byte per press. From 3
    // nothing is left ahead, so wrap rescans from 0 and finds 1 again.
    assert_eq!(
        find_char_in_range(VIEW, 0, NON_ASCII, Down, true),
        Some((1, 2))
    );
    assert_eq!(
        find_char_in_range(VIEW, 2, NON_ASCII, Down, true),
        Some((2, 3))
    );
    assert_eq!(
        find_char_in_range(VIEW, 3, NON_ASCII, Down, true),
        Some((1, 2))
    );
    // Without wrap nothing happens (`FindCharsInRange.cpp:182-200`).
    assert_eq!(find_char_in_range(VIEW, 3, NON_ASCII, Down, false), None);
}

#[test]
fn up_starts_before_the_caret_and_selects_backwards() {
    // Up from the end: i starts at caret - 1 = 5; A9 at 2 gives anchor 3, caret 2. From caret 2
    // it finds C3 at 1: anchor 2, caret 1. From 1 only 'a' is left, so wrap scans from 5 down.
    assert_eq!(
        find_char_in_range(VIEW, 6, NON_ASCII, Up, true),
        Some((3, 2))
    );
    assert_eq!(
        find_char_in_range(VIEW, 2, NON_ASCII, Up, true),
        Some((2, 1))
    );
    assert_eq!(
        find_char_in_range(VIEW, 1, NON_ASCII, Up, true),
        Some((3, 2))
    );
    assert_eq!(find_char_in_range(VIEW, 1, NON_ASCII, Up, false), None);
}

#[test]
fn ascii_range_finds_each_break_byte() {
    assert_eq!(
        find_char_in_range(VIEW, 3, ASCII, Down, false),
        Some((3, 4))
    );
    assert_eq!(
        find_char_in_range(VIEW, 4, ASCII, Down, false),
        Some((4, 5))
    );
    // Up at 0: the first loop runs from -1 and does nothing; wrap starts at the last byte.
    assert_eq!(find_char_in_range(VIEW, 0, ASCII, Up, true), Some((6, 5)));
    assert_eq!(find_char_in_range(VIEW, 0, ASCII, Up, false), None);
}

#[test]
fn edges_find_nothing() {
    assert_eq!(find_char_in_range(b"", 0, ASCII, Down, true), None);
    assert_eq!(find_char_in_range(b"", 0, ASCII, Up, true), None);
    // A start past the end returns at once (`:161-162`).
    assert_eq!(find_char_in_range(VIEW, 7, ASCII, Down, true), None);
    // Down at the end with wrap: the first loop is empty, the second scans from 0.
    assert_eq!(find_char_in_range(VIEW, 6, ASCII, Down, true), Some((0, 1)));
}

#[test]
fn the_dialog_ranges() {
    // `getRangeFromUI`, `:218-253`.
    assert_eq!(CharRange::NonAscii.bounds(), Some((128, 255)));
    assert_eq!(CharRange::Ascii.bounds(), Some((0, 127)));
    assert_eq!(CharRange::Custom(0, 255).bounds(), Some((0, 255)));
    assert_eq!(CharRange::Custom(7, 7).bounds(), Some((7, 7)));
    assert_eq!(CharRange::Custom(0, 256).bounds(), None);
    assert_eq!(CharRange::Custom(256, 300).bounds(), None);
    assert_eq!(CharRange::Custom(9, 8).bounds(), None);
    // A custom range of capitals, down from 0 over "aZ": Z at 1.
    let range = CharRange::Custom(65, 90).bounds().expect("a valid range");
    assert_eq!(
        find_char_in_range(b"aZ", 0, range, Down, false),
        Some((1, 2))
    );
}

/// Tessera's widening (an exception): a byte inside a character or a CR LF is selected with the
/// rest of it, in the search's direction, so the next search starts past it.
#[test]
fn widen_selects_the_whole_character() {
    use npp_core::search::chars_in_range::widen;
    let view = "aé\r\nb";
    assert_eq!(widen(view, (1, 2)), (1, 3), "C3 down: the whole é");
    assert_eq!(widen(view, (3, 2)), (3, 1), "A9 up: the whole é, backwards");
    assert_eq!(widen(view, (3, 4)), (3, 5), "the CR: the whole CR LF");
    assert_eq!(widen(view, (5, 4)), (5, 3), "the LF up: the whole CR LF");
    assert_eq!(widen(view, (0, 1)), (0, 1), "an ASCII byte stays");
    // Down from the widened caret finds the next character, not the trail byte.
    let next = npp_core::search::chars_in_range::find_char_in_range(
        view.as_bytes(),
        3,
        NON_ASCII,
        Down,
        false,
    );
    assert_eq!(next, None);
}
