//! Tag matching (03-editing, EDIT-TAG-1): `XmlMatchedTagsHighlighter`
//! (`PowerEditor/src/ScintillaComponent/xmlMatchedTagsHighlighter.cpp`), ported function by
//! function on a document's bytes and the hypertext lexer's style of each ([`Styled`]).
//! Positions follow the original's `intptr_t` arithmetic, so `-1` and the unchecked edges behave
//! as Notepad++'s do.

use std::ops::Range;

use crate::brace::Styled;
use crate::formats::langs::LangType;

// `SciLexer.h`: the hypertext lexer's styles the search skips.
const SCE_H_DOUBLESTRING: u8 = 6;
const SCE_H_SINGLESTRING: u8 = 7;
const SCE_H_COMMENT: u8 = 9;
const SCE_H_CDATA: u8 = 17;

/// What `tagMatch` paints: indicator 27 (`SCE_UNIVERSAL_TAGMATCH`) on `tags`, indicator 26
/// (`SCE_UNIVERSAL_TAGATTR`) on `attributes`.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Lit {
    pub tags: Vec<Range<usize>>,
    pub attributes: Vec<Range<usize>>,
}

/// The languages `tagMatch` works in (`xmlMatchedTagsHighlighter.cpp:601`) and whether its
/// searches match case: XML, and HTML in a `.xhtml` file (`:575`). None for any other.
pub fn matches_case(lang: LangType, file_name: &str) -> Option<bool> {
    match lang {
        LangType::Xml => Some(true),
        LangType::Html => Some(
            std::path::Path::new(file_name)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("xhtml")),
        ),
        LangType::Php | LangType::Asp | LangType::Jsp => Some(false),
        _ => None,
    }
}

/// `tagMatch(doHiliteAttr)` (`xmlMatchedTagsHighlighter.cpp:592-680`) with the caret at `caret`,
/// in `lang` (one [`matches_case`] takes). Nothing in a PHP, ASP or JSP code block (`:605-621`).
/// The indent guide highlight (`:661-674`) is Zed's own active indent guide.
pub fn tag_match(
    doc: &impl Styled,
    caret: usize,
    lang: LangType,
    match_case: bool,
    attributes: bool,
) -> Lit {
    let m = Matcher { doc, match_case };
    let caret = caret as isize;
    if matches!(lang, LangType::Php | LangType::Asp | LangType::Jsp) {
        let (begin, end) = if lang == LangType::Php {
            ("<?", "?>")
        } else {
            ("<%", "%>")
        };
        // `+ 1` for a caret between `<` and `?` (`:610`).
        let start_found = m.find_text(&m.needle(begin.as_bytes()), caret + 1, 0);
        let end_found = m.find_text(&m.needle(end.as_bytes()), caret + 1, 0);
        if start_found.success && (!end_found.success || end_found.start <= start_found.end) {
            return Lit::default();
        }
    }
    let mut lit = Lit::default();
    let Some(tags) = m.matched_tags_pos(caret) else {
        return lit;
    };
    let fill = |ranges: &mut Vec<Range<usize>>, start: isize, end: isize| {
        if start >= 0 && end > start {
            ranges.push(start as usize..end as usize);
        }
    };
    let mut tail = 2;
    if tags.close_start != -1 && tags.close_end != -1 {
        fill(&mut lit.tags, tags.close_start, tags.close_end);
        tail = 1;
    }
    fill(&mut lit.tags, tags.open_start, tags.name_end);
    fill(&mut lit.tags, tags.open_end - tail, tags.open_end);
    if attributes {
        for (start, end) in m.attributes_pos(tags.name_end, tags.open_end - tail) {
            fill(&mut lit.attributes, start, end);
        }
    }
    lit
}

/// `XmlMatchedTagsPos` (`xmlMatchedTagsHighlighter.h:38-46`).
#[derive(Debug, Default)]
struct TagsPos {
    open_start: isize,
    name_end: isize,
    open_end: isize,
    close_start: isize,
    close_end: isize,
}

/// `FindResult`: `start` and `end` stay 0 when nothing is found.
#[derive(Clone, Copy, Debug, Default)]
struct Found {
    start: isize,
    end: isize,
    success: bool,
}

