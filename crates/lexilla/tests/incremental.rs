//! Restyling after an edit starts where Scintilla restarts: the start of the end-styled mark's
//! line (Document.cxx:1446-1449, 2656). Two oracles:
//!
//! - a restart without edits: a fresh document on the new text, lexed whole, then relexed from
//!   the restart line R. A difference there is this crate's edit machinery keeping stale styles,
//!   line states or levels, unless the lexer reads state that an edit leaves stale in Scintilla
//!   too;
//! - a whole-document lex, which a lexer matches only when its restart from any line start is
//!   exact.
//!
//! LexCPP, Python and LexUser match the first; Python and LexUser the second. The rest is in
//! `incremental_equals_full_relex_cpp_and_html`. Both oracles are this crate too; the one whose
//! expected values come from elsewhere is `test_edit_round_trip` in tests/examples.rs, against
//! upstream's `.styled` and `.folded` files.

mod common;

use common::{Rng, TOKENS, example, set_up_udl, token_soup};
use lexilla::Document;

struct Case {
    lexer: &'static str,
    text: String,
    set_up: fn(&mut Document),
}

fn set_up_cpp(doc: &mut Document) {
    doc.set_keywords(0, "class in int let return static uuid var if else")
        .expect("keywords");
    doc.set_keywords(1, "charCodeAt second stringify Upper")
        .expect("keywords");
    doc.set_keywords(4, "HAVE_COLOUR FEATURE=2 VERSION(a,b)=a+b")
        .expect("keywords");
    doc.set_property("lexer.cpp.track.preprocessor", "1")
        .expect("property");
    doc.set_property("fold", "1").expect("property");
}

fn set_up_python(doc: &mut Document) {
    doc.set_keywords(
        0,
        "case class def else for if import in match pass print return while",
    )
    .expect("keywords");
    doc.set_property("fold", "1").expect("property");
}

fn set_up_html(doc: &mut Document) {
    doc.set_keywords(0, "html head body script style div p a b")
        .expect("keywords");
    doc.set_keywords(1, "var function return if else")
        .expect("keywords");
    doc.set_keywords(4, "echo if else function class")
        .expect("keywords");
    doc.set_property("fold", "1").expect("property");
    doc.set_property("fold.html", "1").expect("property");
}

fn case(lexer: &'static str) -> Case {
    match lexer {
        "cpp" => Case {
            lexer,
            text: example("cpp/AllStyles.cxx") + &example("cpp/x.cxx"),
            set_up: set_up_cpp,
        },
        "python" => Case {
            lexer,
            text: example("python/AllStyles.py") + &example("python/x.py"),
            set_up: set_up_python,
        },
        "hypertext" => Case {
            lexer,
            text: example("hypertext/x.html") + &example("hypertext/x.php"),
            set_up: set_up_html,
        },
        _ => Case {
            lexer: "user",
            text: "if (a = 1) { return \"x\\\"y\" ; } // note\n/* block\n comment */\nwhile 'c' {\n  else\n}\n"
                .repeat(8),
            set_up: set_up_udl,
        },
    }
}

const SEEDS: [u64; 3] = [
    0x9E37_79B9_7F4A_7C15,
    0xD1B5_4A32_D192_ED03,
    0x2545_F491_4F6C_DD1D,
];

fn fresh(case: &Case, text: &[u8]) -> Document {
    let mut doc = Document::new(case.lexer, text).expect("lexer");
    (case.set_up)(&mut doc);
    doc
}

/// A position at or before `position` that is not inside a UTF-8 character.
fn boundary(text: &[u8], mut position: usize) -> usize {
    while position > 0 && position < text.len() && (text[position] & 0xC0) == 0x80 {
        position -= 1;
    }
    position
}

/// One random edit; returns where it starts.
fn random_edit(rng: &mut Rng, doc: &mut Document) -> usize {
    let len = doc.len();
    let start = boundary(doc.text(), rng.below(len + 1));
    let end = boundary(doc.text(), (start + rng.below(24)).min(len)).max(start);
    let insertion = if rng.below(4) == 0 {
        String::new()
    } else {
        let count = 1 + rng.below(4);
        token_soup(rng, count)
    };
    doc.edit(start..end, insertion.as_bytes()).expect("edit");
    // Scintilla skips an empty deletion and an empty insertion (Document.cxx:1473-1477,
    // 1519-1522), so an edit that changes nothing leaves the mark where it was.
    if end > start || !insertion.is_empty() {
        assert!(doc.end_styled() <= start, "the mark moves back to the edit");
    }
    start
}

