//! Notepad++'s regex search through the compiled wrapper. Expected values come from ADR 0013's
//! table (Boost column), docs/spec/04-search.md and the cited Notepad++ and Boost sources, never
//! from running this crate.

use std::time::{Duration, Instant};

use npp_regex::{EditSource, EmptyMatch, Error, FindFlags, SearchDocument};

/// Find Next's flags with Match case on (`FindReplaceDlg.cpp:3066-3067`).
const FIND_NEXT: FindFlags = FindFlags {
    match_case: true,
    whole_word: false,
    dot_matches_newline: false,
    empty_match: EmptyMatch::All,
    allow_empty_at_start: false,
    skip_crlf_as_one: true,
};

/// Replace All's flags with Match case on (`FindReplaceDlg.cpp:3540-3545`).
const REPLACE_ALL: FindFlags = FindFlags {
    empty_match: EmptyMatch::NotAfterMatch,
    ..FIND_NEXT
};

fn find_forward(text: &str, pattern: &str) -> Option<std::ops::Range<usize>> {
    let mut doc = SearchDocument::new(text);
    doc.find(pattern, 0, text.len() as isize, FIND_NEXT)
        .unwrap_or_else(|error| panic!("{pattern:?}: {error}"))
}

/// Every start of a match in a Replace All style scan: each search starts at the previous end.
fn all_starts(text: &str, pattern: &str) -> Vec<usize> {
    let mut doc = SearchDocument::new(text);
    let mut starts = Vec::new();
    let mut from = 0;
    while let Some(found) = doc
        .find(pattern, from as isize, text.len() as isize, REPLACE_ALL)
        .expect("valid pattern")
    {
        starts.push(found.start);
        from = found.end;
        if from > text.len() || starts.len() > text.len() + 1 {
            break;
        }
    }
    starts
}

