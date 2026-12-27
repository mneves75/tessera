use super::*;

/// Bytes with a style each, all styled.
struct Doc {
    text: Vec<u8>,
    styles: Vec<u8>,
}

impl Doc {
    fn plain(text: &str) -> Doc {
        Doc {
            text: text.as_bytes().to_vec(),
            styles: vec![0; text.len()],
        }
    }

    /// `text` with `style` on `range`.
    fn styled(text: &str, range: Range<usize>, style: u8) -> Doc {
        let mut doc = Doc::plain(text);
        doc.styles[range].fill(style);
        doc
    }
}

impl Styled for Doc {
    fn len(&self) -> usize {
        self.text.len()
    }
    fn byte(&self, at: usize) -> u8 {
        self.text[at]
    }
    fn style(&self, at: usize) -> u8 {
        self.styles[at]
    }
    fn end_styled(&self) -> usize {
        self.text.len()
    }
}

fn tags(doc: &Doc, caret: usize) -> Vec<Range<usize>> {
    tag_match(doc, caret, LangType::Html, false, true).tags
}

/// `:278-384`: the caret in an open tag lights the close tag first, then `<name` and the open
/// tag's `>`.
#[test]
fn an_open_tag_lights_its_close_tag() {
    let doc = Doc::plain("<a><b>x</b></a>");
    assert_eq!(tags(&doc, 4), [7..11, 3..5, 5..6]);
    assert_eq!(
        tags(&doc, 5),
        [7..11, 3..5, 5..6],
        "the caret before the `>`"
    );
    assert!(tags(&doc, 6).is_empty(), "after the `>` is out of the tag");
}

/// `:175-277`: the caret in a close tag searches back for its open tag.
#[test]
fn a_close_tag_lights_its_open_tag() {
    let doc = Doc::plain("<a><b>x</b></a>");
    assert_eq!(tags(&doc, 13), [11..15, 0..2, 2..3]);
    assert_eq!(tags(&doc, 9), [7..11, 3..5, 5..6]);
}

/// `:330-379` and `:217-275`: nested tags of the same name count, both ways.
#[test]
fn nested_tags_of_one_name_count() {
    let doc = Doc::plain("<a><a></a></a>");
    assert_eq!(tags(&doc, 1), [10..14, 0..2, 2..3]);
    assert_eq!(tags(&doc, 4), [6..10, 3..5, 5..6]);
    assert_eq!(tags(&doc, 12), [10..14, 0..2, 2..3]);
    assert_eq!(tags(&doc, 8), [6..10, 3..5, 5..6]);
}

/// `:309-315`, `:634`: a self-closed tag lights `<name` and its `/>`.
#[test]
fn a_self_closed_tag_lights_alone() {
    let doc = Doc::plain("<br/><p />");
    assert_eq!(tags(&doc, 1), [0..3, 3..5]);
    assert_eq!(tags(&doc, 7), [5..7, 8..10]);
}

/// `findCloseTag` (`:538-555`) allows whitespace before the `>`; `findOpenTag` (`:421-429`)
/// skips `<name/` and a longer name.
#[test]
fn whitespace_and_longer_names() {
    let doc = Doc::plain("<a><ab></ab></a  >");
    assert_eq!(tags(&doc, 1), [12..18, 0..2, 2..3]);
    assert_eq!(tags(&doc, 14), [12..18, 0..2, 2..3]);
}

/// Nothing outside a tag, in text between tags, or with no match.
#[test]
fn nothing_outside_a_tag_or_without_a_match() {
    assert!(tags(&Doc::plain("<a>x</a>"), 4).is_empty(), "in the text");
    assert!(tags(&Doc::plain("text"), 2).is_empty());
    assert!(tags(&Doc::plain("<a>"), 1).is_empty(), "no close tag");
    assert!(tags(&Doc::plain("</a>"), 2).is_empty(), "no open tag");
    assert!(tags(&Doc::plain("< a></a>"), 1).is_empty(), "no name");
}

