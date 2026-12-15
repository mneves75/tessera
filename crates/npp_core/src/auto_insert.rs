//! Auto-insert (EDIT-PAIR-1): `AutoCompletion::insertMatchedChars` and its `InsertedMatchedChars`
//! record (`PowerEditor/src/ScintillaComponent/AutoCompletion.cpp:688-1041` at v8.9.9), run after a
//! character is typed (`SCN_CHARADDED`, `NppNotification.cpp:202-221`). Positions are byte offsets
//! into the UTF-8 document, as Scintilla's are.

/// `MatchedPairConf` (`Parameters.h:646-662`), read from `<GUIConfig name="auto-insert">`
/// (`Parameters.cpp:6802-6820`). Notepad++ ships every pair off.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pairs {
    pub parentheses: bool,
    pub brackets: bool,
    pub curly_brackets: bool,
    pub quotes: bool,
    pub double_quotes: bool,
    pub html_xml_tag: bool,
    /// `<UserDefinePair open close>`, checked before the six (`AutoCompletion.cpp:878-887`).
    pub user: Vec<(u8, u8)>,
}

impl Pairs {
    /// `hasAnyPairsPair` (`Parameters.h:651`): with none, typing is never looked at.
    pub fn any(&self) -> bool {
        !self.user.is_empty()
            || self.parentheses
            || self.brackets
            || self.curly_brackets
            || self.quotes
            || self.double_quotes
            || self.html_xml_tag
    }
}

/// The document as `insertMatchedChars` reads it.
pub trait Doc {
    /// The document's length, `SCI_GETLENGTH`.
    fn doc_len(&self) -> usize;
    /// `SCI_GETCHARAT`: the byte at `pos`, 0 outside the document.
    fn byte_at(&self, pos: usize) -> u8;
    /// `SCI_LINEFROMPOSITION`.
    fn line_of(&self, pos: usize) -> usize;
    /// `SCI_GETLINEENDPOSITION`: where the line's text ends, before its break.
    fn line_end(&self, line: usize) -> usize;
}

/// A document held as bytes with `\n` breaks, for tests and callers holding the text.
impl Doc for [u8] {
    fn doc_len(&self) -> usize {
        self.len()
    }
    fn byte_at(&self, pos: usize) -> u8 {
        self.get(pos).copied().unwrap_or(0)
    }
    fn line_of(&self, pos: usize) -> usize {
        self[..pos.min(self.len())]
            .iter()
            .filter(|&&b| b == b'\n')
            .count()
    }
    fn line_end(&self, line: usize) -> usize {
        let mut start = 0;
        for _ in 0..line {
            match self[start..].iter().position(|&b| b == b'\n') {
                Some(at) => start += at + 1,
                None => return self.len(),
            }
        }
        self[start..]
            .iter()
            .position(|&b| b == b'\n' || b == b'\r')
            .map_or(self.len(), |at| start + at)
    }
}

/// What the typed character makes the editor do; the caret stays where it is unless said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Edit {
    /// `SCI_INSERTTEXT` at the caret: the closing text, with the caret left before it.
    Insert { at: usize, text: String },
    /// The typed closing character steps over the one inserted earlier: `SCI_DELETERANGE` of the
    /// byte at `at`, then `SCI_GOTOPOS(at)`.
    StepOver { at: usize },
}

/// The tag languages `>` closes in (`AutoCompletion.cpp:986`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TagLang {
    Html,
    Xml,
}

/// `InsertedMatchedChars`: the opening characters auto-insert closed, with their positions.
/// Notepad++ keeps one per view; Tessera keeps one per editor.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Inserted(Vec<(u8, usize)>);

impl Inserted {
    /// `removeInvalidElements` (`AutoCompletion.cpp:768-794`).
    fn remove_invalid(&mut self, c: u8, pos: usize, doc: &(impl Doc + ?Sized)) {
        if c == b'\n' || c == b'\r' {
            self.0.clear();
            return;
        }
        let line = doc.line_of(pos);
        self.0
            .retain(|&(_, start)| start < pos && doc.line_of(start) == line);
    }

    /// `add` (`:796-800`).
    fn add(&mut self, c: u8, pos: usize, doc: &(impl Doc + ?Sized)) {
        self.remove_invalid(c, pos, doc);
        self.0.push((c, pos));
    }

