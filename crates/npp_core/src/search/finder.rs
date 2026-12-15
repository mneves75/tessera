//! The search results panel's text (SRCH-FINDER-1): one search's block as Notepad++ v8.9.9's
//! `Finder` writes it (`ScintillaComponent/FindReplaceDlg.cpp:5735-5966`, the Find All branch
//! of `processRange`, `:3602-3649`), with the segments its `searchResult` lexer paints
//! (`lexilla/lexers/LexSearchResult.cxx:58-107`). Each new search's block goes in front of the
//! panel's earlier text (`beginNewFilesSearch` puts the caret at 0, `:6106-6124`).

use std::ops::Range;

use super::{Direction, Mode, Options};

/// `SC_SEARCHRESULT_LINEBUFFERMAXLENGTH` (`scintilla/include/Scintilla.h:1358`).
const LINE_BUFFER: usize = 2048;

/// What the block's header says about the search.
#[derive(Clone, Copy, Debug)]
pub struct Summary<'a> {
    /// The text typed in Find what, as typed.
    pub query: &'a str,
    pub options: &'a Options,
    /// The search ran on a selection, not on whole documents.
    pub selection: bool,
    /// Find in these search results with Line Filter Mode.
    pub line_filter: bool,
    /// How many documents (or selections) were searched.
    pub searched: usize,
    /// The locale's digit group separator for the header's counts, "" for none.
    pub grouping: &'a str,
}

/// One searched document: its name as the title shows it, its view text, and its hits in view
/// byte offsets, in document order.
#[derive(Clone, Copy, Debug)]
pub struct FileHits<'a> {
    pub name: &'a str,
    pub view: &'a str,
    pub hits: &'a [Range<usize>],
}

/// One hit-bearing line of a searched document, capped at `LINE_BUFFER - 3` bytes (`add_file`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HitLine {
    pub number: usize,
    pub start: usize,
    pub bytes: Vec<u8>,
}

impl HitLine {
    fn slice(number: usize, start: usize, line: &[u8]) -> Self {
        // The read (`:3614-3632`, `getGenericText`, `ScintillaEditView.cpp:2754-2778`): at most
        // 2044 bytes when capped, matching `add_file`.
        let mut read = line.len();
        if read > LINE_BUFFER - 3 {
            read = LINE_BUFFER - 4;
        }
        Self {
            number,
            start,
            bytes: line[..read].to_vec(),
        }
    }
}

/// The hit-bearing lines of a searched document, retained instead of its whole view
/// (`find_in_files:every-view-retained-without-aggregate-bound`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HitLines {
    pub total_lines: usize,
    pub lines: Vec<HitLine>,
}

impl HitLines {
    /// Extracts only the lines named by `hits` in a single pass over `view`, cutting lines by
    /// Scintilla's default line ends (`CR LF`, `CR`, `LF`).
    pub fn extract(view: &str, hits: &[Range<usize>]) -> Self {
        if hits.is_empty() {
            return Self {
                total_lines: 0,
                lines: Vec::new(),
            };
        }
        let mut starts: Vec<usize> = hits.iter().map(|hit| hit.start).collect();
        starts.sort_unstable();
        starts.dedup();
        let bytes = view.as_bytes();
        let mut lines = Vec::new();
        let (mut start, mut i, mut number, mut next) = (0, 0, 1, 0);
        while i < bytes.len() {
            let end = i;
            if bytes[i] == b'\r' {
                i += if bytes.get(i + 1) == Some(&b'\n') {
                    2
                } else {
                    1
                };
            } else if bytes[i] == b'\n' {
                i += 1;
            } else {
                i += 1;
                continue;
            }
            if next < starts.len() && starts[next] < i {
                lines.push(HitLine::slice(number, start, &bytes[start..end]));
                while next < starts.len() && starts[next] < i {
                    next += 1;
                }
            }
            start = i;
            number += 1;
        }
        if next < starts.len() {
            lines.push(HitLine::slice(number, start, &bytes[start..]));
        }
        Self {
            total_lines: number,
            lines,
        }
    }
}

