//! Notepad++'s marks over the Notepad++ view: the Mark tab (indicator 31,
//! `SCE_UNIVERSAL_FOUND_STYLE`), the five token styles (indicators 25 to 21,
//! `SCE_UNIVERSAL_FOUND_STYLE_EXT1` to `EXT5`) and bookmark lines (marker 20, `MARK_BOOKMARK`).
//! Each layer is a Scintilla indicator: a run list over the text whose queries (`ValueAt`,
//! `StartRun`, `EndRun`) the navigation and copy commands read. Rules: `docs/spec/04-search.md`,
//! SRCH-ALL-1, SRCH-MARK-2 and SRCH-STYLE-1.

use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::ops::Range;

use super::{Error, Mode, Options, Query, Searcher};

/// The six layers: 0 is the Mark tab's (indicator 31), 1 to 5 are token styles 1 to 5
/// (indicators 25 to 21).
pub const LAYERS: usize = 6;

/// The Mark tab's layer.
pub const FOUND: usize = 0;

/// One Scintilla indicator over a text of `len` bytes: its filled runs, ascending, disjoint and
/// never touching, as `RunStyles::FillRange` keeps them merged (`RunStyles.cxx:130-196`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Indicator {
    len: usize,
    filled: Vec<Range<usize>>,
}

