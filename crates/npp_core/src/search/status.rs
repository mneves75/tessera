//! The Find dialog's status line texts (SRCH-STAT-1) and its Find what history (SRCH-HIST-1).
//! The app shows a [`Line`] while the dialog is visible; these functions only build it.

use super::marks::{EMPTY_MATCH_REASON, NOT_FOUND_REASON, scope};
use super::{Found, Next, Options, Replace, Status};

/// The status line's kind, which picks its colour (`FindStatus`, `FindReplaceDlg.h:57`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// `FSNotFound`: red, and a beep.
    NotFound,
    /// `FSMessage`: blue.
    Message,
    /// `FSEndReached` and `FSTopReached`: green.
    Reached,
}

/// One status line: its text, kind and tooltip (the reason).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub text: String,
    pub kind: Kind,
    pub reason: Option<String>,
}

/// `FIND_STATUS_END_REACHED_TEXT` and `FIND_STATUS_TOP_REACHED_TEXT` (`FindReplaceDlg.h:59-60`)
/// for a wrapped Find Next; `None` for a plain match, which clears the line (`:3156`).
pub fn found(status: Status) -> Option<Line> {
    let text = match status {
        Status::Found => return None,
        Status::EndReached => "Find: Reached document end, first occurrence from the top found.",
        Status::TopReached => {
            "Find:  Reached document beginning, first occurrence from the bottom found."
        }
    };
    Some(Line {
        text: text.to_owned(),
        kind: Kind::Reached,
        reason: None,
    })
}

/// `setStatusMessageNotFound` (`:4501-4516`) with the reason `processFindNext` gives it
/// (`:3120-3126`). `options` are the dialog's, not the search's: Find (Volatile) Next names the
/// dialog's scope. Notepad++ doubles `&` (a Win32 label escape) and then cuts over 32 UTF-16
/// units to the first 28 and "..."; the cut is made there and each `&&` shown as `&`.
pub fn not_found(query: &str, options: &Options) -> Line {
    let doubled: Vec<u16> = query.replace('&', "&&").encode_utf16().collect();
    let shown = if doubled.len() > 32 {
        format!("{}...", String::from_utf16_lossy(&doubled[..28]))
    } else {
        String::from_utf16_lossy(&doubled)
    };
    let shown = shown.replace("&&", "&");
    Line {
        text: format!("Find: Can't find the text \"{shown}\" {}", scope(options)),
        kind: Kind::NotFound,
        reason: (!most_lax(options)).then(|| NOT_FOUND_REASON.to_owned()),
    }
}

/// `setStatusbarMessageWithRegExprErr` (`:4486-4499`): Boost's message as the tooltip.
pub fn invalid_regex(message: &str) -> Line {
    Line {
        text: "Find: Invalid Regular Expression".to_owned(),
        kind: Kind::NotFound,
        reason: Some(message.to_owned()),
    }
}

/// Count's message (`:2605-2645`): "Count: 1 match" or "Count: N matches" grouped as
/// `commafyInt` with the locale's `grouping` separator, then the scope. With no match outside
/// the most lax options the not-found reason; else, once a zero-length Regex match was found this
/// session (`empty_found_ever`), the empty-string one.
pub fn count(n: usize, options: &Options, grouping: &str, empty_found_ever: bool) -> Line {
    let matches = if n == 1 {
        "Count: 1 match".to_owned()
    } else {
        format!("Count: {} matches", commafy(n, grouping))
    };
    let reason = if n == 0 && !most_lax(options) {
        Some(NOT_FOUND_REASON)
    } else if empty_found_ever {
        Some(EMPTY_MATCH_REASON)
    } else {
        None
    };
    Line {
        text: format!("{matches} {}", scope(options)),
        kind: Kind::Message,
        reason: reason.map(str::to_owned),
    }
}

