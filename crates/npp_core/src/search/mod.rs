//! Notepad++'s search over the Notepad++ view (the text with each line break's real bytes):
//! `Searching::convertExtendedToString`, Scintilla's `Document::FindText`, and the
//! `FindReplaceDlg` functions that drive them (`processFindNext`, `processAll`, `processRange`).
//! The regex path is Notepad++'s own Boost wrapper through `npp_regex` (ADR 0013). Rules and
//! fixtures: `docs/spec/04-search.md`.
//!
//! The wrapper is stateful (its empty-match rules read the last match, and a replacement formats
//! it), so a [`Searcher`] holds one search document per buffer and must hear every edit.

pub mod chars_in_range;
pub mod dialog;
mod extended;
pub mod files;
pub mod filters;
pub mod finder;
pub mod incremental;
pub mod marks;
mod plain;
pub mod settings;
pub mod status;
#[rustfmt::skip]
mod tables;

use std::fmt;
use std::ops::Range;

use npp_regex::{EditSource, EmptyMatch, FindFlags, Parts, SearchDocument};

pub use extended::convert_extended;
use plain::Find;
pub use plain::word_at;

/// Scintilla's Unicode case fold of `c` (`CaseFolderUnicode::Fold`, `CaseConvert.cxx:715`), when
/// it has one; a character with no entry folds to itself.
pub fn folded(c: char) -> Option<&'static str> {
    plain::folded(u32::from(c))
}

/// The Find dialog's search mode (`FindReplaceDlg.h:79`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Normal,
    Extended,
    Regex,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Direction {
    #[default]
    Down,
    Up,
}

/// The `FindOption` fields the search reads (`FindReplaceDlg.h:85-111`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Options {
    pub mode: Mode,
    pub match_case: bool,
    /// Ignored by the regex engine (`BoostRegExSearch.cxx:280`); the dialog clears it for Regex.
    pub whole_word: bool,
    pub wrap: bool,
    pub direction: Direction,
    pub dot_matches_newline: bool,
    pub in_selection: bool,
    /// Set only by the incremental search bar (`FindOption::_incrementalType`).
    pub incremental: Incremental,
}

/// Which incremental search runs (`SearchIncrementalType`, `FindReplaceDlg.h:81`): it moves Find Next's
/// start (`processFindNext`, `FindReplaceDlg.cpp:3036-3061`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Incremental {
    #[default]
    Not,
    /// The text changed: search again from the selection start (up: from its end), so typing
    /// lengthens the match in place.
    First,
    /// Next or Previous on the same text: from the selection start + 1 (up: its end − 1).
    Next,
}

/// Which of Notepad++'s searches runs: each adds its own regex flags (`FindReplaceDlg.cpp:3063-3077`,
/// `:3540-3545`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    /// Find Next and Find Previous: `EMPTYMATCH_ALL | SKIPCRLFASONE`.
    FindNext,
    /// Replace's search for the next match: `EMPTYMATCH_NOTAFTERMATCH | SKIPCRLFASONE`.
    ReplaceNext,
    /// Replace's check of the current match: `EMPTYMATCH_ALL | ALLOWATSTART | SKIPCRLFASONE`.
    ReplaceCheck,
    /// Replace All, Count, Mark All, Find All: `EMPTYMATCH_NOTAFTERMATCH | SKIPCRLFASONE`.
    All,
}

/// How Find Next found its match (`FindStatus`, `FindReplaceDlg.h:57`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Found,
    /// Wrapped from the end: "Find: Reached document end, first occurrence from the top found."
    EndReached,
    /// Wrapped from the start: "Find:  Reached document beginning, first occurrence from the
    /// bottom found."
    TopReached,
}

/// A Find Next result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// The target Scintilla reports. A Normal or Extended match may end inside a character or
    /// past the text (SRCH-EXT-NUL); nothing may slice the text with it.
    pub target: Range<usize>,
    /// The selection Notepad++ makes of it, anchor at the start and caret at the end, each moved
    /// out of a character and out of a CR LF pair (`displaySectionCentered`, `:277-290`).
    pub selection: Range<usize>,
    pub status: Status,
}

/// Count's result.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Count {
    /// The matches counted (`nbProcessed`), zero-length ones included.
    pub matches: usize,
    /// A zero-length Regex match was counted (`_regexEmptyStringFound`).
    pub empty_found: bool,
}

/// Replace All's result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplaceAll {
    /// The occurrences replaced (`nbProcessed`).
    pub count: usize,
    /// Each replacement as an edit of the view before Replace All ran, ascending and disjoint:
    /// what `doc::View::apply` takes. The searcher's own text already has them.
    pub edits: Vec<(Range<usize>, String)>,
    /// With In selection and at least one replacement, the selection Notepad++ sets: from the
    /// range start to its end moved by the change in length (`:3445-3451`).
    pub selection: Option<Range<usize>>,
    /// The failure that stopped Replace All after `count` replacements, which stay made, as in
    /// Notepad++ (`processRange` returns −2 mid-loop and keeps the edits before it).
    pub stopped: Option<Error>,
}

/// Replace's result (`processReplace`, `FindReplaceDlg.cpp:3185-3317`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Replace {
    /// No match anywhere: nothing changes.
    NotFound,
    /// The match is not the selection: it is selected and nothing is replaced, so the first
    /// click only selects (`:3226-3229`). Its wrap status is not reported.
    Selected(Found),
    /// The selection was the match and was replaced.
    Replaced {
        /// The replacement, as an edit of the view before it; the searcher's text has it.
        edit: (Range<usize>, String),
        /// After the replacement (`SCI_SETSEL`, `:3258`): where the next search starts, and
        /// the selection when it finds nothing.
        caret: usize,
        next: Next,
    },
}