#[test]
fn adr_0013_table() {
    let cases: &[(&str, &str, Option<std::ops::Range<usize>>)] = &[
        // ADR 0013 row 1: the archived EngineTests.
        ("(?<=a)b", "ab", Some(1..2)),
        ("foo=\\Kbar", "foo=bar", Some(4..7)),
        ("a\\r?\\nb", "a\r\nb", Some(0..4)),
        ("a\\r?\\nb", "a\nb", Some(0..3)),
        // Row 2: Perl extensions Boost supports.
        ("(?>a+)b", "aaab", Some(0..4)),
        ("a++b", "aaab", Some(0..4)),
        ("(a)?(?(1)b|c)", "ab", Some(0..2)),
        ("(a)?(?(1)b|c)", "c", Some(0..1)),
        ("[[:digit:]]", "x5", Some(1..2)),
        ("(?<name>x)", "ax", Some(1..2)),
        ("(?<=ab|cd)e", "abe", Some(2..3)),
        ("(?<=ab|cd)e", "cde", Some(2..3)),
        // Row 3: \Q…\E quotes `.`.
        ("\\Qa.b\\E", "axb a.b", Some(4..7)),
        // Row 4: \h is horizontal space.
        ("a\\hb", "a b", Some(0..3)),
        ("a\\hb", "a\tb", Some(0..3)),
        // Row 5: (?R) recurses into the whole pattern.
        ("\\((?:[^()]|(?R))*\\)", "(a(b))", Some(0..6)),
        // Row 6: U+1F600 is two UTF-16 units (UTF8DocumentIterator.cxx:155-165).
        ("^.{2}$", "\u{1F600}", Some(0..4)),
        ("^.$", "\u{1F600}", None),
        // Lookbehind lengths count units too (04-search.md, SRCH-SMP): from `x`, two units back is
        // the high surrogate, three is `a`.
        ("(?<=a.)x", "a\u{1F600}x", None),
        ("(?<=a..)x", "a\u{1F600}x", Some(5..6)),
        // One unit of a surrogate pair ends inside the character: the iterator's pos() stays at
        // its first byte (UTF8DocumentIterator.h:71-74, .cxx:86-89), so the match is empty.
        (".", "\u{1F600}", Some(0..0)),
        // Backreferences.
        ("(a)\\1", "xaa", Some(1..3)),
        ("(\\w)x\\1", "bxa axa", Some(4..7)),
        ("(?<q>['\"]).*?\\k<q>", "say 'hi' \"x\"", Some(4..8)),
    ];
    for (pattern, text, expected) in cases {
        assert_eq!(
            find_forward(text, pattern),
            *expected,
            "{pattern:?} on {text:?}"
        );
    }

    // ^ and $ at CR LF: Boost's match_start_line and match_end_line never match between CR and
    // LF (perl_matcher_common.hpp:390, :419).
    assert_eq!(all_starts("a\r\nb", "^"), vec![0, 3]);
    assert_eq!(all_starts("a\r\nb", "$"), vec![1, 4]);
    assert_eq!(all_starts("a\nb", "^"), vec![0, 2]);
    assert_eq!(all_starts("a\rb", "^"), vec![0, 2]);

    // ". matches newline" off searches with match_not_dot_newline (BoostRegExSearch.cxx:315-316).
    assert_eq!(find_forward("a\nb", "a.b"), None);
    let mut doc = SearchDocument::new("a\nb");
    let dotall = FindFlags {
        dot_matches_newline: true,
        ..FIND_NEXT
    };
    assert_eq!(doc.find("a.b", 0, 3, dotall), Ok(Some(0..3)));

    // Match case off compiles with icase (BoostRegExSearch.cxx:311-313).
    let mut doc = SearchDocument::new("xABC");
    let nocase = FindFlags {
        match_case: false,
        ..FIND_NEXT
    };
    assert_eq!(doc.find("abc", 0, 4, nocase), Ok(Some(1..4)));
    assert_eq!(doc.find("abc", 0, 4, FIND_NEXT), Ok(None));

    // Backward (start > end): the match with the farthest end (BoostRegExSearch.cxx:401-428).
    let mut doc = SearchDocument::new("aXaXa");
    assert_eq!(doc.find("a", 5, 0, FIND_NEXT), Ok(Some(4..5)));
    assert_eq!(doc.find("a", 4, 0, FIND_NEXT), Ok(Some(2..3)));

    // An invalid pattern is −2 with Boost's message.
    let mut doc = SearchDocument::new("abc");
    match doc.find("(", 0, 3, FIND_NEXT) {
        Err(Error::InvalidRegex(message)) => assert!(message.contains("parenthesis"), "{message}"),
        other => panic!("{other:?}"),
    }
    // Lookbehind alternatives must have one length (basic_regex_creator.hpp:1009-1011, raised
    // at :920-942). ADR 0013's spike recorded fancy-regex matching `(?<=ab|c)d`, not Boost.
    match doc.find("(?<=ab|c)d", 0, 3, FIND_NEXT) {
        Err(Error::InvalidRegex(message)) => assert!(message.contains("lookbehind"), "{message}"),
        other => panic!("{other:?}"),
    }
    // Document::FindText returns minPos for an empty search string (Document.cxx:2354-2355).
    assert_eq!(doc.find("", 2, 3, FIND_NEXT), Ok(Some(2..2)));
}

