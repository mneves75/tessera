//! Notepad++'s incremental search bar (`FindIncrementDlg`, `FindReplaceDlg.cpp:6448-6765`) as a
//! pure model: what typing, Next, Previous and each check box do to the selection, the status
//! text and the highlight (indicator `SCE_UNIVERSAL_FOUND_STYLE_INC`). Rules:
//! `docs/spec/04-search.md`, SRCH-INC-1.

use std::ops::Range;

use super::{Direction, Error, Incremental, Options, Query, Searcher, Status};

/// What the user did in the bar (`run_dlgProc`'s `WM_COMMAND`, `:6516-6650`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// The text changed (`EN_CHANGE`).
    Typed,
    /// Return, the Next button, F3 or Ctrl+Alt+I in the bar.
    Next,
    /// Shift+Return, the Previous button or Shift+F3.
    Previous,
    MatchCase(bool),
    HighlightAll(bool),
    Count(bool),
}

/// How the last search ended (`FindStatus`); not found turns the field red (`:6453-6479`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Found {
    Found,
    NotFound,
    TopReached,
    EndReached,
}

/// The bar's status text (`setFindStatus`, `:6701-6764`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BarStatus {
    pub found: Found,
    /// With Count on and at least one match: the found match's number (0 when it is none of the
    /// counted ones) and the total.
    pub counted: Option<(usize, usize)>,
}

impl BarStatus {
    /// The text, with `group` formatting each number as `commafyInt` does (the user's digit
    /// grouping).
    pub fn text(&self, group: impl Fn(usize) -> String) -> String {
        let counted = self
            .counted
            .map(|(nth, total)| format!("{}/{}", group(nth), group(total)));
        let wrapped = |reached: &str| match &counted {
            Some(counted) => format!("{counted} - {reached}"),
            None => reached.to_owned(),
        };
        match self.found {
            Found::Found => counted.unwrap_or_default(),
            Found::NotFound => "Phrase not found".to_owned(),
            Found::TopReached => wrapped("Reached top of page, continued from bottom"),
            Found::EndReached => wrapped("Reached end of page, continued from top"),
        }
    }
}

/// What one event changes; `None` leaves that part as it was.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    /// The new selection, anchor at the start and caret at the end, or an empty one.
    pub selection: Option<Range<usize>>,
    pub status: Option<BarStatus>,
    /// The highlight's new runs: empty clears it (`markSelectedTextInc`, `:6679-6699`).
    pub highlight: Option<Vec<Range<usize>>>,
}

/// The bar's state: its three check boxes (`FindHistory::_isIncrementalMatchCase`,
/// `_isIncrementalHighlightAll`, `_isIncrementalCount`) and the matches Count last found
/// (`_matches`), kept until the text, Match case or Count changes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IncrementalSearch {
    pub match_case: bool,
    pub highlight_all: bool,
    pub count: bool,
    matches: Vec<Range<usize>>,
}

impl IncrementalSearch {
    pub fn new(match_case: bool, highlight_all: bool, count: bool) -> Self {
        IncrementalSearch {
            match_case,
            highlight_all,
            count,
            matches: Vec::new(),
        }
    }

    /// Escape (`IDCANCEL`, `:6535-6540`): the counted matches are dropped; the app clears the
    /// highlight and hides the bar.
    pub fn close(&mut self) {
        self.matches.clear();
    }

    /// `reInitCount` (`FindReplaceDlg.h:600-606`), after an edit to the document
    /// (`NppNotification.cpp:75-80`) or a switch to another one (`Notepad_plus.cpp:7093-7095`):
    /// the counted matches are dropped. True when there were any; the status then empties
    /// (`FSResetCount`, `FindReplaceDlg.cpp:6747-6749`).
    pub fn reinit_count(&mut self) -> bool {
        let had = !self.matches.is_empty();
        self.matches.clear();
        had
    }