/// What Replace's search for the next match did (`:3264-3293`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Next {
    /// `replaceStopsWithoutFindingNext`: no search.
    Stopped,
    /// Selected, with how it was found.
    Found(Found),
    NotFound,
    Failed(Error),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// `FIND_INVALID_REGULAR_EXPRESSION` (−2), with Boost's message.
    InvalidRegex(String),
    /// Any other failure of the regex engine.
    Search(String),
    /// A Normal or Extended match ends inside a character (a NUL query, SRCH-EXT-NUL).
    /// Notepad++ replaces those bytes and leaves invalid UTF-8; Tessera refuses (an exception).
    SplitsCharacter(Range<usize>),
    /// Replace All stopped after this many replacements: matches ending at the search start
    /// kept growing the text at one place past Tessera's limit (`GROWING_STALLS`), where
    /// Notepad++ would go on until memory ran out (a resource limit).
    GrowthLimit(usize),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::InvalidRegex(message) => write!(f, "invalid regular expression: {message}"),
            Error::Search(message) => write!(f, "search failed: {message}"),
            Error::SplitsCharacter(range) => {
                write!(f, "the match {range:?} ends inside a character")
            }
            Error::GrowthLimit(count) => write!(
                f,
                "stopped after {count} replacements: they kept growing the text at one place"
            ),
        }
    }
}

impl std::error::Error for Error {}

impl From<npp_regex::Error> for Error {
    fn from(error: npp_regex::Error) -> Self {
        match error {
            npp_regex::Error::InvalidRegex(message) => Error::InvalidRegex(message),
            other => Error::Search(other.to_string()),
        }
    }
}

/// Resource-budgeted failure from [`Searcher::replace_up_to`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReplaceBudgetError {
    Search(Error),
    MatchLimit(usize),
    OutputSizeLimit(usize),
}

impl fmt::Display for ReplaceBudgetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReplaceBudgetError::Search(err) => err.fmt(f),
            ReplaceBudgetError::MatchLimit(max_matches) => {
                write!(f, "replace all exceeded {max_matches} match limit")
            }
            ReplaceBudgetError::OutputSizeLimit(max_bytes) => {
                write!(f, "replace all exceeded {max_bytes} byte output limit")
            }
        }
    }
}

impl std::error::Error for ReplaceBudgetError {}

impl From<Error> for ReplaceBudgetError {
    fn from(error: Error) -> Self {
        Self::Search(error)
    }
}

/// The query as `searchInTarget` hands it to Scintilla (`ScintillaEditView.cpp:2901-2909`).
enum Query {
    /// Normal and Extended: UTF-8 bytes, `max(n, s)` long, where `n` is the query's UTF-16
    /// length and `s` the UTF-8 length up to its first NUL. Tessera converts the whole query
    /// (`wchar2char` reads leftover buffer bytes on Windows: an exception, SRCH-EXT-NUL).
    Bytes(Vec<u8>),
    /// Regex: Boost reads the pattern as a C string (`BoostRegExSearch.cxx:281`).
    Regex(String),
}

impl Query {
    /// The query of `text` in `mode`, or `None` when it is empty (`processFindNext` returns
    /// false, `processRange` 0). The typed text ends at its first NUL: Notepad++ takes its
    /// `lstrlen` (`FindReplaceDlg.cpp:2978`, `:3011`, `:3502-3510`).
    fn new(text: &str, mode: Mode) -> Option<Query> {
        let text = text.split('\0').next().unwrap_or_default();
        if text.is_empty() {
            return None;
        }
        let mut units: Vec<u16> = text.encode_utf16().collect();
        if mode == Mode::Extended {
            units = convert_extended(&units);
        }
        // WideCharToMultiByte without WC_ERR_INVALID_CHARS writes U+FFFD for a lone surrogate.
        let utf8 = String::from_utf16_lossy(&units);
        if mode == Mode::Regex {
            return Some(Query::Regex(utf8));
        }
        let mut bytes = utf8.into_bytes();
        let before_nul = bytes
            .iter()
            .position(|&byte| byte == 0)
            .unwrap_or(bytes.len());
        bytes.truncate(units.len().max(before_nul));
        Some(Query::Bytes(bytes))
    }
}

/// Replacements made one after another on the live text, as edits of the text before the
/// first: ascending and disjoint. A match can start before the previous one ends (`\K` in a
/// lookbehind, `basic_regex_parser.hpp:828-836`), so an edit that overlaps earlier ones merges
/// with them; edits that only touch stay separate (`doc::View::apply` takes them).
#[derive(Default)]
struct Composed {
    edits: Vec<(Range<usize>, String)>,
    /// The change in length all `edits` make.
    shift: isize,
}

impl Composed {
    /// Records replacing `live` of `current` (the text before this replacement) by `with`.
    /// Matches move forward, so this looks at the last edit or two: linear in the replaced text.
    fn push(&mut self, live: Range<usize>, with: &str, current: Parts<'_>) {
        // Walk back from the last edit, tracking each one's live span and the shift before it,
        // past edits after `live` and those it overlaps, to the first one before it.
        let mut after = self.shift;
        let mut index = self.edits.len();
        // (low index, its live start, high index, its live end)
        let mut met: Option<(usize, usize, usize, usize)> = None;
        while index > 0 {
            let (old, text) = &self.edits[index - 1];
            let before = after - (text.len() as isize - old.len() as isize);
            let start = (old.start as isize + before) as usize;
            let end = start + text.len();
            if end <= live.start && !(live.is_empty() && start < live.start && live.start < end) {
                break;
            }
            let overlaps = start.max(live.start) < end.min(live.end)
                || (live.is_empty() && start < live.start && live.start < end)
                || (start == end && live.start < start && start < live.end);
            if overlaps {
                met = Some(match met {
                    None => (index - 1, start, index - 1, end),
                    Some((_, _, high, high_end)) => (index - 1, start, high, high_end),
                });
            } else if met.is_some() {
                break;
            }
            after = before;
            index -= 1;
        }
        match met {
            None => {
                let start = (live.start as isize - after) as usize;
                self.edits
                    .insert(index, (start..start + live.len(), with.to_owned()));
            }
            Some((low, low_start, high, high_end)) => {
                let end = live.end.max(high_end);
                let tail = live.end..end;
                if low == high && live.start >= low_start {
                    // The common case: overwrite the met edit's tail in place.
                    let (old, text) = &mut self.edits[low];
                    text.truncate(live.start - low_start);
                    text.push_str(with);
                    current.push_to(tail, text);
                    old.end += end - high_end;
                } else {
                    let start = live.start.min(low_start);
                    let old = self.edits[low].0.start - (low_start - start)
                        ..self.edits[high].0.end + (end - high_end);
                    let mut text = String::with_capacity(end - start + with.len());
                    current.push_to(start..live.start, &mut text);
                    text.push_str(with);
                    current.push_to(tail, &mut text);
                    self.edits.splice(low..=high, [(old, text)]);
                }
            }
        }
        self.shift += with.len() as isize - live.len() as isize;
    }
}

