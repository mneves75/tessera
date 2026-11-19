//! File › Print... and Print Now (docs/spec/06-commands.md, FILE-PRINT-1): the text
//! `Notepad_plus::filePrint` and `Printer::doPrint` print (`Notepad_plus.cpp:2574-2583`,
//! `ScintillaComponent/Printer.cpp` at v8.9.9).

/// What one print job prints: `text` is the document with `\n` breaks, `selection` its main
/// selection as byte offsets in either order.
///
/// Print... with a non-empty selection prints only the selection (`PD_SELECTION`,
/// `Printer.cpp:59`, 200-219); Print Now takes the printer's defaults (`PD_RETURNDEFAULT`, 64) and
/// prints the whole document. With `line_numbers`, each printed line starts with its document line
/// number, right-aligned to the widest one printed, as the line-number margin prints when it is
/// shown (325-328).
pub fn printed_text(
    text: &str,
    selection: (usize, usize),
    show_dialog: bool,
    line_numbers: bool,
) -> String {
    let floor = |at: usize| {
        let mut at = at.min(text.len());
        while !text.is_char_boundary(at) {
            at -= 1;
        }
        at
    };
    let (start, end) = (
        floor(selection.0.min(selection.1)),
        floor(selection.0.max(selection.1)),
    );
    let (start, end) = if show_dialog && start != end {
        (start, end)
    } else {
        (0, text.len())
    };
    let body = &text[start..end];
    if !line_numbers {
        return body.to_owned();
    }
    let first = text[..start].matches('\n').count() + 1;
    let width = (first + body.matches('\n').count()).to_string().len();
    body.split('\n')
        .enumerate()
        .map(|(i, line)| format!("{:>width$}  {line}", first + i))
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn print_now_prints_the_whole_document() {
        assert_eq!(printed_text("a\nb", (0, 1), false, false), "a\nb");
        assert_eq!(printed_text("a\nb", (2, 2), true, false), "a\nb");
    }

    #[test]
    fn print_dialog_prints_the_selection() {
        assert_eq!(printed_text("abc\ndef", (5, 1), true, false), "bc\nd");
        // Offsets past the end stop at it (Printer.cpp:215-216).
        assert_eq!(printed_text("abc", (1, 99), true, false), "bc");
    }

    #[test]
    fn line_numbers_are_the_documents() {
        let text = (1..=10)
            .map(|n| format!("l{n}"))
            .collect::<Vec<_>>()
            .join("\n");
        let all = printed_text(&text, (0, 0), false, true);
        assert!(all.starts_with(" 1  l1\n 2  l2\n"), "{all}");
        assert!(all.ends_with("\n10  l10"), "{all}");
        // A selection from line 9 numbers from 9.
        let from = text.find("l9").expect("l9") + 1;
        assert_eq!(
            printed_text(&text, (from, text.len()), true, true),
            " 9  9\n10  l10"
        );
        assert_eq!(printed_text("", (0, 0), false, true), "1  ");
    }
}
