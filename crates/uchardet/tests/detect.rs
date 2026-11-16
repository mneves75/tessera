//! uchardet's answers against the archived Swift build's corpus, plus inputs it must survive.

use uchardet::detect;

/// The inputs whose charset name the archived build asserted
/// (`archive/swift/Tests/EditorKitTests/EncodingTests.swift`).
#[test]
fn uchardet_matches_archive_corpus() {
    // shiftJISIsDetectedAsCodePage932AndConvertedToUTF8: Japanese text produced by
    // `iconv -f UTF-8 -t SHIFT-JIS`.
    let shift_jis: &[u8] = &[
        0x82, 0xB1, 0x82, 0xEA, 0x82, 0xCD, 0x93, 0xFA, 0x96, 0x7B, 0x8C, 0xEA, 0x82, 0xCC, 0x83,
        0x65, 0x83, 0x4C, 0x83, 0x58, 0x83, 0x67, 0x82, 0xC5, 0x82, 0xB7, 0x81, 0x42, 0x95, 0xB6,
        0x8E, 0x9A, 0x83, 0x52, 0x81, 0x5B, 0x83, 0x68, 0x82, 0xCC, 0x94, 0xBB, 0x92, 0xE8, 0x82,
        0xF0, 0x83, 0x65, 0x83, 0x58, 0x83, 0x67, 0x82, 0xB5, 0x82, 0xC4, 0x82, 0xA2, 0x82, 0xDC,
        0x82, 0xB7, 0x81, 0x42,
    ];
    assert_eq!(detect(shift_jis).as_deref(), Some("Shift_JIS"));

    // tis620DetectionIsIgnored: bytes uchardet really reports as TIS-620. Ignoring that answer is
    // detectCodepage's rule (npp_core), so this crate must still return it.
    let tis_620: &[u8] = &[
        0xA1, 0xC3, 0xD1, 0xC8, 0xD4, 0xB4, 0xD5, 0x20, 0xCA, 0xD2, 0xC7, 0xD1, 0xC2, 0x20, 0xA1,
        0xC3, 0xD1, 0xC8, 0xB7, 0xD5, 0xE8, 0x20, 0xE0, 0xC3, 0xD2, 0xB7, 0xD3, 0xA1,
    ];
    assert_eq!(detect(tis_620).as_deref(), Some("TIS-620"));

    // pureASCIIGetsCodePage65001AndResolvesToUTF8: uchardet answers "" for pure ASCII (uchardet.h).
    assert_eq!(detect(b"plain ASCII text\n"), None);
}

#[test]
fn empty_and_one_byte_inputs_have_no_ascii_answer() {
    assert_eq!(detect(&[]), None);
    for byte in 0..=u8::MAX {
        let answer = detect(&[byte]);
        if byte.is_ascii() {
            assert_eq!(answer, None, "byte {byte:#04x}");
        }
    }
}

#[test]
fn random_bytes_never_panic() {
    // xorshift64 with a fixed seed: the same inputs on every run.
    let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for _ in 0..2_000 {
        let len = (next() % 512) as usize;
        let bytes: Vec<u8> = (0..len).map(|_| next().to_le_bytes()[0]).collect();
        if let Some(name) = detect(&bytes) {
            assert!(name.is_ascii(), "{name:?}");
        }
    }
}

#[test]
fn four_megabyte_input_is_read_whole() {
    const SIZE: usize = 4 * 1024 * 1024;
    assert_eq!(detect(&vec![b'a'; SIZE]), None);
    // ASCII for 4 MB, then one Shift_JIS sentence at the very end: an answer proves the whole
    // slice reached uchardet, not a prefix.
    let mut bytes = vec![b'a'; SIZE - 64];
    bytes.extend_from_slice(&[
        0x82, 0xB1, 0x82, 0xEA, 0x82, 0xCD, 0x93, 0xFA, 0x96, 0x7B, 0x8C, 0xEA, 0x82, 0xCC, 0x83,
        0x65, 0x83, 0x4C, 0x83, 0x58, 0x83, 0x67, 0x82, 0xC5, 0x82, 0xB7, 0x81, 0x42, 0x95, 0xB6,
        0x8E, 0x9A, 0x83, 0x52, 0x81, 0x5B, 0x83, 0x68, 0x82, 0xCC, 0x94, 0xBB, 0x92, 0xE8, 0x82,
        0xF0, 0x83, 0x65, 0x83, 0x58, 0x83, 0x67, 0x82, 0xB5, 0x82, 0xC4, 0x82, 0xA2, 0x82, 0xDC,
        0x82, 0xB7, 0x81, 0x42,
    ]);
    assert_eq!(bytes.len(), SIZE);
    assert!(detect(&bytes).is_some());
}
