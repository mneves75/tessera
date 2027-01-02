//! Ticket 4 of docs/specs/m1-encodings/plan.md: Notepad++'s load decision order (ENC-LOAD-1,
//! ENC-SYS-1, ENC-EX-1, ENC-EX-5). Expected answers come from chapter 05, the archived
//! `EncodingTests.swift` and Notepad++'s code, never from running `load`.

use npp_core::codepage::{BLOCK_SIZE, CodePage};
use npp_core::doc::{
    DecodeError, Encoding, Eol, LoadOptions, Loaded, UniMode, encode, encoding_from_name, load,
};

fn page(number: u32) -> CodePage {
    CodePage::new(number).expect("a table code page")
}

fn options(encoding: Encoding, autodetect: bool, default: u32) -> LoadOptions {
    LoadOptions {
        encoding,
        autodetect,
        default_code_page: page(default),
    }
}

/// Notepad++'s shipped settings: autodetect on; `default` stands for the locale's code page.
fn shipped(default: u32) -> LoadOptions {
    options(Encoding::Undecided, true, default)
}

fn loaded(bytes: &[u8], options: &LoadOptions) -> Loaded {
    load(bytes, options)
        .unwrap_or_else(|error| panic!("{:x?}: {error}", &bytes[..bytes.len().min(16)]))
}