/// Replace All's message (`IDREPLACEALL`, `:2575-2597`): "Replace All: 1 occurrence was
/// replaced" or "Replace All: N occurrences were replaced" (plain digits, `std::to_wstring`), then
/// the scope; the not-found reason when none was replaced outside the most lax options.
pub fn replace_all(n: usize, options: &Options) -> Line {
    let replaced = if n == 1 {
        "Replace All: 1 occurrence was replaced".to_owned()
    } else {
        format!("Replace All: {n} occurrences were replaced")
    };
    Line {
        text: format!("{replaced} {}", scope(options)),
        kind: Kind::Message,
        reason: (n == 0 && !most_lax(options)).then(|| NOT_FOUND_REASON.to_owned()),
    }
}

/// Replace's message (`processReplace`, `:3255-3313`, `FindReplaceDlg.h:61-62`) after it ran
/// with the dialog's `options`; `None` when the first click only selected a match, which
/// leaves the line `IDREPLACE` cleared (`:2332`). A failed search for the next match reports
/// none found: `processFindNext` leaves `FSFound` on an error (`:2975`, `:3142-3147`).
pub fn replace(result: &Replace, options: &Options) -> Option<Line> {
    let message = |text: &str, kind| Line {
        text: text.to_owned(),
        kind,
        reason: None,
    };
    Some(match result {
        Replace::Selected(_) => return None,
        Replace::NotFound => Line {
            text: format!("Replace: no occurrence was found {}", scope(options)),
            kind: Kind::NotFound,
            reason: (!most_lax(options)).then(|| NOT_FOUND_REASON.to_owned()),
        },
        Replace::Replaced { next, .. } => match next {
            Next::Stopped => message("Replace: 1 occurrence was replaced.", Kind::Message),
            Next::Found(Found {
                status: Status::EndReached,
                ..
            }) => message(
                "Replace: Reached document end, started from top.",
                Kind::Reached,
            ),
            Next::Found(Found {
                status: Status::TopReached,
                ..
            }) => message(
                "Replace: Reached document beginning, started from bottom.",
                Kind::Reached,
            ),
            Next::Found(_) => message(
                "Replace: 1 occurrence was replaced. The next occurrence found.",
                Kind::Message,
            ),
            Next::NotFound | Next::Failed(_) => message(
                "Replace: 1 occurrence was replaced. No more occurrences were found.",
                Kind::Message,
            ),
        },
    })
}

/// Replace and Replace All on a read-only document (`:2549-2554`, `:3194-3198`).
pub fn replace_read_only() -> Line {
    Line {
        text: "Replace: Cannot replace text. The current document is read only.".to_owned(),
        kind: Kind::NotFound,
        reason: None,
    }
}

/// Wrap around on, Match case and Match whole word off (`isTheMostLaxMode`).
fn most_lax(options: &Options) -> bool {
    options.wrap && !options.match_case && !options.whole_word
}

/// `commafyInt` (`MISC/Common/Common.cpp:72-78`) with the locale's separator, groups of three.
pub fn commafy(n: usize, separator: &str) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push_str(separator);
        }
        out.push(digit);
    }
    out
}

/// `addText2Combo` (`:74-85`): empty text is ignored; an entry equal ignoring case
/// (`CB_FINDSTRINGEXACT`) goes, and the text is put first.
pub fn add_to_history(history: &mut Vec<String>, text: &str) {
    if text.is_empty() {
        return;
    }
    let folded = text.to_lowercase();
    if let Some(at) = history
        .iter()
        .position(|entry| entry.to_lowercase() == folded)
    {
        history.remove(at);
    }
    history.insert(0, text.to_owned());
}

/// A step through a history list with the arrow keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Down: the next, older entry.
    Older,
    /// Up: the previous, newer entry.
    Newer,
}