/// A run of stalls that keeps growing the text never returns to a state, and Notepad++ never
/// ends it (`(?<=\K.)` replaced by `xx`). Tessera stops a run after this many growing steps
/// and reports `Error::GrowthLimit`; a run that ends by itself (a lookbehind that stops
/// matching, `(?<!x{5000})`) stays far below it.
const GROWING_STALLS: usize = 1_000_000;

/// A run of stalls in `process_range`: the states seen, keyed by the search range, the match
/// and two hashes of the text from the run's lowest match start to the search start (its
/// region). Nothing else is kept, so a run costs O(states) words.
///
/// Each hash is a polynomial in its base mod the prime P = 2^61 − 1, with coefficients
/// `byte + 1` (never 0, so regions of different lengths differ as polynomials). For two
/// different regions of at most n bytes the difference is a non-zero polynomial of degree
/// below n, with at most n − 1 roots, so one base drawn uniformly makes them collide with
/// probability at most n / P (the polynomial identity bound). The two bases are drawn
/// independently for each Replace All run, so a pair of states passes for one with probability
/// at most (n / P)^2: about 2^-70 for regions of 64 MiB and 2^-62 for 1 GiB. Over a run of s
/// states the union bound multiplies that by s^2 / 2; at the growth limit (s ≈ 2^20) that is
/// about 2^-31 at 64 MiB and 2^-23 at 1 GiB. A collision ends the run early, as a repeat does;
/// it never changes a replacement already made.
struct Stall {
    low: usize,
    bases: [u64; 2],
    /// `Σ (text[i] + 1)·B^(i − low)` over `low..start`, mod `P`, for each base `B` in `bases`.
    hash: [u64; 2],
    seen: std::collections::HashSet<(isize, isize, Range<usize>, [u64; 2])>,
    growing: usize,
}

impl Stall {
    const P: u64 = (1 << 61) - 1;

    /// Two bases drawn independently and uniformly from 2..P, from the standard library's
    /// randomly keyed hasher (no new dependency).
    fn draw_bases() -> [u64; 2] {
        use std::hash::{BuildHasher, RandomState};
        let keyed = RandomState::new();
        [0u8, 1].map(|k| 2 + keyed.hash_one(k) % (Self::P - 2))
    }

    /// `a·b mod P` for `a, b < P`, by the Mersenne-prime fold (`2^61 ≡ 1`).
    fn mul(a: u64, b: u64) -> u64 {
        let x = a as u128 * b as u128;
        Self::fold((x as u64 & Self::P) + (x >> 61) as u64)
    }

    /// `x mod P` for `x <= 2P`.
    fn fold(x: u64) -> u64 {
        let x = if x >= Self::P { x - Self::P } else { x };
        if x >= Self::P { x - Self::P } else { x }
    }

    fn power(base: u64, at: usize) -> u64 {
        let (mut result, mut base, mut exponent) = (1, base, at);
        while exponent > 0 {
            if exponent & 1 == 1 {
                result = Self::mul(result, base);
            }
            base = Self::mul(base, base);
            exponent >>= 1;
        }
        result
    }

    fn sum(bases: [u64; 2], text: Parts<'_>, low: usize, range: Range<usize>) -> [u64; 2] {
        let mut weight = bases.map(|base| Self::power(base, range.start - low));
        let mut sum = [0; 2];
        let (before, after) = text.slices(range);
        for &byte in before.as_bytes().iter().chain(after.as_bytes()) {
            for k in 0..2 {
                sum[k] = Self::fold(sum[k] + Self::mul(byte as u64 + 1, weight[k]));
                weight[k] = Self::mul(weight[k], bases[k]);
            }
        }
        sum
    }

    fn new(bases: [u64; 2], text: Parts<'_>, low: usize, start: usize, growing: usize) -> Self {
        Stall {
            low,
            bases,
            hash: Self::sum(bases, text, low, low..start),
            seen: Default::default(),
            growing,
        }
    }

    /// Whether the search `range` finding `found` over the current region is a state this run
    /// was in; records it if not.
    fn seen_before(&mut self, range: (isize, isize), found: Range<usize>) -> bool {
        !self.seen.insert((range.0, range.1, found, self.hash))
    }

    /// Takes `text[from..start]` (about to be replaced) out of the hashes.
    fn remove(&mut self, text: Parts<'_>, from: usize, start: usize) {
        let gone = Self::sum(self.bases, text, self.low, from..start);
        for (hash, gone) in self.hash.iter_mut().zip(gone) {
            *hash = Self::fold(*hash + Self::P - gone);
        }
    }

    /// Puts the replacement `text[from..next]` into the hashes.
    fn add(&mut self, text: Parts<'_>, from: usize, next: usize) {
        let added = Self::sum(self.bases, text, self.low, from..next);
        for (hash, added) in self.hash.iter_mut().zip(added) {
            *hash = Self::fold(*hash + added);
        }
    }
}

/// One buffer's search state: the view text inside Notepad++'s regex wrapper.
pub struct Searcher {
    doc: SearchDocument,
}

impl Searcher {
    pub fn new(view: &str) -> Self {
        Searcher {
            doc: SearchDocument::new(view),
        }
    }

