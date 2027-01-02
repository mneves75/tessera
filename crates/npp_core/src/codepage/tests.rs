use super::*;

fn page(number: u32) -> CodePage {
    CodePage::new(number).expect("a table code page")
}

fn assigned_bytes(page: CodePage) -> Vec<u8> {
    (0..=255u8).filter(|&b| page.single(b).is_some()).collect()
}

fn assigned_pairs(page: CodePage) -> Vec<(u8, u8)> {
    (0..=255u8)
        .filter(|&lead| page.is_lead_byte(lead))
        .flat_map(|lead| (0..=255u8).map(move |trail| (lead, trail)))
        .filter(|&(lead, trail)| page.pair(lead, trail).is_some())
        .collect()
}

/// The bytes the table itself says a unit becomes.
fn table_bytes(page: CodePage, unit: u16) -> Vec<u8> {
    match page.bytes_for_unit(unit) {
        Some(value) if value > 0xFF => value.to_be_bytes().to_vec(),
        Some(value) => vec![value as u8],
        None => vec![page.0.mb_default],
    }
}

fn one_unit(page: CodePage, bytes: &[u8]) -> u16 {
    let text = page.decode(bytes);
    let units: Vec<u16> = text.encode_utf16().collect();
    assert_eq!(
        units.len(),
        1,
        "{}: {bytes:x?} became {units:x?}",
        page.number()
    );
    units[0]
}

#[test]
fn every_code_page_round_trips() {
    // Port of CodePageTests' two round-trip tests: bytes -> text -> bytes lands exactly where the
    // code page's own unit -> bytes table says (best fit and duplicate mappings are one-way), and
    // one-way entries never dominate a page.
    assert_eq!(CodePage::all().count(), 46);
    for page in CodePage::all() {
        let bytes = assigned_bytes(page);
        let mut one_way = 0;
        for &byte in &bytes {
            if page.is_lead_byte(byte) {
                continue;
            }
            let unit = one_unit(page, &[byte]);
            let expected = table_bytes(page, unit);
            assert_eq!(
                page.encode(&page.decode(&[byte])),
                expected,
                "{} byte {byte:#x}",
                page.number()
            );
            if expected != [byte] {
                one_way += 1;
            }
        }
        assert!(
            one_way * 2 < bytes.len(),
            "{}: {one_way} one-way bytes",
            page.number()
        );

        for (lead, trail) in assigned_pairs(page) {
            let unit = one_unit(page, &[lead, trail]);
            assert_eq!(
                page.encode(&page.decode(&[lead, trail])),
                table_bytes(page, unit),
                "{} pair {lead:#x} {trail:#x}",
                page.number()
            );
        }
    }
}

#[test]
fn unknown_code_page_is_an_error() {
    for number in [0, 1, 999, 65001, 20127, u32::MAX] {
        assert_eq!(CodePage::new(number), Err(UnknownCodePage(number)));
    }
    let expected = [
        437, 720, 737, 775, 850, 852, 855, 857, 858, 860, 861, 862, 863, 865, 866, 869, 874, 932,
        936, 949, 950, 1250, 1251, 1252, 1253, 1254, 1255, 1256, 1257, 1258, 10007, 20866, 21866,
        28591, 28592, 28593, 28594, 28595, 28596, 28597, 28598, 28599, 28603, 28604, 28605, 51949,
    ];
    let numbers: Vec<u32> = CodePage::all().map(CodePage::number).collect();
    assert_eq!(numbers, expected);
}

/// The numbers inside `const ... <name>[...] = { ... };` of the archived generated C++.
fn archive_array(source: &str, name: &str) -> Vec<u32> {
    let start = source
        .find(&format!(" {name}["))
        .unwrap_or_else(|| panic!("{name} is not in the archive"));
    let open = start + source[start..].find('{').expect("an array body");
    let close = open + source[open..].find("};").expect("an array end");
    source[open + 1..close]
        .split(|c: char| c == ',' || c == '{' || c == '}' || c.is_whitespace())
        .filter(|token| !token.is_empty())
        .map(|token| match token.strip_prefix("0x") {
            Some(hex) => u32::from_str_radix(hex, 16).expect("a hex number"),
            None => token.parse().expect("a decimal number"),
        })
        .collect()
}

