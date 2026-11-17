//! The Find dialog's check boxes and their two copies of the options (SRCH-OPT-1, SRCH-INSEL-1):
//! the dialog's `_options`, which searches read, and `FindHistory`, which is persisted. They
//! can disagree: picking Regex clears Match whole word in `_options` only. The app's Find window
//! shows [`Dialog::checked`] and [`Dialog::enabled`] and sends each click here.

use super::{Direction, Mode, Options};

/// `FindHistory`'s copy (`Parameters.h:1172-1191`, defaults as there).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct History {
    pub match_word: bool,
    pub match_case: bool,
    pub wrap: bool,
    pub direction_down: bool,
    pub dot_matches_newline: bool,
    pub mode: Mode,
    pub bookmark_line: bool,
    pub purge: bool,
}

impl Default for History {
    fn default() -> Self {
        History {
            match_word: false,
            match_case: false,
            wrap: true,
            direction_down: true,
            dot_matches_newline: false,
            mode: Mode::Normal,
            bookmark_line: false,
            purge: false,
        }
    }
}

/// The dialog's tabs (`DIALOG_TYPE`): Find in Projects stays disabled until M6.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Find,
    Replace,
    FindInFiles,
    FindInProjects,
    Mark,
}

/// The check boxes a click toggles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Check {
    WholeWord,
    MatchCase,
    Wrap,
    Backward,
    DotMatchesNewline,
    Purge,
    BookmarkLine,
    InSelection,
}

/// The controls Notepad++ enables and disables (`enableFindDlgItem`, `:4190-4199`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    WholeWord,
    Backward,
    FindPrevious,
    DotMatchesNewline,
    InSelection,
}

/// The dialog's state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dialog {
    pub tab: Tab,
    /// `_options`: what searches read.
    pub options: Options,
    pub purge: bool,
    pub bookmark_line: bool,
    /// `_regexEmptyStringFound`: set once Count or Mark All finds a zero-length Regex match, and
    /// never cleared during the session (`FindReplaceDlg.cpp:3728-3731`, `:3787-3788`).
    pub regex_empty_found: bool,
    /// `FindHistory`: what is persisted.
    pub history: History,
    /// `regexBackward4PowerUser` (`Parameters.h:1198`, off by default).
    regex_backward: bool,
    checks: [bool; 8],
    enabled: [bool; 5],
}

impl Dialog {
    /// The dialog as created: its boxes filled from the history (`fillFindHistory`, `:402-452`),
    /// then the options read back from the boxes (`initOptionsFromDlg`, `:4962-4981`). In
    /// selection starts unchecked; activation decides whether it is enabled.
    pub fn new(history: History, regex_backward: bool) -> Self {
        let mut dialog = Dialog {
            tab: Tab::Find,
            options: Options::default(),
            purge: false,
            bookmark_line: false,
            regex_empty_found: false,
            regex_backward,
            checks: [false; 8],
            enabled: [true; 5],
            history,
        };
        let history = dialog.history.clone();
        dialog.set_check(Check::Wrap, history.wrap);
        dialog.set_check(Check::WholeWord, history.match_word);
        dialog.set_check(Check::MatchCase, history.match_case);
        dialog.set_check(Check::Backward, !history.direction_down);
        dialog.set_check(Check::DotMatchesNewline, history.dot_matches_newline);
        dialog.set_check(Check::BookmarkLine, history.bookmark_line);
        dialog.set_check(Check::Purge, history.purge);
        dialog.options.mode = history.mode;
        let regex = history.mode == Mode::Regex;
        if regex {
            dialog.set_check(Check::WholeWord, false);
            dialog.set_check(Check::Backward, false);
        }
        dialog.set_enabled(Control::WholeWord, !regex);
        dialog.set_enabled(Control::Backward, !regex || regex_backward);
        dialog.set_enabled(Control::FindPrevious, !regex || regex_backward);
        // Enabled only for Regex, as each activation sets it (`:1897-1905`).
        dialog.set_enabled(Control::DotMatchesNewline, regex);
        dialog.options = Options {
            mode: history.mode,
            match_case: dialog.checked(Check::MatchCase),
            whole_word: dialog.checked(Check::WholeWord),
            wrap: dialog.checked(Check::Wrap),
            direction: if dialog.checked(Check::Backward) {
                Direction::Up
            } else {
                Direction::Down
            },
            dot_matches_newline: dialog.checked(Check::DotMatchesNewline),
            in_selection: dialog.checked(Check::InSelection),
            ..Options::default()
        };
        dialog.purge = dialog.checked(Check::Purge);
        dialog.bookmark_line = dialog.checked(Check::BookmarkLine);
        dialog
    }

    /// `regexBackward4PowerUser`: Find Previous with Regex is allowed.
    pub fn regex_backward(&self) -> bool {
        self.regex_backward
    }