fn assert_same(
    case: &Case,
    seed: u64,
    round: usize,
    oracle: &str,
    doc: &Document,
    expected: &Document,
) {
    let actual = doc.styles(0..doc.len()).expect("styles");
    let wanted = expected.styles(0..expected.len()).expect("styles");
    if let Some(first) = (0..wanted.len()).find(|&i| actual[i] != wanted[i]) {
        let from = first.saturating_sub(40);
        panic!(
            "{} seed {seed:#x} round {round}: byte {first} has style {} incrementally, {} by {oracle}; \
             text around it: {:?}",
            case.lexer,
            actual[first],
            wanted[first],
            String::from_utf8_lossy(&doc.text()[from..(first + 40).min(doc.len())])
        );
    }
}

/// One edit per round to a freshly lexed document, then a restyle to the end, against a fresh
/// document on the new text lexed whole and then relexed from the restart line, so no edit
/// touches the oracle.
fn run_against_restart(case: &Case, seed: u64, rounds: usize) {
    let mut rng = Rng::new(seed);
    let mut text = case.text.clone().into_bytes();
    for round in 0..rounds {
        let mut doc = fresh(case, &text);
        doc.style_to(doc.len()).expect("whole lex");
        random_edit(&mut rng, &mut doc);
        let restart = doc
            .line_start(doc.line_of(doc.end_styled()).expect("line"))
            .expect("line start");
        doc.style_to(doc.len()).expect("restyle");

        let mut oracle = fresh(case, doc.text());
        oracle.colourise(0..oracle.len()).expect("whole lex");
        oracle.colourise(restart..oracle.len()).expect("restart");
        assert_same(case, seed, round, "a restart without edits", &doc, &oracle);
        text = doc.text().to_vec();
    }
}

/// One to three edits per round, sometimes with a partial restyle between them, as an editor
/// styles only what it shows; then a restyle to the end, against a whole-document lex.
fn run_against_whole(case: &Case, seed: u64, rounds: usize) {
    let mut rng = Rng::new(seed);
    let mut doc = fresh(case, case.text.as_bytes());
    doc.style_to(doc.len()).expect("first lex");
    for round in 0..rounds {
        for _ in 0..=rng.below(3) {
            random_edit(&mut rng, &mut doc);
            if rng.below(3) == 0 {
                let target = rng.below(doc.len() + 1);
                doc.style_to(target).expect("partial restyle");
            }
        }
        doc.style_to(doc.len()).expect("restyle");

        let mut whole = fresh(case, doc.text());
        whole.colourise(0..whole.len()).expect("whole lex");
        assert_same(case, seed, round, "a whole-document lex", &doc, &whole);
    }
}

#[test]
fn incremental_equals_restart_without_edits() {
    assert!(TOKENS.iter().any(|token| token.contains('\n')));
    for lexer in ["cpp", "python", "user"] {
        let case = case(lexer);
        for seed in SEEDS {
            run_against_restart(&case, seed, 150);
        }
    }
}

#[test]
fn incremental_equals_full_relex() {
    for lexer in ["python", "user"] {
        let case = case(lexer);
        for seed in SEEDS {
            run_against_whole(&case, seed, 150);
        }
    }
}

/// Fails on token soup. Measured over 450 rounds each, counting on past a difference: against a
/// whole lex, cpp 9 and hypertext 11; hypertext against the restart without edits, 4, of which 2
/// are rounds where LexHTML's own restart on the same text differs from its whole lex.
///
/// LexCPP's look-back takes the character before a restart only after an operator, number,
/// identifier or keyword (LexCPP.cxx:883-895), so after a user literal (`1_date_`, style 25) a
/// `/` on the next line starts a regex (14) where a whole lex has an operator (10). LexHTML
/// restarts XML and PHP processing-instruction states as default (LexHTML.cxx:1263-1275), backs
/// up over earlier lines (:1249-1262), writes a line's state after looking ahead (:1465) and
/// keeps per-line state in the lexer object (`interpolatingAtEol`, :1468) that nothing shifts
/// when lines move. In the other 2, a line end LexHTML skips inside a PHP string leaves its line
/// states one line early, so the line before the restart holds the edited line's state
/// (`hypertext_restart_differences_come_from_a_skipped_line_end` in src/lib.rs). Counts measured with
/// Scintilla's line model (CR, LF and CR LF lines, per-line data moved as PerLine moves it).
#[test]
#[ignore = "LexCPP and LexHTML restarts are not exact on adversarial input"]
fn incremental_equals_full_relex_cpp_and_html() {
    for lexer in ["cpp", "hypertext"] {
        let case = case(lexer);
        for seed in SEEDS {
            run_against_whole(&case, seed, 150);
        }
    }
    let case = case("hypertext");
    for seed in SEEDS {
        run_against_restart(&case, seed, 150);
    }
}