/// Down and Up in a history field, as in a Win32 drop-down combo box (SRCH-MAC-1): the entry
/// after or before the one equal to `text` ignoring case (`CB_FINDSTRINGEXACT`), the newest when
/// none is; `None` when the list is empty or the step passes either end, leaving the field.
pub fn recall<'a>(history: &'a [String], text: &str, step: Step) -> Option<&'a str> {
    let folded = text.to_lowercase();
    let at = history
        .iter()
        .position(|entry| entry.to_lowercase() == folded);
    let index = match (at, step) {
        (None, _) => 0,
        (Some(at), Step::Older) => at + 1,
        (Some(at), Step::Newer) => at.checked_sub(1)?,
    };
    history.get(index).map(String::as_str)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::Direction;

    #[test]
    fn not_found_doubles_cuts_and_names_the_scope() {
        let mut options = Options {
            wrap: true,
            ..Options::default()
        };
        let line = not_found("foo", &options);
        assert_eq!(
            line.text,
            "Find: Can't find the text \"foo\" in entire file"
        );
        assert_eq!((line.kind, line.reason), (Kind::NotFound, None));
        // 33 characters with an `&`: 34 units once doubled, so cut to 28 and "...".
        let long = "a&cdefghijklmnopqrstuvwxyz0123456";
        assert_eq!(long.len(), 33);
        options.match_case = true;
        let line = not_found(long, &options);
        assert_eq!(
            line.text,
            "Find: Can't find the text \"a&cdefghijklmnopqrstuvwxyz0...\" in entire file"
        );
        assert_eq!(line.reason.as_deref(), Some(NOT_FOUND_REASON));
        // 32 units exactly stays whole.
        let whole = "x".repeat(32);
        assert!(not_found(&whole, &options).text.contains(&whole));
        options.wrap = false;
        options.direction = Direction::Up;
        assert!(
            not_found("a", &options)
                .text
                .ends_with("from start-of-file to caret")
        );
    }

    #[test]
    fn count_groups_and_gives_reasons() {
        let mut options = Options {
            wrap: true,
            ..Options::default()
        };
        assert_eq!(
            count(1, &options, ",", false).text,
            "Count: 1 match in entire file"
        );
        assert_eq!(
            count(1234, &options, ",", false).text,
            "Count: 1,234 matches in entire file"
        );
        assert_eq!(
            count(1234, &options, ".", false).text,
            "Count: 1.234 matches in entire file"
        );
        let none = count(0, &options, ",", false);
        assert_eq!(
            (none.text.as_str(), none.kind, none.reason),
            ("Count: 0 matches in entire file", Kind::Message, None)
        );
        assert_eq!(
            count(2, &options, ",", true).reason.as_deref(),
            Some(EMPTY_MATCH_REASON)
        );
        options.whole_word = true;
        assert_eq!(
            count(0, &options, ",", true).reason.as_deref(),
            Some(NOT_FOUND_REASON)
        );
        options.in_selection = true;
        assert_eq!(
            count(3, &options, ",", false).text,
            "Count: 3 matches in selected text"
        );
    }

    #[test]
    fn wrapped_find_next_texts() {
        assert_eq!(found(Status::Found), None);
        assert_eq!(
            found(Status::TopReached).expect("a line").text,
            "Find:  Reached document beginning, first occurrence from the bottom found."
        );
        assert_eq!(
            found(Status::EndReached).expect("a line").kind,
            Kind::Reached
        );
    }

    #[test]
    fn history_replaces_ignoring_case() {
        let mut history = Vec::new();
        add_to_history(&mut history, "foo");
        add_to_history(&mut history, "bar");
        add_to_history(&mut history, "");
        assert_eq!(history, ["bar", "foo"]);
        add_to_history(&mut history, "Foo");
        assert_eq!(history, ["Foo", "bar"]);
    }

    #[test]
    fn recall_steps_through_the_history() {
        let history = ["b".to_owned(), "a".to_owned()];
        assert_eq!(recall(&history, "B", Step::Older), Some("a"));
        assert_eq!(recall(&history, "a", Step::Older), None, "past the oldest");
        assert_eq!(recall(&history, "a", Step::Newer), Some("b"));
        assert_eq!(recall(&history, "b", Step::Newer), None, "past the newest");
        assert_eq!(recall(&history, "typed", Step::Older), Some("b"));
        assert_eq!(recall(&history, "typed", Step::Newer), Some("b"));
        assert_eq!(recall(&[], "", Step::Older), None);
    }

    #[test]
    fn replace_all_names_count_and_scope() {
        let lax = Options {
            wrap: true,
            ..Options::default()
        };
        let line = replace_all(1, &lax);
        assert_eq!(
            line.text,
            "Replace All: 1 occurrence was replaced in entire file"
        );
        assert_eq!((line.kind, line.reason), (Kind::Message, None));
        let line = replace_all(12345, &lax);
        assert_eq!(
            line.text, "Replace All: 12345 occurrences were replaced in entire file",
            "plain digits (to_wstring)"
        );
        let strict = Options {
            match_case: true,
            ..lax.clone()
        };
        assert_eq!(replace_all(0, &lax).reason, None, "the most lax options");
        assert_eq!(
            replace_all(0, &strict).reason.as_deref(),
            Some(NOT_FOUND_REASON)
        );
        assert_eq!(replace_all(2, &strict).reason, None);
        let line = replace_read_only();
        assert_eq!(
            (line.text.as_str(), line.kind),
            (
                "Replace: Cannot replace text. The current document is read only.",
                Kind::NotFound
            )
        );
    }

    #[test]
    fn replace_names_what_happened() {
        // processReplace (:3185-3317) and FindReplaceDlg.h:61-62, by hand.
        use crate::search::{Error, Found, Next, Replace};
        let lax = Options {
            wrap: true,
            ..Options::default()
        };
        let found = |status| Found {
            target: 0..1,
            selection: 0..1,
            status,
        };
        let replaced = |next| Replace::Replaced {
            edit: (0..1, "b".to_owned()),
            caret: 1,
            next,
        };
        let line = |text: &str, kind| {
            Some(Line {
                text: text.to_owned(),
                kind,
                reason: None,
            })
        };
        assert_eq!(
            replace(&Replace::Selected(found(Status::EndReached)), &lax),
            None,
            "the first click only selects, and the line stays clear"
        );
        let none = replace(&Replace::NotFound, &lax).expect("a line");
        assert_eq!(
            (none.text.as_str(), none.kind, none.reason),
            (
                "Replace: no occurrence was found in entire file",
                Kind::NotFound,
                None
            )
        );
        let strict = Options {
            match_case: true,
            ..lax.clone()
        };
        assert_eq!(
            replace(&Replace::NotFound, &strict).and_then(|line| line.reason),
            Some(NOT_FOUND_REASON.to_owned())
        );
        assert_eq!(
            replace(&replaced(Next::Stopped), &lax),
            line("Replace: 1 occurrence was replaced.", Kind::Message)
        );
        assert_eq!(
            replace(&replaced(Next::Found(found(Status::Found))), &lax),
            line(
                "Replace: 1 occurrence was replaced. The next occurrence found.",
                Kind::Message
            )
        );
        assert_eq!(
            replace(&replaced(Next::NotFound), &lax),
            line(
                "Replace: 1 occurrence was replaced. No more occurrences were found.",
                Kind::Message
            )
        );
        assert_eq!(
            replace(&replaced(Next::Found(found(Status::EndReached))), &lax),
            line(
                "Replace: Reached document end, started from top.",
                Kind::Reached
            )
        );
        assert_eq!(
            replace(&replaced(Next::Found(found(Status::TopReached))), &lax),
            line(
                "Replace: Reached document beginning, started from bottom.",
                Kind::Reached
            )
        );
        assert_eq!(
            replace(
                &replaced(Next::Failed(Error::InvalidRegex("bad".to_owned()))),
                &lax
            ),
            line(
                "Replace: 1 occurrence was replaced. No more occurrences were found.",
                Kind::Message
            ),
            "a failed next search leaves FSFound (:2975, :3142-3147) and the line is overwritten"
        );
    }
}