impl Indicator {
    pub fn new(len: usize) -> Self {
        Indicator {
            len,
            filled: Vec::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.filled.is_empty()
    }

    /// The filled runs, in document order.
    pub fn runs(&self) -> &[Range<usize>] {
        &self.filled
    }

    /// `SCI_INDICATORFILLRANGE`: an empty range or one ending past the text changes nothing
    /// (`RunStyles.cxx:127-134`).
    pub fn fill(&mut self, range: Range<usize>) {
        if range.is_empty() || range.end > self.len {
            return;
        }
        match self.filled.last_mut() {
            None => {
                self.filled.push(range);
                return;
            }
            Some(last) if last.end < range.start => {
                self.filled.push(range);
                return;
            }
            Some(last) if last.start <= range.start => {
                last.end = last.end.max(range.end);
                return;
            }
            _ => {}
        }
        let first = self.filled.partition_point(|run| run.end < range.start);
        let end = self.filled.partition_point(|run| run.start <= range.end);
        if first == end {
            self.filled.insert(first, range);
        } else {
            let start = self.filled[first].start.min(range.start);
            let stop = self.filled[end - 1].end.max(range.end);
            self.filled[first] = start..stop;
            self.filled.drain(first + 1..end);
        }
    }

    /// Merge the two sorted sets once instead of shifting the existing runs for every match.
    fn merge(&mut self, added: Self) {
        debug_assert_eq!(self.len, added.len);
        if self.is_empty() {
            *self = added;
            return;
        }
        if added.is_empty() || self.filled == added.filled {
            return;
        }
        let mut old = std::mem::take(&mut self.filled).into_iter().peekable();
        self.filled.reserve(old.len().max(added.filled.len()));
        for run in added.filled {
            while let Some(prior) = old.next_if(|prior| prior.start <= run.start) {
                self.fill(prior);
            }
            self.fill(run);
        }
        for prior in old {
            self.fill(prior);
        }
    }

    /// `SCI_INDICATORCLEARRANGE` (a fill with 0, `Editor.cxx:8234-8237`), with the same limits.
    pub fn clear(&mut self, range: Range<usize>) {
        if range.is_empty() || range.end > self.len {
            return;
        }
        let mut kept = Vec::with_capacity(self.filled.len() + 1);
        for run in self.filled.drain(..) {
            if run.end <= range.start || run.start >= range.end {
                kept.push(run);
                continue;
            }
            if run.start < range.start {
                kept.push(run.start..range.start);
            }
            if run.end > range.end {
                kept.push(range.end..run.end);
            }
        }
        self.filled = kept;
    }

    /// `ScintillaEditView::clearIndicator`: the whole text (`ScintillaEditView.h:636-641`).
    pub fn clear_all(&mut self) {
        self.filled.clear();
    }

    /// The run holding `position`, as `Partitioning::PartitionFromPosition` finds it: a position
    /// before the text is in the first run, one at or past its end in the last
    /// (`Partitioning.h:177-196`). None while nothing is filled: Scintilla deletes an empty
    /// indicator (`Decoration.cxx:205-207`, `249-259`).
    fn run_at(&self, position: isize) -> Option<(usize, usize, bool)> {
        if self.filled.is_empty() {
            return None;
        }
        let at = position.clamp(0, self.len as isize - 1) as usize;
        let index = self.filled.partition_point(|run| run.end <= at);
        if let Some(run) = self.filled.get(index)
            && run.start <= at
        {
            return Some((run.start, run.end, true));
        }
        let start = index
            .checked_sub(1)
            .map_or(0, |before| self.filled[before].end);
        let end = self.filled.get(index).map_or(self.len, |run| run.start);
        Some((start, end, false))
    }

    /// `SCI_INDICATORVALUEAT` (`Decoration.cxx:282-288`).
    pub fn value_at(&self, position: isize) -> bool {
        self.run_at(position).is_some_and(|(_, _, value)| value)
    }

    /// `SCI_INDICATORSTART`: 0 while nothing is filled (`Decoration.cxx:291-297`).
    pub fn start(&self, position: isize) -> usize {
        self.run_at(position).map_or(0, |(start, _, _)| start)
    }

    /// `SCI_INDICATOREND`: 0 while nothing is filled (`Decoration.cxx:300-306`).
    pub fn end(&self, position: isize) -> usize {
        self.run_at(position).map_or(0, |(_, end, _)| end)
    }

    /// `Notepad_plus::goToNextIndicator` with wrapping on (`Notepad_plus.cpp:6098-6143`,
    /// `Notepad_plus.h:654`) from the caret: the run it selects, as (anchor, caret).
    pub fn next(&self, caret: usize) -> Option<(usize, usize)> {
        let len = self.len as isize;
        let position = caret as isize;
        let mut inside = self.value_at(position);
        let start = self.start(position) as isize;
        let mut end = self.end(position) as isize;
        if start == 0 && end == len - 1 {
            return None;
        }
        if end >= len {
            inside = self.value_at(0);
            end = self.end(0) as isize;
        }
        if inside {
            end = self.end(end) as isize;
            if end >= len {
                end = self.end(0) as isize;
            }
        }
        let start = self.start(end);
        let end = self.end(end);
        self.value_at(start as isize).then_some((start, end))
    }

    /// `Notepad_plus::goToPreviousIndicator` with wrapping on (`Notepad_plus.cpp:6045-6096`):
    /// the run it selects, as (anchor, caret), the caret at its start.
    pub fn previous(&self, caret: usize) -> Option<(usize, usize)> {
        let len = self.len as isize;
        let position = caret as isize;
        let mut inside = self.value_at(position);
        let mut start = self.start(position) as isize;
        let end = self.end(position) as isize;
        if start == 0 && end == len - 1 {
            return None;
        }
        if start <= 0 {
            inside = self.value_at(len - 1);
            start = self.start(len - 1) as isize;
        }
        if inside {
            start = self.start(start - 1) as isize;
            if start <= 0 {
                start = self.start(len - 1) as isize;
            }
        }
        let before = start - 1;
        let start = self.start(before);
        let end = self.end(before);
        self.value_at(start as isize).then_some((end, start))
    }
}

/// The Mark tab's two check boxes besides the search options (`FindOption::_doPurge`,
/// `_doMarkLine`, `FindReplaceDlg.cpp:2806-2813`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MarkOptions {
    pub purge: bool,
    pub bookmark_line: bool,
}

/// Mark All's result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarkAll {
    /// The matches processed (`nbProcessed`), zero-length ones included.
    pub count: usize,
    /// A zero-length Regex match was found (`_regexEmptyStringFound`, `:3728-3731`).
    pub empty_found: bool,
    /// The failure that stopped Mark All after `count` matches, whose marks stay.
    pub stopped: Option<Error>,
}

/// A document's marks: six indicators over the view and the bookmarked lines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Marks {
    pub layers: [Indicator; LAYERS],
    pub bookmarks: BTreeSet<usize>,
}

impl Marks {
    pub fn new(len: usize) -> Self {
        Marks {
            layers: std::array::from_fn(|_| Indicator::new(len)),
            bookmarks: BTreeSet::new(),
        }
    }