    /// The view text being searched, in one piece (this moves the gap of the bridge's gap
    /// buffer to the end; the search loops read its two sides instead).
    pub fn text(&mut self) -> &str {
        self.doc.text()
    }

    pub(crate) fn len(&self) -> usize {
        self.doc.parts().len()
    }

    /// Applies an edit of the view, telling the regex wrapper as Scintilla would (its
    /// continuation rule watches edits).
    pub fn edit(
        &mut self,
        range: Range<usize>,
        with: &str,
        source: EditSource,
    ) -> Result<(), npp_regex::Error> {
        self.doc.replace(range, with, source)
    }

    /// `SCI_SEARCHINTARGET` over `from`..`to` (backward when `from > to`) with `query` typed in
    /// `options.mode`, as `operation` searches. `None` for no match or an empty query.
    pub fn find(
        &mut self,
        query: &str,
        from: isize,
        to: isize,
        options: &Options,
        operation: Operation,
    ) -> Result<Option<Range<usize>>, Error> {
        let Some(query) = Query::new(query, options.mode) else {
            return Ok(None);
        };
        self.search_in_target(&query, from, to, options, flags(options, operation))
    }

    /// `processFindNext` (`FindReplaceDlg.cpp:2972-3179`) from `selection`: down from its end,
    /// or up from its end − 1, with one more search over the whole document when wrapping.
    pub fn find_next(
        &mut self,
        query: &str,
        options: &Options,
        selection: Range<usize>,
    ) -> Result<Option<Found>, Error> {
        let Some(query) = Query::new(query, options.mode) else {
            return Ok(None);
        };
        self.find_next_as(&query, options, selection, Operation::FindNext)
    }

    /// `processFindNext` with `operation`'s flags (`:3063-3077`): Find Next's, or Replace's two.
    fn find_next_as(
        &mut self,
        query: &Query,
        options: &Options,
        selection: Range<usize>,
        operation: Operation,
    ) -> Result<Option<Found>, Error> {
        let len = self.len() as isize;
        let (start, end) = match (options.incremental, options.direction) {
            (Incremental::Not, Direction::Down) => (selection.end as isize, len),
            (Incremental::Not | Incremental::Next, Direction::Up) => {
                (selection.end as isize - 1, 0)
            }
            (Incremental::First, Direction::Down) => (selection.start as isize, len),
            (Incremental::First, Direction::Up) => (selection.end as isize, 0),
            (Incremental::Next, Direction::Down) => (selection.start as isize + 1, len),
        };
        let mut flags = flags(options, operation);
        // SRCH-CRLF-1 (:3080-3087): never a zero-length match inside a line break.
        let view = self.view();
        if view.at(start - 1) == b'\r' && view.at(start) == b'\n' {
            flags.empty_match = EmptyMatch::None;
        }
        let mut status = Status::Found;
        let mut target = self.search_in_target(query, start, end, options, flags)?;
        if target.is_none() && options.wrap {
            let (start, end) = match options.direction {
                Direction::Down => {
                    status = Status::EndReached;
                    (0, len)
                }
                Direction::Up => {
                    status = Status::TopReached;
                    (len, 0)
                }
            };
            target = self.search_in_target(query, start, end, options, flags)?;
        }
        Ok(target.map(|target| {
            let view = self.view();
            let snap = |position: usize| {
                let position = position as isize;
                if position <= 0 {
                    return position.max(0) as usize;
                }
                let before = view.move_outside_char(position - 1, -1, true);
                view.move_outside_char(before + 1, 1, true) as usize
            };
            // Scintilla's UTF8Classify calls noncharacters (U+FFFE, U+FDD0...) invalid, so an
            // edge can fall inside one; Tessera's text is a str, so the selection takes in the
            // whole character (an exception, portability ledger).
            let text = self.doc.parts();
            let mut start = snap(target.start);
            while !text.is_char_boundary(start) {
                start -= 1;
            }
            let mut end = snap(target.end);
            while !text.is_char_boundary(end) {
                end += 1;
            }
            Found {
                selection: start..end,
                target,
                status,
            }
        }))
    }

    /// Count (`processAll(ProcessCountAll)`, `:3341-3462`, then `processRange`): the matches in
    /// the range Notepad++ picks from `selection` and `options`.
    pub fn count(
        &mut self,
        query: &str,
        options: &Options,
        selection: Range<usize>,
    ) -> Result<Count, Error> {
        let range = self.process_all_range(options, selection);
        let Some(query) = Query::new(query, options.mode) else {
            return Ok(Count::default());
        };
        let mut empty_found = false;
        let regex = options.mode == Mode::Regex;
        match self.process_range(&query, options, range, |_, found| {
            // `ProcessCountAll` (`:3785-3788`) sets `_regexEmptyStringFound`.
            empty_found |= regex && found.is_empty();
            Ok(0)
        }) {
            (matches, None) => Ok(Count {
                matches,
                empty_found,
            }),
            (_, Some(error)) => Err(error),
        }
    }

    /// Find All (`processAll(ProcessFindAll)` with `isEntire` unless In selection,
    /// `:3341-3420`, then `processRange`'s Find All branch, `:3602-3649`): every match of the
    /// whole document, or of `selection` with In selection, zero-length ones included. A
    /// failure anywhere is the search's (`FIND_INVALID_REGULAR_EXPRESSION` ends it).
    pub fn find_all(
        &mut self,
        query: &str,
        options: &Options,
        selection: Range<usize>,
    ) -> Result<Vec<Range<usize>>, Error> {
        let (hits, _) = self.find_up_to_impl(query, options, selection, None)?;
        Ok(hits)
    }

    /// Bounded variant of [`Self::find_all`] stopping once a match past `limit` is seen,
    /// returning `(hits, truncated)`.
    pub fn find_up_to(
        &mut self,
        query: &str,
        options: &Options,
        selection: Range<usize>,
        limit: usize,
    ) -> Result<(Vec<Range<usize>>, bool), Error> {
        self.find_up_to_impl(query, options, selection, Some(limit))
    }

