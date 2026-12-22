//! Every lexer in the catalogue survives arbitrary bytes, and a 50 MB document lexes in bounded
//! time.

mod common;

use std::sync::mpsc;
use std::time::Duration;

use common::{
    NOTEPAD_PLUS_PLUS_LEXERS, Rng, assert_lines_match_text, example, set_up_udl, token_soup,
};
use lexilla::{Document, Error, lexer_names};

/// The catalogue is exactly the lexers Notepad++ creates. Others in Lexilla are refused: `magik`
/// reads past a keyword buffer (LexMagik.cxx:135-154, WordList.cxx:166-170), `magik` and
/// `modula` never end on some inputs.
#[test]
fn only_notepad_plus_plus_lexers_are_offered() {
    let mut names = lexer_names();
    names.sort_unstable();
    let mut expected = NOTEPAD_PLUS_PLUS_LEXERS.to_vec();
    expected.sort_unstable();
    assert_eq!(names, expected);
    for name in [
        "magik",
        "modula",
        "cppnocase",
        "vbscript",
        "no-such-lexer",
        "",
    ] {
        assert_eq!(
            Document::new(name, b"").err(),
            Some(Error::UnknownLexer(name.to_owned())),
            "{name}"
        );
    }
}

#[test]
fn reserved_and_malformed_input_is_refused() {
    let mut doc = Document::new("searchResult", b"Search \"x\"\n").expect("lexer");
    assert!(matches!(
        doc.set_property("@MarkingsStruct", "0x1234"),
        Err(Error::ReservedProperty(_))
    ));
    let mut user = Document::new("user", b"x").expect("lexer");
    assert!(matches!(
        user.set_property("userDefine.currentBufferID", "7"),
        Err(Error::ReservedProperty(_))
    ));
    assert_eq!(doc.set_property("a\0b", "1"), Err(Error::InteriorNul));
    assert!(matches!(
        doc.colourise(0..999),
        Err(Error::OutOfBounds { .. })
    ));
    let backwards = std::ops::Range { start: 5, end: 2 };
    assert!(matches!(
        doc.edit(backwards, b""),
        Err(Error::OutOfBounds { .. })
    ));
    assert!(matches!(doc.fold_level(99), Err(Error::NoSuchLine(99))));
    // Without markings the search-result lexer styles nothing (LexSearchResult.cxx:116-118).
    doc.colourise(0..doc.len()).expect("lex");
    assert!(
        doc.styles(0..doc.len())
            .expect("styles")
            .iter()
            .all(|&s| s == 0)
    );
}

#[test]
fn avs_accepts_unicode_at_the_start_of_an_identifier() {
    for name in ["Clip", "Écran", "映像", "🎞"] {
        let mut doc = Document::new("avs", name.as_bytes()).expect("lexer");
        doc.colourise(0..doc.len()).expect("lex");
        assert_eq!(
            doc.styles(0..doc.len()).expect("styles"),
            vec![6; name.len()],
            "{name}"
        );
    }
}

/// LexObjC's folder reads its fold-header list (list 3) through `WordList::WordAt`, which
/// dereferences null on a list nothing was set on (LexObjC.cxx:391-401, 521). The bridge gives
/// every list an empty word array first; without that, this aborts the test process.
#[test]
fn objc_folds_a_comment_with_no_keyword_lists() {
    let mut doc = Document::new("objc", b"/* box */\nint x; // line\n").expect("lexer");
    doc.set_property("fold", "1").expect("property");
    doc.colourise(0..doc.len()).expect("lex");
    assert_eq!(doc.styles(0..1).expect("styles"), [1], "SCE_C_COMMENT");
}

/// An Erlang radix prefix past `u32` wraps as Notepad++'s build does: 4294967298 wraps to base 2,
/// so `4294967298#1` stays one number (SCE_ERLANG_NUMBER, LexErlang.cxx NUMERAL_START).
#[test]
fn erlang_radix_prefixes_wrap_as_notepad_plus_plus_does() {
    let mut doc = Document::new("erlang", b"4294967298#1 ").expect("lexer");
    doc.colourise(0..doc.len()).expect("lex");
    assert_eq!(doc.styles(0..12).expect("styles"), [3; 12]);
}

/// LexNsis copies a word into a 100-byte buffer while `i < end - start + 1`; that bound is
/// unsigned and wraps when the segment starts past `end`, so the copy ran up to 99 bytes past the
/// end of the document and read `buf[4001]` of `char[4001]` (LexAccessor.h:81). The copy now
/// stops at the end of the document (portability ledger). The input is the fuzzer's minimised
/// form of Lexilla's `cmake/388_overread.cmake`. Only the sanitizer run sees that read.
#[test]
fn nsis_classifies_a_word_at_the_end_of_a_long_document() {
    let text = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/nsis-past-end.cmake"),
    )
    .expect("fixture");
    let mut doc = Document::new("nsis", &text).expect("lexer");
    doc.set_property("fold", "1").expect("property");
    doc.colourise(0..doc.len()).expect("lex");
}