    /// The Mark tab's Mark All (`:2659-2712`, `processAll(ProcessMarkAll)`, `:3341-3462`):
    /// Purge first clears as Clear all marks does (`:3546-3552`), then each non-empty match fills
    /// indicator 31, and with Bookmark line each line from the match start to its last character
    /// is bookmarked (`:3717-3747`). `Err` means nothing was marked.
    pub fn mark_all(
        &mut self,
        searcher: &mut Searcher,
        query: &str,
        options: &Options,
        mark: MarkOptions,
        selection: Range<usize>,
    ) -> Result<MarkAll, Error> {
        debug_assert_eq!(
            searcher.len(),
            self.layers[FOUND].len(),
            "marks over another text"
        );
        // A blank Find what returns before Purge (`:3507-3511`).
        if query.is_empty() {
            return Ok(MarkAll {
                count: 0,
                empty_found: false,
                stopped: None,
            });
        }
        if mark.purge {
            self.clear(
                searcher.text(),
                options,
                mark.bookmark_line,
                selection.clone(),
            );
        }
        let range = searcher.process_all_range(options, selection);
        let Some(query) = Query::new(query, options.mode) else {
            return Ok(MarkAll {
                count: 0,
                empty_found: false,
                stopped: None,
            });
        };
        let mut added = Indicator::new(self.layers[FOUND].len());
        let mut starts = None;
        let mut empty_found = false;
        let (count, stopped) =
            searcher.process_range(&query, options, range, |searcher, matched| {
                if mark.bookmark_line {
                    let starts = starts.get_or_insert_with(|| line_starts(searcher.text()));
                    let first = line_from_position(starts, matched.start as isize);
                    let last = if matched.is_empty() {
                        first
                    } else {
                        line_from_position(starts, matched.end as isize - 1)
                    };
                    self.bookmarks.extend(first..=last);
                }
                if matched.is_empty() {
                    empty_found |= options.mode == Mode::Regex;
                } else {
                    added.fill(matched);
                }
                Ok(0)
            });
        if count == 0
            && let Some(error) = stopped
        {
            return Err(error);
        }
        self.layers[FOUND].merge(added);
        Ok(MarkAll {
            count,
            empty_found,
            stopped,
        })
    }

    /// Clear all marks (`clearMarks`, `:4843-4879`): indicator 31 in the selection with In
    /// selection, else everywhere; with Bookmark line, the bookmarks of the selection's lines
    /// (its start's line to its last character's) or of every line.
    pub fn clear(
        &mut self,
        view: &str,
        options: &Options,
        bookmark_line: bool,
        selection: Range<usize>,
    ) {
        if !options.in_selection {
            self.layers[FOUND].clear_all();
            if bookmark_line {
                self.bookmarks.clear();
            }
            return;
        }
        self.layers[FOUND].clear(selection.clone());
        if bookmark_line {
            let starts = line_starts(view);
            let first = line_from_position(&starts, selection.start as isize);
            let last = line_from_position(&starts, selection.end as isize - 1);
            for line in first..=last {
                self.bookmarks.remove(&line);
            }
        }
    }

    /// Style all occurrences of token with style `style` (1 to 5, `IDM_SEARCH_MARKALLEXT1`..5,
    /// `NppCommands.cpp:1721-1745`; `FindReplaceDlg::markAll`, `:3321-3332`): `token` searched in
    /// Normal mode over the whole text (`:3418-3422`), with the Mark All case and whole-word
    /// preferences, each match filling the style. Returns the matches found.
    pub fn mark_token(
        &mut self,
        searcher: &mut Searcher,
        style: usize,
        token: &str,
        match_case: bool,
        whole_word: bool,
    ) -> Result<usize, Error> {
        assert!((1..LAYERS).contains(&style), "token style {style}");
        let options = Options {
            match_case,
            whole_word,
            wrap: true,
            ..Options::default()
        };
        let range = 0..searcher.len();
        let Some(query) = Query::new(token, Mode::Normal) else {
            return Ok(0);
        };
        let mut added = Indicator::new(self.layers[style].len());
        let (count, stopped) = searcher.process_range(&query, &options, range, |_, matched| {
            added.fill(matched);
            Ok(0)
        });
        self.layers[style].merge(added);
        stopped.map_or(Ok(count), Err)
    }