/// `getAttributesPos` (`:29-133`): `key="value"`, `key='value'` and `key=value` light; a bare
/// key does not; `doHiliteAttr` off lights none.
#[test]
fn attributes_light_with_their_values() {
    let doc = Doc::plain("<a href=\"x\" id=y n>t</a>");
    let lit = tag_match(&doc, 1, LangType::Html, false, true);
    assert_eq!(lit.attributes, [3..11, 12..16]);
    assert_eq!(lit.tags, [20..24, 0..2, 18..19]);
    let doc = Doc::plain("<a c='v' d = \"w\"/>");
    assert_eq!(
        tag_match(&doc, 1, LangType::Html, false, true).attributes,
        [3..8, 9..16]
    );
    let doc = Doc::plain("<a b=c>t</a>");
    assert_eq!(
        tag_match(&doc, 1, LangType::Html, false, true).attributes,
        std::slice::from_ref(&(3..6)),
        "an unquoted value at the end"
    );
    assert!(
        tag_match(&doc, 1, LangType::Html, false, false)
            .attributes
            .is_empty()
    );
}

/// `findCloseAngle` (`:479-481`): a `>` in a string is not the tag's end; a `<` in a comment or
/// string is skipped going back (`:152`); a CDATA `<` is no tag (`:154`).
#[test]
fn strings_comments_and_cdata() {
    let text = "<a t=\">\">x</a>";
    let doc = Doc::styled(text, 5..8, SCE_H_DOUBLESTRING);
    assert_eq!(tags(&doc, 1), [10..14, 0..2, 8..9]);
    let text = "<a t=\"<\">x</a>";
    let doc = Doc::styled(text, 5..8, SCE_H_DOUBLESTRING);
    assert_eq!(
        tags(&doc, 8),
        [10..14, 0..2, 8..9],
        "back past the string's `<`"
    );
    let doc = Doc::styled("<a>", 0..3, SCE_H_CDATA);
    assert!(tags(&doc, 1).is_empty());
    let text = "<a><!-- </a> --></a>";
    let doc = Doc::styled(text, 3..16, SCE_H_COMMENT);
    assert_eq!(tags(&doc, 1), [16..20, 0..2, 2..3], "a commented close tag");
}

/// `:575-576`: XML and `.xhtml` match case; HTML and the script pages do not; other languages
/// have no tag matching (`:601`).
#[test]
fn case_follows_the_language() {
    assert_eq!(matches_case(LangType::Xml, "a.xml"), Some(true));
    assert_eq!(matches_case(LangType::Html, "a.XHTML"), Some(true));
    assert_eq!(matches_case(LangType::Html, "a.html"), Some(false));
    assert_eq!(matches_case(LangType::Php, "a.php"), Some(false));
    assert_eq!(matches_case(LangType::Cpp, "a.cpp"), None);
    let doc = Doc::plain("<A>x</a>");
    assert!(
        tag_match(&doc, 1, LangType::Xml, true, true)
            .tags
            .is_empty()
    );
    assert_eq!(
        tag_match(&doc, 1, LangType::Html, false, true).tags,
        [4..8, 0..2, 2..3]
    );
}

/// `:605-621`: in PHP, nothing inside `<? … ?>`; outside it tags match.
#[test]
fn script_blocks_match_nothing() {
    let doc = Doc::plain("<?php $a = '<b>'; ?><b></b>");
    assert!(
        tag_match(&doc, 13, LangType::Php, false, true)
            .tags
            .is_empty()
    );
    assert_eq!(
        tag_match(&doc, 21, LangType::Php, false, true).tags,
        [23..27, 20..22, 22..23]
    );
    let doc = Doc::plain("<% x %><i></i>");
    assert!(
        tag_match(&doc, 3, LangType::Asp, false, true)
            .tags
            .is_empty()
    );
    assert_eq!(
        tag_match(&doc, 8, LangType::Jsp, false, true).tags,
        [10..14, 7..9, 9..10]
    );
}

/// Scintilla's search folds case beyond ASCII (`Document.cxx:2428-2485`).
#[test]
fn case_folds_beyond_ascii() {
    let doc = Doc::plain("<É></é>");
    assert_eq!(
        tag_match(&doc, 1, LangType::Html, false, true).tags,
        [4..9, 0..3, 3..4]
    );
}

/// Runs `tag_match` on `doc` at `caret` in HTML on a thread; its tags, or None when it takes
/// longer than `budget`.
fn tags_within(doc: Doc, caret: usize, budget: std::time::Duration) -> Option<Vec<Range<usize>>> {
    let (sent, received) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = sent.send(tags(&doc, caret));
    });
    received.recv_timeout(budget).ok()
}