    /// `search` (`:805-854`): where `end` stands after `pos` on the opening's line with only
    /// spaces before it; every opening `start` looked at is dropped.
    fn search(
        &mut self,
        start: u8,
        end: u8,
        pos: usize,
        doc: &(impl Doc + ?Sized),
    ) -> Option<usize> {
        let line = doc.line_of(pos);
        let mut i = self.0.len();
        while i > 0 {
            i -= 1;
            let (c, at) = self.0[i];
            if c != start {
                continue;
            }
            self.0.remove(i);
            if at >= pos {
                continue;
            }
            let start_line = doc.line_of(at);
            if start_line != line {
                continue;
            }
            let line_end = doc.line_end(start_line);
            for j in pos..=line_end {
                let b = doc.byte_at(j);
                if b != b' ' {
                    return (b == end).then_some(j);
                }
            }
        }
        None
    }
}

fn blank(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r')
}

/// `insertMatchedChars(character, conf)` with `caret` just after the typed `ch`.
pub fn char_added(
    inserted: &mut Inserted,
    ch: char,
    caret: usize,
    doc: &(impl Doc + ?Sized),
    pairs: &Pairs,
    tag: Option<TagLang>,
) -> Option<Edit> {
    let Some(ch) = ch.is_ascii().then_some(ch as u8) else {
        // Above `char`'s range (`:860-865`).
        if !inserted.0.is_empty() {
            inserted.remove_invalid(0, caret.saturating_sub(1), doc);
        }
        return None;
    };
    let prev = caret.checked_sub(2).map_or(0, |at| doc.byte_at(at));
    let next = doc.byte_at(caret);
    let prev_blank = blank(prev) || prev == 0;
    let next_blank = blank(next) || caret == doc.doc_len();
    let next_close = matches!(next, b')' | b']' | b'}');
    let sandwich = matches!((prev, next), (b'(', b')') | (b'[', b']') | (b'{', b'}'));
    let opened = caret.saturating_sub(1);

    for &(open, close) in &pairs.user {
        if open == ch && next_blank {
            return Some(insert(caret, close as char));
        }
    }

    let quote_ok = (prev_blank && next_blank)
        || sandwich
        || (matches!(prev, b'(' | b'[' | b'{') && next_blank)
        || (prev_blank && next_close);
    let open_pair = |on: bool, close: char, inserted: &mut Inserted| {
        if on && (next_blank || next_close) {
            inserted.add(ch, opened, doc);
            return Some(insert(caret, close));
        }
        None
    };
    match ch {
        b'(' => open_pair(pairs.parentheses, ')', inserted),
        b'[' => open_pair(pairs.brackets, ']', inserted),
        b'{' => open_pair(pairs.curly_brackets, '}', inserted),
        b'"' | b'\'' => {
            let on = if ch == b'"' {
                pairs.double_quotes
            } else {
                pairs.quotes
            };
            if !on {
                return None;
            }
            if !inserted.0.is_empty()
                && let Some(at) = inserted.search(ch, ch, caret, doc)
            {
                return Some(Edit::StepOver { at });
            }
            if quote_ok {
                inserted.add(ch, opened, doc);
                return Some(insert(caret, ch as char));
            }
            None
        }
        b'>' => {
            if !pairs.html_xml_tag {
                return None;
            }
            let tag = tag?;
            close_tag(caret, doc, tag == TagLang::Html).map(|text| Edit::Insert { at: caret, text })
        }
        b')' | b']' | b'}' => {
            if inserted.0.is_empty() {
                return None;
            }
            let (start, on) = match ch {
                b')' => (b'(', pairs.parentheses),
                b']' => (b'[', pairs.brackets),
                _ => (b'{', pairs.curly_brackets),
            };
            if !on {
                return None;
            }
            inserted
                .search(start, ch, caret, doc)
                .map(|at| Edit::StepOver { at })
        }
        _ => {
            if !inserted.0.is_empty() {
                inserted.remove_invalid(ch, opened, doc);
            }
            None
        }
    }
}

fn insert(at: usize, close: char) -> Edit {
    Edit::Insert {
        at,
        text: close.to_string(),
    }
}