    fn find_up_to_impl(
        &mut self,
        query: &str,
        options: &Options,
        selection: Range<usize>,
        limit: Option<usize>,
    ) -> Result<(Vec<Range<usize>>, bool), Error> {
        let range = if options.in_selection {
            selection
        } else {
            0..self.len()
        };
        let Some(query) = Query::new(query, options.mode) else {
            return Ok((Vec::new(), false));
        };
        let mut hits = Vec::new();
        match self.process_range_limited(&query, options, range, limit, |_, found| {
            hits.push(found);
            Ok(0)
        }) {
            (_, Some(error), _) => Err(error),
            (_, None, truncated) => Ok((hits, truncated)),
        }
    }

    /// Replace All (`processAll(ProcessReplaceAll)` and `processRange`, `:3341-3462`,
    /// `:3704-3714`) with `replacement` typed in `options.mode`: Normal literally, Extended
    /// converted first, Regex through Boost's `format_all` of each match. Each replacement is
    /// applied here before the next search, as Scintilla does, so lookbehinds see replaced text
    /// and the wrapper's continuation rule hears each edit. A replacement ends at its first NUL
    /// (`SCI_REPLACETARGET` and `SCI_REPLACETARGETRE` get length −1, `ScintillaEditView.cpp:2944-2969`).
    ///
    /// `Err` means nothing was replaced; a failure after some replacements is `stopped`.
    pub fn replace_all(
        &mut self,
        query: &str,
        replacement: &str,
        options: &Options,
        selection: Range<usize>,
    ) -> Result<ReplaceAll, Error> {
        match self.replace_with_limits(query, replacement, options, selection, None, None) {
            Ok(outcome) => Ok(outcome),
            Err(ReplaceBudgetError::Search(err)) => Err(err),
            Err(ReplaceBudgetError::MatchLimit(_) | ReplaceBudgetError::OutputSizeLimit(_)) => {
                unreachable!("uncapped replace_all never triggers budget limits")
            }
        }
    }

    /// Replace All bounded by `max_matches` and `max_bytes` document length. Aborts and returns
    /// `Err` without returning partial edits if either budget would be exceeded.
    pub fn replace_up_to(
        &mut self,
        query: &str,
        replacement: &str,
        options: &Options,
        selection: Range<usize>,
        max_matches: usize,
        max_bytes: usize,
    ) -> Result<ReplaceAll, ReplaceBudgetError> {
        self.replace_with_limits(
            query,
            replacement,
            options,
            selection,
            Some(max_matches),
            Some(max_bytes),
        )
    }

    fn replace_with_limits(
        &mut self,
        query: &str,
        replacement: &str,
        options: &Options,
        selection: Range<usize>,
        max_matches: Option<usize>,
        max_bytes: Option<usize>,
    ) -> Result<ReplaceAll, ReplaceBudgetError> {
        let range = self.process_all_range(options, selection);
        let old_len = self.len();
        if let Some(limit) = max_bytes
            && old_len > limit
        {
            return Err(ReplaceBudgetError::OutputSizeLimit(limit));
        }
        let Some(query) = Query::new(query, options.mode) else {
            return Ok(ReplaceAll {
                count: 0,
                edits: Vec::new(),
                selection: None,
                stopped: None,
            });
        };
        let replacement = replacement_text(replacement, options.mode);
        let regex = options.mode == Mode::Regex;
        let mut edits = Composed::default();
        let mut budget_error: Option<ReplaceBudgetError> = None;
        let (count, stopped, truncated) = self.process_range_limited(
            &query,
            options,
            range.clone(),
            max_matches,
            |searcher, found| {
                if let Some(limit) = max_bytes {
                    let upper = if regex {
                        estimate_format_upper_bound(&replacement, &found, searcher.len())
                    } else {
                        replacement.len()
                    };
                    if searcher
                        .len()
                        .saturating_sub(found.len())
                        .saturating_add(upper)
                        > limit
                    {
                        budget_error = Some(ReplaceBudgetError::OutputSizeLimit(limit));
                        return Err(Error::Search(format!(
                            "replace all exceeded {limit} byte output limit"
                        )));
                    }
                }
                let text = if regex {
                    searcher.doc.format_all(&replacement)?
                } else {
                    replacement.clone()
                };
                let delta = text.len() as isize - found.len() as isize;
                if let Some(limit) = max_bytes
                    && searcher
                        .len()
                        .checked_add_signed(delta)
                        .is_none_or(|next_len| next_len > limit)
                {
                    budget_error = Some(ReplaceBudgetError::OutputSizeLimit(limit));
                    return Err(Error::Search(format!(
                        "replace all exceeded {limit} byte output limit"
                    )));
                }
                let current = searcher.doc.parts();
                if !current.is_char_boundary(found.start) || !current.is_char_boundary(found.end) {
                    return Err(Error::SplitsCharacter(found));
                }
                edits.push(found.clone(), &text, current);
                searcher
                    .doc
                    .replace(found.clone(), &text, EditSource::User)
                    .map_err(Error::from)?;
                Ok(delta)
            },
        );
        if let Some(err) = budget_error {
            return Err(err);
        }
        if truncated && let Some(limit) = max_matches {
            return Err(ReplaceBudgetError::MatchLimit(limit));
        }
        if count == 0
            && let Some(error) = stopped
        {
            return Err(ReplaceBudgetError::Search(error));
        }
        let selection = (options.in_selection && count > 0).then(|| {
            let end = range.end as isize + self.len() as isize - old_len as isize;
            range.start..end as usize
        });
        Ok(ReplaceAll {
            count,
            edits: edits.edits,
            selection,
            stopped,
        })
    }

