use npp_core::doc::Eol;
use proptest::prelude::*;
use tessera_ios_core::{
    MultiRangeEditInput, RegexMatchSpan, decode_document_bytes, encode_document_text,
    reconcile_multi_range_edit, reconcile_range_edit, regex_replace_all, regex_search,
    transform_lines,
};

const ENDINGS: [Eol; 3] = [Eol::Unix, Eol::Mac, Eol::Windows];

fn label(ending: Eol) -> &'static str {
    match ending {
        Eol::Unix => "LF",
        Eol::Mac => "CR",
        Eol::Windows => "CRLF",
    }
}

fn glyph() -> impl Strategy<Value = &'static str> {
    prop::sample::select(vec!["a", "z", " ", "é", "中", "😀", "\0", "\u{0301}"])
}

fn fragment() -> impl Strategy<Value = String> {
    prop::collection::vec(
        prop_oneof![
            glyph().boxed(),
            prop::sample::select(vec!["\r", "\n", "\r\n"]).boxed()
        ],
        0..8,
    )
    .prop_map(|parts| parts.concat())
}

struct Document {
    raw: String,
    lf: String,
    boundaries: Vec<(usize, usize)>,
    exceptions: Vec<(usize, Eol)>,
}

impl Document {
    fn new(lines: &[(&str, usize)], base: Eol) -> Self {
        let mut doc = Self {
            raw: String::new(),
            lf: String::new(),
            boundaries: vec![(0, 0)],
            exceptions: Vec::new(),
        };
        for &(body, ending) in lines {
            doc.raw.push_str(body);
            doc.lf.push_str(body);
            doc.boundaries.push((doc.lf.len(), doc.raw.len()));

            let ending = ENDINGS[ending];
            if ending != base {
                doc.exceptions.push((doc.lf.len(), ending));
            }
            doc.raw.push_str(ending.as_str());
            doc.lf.push('\n');
            doc.boundaries.push((doc.lf.len(), doc.raw.len()));
        }
        doc
    }
}