/// LexFortran's free-format folder skips a `forall` or `where` continuation with GetContinuedPos,
/// whose scans read through SafeGetCharAt and its out-of-document `' '` (LexFortran.cxx:52-63):
/// with nothing after the `&` line the blank scan ran to 2^64, and with no line end the line-end
/// scan never ended. Each scan now stops at the end of the document (portability ledger). The
/// last two texts are controls that always finished.
#[test]
fn fortran_continuations_at_the_end_fold() {
    let texts: [(&str, &[u8]); 5] = [
        ("fortran", b"forall (i) &\n"),
        ("fortran", b"forall (i) &!x"),
        ("fortran", b"where (a) &\n"),
        ("fortran", b"forall (i) &\n x = 1\n"),
        ("f77", b"forall (i) &\n"),
    ];
    let unfinished: Vec<String> = texts
        .into_iter()
        .filter(|&(lexer, text)| {
            let (sender, receiver) = mpsc::channel();
            std::thread::spawn(move || {
                let mut doc = Document::new(lexer, text).expect("lexer");
                doc.set_keywords(0, "forall where").expect("keywords");
                doc.set_property("fold", "1").expect("property");
                doc.colourise(0..doc.len()).expect("lex");
                let _ = sender.send(());
            });
            receiver.recv_timeout(Duration::from_secs(5)).is_err()
        })
        .map(|(lexer, text)| format!("{lexer} {:?}", String::from_utf8_lossy(text)))
        .collect();
    assert!(unfinished.is_empty(), "not finished in 5 s: {unfinished:?}");
}

/// Folders read and write the line after the last one; the document answers those calls as
/// Scintilla does (PerLine.cxx:255-274, 319-334).
#[test]
fn short_texts_lex_and_fold_in_every_lexer() {
    let texts: [&[u8]; 9] = [
        "File映像🎞 Écran\n".as_bytes(),
        b"",
        b"a",
        b"a\n",
        b"a\nb",
        b"\n\n",
        b"if x\n  y\n",
        b"{\n",
        b"(*\n",
    ];
    for name in lexer_names() {
        for text in texts {
            let mut doc = Document::new(name, text).expect("lexer");
            doc.set_property("fold", "1").expect("property");
            doc.set_property("fold.compact", "1").expect("property");
            doc.colourise(0..doc.len())
                .unwrap_or_else(|error| panic!("{name} on {text:?}: {error}"));
        }
    }
}

/// A UTF-8 lead byte cut off by the end of the text is one invalid character, as in Scintilla
/// (Document.cxx:1085-1118), not an exception.
#[test]
fn cut_off_utf8_at_the_end_lexes() {
    for name in ["cpp", "python", "hypertext", "lua", "kix"] {
        for tail in [&b"\xE2\x82"[..], b"\xF0", b"\xC3"] {
            let mut text = b"x = \"a\" ".to_vec();
            text.extend_from_slice(tail);
            let mut doc = Document::new(name, &text).expect("lexer");
            doc.colourise(0..doc.len())
                .unwrap_or_else(|error| panic!("{name} on {text:?}: {error}"));
        }
    }
}

/// LexTOML never ends on a range that stops inside a closing triple quote (LexTOML.cxx:290), so
/// lex ranges start and stop only where Scintilla's do: at line starts or the end of the text.
#[test]
fn lex_ranges_stop_at_line_boundaries() {
    let mut doc = Document::new("toml", b"a = '''x'''\nb = 1\n").expect("lexer");
    assert_eq!(doc.colourise(0..9), Err(Error::NotLineBoundary(9)));
    assert_eq!(doc.colourise(1..12), Err(Error::NotLineBoundary(1)));
    doc.style_to(9).expect("styles through the line");
    assert_eq!(doc.end_styled(), 12);
    doc.style_to(13).expect("styles to the end");
    assert_eq!(doc.end_styled(), doc.len());
}

/// Deleting the end of the text restyles from the character before it (Document.cxx:1501-1504).
/// When that leaves the mark on the empty last line, the rule restyles the line before, whose
/// fold level depended on the lines deleted: `if a:` is a fold header only while a body follows.
#[test]
fn deleting_the_end_restyles_the_line_before() {
    let lexed = |text: &[u8]| {
        let mut doc = Document::new("python", text).expect("lexer");
        doc.set_property("fold", "1").expect("property");
        doc.style_to(doc.len()).expect("lex");
        doc
    };
    let mut doc = lexed(b"if a:\n  b");
    let before = doc.fold_level(0).expect("level");
    doc.edit(6..9, b"").expect("edit");
    assert_eq!(doc.end_styled(), 5);
    doc.style_to(doc.len()).expect("restyle");
    let whole = lexed(b"if a:\n").fold_level(0).expect("level");
    assert_ne!(whole, before, "the test needs a level that changes");
    assert_eq!(doc.fold_level(0).expect("level"), whole);
}

