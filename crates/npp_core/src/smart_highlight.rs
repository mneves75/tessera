//! Smart highlighting (03-editing, EDIT-SMART-1): the rules of `SmartHighlighter.cpp` at v8.9.9
//! over a document's Notepad++ view. The app paints what [`occurrences`] returns.

use std::ops::Range;

use crate::formats::config::Config;
use crate::search::{Error, Mode, Options, Searcher, word_at};

/// `config.xml`'s `SmartHighLight` (`Parameters.cpp:6276-6287`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    /// The element's text, `_enableSmartHilite`.
    pub enabled: bool,
    /// `matchCase`, `_smartHiliteCaseSensitive`.
    pub match_case: bool,
    /// `wholeWordOnly`, `_smartHiliteWordOnly`.
    pub whole_word: bool,
    /// `useFindSettings`: the Find dialog's Match whole word only and Match case instead.
    pub use_find_settings: bool,
    /// `onAnotherView`: the other view is painted too.
    pub on_another_view: bool,
}

impl Settings {
    pub fn from_config(config: &Config) -> Settings {
        let yes = |attr| config.value("SmartHighLight", attr) == Some("yes");
        Settings {
            enabled: yes(None),
            match_case: yes(Some("matchCase")),
            whole_word: yes(Some("wholeWordOnly")),
            use_find_settings: yes(Some("useFindSettings")),
            on_another_view: yes(Some("onAnotherView")),
        }
    }

    /// The search's whole-word and case rules (`SmartHighlighter.cpp:46-63`): the Find dialog's
    /// `find` (`_isMatchWord`, `_isMatchCase`) with `useFindSettings`, else the element's own.
    pub fn rules(&self, find: (bool, bool)) -> (bool, bool) {
        if self.use_find_settings {
            find
        } else {
            (self.whole_word, self.match_case)
        }
    }
}

/// `highlightView`'s checks (`SmartHighlighter.cpp:110-150`): the text to highlight for the main
/// `selection` with its `caret`, or None. With `whole_word` the selection must be exactly the
/// word at the caret (`SCI_WORDSTARTPOSITION`, `SCI_WORDENDPOSITION`); otherwise it may be no
/// longer than the caret's line with its end of line (`SCI_LINELENGTH`).
pub fn word(view: &str, selection: Range<usize>, caret: usize, whole_word: bool) -> Option<&str> {
    if selection.is_empty() {
        return None;
    }
    if whole_word {
        let word = word_at(view, caret);
        if word.is_empty() || word != selection {
            return None;
        }
    } else {
        let bytes = view.as_bytes();
        let mut start = caret;
        start = loop {
            match view[..start].rfind(['\r', '\n']) {
                // A caret between a CR and its LF is on the CR's line.
                Some(at)
                    if at + 1 == caret
                        && bytes[at] == b'\r'
                        && bytes.get(caret) == Some(&b'\n') =>
                {
                    start = at;
                }
                Some(at) => break at + 1,
                None => break 0,
            }
        };
        let rest = &view[caret..];
        let end = match rest.find(['\r', '\n']) {
            Some(at) if rest[at..].starts_with("\r\n") => caret + at + 2,
            Some(at) => caret + at + 1,
            None => view.len(),
        };
        if selection.len() > end - start {
            return None;
        }
    }
    Some(&view[selection])
}

/// Notepad++'s maximum visible lines scanned by smart highlight (`SmartHighlighter.cpp:21`).
pub const MAX_VISIBLE_LINES: u32 = 400;

/// `highlightViewWithWord` (`SmartHighlighter.cpp:21, 29-97`): matches of `word` within `range`
/// of the view, searched as Normal with `whole_word` and `match_case`
/// (`processRange(ProcessHighLightAll)`).
pub fn occurrences(
    searcher: &mut Searcher,
    word: &str,
    whole_word: bool,
    match_case: bool,
    range: Range<usize>,
) -> Result<Vec<Range<usize>>, Error> {
    let len = searcher.len();
    let start = range.start.min(len);
    let end = range.end.min(len).max(start);
    if start >= end {
        return Ok(Vec::new());
    }
    let options = Options {
        mode: Mode::Normal,
        match_case,
        whole_word,
        in_selection: true,
        ..Options::default()
    };
    searcher.find_all(word, &options, start..end)
}

#[cfg(test)]
mod tests;
