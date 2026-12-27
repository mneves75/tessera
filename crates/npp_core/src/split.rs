//! Edit › Line Operations › Split Lines (EDIT-SPLIT-1): `SCI_LINESSPLIT`, Scintilla's
//! `Editor::LinesSplit` (scintilla/src/Editor.cxx:1796-1822), which lays each line out at a width
//! (`EditView::LayoutLine`, EditView.cxx:446-616) and puts an EOL where each wrapped subline
//! starts (`LineLayout::WrapLine`, PositionCache.cxx:347-410).
//!
//! Widths are in columns of the average character: every character takes one column and a tab
//! reaches the next tab stop, as in a monospaced font. The layout is Notepad++'s defaults: no
//! wrap visual flags (`SC_WRAPVISUALFLAG_NONE`, ScintillaEditView.h:502) and wrapped lines
//! aligned with the first (`LINEWRAP_ALIGNED`, Parameters.h:914, so `SC_WRAPINDENT_SAME`,
//! ScintillaEditView.h:412).
//!
//! A break also goes between two lexer styles (PositionCache.cxx:373), from the styles the
//! document's lexer gave each byte. Not ported: the 20-pixel width floor (EditView.cxx:455), under three columns of a normal font; and the step back over a combining
//! character when a word has no break (PositionCache.cxx:390-396).

/// The width Split Lines lays lines out at when an edge is set, in columns; None with no edge
/// (`EDGE_NONE`), when the text area's width is used (NppCommands.cpp:2113-2116). `columns` is
/// `edgeMultiColumnPos` as read (`Parameters.cpp:7302`) and `background` its `isEdgeBgMode`.
///
/// The mode is the count of columns Notepad++ draws, those up to 8192 (NppBigSwitch.cpp:3896-3934):
/// none is `EDGE_NONE`; one with `background` is `EDGE_BACKGROUND`, whose `SCI_GETEDGECOLUMN` is
/// the first column read; otherwise `EDGE_MULTILINE`, which takes the last column read
/// (`_edgeMultiColumnPos.back()`). The width is that column plus one, in widths of "P"
/// (`SCI_TEXTWIDTH(STYLE_DEFAULT, "P") * (edgeCol + 1)`), one column here.
pub fn edge_width(columns: &[usize], background: bool) -> Option<f64> {
    const DRAWN_MAX: usize = 8192;
    let drawn = columns.iter().filter(|&&c| c <= DRAWN_MAX).count();
    let column = match drawn {
        0 => return None,
        1 if background => columns[0],
        _ => *columns.last()?,
    };
    Some((column + 1) as f64)
}

/// The byte offsets of `text` before which Split Lines inserts an EOL, ascending. `text` is the
/// lines split, LF-separated without their last EOL; `styles` the lexer style of each of its
/// bytes, or empty for unstyled text; `width` is the layout width in columns and `tab` the tab
/// width. A subline keeps its bytes' styles, as the lexer gave them before any EOL went in.
///
/// Lines are taken in turn, and each EOL inserted makes a new line that is laid out in its turn
/// (`lineEnd` is read again after each line, Editor.cxx:1819), so a subline is wrapped again on
/// its own, without the first subline's indentation.
pub fn split_points(text: &str, styles: &[u8], width: f64, tab: usize) -> Vec<usize> {
    let styles = if styles.len() == text.len() {
        styles
    } else {
        &[]
    };
    let mut points = Vec::new();
    let mut start = 0;
    for line in text.split('\n') {
        // The lines still to lay out, as byte ranges of `text`, the next one last.
        let mut pending = vec![(start, start + line.len())];
        while let Some((from, to)) = pending.pop() {
            let line_styles = styles.get(from..to).unwrap_or(&[]);
            let breaks = sublines(&text[from..to], line_styles, width, tab);
            let starts: Vec<usize> = breaks.iter().map(|&at| from + at).collect();
            points.extend(&starts);
            let ends = starts.iter().skip(1).copied().chain([to]);
            let mut later: Vec<(usize, usize)> = starts.iter().copied().zip(ends).collect();
            later.reverse();
            pending.extend(later);
        }
        start += line.len() + 1;
    }
    points.sort_unstable();
    points
}