    /// Clear all styles (`IDM_SEARCH_CLEARALLMARKS`, `NppCommands.cpp:1853-1861`): styles 1 to 5,
    /// not the Mark tab's indicator.
    pub fn clear_styles(&mut self) {
        for layer in &mut self.layers[1..] {
            layer.clear_all();
        }
    }
}

/// The Find dialog's scope suffix (`getScopeInfoForStatusBar`, `FindReplaceDlg.cpp:4536-4560`).
pub fn scope(options: &Options) -> &'static str {
    if options.in_selection {
        "in selected text"
    } else if options.wrap {
        "in entire file"
    } else if options.direction == super::Direction::Up {
        "from start-of-file to caret"
    } else {
        "from caret to end-of-file"
    }
}

/// `noFoundPotentialReason` (`FindReplaceDlg.cpp:71`).
pub const NOT_FOUND_REASON: &str = "The given occurrence cannot be found. You may have forgotten \
     to check \"Wrap around\" (to ON), \"Match case\" (to OFF), or \"Match whole word only\" (to OFF).";

/// `regexEmptyFoundReason` (`FindReplaceDlg.cpp:72`).
pub const EMPTY_MATCH_REASON: &str = "The given regular expression matches empty strings.";

/// Mark All's status message and its reason (`:2680-2706`): "Mark: N matches" and the scope,
/// plain digits. With no match outside the most lax options (Wrap around on, Match case and
/// Match whole word off) the not-found reason; else, once any search of the session found a
/// zero-length Regex match (`empty_found_ever`, never cleared, `:3730`), the empty-string one.
pub fn mark_status(
    count: usize,
    options: &Options,
    empty_found_ever: bool,
) -> (String, Option<&'static str>) {
    let matches = if count == 1 {
        "Mark: 1 match".to_owned()
    } else {
        format!("Mark: {count} matches")
    };
    let most_lax = options.wrap && !options.match_case && !options.whole_word;
    let reason = if count == 0 && !most_lax {
        Some(NOT_FOUND_REASON)
    } else if empty_found_ever {
        Some(EMPTY_MATCH_REASON)
    } else {
        None
    };
    (format!("{matches} {}", scope(options)), reason)
}

/// The start of every line after the first: after an LF, and after a CR no LF follows, as
/// Scintilla breaks lines.
fn line_starts(view: &str) -> Vec<usize> {
    let bytes = view.as_bytes();
    bytes
        .iter()
        .enumerate()
        .filter(|&(at, &byte)| {
            byte == b'\n' || (byte == b'\r' && bytes.get(at + 1) != Some(&b'\n'))
        })
        .map(|(at, _)| at + 1)
        .collect()
}

/// `SCI_LINEFROMPOSITION`: a position before the text is on line 0, one past it on the last line.
fn line_from_position(starts: &[usize], position: isize) -> usize {
    if position <= 0 {
        return 0;
    }
    starts.partition_point(|&start| start <= position as usize)
}

/// Copy Marked Text and Copy Styled Text (`ScintillaEditView::markedTextToClipboard`,
/// `ScintillaEditView.cpp:4739-4821`) over `layers`: each layer's runs in order, all of them
/// sorted by start then text with `all` (Copy All Styles), joined by `\r\n----\r\n` when a run
/// holds a line break and there are several runs, else by `\r\n`, with a final `\r\n` after
/// several. None when nothing is marked.
pub fn copy_marked(view: &str, layers: &[&Indicator], all: bool) -> Option<String> {
    let mut runs: Vec<(usize, String)> = Vec::new();
    for layer in layers {
        let mut position = layer.end(0);
        if position == 0 {
            continue;
        }
        let mut at_end = layer.value_at(0);
        let mut previous = if at_end { 0 } else { position };
        loop {
            if at_end {
                let text = String::from_utf8_lossy(&view.as_bytes()[previous..position]);
                runs.push((previous, text.into_owned()));
            }
            at_end = !at_end;
            previous = position;
            position = layer.end(position as isize);
            if position == previous {
                break;
            }
        }
    }
    if runs.is_empty() {
        return None;
    }
    if all {
        // std::sort of (position, wstring) pairs: the text compares by UTF-16 unit.
        runs.sort_by(|a, b| match a.0.cmp(&b.0) {
            Ordering::Equal => a.1.encode_utf16().cmp(b.1.encode_utf16()),
            order => order,
        });
    }
    let breaks = runs.iter().any(|(_, text)| text.contains(['\r', '\n']));
    let separator = if breaks && runs.len() > 1 {
        "\r\n----\r\n"
    } else {
        "\r\n"
    };
    let mut joined = runs
        .iter()
        .map(|(_, text)| text.as_str())
        .collect::<Vec<_>>()
        .join(separator);
    if runs.len() > 1 {
        joined.push_str("\r\n");
    }
    Some(joined)
}