    /// `event` with `text` in the field over `searcher`'s view and `selection`.
    pub fn handle(
        &mut self,
        searcher: &mut Searcher,
        text: &str,
        selection: Range<usize>,
        event: Event,
    ) -> Result<Outcome, Error> {
        // (search again, forward, advance, repaint the highlight, Match case changed)
        let (search, forward, advance, repaint, case) = match event {
            Event::Typed => {
                self.matches.clear();
                (true, true, false, self.highlight_all, self.match_case)
            }
            Event::Next => (true, true, true, false, false),
            Event::Previous => (true, false, true, false, false),
            Event::MatchCase(on) => {
                self.match_case = on;
                self.matches.clear();
                (true, true, false, true, true)
            }
            Event::HighlightAll(on) => {
                self.highlight_all = on;
                (false, true, false, true, false)
            }
            Event::Count(on) => {
                self.count = on;
                self.matches.clear();
                (false, true, false, false, false)
            }
        };
        // `FindOption fo` (:6597-6601): Normal mode, wrapping, never whole word.
        let options = Options {
            match_case: self.match_case,
            wrap: true,
            direction: if forward {
                Direction::Down
            } else {
                Direction::Up
            },
            incremental: if advance {
                Incremental::Next
            } else {
                Incremental::First
            },
            ..Options::default()
        };
        let mut outcome = Outcome {
            selection: None,
            status: None,
            highlight: None,
        };
        let mut current = selection.clone();
        if search {
            // An empty text finds nothing and reports found (`processFindNext`, :2975-2979).
            let found = searcher.find_next(text, &options, selection.clone())?;
            let state = match &found {
                None if text.is_empty() => Found::Found,
                None => Found::NotFound,
                Some(found) => match found.status {
                    Status::Found => Found::Found,
                    Status::EndReached => Found::EndReached,
                    Status::TopReached => Found::TopReached,
                },
            };
            let mut nth = 0;
            if self.count {
                if self.matches.is_empty() {
                    self.matches = matches(searcher, text, &options)?;
                }
                if let Some(found) = &found {
                    nth = self
                        .matches
                        .iter()
                        .position(|matched| *matched == found.target)
                        .map_or(0, |index| index + 1);
                }
            }
            outcome.status = Some(BarStatus {
                found: state,
                counted: (!self.matches.is_empty()).then_some((nth, self.matches.len())),
            });
            match found {
                Some(found) => current = found.selection,
                // Match case turned a match into none: the caret goes to the selection's start
                // (SCI_SETSEL(-1, cpMin), :6638-6642).
                None if case => current = selection.start..selection.start,
                None => {}
            }
            if current != selection {
                outcome.selection = Some(current.clone());
            }
        }
        if repaint {
            let selected = searcher
                .text()
                .get(current.clone())
                .unwrap_or_default()
                .to_owned();
            outcome.highlight = Some(if text.is_empty() || !self.highlight_all {
                Vec::new()
            } else {
                // `markAllInc`: the selected text over the whole text (:3335-3339).
                matches(searcher, &selected, &options)?
                    .into_iter()
                    .filter(|matched| !matched.is_empty())
                    .collect()
            });
        }
        Ok(outcome)
    }
}

