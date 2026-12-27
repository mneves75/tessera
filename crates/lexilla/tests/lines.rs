//! Lines as Scintilla's CellBuffer keeps them: LF, CR and CR LF each end one line, a CR LF pair
//! split or joined by an edit changes the line count (CellBuffer.cxx:836-1110), and a text has
//! one more line than it has line ends.

use lexilla::Document;

fn starts(doc: &Document) -> Vec<usize> {
    (0..doc.line_count())
        .map(|line| doc.line_start(line).expect("line start"))
        .collect()
}

fn doc(text: &[u8]) -> Document {
    Document::new("null", text).expect("lexer")
}

#[test]
fn a_lone_cr_ends_a_line() {
    let d = doc(b"a\rb");
    assert_eq!(starts(&d), [0, 2]);
    assert_eq!(d.line_of(2).expect("line"), 1);
    assert_eq!(d.line_of(1).expect("line"), 0, "the CR belongs to its line");
}

#[test]
fn a_text_has_one_more_line_than_line_ends() {
    assert_eq!(starts(&doc(b"")), [0]);
    assert_eq!(starts(&doc(b"a")), [0]);
    assert_eq!(starts(&doc(b"a\n")), [0, 2]);
    assert_eq!(starts(&doc(b"a\r\nb\rc\n\r")), [0, 3, 5, 7, 8]);
}

/// CellBuffer.cxx:890-895: an LF inserted after a CR joins them into one line end.
#[test]
fn inserting_lf_after_cr_joins_them() {
    let mut d = doc(b"a\rb\n");
    d.edit(2..2, b"\n").expect("edit");
    assert_eq!(d.text(), b"a\r\nb\n");
    assert_eq!(starts(&d), [0, 3, 5]);
}

/// CellBuffer.cxx:999-1006: a CR inserted before an LF joins them, dropping the line the CR made.
#[test]
fn inserting_cr_before_lf_joins_them() {
    let mut d = doc(b"a\nb");
    d.edit(1..1, b"x\r").expect("edit");
    assert_eq!(d.text(), b"ax\r\nb");
    assert_eq!(starts(&d), [0, 4]);
}

/// CellBuffer.cxx:1062-1068: deleting the LF of a CR LF leaves the CR ending its own line.
#[test]
fn deleting_the_lf_of_cr_lf_splits_them() {
    let mut d = doc(b"a\r\nb");
    d.edit(2..3, b"").expect("edit");
    assert_eq!(d.text(), b"a\rb");
    assert_eq!(starts(&d), [0, 2]);
    assert_eq!(d.line_of(2).expect("line"), 1);
}

/// CellBuffer.cxx:873-877: text inserted between CR and LF makes two line ends of them.
#[test]
fn inserting_between_cr_and_lf_splits_them() {
    let mut d = doc(b"a\r\nb");
    d.edit(2..2, b"x").expect("edit");
    assert_eq!(starts(&d), [0, 2, 4]);
}

/// CellBuffer.cxx:1086-1091: deleting what stood between a CR and an LF joins them.
#[test]
fn deleting_between_cr_and_lf_joins_them() {
    let mut d = doc(b"a\rx\nb");
    assert_eq!(starts(&d), [0, 2, 4]);
    d.edit(2..3, b"").expect("edit");
    assert_eq!(starts(&d), [0, 3]);
}

/// Between the CR and the LF of a pair is not a line start, so no lex range may stop there.
#[test]
fn the_middle_of_cr_lf_is_no_line_boundary() {
    let mut d = doc(b"a\r\nb");
    assert!(d.colourise(0..2).is_err());
    d.colourise(0..3).expect("lex");
}