#[test]
fn tables_match_archive() {
    // The Swift build's generated tables (kept as the golden oracle's compat/codepages) came from
    // the same pinned sources by a different generator: every field must agree.
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tools/gen_lexer_goldens/oracle/compat/codepages/CodePageTables.cpp"
    );
    let source = std::fs::read_to_string(path).expect("the archived tables");
    let registry = source
        .find("const CodePageTable kCodePageTables[] = {")
        .expect("the archived registry");
    let rows: Vec<&str> = source[registry..]
        .lines()
        .skip(1)
        .take_while(|line| line.trim_start().starts_with('{'))
        .collect();
    assert_eq!(rows.len(), 46);

    for (row, page) in rows.iter().zip(CodePage::all()) {
        let fields: Vec<&str> = row
            .trim()
            .trim_start_matches('{')
            .trim_end_matches("},")
            .split(", ")
            .collect();
        let number = page.number();
        assert_eq!(fields[0], format!("{number}u"));
        assert_eq!(fields[1] == "1", page.is_dbcs(), "{number} dbcs");
        assert_eq!(
            fields[2],
            format!("{:#04x}", page.0.mb_default),
            "{number} default byte"
        );
        assert_eq!(
            fields[3],
            format!("{:#06x}", page.0.wc_default),
            "{number} default unit"
        );

        let assigned = archive_array(&source, &format!("kMbAssigned{number}"));
        let mb = archive_array(&source, &format!("kMb{number}"));
        let leads = archive_array(&source, &format!("kLeads{number}"));
        for byte in 0..=255u8 {
            let index = usize::from(byte);
            let is_assigned = assigned[index / 8] & (1 << (index % 8)) != 0;
            assert_eq!(
                page.single(byte),
                is_assigned.then_some(mb[index] as u16),
                "{number} byte {byte:#x}"
            );
            assert_eq!(
                page.is_lead_byte(byte),
                leads[index] == 1,
                "{number} lead {byte:#x}"
            );
        }

        if page.is_dbcs() {
            let dbcs = archive_array(&source, &format!("kDbcs{number}"));
            assert_eq!(dbcs.len(), 65536);
            for (index, &unit) in dbcs.iter().enumerate() {
                let (lead, trail) = ((index >> 8) as u8, index as u8);
                let ours = page.pair(lead, trail).unwrap_or(0);
                assert_eq!(u32::from(ours), unit, "{number} pair {index:#06x}");
            }
        } else {
            assert_eq!(fields[7], "nullptr");
        }

        let wc = archive_array(&source, &format!("kWc{number}"));
        let ours: Vec<u32> = page
            .0
            .wc
            .chunks(2)
            .map(|pair| u32::from(u16::from_le_bytes([pair[0], pair[1]])))
            .collect();
        assert_eq!(ours, wc, "{number} wide table");
        assert_eq!(fields[9], (wc.len() / 2).to_string(), "{number} wide count");
    }
}

// Named Windows results, ported from CodePageTests.swift.

#[test]
fn windows_1252_keeps_the_c1_controls_and_best_fits() {
    assert_eq!(page(1252).decode(&[0x81]), "\u{81}");
    let mixed = [0x61, 0x81, 0x62, 0x8D, 0x63];
    assert_eq!(page(1252).encode(&page(1252).decode(&mixed)), mixed);
    assert_eq!(page(1252).encode("Ā"), [0x41]);
}

#[test]
fn gb2312_and_big5_map_the_euro_sign() {
    assert_eq!(page(936).decode(&[0x80]), "€");
    assert_eq!(page(950).decode(&[0xA3, 0xE1]), "€");
}

#[test]
fn shift_jis_best_fits_and_maps_its_own_characters() {
    assert_eq!(page(932).encode("ö"), [0x6F]);
    assert_eq!(page(932).encode("\u{9BBB}"), [0xFC, 0x45]);
    // bestfit932.txt has no record for U+0100: the default byte.
    assert_eq!(page(932).encode("Ā"), [0x3F]);
}