fn span(text: &str, start: usize, end: usize) -> RegexMatchSpan {
    RegexMatchSpan {
        byte_start: start,
        byte_end: end,
        utf16_start: text[..start].encode_utf16().count(),
        utf16_end: text[..end].encode_utf16().count(),
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 64, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn regex_ranges_use_lf_bytes_and_utf16_units(
        lines in prop::collection::vec((glyph(), 0usize..ENDINGS.len()), 1..24),
        base in 0usize..ENDINGS.len(),
        run in 3usize..24,
    ) {
        let base = ENDINGS[base];
        let doc = Document::new(&lines, base);
        let actual = regex_search(&doc.lf, r"\r\n", true, false, label(base), &doc.exceptions)
            .expect("search actual CRLFs");
        let expected: Vec<_> = lines.iter().enumerate()
            .filter(|&(_, &(_, ending))| ENDINGS[ending] == Eol::Windows)
            .map(|(index, _)| {
                let (start, _) = doc.boundaries[2 * index + 1];
                span(&doc.lf, start, start + 1)
            }).collect();
        prop_assert!(!actual.truncated);
        prop_assert_eq!(actual.matches, expected);

        let prefix = format!("{}😀 ", doc.lf);
        let text = format!("{prefix}{}", "a".repeat(run));
        let actual = regex_search(&text, r"(?<=\Ka)a", true, false, label(base), &doc.exceptions)
            .expect("search overlapping spans");
        let expected: Vec<_> = (0..run - 1)
            .map(|start| span(&text, prefix.len() + start, prefix.len() + start + 2))
            .collect();
        prop_assert!(!actual.truncated);
        prop_assert_eq!(actual.matches, expected);
    }

    #[test]
    fn regex_capture_replacement_preserves_nul_and_untouched_eols(
        lines in prop::collection::vec((glyph(), "[a-z]{2}", 0usize..ENDINGS.len()), 1..24),
        base in 0usize..ENDINGS.len(),
    ) {
        let base = ENDINGS[base];
        let mut raw = String::new();
        let mut lf = String::new();
        let mut exceptions = Vec::new();
        for (prefix, letters, ending) in &lines {
            let captured = format!("{}\0{}", &letters[..1], &letters[1..]);
            lf.push_str(&format!("{prefix}X={captured};"));
            raw.push_str(&format!("{prefix}Y={captured};"));
            let ending = ENDINGS[*ending];
            if ending != base {
                exceptions.push((lf.len(), ending));
            }
            lf.push('\n');
            raw.push_str(ending.as_str());
        }

        let replaced = regex_replace_all(
            &lf, r"X=([a-z].[a-z]);", "Y=$1;", true, true, "UTF-8", label(base), &exceptions,
        ).expect("replace captures containing NUL");
        prop_assert!(!replaced.truncated);
        prop_assert_eq!(replaced.count, lines.len());
        let encoded = encode_document_text(&replaced.text, "UTF-8", label(base), replaced.exceptions)
            .expect("encode the replacement");
        prop_assert_eq!(encoded, raw.into_bytes());
    }

    #[test]
    fn simultaneous_range_edits_encode_as_raw_byte_splices(
        lines in prop::collection::vec((glyph(), 0usize..ENDINGS.len()), 1..24),
        replacements in prop::collection::vec((any::<u8>(), any::<u8>(), fragment(), any::<bool>()), 1..12),
        base in 0usize..ENDINGS.len(),
    ) {
        let base = ENDINGS[base];
        let doc = Document::new(&lines, base);
        let boundary_count = doc.boundaries.len();
        let mut cuts: Vec<_> = replacements.iter().flat_map(|&(start, end, _, _)| {
            [usize::from(start) % boundary_count, usize::from(end) % boundary_count]
        }).collect();
        cuts.sort_unstable();

        let mut edits = Vec::new();
        let mut expected_raw = String::new();
        let mut raw_cursor = 0;
        for ((_, _, replacement, preserve_breaks), points) in replacements.iter().zip(cuts.as_chunks::<2>().0) {
            let (byte_start, raw_start) = doc.boundaries[points[0]];
            let (byte_end, raw_end) = doc.boundaries[points[1]];
            expected_raw.push_str(&doc.raw[raw_cursor..raw_start]);
            if *preserve_breaks {
                expected_raw.push_str(replacement);
            } else {
                let normalized = replacement.replace("\r\n", "\n").replace('\r', "\n");
                expected_raw.push_str(&normalized.replace('\n', base.as_str()));
            }
            raw_cursor = raw_end;
            edits.push(MultiRangeEditInput {
                byte_start,
                byte_end,
                replacement: replacement.clone(),
                preserve_breaks: *preserve_breaks,
            });
        }
        expected_raw.push_str(&doc.raw[raw_cursor..]);

        let actual = reconcile_multi_range_edit(&doc.lf, label(base), &doc.exceptions, &edits)
            .expect("reconcile simultaneous edits");
        let mut text = String::new();
        let mut cursor = 0;
        for segment in &actual.segments {
            prop_assert!(cursor <= segment.byte_start && segment.byte_start <= segment.byte_end);
            text.push_str(&doc.lf[cursor..segment.byte_start]);
            let offset = text.len();
            let local: Vec<_> = actual.exceptions.iter()
                .filter(|&&(at, _)| (offset..offset + segment.text.len()).contains(&at))
                .map(|&(at, ending)| (at - offset, ending))
                .collect();
            prop_assert_eq!(&segment.local_exceptions, &local);
            text.push_str(&segment.text);
            cursor = segment.byte_end;
        }
        text.push_str(&doc.lf[cursor..]);
        let encoded = encode_document_text(&text, "UTF-8", label(base), actual.exceptions)
            .expect("encode the jointly edited document");
        prop_assert_eq!(encoded, expected_raw.as_bytes());
        prop_assert_eq!(text, expected_raw.replace("\r\n", "\n").replace('\r', "\n"));
    }

    #[test]
    fn incremental_edit_coalesces_a_cr_lf_pair(
        left in glyph(),
        removed in glyph(),
        right in glyph(),
        base in 0usize..ENDINGS.len(),
    ) {
        let base = ENDINGS[base];
        let doc = Document::new(&[(left, 1), (removed, 0)], base);
        let start = left.len() + 1;
        let end = start + removed.len();
        let edited = reconcile_range_edit(start, end, "", label(base), &doc.exceptions, true, true, true)
            .expect("delete the text separating two line breaks");
        prop_assert_eq!((edited.widen_before, edited.widen_after), (1, 1));
        let text = format!("{left}{}{right}", edited.text);
        prop_assert_eq!(&text, &format!("{left}\n{right}"));
        let bytes = encode_document_text(&text, "UTF-8", label(base), edited.exceptions)
            .expect("encode coalesced line break");
        prop_assert_eq!(bytes, format!("{left}\r\n{right}").into_bytes());
    }

    #[test]
    fn trimming_keeps_blank_lines_when_bom_documents_reopen(
        lines in prop::collection::vec((glyph(), 0usize..ENDINGS.len()), 0..24),
        last in glyph(),
        base in 0usize..ENDINGS.len(),
        bom in 0usize..3,
    ) {
        let base = ENDINGS[base];
        let bom = [("UTF-8 BOM", &[0xef, 0xbb, 0xbf][..]), ("UTF-16 LE", &[0xff, 0xfe]), ("UTF-16 BE", &[0xfe, 0xff])][bom];
        let mut lines = lines;
        lines.extend([("keep", 1), (" \t", 0)]);
        let doc = Document::new(&lines, base);
        let input = format!("{}{last}\t ", doc.lf);
        let expected = lines.iter().map(|(line, _)| line.trim_end_matches([' ', '\t']))
            .chain(std::iter::once(last.trim_end_matches(' ')))
            .collect::<Vec<_>>().join("\n");
        let outcome = transform_lines(&input, "trim_trailing", bom.0, label(base), &doc.exceptions)
            .expect("trim trailing horizontal space");
        prop_assert_eq!(&outcome.text, &expected);
        let bytes = encode_document_text(&outcome.text, bom.0, label(base), outcome.exceptions)
            .expect("encode in the selected Unicode format");
        prop_assert!(bytes.starts_with(bom.1));

        let decoded = decode_document_bytes(&bytes).expect("reopen the trimmed document");
        prop_assert!(decoded.lossless);
        prop_assert_eq!(decoded.encoding, bom.0);
        prop_assert_eq!(decoded.text, expected);
    }
}
