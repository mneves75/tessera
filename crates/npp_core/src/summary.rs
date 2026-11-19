//! View › Summary... (`NppCommands.cpp:2831-2906`, VIEW-SUM-1): the counts Notepad++ reads from
//! Scintilla, over the document as Scintilla holds it, the "view": UTF-8 text whose every break
//! is the bytes it really has (CR LF, LF or CR).

use crate::doc::{Eol, UniMode};

/// One selection in view byte offsets, as `(start, end)` with `start <= end`.
pub type Range = (usize, usize);

/// What the Summary shows below the file's path and times.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Counts {
    /// "Characters (without line endings)", `getCurrentDocCharCount`.
    pub chars: usize,
    /// "Words", `wordCount`.
    pub words: usize,
    /// "Lines", `SCI_GETLINECOUNT`.
    pub lines: usize,
    /// "Document length", `SCI_GETLENGTH`: the view's bytes.
    pub bytes: usize,
    /// "selected characters", `getSelectedCharNumber`.
    pub selected_chars: usize,
    /// "bytes", `getSelectedBytes`.
    pub selected_bytes: usize,
    /// "ranges", `getSelectedAreas`.
    pub ranges: usize,
}

/// The view of `text` (Tessera's LF text) whose breaks end as `marks` says
/// ([`crate::symbols::eol_marks`]), and a map from an LF offset to its view offset.
pub fn view(text: &str, marks: &[(usize, Eol)]) -> (String, impl Fn(usize) -> usize + use<>) {
    let mut view = String::with_capacity(text.len() + marks.len());
    let mut crlf = Vec::new();
    let mut from = 0;
    for &(offset, eol) in marks {
        view.push_str(&text[from..offset]);
        view.push_str(match eol {
            Eol::Windows => "\r\n",
            Eol::Mac => "\r",
            Eol::Unix => "\n",
        });
        if eol == Eol::Windows {
            crlf.push(offset);
        }
        from = offset + 1;
    }
    view.push_str(&text[from..]);
    // A CR LF break adds one byte before every offset past its LF's start.
    let to_view = move |offset: usize| offset + crlf.partition_point(|&at| at < offset);
    (view, to_view)
}

/// Notepad++'s counts for `view` in `mode` with EOL mode `eol`, and `selections` in Scintilla's
/// order (creation order, the main one last). Tessera has no rectangular selection, so several
/// selections are several ranges (`getSelectedAreas`, `Notepad_plus.cpp:4573-4579`).
pub fn counts(view: &str, mode: UniMode, eol: Eol, selections: &[Range]) -> Counts {
    let utf8 = matches!(mode, UniMode::Utf8 | UniMode::Utf8NoBom);
    let starts = line_starts(view);
    let lines = starts.len();
    let line_of = |pos: usize| starts.partition_point(|&start| start <= pos) - 1;
    // `SCI_GETEOLMODE == SC_EOL_CRLF` doubles the break count, whatever the breaks really are.
    let eol_bytes = if eol == Eol::Windows { 2 } else { 1 };
    // `Notepad_plus.cpp:4509-4520`, `4491-4506`.
    let chars = if utf8 {
        view.chars().filter(|&c| c != '\r' && c != '\n').count()
    } else {
        view.len().saturating_sub((lines - 1) * eol_bytes)
    };
    // `Notepad_plus.cpp:4444-4485`.
    let selected_chars = if utf8 {
        selections
            .iter()
            .map(|&(start, end)| {
                (line_of(start)..=line_of(end))
                    .filter_map(|line| {
                        let (line_start, line_end) = line_span(view, &starts, line);
                        // `SCI_GETLINESELSTARTPOSITION`/`ENDPOSITION` take the first range that
                        // touches the line, not this one (`Editor.cxx:8528-8540`).
                        selections.iter().find_map(|&(s, e)| {
                            (s <= line_end && e >= line_start)
                                .then(|| (s.max(line_start), e.min(line_end)))
                        })
                    })
                    .map(|(from, to)| view[from..to].chars().count())
                    .sum::<usize>()
            })
            .sum()
    } else {
        let narrow: usize = selections
            .iter()
            .map(|&(start, end)| {
                (end - start).saturating_sub((line_of(end) - line_of(start)) * eol_bytes)
            })
            .sum();
        if matches!(mode, UniMode::Uni8Bit | UniMode::Uni7Bit) {
            narrow
        } else {
            narrow * 2
        }
    };
    let ranges = match selections {
        [] => 0,
        [(start, end)] => usize::from(start != end),
        several => several.len(),
    };
    Counts {
        chars,
        words: words(view),
        lines,
        bytes: view.len(),
        selected_chars,
        selected_bytes: selections.iter().map(|&(start, end)| end - start).sum(),
        ranges,
    }
}

/// `wordCount` (`Notepad_plus.cpp:4590-4596`): the matches of
/// ``[^ \t\\.,;:!?()+\r\n\-\*/=\]\[{}&~"'`|@$%<>\^]+`` over the whole document.
fn words(view: &str) -> usize {
    const SEPARATORS: &str = " \t\\.,;:!?()+\r\n-*/=][{}&~\"'`|@$%<>^";
    let mut count = 0;
    let mut in_word = false;
    for c in view.chars() {
        let separator = SEPARATORS.contains(c);
        if !separator && !in_word {
            count += 1;
        }
        in_word = !separator;
    }
    count
}

/// Each line's start: Scintilla ends a line at CR LF, LF or a lone CR.
fn line_starts(view: &str) -> Vec<usize> {
    let bytes = view.as_bytes();
    let mut starts = vec![0];
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'\n' || (b == b'\r' && bytes.get(i + 1) != Some(&b'\n')) {
            starts.push(i + 1);
        }
    }
    starts
}