/// The text backing a searched document: either its full view or only its extracted hit lines.
#[derive(Clone, Copy, Debug)]
pub enum FileSource<'a> {
    View(&'a str),
    Lines(&'a HitLines),
}

/// One searched document for [`finder_block_with`].
#[derive(Clone, Copy, Debug)]
pub struct FileResult<'a> {
    pub name: &'a str,
    pub source: FileSource<'a>,
    pub hits: &'a [Range<usize>],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Search,
    File,
    /// A found line, with its 1-based line number.
    Hit(usize),
}

/// One line of the block, in order: the lexer's marking for that line (`SearchResultMarkingLine`,
/// segments in the line's UTF-8 bytes, which may run past the line) and the hits it opens
/// (`FoundInfo`, view byte ranges).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub kind: Kind,
    pub segments: Vec<(usize, usize)>,
    pub hits: Vec<Range<usize>>,
}

/// The `searchResult` lexer's styles (`SCE_SEARCHRESULT_*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Default,
    SearchHeader,
    FileHeader,
    LineNumber,
    Hit,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub text: String,
    pub lines: Vec<Line>,
}

/// The block one search writes. Documents without hits get no title and are not counted as
/// found. With `one_entry_per_line` (`showOnlyOneEntryPerFoundLine`, on by default,
/// `Parameters.h:744`), a further hit on the same line adds a segment to that line's entry.
pub fn finder_block(summary: &Summary, files: &[FileHits], one_entry_per_line: bool) -> Block {
    let results: Vec<FileResult> = files
        .iter()
        .map(|file| FileResult {
            name: file.name,
            source: FileSource::View(file.view),
            hits: file.hits,
        })
        .collect();
    finder_block_with(summary, &results, one_entry_per_line)
}

/// [`finder_block`] for callers holding either full views or pre-extracted [`HitLines`].
pub fn finder_block_with(
    summary: &Summary,
    files: &[FileResult],
    one_entry_per_line: bool,
) -> Block {
    let mut lines = vec![Line::header(Kind::Search)];
    let mut body = String::new();
    let (mut count, mut found_files) = (0, 0);
    for file in files.iter().filter(|file| !file.hits.is_empty()) {
        let file_name: String = file
            .name
            .chars()
            .filter(|&c| c != '\r' && c != '\n')
            .collect();
        body.push_str(&format!(
            "  {file_name} {}\r\n",
            hits_string(file.hits.len())
        ));
        lines.push(Line::header(Kind::File));
        match file.source {
            FileSource::View(view) => {
                let extracted = HitLines::extract(view, file.hits);
                add_file(
                    &mut body,
                    &mut lines,
                    &extracted,
                    file.hits,
                    one_entry_per_line,
                );
            }
            FileSource::Lines(extracted) => {
                add_file(
                    &mut body,
                    &mut lines,
                    extracted,
                    file.hits,
                    one_entry_per_line,
                );
            }
        }
        count += file.hits.len();
        found_files += 1;
    }
    let name: String = summary
        .query
        .chars()
        .filter(|&c| c != '\r' && c != '\n')
        .collect();
    let text = format!(
        "Search \"{name}\" {}\r\n{body}",
        search_info(summary, count, found_files)
    );
    Block { text, lines }
}

impl Line {
    fn header(kind: Kind) -> Self {
        Line {
            kind,
            segments: Vec::new(),
            hits: Vec::new(),
        }
    }
}

/// `getHitsString` (`:5735-5759`): no digit grouping.
fn hits_string(count: usize) -> String {
    if count == 1 {
        "(1 hit)".into()
    } else {
        format!("({count} hits)")
    }
}