/// The byte offsets in `line` where `WrapLine` starts each subline after the first; `styles`
/// holds each byte's style, or is empty.
fn sublines(line: &str, styles: &[u8], width: f64, tab: usize) -> Vec<usize> {
    let chars: Vec<(usize, char)> = line.char_indices().collect();
    let n = chars.len();
    // `GetPosition(i)`: where character `i` starts; `position[n]` is the line's width.
    let mut position = Vec::with_capacity(n + 1);
    let mut x = 0.0f64;
    position.push(x);
    for &(_, c) in &chars {
        x = if c == '\t' {
            let tab = tab.max(1) as f64;
            ((x / tab).floor() + 1.0) * tab
        } else {
            x + 1.0
        };
        position.push(x);
    }
    // "Simple common case where line does not need wrapping" (EditView.cxx:577).
    if width > position[n] {
        return Vec::new();
    }
    // SC_WRAPINDENT_SAME: the sublines start where the line's text does, unless that leaves
    // under 15 columns (EditView.cxx:598-609).
    let mut wrap_indent = chars
        .iter()
        .position(|&(_, c)| c != ' ' && c != '\t')
        .map_or(0.0, |i| position[i]);
    if wrap_indent > width - 15.0 {
        wrap_indent = 0.0;
    }
    // `IsBreakSpace` (CharacterType.h:54): a C0 control character counts as a space.
    let is_break_space = |i: usize| chars[i].1 as u32 <= u32::from(b' ');
    // "style boundary" (PositionCache.cxx:372-375): the style of character `i`'s first byte.
    let style = |i: usize| styles.get(chars[i].0).copied();
    let mut starts = Vec::new();
    let mut last_line_start = 0;
    let mut start_offset = width;
    let mut p = 0;
    while p < n {
        while p < n && position[p + 1] < start_offset {
            p += 1;
        }
        if p < n {
            // Back to the last good break: the start of a word after a space.
            let mut last_good_break = p;
            let mut pos = last_good_break;
            while pos > last_line_start {
                if style(pos - 1) != style(pos) {
                    break;
                }
                if is_break_space(pos - 1) && !is_break_space(pos) {
                    break;
                }
                pos -= 1;
            }
            if pos > last_line_start {
                last_good_break = pos;
            } else if last_good_break == last_line_start {
                // "Ensure at least one character on line."
                last_good_break += 1;
            }
            starts.push(last_good_break);
            last_line_start = last_good_break;
            start_offset = position[last_line_start] + width - wrap_indent;
            p = last_line_start + 1;
        }
    }
    starts
        .into_iter()
        .filter(|&i| i < n)
        .map(|i| chars[i].0)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{edge_width, split_points};

    /// The text with an EOL inserted at each point, as Split Lines leaves it.
    fn split(text: &str, width: f64) -> String {
        let mut out = String::new();
        let mut kept = 0;
        for at in split_points(text, &[], width, 4) {
            out.push_str(&text[kept..at]);
            out.push('\n');
            kept = at;
        }
        out.push_str(&text[kept..]);
        out
    }

    /// A line narrower than the width stays; one exactly as wide wraps, since `LayoutLine` keeps
    /// a line whole only when the width exceeds it (EditView.cxx:577).
    #[test]
    fn a_line_wraps_only_when_the_width_does_not_exceed_it() {
        assert_eq!(split("abcd", 5.0), "abcd");
        assert_eq!(split("ab cd", 5.0), "ab \ncd");
        assert_eq!(split("ab cd", 5.5), "ab cd");
    }

    /// A character fits only when it ends before the width (`GetPosition(p + 1) < startOffset`),
    /// and the break goes back to the start of the last word, the spaces staying behind.
    #[test]
    fn breaks_at_the_start_of_the_last_word_that_does_not_fit() {
        assert_eq!(split("aaa bbb ccc", 9.0), "aaa bbb \nccc");
        // The space after "bbb" ends at column 8, so it does not fit 8 either.
        assert_eq!(split("aaa bbb ccc", 8.0), "aaa \nbbb ccc");
        // At 7 the second subline is 7 wide, so it wraps again.
        assert_eq!(split("aaa bbb ccc", 7.0), "aaa \nbbb \nccc");
        assert_eq!(split("one two  three", 10.0), "one two  \nthree");
    }

    /// With no space to break at, the word is cut where it overflows (`foundBreak` false,
    /// PositionCache.cxx:385-400): Scintilla does not keep a long word whole.
    #[test]
    fn a_word_wider_than_the_width_is_cut() {
        assert_eq!(split("abcdefghij", 4.0), "abc\ndef\nghi\nj");
        assert_eq!(split("xy abcdefghij", 5.0), "xy \nabcd\nefgh\nij");
    }

    /// Each EOL makes a line laid out on its own, so an indented line's continuation, which
    /// `SC_WRAPINDENT_SAME` narrowed by the indentation, is not wrapped again; a deep indentation
    /// that leaves under 15 columns is ignored (EditView.cxx:607).
    #[test]
    fn continuations_are_narrowed_by_the_indentation() {
        // Width 20, indentation 4: the first subline holds 19 columns, the next ones 15, so the
        // 17 columns after the first break wrap although 20 would hold them.
        let line = "    aaaa bbbb cccc dddd eeee ffff gg";
        assert_eq!(
            split(line, 20.0),
            "    aaaa bbbb cccc \ndddd eeee ffff \ngg"
        );
        // Width 16, indentation 4 > 16 - 15: no narrowing.
        assert_eq!(
            split("    aa bb cc dd ee ff gg hh", 16.0),
            "    aa bb cc \ndd ee ff gg hh"
        );
    }

    /// A tab reaches the next tab stop (4 here), and lines are split one by one.
    #[test]
    fn tabs_take_their_stops_and_each_line_is_split() {
        assert_eq!(split("a\tb\tc d", 9.0), "a\tb\t\nc d");
        assert_eq!(split("aa bb\n\ncc dd ee", 6.0), "aa bb\n\ncc \ndd ee");
        assert_eq!(split("", 6.0), "");
    }

    /// Offsets are bytes, and a break never falls inside a character.
    #[test]
    fn breaks_fall_between_characters() {
        assert_eq!(split("çã éü", 4.0), "çã \néü");
        assert_eq!(split_points("çã éü", &[], 4.0, 4), vec![5]);
    }

    /// With an edge, the width is the last edge column plus one (NppCommands.cpp:2117-2128):
    /// `EDGE_BACKGROUND` takes `SCI_GETEDGECOLUMN`, the first column; `EDGE_MULTILINE` the last.
    /// Columns past 8192 draw no edge (NppBigSwitch.cpp:3896-3903), so with none left the mode
    /// is `EDGE_NONE` and the text area's width is used; `back()` still reads them.
    #[test]
    fn an_edge_sets_the_width_to_its_last_column() {
        assert_eq!(edge_width(&[], false), None);
        assert_eq!(edge_width(&[], true), None);
        assert_eq!(edge_width(&[80], false), Some(81.0));
        assert_eq!(edge_width(&[80], true), Some(81.0));
        assert_eq!(edge_width(&[40, 80, 60], false), Some(61.0));
        assert_eq!(edge_width(&[9000], false), None);
        assert_eq!(edge_width(&[40, 9000], false), Some(9001.0));
        // One column drawn and the background mode: `SCI_SETEDGECOLUMN(_edgeMultiColumnPos[0])`.
        assert_eq!(edge_width(&[40, 9000], true), Some(41.0));
        assert_eq!(edge_width(&[0], false), Some(1.0));
    }

    /// PositionCache.cxx:372-375: a subline may also end where the lexer's style changes, the
    /// later break kept, as at a space.
    #[test]
    fn a_style_change_is_a_break() {
        let text = "ab(cdefgh";
        let styles = [1, 1, 2, 3, 3, 3, 3, 3, 3];
        assert_eq!(split_points(text, &styles, 6.0, 4), vec![3, 8]);
        assert_eq!(split_points(text, &[], 6.0, 4), vec![5]);
        assert_eq!(
            split_points(text, &styles[..3], 6.0, 4),
            vec![5],
            "styles not matching the text are left"
        );
    }
}
