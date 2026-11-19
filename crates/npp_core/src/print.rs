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

/// The page variable, replaced on each page (`Printer.cpp:330`).
pub const PAGE_VAR: &str = "$(CURRENT_PRINTING_PAGE)";

/// Each header or footer part holds at most 255 UTF-16 units (`headerSize`, `Printer.cpp:236`).
const PART_UNITS: usize = 256;

/// The local time's texts the date variables stand for: `GetDateFormat` short and long, and
/// `GetTimeFormat` without seconds (`Printer.cpp:254-258`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Moment {
    pub short_date: String,
    pub long_date: String,
    pub time: String,
}

/// A header or footer part from `config.xml`'s `<GUIConfig name="Print">` as the page shows it,
/// before the page number (`Printer.cpp:260-320`): empty stays empty; the first `$(SHORT_DATE)`,
/// `$(LONG_DATE)` and `$(TIME)` are replaced once each (`replaceStr`, 24-30), then the Run
/// dialog's variables are expanded into 256 units (`expandNppEnvironmentStrs`).
pub fn expand_part(
    part: &str,
    moment: &Moment,
    value: impl FnMut(crate::run::Var) -> String,
) -> String {
    if part.is_empty() {
        return String::new();
    }
    let mut part = part.to_owned();
    for (var, text) in [
        ("$(SHORT_DATE)", &moment.short_date),
        ("$(LONG_DATE)", &moment.long_date),
        ("$(TIME)", &moment.time),
    ] {
        part = part.replacen(var, text, 1);
    }
    crate::run::expand_vars(&part, PART_UNITS, value)
}

/// `part` on page `page`: its first [`PAGE_VAR`] is the page number (`Printer.cpp:352-356`).
pub fn on_page(part: &str, page: usize) -> String {
    part.replacen(PAGE_VAR, &page.to_string(), 1)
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

    /// Header and footer parts expand the date variables once each, then the Run variables, and
    /// the page variable once per page (`Printer.cpp:24-30`, 260-320, 352-356).
    #[test]
    fn parts_expand_as_do_print_does() {
        let moment = Moment {
            short_date: "1/2/26".into(),
            long_date: "Friday".into(),
            time: "10:30".into(),
        };
        let value = |var: crate::run::Var| match var {
            crate::run::Var::FileName => "a.txt".to_owned(),
            _ => String::new(),
        };
        assert_eq!(expand_part("", &moment, value), "");
        assert_eq!(
            expand_part("$(FILE_NAME) $(SHORT_DATE) $(TIME) $(TIME)", &moment, value),
            "a.txt 1/2/26 10:30 $(TIME)"
        );
        assert_eq!(
            expand_part("$(LONG_DATE) p. $(CURRENT_PRINTING_PAGE)", &moment, value),
            "Friday p. $(CURRENT_PRINTING_PAGE)"
        );
        assert_eq!(
            on_page("p. $(CURRENT_PRINTING_PAGE) $(CURRENT_PRINTING_PAGE)", 3),
            "p. 3 $(CURRENT_PRINTING_PAGE)"
        );
        assert_eq!(expand_part(&"x".repeat(300), &moment, value).len(), 255);
    }
}