/// `addSearchResultInfo` (`:5809-5885`).
fn search_info(summary: &Summary, count: usize, found: usize) -> String {
    let group = |n: usize| super::status::commafy(n, summary.grouping);
    let hits = if count == 1 { "hit" } else { "hits" };
    let scope = if summary.selection {
        "selection"
    } else {
        "file"
    };
    let plural = if found == 1 { "" } else { "s" };
    let options = summary.options;
    let mut mode = String::from(match options.mode {
        Mode::Normal => "Normal",
        Mode::Extended => "Extended",
        Mode::Regex => "RegEx",
    });
    if options.mode == Mode::Regex && options.dot_matches_newline {
        mode.push('.');
    }
    let flags: Vec<&str> = [(options.match_case, "Case"), (options.whole_word, "Word")]
        .into_iter()
        .filter_map(|(on, name)| on.then_some(name))
        .collect();
    if !flags.is_empty() {
        mode.push_str(": ");
        mode.push_str(&flags.join("/"));
    }
    let mut info = format!(
        "({} {hits} in {} {scope}{plural} of {} searched) [{mode}]",
        group(count),
        group(found),
        group(summary.searched)
    );
    if summary.line_filter {
        info.push_str(" - Line Filter Mode: only display the filtered results");
    }
    info
}

/// `nbDigitsFromNbLines` (`MISC/Common/Common.cpp:1549-1569`): 1 to 7 digits, then one per
/// further power of ten.
fn digits(lines: usize) -> usize {
    lines.max(1).to_string().len()
}

/// Preserve the original conversion for clipped UTF-8, partial characters,
/// end-of-line and multiline hits (FindReplaceDlg.cpp:3614-3632,
/// ScintillaEditView.cpp:2754-2778, Common.h:71, Common.cpp:502-510,554-600).
fn converted_segment(
    part: &[u8],
    line: &str,
    units: &[u16],
    prefix: usize,
    range: Range<usize>,
) -> (usize, usize) {
    let (mut first, mut second) = (range.start, range.end);
    if first < part.len() && second <= part.len() {
        let wide_len = units.len() - prefix - 2; // ASCII prefix and CRLF
        first = String::from_utf8_lossy(&part[..first])
            .encode_utf16()
            .count();
        second = String::from_utf8_lossy(&part[..second])
            .encode_utf16()
            .count();
        if first >= wide_len || second > wide_len {
            (first, second) = (0, 0);
        }
    }
    first += prefix;
    second += prefix;
    if first < units.len() && second < units.len() {
        first = String::from_utf16_lossy(&units[..first]).len();
        second = String::from_utf16_lossy(&units[..second]).len();
        if first >= line.len() || second > line.len() {
            return (0, 0);
        }
    }
    (first, second)
}

fn add_file(
    body: &mut String,
    lines: &mut Vec<Line>,
    hit_lines: &HitLines,
    hits: &[Range<usize>],
    one_entry_per_line: bool,
) {
    let width = digits(hit_lines.total_lines);
    let mut hits = hits.iter().peekable();
    while let Some(hit) = hits.peek() {
        let index = hit_lines
            .lines
            .partition_point(|line| line.start <= hit.start)
            - 1;
        let HitLine {
            number,
            start,
            bytes,
        } = &hit_lines.lines[index];
        let next = hit_lines.lines.get(index + 1);
        // Finder::foundLine (:5887-5966) formats the same text for every hit on this line.
        let prefix = format!("\tLine {number:width$}: ");
        let content = String::from_utf8_lossy(bytes);
        let line = format!("{prefix}{content}\r\n");
        let mut wide = None;
        let mut repeated = false;
        while let Some(hit) =
            hits.next_if(|h| h.start >= *start && next.is_none_or(|n| h.start < n.start))
        {
            let range = hit.start - start..hit.end - start;
            // Whole UTF-8 characters round-trip unchanged. The prefix is ASCII.
            let offsets = if matches!(content, std::borrow::Cow::Borrowed(_))
                && range.start < bytes.len()
                && content.get(range.clone()).is_some()
            {
                (prefix.len() + range.start, prefix.len() + range.end)
            } else {
                let units = wide.get_or_insert_with(|| line.encode_utf16().collect::<Vec<_>>());
                converted_segment(bytes, &line, units, prefix.len(), range)
            };
            if repeated && (line.len() < LINE_BUFFER || offsets.1 < LINE_BUFFER) {
                let last = lines.last_mut().expect("a hit line came before");
                last.segments.push(offsets);
                last.hits.push(hit.clone());
                continue;
            }
            repeated = one_entry_per_line;
            if line.len() >= LINE_BUFFER {
                let cut = line.floor_char_boundary(LINE_BUFFER - " ...\r\n".len() - 1);
                body.push_str(&line[..cut]);
                body.push_str(" ...\r\n");
            } else {
                body.push_str(&line);
            }
            lines.push(Line {
                kind: Kind::Hit(*number),
                segments: vec![offsets],
                hits: vec![hit.clone()],
            });
        }
    }
}