    pub fn checked(&self, check: Check) -> bool {
        self.checks[check as usize]
    }

    pub fn enabled(&self, control: Control) -> bool {
        self.enabled[control as usize]
    }

    fn set_check(&mut self, check: Check, on: bool) {
        self.checks[check as usize] = on;
    }

    fn set_enabled(&mut self, control: Control, on: bool) {
        self.enabled[control as usize] = on;
    }

    /// A click on a check box (`:2730-2817`); a disabled box takes no click.
    pub fn toggle(&mut self, check: Check, on: bool) {
        let control = match check {
            Check::WholeWord => Some(Control::WholeWord),
            Check::Backward => Some(Control::Backward),
            Check::DotMatchesNewline => Some(Control::DotMatchesNewline),
            Check::InSelection => Some(Control::InSelection),
            _ => None,
        };
        if control.is_some_and(|control| !self.enabled(control)) {
            return;
        }
        self.set_check(check, on);
        let history = &mut self.history;
        let options = &mut self.options;
        match check {
            Check::DotMatchesNewline => {
                history.dot_matches_newline = on;
                options.dot_matches_newline = on;
            }
            Check::WholeWord => {
                history.match_word = on;
                options.whole_word = on;
            }
            Check::MatchCase => {
                history.match_case = on;
                options.match_case = on;
            }
            Check::Wrap => {
                history.wrap = on;
                options.wrap = on;
            }
            Check::Backward => {
                options.direction = if on { Direction::Up } else { Direction::Down };
                history.direction_down = !on;
            }
            // Written only on the Mark tab; elsewhere the box changes and nothing else.
            Check::Purge if self.tab == Tab::Mark => {
                history.purge = on;
                self.purge = on;
            }
            Check::BookmarkLine if self.tab == Tab::Mark => {
                history.bookmark_line = on;
                self.bookmark_line = on;
            }
            Check::Purge | Check::BookmarkLine => {}
            Check::InSelection => {
                if matches!(self.tab, Tab::Find | Tab::Replace | Tab::Mark) {
                    options.in_selection = on;
                }
            }
        }
    }

    /// Replace All with In selection left an empty selection (`processAll`, `:3449-3456`): a
    /// non-zero `threshold` unchecks the box, and it is disabled. The option keeps its value,
    /// as `_options._isInSelection` does until the next activation reads the box (`:1881`).
    pub fn selection_emptied(&mut self, threshold: usize) {
        if threshold != 0 {
            self.set_check(Check::InSelection, false);
        }
        self.set_enabled(Control::InSelection, false);
    }

    /// A search mode picked (`:2742-2792`).
    pub fn set_mode(&mut self, mode: Mode) {
        self.options.mode = mode;
        self.history.mode = mode;
        let regex = mode == Mode::Regex;
        self.set_enabled(Control::DotMatchesNewline, regex);
        if regex {
            self.options.whole_word = false;
            self.set_check(Check::WholeWord, false);
            if !self.regex_backward {
                self.set_check(Check::Backward, false);
                self.options.direction = Direction::Down;
            }
        }
        self.set_enabled(Control::WholeWord, !regex);
        let backward = !regex || self.regex_backward;
        self.set_enabled(Control::Backward, backward);
        self.set_enabled(Control::FindPrevious, backward);
    }