#[test]
fn random_bytes_never_crash_any_lexer() {
    // Every lexer offered. An out-of-bounds read that does not crash stays invisible in the plain
    // build; tools/native_sanitizers.sh runs this test with the C++ under the sanitizers.
    let names = NOTEPAD_PLUS_PLUS_LEXERS;
    let mut rng = Rng::new(0x9E37_79B9_7F4A_7C15);
    let mut errors = Vec::new();
    for &name in names {
        // A native abort never returns a Rust error. Name the active lexer in uncaptured CI logs.
        eprintln!("checking lexer {name}");
        for round in 0..40 {
            let len = rng.below(4096);
            let text: Vec<u8> = match round % 3 {
                // Raw bytes: invalid UTF-8, NULs, lone CRs.
                0 => (0..len).map(|_| rng.next().to_le_bytes()[0]).collect(),
                // Tokens that open and close lexer states.
                1 => token_soup(&mut rng, len / 4).into_bytes(),
                // Both, interleaved.
                _ => (0..len / 4)
                    .flat_map(|_| {
                        if rng.below(2) == 0 {
                            vec![rng.next().to_le_bytes()[0]]
                        } else {
                            token_soup(&mut rng, 1).into_bytes()
                        }
                    })
                    .collect(),
            };
            // Every other round, words of 1 to 300 bytes in every keyword list, also put in the text:
            // lexers copy words into fixed buffers before looking them up.
            let mut text = text;
            let mut words = Vec::new();
            if round % 2 == 1 {
                for _ in 0..8 {
                    let length = [1, 30, 49, 50, 51, 63, 64, 65, 127, 128, 300][rng.below(11)];
                    let byte = b"a_z1#"[rng.below(5)];
                    words.push(String::from_utf8(vec![byte; length]).expect("ASCII"));
                }
                for word in &words {
                    let at = rng.below(text.len() + 1);
                    let mut spliced = text[..at].to_vec();
                    spliced.extend_from_slice(b" _");
                    spliced.extend_from_slice(word.as_bytes());
                    spliced.extend_from_slice(b" ");
                    spliced.extend_from_slice(&text[at..]);
                    text = spliced;
                }
            }
            let mut doc = Document::new(name, &text).expect("lexer");
            if name == "user" {
                set_up_udl(&mut doc);
            }
            if !words.is_empty() {
                for list in 0..9 {
                    doc.set_keywords(list, &words.join(" ")).expect("keywords");
                }
            }
            doc.set_property("fold", "1").expect("property");
            let mut outcome = doc.colourise(0..doc.len());
            // Then edits and restyles from the mark, line by line and whole.
            for _ in 0..4 {
                if outcome.is_err() {
                    break;
                }
                let start = rng.below(doc.len() + 1);
                let end = (start + rng.below(16)).min(doc.len());
                // Every other byte a CR or an LF, so edits split and join CR LF pairs.
                let insertion: Vec<u8> = (0..rng.below(16))
                    .map(|_| match rng.below(4) {
                        0 => b'\r',
                        1 => b'\n',
                        _ => rng.next().to_le_bytes()[0],
                    })
                    .collect();
                outcome = doc.edit(start..end, &insertion);
                if outcome.is_ok() {
                    assert_lines_match_text(&doc);
                }
                outcome = outcome
                    .and_then(|()| doc.style_to(rng.below(doc.len() + 1)))
                    .and_then(|()| doc.style_to(doc.len()));
            }
            if let Err(error) = outcome {
                errors.push(format!("{name} round {round}: {error}"));
            }
        }
    }
    println!(
        "{} lexers, {} runs, {} errors",
        names.len(),
        names.len() * 40,
        errors.len()
    );
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

/// The CPU time this thread has used: unlike the wall clock, it does not grow while other
/// processes hold the cores, so a budget on it measures only the lexer.
fn thread_cpu_time() -> Duration {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `time` is a valid timespec for the call to fill.
    let result = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut time) };
    assert_eq!(result, 0, "CLOCK_THREAD_CPUTIME_ID is supported");
    Duration::new(time.tv_sec as u64, time.tv_nsec as u32)
}

#[test]
fn fifty_megabytes_lex_in_bounded_time() {
    const SIZE: usize = 50 * 1024 * 1024;
    let unit = example("cpp/AllStyles.cxx") + &example("cpp/x.cxx");
    let mut text = unit.repeat(SIZE / unit.len() + 1).into_bytes();
    text.truncate(SIZE);
    for lexer in ["cpp", "hypertext"] {
        let mut doc = Document::new(lexer, &text).expect("lexer");
        doc.set_property("fold", "1").expect("property");
        let started = thread_cpu_time();
        doc.colourise(0..doc.len()).expect("lex");
        let elapsed = thread_cpu_time() - started;
        println!("{lexer}: 50 MB lexed and folded in {elapsed:?} of CPU time");
        assert!(
            doc.styles(0..doc.len())
                .expect("styles")
                .iter()
                .any(|&s| s != 0),
            "{lexer} styled something"
        );
        // Optimised C++ (build.rs); a debug-profile run of this test included.
        assert!(elapsed < Duration::from_secs(30), "{lexer}: {elapsed:?}");
    }
}
