//! Fixtures worked by hand from `Notepad_plus.cpp` at v8.9.9. `«` marks the anchor and `»` the
//! caret; a lone `»` is an empty selection. Symbols are langs.model.xml's.

use super::*;

const C: Symbols = Symbols {
    line: "//",
    start: "/*",
    end: "*/",
    quirk: Quirk::None,
};
const HTML: Symbols = Symbols {
    line: "",
    start: "<!--",
    end: "-->",
    quirk: Quirk::None,
};
const PYTHON: Symbols = Symbols {
    line: "#",
    start: "",
    end: "",
    quirk: Quirk::None,
};
const BATCH: Symbols = Symbols {
    line: "REM",
    start: "",
    end: "",
    quirk: Quirk::None,
};
const BAANC: Symbols = Symbols {
    line: "|",
    start: "",
    end: "",
    quirk: Quirk::BaanC,
};
const FORTRAN77: Symbols = Symbols {
    line: "C",
    start: "",
    end: "",
    quirk: Quirk::Fortran77,
};
const NONE: Symbols = Symbols {
    line: "",
    start: "",
    end: "",
    quirk: Quirk::None,
};

fn parse(marked: &str) -> (String, Selection) {
    let mut text = String::new();
    let (mut anchor, mut caret) = (None, None);
    for ch in marked.chars() {
        match ch {
            '«' => anchor = Some(text.len()),
            '»' => caret = Some(text.len()),
            _ => text.push(ch),
        }
    }
    let caret = caret.expect("a caret marker");
    (
        text,
        Selection {
            anchor: anchor.unwrap_or(caret),
            caret,
        },
    )
}

fn mark(text: &str, selection: Selection) -> String {
    let mut out = String::new();
    for (i, ch) in text.char_indices().chain([(text.len(), '\0')]) {
        if i == selection.anchor && selection.anchor != selection.caret {
            out.push('«');
        }
        if i == selection.caret {
            out.push('»');
        }
        if ch != '\0' {
            out.push(ch);
        }
    }
    out
}

#[derive(Clone, Copy)]
enum Command {
    Block(BlockMode),
    Stream,
    StreamUncomment,
}

/// Runs `command`; `None` in `expected` means Notepad++ changes nothing and leaves the
/// selections alone.
fn check(command: Command, symbols: Symbols, input: &str, expected: Option<&str>) {
    let (text, selection) = parse(input);
    let outcome = match command {
        Command::Block(mode) => block_comment(&text, symbols, selection, mode),
        Command::Stream => stream_comment(&text, symbols, selection),
        Command::StreamUncomment => stream_uncomment(&text, symbols, selection),
    };
    let after = apply(&text, &outcome.edits);
    match expected {
        None => {
            assert_eq!(outcome, Outcome::default(), "{input:?}");
        }
        Some(expected) => {
            let selection = outcome
                .selection
                .unwrap_or_else(|| panic!("{input:?}: no selection set"));
            assert_eq!(mark(&after, selection), expected, "{input:?}");
        }
    }
}

const TOGGLE: Command = Command::Block(BlockMode::Toggle);
const SET: Command = Command::Block(BlockMode::Comment);
const UNCOMMENT: Command = Command::Block(BlockMode::Uncomment);

#[test]
fn block_toggle() {
    let cases: &[(Symbols, &str, &str)] = &[
        // One line, empty selection: "// " goes at the indent, the caret follows.
        (C, "in»t x;", "// in»t x;"),
        (C, "// in»t x;", "in»t x;"),
        // No space after the symbol: two bytes go.
        (C, "//in»t", "in»t"),
        // Indentation stays in front.
        (C, "    «foo\n    bar»", "    // «foo\n    // bar»"),
        // Toggle decides per line.
        (C, "«// a\nb»", "«a\n// b»"),
        // Empty and blank lines are skipped.
        (C, "«a\n\n  \nb»", "// «a\n\n  \n// b»"),
        // A selection ending at column 0 leaves that line alone.
        (C, "«a\nb\n»c", "// «a\n// b\n»c"),
        (C, "«a\r\nb»", "// «a\r\n// b»"),
        (C, "«a\r\n»b", "// «a\r\n»b"),
        (C, "«a\rb»", "// «a\r// b»"),
        // Case-insensitive, three bytes compared: "remark" loses "rem".
        (BATCH, "rem foo»", "foo»"),
        (BATCH, "remark»", "ark»"),
        // No line symbol: each line is wrapped in the stream symbols.
        (HTML, "a»b", "<!-- a»b -->"),
        (HTML, "<!-- a»b -->", "a»b"),
        (HTML, "  «a\nb»", "  <!-- «a -->\n<!-- b» -->"),
        // BaanC: no space, at line start, a "| " keeps its space.
        (BAANC, "|  a»", "  a»"),
        (BAANC, "| a»", " a»"),
        // Fortran 77: at line start, with the space.
        (FORTRAN77, "   x»", "C    x»"),
        (FORTRAN77, "C    x»", "   x»"),
    ];
    for &(symbols, input, expected) in cases {
        check(TOGGLE, symbols, input, Some(expected));
    }
}