#[test]
fn oem_and_single_byte_pages_match_windows() {
    assert_eq!(page(861).decode(&[0x8B]), "Ð");
    assert_eq!(page(720).decode(&[0x98]), "\u{0621}");
    assert_eq!(page(860).decode(&[0xE6]), "µ");
    assert_eq!(page(20866).decode(&[0x95]), "\u{2219}");
    assert_eq!(page(28603).decode(&[0xFF]), "\u{2019}");
}

#[test]
fn cp858_adds_the_euro_sign_to_cp850() {
    assert_eq!(page(858).decode(&[0xD5]), "€");
    assert_eq!(page(858).encode("€"), [0xD5]);
}

#[test]
fn invalid_byte_sequences_become_the_code_pages_default_unit() {
    assert_eq!(page(932).decode(&[0x93, 0x20]), "\u{30FB} ");
    assert_eq!(page(936).decode(&[0x81, 0x20]), "? ");
}

#[test]
fn mac_cyrillic_keeps_del_and_the_control_characters() {
    for byte in [0x00, 0x09, 0x1F, 0x7F] {
        let text = char::from(byte).to_string();
        assert_eq!(page(10007).decode(&[byte]), text);
        assert_eq!(page(10007).encode(&text), [byte]);
    }
    assert_eq!(page(10007).decode(&[0x20]), " ");
}

#[test]
fn euc_korean_lead_bytes_come_from_the_range() {
    let leads: Vec<u8> = (0..=255u8)
        .filter(|&b| page(51949).is_lead_byte(b))
        .collect();
    assert_eq!(leads, (0xA1..=0xFE).collect::<Vec<u8>>());
}

#[test]
fn an_invalid_trail_consumes_one_byte_and_the_rest_still_decodes() {
    let bytes = [0xAD, 0xA1, 0xB0, 0xA1, 0xB0, 0xA2, 0x0A];
    assert_eq!(page(51949).decode(&bytes), "?\u{201C}\u{201C}?\n");
    assert_eq!(page(51949).decode(&[0xB0, 0xA1]), "\u{AC00}");
    assert_eq!(page(51949).decode(&[0xB0, 0xA2]), "\u{AC01}");
    assert_eq!(page(51949).decode(&[0xA1, 0xB0]), "\u{201C}");
}

#[test]
fn is_dbcs_lead_byte_follows_the_tables() {
    assert!(page(932).is_lead_byte(0x81));
    assert!(page(932).is_lead_byte(0xFC));
    assert!(!page(932).is_lead_byte(0x80));
    assert!(!page(1252).is_lead_byte(0x41));
    assert!(page(51949).is_lead_byte(0xA1));
}

// Carry (ENC-EX-1), ported from CodePageTests.swift and EncodingTests.swift.

#[test]
fn gb2312_single_byte_euro_sign_is_not_carried() {
    assert_eq!(page(936).decode_chunk(&[0x41, 0x80]), ("A€".to_string(), 0));
}

#[test]
fn a_chunk_ending_in_a_lead_byte_reports_one_unprocessed_byte() {
    assert_eq!(
        page(932).decode_chunk(&[0x61, 0x62, 0x93]),
        ("ab".to_string(), 1)
    );
}

#[test]
fn dbcs_character_across_the_block_boundary_decodes_intact() {
    let mut bytes = vec![0x61; BLOCK_SIZE - 1];
    bytes.extend_from_slice(&[0x93, 0xFA]);
    assert_eq!(page(932).decode(&bytes), "a".repeat(BLOCK_SIZE - 1) + "日");
}

#[test]
fn trailing_incomplete_dbcs_character_is_converted_leniently() {
    assert_eq!(page(932).decode(&[0x61, 0x62, 0x82]), "ab\u{30FB}");
}

#[test]
fn an_invalid_byte_in_a_block_stops_the_carry() {
    // Common.cpp:431-447: the strict pass fails even without the last byte, so the whole block is
    // converted leniently and the lead byte at its end does not wait for its trail.
    // Block one ends in `93 20 93`; block two is `FA`, itself a lead byte with nothing after it.
    let mut bytes = vec![0x61; BLOCK_SIZE - 3];
    bytes.extend_from_slice(&[0x93, 0x20, 0x93, 0xFA]);
    let expected = "a".repeat(BLOCK_SIZE - 3) + "\u{30FB} \u{30FB}\u{30FB}";
    assert_eq!(page(932).decode(&bytes), expected);
}

