use super::*;

/// Bytes with a style each; styled up to `end_styled`.
struct Doc {
    text: &'static [u8],
    styles: Vec<u8>,
    end_styled: usize,
}

impl Doc {
    fn plain(text: &'static str) -> Doc {
        Doc {
            text: text.as_bytes(),
            styles: vec![0; text.len()],
            end_styled: text.len(),
        }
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
        self.end_styled
    }
}

/// `findMatchingBracePos`: the character before the caret wins over the one after it.
#[test]
fn the_brace_before_the_caret_comes_first() {
    let doc = Doc::plain("a(b)(c)");
    assert_eq!(
        find(&doc, 4),
        (Some(3), Some(1)),
        "`)` before beats `(` after"
    );
    assert_eq!(
        find(&doc, 1),
        (Some(1), Some(3)),
        "`(` after when `a` is before"
    );
    assert_eq!(find(&doc, 7), (Some(6), Some(4)));
    assert_eq!(find(&doc, 0), (None, None));
}

/// Nesting counts; an unmatched brace has no match; `<` is not one of Notepad++'s braces.
#[test]
fn nesting_counts_and_unmatched_stays_alone() {
    let doc = Doc::plain("{[()]}(");
    assert_eq!(find(&doc, 0), (Some(0), Some(5)));
    assert_eq!(find(&doc, 3), (Some(2), Some(3)));
    assert_eq!(find(&doc, 7), (Some(6), None));
    assert_eq!(find(&Doc::plain("<a>"), 0), (None, None));
    assert_eq!(
        brace_match(&Doc::plain("<a>"), 0),
        Some(2),
        "Scintilla's own"
    );
}

/// `Document.cxx:3080`: only a brace of the same style counts, unless it lies past the
/// end-styled mark.
#[test]
fn only_a_brace_of_its_own_style_counts() {
    let text = "(\")\")";
    let mut doc = Doc {
        text: text.as_bytes(),
        styles: vec![10, 6, 6, 6, 10],
        end_styled: text.len(),
    };
    assert_eq!(
        find(&doc, 0),
        (Some(0), Some(4)),
        "the string's `)` is skipped"
    );
    doc.end_styled = 1;
    assert_eq!(
        find(&doc, 0),
        (Some(0), Some(2)),
        "unstyled bytes all count"
    );
}

/// The match one byte at a time, as `Document::BraceMatch` reads: what the block scan must give.
fn match_by_bytes(doc: &Doc, at: usize) -> Option<usize> {
    let brace = doc.byte(at);
    let (seek, step) = match brace {
        b'(' => (b')', 1),
        b')' => (b'(', -1),
        b'{' => (b'}', 1),
        b'}' => (b'{', -1),
        _ => return None,
    };
    let mut depth = 1;
    let mut position = at;
    loop {
        position = position.checked_add_signed(step)?;
        if position >= doc.len() {
            return None;
        }
        if position > doc.end_styled || doc.styles[position] == doc.styles[at] {
            match doc.byte(position) {
                byte if byte == brace => depth += 1,
                byte if byte == seek => depth -= 1,
                _ => {}
            }
        }
        if depth == 0 {
            return Some(position);
        }
    }
}

proptest::proptest! {
    /// Any text, long enough to cross blocks, in any styles, styled up to any place.
    #[test]
    fn blocks_match_the_brace_that_bytes_do(
        text in proptest::collection::vec(proptest::sample::select(b"(){}aaaaaaaa".as_slice()), 1..300),
        styles in proptest::collection::vec(0u8..2, 300),
        end_styled in 0usize..300,
        at in 0usize..300,
    ) {
        let len = text.len();
        let doc = Doc {
            text: Box::leak(text.into_boxed_slice()),
            styles: styles[..len].to_vec(),
            end_styled: end_styled.min(len),
        };
        let at = at % len;
        proptest::prop_assert_eq!(brace_match(&doc, at), match_by_bytes(&doc, at));
    }
}