/// Where the panel's caret is: a line of the panel, a byte column in it, and whether
/// something is selected (`SCI_GETCURRENTPOS`, `SCI_GETSELECTIONSTART`/`END`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cursor {
    pub line: usize,
    pub column: usize,
    pub selection: bool,
}

/// Where the caret stands among a found line's segments (`CurrentPosInLineInfo`,
/// `FindReplaceDlg.h`), with the 1-based occurrence it refers to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InLine {
    InFront,
    Between(usize),
    Inside(usize),
    Behind(usize),
}

impl Block {
    /// The panel's text with `older` after this block: each new search goes in front
    /// (`beginNewFilesSearch`, `:6106-6124`).
    pub fn append(&mut self, older: Block) {
        self.text.push_str(&older.text);
        self.lines.extend(older.lines);
    }

    /// A line's length without its CR LF (`SCI_GETLINEENDPOSITION` minus the line start).
    pub fn line_len(&self, line: usize) -> usize {
        self.text.split("\r\n").nth(line).map_or(0, str::len)
    }

    fn is_header(&self, line: usize) -> bool {
        self.lines
            .get(line)
            .is_some_and(|line| !matches!(line.kind, Kind::Hit(_)))
    }

    /// The first and last line of the search `line` belongs to (`SCI_GETFOLDPARENT` up to the
    /// search header, `SCI_GETLASTCHILD`).
    fn search_of(&self, line: usize) -> (usize, usize) {
        let min = (0..=line)
            .rev()
            .find(|&at| self.lines[at].kind == Kind::Search)
            .unwrap_or(0);
        let max = (line + 1..self.lines.len())
            .find(|&at| self.lines[at].kind == Kind::Search)
            .map_or(self.lines.len() - 1, |next| next - 1);
        (min, max)
    }

    /// Enter on a line (`Finder::gotoFoundLine(0)`, `:640-685`): the index of the occurrence
    /// whose segment holds `column`, ends included, else the first. None on a title, the search
    /// header or past the text, which open nothing.
    pub fn hit_at(&self, line: usize, column: usize) -> Option<usize> {
        let marking = self.lines.get(line)?;
        if !matches!(marking.kind, Kind::Hit(_)) || marking.hits.is_empty() {
            return None;
        }
        let index = marking
            .segments
            .iter()
            .position(|&(first, second)| first <= column && column <= second)
            .unwrap_or(0);
        Some(if index >= marking.hits.len() {
            0
        } else {
            index
        })
    }

    /// `getCurrentPosInLineInfo` (`:815-879`).
    fn in_line(&self, line: usize, column: usize, selection: bool) -> InLine {
        let segments = &self.lines[line].segments;
        let mut last_end = 0;
        for (index, &(first, second)) in segments.iter().enumerate() {
            let count = index + 1;
            if last_end <= column && column < first {
                return if count == 1 {
                    InLine::InFront
                } else {
                    InLine::Between(count - 1)
                };
            }
            if first <= column && column <= second {
                return if column == first && !selection {
                    InLine::Between(count - 1)
                } else if column == second && !selection {
                    InLine::Between(count)
                } else {
                    InLine::Inside(count)
                };
            }
            if second < column && segments.len() == count {
                return InLine::Behind(count);
            }
            last_end = second;
        }
        InLine::InFront
    }

    /// `anchorWithNoHeaderLines` (`:881-901`): the first found line from `line` in `direction`,
    /// wrapping inside the search, stopping where it began.
    fn anchor(&self, line: isize, init: usize, (min, max): (usize, usize), down: bool) -> usize {
        let (min, max) = (min as isize, max as isize);
        let mut line = line;
        if line > max && down {
            line = min;
        }
        while line < 0 || self.is_header(line as usize) {
            line += if down { 1 } else { -1 };
            if line > max {
                line = min;
            } else if line < min {
                line = max;
            }
            if line == init as isize {
                break;
            }
        }
        line as usize
    }