/// `isWhitespace` (`xmlMatchedTagsHighlighter.h:51`).
fn is_whitespace(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\r' | b'\n')
}

fn in_string_or_comment(style: u8) -> bool {
    matches!(
        style,
        SCE_H_DOUBLESTRING | SCE_H_SINGLESTRING | SCE_H_COMMENT
    )
}

/// A search text, with its case folding when the search ignores case: Scintilla folds it once
/// per search (`Document.cxx:2428-2431`), not at every position it tries.
struct Needle {
    bytes: Vec<u8>,
    folded: Vec<char>,
}

/// Scintilla's fold of `bytes` as one character's lower case (`Document.cxx:2453-2466`), read as
/// `String::from_utf8_lossy` would, without allocating.
fn fold(bytes: &[u8], mut each: impl FnMut(char) -> bool) -> bool {
    for chunk in bytes.utf8_chunks() {
        for c in chunk.valid().chars() {
            if !c.to_lowercase().all(&mut each) {
                return false;
            }
        }
        if !chunk.invalid().is_empty() && !each(char::REPLACEMENT_CHARACTER) {
            return false;
        }
    }
    true
}

struct Matcher<'a, D> {
    doc: &'a D,
    match_case: bool,
}

impl<D: Styled> Matcher<'_, D> {
    fn len(&self) -> isize {
        self.doc.len() as isize
    }

    /// `SCI_GETCHARAT`: 0 outside the document.
    fn char_at(&self, at: isize) -> u8 {
        if at < 0 || at >= self.len() {
            0
        } else {
            self.doc.byte(at as usize)
        }
    }

    /// `SCI_GETSTYLEAT`: 0 outside the document.
    fn style_at(&self, at: isize) -> u8 {
        if at < 0 || at >= self.len() {
            0
        } else {
            self.doc.style(at as usize)
        }
    }

    /// `text` as a search text for this matcher.
    fn needle(&self, text: &[u8]) -> Needle {
        let mut folded = Vec::new();
        if !self.match_case {
            fold(text, |c| {
                folded.push(c);
                true
            });
        }
        Needle {
            bytes: text.to_vec(),
            folded,
        }
    }

    /// The length of `needle` matched at `at`, case folded unless `match_case` (Scintilla folds
    /// ASCII by `MakeLowerCase` and other characters by their lower case, `Document.cxx:2428-2485`),
    /// stopping at the first character that differs.
    fn matches_at(&self, needle: &Needle, at: isize, limit: isize) -> Option<isize> {
        if self.match_case {
            let text = &needle.bytes;
            let end = at + text.len() as isize;
            return (end <= limit
                && text
                    .iter()
                    .enumerate()
                    .all(|(i, &c)| self.char_at(at + i as isize) == c))
            .then_some(text.len() as isize);
        }
        let wanted = &needle.folded;
        let mut seen = 0;
        let mut position = at;
        while seen < wanted.len() {
            let lead = self.char_at(position);
            let width = match lead {
                0x00..=0x7F => 1,
                0xC0..=0xDF => 2,
                0xE0..=0xEF => 3,
                0xF0..=0xF7 => 4,
                _ => 1,
            };
            if position + width > limit {
                return None;
            }
            let mut bytes = [0; 4];
            for (i, byte) in bytes[..width as usize].iter_mut().enumerate() {
                *byte = self.char_at(position + i as isize);
            }
            let same = fold(&bytes[..width as usize], |c| {
                let same = wanted.get(seen) == Some(&c);
                seen += 1;
                same
            });
            if !same {
                return None;
            }
            position += width;
        }
        Some(position - at)
    }

    fn find_byte(&self, byte: u8, start: isize, end: isize) -> Found {
        let clamp = |at: isize| at.clamp(0, self.len());
        let (start, end) = (clamp(start), clamp(end));
        let low = start.min(end);
        let limit = start.max(end);
        if start <= end {
            for at in low..limit {
                if self.doc.byte(at as usize) == byte {
                    return Found {
                        start: at,
                        end: at + 1,
                        success: true,
                    };
                }
            }
        } else {
            for at in (low..limit).rev() {
                if self.doc.byte(at as usize) == byte {
                    return Found {
                        start: at,
                        end: at + 1,
                        success: true,
                    };
                }
            }
        }
        Found::default()
    }

    /// `findText` over `SCI_FINDTEXTFULL` (`:565-590`, `Document::FindText`, `Document.cxx:
    /// 2352-2427`): the first match within `start..end` when `start <= end`, else the last
    /// match within `end..start`; the range is clamped to the document.
    fn find_text(&self, needle: &Needle, start: isize, end: isize) -> Found {
        let clamp = |at: isize| at.clamp(0, self.len());
        let (start, end) = (clamp(start), clamp(end));
        let limit = start.max(end);
        let low = start.min(end);
        let found = |at: isize, length: isize| Found {
            start: at,
            end: at + length,
            success: true,
        };
        let first_tag_byte = needle
            .bytes
            .first()
            .copied()
            .filter(|&b| matches!(b, b'<' | b'>'));
        if start <= end {
            for at in low..limit {
                if first_tag_byte.is_some_and(|b| self.doc.byte(at as usize) != b) {
                    continue;
                }
                if let Some(length) = self.matches_at(needle, at, limit) {
                    return found(at, length);
                }
            }
        } else {
            for at in (low..limit).rev() {
                if first_tag_byte.is_some_and(|b| self.doc.byte(at as usize) != b) {
                    continue;
                }
                if let Some(length) = self.matches_at(needle, at, limit) {
                    return found(at, length);
                }
            }
        }
        Found::default()
    }

    /// The tag name from `position`: up to whitespace, `/`, `>`, `"` or `'` (`:187-196`).
    fn tag_name(&self, mut position: isize) -> (Vec<u8>, isize) {
        let mut name = Vec::new();
        let len = self.len();
        let mut next = self.char_at(position);
        while position < len && !is_whitespace(next) && !matches!(next, b'/' | b'>' | b'"' | b'\'')
        {
            name.push(next);
            position += 1;
            next = self.char_at(position);
        }
        (name, position)
    }

    fn open_angle_before_caret(&self, caret: isize) -> Option<isize> {
        let mut search_start = caret;
        let mut open_found;
        let mut style;
        // Back to the `<` before the caret, past any inside a string or comment (`:147-152`).
        loop {
            open_found = self.find_byte(b'<', search_start, 0);
            style = self.style_at(open_found.start);
            search_start = open_found.start - 1;
            if !(open_found.success && in_string_or_comment(style) && search_start > 0) {
                break;
            }
        }
        if !open_found.success || style == SCE_H_CDATA {
            return None;
        }
        // No `>` between it and the caret, but in a string or comment (`:157-164`).
        let mut close_probe = open_found.start;
        loop {
            let close_found = self.find_byte(b'>', close_probe, caret);
            let close_style = self.style_at(close_found.start);
            close_probe = close_found.end;
            if !close_found.success {
                break;
            }
            if !(in_string_or_comment(close_style) && close_probe <= caret) {
                return None;
            }
        }
        Some(open_found.start)
    }

    fn match_closing_tag(&self, open_pos: isize, caret: isize) -> Option<TagsPos> {
        let mut tags = TagsPos {
            close_start: open_pos,
            ..TagsPos::default()
        };
        let len = self.len();
        let end_close = self.find_byte(b'>', caret, len);
        if end_close.success {
            tags.close_end = end_close.end;
        }
        let (name, _) = self.tag_name(open_pos + 2);
        if name.is_empty() {
            return None;
        }
        let (open, close) = self.tag_needles(&name);
        let mut current_end = tags.close_start;
        let mut remaining: isize = 1;
        loop {
            let next_open = self.find_open_tag(&open, current_end, 0);
            if !next_open.success {
                return None;
            }
            remaining -= 1;
            let mut current_start = next_open.end;
            let mut closes = 0;
            let forward = current_start < current_end;
            loop {
                let between = self.find_close_tag(&close, current_start, current_end);
                if !between.success {
                    break;
                }
                closes += 1;
                current_start = if forward {
                    between.end
                } else {
                    between.start - 1
                };
            }
            if closes == 0 && remaining == 0 {
                tags.open_start = next_open.start;
                tags.open_end = next_open.end + 1;
                // Where `<name` matched: folded, its bytes may outnumber or fall short
                // of the close tag's, which `:264` adds instead.
                tags.name_end = next_open.start + self.matches_at(&open, next_open.start, len)?;
                return Some(tags);
            }
            remaining += closes;
            if remaining <= 0 {
                return None;
            }
            current_end = next_open.start;
        }
    }

    fn match_opening_tag(&self, open_pos: isize) -> Option<TagsPos> {
        let len = self.len();
        let (name, position) = self.tag_name(open_pos + 1);
        if name.is_empty() {
            return None;
        }
        let (open, close) = self.tag_needles(&name);
        let close_angle = self.find_close_angle(position, len);
        if close_angle == -1 {
            return None;
        }
        let mut tags = TagsPos {
            open_start: open_pos,
            open_end: close_angle + 1,
            name_end: open_pos + name.len() as isize + 1,
            ..TagsPos::default()
        };
        if self.char_at(close_angle - 1) == b'/' {
            tags.close_start = -1;
            tags.close_end = -1;
            return Some(tags);
        }
        let mut current_start = tags.open_end;
        let mut remaining: isize = 1;
        loop {
            let next_close = self.find_close_tag(&close, current_start, len);
            if !next_close.success {
                return None;
            }
            remaining -= 1;
            let current_end = next_close.start;
            let mut opens = 0;
            loop {
                let between = self.find_open_tag(&open, current_start, current_end);
                if !between.success {
                    break;
                }
                opens += 1;
                current_start = between.end;
            }
            if opens == 0 && remaining == 0 {
                tags.close_start = next_close.start;
                tags.close_end = next_close.end + 1;
                return Some(tags);
            }
            remaining += opens;
            if remaining <= 0 {
                return None;
            }
            current_start = next_close.end;
        }
    }

    /// `getXmlMatchedTagsPos` (`:137-388`).
    fn matched_tags_pos(&self, caret: isize) -> Option<TagsPos> {
        let open_pos = self.open_angle_before_caret(caret)?;
        if self.char_at(open_pos + 1) == b'/' {
            self.match_closing_tag(open_pos, caret)
        } else {
            self.match_opening_tag(open_pos)
        }
    }

    /// The search texts `findOpenTag` and `findCloseTag` build from `name`, `<name` and
    /// `</name` (`:392`, `:499`), built once for every search of that tag.
    fn tag_needles(&self, name: &[u8]) -> (Needle, Needle) {
        let open = [b"<".as_slice(), name].concat();
        let close = [b"</".as_slice(), name].concat();
        (self.needle(&open), self.needle(&close))
    }

    /// `findOpenTag` (`:390-452`): `<name` followed by `>`, or by whitespace and a `>` not after
    /// `/`, outside CDATA, strings and comments. `start` is the last match's, found or not.
    fn find_open_tag(&self, search: &Needle, start: isize, end: isize) -> Found {
        let mut tag = Found::default();
        let mut search_start = start;
        let forward = start < end;
        let bound = if forward { end } else { start };
        let mut scanned = None;
        let mut result;
        loop {
            result = self.find_text(search, search_start, end);
            if result.success {
                let next = self.char_at(result.end);
                let style = self.style_at(result.start);
                if style != SCE_H_CDATA && !in_string_or_comment(style) {
                    if next == b'>' {
                        tag.end = result.end;
                        tag.success = true;
                    } else if is_whitespace(next) {
                        let angle = self.close_angle_after(result.end, bound, &mut scanned);
                        if angle != -1 && self.char_at(angle - 1) != b'/' {
                            tag.end = angle;
                            tag.success = true;
                        }
                    }
                }
            }
            search_start = if forward {
                result.end + 1
            } else {
                result.start - 1
            };
            if !(result.success && !tag.success) {
                break;
            }
        }
        tag.start = result.start;
        tag
    }

    /// `findCloseAngle(from, bound)` for the candidates of one `findOpenTag`, each byte read
    /// once (security audit run 2, `find_close_angle`-quadratic). The answer is the first `>`
    /// outside strings and comments at or after `from`, so it is the same from every start up
    /// to it: a later candidate (forwards) reuses the last answer when that lies at or after
    /// it, and an earlier one (backwards) reads only up to the last start.
    fn close_angle_after(
        &self,
        from: isize,
        bound: isize,
        scanned: &mut Option<(isize, isize)>,
    ) -> isize {
        let angle = match *scanned {
            Some((last, angle)) if from <= last => match self.find_close_angle(from, last) {
                -1 => angle,
                nearer => nearer,
            },
            Some((_, angle)) if angle == -1 || angle >= from => angle,
            _ => self.find_close_angle(from, bound),
        };
        *scanned = Some((from, angle));
        angle
    }

    /// `findCloseAngle` (`:455-494`): the next `>` outside strings and comments, forwards
    /// between the two positions; -1 when none.
    fn find_close_angle(&self, start: isize, end: isize) -> isize {
        let (mut start, end) = (start.min(end), start.max(end));
        loop {
            let angle = self.find_byte(b'>', start, end);
            if !angle.success {
                return -1;
            }
            if !in_string_or_comment(self.style_at(angle.start)) {
                return angle.start;
            }
            start = angle.end;
        }
    }

    /// `findCloseTag` (`:497-563`): `</name` followed by whitespace and then `>`, outside CDATA,
    /// strings and comments; `end` is the `>`'s position.
    fn find_close_tag(&self, search: &Needle, start: isize, end: isize) -> Found {
        let mut tag = Found::default();
        let mut search_start = start;
        let forward = start < end;
        loop {
            let result = self.find_text(search, search_start, end);
            if !result.success {
                return tag;
            }
            let mut next = self.char_at(result.end);
            let style = self.style_at(result.start);
            search_start = if forward {
                result.end + 1
            } else {
                result.start - 1
            };
            if style != SCE_H_CDATA && !in_string_or_comment(style) {
                if next == b'>' {
                    tag = Found {
                        start: result.start,
                        end: result.end,
                        success: true,
                    };
                    return tag;
                } else if is_whitespace(next) {
                    let mut point = result.end;
                    loop {
                        point += 1;
                        next = self.char_at(point);
                        if !is_whitespace(next) {
                            break;
                        }
                    }
                    if next == b'>' {
                        tag = Found {
                            start: result.start,
                            end: point,
                            success: true,
                        };
                        return tag;
                    }
                }
            }
        }
    }

    /// `getAttributesPos` (`:29-133`): each `key`, `key=value`, `key="value"` or `key='value'`
    /// between `start` and `end`. The original's buffer ends in its terminating NUL, which the
    /// state machine reads as one more character.
    fn attributes_pos(&self, start: isize, end: isize) -> Vec<(isize, isize)> {
        #[derive(PartialEq)]
        enum State {
            Invalid,
            Key,
            PreAssign,
            Assign,
            String,
            SingleQuotString,
            Value,
            Valid,
        }
        let mut attributes = Vec::new();
        let buf_len = end - start + 1;
        let mut state = State::Invalid;
        let mut start_pos: isize = -1;
        let mut one_more_char = 1;
        let mut i: isize = 0;
        while i < buf_len {
            let c = if i < buf_len - 1 {
                self.char_at(start + i)
            } else {
                0
            };
            match c {
                b' ' | b'\t' | b'\n' | b'\r' => {
                    if state == State::Key {
                        state = State::PreAssign;
                    } else if state == State::Value {
                        state = State::Valid;
                        one_more_char = 0;
                    }
                }
                b'=' => {
                    if state == State::Key || state == State::PreAssign {
                        state = State::Assign;
                    } else if state == State::Assign || state == State::Value {
                        state = State::Invalid;
                    }
                }
                b'"' | b'\'' => {
                    let quoted = if c == b'"' {
                        State::String
                    } else {
                        State::SingleQuotString
                    };
                    if state == quoted {
                        state = State::Valid;
                        one_more_char = 1;
                    } else if matches!(state, State::Key | State::PreAssign | State::Value) {
                        state = State::Invalid;
                    } else if state == State::Assign {
                        state = quoted;
                    }
                }
                _ => {
                    if state == State::Invalid {
                        state = State::Key;
                        start_pos = i;
                    } else if state == State::PreAssign {
                        state = State::Invalid;
                    } else if state == State::Assign {
                        state = State::Value;
                    }
                }
            }
            if state == State::Valid {
                attributes.push((start + start_pos, start + i + one_more_char));
                state = State::Invalid;
            }
            i += 1;
        }
        if state == State::Value {
            attributes.push((start + start_pos, start + i - 1));
        }
        attributes
    }
}

#[cfg(test)]
mod tests;
