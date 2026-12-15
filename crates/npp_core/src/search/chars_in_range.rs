//! Find Characters in Range (SRCH-CHAR-1): `FindCharsInRangeDlg`,
//! `WinControls/FindCharsInRange/FindCharsInRange.cpp` at v8.9.9. It scans document bytes, not
//! characters: a two-byte character is found once per byte.

use super::Direction;

/// The dialog's three choices (`getRangeFromUI`, `FindCharsInRange.cpp:218-253`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CharRange {
    /// "Non-ASCII characters (128–255)", the default.
    NonAscii,
    /// "ASCII characters (0–127)".
    Ascii,
    /// "Custom range (0–255)": the two fields as `GetDlgItemInt` read them.
    Custom(u32, u32),
}

impl CharRange {
    /// The inclusive byte bounds, or `None` where Notepad++ shows "You should type between 0
    /// and 255." (a value over 255, or a start past the end).
    pub fn bounds(self) -> Option<(u8, u8)> {
        match self {
            CharRange::NonAscii => Some((128, 255)),
            CharRange::Ascii => Some((0, 127)),
            CharRange::Custom(start, end) if start <= end && end <= 255 => {
                Some((start as u8, end as u8))
            }
            CharRange::Custom(..) => None,
        }
    }
}

/// `findCharInRange` (`:156-210`) from the caret: the first byte within `bounds`, scanning
/// down from the caret or up from the byte before it, then, with `wrap`, the whole view again
/// from its far end. Returns the selection as (anchor, caret): one byte, ending after it down
/// and before it up (`:206`); `None` leaves the view as it is.
pub fn find_char_in_range(
    view: &[u8],
    caret: usize,
    (low, high): (u8, u8),
    direction: Direction,
    wrap: bool,
) -> Option<(usize, usize)> {
    if caret > view.len() {
        return None;
    }
    let within = |&i: &usize| (low..=high).contains(&view[i]);
    let found = match direction {
        Direction::Down => (caret..view.len())
            .find(within)
            .or_else(|| wrap.then(|| (0..view.len()).find(within)).flatten()),
        Direction::Up => (0..caret)
            .rev()
            .find(within)
            .or_else(|| wrap.then(|| (0..view.len()).rev().find(within)).flatten()),
    }?;
    Some(match direction {
        Direction::Down => (found, found + 1),
        Direction::Up => (found + 1, found),
    })
}

/// Tessera's selection of a found byte (an exception, SRCH-CHAR-1): Zed cannot hold an end
/// inside a character, so each end of `(anchor, caret)` is moved outward to the edge of the
/// character it splits, and out of a CR LF it splits, keeping the direction. A two-byte
/// character is then found once, not once per byte, and so is a CR LF.
pub fn widen(view: &str, (anchor, caret): (usize, usize)) -> (usize, usize) {
    let bytes = view.as_bytes();
    let (mut low, mut high) = (anchor.min(caret), anchor.max(caret));
    low = view.floor_char_boundary(low);
    high = view.ceil_char_boundary(high);
    if low > 0 && bytes[low - 1] == b'\r' && bytes.get(low) == Some(&b'\n') {
        low -= 1;
    }
    if high > 0 && bytes[high - 1] == b'\r' && bytes.get(high) == Some(&b'\n') {
        high += 1;
    }
    if anchor <= caret {
        (low, high)
    } else {
        (high, low)
    }
}
