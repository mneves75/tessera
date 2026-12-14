//! Ticket 2 of docs/specs/m1-encodings/plan.md: Unicode modes and the EOL model (ENC-LOAD-1,
//! ENC-EOL-1, ENC-SAVE-1). Expected text and formats are derived by hand from the fixtures' bytes
//! and Notepad++'s code, never from this encoder.

use npp_core::codepage::CodePage;
use npp_core::doc::{
    DecodeError, EncodeError, Encoding, Eol, Format, UniMode, bom_mode, decode, determine_encoding,
    encode,
};

fn page(number: u32) -> CodePage {
    CodePage::new(number).expect("a table code page")
}

fn fixture(name: &str) -> Vec<u8> {
    let path = format!("{}/tests/fixtures/e2/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(&path).unwrap_or_else(|error| panic!("{path}: {error}"))
}

fn utf8_format(eol: Option<Eol>, exceptions: Vec<(usize, Eol)>) -> Format {
    Format {
        mode: UniMode::Utf8NoBom,
        code_page: None,
        eol,
        exceptions,
    }
}

fn decoded(bytes: &[u8], code_page: Option<CodePage>) -> (String, Format) {
    let encoding = code_page.map_or(Encoding::Undecided, Encoding::CodePage);
    decode(bytes, encoding).unwrap_or_else(|error| panic!("{bytes:x?}: {error}"))
}

#[test]
fn e2_unicode_fixtures_round_trip() {
    use Eol::{Mac, Unix, Windows};
    let with_code_page = |cp: u32, eol: Option<Eol>| Format {
        code_page: Some(page(cp)),
        ..utf8_format(eol, vec![])
    };
    let cases: Vec<(&str, Option<u32>, &str, Format)> = vec![
        ("01-lf.txt", None, "a\nb\n", utf8_format(Some(Unix), vec![])),
        (
            "02-crlf.txt",
            None,
            "a\nb\n",
            utf8_format(Some(Windows), vec![]),
        ),
        (
            "03-mixed-crlf-first.txt",
            None,
            "a\nb\nc\n",
            utf8_format(Some(Windows), vec![(3, Unix)]),
        ),
        (
            "04-mixed-lf-first.txt",
            None,
            "a\nb\nc\n",
            utf8_format(Some(Unix), vec![(3, Windows)]),
        ),
        (
            "05-cr-only.txt",
            None,
            "a\nb\nc\n",
            utf8_format(Some(Mac), vec![]),
        ),
        (
            "06-no-final-newline.txt",
            None,
            "last line",
            utf8_format(None, vec![]),
        ),
        (
            "07-cp1252.txt",
            Some(1252),
            "café naïve résumé\n",
            with_code_page(1252, Some(Windows)),
        ),
        (
            "08-invalid-utf8.txt",
            Some(1252),
            "ok Ã( end ÿ\n",
            with_code_page(1252, Some(Unix)),
        ),
        (
            "10-utf16le-bom.txt",
            None,
            "a\n",
            Format {
                mode: UniMode::Utf16Le,
                ..utf8_format(Some(Unix), vec![])
            },
        ),
        (
            "11-utf8-bom.txt",
            None,
            "a\n",
            Format {
                mode: UniMode::Utf8,
                ..utf8_format(Some(Unix), vec![])
            },
        ),
        (
            "12-shift-jis.txt",
            Some(932),
            "あいうえお\n",
            with_code_page(932, Some(Unix)),
        ),
        (
            "13-utf16le-nobom.txt",
            None,
            "ab\n",
            Format {
                mode: UniMode::Utf16LeNoBom,
                ..utf8_format(Some(Unix), vec![])
            },
        ),
        (
            "14-one-latin1-byte.txt",
            Some(1252),
            "é\n",
            with_code_page(1252, Some(Unix)),
        ),
        ("15-empty.txt", None, "", utf8_format(None, vec![])),
        (
            "16-lf-then-lone-cr.txt",
            None,
            "x\n\n",
            utf8_format(Some(Unix), vec![(2, Mac)]),
        ),
    ];
    for (name, code_page, text, format) in &cases {
        let bytes = fixture(name);
        let (decoded_text, decoded_format) = decoded(&bytes, code_page.map(page));
        assert_eq!(&decoded_text, text, "{name}");
        assert!(!decoded_text.contains('\r'), "{name}");
        assert_eq!(&decoded_format, format, "{name}");
        assert_eq!(
            encode(&decoded_text, &decoded_format).expect(name),
            bytes,
            "{name}"
        );
    }

    // Fixture 09 (`61 00 62 0A`): bytes only (plan, decisions taken). Whatever the ported
    // statistics test answers, the mode it leads to writes the same bytes back.
    let bytes = fixture("09-embedded-nul.txt");
    let (text, format) = match decode(&bytes, Encoding::Undecided) {
        Err(DecodeError::NeedsCodePage) => decoded(&bytes, Some(page(1252))),
        other => other.expect("09 decodes"),
    };
    assert_eq!(encode(&text, &format).expect("09 encodes"), bytes);
    assert_eq!(cases.len() + 1, 16);
}

#[test]
fn code_page_fixtures_need_a_code_page() {
    for name in [
        "07-cp1252.txt",
        "08-invalid-utf8.txt",
        "12-shift-jis.txt",
        "14-one-latin1-byte.txt",
    ] {
        assert_eq!(
            decode(&fixture(name), Encoding::Undecided),
            Err(DecodeError::NeedsCodePage),
            "{name}"
        );
    }
}

#[test]
fn new_break_takes_the_eol_mode() {
    // The EOL mode is the first break (Buffer.cpp:2301, 2213, 1154-1156) and Scintilla inserts it
    // (SCI_SETEOLMODE, ScintillaEditView.cpp:2473): in a file whose first break is CR LF and most
    // breaks are LF, a typed line break is CR LF, and every original break keeps its bytes.
    let bytes = b"a\r\nb\nc\nd\n";
    let (text, format) = decoded(bytes, None);
    assert_eq!(format.eol, Some(Eol::Windows));
    assert_eq!(
        format.exceptions,
        vec![(3, Eol::Unix), (5, Eol::Unix), (7, Eol::Unix)]
    );
    assert_eq!(encode(&text, &format).expect("encodes"), bytes);
    let typed = text + "e\n";
    assert_eq!(
        encode(&typed, &format).expect("encodes"),
        b"a\r\nb\nc\nd\ne\r\n"
    );

    // Every mix of three endings over up to six breaks: the exceptions are exactly the breaks
    // unlike the first, and the bytes come back.
    let endings = [(Eol::Windows, "\r\n"), (Eol::Unix, "\n"), (Eol::Mac, "\r")];
    for breaks in 1..=6u32 {
        for combination in 0..3usize.pow(breaks) {
            let mut bytes = Vec::new();
            let mut kinds = Vec::new();
            let mut code = combination;
            for line in 0..breaks {
                bytes.push(b'a' + line as u8);
                bytes.extend_from_slice(endings[code % 3].1.as_bytes());
                kinds.push(endings[code % 3].0);
                code /= 3;
            }
            let (text, format) = decoded(&bytes, None);
            assert_eq!(format.eol, Some(kinds[0]), "{bytes:x?}");
            let unlike = kinds.iter().filter(|&&kind| kind != kinds[0]).count();
            assert_eq!(format.exceptions.len(), unlike, "{bytes:x?}");
            assert_eq!(encode(&text, &format).expect("encodes"), bytes);
        }
    }
}

#[test]
fn cr_lf_split_by_the_block_boundary_is_mac() {
    // getEOLFormatForm runs on each 131,076-byte block (Buffer.cpp:56, 2300-2301): a CR that ends
    // block one is Mac (Buffer.cpp:73-79) though the next block opens with its LF.
    let block = npp_core::codepage::BLOCK_SIZE;
    let mut bytes = vec![b'a'; block - 1];
    bytes.extend_from_slice(b"\r\nb\n");
    for code_page in [None, Some(page(1252))] {
        let (text, format) = decoded(&bytes, code_page);
        assert_eq!(format.eol, Some(Eol::Mac), "{code_page:?}");
        assert_eq!(
            format.exceptions,
            vec![(block - 1, Eol::Windows), (block + 1, Eol::Unix)]
        );
        assert_eq!(encode(&text, &format).expect("encodes"), bytes);
    }

    // UTF-16 LE with BOM: block one is the BOM and 65,537 units, the last of them CR.
    let mut wide = vec![0xFF, 0xFE];
    for unit in std::iter::repeat_n(b'a', (block - 2) / 2 - 1).chain(*b"\r\nb\n") {
        wide.extend_from_slice(&[unit, 0]);
    }
    let (text, format) = decoded(&wide, None);
    assert_eq!(format.eol, Some(Eol::Mac));
    assert_eq!(encode(&text, &format).expect("encodes"), wide);

    // One byte earlier the pair is inside block one: Windows.
    let mut whole = vec![b'a'; block - 2];
    whole.extend_from_slice(b"\r\nb\n");
    assert_eq!(decoded(&whole, None).1.eol, Some(Eol::Windows));
}

#[test]
fn cr_only_file_is_mac() {
    let (text, format) = decoded(b"one\rtwo\r", None);
    assert_eq!(text, "one\ntwo\n");
    assert_eq!(format.eol, Some(Eol::Mac));
    assert!(format.exceptions.is_empty());
    assert_eq!(
        encode("one\ntwo\nthree\n", &format).expect("encodes"),
        b"one\rtwo\rthree\r"
    );
}

#[test]
fn lone_cr_after_lf_is_its_own_break() {
    // `\n\r` is LF then CR; `\r\r\n` is CR then CR LF (getEOLFormatForm, Buffer.cpp:69-93).
    let (text, format) = decoded(b"a\n\rb", None);
    assert_eq!(text, "a\n\nb");
    assert_eq!(format.eol, Some(Eol::Unix));
    assert_eq!(format.exceptions, vec![(2, Eol::Mac)]);

    let (text, format) = decoded(b"a\r\r\nb", None);
    assert_eq!(text, "a\n\nb");
    assert_eq!(format.eol, Some(Eol::Mac));
    assert_eq!(format.exceptions, vec![(2, Eol::Windows)]);
    assert_eq!(encode(&text, &format).expect("encodes"), b"a\r\r\nb");
}

#[test]
fn mixed_breaks_keep_their_bytes() {
    // EncodingTests.mixedLineBreaksKeepTheirBytes and firstLineBreakDecidesTheEOLType.
    let bytes = b"windows\r\nunix\nmac\rend";
    let (text, format) = decoded(bytes, None);
    assert_eq!(text, "windows\nunix\nmac\nend");
    assert_eq!(format.eol, Some(Eol::Windows));
    assert_eq!(encode(&text, &format).expect("encodes"), bytes);

    assert_eq!(decoded(b"a\r\nb\nc\r", None).1.eol, Some(Eol::Windows));
    assert_eq!(decoded(b"a\nb\r\nc", None).1.eol, Some(Eol::Unix));
    assert_eq!(decoded(b"a\rb\r\nc", None).1.eol, Some(Eol::Mac));
    assert_eq!(decoded(b"no break at all", None).1.eol, None);
}

#[test]
fn eol_is_detected_on_converted_text_for_unicode_files() {
    let bytes = [b'a', 0, b'\r', 0, b'\n', 0, b'b', 0, b'\n', 0];
    let (text, format) = decoded(&bytes, None);
    assert_eq!(format.mode, UniMode::Utf16LeNoBom);
    assert_eq!(text, "a\nb\n");
    assert_eq!(format.eol, Some(Eol::Windows));
    assert_eq!(encode(&text, &format).expect("encodes"), bytes);
}

#[test]
fn unicode_modes_round_trip() {
    // EncodingTests.saveRoundTripsExactly, with UTF-16 bytes written out by hand.
    let accented = "héllo\r\nwörld\r\n";
    let utf16le: Vec<u8> = [
        0x68, 0xE9, 0x6C, 0x6C, 0x6F, 0x0D, 0x0A, 0x77, 0xF6, 0x72, 0x6C, 0x64, 0x0D, 0x0A,
    ]
    .iter()
    .flat_map(|&unit| [unit, 0])
    .collect();
    let utf16be: Vec<u8> = utf16le
        .chunks(2)
        .flat_map(|pair| [pair[1], pair[0]])
        .collect();
    let cases: Vec<(Vec<u8>, UniMode)> = vec![
        (
            [&[0xEF, 0xBB, 0xBF][..], accented.as_bytes()].concat(),
            UniMode::Utf8,
        ),
        (accented.as_bytes().to_vec(), UniMode::Utf8NoBom),
        ([&[0xFE, 0xFF][..], &utf16be].concat(), UniMode::Utf16Be),
        ([&[0xFF, 0xFE][..], &utf16le].concat(), UniMode::Utf16Le),
        (utf16le.clone(), UniMode::Utf16LeNoBom),
    ];
    for (bytes, mode) in cases {
        let (text, format) = decoded(&bytes, None);
        assert_eq!(format.mode, mode);
        assert_eq!(text, "héllo\nwörld\n");
        assert_eq!(format.eol, Some(Eol::Windows));
        assert_eq!(encode(&text, &format).expect("encodes"), bytes, "{mode:?}");
    }

    // UTF-16 BE without BOM is never detected (Utf8_16.cpp:255-261), and a pair survives.
    assert_eq!(
        decode(&[0x00, 0x68, 0x00, 0x65], Encoding::Undecided),
        Err(DecodeError::NeedsCodePage)
    );
    let emoji = [0xFF, 0xFE, 0x3D, 0xD8, 0x00, 0xDE, 0x0A, 0x00];
    assert_eq!(decoded(&emoji, None).0, "😀\n");
}

#[test]
fn a_bom_overrides_the_code_page() {
    // Buffer.cpp:2252-2257: a BOM erases the encoding.
    let (text, format) = decoded(&[0xEF, 0xBB, 0xBF, 0xC3, 0xA9], Some(page(1252)));
    assert_eq!(text, "é");
    assert_eq!((format.mode, format.code_page), (UniMode::Utf8, None));
}

#[test]
fn a_code_page_is_used_without_a_utf8_check() {
    let (text, format) = decoded("é".as_bytes(), Some(page(1252)));
    assert_eq!(text, "Ã©");
    assert_eq!(format.code_page, Some(page(1252)));
}

#[test]
fn detection_follows_utf8_16() {
    assert_eq!(bom_mode(&[0xFE, 0xFF]), UniMode::Utf16Be);
    assert_eq!(bom_mode(&[0xEF, 0xBB]), UniMode::Uni8Bit);
    assert_eq!(determine_encoding(b"plain"), UniMode::Uni7Bit);
    assert_eq!(determine_encoding("日本".as_bytes()), UniMode::Utf8NoBom);
    assert_eq!(determine_encoding(&[0x61, 0x00, 0x62]), UniMode::Uni8Bit);
    assert_eq!(determine_encoding(&[0xE6, 0x97]), UniMode::Uni8Bit);
    assert_eq!(
        determine_encoding(b"h\0e\0l\0l\0o\0"),
        UniMode::Utf16LeNoBom
    );
}

#[test]
fn unrepresentable_input_is_an_error_not_a_guess() {
    assert_eq!(
        decode(&[0x61, 0xFF], Encoding::Undecided),
        Err(DecodeError::NeedsCodePage)
    );
    assert_eq!(
        decode(&[0xEF, 0xBB, 0xBF, 0x61, 0xFF], Encoding::Undecided),
        Err(DecodeError::InvalidUtf8 { offset: 4 })
    );
    // Odd length, lone high surrogate, lone low surrogate.
    assert_eq!(
        decode(&[0xFF, 0xFE, 0x61, 0x00, 0x62], Encoding::Undecided),
        Err(DecodeError::MalformedUtf16 { offset: 4 })
    );
    assert_eq!(
        decode(&[0xFF, 0xFE, 0x00, 0xD8, 0x61, 0x00], Encoding::Undecided),
        Err(DecodeError::MalformedUtf16 { offset: 2 })
    );
    assert_eq!(
        decode(&[0xFF, 0xFE, 0x61, 0x00, 0x00, 0xDC], Encoding::Undecided),
        Err(DecodeError::MalformedUtf16 { offset: 4 })
    );
}

#[test]
fn encode_refuses_what_it_cannot_write_faithfully() {
    let format = utf8_format(Some(Eol::Unix), vec![(1, Eol::Mac)]);
    assert_eq!(
        encode("ab\n", &format),
        Err(EncodeError::ExceptionNotABreak { offset: 1 })
    );
    assert_eq!(
        encode("ab", &format),
        Err(EncodeError::ExceptionNotABreak { offset: 1 })
    );
    let unsorted = utf8_format(Some(Eol::Unix), vec![(3, Eol::Mac), (1, Eol::Mac)]);
    assert_eq!(
        encode("a\nb\nc", &unsorted),
        Err(EncodeError::ExceptionNotABreak { offset: 1 })
    );
    assert_eq!(
        encode("a\rb", &utf8_format(None, vec![])),
        Err(EncodeError::CarriageReturn { offset: 1 })
    );
    let mixed = Format {
        mode: UniMode::Utf16Le,
        code_page: Some(page(1252)),
        ..utf8_format(None, vec![])
    };
    assert_eq!(
        encode("a", &mixed),
        Err(EncodeError::CodePageWithUnicodeMode(UniMode::Utf16Le))
    );
}

#[test]
fn code_page_text_saves_with_best_fit() {
    let format = Format {
        code_page: Some(page(1252)),
        ..utf8_format(Some(Eol::Windows), vec![])
    };
    assert_eq!(encode("Ā\n", &format).expect("encodes"), [0x41, 0x0D, 0x0A]);
}

#[test]
fn the_first_block_decides_the_mode() {
    // determineEncoding sees the first 131,076 bytes only (Buffer.cpp:56, 2248-2268).
    let block = npp_core::codepage::BLOCK_SIZE;
    let mut ascii_then_latin1 = vec![b'a'; block];
    ascii_then_latin1.push(0xE9);
    assert_eq!(
        decode(&ascii_then_latin1, Encoding::Undecided),
        Err(DecodeError::InvalidUtf8 { offset: block })
    );

    // Block one ends inside the character, which Utf8_16 judges invalid (ENC-EX-5 is ticket 4's).
    let mut cut = vec![b'a'; block - 1];
    cut.extend_from_slice("😀\n".as_bytes());
    assert_eq!(
        decode(&cut, Encoding::Undecided),
        Err(DecodeError::NeedsCodePage)
    );
}

proptest::proptest! {
    #[test]
    fn line_breaks_keep_byte_offsets_across_adjacent_terminators(
        body in "[aéα中🦀\\x00\\r\\n]{0,300}",
    ) {
        // A BOM fixes the encoding even for NULs. Offsets refer to normalized UTF-8 bytes.
        let bytes = format!("\u{feff}{body}").into_bytes();
        let (text, format) = decoded(&bytes, None);
        let mut expected = String::new();
        let mut base = None;
        let mut exceptions = Vec::new();
        let mut chars = body.chars().peekable();
        while let Some(c) = chars.next() {
            let ending = match c {
                '\r' if chars.next_if_eq(&'\n').is_some() => Eol::Windows,
                '\r' => Eol::Mac,
                '\n' => Eol::Unix,
                _ => { expected.push(c); continue; }
            };
            if *base.get_or_insert(ending) != ending {
                exceptions.push((expected.len(), ending));
            }
            expected.push('\n');
        }
        proptest::prop_assert_eq!(&text, &expected);
        proptest::prop_assert_eq!(format.eol, base);
        proptest::prop_assert_eq!(&format.exceptions, &exceptions);
        proptest::prop_assert_eq!(encode(&text, &format).expect("encode"), bytes);
    }
}

proptest::proptest! {
    // Old column-edit arithmetic is a simple oracle for a sorted, disjoint batch.
    #[test]
    fn column_edits_preserve_unreplaced_line_endings(
        steps in proptest::collection::vec((0..6usize, 0..4usize, "[aé中]{0,5}"), 0..60),
        offsets in proptest::collection::btree_set(0..300usize, 0..60)
    ) {
        let mut cursor = 0;
        let edits: Vec<_> = steps.into_iter().map(|(gap, len, text)| {
            cursor += gap;
            let start = cursor;
            cursor += len;
            (start..cursor, text)
        }).collect();
        let breaks: Vec<_> = offsets.into_iter().map(|at|
            (at, if at % 2 == 0 { Eol::Windows } else { Eol::Mac })
        ).collect();
        let expected: Vec<_> = breaks.iter().filter_map(|&(at, eol)| {
            if edits.iter().any(|(range, _)| range.contains(&at)) {
                return None;
            }
            let shifted = edits.iter().filter(|(range, _)| range.end <= at)
                .fold(at, |pos, (range,text)| pos + text.len() - range.len());
            Some((shifted, eol))
        }).collect();
        let applied = npp_core::doc::Applied::of_edits(edits, &breaks);
        proptest::prop_assert_eq!(applied.exceptions, expected);
    }

    #[test]
    fn one_edit_matches_scalar_prefix_suffix(
        prefix in proptest::sample::select(vec![0, 1, 509, 510, 511, 512, 513, 1023, 1024]),
        suffix in proptest::sample::select(vec![0, 1, 509, 510, 511, 512, 513, 1023, 1024]),
        before in "[xáé£中界β🦀😀🙏\x00\r\n]{0,40}",
        after in "[xáé£中界β🦀😀🙏\x00\r\n]{0,40}",
    ) {
        let left = "x".repeat(prefix);
        let right = "y".repeat(suffix);
        let old = format!("{left}{before}{right}");
        let new = format!("{left}{after}{right}");
        let start: usize = old.chars().zip(new.chars()).take_while(|(a, b)| a == b)
            .map(|(c, _)| c.len_utf8()).sum();
        let tail: usize = old[start..].chars().rev().zip(new[start..].chars().rev())
            .take_while(|(a, b)| a == b).map(|(c, _)| c.len_utf8()).sum();
        let (range, replacement) = npp_core::doc::one_edit(&old, &new);
        proptest::prop_assert_eq!(&range, &(start..old.len() - tail));
        proptest::prop_assert_eq!(&replacement, &new[start..new.len() - tail]);
        let mut edited = old;
        edited.replace_range(range, &replacement);
        proptest::prop_assert_eq!(edited, new);
    }
}
