//! `doc::view` and `View::apply`: a search edits the Notepad++ view (real break bytes); the edits
//! must map back to the LF text and its exceptions so that saving writes the edited view bytes.

use std::ops::Range;

use npp_core::doc::{ApplyError, Eol, Format, UniMode, encode, view};

fn format(eol: Option<Eol>, exceptions: Vec<(usize, Eol)>) -> Format {
    Format {
        mode: UniMode::Utf8NoBom,
        code_page: None,
        eol,
        exceptions,
    }
}

/// The view edited directly, and the bytes `encode` writes after `apply`.
fn both_ways(text: &str, format: &Format, edits: &[(Range<usize>, &str)]) -> (Vec<u8>, Vec<u8>) {
    let view = view(text, format).expect("valid document");
    assert_eq!(
        view.text().as_bytes(),
        encode(text, format).expect("encodes"),
        "the view is the saved bytes"
    );
    let mut direct = String::new();
    let mut at = 0;
    for (range, with) in edits {
        direct.push_str(&view.text()[at..range.start]);
        direct.push_str(with);
        at = range.end;
    }
    direct.push_str(&view.text()[at..]);

    let applied = view.apply(edits).expect("valid edits");
    let mut lf = String::new();
    let mut at = 0;
    for (range, with) in &applied.edits {
        assert!(
            range.start >= at && range.start <= range.end,
            "LF edits ascend: {applied:?}"
        );
        lf.push_str(&text[at..range.start]);
        lf.push_str(with);
        at = range.end;
    }
    lf.push_str(&text[at..]);
    let edited = Format {
        exceptions: applied.exceptions.clone(),
        ..format.clone()
    };
    let saved = encode(&lf, &edited)
        .unwrap_or_else(|error| panic!("{error} for {lf:?} with {:?}", applied.exceptions));
    (direct.into_bytes(), saved)
}

#[test]
fn breaks_split_and_joined_by_edits() {
    let unix_with_cr = format(Some(Eol::Unix), vec![(1, Eol::Mac), (3, Eol::Unix)]);
    type Case<'a> = (&'a str, Format, Vec<(Range<usize>, &'a str)>);
    let cases: &[Case] = &[
        // CRLF document: an edit between CR and LF splits the break.
        (
            "a\nb",
            format(Some(Eol::Windows), vec![]),
            vec![(2..2, "x")],
        ),
        // Deleting the text between a lone CR and an LF joins them into one CR LF break.
        ("a\nX\nb", unix_with_cr.clone(), vec![(2..3, "")]),
        // Inserting an LF after a lone CR, or a CR before an LF.
        ("a\nb", format(Some(Eol::Mac), vec![]), vec![(2..2, "\n")]),
        ("a\nb", format(Some(Eol::Unix), vec![]), vec![(1..1, "\r")]),
        // Touching edits, one of them deleting the LF the other's widening took in.
        (
            "a\nb",
            format(Some(Eol::Unix), vec![]),
            vec![(0..1, "x"), (1..2, "")],
        ),
        (
            "a\nb",
            format(Some(Eol::Windows), vec![]),
            vec![(0..1, ""), (1..2, ""), (2..3, "\r")],
        ),
        // A lone-CR break right before an LF break: two breaks whose bytes read back as one.
        (
            "\n\n",
            format(Some(Eol::Unix), vec![(0, Eol::Mac)]),
            vec![(0..1, "\r")],
        ),
        // Replacing only a break's bytes changes no LF text.
        (
            "a\nb",
            format(Some(Eol::Windows), vec![]),
            vec![(1..3, "\n")],
        ),
        ("", format(None, vec![]), vec![(0..0, "\r\n\r")]),
    ];
    for (text, format, edits) in cases {
        let (direct, saved) = both_ways(text, format, edits);
        assert_eq!(saved, direct, "{text:?} {format:?} {edits:?}");
    }
    let only_breaks = view("a\nb", &format(Some(Eol::Windows), vec![]))
        .expect("valid")
        .apply(&[(1..3, "\n")])
        .expect("valid");
    assert!(only_breaks.edits.is_empty());
    assert_eq!(only_breaks.exceptions, vec![(1, Eol::Unix)]);
}

#[test]
fn offsets_map_both_ways() {
    let view = view("a\nb\nc", &format(Some(Eol::Windows), vec![(3, Eol::Unix)])).expect("valid");
    assert_eq!(view.text(), "a\r\nb\nc");
    assert_eq!(
        (0..=5).map(|lf| view.to_view(lf)).collect::<Vec<_>>(),
        vec![0, 1, 3, 4, 5, 6]
    );
    // View offset 2 sits between CR and LF: it maps to the break's \n at 1.
    assert_eq!(
        (0..=6).map(|v| view.to_lf(v)).collect::<Vec<_>>(),
        vec![0, 1, 1, 2, 3, 4, 5]
    );
}

#[test]
fn bad_edits_are_refused() {
    let view = view("é\nb", &format(Some(Eol::Unix), vec![])).expect("valid");
    assert_eq!(view.apply(&[(1..1, "x")]), Err(ApplyError::BadRange(1..1)));
    assert_eq!(
        view.apply(&[(0..2, ""), (1..3, "")]),
        Err(ApplyError::BadRange(1..3))
    );
    assert_eq!(view.apply(&[(0..9, "")]), Err(ApplyError::BadRange(0..9)));
}

#[test]
fn view_edits_encode_to_view_bytes() {
    let mut state = 0x2545_F491_4F6C_DD1Du64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    const TEXT: &[&str] = &["a", "b", "é", "\u{1F600}", "\u{FFFE}", "\n", "\n", "\n"];
    const WITH: &[&str] = &["", "x", "\r", "\n", "\r\n", "\n\r", "é", "\r\r", "a\nb"];
    const EOLS: [Eol; 3] = [Eol::Windows, Eol::Mac, Eol::Unix];
    for round in 0..100_000 {
        let text: String = (0..next() % 12)
            .map(|_| TEXT[(next() % TEXT.len() as u64) as usize])
            .collect();
        let eol = match next() % 4 {
            3 => None,
            i => Some(EOLS[i as usize]),
        };
        let base = eol.unwrap_or(Eol::Unix);
        let exceptions: Vec<(usize, Eol)> = text
            .match_indices('\n')
            .filter_map(|(at, _)| {
                let ending = EOLS[(next() % 3) as usize];
                (next() % 3 == 0 && ending != base).then_some((at, ending))
            })
            .collect();
        let format = format(eol, exceptions);
        let view_text = view(&text, &format).expect("valid").text().to_owned();
        let boundaries: Vec<usize> = (0..=view_text.len())
            .filter(|&at| view_text.is_char_boundary(at))
            .collect();
        let mut cuts: Vec<usize> = (0..(next() % 5) * 2)
            .map(|_| boundaries[(next() % boundaries.len() as u64) as usize])
            .collect();
        cuts.sort_unstable();
        let edits: Vec<(Range<usize>, &str)> = cuts
            .chunks(2)
            .map(|pair| {
                (
                    pair[0]..pair[1],
                    WITH[(next() % WITH.len() as u64) as usize],
                )
            })
            .collect();
        let (direct, saved) = both_ways(&text, &format, &edits);
        assert_eq!(
            saved, direct,
            "round {round}: {text:?} {format:?} {edits:?}"
        );
    }
}