    /// Replace (`processReplace`, `:3185-3317`) from `selection`, the main one: the search from
    /// the selection start (up: its end) with the "current match" flags; when that match is the
    /// selection it is replaced as Replace All replaces one ([`Searcher::replace_all`]), the
    /// caret goes after the replacement, and unless `stop` (`replaceStopsWithoutFindingNext`)
    /// the next match is searched from the caret with the "next" flags. Both searches are
    /// `FirstIncremental` (`:3202`), so going up the second can find the replacement itself.
    /// `None` for an empty query (`:3189`); `Err` when the first search or the replacement
    /// fails, with nothing replaced.
    pub fn replace(
        &mut self,
        query: &str,
        replacement: &str,
        options: &Options,
        selection: Range<usize>,
        stop: bool,
    ) -> Result<Option<Replace>, Error> {
        let Some(query) = Query::new(query, options.mode) else {
            return Ok(None);
        };
        let options = Options {
            incremental: Incremental::First,
            ..options.clone()
        };
        let Some(found) =
            self.find_next_as(&query, &options, selection.clone(), Operation::ReplaceCheck)?
        else {
            return Ok(Some(Replace::NotFound));
        };
        if found.selection != selection {
            return Ok(Some(Replace::Selected(found)));
        }
        let replacement = replacement_text(replacement, options.mode);
        // `SCI_REPLACETARGETRE` formats the last match, the one just found (`:3237-3240`).
        let text = if options.mode == Mode::Regex {
            self.doc.format_all(&replacement)?
        } else {
            replacement
        };
        let target = found.target;
        let current = self.doc.parts();
        if !current.is_char_boundary(target.start) || !current.is_char_boundary(target.end) {
            return Err(Error::SplitsCharacter(target));
        }
        self.doc
            .replace(target.clone(), &text, EditSource::User)
            .map_err(Error::from)?;
        let caret = selection.start + text.len();
        let next = if stop {
            Next::Stopped
        } else {
            match self.find_next_as(&query, &options, caret..caret, Operation::ReplaceNext) {
                Ok(Some(found)) => Next::Found(found),
                Ok(None) => Next::NotFound,
                Err(error) => Next::Failed(error),
            }
        };
        Ok(Some(Replace::Replaced {
            edit: (target, text),
            caret,
            next,
        }))
    }

    /// The range `processAll` picks (`:3378-3410`): from the selection start down to the end, or
    /// from 0 up to the selection end; the whole document with Wrap around; the selection with
    /// In selection (for Count, Replace All and Mark All alike once `isEntire` is false).
    fn process_all_range(&self, options: &Options, selection: Range<usize>) -> Range<usize> {
        let len = self.len();
        if options.in_selection {
            selection
        } else if options.wrap {
            0..len
        } else {
            match options.direction {
                Direction::Up => 0..selection.end,
                Direction::Down => selection.start..len,
            }
        }
    }

    /// `processRange`'s loop (`:3593-3830`) over `range`: `process` handles each match and
    /// returns how much it changed the length of the text (the replace delta). An empty range
    /// processes nothing; a match ending past the range end is not processed and ends the loop,
    /// and so does a match ending exactly at it. The next search starts at the match end plus
    /// the delta, and the range end moves by the delta.
    fn process_range(
        &mut self,
        query: &Query,
        options: &Options,
        range: Range<usize>,
        process: impl FnMut(&mut Self, Range<usize>) -> Result<isize, Error>,
    ) -> (usize, Option<Error>) {
        let (processed, error, _) =
            self.process_range_limited(query, options, range, None, process);
        (processed, error)
    }

    fn process_range_limited(
        &mut self,
        query: &Query,
        options: &Options,
        range: Range<usize>,
        limit: Option<usize>,
        mut process: impl FnMut(&mut Self, Range<usize>) -> Result<isize, Error>,
    ) -> (usize, Option<Error>, bool) {
        let flags = flags(options, Operation::All);
        let (mut start, mut end) = (range.start as isize, range.end as isize);
        let mut processed = 0;
        // Notepad++ never leaves this loop when it returns to a state it was in. The range left
        // to search (`end - start`) shrinks on every step except a stall: a match ending at the
        // search start (a \K lookbehind). A stall leaves the text from the search start on as
        // it was and changes only the text after the run's lowest match start, so a state can
        // only come back within one run of stalls, and that text, the range and the match are
        // the state.
        let mut stall: Option<Stall> = None;
        let bases = Stall::draw_bases();
        if start == end {
            return (0, None, false);
        }
        loop {
            let found = match self.search_in_target(query, start, end, options, flags) {
                Ok(Some(found)) => found,
                Ok(None) => break,
                Err(error) => return (processed, Some(error), false),
            };
            let found_end = found.end as isize;
            if found_end > end {
                break;
            }
            if limit.is_some_and(|cap| processed >= cap) {
                return (processed, None, true);
            }
            debug_assert!(found_end >= start, "a match ends before the search start");
            let stalled = found_end == start;
            if stalled {
                let text = self.doc.parts();
                let run = match &mut stall {
                    Some(run) if found.start >= run.low => run,
                    _ => {
                        let growing = stall.as_ref().map_or(0, |run| run.growing);
                        stall.insert(Stall::new(
                            bases,
                            text,
                            found.start,
                            start as usize,
                            growing,
                        ))
                    }
                };
                if run.seen_before((start, end), found.clone()) {
                    break;
                }
                run.remove(text, found.start, start as usize);
            } else {
                stall = None;
            }
            let at = found.start;
            let delta = match process(self, found) {
                Ok(delta) => delta,
                Err(error) => return (processed, Some(error), false),
            };
            if let Some(run) = stall.as_mut().filter(|_| stalled) {
                let next = (found_end + delta) as usize;
                run.add(self.doc.parts(), at, next);
                if delta > 0 {
                    run.growing += 1;
                    if run.growing >= GROWING_STALLS {
                        processed += 1;
                        return (processed, Some(Error::GrowthLimit(processed)), false);
                    }
                }
            }
            processed += 1;
            if found_end == end {
                break;
            }
            start = found_end + delta;
            end += delta;
        }
        (processed, None, false)
    }