    /// The dialog became active (`WM_ACTIVATE`, `:1826-1884`): In selection is enabled only for
    /// a selection of at least one character that is neither rectangular nor multiple; a
    /// non-zero `threshold` (`inSelectionAutocheckThreshold`) checks it from that many
    /// characters on; the option is enabled and checked.
    pub fn activate(
        &mut self,
        selected_characters: usize,
        rectangular_or_multiple: bool,
        threshold: usize,
    ) {
        let enabled = selected_characters != 0 && !rectangular_or_multiple;
        self.set_enabled(Control::InSelection, enabled);
        if threshold != 0 {
            self.set_check(
                Check::InSelection,
                enabled && selected_characters >= threshold,
            );
        }
        self.options.in_selection = enabled && self.checked(Check::InSelection);
        self.set_enabled(Control::DotMatchesNewline, self.options.mode == Mode::Regex);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regex_clears_whole_word_in_the_options_only() {
        // :2742-2792: Regex unchecks Match whole word and sets the option false, leaving the
        // history's matchWord; without regexBackward4PowerUser it unchecks Backward too.
        let mut dialog = Dialog::new(History::default(), false);
        dialog.toggle(Check::WholeWord, true);
        dialog.toggle(Check::Backward, true);
        assert_eq!(dialog.options.direction, Direction::Up);
        dialog.set_mode(Mode::Regex);
        assert!(!dialog.options.whole_word && !dialog.checked(Check::WholeWord));
        assert!(dialog.history.match_word, "the history keeps matchWord");
        assert_eq!(dialog.options.direction, Direction::Down);
        assert!(
            !dialog.history.direction_down,
            "the history keeps the direction too"
        );
        assert!(!dialog.enabled(Control::WholeWord));
        assert!(!dialog.enabled(Control::Backward) && !dialog.enabled(Control::FindPrevious));
        assert!(dialog.enabled(Control::DotMatchesNewline));
        dialog.toggle(Check::WholeWord, true);
        assert!(
            !dialog.checked(Check::WholeWord),
            "a disabled box takes no click"
        );
        dialog.set_mode(Mode::Extended);
        assert!(dialog.enabled(Control::WholeWord) && dialog.enabled(Control::Backward));
        assert!(!dialog.enabled(Control::DotMatchesNewline));
        assert!(
            !dialog.checked(Check::WholeWord),
            "leaving Regex does not restore it"
        );
    }

    #[test]
    fn power_users_keep_backward_regex() {
        let mut dialog = Dialog::new(History::default(), true);
        dialog.toggle(Check::Backward, true);
        dialog.set_mode(Mode::Regex);
        assert_eq!(dialog.options.direction, Direction::Up);
        assert!(dialog.enabled(Control::Backward) && dialog.enabled(Control::FindPrevious));
    }

    #[test]
    fn created_from_a_regex_history() {
        // fillFindHistory (:438-452): the boxes from the history, then Regex's adjustments, then
        // initOptionsFromDlg reads the options from the boxes.
        let history = History {
            mode: Mode::Regex,
            match_word: true,
            direction_down: false,
            dot_matches_newline: true,
            ..History::default()
        };
        let dialog = Dialog::new(history.clone(), false);
        assert_eq!(dialog.history, history);
        assert!(!dialog.options.whole_word);
        assert_eq!(dialog.options.direction, Direction::Down);
        assert!(dialog.options.dot_matches_newline && dialog.options.wrap);
        assert!(!dialog.enabled(Control::WholeWord) && !dialog.enabled(Control::FindPrevious));
    }

    #[test]
    fn purge_and_bookmark_line_write_only_on_the_mark_tab() {
        let mut dialog = Dialog::new(History::default(), false);
        dialog.toggle(Check::Purge, true);
        assert!(dialog.checked(Check::Purge));
        assert!(!dialog.purge && !dialog.history.purge);
        dialog.tab = Tab::Mark;
        dialog.toggle(Check::BookmarkLine, true);
        assert!(dialog.bookmark_line && dialog.history.bookmark_line);
    }

    #[test]
    fn in_selection_follows_activation() {
        // :1826-1884: enabled for one character or more, not rectangular nor multiple; the
        // threshold checks it from that many characters.
        let mut dialog = Dialog::new(History::default(), false);
        dialog.activate(0, false, 1024);
        assert!(!dialog.enabled(Control::InSelection) && !dialog.options.in_selection);
        dialog.activate(2000, false, 1024);
        assert!(dialog.checked(Check::InSelection) && dialog.options.in_selection);
        dialog.activate(2000, true, 1024);
        assert!(!dialog.enabled(Control::InSelection) && !dialog.options.in_selection);
        // Threshold 0: the user's check stays, the option follows enablement.
        dialog.activate(5, false, 0);
        assert!(!dialog.checked(Check::InSelection));
        dialog.toggle(Check::InSelection, true);
        assert!(dialog.options.in_selection);
        dialog.activate(0, false, 0);
        assert!(dialog.checked(Check::InSelection) && !dialog.options.in_selection);
        dialog.tab = Tab::FindInFiles;
        dialog.activate(5, false, 0);
        dialog.toggle(Check::InSelection, false);
        assert!(
            dialog.options.in_selection,
            "Find in Files leaves the option"
        );
    }

    #[test]
    fn replace_all_emptying_the_selection_unchecks_in_selection() {
        // :3449-3456: with a threshold the box is unchecked, and it is disabled either way; the
        // option keeps its value until the next activation (:1881) reads the box again.
        let mut dialog = Dialog::new(History::default(), false);
        dialog.activate(5, false, 1024);
        dialog.toggle(Check::InSelection, true);
        dialog.selection_emptied(1024);
        assert!(!dialog.checked(Check::InSelection));
        assert!(!dialog.enabled(Control::InSelection));
        assert!(dialog.options.in_selection, "until the next activation");
        dialog.activate(0, false, 1024);
        assert!(!dialog.options.in_selection);

        dialog.activate(5, false, 0);
        dialog.toggle(Check::InSelection, true);
        dialog.selection_emptied(0);
        assert!(
            dialog.checked(Check::InSelection),
            "threshold 0 leaves the check"
        );
        assert!(!dialog.enabled(Control::InSelection));
    }
}