#[test]
fn block_comment_set() {
    let cases: &[(Symbols, &str, &str)] = &[
        (C, "// »a", "// // »a"),
        // The caret at the start stays at the start.
        (C, "»a\nb«", "// »a\n// b«"),
        (C, "«a\nb»", "// «a\n// b»"),
        // A stream-wrapped last line selected to the next line's column 0.
        (HTML, "«ab\n»c", "<!-- «ab -->\n»c"),
        (HTML, "<!-- a»b -->", "<!-- <!-- a»b --> -->"),
        // BaanC comments empty lines too.
        (BAANC, "  «a\n\n  b»", "|  «a\n|\n|  b»"),
        // Only empty lines: nothing to comment, the selection is still set.
        (C, "«\n\n»", "«\n\n»"),
    ];
    for &(symbols, input, expected) in cases {
        check(SET, symbols, input, Some(expected));
    }
}

#[test]
fn block_uncomment() {
    let cases: &[(Symbols, &str, &str)] = &[
        (C, "// »a", "»a"),
        // The end lands in the removed symbol of a line at column 0: one past it.
        (C, "«// a\n/»/ b", "«a\nb»"),
        (C, "  «// a\n  // b»", "  «a\n  b»"),
        // Only commented lines lose a symbol.
        (C, "«// a\nb»", "«a\nb»"),
        (C, "«a\r\n// b»", "«a\r\nb»"),
        // Nothing to uncomment by line: the stream comment around the caret goes.
        (C, "/* a»b */", "a»b"),
        // Nothing at all: the selection is still reset.
        (C, "a»b", "a»b"),
        // No line symbol: straight to the stream uncomment.
        (HTML, "<!-- a»b -->", "a»b"),
        (PYTHON, "# a»b", "a»b"),
    ];
    for &(symbols, input, expected) in cases {
        check(UNCOMMENT, symbols, input, Some(expected));
    }
    // HTML with nothing to uncomment returns before touching the selection.
    check(UNCOMMENT, HTML, "a»b", None);
}

#[test]
fn block_advanced_uncomment_edges() {
    // Safety deviation from Notepad++ (`:5729-5733`): Notepad++ allows start and end delimiters
    // to overlap on lines shorter than `start.len() + end.len()` (e.g. `"/*/"`, `"<!-->"`),
    // which panics on UTF-8 boundaries (`"é\n<!-->"`) and corrupts line 1 (`"a\n<!-->"`).
    // Tessera requires non-overlapping delimiters, so `"/*/"` is treated as uncommented and
    // wrapped on Toggle rather than partially deleted across line boundaries.
    check(TOGGLE, C_STREAM_ONLY, "/*/»", Some("/* /*/» */"));
    check(TOGGLE, C_STREAM_ONLY, "  /*/»", Some("  /* /*/» */"));
    check(TOGGLE, HTML, "é\n<!-->»", Some("é\n<!-- <!-->» -->"));
    check(TOGGLE, HTML, "a\n<!-->»", Some("a\n<!-- <!-->» -->"));
    check(UNCOMMENT, HTML, "é\n<!-->»", None);
    check(UNCOMMENT, HTML, "a\n<!-->»", None);
}

const C_STREAM_ONLY: Symbols = Symbols {
    line: "",
    start: "/*",
    end: "*/",
    quirk: Quirk::None,
};

#[test]
fn stream_comment_fixtures() {
    let cases: &[(Symbols, &str, &str)] = &[
        (C, "a «bc» d", "a /* «bc» */ d"),
        (C, "a »bc« d", "a /* »bc« */ d"),
        // No selection: the line from its indent to its end.
        (C, "  a»b", "  /* «ab» */"),
        (C, "  a»b\r\nc", "  /* «ab» */\r\nc"),
        (C, "»", "/* » */"),
        (C, "«a\r\nb»", "/* «a\r\nb» */"),
        // Already commented: wrapped again.
        (C, "«/* a */»", "/* «/* a */» */"),
        // No stream symbols: a line comment.
        (PYTHON, "a»b", "# a»b"),
    ];
    for &(symbols, input, expected) in cases {
        check(Command::Stream, symbols, input, Some(expected));
    }
    check(Command::Stream, NONE, "a»b", None);
}