#[cfg(test)]
// A run list of one is what these assertions mean, not a misspelt range.
#[allow(clippy::single_range_in_vec_init)]
mod tests {
    use super::*;

    fn indicator(len: usize, runs: &[Range<usize>]) -> Indicator {
        let mut indicator = Indicator::new(len);
        for run in runs {
            indicator.fill(run.clone());
        }
        indicator
    }

    proptest::proptest! {
        #[test]
        fn merged_layers_match_byte_union(
            batches in proptest::collection::vec(
                proptest::collection::vec((0usize..68, 0usize..68), 0..32), 0..8)
        ) {
            let mut expected = [false; 64];
            let mut layer = Indicator::new(expected.len());
            for batch in batches {
                let mut added = Indicator::new(expected.len());
                for (a,b) in batch {
                    added.fill(a..b);
                    if let Some(bytes) = expected.get_mut(a..b) {
                        bytes.fill(true);
                    }
                }
                layer.merge(added);
                assert!(layer.runs().windows(2).all(|w| w[0].end < w[1].start));
                for (offset, value) in expected.iter().enumerate() {
                    assert_eq!(layer.value_at(offset as isize), *value);
                }
            }
        }
    }

    #[test]
    fn fills_merge_and_clears_split() {
        // FillRange merges a run touching another (RunStyles.cxx:184-191) and ignores an empty
        // range or one past the end (:127-134).
        let mut marks = indicator(10, &[2..4, 4..6, 8..9]);
        assert_eq!(marks.runs(), [2..6, 8..9]);
        marks.fill(5..5);
        marks.fill(9..11);
        assert_eq!(marks.runs(), [2..6, 8..9]);
        marks.clear(3..4);
        assert_eq!(marks.runs(), [2..3, 4..6, 8..9]);
        assert_eq!(
            (marks.start(4), marks.end(4), marks.value_at(4)),
            (4, 6, true)
        );
        assert_eq!(
            (marks.start(7), marks.end(7), marks.value_at(7)),
            (6, 8, false)
        );
        // Past the end is the last run, before the start the first (Partitioning.h:177-196).
        assert_eq!((marks.start(99), marks.end(99)), (9, 10));
        assert_eq!((marks.start(-1), marks.end(-1)), (0, 2));
        // An indicator with nothing filled is deleted: its queries answer 0.
        marks.clear_all();
        assert_eq!(
            (marks.start(4), marks.end(4), marks.value_at(4)),
            (0, 0, false)
        );
    }

    #[test]
    fn mark_status_names_count_scope_and_reason() {
        let mut options = Options::default();
        assert_eq!(
            mark_status(1, &options, false),
            ("Mark: 1 match from caret to end-of-file".to_owned(), None)
        );
        assert_eq!(
            mark_status(0, &options, false),
            (
                "Mark: 0 matches from caret to end-of-file".to_owned(),
                Some(NOT_FOUND_REASON)
            )
        );
        options.wrap = true;
        assert_eq!(mark_status(0, &options, true).1, Some(EMPTY_MATCH_REASON));
        assert_eq!(
            mark_status(0, &options, false).1,
            None,
            "the most lax options"
        );
        options.direction = super::super::Direction::Up;
        options.wrap = false;
        assert_eq!(
            mark_status(1234, &options, false).0,
            "Mark: 1234 matches from start-of-file to caret"
        );
        options.in_selection = true;
        assert_eq!(
            mark_status(2, &options, true).0,
            "Mark: 2 matches in selected text"
        );
        assert!(NOT_FOUND_REASON.contains("check \"Wrap around\" (to ON), \"Match case\""));
    }