/// Scintilla folds the search text once and stops at a position's first mismatch
/// (`Document.cxx:2428-2485`, reached through `SCI_FINDTEXTFULL`,
/// `xmlMatchedTagsHighlighter.cpp:576`): a 1 MiB document of one long tag and a long body with
/// no match ends at once, in an open tag and in a close tag (Codex review 5).
#[test]
fn a_long_tag_without_a_match_ends_at_once() {
    let half = 512 * 1024;
    let name = "a".repeat(half);
    let body = "b".repeat(half);
    let budget = std::time::Duration::from_secs(1);
    let open = Doc::plain(&format!("<{name}>{body}"));
    assert_eq!(
        tags_within(open, 1, budget),
        Some(Vec::new()),
        "an open tag with no close"
    );
    let close = Doc::plain(&format!("{body}</{name}>"));
    assert_eq!(
        tags_within(close, half + 2, budget),
        Some(Vec::new()),
        "a close tag with no open"
    );
}

/// Every offset tag matching returns is a character boundary, also when case folding matches an
/// open tag whose name has another byte length than the close tag's: `K` (U+212A, three bytes)
/// folds to `k`, and `İ` (two bytes) to `i̇` (three). The open tag's name ends where its match
/// ends, not at the close tag name's length (`:264`; Codex review 5).
#[test]
fn offsets_fall_on_characters_beyond_ascii() {
    let lit = |text: &str, caret: usize| {
        let lit = tag_match(&Doc::plain(text), caret, LangType::Html, false, true);
        for range in lit.tags.iter().chain(&lit.attributes) {
            assert!(
                text.is_char_boundary(range.start) && text.is_char_boundary(range.end),
                "{range:?} in {text:?}"
            );
        }
        (lit.tags, lit.attributes)
    };
    assert_eq!(lit("<\u{212A}>x</k>", 8), (vec![6..10, 0..4, 4..5], vec![]));
    assert_eq!(
        lit("<\u{212A} é=\"ü\">x</k>", 16),
        (
            vec![14..18, 0..4, 12..13],
            std::slice::from_ref(&(5..12)).to_vec()
        )
    );
    assert_eq!(
        lit("<i\u{307} ü=ö>x</\u{130}>", 13),
        (
            vec![12..17, 0..4, 10..11],
            std::slice::from_ref(&(5..10)).to_vec()
        )
    );
}

/// A [`Doc`] that counts its byte reads.
struct Counted {
    doc: Doc,
    reads: std::cell::Cell<usize>,
}

impl Styled for Counted {
    fn len(&self) -> usize {
        self.doc.len()
    }
    fn byte(&self, at: usize) -> u8 {
        self.reads.set(self.reads.get() + 1);
        self.doc.byte(at)
    }
    fn style(&self, at: usize) -> u8 {
        self.doc.style(at)
    }
    fn end_styled(&self) -> usize {
        self.doc.end_styled()
    }
}

/// `findOpenTag` (`XmlMatchedTagsHighlighter.cpp:390-452`) looks for each candidate's `>`; Tessera
/// reads each byte for that once, so thousands of `<a ` with no `>` cost reads in proportion to
/// the text, backwards from a close tag and forwards from an open tag, with the same tags lit
/// (security audit run 2, `find_close_angle`-quadratic).
#[test]
fn candidates_without_a_close_angle_read_each_byte_a_few_times() {
    let k = 4000;
    let lit = |text: String, caret: usize| {
        let doc = Counted {
            doc: Doc::plain(&text),
            reads: Default::default(),
        };
        let tags = tag_match(&doc, caret, LangType::Xml, true, true).tags;
        let reads = doc.reads.get();
        assert!(
            reads <= 16 * text.len(),
            "{reads} byte reads for {} bytes",
            text.len()
        );
        tags
    };
    let back = format!("{}</a", "<a \n".repeat(k));
    let caret = back.len();
    assert!(lit(back, caret).is_empty());
    let close = 3 + 4 * k;
    let forward = format!("<a>{}</a>", "<a \n".repeat(k));
    assert_eq!(lit(forward, 1), [close..close + 4, 0..2, 2..3]);
}