fn fixture(name: &str) -> Vec<u8> {
    let path = format!("{}/tests/fixtures/e2/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(&path).unwrap_or_else(|error| panic!("{path}: {error}"))
}

/// "これは日本語のテキストです。文字コードの判定をテストしています。" as Shift-JIS, from
/// `iconv -f UTF-8 -t SHIFT-JIS` (EncodingTests.shiftJISIsDetectedAsCodePage932AndConvertedToUTF8).
const SHIFT_JIS: &[u8] = &[
    0x82, 0xB1, 0x82, 0xEA, 0x82, 0xCD, 0x93, 0xFA, 0x96, 0x7B, 0x8C, 0xEA, 0x82, 0xCC, 0x83, 0x65,
    0x83, 0x4C, 0x83, 0x58, 0x83, 0x67, 0x82, 0xC5, 0x82, 0xB7, 0x81, 0x42, 0x95, 0xB6, 0x8E, 0x9A,
    0x83, 0x52, 0x81, 0x5B, 0x83, 0x68, 0x82, 0xCC, 0x94, 0xBB, 0x92, 0xE8, 0x82, 0xF0, 0x83, 0x65,
    0x83, 0x58, 0x83, 0x67, 0x82, 0xB5, 0x82, 0xC4, 0x82, 0xA2, 0x82, 0xDC, 0x82, 0xB7, 0x81, 0x42,
];
const SHIFT_JIS_TEXT: &str = "これは日本語のテキストです。文字コードの判定をテストしています。";

/// Bytes uchardet reports as TIS-620 (EncodingTests.tis620DetectionIsIgnored).
const TIS_620: &[u8] = &[
    0xA1, 0xC3, 0xD1, 0xC8, 0xD4, 0xB4, 0xD5, 0x20, 0xCA, 0xD2, 0xC7, 0xD1, 0xC2, 0x20, 0xA1, 0xC3,
    0xD1, 0xC8, 0xB7, 0xD5, 0xE8, 0x20, 0xE0, 0xC3, 0xD2, 0xB7, 0xD3, 0xA1,
];

/// The code page a case expects.
#[derive(Clone, Copy)]
enum Page {
    None,
    Is(u32),
    /// The default code page the load was given (ENC-SYS-1).
    Default,
}

struct Case {
    name: &'static str,
    bytes: Vec<u8>,
    preset: Encoding,
    autodetect: bool,
    mode: UniMode,
    page: Page,
    /// The text under default 1252 and under default 932; None for bytes step 4 converts, whose
    /// text is the default code page's conversion (ENC-CP-1, ticket 3's tables).
    text: Option<[&'static str; 2]>,
    eol: Option<Eol>,
}

#[test]
fn load_order_follows_enc_load_1() {
    use Page::{Default, Is};
    let utf16le =
        |text: &str| -> Vec<u8> { text.encode_utf16().flat_map(u16::to_le_bytes).collect() };
    let same = |text: &'static str| Some([text, text]);
    let cases = vec![
        // Step 1: a BOM decides and clears any encoding (Buffer.cpp:2252-2257, Utf8_16.cpp:275).
        Case {
            name: "UTF-8 BOM",
            bytes: [&[0xEF, 0xBB, 0xBF][..], "héllo".as_bytes()].concat(),
            preset: Encoding::Undecided,
            autodetect: true,
            mode: UniMode::Utf8,
            page: Page::None,
            text: same("héllo"),
            eol: None,
        },
        Case {
            name: "UTF-8 BOM over a preset code page",
            bytes: [&[0xEF, 0xBB, 0xBF][..], "é\r\n".as_bytes()].concat(),
            preset: Encoding::CodePage(page(1252)),
            autodetect: false,
            mode: UniMode::Utf8,
            page: Page::None,
            text: same("é\n"),
            eol: Some(Eol::Windows),
        },
        Case {
            name: "UTF-16 BE BOM",
            bytes: vec![0xFE, 0xFF, 0x00, 0x61, 0x00, 0x62],
            preset: Encoding::Undecided,
            autodetect: true,
            mode: UniMode::Utf16Be,
            page: Page::None,
            text: same("ab"),
            eol: None,
        },
        Case {
            name: "UTF-16 LE BOM",
            bytes: vec![0xFF, 0xFE, 0x61, 0x00, 0x62, 0x00],
            preset: Encoding::Undecided,
            autodetect: false,
            mode: UniMode::Utf16Le,
            page: Page::None,
            text: same("ab"),
            eol: None,
        },
        // Step 2: uchardet when nothing is set and autodetect is on (Buffer.cpp:2258-2262).
        Case {
            name: "Shift-JIS detected",
            bytes: SHIFT_JIS.to_vec(),
            preset: Encoding::Undecided,
            autodetect: true,
            mode: UniMode::Utf8NoBom,
            page: Is(932),
            text: same(SHIFT_JIS_TEXT),
            eol: None,
        },
        Case {
            // detectCodepage drops TIS-620 (Buffer.cpp:1941), so step 4 decides.
            name: "TIS-620 ignored",
            bytes: TIS_620.to_vec(),
            preset: Encoding::Undecided,
            autodetect: true,
            mode: UniMode::Utf8NoBom,
            page: Default,
            text: None,
            eol: None,
        },
        Case {
            // A preset encoding skips uchardet (`else if (_encoding == -1)`, Buffer.cpp:2258).
            name: "preset code page",
            bytes: vec![0xCF, 0xF0, 0xE8, 0xE2, 0xE5, 0xF2],
            preset: Encoding::CodePage(page(1251)),
            autodetect: true,
            mode: UniMode::Utf8NoBom,
            page: Is(1251),
            text: same("Привет"),
            eol: None,
        },
        Case {
            // 65001 passes through and resolves to no code page (Buffer.cpp:2289-2291, 1171-1173).
            name: "preset UTF-8",
            bytes: "日本\n".as_bytes().to_vec(),
            preset: Encoding::Utf8,
            autodetect: false,
            mode: UniMode::Utf8NoBom,
            page: Page::None,
            text: same("日本\n"),
            eol: Some(Eol::Unix),
        },
        // Step 3: determineEncoding (Utf8_16.cpp:222-266) when uchardet gave nothing or was off.
        Case {
            name: "UTF-16 LE without BOM",
            bytes: utf16le("hello"),
            preset: Encoding::Undecided,
            autodetect: true,
            mode: UniMode::Utf16LeNoBom,
            page: Page::None,
            text: same("hello"),
            eol: None,
        },
        Case {
            name: "UTF-16 LE without BOM, autodetect off",
            bytes: utf16le("a\r\nb"),
            preset: Encoding::Undecided,
            autodetect: false,
            mode: UniMode::Utf16LeNoBom,
            page: Page::None,
            text: same("a\nb"),
            eol: Some(Eol::Windows),
        },
        Case {
            name: "valid UTF-8",
            bytes: "héllo — 日本語\n".as_bytes().to_vec(),
            preset: Encoding::Undecided,
            autodetect: true,
            mode: UniMode::Utf8NoBom,
            page: Page::None,
            text: same("héllo — 日本語\n"),
            eol: Some(Eol::Unix),
        },
        Case {
            name: "valid UTF-8, autodetect off",
            bytes: "naïve\r\n".as_bytes().to_vec(),
            preset: Encoding::Undecided,
            autodetect: false,
            mode: UniMode::Utf8NoBom,
            page: Page::None,
            text: same("naïve\n"),
            eol: Some(Eol::Windows),
        },
        Case {
            // uni7Bit takes the system code page, 65001 (Buffer.cpp:2321-2322, 1159-1175).
            name: "pure ASCII",
            bytes: b"plain ASCII text\n".to_vec(),
            preset: Encoding::Undecided,
            autodetect: true,
            mode: UniMode::Utf8NoBom,
            page: Page::None,
            text: same("plain ASCII text\n"),
            eol: Some(Eol::Unix),
        },
        Case {
            // Buffer.cpp:2203-2209: an empty file is UTF-8 in the UTF-8 system mode.
            name: "empty",
            bytes: vec![],
            preset: Encoding::Undecided,
            autodetect: true,
            mode: UniMode::Utf8NoBom,
            page: Page::None,
            text: same(""),
            eol: None,
        },
        // Step 4: not Unicode, so the default code page (Buffer.cpp:2333-2339).
        Case {
            // UTF-16 BE without BOM is never detected (Utf8_16.cpp:255-261).
            name: "UTF-16 BE without BOM",
            bytes: vec![0x00, 0x68, 0x00, 0x65, 0x00, 0x6C],
            preset: Encoding::Undecided,
            autodetect: true,
            mode: UniMode::Utf8NoBom,
            page: Default,
            text: same("\0h\0e\0l"),
            eol: None,
        },
        Case {
            // A NUL means not UTF-8 (Utf8_16.cpp:55-60).
            name: "NUL",
            bytes: vec![0x61, 0x00, 0x62],
            preset: Encoding::Undecided,
            autodetect: true,
            mode: UniMode::Utf8NoBom,
            page: Default,
            text: same("a\0b"),
            eol: None,
        },
        Case {
            name: "cp1252 bytes, autodetect off",
            bytes: vec![0x63, 0x61, 0x66, 0xE9, 0x0D, 0x0A],
            preset: Encoding::Undecided,
            autodetect: false,
            mode: UniMode::Utf8NoBom,
            page: Default,
            // 932: E9 leads a pair, CR is no trail, so one default unit and CR on its own (ENC-CP-1).
            text: Some(["café\n", "caf\u{30FB}\n"]),
            eol: Some(Eol::Windows),
        },
        Case {
            name: "Shift-JIS, autodetect off",
            bytes: SHIFT_JIS.to_vec(),
            preset: Encoding::Undecided,
            autodetect: false,
            mode: UniMode::Utf8NoBom,
            page: Default,
            text: None,
            eol: None,
        },
        Case {
            // ENC-EX-5 covers a cut sequence, not an invalid byte (EncodingTests
            // .aGenuinelyInvalidByteInBlockOneStillLoadsAsTheCodePage).
            name: "invalid byte ending block one",
            bytes: [vec![b'a'; BLOCK_SIZE - 1], vec![0xFF]].concat(),
            preset: Encoding::Undecided,
            autodetect: false,
            mode: UniMode::Utf8NoBom,
            page: Default,
            text: None,
            eol: None,
        },
    ];

    for (column, default) in [1252u32, 932].into_iter().enumerate() {
        for case in &cases {
            let label = format!("{} (default {default})", case.name);
            let Loaded { text, format, .. } =
                loaded(&case.bytes, &options(case.preset, case.autodetect, default));
            let expected = match case.text {
                Some(texts) => texts[column].to_owned(),
                None => page(default).decode(&case.bytes),
            };
            assert_eq!(text, expected, "{label}");
            assert_eq!(format.mode, case.mode, "{label}");
            let code_page = match case.page {
                Page::None => None,
                Is(number) => Some(page(number)),
                Default => Some(page(default)),
            };
            assert_eq!(format.code_page, code_page, "{label}");
            assert_eq!(format.eol, case.eol, "{label}");
        }
    }
}

#[test]
fn encoding_mapper_matches_notepad_plus_plus() {
    // EncodingMapper.cpp:131-147: "utf-8 utf8" first, then the alias table, case-insensitively.
    let cases: [(&str, Encoding); 14] = [
        ("UTF-8", Encoding::Utf8),
        ("utf8", Encoding::Utf8),
        ("Shift_JIS", Encoding::CodePage(page(932))),
        ("SHIFT_JIS", Encoding::CodePage(page(932))),
        ("windows-1252", Encoding::CodePage(page(1252))),
        ("WINDOWS-1251", Encoding::CodePage(page(1251))),
        ("gb18030", Encoding::CodePage(page(936))),
        ("Big5", Encoding::CodePage(page(950))),
        ("EUC-KR", Encoding::CodePage(page(51949))),
        // The mapper maps TIS-620; detectCodepage is what drops it (Buffer.cpp:1941).
        ("TIS-620", Encoding::CodePage(page(874))),
        // The alias is `koi8_r`; uchardet says `KOI8-R`.
        ("KOI8-R", Encoding::Undecided),
        ("EUC-JP", Encoding::Undecided),
        ("x-euc-tw", Encoding::Undecided),
        ("", Encoding::Undecided),
    ];
    for (name, encoding) in cases {
        assert_eq!(encoding_from_name(name), encoding, "{name:?}");
    }
}

#[test]
fn e2_all_16_round_trip() {
    // Every E2 fixture through load and then encode, byte-exact, as Notepad++ ships (autodetect
    // on) on a 1252 system.
    let folder = format!("{}/tests/fixtures/e2", env!("CARGO_MANIFEST_DIR"));
    let mut names: Vec<String> = std::fs::read_dir(&folder)
        .expect("the E2 fixtures")
        .map(|entry| {
            entry
                .expect("a fixture")
                .file_name()
                .into_string()
                .expect("a name")
        })
        .collect();
    names.sort();
    assert_eq!(names.len(), 16, "{names:?}");
    for name in &names {
        let bytes = fixture(name);
        let Loaded {
            text,
            format,
            lossless,
        } = loaded(&bytes, &shipped(1252));
        assert!(!text.contains('\r'), "{name}");
        assert!(lossless, "{name}");
        assert_eq!(
            encode(&text, &format).expect(name),
            bytes,
            "{name} as {format:?}"
        );
    }
}

#[test]
fn enc_eof_01_converts_the_dangling_byte_once() {
    // ENC-EX-1 (EncodingTests.trailingIncompleteDBCSCharacterIsConvertedLeniently): 61 62 82 in
    // Shift-JIS ends in a lead byte; it becomes one CPINFO default unit, U+30FB.
    let bytes = [0x61, 0x62, 0x82];
    for options in [
        options(Encoding::CodePage(page(932)), false, 1252),
        options(Encoding::Undecided, false, 932),
    ] {
        let Loaded {
            text,
            format,
            lossless,
        } = loaded(&bytes, &options);
        assert_eq!(text, "ab\u{30FB}", "{options:?}");
        // U+30FB saves as 81 45 in 932, not as the dangling 82: the load reports it.
        assert!(!lossless, "{options:?}");
        assert_eq!(format.code_page, Some(page(932)), "{options:?}");
    }
}

#[test]
fn enc_ex5_utf8_cut_by_block_one_loads_as_utf8() {
    // ENC-EX5-01/02: 131,075 `a` + F0 9F 98 80 0A. Block one (131,076 bytes) ends after F0, which
    // Utf8_16 judges invalid (Utf8_16.cpp:73-102); Tessera leaves it out of uchardet and the UTF-8
    // check because the file continues.
    let mut bytes = vec![b'a'; 131_075];
    bytes.extend_from_slice(&[0xF0, 0x9F, 0x98, 0x80, 0x0A]);
    assert_eq!(bytes.len(), 131_080);
    for default in [1252, 932] {
        for autodetect in [true, false] {
            let options = options(Encoding::Undecided, autodetect, default);
            let Loaded {
                text,
                format,
                lossless,
            } = loaded(&bytes, &options);
            assert_eq!(text.as_bytes(), &bytes[..], "{options:?}");
            assert_eq!(format.mode, UniMode::Utf8NoBom, "{options:?}");
            assert_eq!(format.code_page, None, "{options:?}");
            assert!(lossless, "{options:?}");
            assert_eq!(
                encode(&text, &format).expect("encodes"),
                bytes,
                "{options:?}"
            );
        }
    }

    // Each cut length: one, two and three bytes of a four-byte character end block one.
    for kept in 1..=3 {
        let mut bytes = vec![b'a'; BLOCK_SIZE - kept];
        bytes.extend_from_slice("😀b".as_bytes());
        let Loaded {
            text,
            format,
            lossless,
        } = loaded(&bytes, &options(Encoding::Undecided, false, 932));
        assert_eq!(text.as_bytes(), &bytes[..], "{kept}");
        assert_eq!(format.code_page, None, "{kept}");
        assert!(lossless, "{kept}");
    }
}

#[test]
fn enc_ex5_is_only_the_cut_sequence() {
    // Another invalid byte in block one is judged as upstream does: the default code page.
    let mut bytes = vec![0xFF];
    bytes.extend(std::iter::repeat_n(b'a', 131_074));
    bytes.extend_from_slice(&[0xF0, 0x9F, 0x98, 0x80, 0x0A]);
    let Loaded { format, .. } = loaded(&bytes, &options(Encoding::Undecided, false, 1252));
    assert_eq!(format.code_page, Some(page(1252)));

    // A file that ends inside block one: the cut is the end of the file, not of a block, and
    // upstream's verdict stands.
    let mut bytes = vec![b'a'; 100];
    bytes.extend_from_slice(&[0xF0, 0x9F]);
    let Loaded { format, .. } = loaded(&bytes, &options(Encoding::Undecided, false, 1252));
    assert_eq!(format.code_page, Some(page(1252)));

    // Bytes after block one that are not UTF-8 cannot be held as text (ENC-EX-7).
    let mut bytes = vec![b'a'; BLOCK_SIZE - 1];
    bytes.extend_from_slice(&[0xF0, 0x9F, 0x98, 0x80, 0xFF]);
    assert_eq!(
        load(&bytes, &options(Encoding::Undecided, false, 1252)),
        Err(DecodeError::InvalidUtf8 {
            offset: BLOCK_SIZE + 3
        })
    );
}

#[test]
fn random_bytes_round_trip_without_panic() {
    // xorshift64 with a fixed seed: the same inputs on every run. Shapes: uniform bytes, ASCII
    // with line breaks and high bytes, UTF-16 LE-looking units, and each BOM before random bytes.
    let mut state: u64 = 0x2545_F491_4F6C_DD1D;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let boms: [&[u8]; 3] = [&[0xEF, 0xBB, 0xBF], &[0xFF, 0xFE], &[0xFE, 0xFF]];
    let (mut loads, mut lossy) = (0, 0);
    for round in 0..3_000 {
        let len = (next() % 400) as usize;
        let mut bytes = Vec::with_capacity(len + 3);
        match round % 4 {
            0 => bytes.extend((0..len).map(|_| next().to_le_bytes()[0])),
            1 => bytes.extend((0..len).map(|_| {
                let roll = next();
                match roll % 16 {
                    0 => b'\r',
                    1 => b'\n',
                    2 => roll.to_le_bytes()[1] | 0x80,
                    _ => b' ' + (roll.to_le_bytes()[1] % 95),
                }
            })),
            2 => {
                for _ in 0..len / 2 {
                    let roll = next().to_le_bytes();
                    let low = if roll[1] % 8 == 0 {
                        b'\n'
                    } else {
                        b'a' + roll[0] % 26
                    };
                    bytes.extend_from_slice(&[low, if roll[2] % 16 == 0 { roll[3] } else { 0 }]);
                }
            }
            _ => {
                bytes.extend_from_slice(boms[(next() % 3) as usize]);
                bytes.extend((0..len).map(|_| next().to_le_bytes()[0]));
            }
        }
        if let Ok(Loaded {
            text,
            format,
            lossless,
        }) = load(&bytes, &shipped(1252))
        {
            loads += 1;
            // The flag is never wrong in either direction.
            let exact = encode(&text, &format).is_ok_and(|written| written == bytes);
            assert_eq!(lossless, exact, "{format:?} {bytes:02x?}");
            lossy += usize::from(!lossless);
        }
    }
    assert!(loads > 1_000, "{loads}");
    assert!(lossy > 0, "the lossy branch was exercised: {lossy}");
}

#[test]
fn gb18030_detected_as_936_is_reported_lossy() {
    // 8A 33 C9 38 is a GB18030 four-byte sequence; uchardet says "gb18030", EncodingMapper maps it
    // to 936 (EncodingMapper.cpp:65), which has no four-byte sequences: 8A and C9 lead pairs whose
    // trails 33 and 38 are invalid, so each becomes the default `?` (ENC-CP-1) and the bytes
    // cannot come back. Notepad++ picks 936 all the same; load only reports it.
    let bytes = [0x8A, 0x33, 0xC9, 0x38];
    assert_eq!(uchardet::detect(&bytes).as_deref(), Some("gb18030"));
    let Loaded {
        text,
        format,
        lossless,
    } = loaded(&bytes, &shipped(1252));
    assert_eq!(format.code_page, Some(page(936)));
    assert_eq!(text, "?3?8");
    assert!(!lossless);
}

#[test]
fn invalid_utf8_near_32k_chunk_boundary_reports_exact_offset() {
    // Regression: a valid 4-byte character ending at byte 32,767 followed by a stray continuation
    // byte (0x80) at byte 32,767 must report offset 32,767 (or +3 with BOM), matching full-slice
    // UTF-8 validation across every alignment around the 32 KiB chunk edge.
    let bad_tail = [0xF0u8, 0x9F, 0x98, 0x80, 0x80, b'x'];
    for pad in 32_760..=32_770 {
        for bom in [&[][..], &[0xEF, 0xBB, 0xBF][..]] {
            let mut bytes = Vec::with_capacity(bom.len() + pad + bad_tail.len());
            bytes.extend_from_slice(bom);
            bytes.resize(bom.len() + pad, b'a');
            bytes.extend_from_slice(&bad_tail);
            let want = bom.len()
                + std::str::from_utf8(&bytes[bom.len()..])
                    .expect_err("invalid utf8")
                    .valid_up_to();
            let err = npp_core::doc::decode(&bytes, Encoding::Utf8).expect_err("must reject");
            assert_eq!(
                err,
                DecodeError::InvalidUtf8 { offset: want },
                "pad={pad} bom={}",
                bom.len()
            );
        }
    }
}

/// Run with `cargo test --release -p npp_core --test load measure_documents -- --ignored --nocapture`.
/// Use TESSERA_DOC_CASE to measure one fixture's peak RSS in a fresh process.
#[test]
#[ignore = "opt-in document load and encode measurements"]
fn measure_documents() {
    use std::time::Instant;

    // Same C fixture as tools/perf/bench.py, including the final blank line.
    let source = concat!(
        "static int parse_entry(const char *line, struct entry *out, size_t len) {\n",
        "    if (line == NULL || out == NULL) return -1; // guard against null input\n",
        "    for (size_t i = 0; i < len; ++i) { out->sum += (unsigned char)line[i] * 31u; }\n",
        "    snprintf(out->name, sizeof out->name, \"entry-%zu\", len); /* name it */\n",
        "    return out->sum > 0x7fffffff ? 1 : 0;\n}\n\n",
    );
    let windows = source.replace('\n', "\r\n");
    let large = 50 * 1024 * 1024usize;
    let small = 256 * 1024;
    let filter = std::env::var("TESSERA_DOC_CASE").ok();
    let mut measured = 0;
    for (case, block, size) in [
        ("source", source.as_bytes(), small),
        ("large", source.as_bytes(), large),
        ("windows", windows.as_bytes(), large),
        ("long", b"x", large),
        ("unicode", "café 👋 🌎 中文\n".as_bytes(), large),
        ("mixed", "α\r\nβ\nγ\r\nδ\r".as_bytes(), small),
        ("legacy", SHIFT_JIS, small),
    ] {
        if filter.as_ref().is_some_and(|name| name != case) {
            continue;
        }
        let bytes = block.repeat(size.div_ceil(block.len()));
        let options = shipped(1252);
        let start = Instant::now();
        let doc = loaded(&bytes, &options);
        let read = start.elapsed();
        let start = Instant::now();
        let saved = encode(&doc.text, &doc.format).expect("encode");
        let write = start.elapsed();
        assert!(doc.lossless && saved == bytes, "{case} must round trip");
        println!(
            "{case} bytes={} exceptions={} load_us={} encode_us={} errors=0",
            bytes.len(),
            doc.format.exceptions.len(),
            read.as_micros(),
            write.as_micros()
        );
        measured += 1;
    }
    assert!(measured > 0, "unknown case {filter:?}");
}