#[test]
fn stream_uncomment_fixtures() {
    let cases: &[(Symbols, &str, &str)] = &[
        (C, "/* a»b */", "a»b"),
        // No spaces inside: only the symbols go.
        (C, "/*a»b*/", "a»b"),
        // The caret right after the start symbol and right before the end symbol.
        // A negative end in `SCI_SETSEL` selects to the end of the document.
        (C, "/*» x */", "«x»"),
        (C, "/* x »*/", "x»"),
        // Nested: one level per pass until none is around the caret.
        (C, "/* a /* b»c */ d */", "a b»c d"),
        // Starting inside, ending after.
        (C, "/* a«b */ c»d", "a«b c»d"),
        // A whole comment inside the selection.
        (C, "«x /* a */ y»", "«x a y»"),
        // Case-insensitive.
        (
            Symbols {
                line: "",
                start: "BEGINC",
                end: "ENDC",
                quirk: Quirk::None,
            },
            "beginc a»b endc",
            "a»b",
        ),
        (HTML, "x <!-- a»b --> y", "x a»b y"),
        // A letter outside ASCII is a word character, so "*/" right after it starts a word.
        (C, "/* x»é*/", "x»é"),
        // A combining mark (Mn) is a word character too, and DEL a control, so space.
        (C, "/* x»e\u{301}*/", "x»e\u{301}"),
        (C, "/* x»\u{7f}*/", "x»\u{7f}"),
        // U+3000 is a space (Zs), so "*/" after it starts a word.
        (C, "/* x»\u{3000}*/", "x»\u{3000}"),
        // No stream symbols: the line uncomment.
        (PYTHON, "# a»b", "a»b"),
    ];
    for &(symbols, input, expected) in cases {
        check(Command::StreamUncomment, symbols, input, Some(expected));
    }
    let untouched: &[(Symbols, &str)] = &[
        (C, "a»b"),
        // Word start: "*/" after ")" is not found.
        (C, "/*»f()*/"),
        // The caret inside the start symbol finds nothing before it.
        (C, "/»* x */"),
        // An end with no start.
        (C, "a »b */"),
        // "。" is punctuation (Po), like "*", so "*/" after it is not at a word start.
        (C, "/* x»。*/"),
        // So is "→" (Sm).
        (C, "/* x»→*/"),
        (NONE, "/* a»b */"),
        // Python falls back to the line uncomment, which only resets the selection.
        (PYTHON, "a»b"),
    ];
    for &(symbols, input) in untouched {
        let expected = (symbols.line == "#").then_some(input);
        check(Command::StreamUncomment, symbols, input, expected);
    }
}

#[test]
fn edits_are_in_scintilla_order() {
    // undoStreamComment removes the end symbol first, then the start (`:9169-9181`).
    let (text, selection) = parse("/* a»b */");
    let outcome = stream_uncomment(&text, C, selection);
    let edits: Vec<_> = outcome
        .edits
        .iter()
        .map(|e| (e.range.clone(), e.text.as_str()))
        .collect();
    assert_eq!(edits, [(5..8, ""), (0..3, "")]);
    // The wrapped line comment inserts the start, then the end after it.
    let (text, selection) = parse("a»b");
    let outcome = block_comment(&text, HTML, selection, BlockMode::Toggle);
    let edits: Vec<_> = outcome
        .edits
        .iter()
        .map(|e| (e.range.clone(), e.text.as_str()))
        .collect();
    assert_eq!(edits, [(0..0, "<!-- "), (7..7, " -->")]);
}

#[test]
fn udl_symbols_are_extracted_as_notepad_plus_plus_does() {
    // A UDL Comments list as userDefineLang.xml stores it (`00` line, `03`/`04` stream).
    let list = "00// 01 02 03/* 04*/";
    assert_eq!(extract_symbol(b'0', b'0', list), "//");
    assert_eq!(extract_symbol(b'0', b'3', list), "/*");
    assert_eq!(extract_symbol(b'0', b'4', list), "*/");
    assert_eq!(extract_symbol(b'0', b'1', list), "");
    assert_eq!(extract_symbol(b'0', b'5', list), "");
    assert_eq!(
        extract_symbol(b'0', b'0', &format!("00{}", "x".repeat(200))).len(),
        127
    );
}

#[test]
fn edits_become_disjoint_ranges_of_the_original_text() {
    let edit = |range: Range<usize>, text: &str| Edit {
        range,
        text: text.to_string(),
    };
    // Forwards: the end symbol lands after the inserted start.
    let text = "ab";
    let edits = [edit(0..0, "<!-- "), edit(7..7, " -->")];
    let ranges = disjoint(text, &edits);
    assert_eq!(ranges, [(0..0, "<!-- ".into()), (2..2, " -->".into())]);
    // Backwards: the end symbol goes first.
    let text = "/* ab */";
    let edits = [edit(5..8, ""), edit(0..3, "")];
    assert_eq!(
        disjoint(text, &edits),
        [(0..3, String::new()), (5..8, String::new())]
    );
    // Any other order is one edit with the same result.
    let text = "abcdef";
    let edits = [edit(4..5, "X"), edit(1..2, "Y"), edit(5..6, "Z")];
    let ranges = disjoint(text, &edits);
    let mut rebuilt = text.to_string();
    for (range, new) in ranges.iter().rev() {
        rebuilt.replace_range(range.clone(), new);
    }
    assert_eq!(rebuilt, apply(text, &edits));
}