    #[test]
    fn jump_wraps() {
        // goToNextIndicator / goToPreviousIndicator (Notepad_plus.cpp:6045-6143), wrapping on.
        let marks = indicator(10, &[2..4, 6..8]);
        assert_eq!(marks.next(0), Some((2, 4)));
        assert_eq!(
            marks.next(3),
            Some((6, 8)),
            "from inside a run, the next one"
        );
        assert_eq!(
            marks.next(7),
            Some((2, 4)),
            "past the last run, back to the first"
        );
        assert_eq!(marks.next(9), Some((2, 4)));
        assert_eq!(
            marks.previous(9),
            Some((8, 6)),
            "the caret goes to the run's start"
        );
        assert_eq!(
            marks.previous(3),
            Some((8, 6)),
            "before the first run, the last one"
        );
        assert_eq!(marks.previous(1), Some((8, 6)));
        assert_eq!(marks.previous(7), Some((4, 2)));
        assert_eq!(Indicator::new(10).next(0), None);
        assert_eq!(Indicator::new(10).previous(5), None);
        // The pre-condition reads one run from 0 to docLen - 1 as nothing to go to.
        let almost_all = indicator(10, &[0..9]);
        assert_eq!(almost_all.next(0), None);
        assert_eq!(almost_all.previous(0), None);
    }

    #[test]
    fn token_styles_mark_every_occurrence() {
        // markAll (FindReplaceDlg.cpp:3321-3332): Normal mode over the whole text whatever the
        // caret, with the Mark All preferences; clear styles leaves the Mark tab's indicator.
        let text = "ab abab";
        let mut searcher = Searcher::new(text);
        let mut marks = Marks::new(text.len());
        marks.layers[FOUND].fill(0..1);
        assert_eq!(
            marks.mark_token(&mut searcher, 2, "AB", false, false),
            Ok(3)
        );
        assert_eq!(marks.layers[2].runs(), [0..2, 3..7]);
        assert_eq!(marks.mark_token(&mut searcher, 5, "ab", true, true), Ok(1));
        assert_eq!(marks.layers[5].runs(), [0..2]);
        assert_eq!(marks.mark_token(&mut searcher, 1, "AB", true, false), Ok(0));
        marks.clear_styles();
        assert!(marks.layers[1..].iter().all(Indicator::is_empty));
        assert_eq!(marks.layers[FOUND].runs(), [0..1]);
    }

    #[test]
    fn copy_styled_separators() {
        // markedTextToClipboard(-1, true) (ScintillaEditView.cpp:4739-4821): every style's runs,
        // sorted by start, a run in two styles twice; a break in any run makes the long separator.
        let text = "one\ntwo three";
        let first = indicator(text.len(), &[8..13]);
        let second = indicator(text.len(), &[0..3, 8..13]);
        let third = indicator(text.len(), &[2..5]);
        assert_eq!(
            copy_marked(text, &[&first, &second], true).as_deref(),
            Some("one\r\nthree\r\nthree\r\n")
        );
        assert_eq!(
            copy_marked(text, &[&first, &second, &third], true).as_deref(),
            Some("one\r\n----\r\ne\nt\r\n----\r\nthree\r\n----\r\nthree\r\n")
        );
        assert_eq!(
            copy_marked(text, &[&Indicator::new(text.len())], true),
            None
        );
    }

    #[test]
    fn fill_handles_fifty_thousand_ascending_ranges_fast() {
        let count = 50_000usize;
        let mut marks = Indicator::new(count * 3);
        let started = std::time::Instant::now();
        for i in 0..count {
            marks.fill(i * 3..i * 3 + 1);
            // Adjacent fill merges in O(1) too.
            marks.fill(i * 3 + 1..i * 3 + 2);
        }
        let elapsed = started.elapsed();
        assert_eq!(marks.runs().len(), count);
        assert_eq!(marks.runs()[0], 0..2);
        assert_eq!(
            marks.runs()[count - 1],
            (count - 1) * 3..(count - 1) * 3 + 2
        );
        assert!(
            elapsed < std::time::Duration::from_secs(1),
            "50k ascending fills took {elapsed:?} (expected O(K))"
        );
    }
}