#[test]
fn three_find_next_on_caret_advance() {
    // Find Next searches from the caret, which a zero-length match leaves at the match
    // (FindReplaceDlg.cpp:3040-3050). The second search continues the first, whose match was
    // empty, so an empty match at the start is refused (BoostRegExSearch.cxx:321-326) and the
    // search moves on.
    let text = "ab\ncd\nef";
    let mut doc = SearchDocument::new(text);
    let mut caret = 0;
    let mut starts = Vec::new();
    for _ in 0..3 {
        let found = doc
            .find("^", caret as isize, text.len() as isize, FIND_NEXT)
            .expect("valid")
            .expect("a match");
        assert!(found.is_empty());
        starts.push(found.start);
        caret = found.end;
    }
    assert_eq!(starts, vec![0, 3, 6]);

    let text = "abc";
    let mut doc = SearchDocument::new(text);
    let mut caret = 0;
    let mut starts = Vec::new();
    for _ in 0..3 {
        let found = doc
            .find("x*", caret as isize, text.len() as isize, FIND_NEXT)
            .expect("valid")
            .expect("a match");
        starts.push(found.start);
        caret = found.end;
    }
    assert_eq!(starts, vec![0, 1, 2]);

    // A fresh document per call has no last match, so Find Next never advances.
    for _ in 0..3 {
        let mut fresh = SearchDocument::new("ab\ncd");
        assert_eq!(fresh.find("^", 0, 5, FIND_NEXT), Ok(Some(0..0)));
    }

    // Over CR LF the next empty match skips the pair as one (SKIPCRLFASONE,
    // BoostRegExSearch.cxx:444-450): `$` at 1, then at 4, never between CR and LF.
    let text = "a\r\nb";
    let mut doc = SearchDocument::new(text);
    assert_eq!(doc.find("$", 0, 4, FIND_NEXT), Ok(Some(1..1)));
    assert_eq!(doc.find("$", 1, 4, FIND_NEXT), Ok(Some(4..4)));
}

#[test]
fn edit_notifies_the_watcher() {
    // Replacing the last match keeps the search a continuation; any other edit ends it
    // (BoostRegExSearch.cxx:150-167).
    let mut doc = SearchDocument::new("ab");
    assert_eq!(doc.find("x*", 0, 2, FIND_NEXT), Ok(Some(0..0)));
    doc.replace(0..0, "Z", EditSource::User).expect("in range");
    assert_eq!(doc.text(), "Zab");
    assert_eq!(doc.find("x*", 1, 3, FIND_NEXT), Ok(Some(2..2)));

    let mut doc = SearchDocument::new("ab");
    assert_eq!(doc.find("x*", 0, 2, FIND_NEXT), Ok(Some(0..0)));
    doc.replace(0..0, "Z", EditSource::Undo).expect("in range");
    assert_eq!(doc.find("x*", 1, 3, FIND_NEXT), Ok(Some(1..1)));

    let mut doc = SearchDocument::new("ab");
    assert_eq!(
        doc.replace(1..3, "", EditSource::User),
        Err(Error::OutOfBounds)
    );
    assert_eq!(doc.find("a", 0, 3, FIND_NEXT), Err(Error::OutOfBounds));
    let mut doc = SearchDocument::new("\u{e9}");
    assert_eq!(
        doc.replace(1..2, "", EditSource::User),
        Err(Error::OutOfBounds)
    );

    // After an edit the last match's iterators point at old byte positions (here byte 1 becomes
    // the trail byte of ÿ), so formatting refuses until a search matches again.
    let mut doc = SearchDocument::new("ab");
    assert_eq!(doc.find("ab", 0, 2, FindFlags::default()), Ok(Some(0..2)));
    doc.replace(0..1, "\u{ff}", EditSource::User)
        .expect("in range");
    assert!(matches!(doc.format_all("$&"), Err(Error::Format(_))));
    assert_eq!(doc.find("z", 0, 3, FindFlags::default()), Ok(None));
    assert!(matches!(doc.format_all("$&"), Err(Error::Format(_))));
    assert_eq!(
        doc.find("\u{ff}b", 0, 3, FindFlags::default()),
        Ok(Some(0..3))
    );
    assert_eq!(doc.format_all("[$&]").as_deref(), Ok("[\u{ff}b]"));

    // An empty search returns its start before the engine runs (Document.cxx:2355), so it
    // makes no new match: after an edit it must not unlock formatting.
    doc.replace(2..3, "\u{e9}", EditSource::User)
        .expect("in range");
    assert_eq!(doc.find("", 1, 4, FindFlags::default()), Ok(Some(1..1)));
    assert!(matches!(doc.format_all("$&"), Err(Error::Format(_))));
    assert_eq!(
        doc.find("\u{e9}", 0, 4, FindFlags::default()),
        Ok(Some(2..4))
    );
    assert_eq!(doc.format_all("$&").as_deref(), Ok("\u{e9}"));
}