    fn view(&self) -> Find<'_> {
        Find {
            text: self.doc.parts(),
            search: &[],
            match_case: true,
            whole_word: false,
        }
    }

    fn search_in_target(
        &mut self,
        query: &Query,
        from: isize,
        to: isize,
        options: &Options,
        flags: FindFlags,
    ) -> Result<Option<Range<usize>>, Error> {
        match query {
            Query::Regex(pattern) => Ok(self.doc.find(pattern, from, to, flags)?),
            Query::Bytes(search) => {
                let find = Find {
                    text: self.doc.parts(),
                    search,
                    match_case: options.match_case,
                    whole_word: options.whole_word,
                };
                Ok(find
                    .run(from, to)
                    .map(|(position, length)| position as usize..(position + length) as usize))
            }
        }
    }
}

/// The replacement as Scintilla takes it: the typed text ends at its first NUL (`lstrlen`,
/// `:3526`), Extended converts it, and its `\0` cuts it again (`SCI_REPLACETARGET` and
/// `SCI_REPLACETARGETRE` get length −1, `ScintillaEditView.cpp:2944-2969`).
fn replacement_text(replacement: &str, mode: Mode) -> String {
    let replacement = replacement.split('\0').next().unwrap_or_default();
    let mut units: Vec<u16> = replacement.encode_utf16().collect();
    if mode == Mode::Extended {
        units = convert_extended(&units);
    }
    let replacement = String::from_utf16_lossy(&units);
    replacement
        .split('\0')
        .next()
        .unwrap_or_default()
        .to_owned()
}

/// `Searching::buildSearchFlags` (`FindReplaceDlg.h:124-129`) plus the operation's own flags.
fn flags(options: &Options, operation: Operation) -> FindFlags {
    let (empty_match, allow_empty_at_start) = match operation {
        Operation::FindNext => (EmptyMatch::All, false),
        Operation::ReplaceNext | Operation::All => (EmptyMatch::NotAfterMatch, false),
        Operation::ReplaceCheck => (EmptyMatch::All, true),
    };
    FindFlags {
        match_case: options.match_case,
        whole_word: options.whole_word,
        dot_matches_newline: options.dot_matches_newline,
        empty_match,
        allow_empty_at_start,
        skip_crlf_as_one: true,
    }
}

fn has_case_escape(replacement: &str) -> bool {
    let bytes = replacement.as_bytes();
    bytes
        .windows(2)
        .any(|pair| pair[0] == b'\\' && matches!(pair[1], b'u' | b'l' | b'U' | b'L'))
}

/// Conservative upper bound on Boost `format_all` output bytes so runaway `$0`/`$'`/`\0`
/// expansions abort before `format_all` allocates past `max_bytes`.
fn estimate_format_upper_bound(replacement: &str, found: &Range<usize>, doc_len: usize) -> usize {
    let bytes = replacement.as_bytes();
    let mult = if has_case_escape(replacement) { 4 } else { 1 };
    let match_bound = found.len().saturating_mul(mult);
    let prematch_bound = found.start.saturating_mul(mult);
    let postmatch_bound = doc_len.saturating_sub(found.end).saturating_mul(mult);
    let mut total = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => {
                let step = match bytes.get(i + 1) {
                    None => {
                        total = total.saturating_add(mult);
                        1
                    }
                    Some(b'\\') => {
                        total = total.saturating_add(mult);
                        2
                    }
                    Some(b'0'..=b'9') => {
                        total = total.saturating_add(match_bound);
                        2
                    }
                    Some(b'g') => {
                        total = total.saturating_add(match_bound);
                        if matches!(bytes.get(i + 2), Some(b'{' | b'<' | b'\'')) {
                            let close = match bytes[i + 2] {
                                b'{' => b'}',
                                b'<' => b'>',
                                _ => b'\'',
                            };
                            if let Some(rel) = bytes[i + 3..].iter().position(|&b| b == close) {
                                3 + rel + 1
                            } else {
                                2
                            }
                        } else {
                            2
                        }
                    }
                    Some(_) => {
                        total = total.saturating_add(4usize.saturating_mul(mult));
                        2
                    }
                };
                i += step;
            }
            b'$' => {
                let (bound, step) = estimate_dollar_token(
                    &bytes[i..],
                    mult,
                    match_bound,
                    prematch_bound,
                    postmatch_bound,
                );
                total = total.saturating_add(bound);
                i += step;
            }
            _ => {
                total = total.saturating_add(mult);
                i += 1;
            }
        }
    }
    total
}

fn estimate_dollar_token(
    tail: &[u8],
    mult: usize,
    match_bound: usize,
    prematch_bound: usize,
    postmatch_bound: usize,
) -> (usize, usize) {
    match tail.get(1) {
        Some(b'$') => (mult, 2),
        Some(b'`') => (prematch_bound, 2),
        Some(b'\'') => (postmatch_bound, 2),
        Some(b'&' | b'^') => (match_bound, 2),
        Some(b'+') => {
            if tail.get(2) == Some(&b'{')
                && let Some(end) = tail[3..].iter().position(|&b| b == b'}')
            {
                return (match_bound, 3 + end + 1);
            }
            (match_bound, 2)
        }
        Some(b'{') => {
            if let Some(end) = tail[2..].iter().position(|&b| b == b'}') {
                let name = &tail[2..2 + end];
                let clean = name.strip_prefix(b"^").unwrap_or(name);
                let bound = if clean == b"PREMATCH" {
                    prematch_bound
                } else if clean == b"POSTMATCH" {
                    postmatch_bound
                } else {
                    match_bound
                };
                return (bound, 2 + end + 1);
            }
            (match_bound, 2)
        }
        Some(b'0'..=b'9') => {
            let digits = tail[1..].iter().take_while(|b| b.is_ascii_digit()).count();
            (match_bound, 1 + digits)
        }
        Some(_) => {
            let rest = &tail[1..];
            for (verb, bound) in [
                (b"PREMATCH".as_slice(), prematch_bound),
                (b"POSTMATCH".as_slice(), postmatch_bound),
                (b"LAST_PAREN_MATCH".as_slice(), match_bound),
                (b"LAST_SUBMATCH_RESULT".as_slice(), match_bound),
                (b"MATCH".as_slice(), match_bound),
            ] {
                if rest.starts_with(verb) {
                    return (bound, 1 + verb.len());
                }
            }
            (mult, 1)
        }
        None => (mult, 1),
    }
}