/// Every match of `text` over the whole text, as `processAll` with Wrap around finds them
/// (`ProcessCountAll`, `ProcessMarkAll_IncSearch`, `:3404-3408`).
fn matches(
    searcher: &mut Searcher,
    text: &str,
    options: &Options,
) -> Result<Vec<Range<usize>>, Error> {
    let Some(query) = Query::new(text, options.mode) else {
        return Ok(Vec::new());
    };
    let range = 0..searcher.len();
    let mut found = Vec::new();
    match searcher.process_range(&query, options, range, |_, matched| {
        found.push(matched);
        Ok(0)
    }) {
        (_, None) => Ok(found),
        (_, Some(error)) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(
        bar: &mut IncrementalSearch,
        searcher: &mut Searcher,
        text: &str,
        selection: &mut Range<usize>,
        event: Event,
    ) -> Outcome {
        let outcome = bar
            .handle(searcher, text, selection.clone(), event)
            .expect("Normal mode");
        if let Some(new) = &outcome.selection {
            *selection = new.clone();
        }
        outcome
    }

    #[test]
    fn typing_moves_selection() {
        // FirstIncremental searches from the selection start (FindReplaceDlg.cpp:3036-3048), so
        // each letter typed lengthens the match where it is; Next moves on from start + 1
        // (:3049-3060) and wraps with the end reached.
        let mut searcher = Searcher::new("abc abd abd");
        let mut bar = IncrementalSearch::default();
        let mut selection = 0..0;
        let typed = |bar: &mut IncrementalSearch,
                     searcher: &mut Searcher,
                     text: &str,
                     selection: &mut Range<usize>| {
            run(bar, searcher, text, selection, Event::Typed)
        };
        typed(&mut bar, &mut searcher, "a", &mut selection);
        assert_eq!(selection, 0..1);
        typed(&mut bar, &mut searcher, "ab", &mut selection);
        assert_eq!(selection, 0..2, "the match grows in place");
        let outcome = typed(&mut bar, &mut searcher, "abd", &mut selection);
        assert_eq!(selection, 4..7);
        assert_eq!(
            outcome.status.map(|status| status.found),
            Some(Found::Found)
        );
        run(&mut bar, &mut searcher, "abd", &mut selection, Event::Next);
        assert_eq!(selection, 8..11);
        let outcome = run(&mut bar, &mut searcher, "abd", &mut selection, Event::Next);
        assert_eq!(selection, 4..7);
        assert_eq!(
            outcome.status.map(|status| status.found),
            Some(Found::EndReached)
        );
        run(
            &mut bar,
            &mut searcher,
            "abd",
            &mut selection,
            Event::Previous,
        );
        assert_eq!(selection, 8..11, "Previous from 4 wraps to the last one");
        let outcome = typed(&mut bar, &mut searcher, "abx", &mut selection);
        assert_eq!(selection, 8..11, "not found leaves the selection");
        assert_eq!(outcome.selection, None);
        assert_eq!(
            outcome.status.map(|status| status.text(|n| n.to_string())),
            Some("Phrase not found".to_owned())
        );
        // An empty field finds nothing and says nothing.
        let outcome = typed(&mut bar, &mut searcher, "", &mut selection);
        assert_eq!(
            outcome.status.map(|status| status.found),
            Some(Found::Found)
        );
        assert_eq!(selection, 8..11);
    }

    #[test]
    fn match_case_off_to_on_drops_a_match_to_its_start() {
        // :6638-6642: the selected "AB" no longer matches "ab"; the caret goes to its start.
        let mut searcher = Searcher::new("xx AB");
        let mut bar = IncrementalSearch::default();
        let mut selection = 0..0;
        run(&mut bar, &mut searcher, "ab", &mut selection, Event::Typed);
        assert_eq!(selection, 3..5);
        let outcome = run(
            &mut bar,
            &mut searcher,
            "ab",
            &mut selection,
            Event::MatchCase(true),
        );
        assert_eq!(selection, 3..3);
        assert_eq!(
            outcome.status.map(|status| status.found),
            Some(Found::NotFound)
        );
    }

    #[test]
    fn highlight_all_counts() {
        // Count: "nth/total", the total from processAll over the whole text, kept until the text
        // changes (:6614-6633, setFindStatus :6701-6764); Highlight all marks the selected text's
        // matches (markSelectedTextInc, :6679-6699).
        let mut searcher = Searcher::new("ab Ab ab");
        let mut bar = IncrementalSearch::new(false, true, true);
        let mut selection = 0..0;
        let outcome = run(&mut bar, &mut searcher, "ab", &mut selection, Event::Typed);
        let status = outcome.status.expect("a search");
        assert_eq!(status.counted, Some((1, 3)));
        assert_eq!(status.text(|n| n.to_string()), "1/3");
        assert_eq!(outcome.highlight, Some(vec![0..2, 3..5, 6..8]));
        let outcome = run(&mut bar, &mut searcher, "ab", &mut selection, Event::Next);
        assert_eq!(selection, 3..5);
        assert_eq!(
            outcome.status.and_then(|status| status.counted),
            Some((2, 3))
        );
        assert_eq!(outcome.highlight, None, "Next leaves the highlight");
        run(&mut bar, &mut searcher, "ab", &mut selection, Event::Next);
        let outcome = run(&mut bar, &mut searcher, "ab", &mut selection, Event::Next);
        let status = outcome.status.expect("a search");
        assert_eq!(
            status.text(|n| n.to_string()),
            "1/3 - Reached end of page, continued from top"
        );
        // Match case: counted again, and the highlight follows the selected text's case.
        let outcome = run(
            &mut bar,
            &mut searcher,
            "ab",
            &mut selection,
            Event::MatchCase(true),
        );
        assert_eq!(
            outcome.status.and_then(|status| status.counted),
            Some((1, 2))
        );
        assert_eq!(outcome.highlight, Some(vec![0..2, 6..8]));
        let outcome = run(
            &mut bar,
            &mut searcher,
            "ab",
            &mut selection,
            Event::HighlightAll(false),
        );
        assert_eq!(
            (outcome.status, outcome.highlight),
            (None, Some(Vec::new()))
        );
        let outcome = run(
            &mut bar,
            &mut searcher,
            "ab",
            &mut selection,
            Event::Count(false),
        );
        assert_eq!(
            outcome,
            Outcome {
                selection: None,
                status: None,
                highlight: None
            }
        );
        let outcome = run(&mut bar, &mut searcher, "ab", &mut selection, Event::Next);
        assert_eq!(outcome.status.and_then(|status| status.counted), None);
    }
}