/// `tagMaxLen` (`AutoCompletion.cpp:274`).
const TAG_MAX_LEN: usize = 256;

/// `getCloseTag` (`AutoCompletion.cpp:694-766`) with `>` just typed before `caret`: `</name>`
/// for the opening tag it ends. The check that the caret is not inside an HTML script
/// (`SCE_HJ_START`, `:696-703`) is not made: Tessera's highlighter keeps no Scintilla styles.
fn close_tag(caret: usize, doc: &(impl Doc + ?Sized), html: bool) -> Option<String> {
    let prev = caret.checked_sub(2).map_or(0, |at| doc.byte_at(at));
    let prevprev = caret.checked_sub(3).map_or(0, |at| doc.byte_at(at));
    if (prevprev == b'-' && prev == b'-') || prev == b'/' {
        return None;
    }
    // `searchInTarget("<[^\s>]*", caretPos, 0)`: the last `<` before the caret, and what follows
    // it up to a space or `>`.
    let start = (0..caret).rev().find(|&at| doc.byte_at(at) == b'<')?;
    let mut end = start + 1;
    while end < caret {
        let b = doc.byte_at(end);
        if b == b'>' || b.is_ascii_whitespace() || b == 0x0b {
            break;
        }
        end += 1;
    }
    let len = end - start;
    if !(2..=TAG_MAX_LEN - 2).contains(&len) {
        return None;
    }
    let head: Vec<u8> = (start..end).map(|at| doc.byte_at(at)).collect();
    if head[1] == b'/' || head[1] == b'?' || head.starts_with(b"<!--") {
        return None;
    }
    if html {
        // HTML's void elements (`:740-756`), compared by prefix and ignoring case (`strnicmp`).
        const VOID: [&str; 16] = [
            "area", "base", "br", "col", "embed", "hr", "img", "input", "keygen", "link", "meta",
            "param", "source", "track", "wbr", "!doctype",
        ];
        let name = &head[1..];
        if VOID.iter().any(|tag| {
            name.len() >= tag.len() && name[..tag.len()].eq_ignore_ascii_case(tag.as_bytes())
        }) {
            return None;
        }
    }
    let mut text = String::from("</");
    text.push_str(&String::from_utf8_lossy(&head[1..]));
    text.push('>');
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> Pairs {
        Pairs {
            parentheses: true,
            brackets: true,
            curly_brackets: true,
            quotes: true,
            double_quotes: true,
            html_xml_tag: true,
            user: Vec::new(),
        }
    }

    /// Types `typed` at the end of `start` (caret at the end), applying each edit, as Scintilla
    /// would; returns the text with `|` at the caret.
    fn typing(start: &str, typed: &str, pairs: &Pairs, tag: Option<TagLang>) -> String {
        let mut text = start.as_bytes().to_vec();
        let mut caret = text.len();
        let mut inserted = Inserted::default();
        for ch in typed.chars() {
            let mut buf = [0; 4];
            let bytes = ch.encode_utf8(&mut buf).as_bytes();
            text.splice(caret..caret, bytes.iter().copied());
            caret += bytes.len();
            match char_added(&mut inserted, ch, caret, text.as_slice(), pairs, tag) {
                Some(Edit::Insert { at, text: closing }) => {
                    text.splice(at..at, closing.bytes());
                }
                Some(Edit::StepOver { at }) => {
                    text.remove(at);
                    caret = at;
                }
                None => {}
            }
        }
        let mut shown = String::from_utf8(text).expect("utf-8");
        shown.insert(caret, '|');
        shown
    }

    #[test]
    fn every_pair_off_inserts_nothing() {
        let off = Pairs::default();
        assert!(!off.any());
        assert_eq!(typing("", "(\"'[{", &off, None), "(\"'[{|");
    }

    /// `(`, `[`, `{` close before a blank or a closing bracket (`:891-931`), and the closing
    /// character typed then steps over the inserted one (`:994-1031`).
    #[test]
    fn brackets_close_and_are_stepped_over() {
        let pairs = all();
        assert_eq!(typing("", "(", &pairs, None), "(|)");
        assert_eq!(typing("", "(a)", &pairs, None), "(a)|");
        assert_eq!(typing("", "([{", &pairs, None), "([{|}])");
        assert_eq!(typing("", "([{}])", &pairs, None), "([{}])|");
        assert_eq!(
            typing("", "( )", &pairs, None),
            "( )|",
            "spaces may stand between"
        );
    }

    #[test]
    fn a_bracket_before_a_word_is_not_closed() {
        let pairs = all();
        let mut inserted = Inserted::default();
        let doc = b"(word".as_slice();
        assert_eq!(char_added(&mut inserted, '(', 1, doc, &pairs, None), None);
    }

    /// A pair that is off neither closes nor steps over.
    #[test]
    fn one_pair_on_leaves_the_others() {
        let pairs = Pairs {
            parentheses: true,
            ..Pairs::default()
        };
        assert_eq!(typing("", "([", &pairs, None), "([|)");
        assert_eq!(typing("", "(]", &pairs, None), "(]|)");
    }

    /// Quotes close between blanks or inside brackets (`:933-982`), and the second one steps over.
    #[test]
    fn quotes_close_between_blanks_and_step_over() {
        let pairs = all();
        assert_eq!(typing("", "\"", &pairs, None), "\"|\"");
        assert_eq!(typing("", "\"a\"", &pairs, None), "\"a\"|");
        assert_eq!(typing("x = ", "'", &pairs, None), "x = '|'");
        assert_eq!(
            typing("it", "'", &pairs, None),
            "it'|",
            "an apostrophe after a word"
        );
        assert_eq!(typing("", "(\"", &pairs, None), "(\"|\")");
    }

    /// A new line forgets every inserted opening (`:770-773`): the bracket typed after is typed.
    #[test]
    fn a_new_line_forgets_the_openings() {
        let pairs = all();
        assert_eq!(typing("", "(\n)", &pairs, None), "(\n)|)");
    }

    /// A character above 127 drops the openings not on its line (`:860-865`).
    #[test]
    fn a_wide_character_is_typed() {
        let pairs = all();
        assert_eq!(typing("", "(é)", &pairs, None), "(é)|");
    }

    /// `UserDefinePair` closes before a blank and is checked first (`:878-887`).
    #[test]
    fn a_user_pair_closes_before_a_blank() {
        let pairs = Pairs {
            user: vec![(b'<', b'>')],
            ..Pairs::default()
        };
        assert!(pairs.any());
        assert_eq!(typing("", "<", &pairs, None), "<|>");
        let mut inserted = Inserted::default();
        assert_eq!(
            char_added(&mut inserted, '<', 1, b"<a".as_slice(), &pairs, None),
            None
        );
    }

    /// `>` closes the tag it ends in HTML and XML only (`:984-992`, `getCloseTag` `:694-766`).
    #[test]
    fn a_tag_is_closed_in_html_and_xml() {
        let pairs = all();
        let html = Some(TagLang::Html);
        let xml = Some(TagLang::Xml);
        assert_eq!(typing("<div", ">", &pairs, html), "<div>|</div>");
        assert_eq!(
            typing("<p class=\"a\"", ">", &pairs, html),
            "<p class=\"a\">|</p>"
        );
        assert_eq!(typing("<br", ">", &pairs, html), "<br>|", "a void element");
        assert_eq!(
            typing("<Bra", ">", &pairs, html),
            "<Bra>|",
            "compared by prefix"
        );
        assert_eq!(typing("<br", ">", &pairs, xml), "<br>|</br>");
        assert_eq!(typing("<a/", ">", &pairs, xml), "<a/>|");
        assert_eq!(typing("</a", ">", &pairs, xml), "</a>|");
        assert_eq!(typing("<?xml", ">", &pairs, xml), "<?xml>|");
        assert_eq!(typing("<!-- x --", ">", &pairs, xml), "<!-- x -->|");
        assert_eq!(typing("<", ">", &pairs, xml), "<>|");
        assert_eq!(
            typing("<div", ">", &pairs, None),
            "<div>|",
            "not in other languages"
        );
        let off = Pairs {
            html_xml_tag: false,
            ..all()
        };
        assert_eq!(typing("<div", ">", &off, html), "<div>|");
    }
}