#[test]
fn conversions_handle_large_character_counts() {
    for count in [255, 256, 257, 512] {
        for number in [1252, 932] {
            let text = "a".repeat(count);
            let bytes = page(number).encode(&text);
            assert_eq!(bytes.len(), count);
            assert_eq!(page(number).decode(&bytes), text);
        }
    }
}

#[test]
fn unmappable_character_saves_as_the_default_byte() {
    // EncodingTests.unmappableCharacterSavesAsQuestionMark: U+10348 is one character, one '?'.
    assert_eq!(page(1252).encode("é\u{10348}"), [0xE9, 0x3F]);
}

#[test]
fn code_page_round_trips() {
    let cases: [(u32, &str, &[u8]); 8] = [
        (1252, "café", &[0x63, 0x61, 0x66, 0xE9]),
        (1251, "Привет", &[0xCF, 0xF0, 0xE8, 0xE2, 0xE5, 0xF2]),
        (932, "日本語", &[0x93, 0xFA, 0x96, 0x7B, 0x8C, 0xEA]),
        (936, "中文", &[0xD6, 0xD0, 0xCE, 0xC4]),
        (949, "한국", &[0xC7, 0xD1, 0xB1, 0xB9]),
        (950, "中文", &[0xA4, 0xA4, 0xA4, 0xE5]),
        (874, "กข", &[0xA1, 0xA2]),
        (437, "Çüé", &[0x80, 0x81, 0x82]),
    ];
    for (number, text, bytes) in cases {
        assert_eq!(page(number).decode(bytes), text, "{number}");
        assert_eq!(page(number).encode(text), bytes, "{number}");
    }
}

/// ENC-SYS-1: Windows' ANSI code page for each system locale, from macOS's language tags.
#[test]
fn ansi_code_page_follows_the_language() {
    let cases: [(&str, u32); 26] = [
        ("en-US", 1252),
        ("pt-BR", 1252),
        ("fr", 1252),
        ("cs-CZ", 1250),
        ("pl", 1250),
        ("sr-Latn-RS", 1250),
        ("ru-RU", 1251),
        ("uk", 1251),
        ("sr", 1251),
        ("sr-Cyrl", 1251),
        ("el-GR", 1253),
        ("tr", 1254),
        ("he-IL", 1255),
        ("ar-SA", 1256),
        ("fa", 1256),
        ("lt-LT", 1257),
        ("vi-VN", 1258),
        ("th-TH", 874),
        ("ja-JP", 932),
        ("zh-Hans-CN", 936),
        ("zh-CN", 936),
        ("ko-KR", 949),
        ("zh-Hant-TW", 950),
        ("zh-TW", 950),
        ("zh-HK", 950),
        ("", 1252),
    ];
    for (tag, number) in cases {
        assert_eq!(ansi_for_language(tag), number, "{tag:?}");
        assert!(CodePage::new(number).is_ok(), "{number} has a table");
    }
    // macOS also writes the separator as an underscore, and case varies.
    assert_eq!(ansi_for_language("ZH_hant"), 950);
}

#[test]
fn code_page_tables_preserve_crlf_bijection_and_sentinel() {
    for cp in CodePage::all() {
        let map = cp.0.wc_map();
        assert!(!cp.is_lead_byte(b'\r'), "{} CR is lead", cp.number());
        assert!(!cp.is_lead_byte(b'\n'), "{} LF is lead", cp.number());
        assert_eq!(cp.single(b'\r'), Some(u16::from(b'\r')), "{}", cp.number());
        assert_eq!(cp.single(b'\n'), Some(u16::from(b'\n')), "{}", cp.number());
        assert_eq!(map[usize::from(b'\r')], u16::from(b'\r'), "{}", cp.number());
        assert_eq!(map[usize::from(b'\n')], u16::from(b'\n'), "{}", cp.number());
        for pair in cp.0.wc.as_chunks::<4>().0 {
            let encoded = u16::from_le_bytes([pair[2], pair[3]]);
            assert_ne!(encoded, NO_MAPPING, "{}", cp.number());
        }
    }
}