/// `LineStart` and `LineEnd` of `line`: the end is before its break.
fn line_span(view: &str, starts: &[usize], line: usize) -> (usize, usize) {
    let start = starts[line];
    let mut end = starts.get(line + 1).copied().unwrap_or(view.len());
    let bytes = view.as_bytes();
    while end > start && matches!(bytes[end - 1], b'\n' | b'\r') {
        end -= 1;
    }
    (start, end)
}

/// The Summary's text (`NppCommands.cpp:2843-2899`), one line per row; `file` is the full path
/// and the created and modified times, shown only for a document saved on disk (`getFileLength`
/// is -1 otherwise, `Buffer.cpp:616-631`). `commafy` is `commafyInt`, the system locale's digit
/// grouping (`Common.cpp:72-78`).
pub fn text(
    file: Option<(&str, &str, &str)>,
    counts: &Counts,
    commafy: impl Fn(usize) -> String,
) -> String {
    let mut lines = Vec::new();
    if let Some((path, created, modified)) = file {
        lines.push(format!("Full file path: {path}"));
        lines.push(format!("Created: {created}"));
        lines.push(format!("Modified: {modified}"));
    }
    lines.push(format!(
        "Characters (without line endings): {}",
        commafy(counts.chars)
    ));
    lines.push(format!("Words: {}", commafy(counts.words)));
    lines.push(format!("Lines: {}", commafy(counts.lines)));
    lines.push(format!("Document length: {}", commafy(counts.bytes)));
    lines.push(format!(
        "{} selected characters ({} bytes) in {} ranges",
        commafy(counts.selected_chars),
        commafy(counts.selected_bytes),
        commafy(counts.ranges)
    ));
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(n: usize) -> String {
        n.to_string()
    }

    #[test]
    fn the_view_holds_each_breaks_bytes_and_maps_offsets() {
        let marks = [(1, Eol::Windows), (3, Eol::Unix), (5, Eol::Mac)];
        let (view, to_view) = view("a\nb\nc\nd", &marks);
        assert_eq!(view, "a\r\nb\nc\rd");
        assert_eq!(
            (0..=7).map(&to_view).collect::<Vec<_>>(),
            [0, 1, 3, 4, 5, 6, 7, 8]
        );
    }

    /// A UTF-8 document: characters skip line endings and count "é" once; length is bytes; a
    /// CR LF break is one line end.
    #[test]
    fn utf8_counts_characters_bytes_lines_and_words() {
        let view = "héllo world\r\nfoo-bar\rbaz";
        let counts = counts(view, UniMode::Utf8NoBom, Eol::Windows, &[(0, 0)]);
        assert_eq!(
            counts,
            Counts {
                chars: 21,
                words: 5,
                lines: 3,
                bytes: 25,
                selected_chars: 0,
                selected_bytes: 0,
                ranges: 0,
            }
        );
    }

    /// Outside UTF-8 Notepad++ subtracts the EOL mode's width per line, whatever each break
    /// really is, and doubles a UTF-16 document's selected characters (4491-4506, 4471-4483).
    #[test]
    fn other_modes_take_bytes_minus_the_eol_mode() {
        let view = "ab\ncd\r\ne";
        // 8 bytes, 3 lines: two breaks of the mode's width taken off.
        assert_eq!(counts(view, UniMode::Uni8Bit, Eol::Windows, &[]).chars, 4);
        assert_eq!(counts(view, UniMode::Uni8Bit, Eol::Unix, &[]).chars, 6);
        let selected = |mode| counts(view, mode, Eol::Unix, &[(1, 4)]).selected_chars;
        assert_eq!(selected(UniMode::Uni8Bit), 2);
        assert_eq!(selected(UniMode::Utf16Le), 4);
    }

    /// A selection across lines counts each line's part without its break; a caret on a line
    /// that another range touches takes that range's part (`Editor.cxx:8528-8540`).
    #[test]
    fn utf8_selection_counts_by_line_and_first_range() {
        let view = "abc\r\ndéf";
        // "bc" and "dé": four characters in seven bytes.
        let one = counts(view, UniMode::Utf8, Eol::Windows, &[(1, 8)]);
        assert_eq!(
            (one.selected_chars, one.selected_bytes, one.ranges),
            (4, 7, 1)
        );
        let two = counts(view, UniMode::Utf8, Eol::Windows, &[(0, 2), (3, 3)]);
        assert_eq!(
            (two.selected_chars, two.selected_bytes, two.ranges),
            (4, 2, 2)
        );
    }

    #[test]
    fn empty_document() {
        let counts = counts("", UniMode::Utf8NoBom, Eol::Unix, &[(0, 0)]);
        assert_eq!(
            (counts.chars, counts.words, counts.lines, counts.bytes),
            (0, 0, 1, 0)
        );
    }

    #[test]
    fn text_shows_the_file_only_when_saved() {
        let counts = Counts {
            chars: 1234,
            lines: 2,
            ..Counts::default()
        };
        let untitled = text(None, &counts, plain);
        assert_eq!(
            untitled,
            "Characters (without line endings): 1234\nWords: 0\nLines: 2\nDocument length: 0\n\
             0 selected characters (0 bytes) in 0 ranges"
        );
        let saved = text(Some(("/a.txt", "c", "m")), &counts, |n| format!("<{n}>"));
        assert!(saved.starts_with("Full file path: /a.txt\nCreated: c\nModified: m\n"));
        assert!(saved.contains("Characters (without line endings): <1234>"));
    }
}