#[test]
fn pathological_pattern_returns() {
    // Boost gives up after BOOST_REGEX_MAX_STATE_COUNT states (regex/config.hpp:291-292; the
    // bidirectional iterator gets the fixed bound, perl_matcher_common.hpp:178-182) and raises
    // regex_error(error_complexity) (perl_matcher_non_recursive.hpp:206, pattern_except.hpp:93-98),
    // which the wrapper reports as −2 (BoostRegExSearch.cxx:349-354).
    let text = "a".repeat(30);
    for (from, to) in [(0, 30), (30, 0)] {
        let mut doc = SearchDocument::new(&text);
        let started = Instant::now();
        match doc.find("(a+)+b", from as isize, to as isize, FIND_NEXT) {
            Err(Error::InvalidRegex(message)) => {
                assert!(message.contains("complexity"), "{message}")
            }
            other => panic!("{other:?}"),
        }
        assert!(started.elapsed() < Duration::from_secs(60));
    }

    // Unbounded recursion is an error, not a stack overflow.
    let mut doc = SearchDocument::new("aaaa");
    assert!(doc.find("(?R)", 0, 4, FIND_NEXT).is_err());
    assert!(doc.find("a(?R)?", 0, 4, FIND_NEXT).is_ok());

    // Formatting before any match: Boost would throw logic_error on a singular match_results
    // (match_results.hpp:113-114); the bridge refuses first, also after a search that failed to
    // compile, because only a match the engine returned can be formatted.
    let mut doc = SearchDocument::new("abc");
    assert!(matches!(doc.format_all("$&"), Err(Error::Format(_))));
    assert!(matches!(
        doc.find("(", 0, 3, FIND_NEXT),
        Err(Error::InvalidRegex(_))
    ));
    match doc.format_all("$&") {
        Err(Error::Format(message)) => assert!(message.contains("No regex match"), "{message}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(doc.find("a\0", 0, 3, FIND_NEXT), Err(Error::Nul));
    assert_eq!(doc.format_all("\0"), Err(Error::Nul));
}

#[test]
fn replacement() {
    // (pattern, text, format, result): ADR 0013's replacement row, then 04-search.md's list
    // (`$1`, `\1`, `$&`, `(?1yes:no)`, `\U…\E`, `\L…\E`) and Boost's format_all escapes \u, \l.
    let cases: &[(&str, &str, &str, &str)] = &[
        ("(\\w+)=(\\w+)", "k=v", "\\2=\\1", "v=k"),
        ("ab", "ab", "[$&]", "[ab]"),
        ("(ab)", "ab", "\\U$1\\E!", "AB!"),
        ("(x)?ab", "ab", "(?1yes:no)", "no"),
        ("(x)?ab", "xab", "(?1yes:no)", "yes"),
        ("(AB)", "AB", "\\L$1\\E!", "ab!"),
        ("(ab)", "ab", "\\u$1", "Ab"),
        ("(AB)", "AB", "\\l$1", "aB"),
        ("(a)(b)", "ab", "$2$1", "ba"),
        ("(?<k>a)", "a", "$+{k}$+{k}", "aa"),
        ("a", "a", "\\n\\t", "\n\t"),
        ("\u{1F600}", "\u{1F600}", "<$&>", "<\u{1F600}>"),
        // `.` matches only the high surrogate: both ends of the match have pos() 0, and the
        // iterator's == ignores m_characterIndex (UTF8DocumentIterator.h:45-48), so `$&` copies
        // nothing.
        (".", "\u{1F600}", "$&", ""),
    ];
    // \x{…} puts one wchar_t (regex_format.hpp:536-558). Units up to FFFF pass; a surrogate pair
    // joins, and a trailing lone lead joins the terminating 0 (UniConversion.cxx:119-126):
    // U+10000 + (0x03D << 10) = U+1F400. Anything wider would overflow wcharToUtf8's buffer on a
    // 32-bit wchar_t, so it is refused before Boost runs.
    let mut doc = SearchDocument::new("a");
    assert_eq!(doc.find("a", 0, 1, FIND_NEXT), Ok(Some(0..1)));
    assert_eq!(
        doc.format_all("\\x{41}\\x{FFFF}").as_deref(),
        Ok("A\u{FFFF}")
    );
    assert_eq!(
        doc.format_all("\\x{D83D}\\x{DE00}").as_deref(),
        Ok("\u{1F600}")
    );
    assert_eq!(doc.format_all("\\x{D83D}").as_deref(), Ok("\u{1F400}"));
    // What Boost puts literally is not refused: an escaped backslash makes `x{1F600}` plain text
    // (regex_format.hpp:222-224); no digits, or digits not closed by `}`, put `x` and go on
    // (:540-555). The value is cast to int (:69-71), so 0x100000041 is `A`.
    for (format, expected) in [
        ("\\\\x{1F600}", "\\x{1F600}"),
        ("\\x{0x41}", "x{0x41}"),
        ("\\x{ 41}", "x{ 41}"),
        ("\\x{-1}", "x{-1}"),
        ("\\x{}", "x{}"),
        ("\\x{100000041}", "A"),
    ] {
        assert_eq!(
            doc.format_all(format).as_deref(),
            Ok(expected),
            "{format:?}"
        );
    }
    assert!(doc.format_all("\\x{100000000000000000000}").is_ok());
    for refused in [
        "\\x{1F600}\\x{1F600}",
        "\\x{10000}",
        "\\x{10001F600}",
        "(?1\\x{1F600})",
        "\\c\\\\x{1F600}",
        // `$$` puts `$` (:309-311), so this is an escape after plain `+{`; a group name is
        // never skipped, so the escape inside one is refused too.
        "$$+{\\x{1F600}}",
        "$+{\\x{1F600}}",
        "${\\x{1F600}}",
    ] {
        assert!(
            matches!(doc.format_all(refused), Err(Error::Format(_))),
            "{refused:?}"
        );
    }

    for (pattern, text, format, expected) in cases {
        let mut doc = SearchDocument::new(text);
        assert!(
            doc.find(pattern, 0, text.len() as isize, FIND_NEXT)
                .expect("valid")
                .is_some(),
            "{pattern:?} on {text:?}"
        );
        assert_eq!(
            doc.format_all(format).as_deref(),
            Ok(*expected),
            "{format:?} after {pattern:?} on {text:?}"
        );
    }
}

#[test]
fn random_patterns_and_inputs_never_panic() {
    // xorshift64 with a fixed seed: the same inputs on every run.
    let mut state: u64 = 0x2545_F491_4F6C_DD1D;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    const TOKENS: &[&str] = &[
        "a",
        "b",
        ".",
        "^",
        "$",
        "*",
        "+",
        "?",
        "|",
        "(",
        ")",
        "[",
        "]",
        "{2}",
        "\\",
        "\\1",
        "\\h",
        "\\b",
        "(?=",
        "(?<=",
        "(?R)",
        "\\K",
        "x*",
        "\r",
        "\n",
        "\u{e9}",
        "\u{1F600}",
        "(?1",
        "$$",
        "$+{",
        "${",
        "\\c",
        "\\x{1F600}",
        "\\x{",
        "1F600}",
        "41}",
        "D83D}",
        "}",
        ":",
        "-",
        "\\Q",
        "\\E",
    ];
    const CHARS: &[&str] = &["a", "b", "\r", "\n", " ", "\u{e9}", "\u{1F600}", "_"];
    for _ in 0..3_000 {
        let pattern: String = (0..next() % 6)
            .map(|_| TOKENS[(next() % TOKENS.len() as u64) as usize])
            .collect();
        let text: String = (0..next() % 10)
            .map(|_| CHARS[(next() % CHARS.len() as u64) as usize])
            .collect();
        let mut doc = SearchDocument::new(&text);
        let from = (next() % (text.len() as u64 + 1)) as usize;
        let to = (next() % (text.len() as u64 + 1)) as usize;
        let bits = next();
        let flags = FindFlags {
            match_case: bits & 1 != 0,
            whole_word: bits & 2 != 0,
            dot_matches_newline: bits & 4 != 0,
            empty_match: [EmptyMatch::None, EmptyMatch::NotAfterMatch, EmptyMatch::All]
                [((bits >> 3) % 3) as usize],
            allow_empty_at_start: bits & 32 != 0,
            skip_crlf_as_one: bits & 64 != 0,
        };
        let (mut from, mut to) = (from, to);
        // The same edits on a plain string: the gap buffer's two sides always join to it.
        let mut model = doc.text().to_owned();
        for _ in 0..3 {
            let len = doc.parts().len();
            from = from.min(len);
            to = to.min(len);
            if let Ok(Some(found)) = doc.find(&pattern, from as isize, to as isize, flags) {
                assert!(
                    found.start <= found.end && found.end <= len,
                    "{pattern:?} on {text:?} from {from} to {to} with {flags:?}: {found:?}"
                );
            }
            // An edit between the search and the replacement (the stale-match rule).
            if next() % 2 == 0 {
                let edges: Vec<usize> = model
                    .char_indices()
                    .map(|(at, _)| at)
                    .chain([len])
                    .collect();
                let a = edges[(next() % edges.len() as u64) as usize];
                let b = edges[(next() % edges.len() as u64) as usize];
                let insert = CHARS[(next() % CHARS.len() as u64) as usize];
                doc.replace(a.min(b)..a.max(b), insert, EditSource::User)
                    .expect("boundaries");
                model.replace_range(a.min(b)..a.max(b), insert);
                let parts = doc.parts();
                let mut joined = String::new();
                parts.push_to(0..parts.len(), &mut joined);
                assert_eq!(joined, model, "{text:?}");
                assert!((0..=model.len()).all(|at| parts.is_char_boundary(at)
                    == model.is_char_boundary(at)
                    && parts.byte(at) == model.as_bytes().get(at).copied()));
            }
            let format: String = (0..next() % 4)
                .map(|_| TOKENS[(next() % TOKENS.len() as u64) as usize])
                .collect();
            let _ = doc.format_all(&format);
        }
    }
}

#[test]
fn negative_target_start() {
    // An upward Find from position 0 targets -1..0 (FindReplaceDlg.cpp:3029-3033). The wrapper
    // searches forward over 0..0 (BoostRegExSearch.cxx:290-308) but tests continuation with the
    // raw -1 (:322-325, :104-110), so the empty match at 0 is found again, where a start of 0
    // right after it is a continuation that EMPTYMATCH_ALL refuses (the last match was empty).
    let mut doc = SearchDocument::new("ab");
    assert_eq!(doc.find("^", -1, 0, FIND_NEXT), Ok(Some(0..0)));
    assert_eq!(doc.find("^", 0, 0, FIND_NEXT), Ok(None));
    assert_eq!(doc.find("^", -1, 0, FIND_NEXT), Ok(Some(0..0)));
    // An empty pattern returns the start itself (Document.cxx:2354-2355): -1 is "not found".
    assert_eq!(doc.find("", -1, 0, FIND_NEXT), Ok(None));
    assert_eq!(doc.find("", 1, 2, FIND_NEXT), Ok(Some(1..1)));
    assert_eq!(doc.find("a", 0, 3, FIND_NEXT), Err(Error::OutOfBounds));
}

#[test]
fn noncharacters_are_whole_characters() {
    // UTF8Classify flags U+FFFE, U+FFFF, U+FDD0..FDEF and each plane's last two code points as
    // invalid with their full width (UniConversion.cxx:372-393). Read as isolated bytes, a step
    // back landed on a trail byte, and UTF8DocumentIterator::readCharacter indexed
    // m_firstByteMask past its end (UTF8DocumentIterator.cxx:126-178): AddressSanitizer reports it
    // under tools/native_sanitizers.sh. Tessera's text is a &str, so they are characters. The
    // class takes both UTF-16 units of the astral ones, where `.` takes one (row 6 above).
    for nonchar in [
        "\u{FFFF}",
        "\u{FFFE}",
        "\u{FDD0}",
        "\u{10FFFF}",
        "\u{1FFFE}",
    ] {
        let width = nonchar.len();
        let mut doc = SearchDocument::new(nonchar);
        assert_eq!(
            doc.find("[^ab]+", 0, width as isize, FIND_NEXT),
            Ok(Some(0..width)),
            "{nonchar:?}"
        );
        assert_eq!(
            doc.find("[^ab]+", width as isize, 0, FIND_NEXT),
            Ok(Some(0..width)),
            "{nonchar:?}"
        );
        // A target edge inside the character moves past it (MovePositionOutsideChar).
        assert_eq!(
            doc.find("[^ab]+", 1, width as isize, FIND_NEXT),
            Ok(None),
            "{nonchar:?}"
        );

        let text = format!("a{nonchar}b");
        let mut doc = SearchDocument::new(&text);
        let end = 1 + width;
        assert_eq!(
            doc.find("[^ab]+", text.len() as isize, 0, FIND_NEXT),
            Ok(Some(1..end)),
            "{nonchar:?}"
        );
        // Otherwise exactly as an ordinary character of the same width.
        let ordinary = if width == 3 {
            "a\u{FFFD}b"
        } else {
            "a\u{1F600}b"
        };
        for pattern in [".", "a.", "a[^ab]+b", "a..b", "(?<=a.)b"] {
            let mut control = SearchDocument::new(ordinary);
            for (from, to) in [(0, text.len() as isize), (text.len() as isize, 0)] {
                assert_eq!(
                    doc.find(pattern, from, to, FIND_NEXT),
                    control.find(pattern, from, to, FIND_NEXT),
                    "{nonchar:?} {pattern:?} {from}..{to}"
                );
            }
        }
    }
}

/// No process-wide lock spans a find (audit run 2, `g_findLock:held-across-boost-find`): while one
/// thread runs a find that ends at Boost's state limit, another thread's small search and its
/// invalid pattern both return, and each thread keeps its own error message (the wrapper's
/// `g_exceptionMessage`, `BoostRegExSearch.cxx:274`, is per thread).
#[test]
fn a_capped_find_does_not_hold_up_another_thread() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    let started = Arc::new(AtomicBool::new(false));
    let finished = Arc::new(AtomicUsize::new(0));
    let capped = {
        let (started, finished) = (started.clone(), finished.clone());
        std::thread::spawn(move || {
            let text = "a".repeat(30);
            (0..2)
                .map(|_| {
                    let mut doc = SearchDocument::new(&text);
                    started.store(true, Ordering::SeqCst);
                    let started = Instant::now();
                    let result = doc.find("(a+)+b", 0, 30, FIND_NEXT);
                    finished.fetch_add(1, Ordering::SeqCst);
                    (result, started.elapsed())
                })
                .collect::<Vec<_>>()
        })
    };
    while !started.load(Ordering::SeqCst) {
        std::thread::yield_now();
    }
    // Inside Boost by now: the capped find takes far longer (measured below).
    std::thread::sleep(Duration::from_millis(50));
    let begun = Instant::now();
    let mut doc = SearchDocument::new("x");
    let small = doc.find("x", 0, 1, FindFlags::default());
    let invalid = doc.find("(", 0, 1, FindFlags::default());
    let waited = begun.elapsed();
    let finished_by_then = finished.load(Ordering::SeqCst);

    let results = capped.join().expect("the capped thread");
    for (result, elapsed) in &results {
        match result {
            Err(Error::InvalidRegex(message)) => {
                assert!(message.contains("complexity"), "{message}")
            }
            other => panic!("{other:?}"),
        }
        assert!(
            *elapsed > Duration::from_millis(100),
            "a capped find took only {elapsed:?}, too short to overlap"
        );
    }
    assert_eq!(small, Ok(Some(0..1)));
    match invalid {
        Err(Error::InvalidRegex(message)) => {
            assert!(!message.contains("complexity"), "{message}")
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        finished_by_then, 0,
        "the small search waited {waited:?}, for {finished_by_then} capped finds ({results:?})"
    );
}