#[cfg(test)]
mod tests {
    /// `folded` over the rows of each of Scintilla's tables: a symmetric range (A-Z), a singleton
    /// (the Kelvin sign), complex rows (ß, ẞ, İ, the ﬀ ligature, Cherokee small letters folding
    /// to the capitals) and characters without a fold.
    #[test]
    fn folded_folds_as_scintilla_does() {
        let fold = |text: &str| -> String {
            text.chars()
                .map(|c| super::folded(c).map_or_else(|| c.to_string(), str::to_string))
                .collect()
        };
        for (text, folded) in [
            ("AbC", "abc"),
            ("\u{212a}", "k"),
            ("Straße", "strasse"),
            ("\u{1e9e}", "ss"),
            ("\u{130}", "i\u{307}"),
            ("\u{fb00}", "ff"),
            ("\u{ab70}\u{13a0}", "\u{13a0}\u{13a0}"),
            ("1 + 1", "1 + 1"),
        ] {
            assert_eq!(fold(text), folded, "{text}");
        }
    }

    use super::{Composed, Stall};
    use std::time::{Duration, Instant};

    const N: usize = 1_000_000;

    /// Sets `text[at..at + with.len()]` to the ASCII `with` (same length), as the live text
    /// changes under an equal-length replacement.
    fn overwrite(text: &mut String, at: usize, with: &str) {
        text.replace_range(at..at + with.len(), with);
    }

    #[test]
    fn adjacent_replacements_compose_in_linear_time() {
        // a -> b over N a's: matches k..k+1 on the live text, each touching the last.
        let mut live = "a".repeat(N);
        let mut composed = Composed::default();
        let begun = Instant::now();
        for k in 0..N {
            composed.push(k..k + 1, "b", live.as_str().into());
            overwrite(&mut live, k, "b");
        }
        let took = begun.elapsed();
        assert!(
            took < Duration::from_secs(1),
            "{N} adjacent edits took {took:?}"
        );
        assert_eq!(composed.edits.len(), N);
        assert!(
            composed
                .edits
                .iter()
                .enumerate()
                .all(|(k, (range, with))| *range == (k..k + 1) && with == "b")
        );
    }

    #[test]
    fn overlapping_replacements_compose_in_linear_time() {
        // (?<=\Ka)a -> ba over N + 1 a's: matches k..k+2, each overlapping the last by one;
        // the live text ends as b repeated N times, then a.
        let mut live = "a".repeat(N + 1);
        let mut composed = Composed::default();
        let begun = Instant::now();
        for k in 0..N {
            composed.push(k..k + 2, "ba", live.as_str().into());
            overwrite(&mut live, k, "ba");
        }
        let took = begun.elapsed();
        assert!(
            took < Duration::from_secs(1),
            "{N} overlapping edits took {took:?}"
        );
        assert_eq!(composed.edits, vec![(0..N + 1, live.clone())]);
        assert_eq!(live, format!("{}a", "b".repeat(N)));
    }

    #[test]
    fn bases_are_drawn_at_random_for_each_run() {
        // The collision bound holds only for bases drawn at random, independently, per run.
        let (one, two) = (Stall::draw_bases(), Stall::draw_bases());
        assert_ne!(one, two);
        assert_ne!(one[0], one[1]);
        for base in one.into_iter().chain(two) {
            assert!((2..Stall::P).contains(&base), "{base}");
        }
    }

    #[test]
    fn a_state_needs_both_hashes_to_match() {
        // Region "a" recorded; then region "b" with the same range and match and a forged first
        // hash equal to a's: the second hash differs, so not a repeat. The same bytes again
        // are one.
        const BASES: [u64; 2] = [1_000_003, 0x1F35_A7BD_9C4E_2D61];
        let mut run = Stall::new(BASES, "a".into(), 0, 1, 0);
        assert!(!run.seen_before((1, 2), 0..1));
        run.remove("a".into(), 0, 1);
        run.add("b".into(), 0, 1);
        let real = run.hash;
        run.hash[0] = Stall::sum(BASES, "a".into(), 0, 0..1)[0];
        assert_ne!(run.hash[1], Stall::sum(BASES, "a".into(), 0, 0..1)[1]);
        assert!(!run.seen_before((1, 2), 0..1), "one hash forged to collide");
        run.hash = real;
        run.remove("b".into(), 0, 1);
        run.add("a".into(), 0, 1);
        assert!(run.seen_before((1, 2), 0..1), "the same bytes");
    }

    #[test]
    fn deletions_keep_their_order() {
        // a -> "" over aaa: each match is 0..1 on the live text, right after the last deletion.
        let mut composed = Composed::default();
        for live in ["aaa", "aa", "a"] {
            composed.push(0..1, "", live.into());
        }
        let expected: Vec<_> = (0..3).map(|k| (k..k + 1, String::new())).collect();
        assert_eq!(composed.edits, expected);
    }

    #[test]
    fn replace_up_to_aborts_before_expanding_huge_captures() {
        let doc = "a".repeat(2_000);
        let options = super::Options {
            mode: super::Mode::Regex,
            ..super::Options::default()
        };
        for (pattern, rep) in [(".*", "$0$0$0"), ("^.", "$'$'$'")] {
            let mut searcher = super::Searcher::new(&doc);
            let err = searcher
                .replace_up_to(pattern, rep, &options, 0..0, 100, 3_500)
                .expect_err("expected pre-flight capture budget rejection");
            assert!(matches!(
                err,
                super::ReplaceBudgetError::OutputSizeLimit(3_500)
            ));
        }
    }
}