    /// Next and Previous Search Result (`Finder::gotoNextFoundResult`, `:903-1085`): from the
    /// caret, the found line and the 0-based occurrence in it to open, inside the caret's own
    /// search and wrapping there. None when the panel has nothing to go to.
    pub fn next_result(&self, cursor: Cursor, direction: Direction) -> Option<(usize, usize)> {
        let down = direction == Direction::Down;
        if self.lines.len() <= 1 || cursor.line >= self.lines.len() {
            return None;
        }
        let init = cursor.line;
        let search = self.search_of(init);
        let (min, max) = search;
        let mut line = init;
        let (mut column, mut selection) = (cursor.column, cursor.selection);
        while self.is_header(line) {
            line = if down {
                if line >= max { min } else { line + 1 }
            } else if line <= min {
                max
            } else {
                line - 1
            };
            if line == init {
                break;
            }
        }
        if line != init {
            column = if down { 0 } else { self.line_len(line) };
            selection = false;
        }
        if self.is_header(line) {
            return None;
        }
        let count = |line: usize| self.lines[line].segments.len();
        let (line, occurrence) = match (down, self.in_line(line, column, selection)) {
            (true, InLine::InFront) => {
                let first = *self.lines[line].segments.first()?;
                if first.1 < LINE_BUFFER {
                    (line, 1)
                } else {
                    (self.anchor(line as isize + 1, init, search, true), 1)
                }
            }
            (true, InLine::Between(n) | InLine::Inside(n)) => {
                if n + 1 > count(line) {
                    (self.anchor(line as isize + 1, init, search, true), 1)
                } else {
                    (line, n + 1)
                }
            }
            (true, InLine::Behind(_)) => (self.anchor(line as isize + 1, init, search, true), 1),
            (false, InLine::InFront) | (false, InLine::Inside(1)) => {
                if line == 0 {
                    return None;
                }
                let line = self.anchor(line as isize - 1, init, search, false);
                (line, count(line))
            }
            (false, InLine::Inside(n)) => (line, n - 1),
            (false, InLine::Between(n) | InLine::Behind(n)) => (line, n),
        };
        // `gotoFoundLine(n)`: an occurrence past the line's hits opens its first.
        let hits = self.lines.get(line)?.hits.len();
        if hits == 0 {
            return None;
        }
        let index = occurrence.saturating_sub(1);
        Some((line, if index >= hits { 0 } else { index }))
    }

    /// The lexer's styles over `text`, as contiguous runs covering every byte
    /// (`ColouriseSearchResultLine`): a line starting with a space is a file title, with a tab
    /// a found line, anything else the search header. A found line is default up to its first
    /// digit, a line number up to its ':', then each segment [first, second) a hit where it
    /// starts inside the line (running to the line's end if it ends past it), the rest default.
    pub fn styles(&self) -> Vec<(Range<usize>, Style)> {
        let mut runs: Vec<(Range<usize>, Style)> = Vec::new();
        let text = self.text.as_str();
        let mut push = |range: Range<usize>, style: Style| {
            if range.is_empty() {
                return;
            }
            match runs.last_mut() {
                // Runs merge within a line, never across one.
                Some((last, last_style))
                    if *last_style == style
                        && last.end == range.start
                        && !text[..range.start].ends_with('\n') =>
                {
                    last.end = range.end;
                }
                _ => runs.push((range, style)),
            }
        };
        let mut at = 0;
        for (line, marking) in self.text.split_inclusive('\n').zip(&self.lines) {
            let bytes = line.as_bytes();
            let end = line.len();
            match bytes[0] {
                b' ' => push(at..at + end, Style::FileHeader),
                b'\t' => {
                    // `ColourTo(pos, style)` paints from the segment's start through `pos`, and
                    // does nothing for a `pos` before it.
                    let mut from = 0;
                    let mut colour = |to: usize, style: Style, from: &mut usize| {
                        let to = to.min(end);
                        if to > *from {
                            push(at + *from..at + to, style);
                            *from = to;
                        }
                    };
                    let number = bytes.iter().position(u8::is_ascii_digit).unwrap_or(end);
                    colour(number, Style::Default, &mut from);
                    let colon =
                        number + bytes[number..].iter().position(|&b| b == b':').unwrap_or(0);
                    colour(colon, Style::LineNumber, &mut from);
                    let mut rest = Style::Default;
                    for &(first, second) in &marking.segments {
                        if first <= end {
                            colour(first, Style::Default, &mut from);
                            if second <= end {
                                colour(second, Style::Hit, &mut from);
                            } else {
                                rest = Style::Hit;
                            }
                        }
                    }
                    colour(end, rest, &mut from);
                }
                _ => push(at..at + end, Style::SearchHeader),
            }
            at += end;
        }
        runs
    }
}

#[cfg(test)]
mod regression_tests {
    use super::*;

    proptest::proptest! {
        #[test]
        fn grouped_offsets_match_the_utf16_round_trip(
            text in "[aé中😀]{1,100}",
            positions in proptest::collection::vec((0usize..400, 0usize..400), 1..40)
        ) {
            let mut hits: Vec<_> = positions.into_iter().map(|(a,b)| {
                let start = a % (text.len() + 1);
                start..start + b % (text.len() + 1 - start)
            }).collect();
            hits.sort_by_key(|range| range.start);
            let extracted = HitLines::extract(&text, &hits);
            let prefix = "\tLine 1: ";
            let expected = format!("{prefix}{text}\r\n");
            let segments: Vec<_> = hits.iter().map(|hit| {
                // Independent reference for the original two conversions.
                let to_wide = |pos| String::from_utf8_lossy(&text.as_bytes()[..pos]).encode_utf16().count();
                let mut positions = [hit.start, hit.end];
                if hit.start < text.len() {
                    positions = positions.map(to_wide);
                    let len = text.encode_utf16().count();
                    if positions[0] >= len || positions[1] > len {
                        positions = [0, 0];
                    }
                }
                let units: Vec<_> = expected.encode_utf16().collect();
                positions = positions.map(|pos| prefix.len() + pos);
                if positions.iter().all(|&pos| pos < units.len()) {
                    positions = positions.map(|pos| String::from_utf16_lossy(&units[..pos]).len());
                    if positions[0] >= expected.len() || positions[1] > expected.len() {
                        positions = [0, 0];
                    }
                }
                (positions[0], positions[1])
            }).collect();
            for group in [false, true] {
                let mut body = String::new();
                let mut lines = Vec::new();
                add_file(&mut body, &mut lines, &extracted, &hits, group);
                assert_eq!(body, expected.repeat(if group { 1 } else { hits.len() }));
                assert!(lines.iter().flat_map(|l| &l.hits).eq(&hits));
                assert!(lines.iter().flat_map(|l| &l.segments).eq(&segments));
            }
        }
    }

    #[test]
    fn newline_in_filename_is_sanitized_so_lines_stay_aligned() {
        let options = Options::default();
        let summary = Summary {
            query: "hit",
            options: &options,
            selection: false,
            line_filter: false,
            searched: 1,
            grouping: "",
        };
        let file = FileHits {
            name: "/tmp/bad\nname\r.txt",
            view: "first hit\nsecond hit\n",
            hits: &[6..9, 17..20],
        };
        let block = finder_block(&summary, &[file], true);
        let text_lines: Vec<&str> = block.text.split_inclusive('\n').collect();
        assert_eq!(
            text_lines.len(),
            block.lines.len(),
            "text lines and metadata lines must match 1:1: {:?}",
            block.text
        );
        assert_eq!(block.lines[1].kind, Kind::File);
        assert_eq!(block.lines[2].kind, Kind::Hit(1));
        assert_eq!(block.lines[3].kind, Kind::Hit(2));
        let styles = block.styles();
        assert_eq!(styles.last().map(|(r, _)| r.end), Some(block.text.len()));
    }
}
