//! Property tests (proptest) generalizing the bug classes Tessera's history fixed in npp_core.
//! Each property names the fix commits it would have caught; `docs/formal/bug-ledger.csv` maps
//! every fix commit to its test. The guarded functions all measure above cognitive complexity 5
//! (`cccc --no-cache --min 0`), as AGENTS.md's test rule requires; the score is in each comment.

use npp_core::codepage::{BLOCK_SIZE, CodePage};
use npp_core::command_line::caret_position;
use npp_core::doc::{Encoding, decode, encode};
use npp_core::inspect::parse_editorconfig;
use npp_core::search::filters::path_match_spec;
use npp_core::sort::{Columns, NotANumber, SortKind, sort_order};
use npp_core::symbols::in_emoji_tag_sequence;
use proptest::prelude::*;

// MARK: - Load and save: decode then encode gives the file's bytes back

/// How the generated file is written to bytes before it is loaded.
#[derive(Clone, Copy, Debug)]
enum Written {
    Utf8Bom,
    Utf8,
    Utf16Le,
    Utf16Be,
    Page(u32),
}

fn to_bytes(source: &str, written: Written) -> Vec<u8> {
    let utf16 = |bom: [u8; 2], big: bool| {
        let mut bytes = bom.to_vec();
        for unit in source.encode_utf16() {
            bytes.extend_from_slice(&if big {
                unit.to_be_bytes()
            } else {
                unit.to_le_bytes()
            });
        }
        bytes
    };
    match written {
        Written::Utf8Bom => [&[0xEF, 0xBB, 0xBF][..], source.as_bytes()].concat(),
        Written::Utf8 => source.as_bytes().to_vec(),
        Written::Utf16Le => utf16([0xFF, 0xFE], false),
        Written::Utf16Be => utf16([0xFE, 0xFF], true),
        Written::Page(number) => CodePage::new(number).expect("table page").encode(source),
    }
}

/// Characters every written form holds exactly: Windows-1252 and Shift-JIS (932) both have them.
fn piece(written: Written) -> BoxedStrategy<String> {
    let alphabet: &'static [&'static str] = match written {
        Written::Page(1252) => &["a", "Z", " ", "\u{e9}", "\u{fc}", "\u{20ac}"],
        Written::Page(_) => &["a", " ", "\u{65e5}", "\u{3042}", "\u{ff71}"],
        _ => &["a", " ", "\u{e9}", "\u{65e5}", "\u{1f600}"],
    };
    prop_oneof![
        prop::collection::vec(prop::sample::select(alphabet), 0..6).prop_map(|v| v.concat()),
        prop::sample::select(&["\r\n", "\r", "\n"][..]).prop_map(str::to_owned),
    ]
    .boxed()
}

/// A run of `a` long enough to put the first breaks next to the `BLOCK_SIZE` boundary, in bytes
/// (one per `a` in UTF-8 and the code pages) or in UTF-16 units (two bytes each), or none.
fn prefix() -> impl Strategy<Value = usize> {
    prop_oneof![
        3 => Just(0usize),
        1 => (BLOCK_SIZE - 5)..=(BLOCK_SIZE + 1),
        1 => (BLOCK_SIZE / 2 - 4)..=(BLOCK_SIZE / 2 + 1),
    ]
}

fn written() -> impl Strategy<Value = Written> {
    prop::sample::select(vec![
        Written::Utf8Bom,
        Written::Utf8,
        Written::Utf16Le,
        Written::Utf16Be,
        Written::Page(1252),
        Written::Page(932),
    ])
}

fn file() -> impl Strategy<Value = (Written, String)> {
    written().prop_flat_map(|written| {
        (
            Just(written),
            prefix(),
            prop::collection::vec(piece(written), 0..24),
        )
            .prop_map(|(written, a, pieces)| (written, "a".repeat(a) + &pieces.concat()))
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(96))]

    /// ENC-SAVE-1/ENC-EOL-1: a file loaded and saved unchanged is written back byte for byte,
    /// whatever its mix of CR LF, CR and LF, its encoding, and where its breaks fall against the
    /// 128 KiB load block. Guards `doc::decode` (cog 10), `doc::encode` (cog 13),
    /// `doc::eol_mode` (cog 11), `utf8_7bits_8bits` (cog 10) and `CodePage::to_units` (cog 9).
    /// Would have caught 79206c00 (exceptions relative to the EOL mode; a CR LF split by the
    /// block boundary), and the round-trip class of 9ba0fa4f-era load/save fixes recorded in
    /// the ledger against `tests/doc.rs` and `tests/load.rs`.
    #[test]
    fn decode_then_encode_gives_the_bytes_back((written, source) in file()) {
        let bytes = to_bytes(&source, written);
        let encoding = match written {
            Written::Page(number) => Encoding::CodePage(CodePage::new(number).expect("table page")),
            _ => Encoding::Utf8,
        };
        let (text, format) = decode(&bytes, encoding).expect("the generated file decodes");
        prop_assert!(!text.contains('\r'));
        prop_assert_eq!(&text, &source.replace("\r\n", "\n").replace('\r', "\n"));
        let saved = encode(&text, &format).expect("the decoded format encodes");
        prop_assert!(saved == bytes, "{written:?}: saved {} bytes, file {}", saved.len(), bytes.len());
    }
}

// MARK: - Sort Lines

fn utf16(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

/// `_wcsicmp` in the C locale: the key ends at its first NUL and `A-Z` fold to lowercase.
fn icase_key(s: &str) -> Vec<u16> {
    utf16(s)
        .into_iter()
        .take_while(|&unit| unit != 0)
        .map(|unit| match unit {
            0x41..=0x5A => unit + 0x20,
            unit => unit,
        })
        .collect()
}

/// `order` is a permutation of the lines, ordered by `key` in the asked direction, with lines of
/// equal keys left in their original order (Tessera sorts stably).
fn ordered_stably<K: Ord>(order: &[usize], keys: &[K], descending: bool) -> Result<(), String> {
    let mut seen = order.to_vec();
    seen.sort_unstable();
    if !seen.iter().copied().eq(0..keys.len()) {
        return Err(format!("not a permutation: {order:?}"));
    }
    for pair in order.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let ordering = keys[a].cmp(&keys[b]);
        let ordering = if descending {
            ordering.reverse()
        } else {
            ordering
        };
        match ordering {
            std::cmp::Ordering::Greater => return Err(format!("{a} before {b}: {order:?}")),
            std::cmp::Ordering::Equal if a > b => return Err(format!("unstable at {a},{b}")),
            _ => {}
        }
    }
    Ok(())
}

fn lines(alphabet: &'static [&'static str]) -> impl Strategy<Value = Vec<String>> {
    prop::collection::vec(
        prop::collection::vec(prop::sample::select(alphabet), 0..6).prop_map(|v| v.concat()),
        0..40,
    )
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// EDIT-SORT-1: every sorter returns a permutation ordered by its key, stably. The keys are
    /// the reference: UTF-16 units, `_wcsicmp` up to the first NUL, length, and the numeric value
    /// of plain integers and decimals. Guards `merge_sort_by` (cog 13), `integer_compare`
    /// (cog 61), `wcstod` (cog 9) and `decimal_order` (cog 6); a decimal key below f64's
    /// smallest normal stops the sort. Would have caught 2a3ded9e and
    /// 48d1d627 (numeric sorts panicking on an inconsistent comparison), 5f24f2dc (decimal
    /// keys), 2350d808 (the ignore-case key stops at its first NUL).
    #[test]
    fn every_sort_is_a_stable_ordering_by_its_key(
        text in lines(&["a", "B", "b", "\u{e9}", "\u{1f600}", "\0", " "]),
        numbers in prop::collection::vec(0u64..100_000, 0..40),
        decimals in prop::collection::vec(-1_000_000i64..1_000_000, 0..40),
        tiny in (0usize..41, 308usize..340, 1u32..10, any::<bool>()),
        descending: bool,
    ) {
        let refs: Vec<&str> = text.iter().map(String::as_str).collect();
        let sort = |lines: &[&str], kind| {
            sort_order(lines, kind, descending, Columns::default()).expect("sorts")
        };
        let lexical: Vec<Vec<u16>> = text.iter().map(|s| utf16(s)).collect();
        ordered_stably(&sort(&refs, SortKind::Lexicographic), &lexical, descending)
            .map_err(TestCaseError::fail)?;
        let folded: Vec<Vec<u16>> = text.iter().map(|s| icase_key(s)).collect();
        ordered_stably(&sort(&refs, SortKind::LexicographicIgnoreCase), &folded, descending)
            .map_err(TestCaseError::fail)?;
        let lengths: Vec<usize> = lexical.iter().map(Vec::len).collect();
        ordered_stably(&sort(&refs, SortKind::Length), &lengths, descending)
            .map_err(TestCaseError::fail)?;

        let integers: Vec<String> = numbers.iter().map(u64::to_string).collect();
        let refs: Vec<&str> = integers.iter().map(String::as_str).collect();
        ordered_stably(&sort(&refs, SortKind::Integer), &numbers, descending)
            .map_err(TestCaseError::fail)?;

        // Thousandths written with a dot, then with a comma: the value orders them.
        for (kind, mark) in [(SortKind::DecimalDot, "."), (SortKind::DecimalComma, ",")] {
            let written: Vec<String> = decimals
                .iter()
                .map(|&d| {
                    let sign = if d < 0 { "-" } else { "" };
                    format!("{sign}{}{mark}{:03}", d.unsigned_abs() / 1000, d.unsigned_abs() % 1000)
                })
                .collect();
            let refs: Vec<&str> = written.iter().map(String::as_str).collect();
            ordered_stably(&sort(&refs, kind), &decimals, descending)
                .map_err(TestCaseError::fail)?;
            // A key below f64's smallest normal (subnormal, or zero after underflow) is ERANGE
            // to `stodLocale`: the sort stops at that line.
            let (at, zeros, digit, negative) = tiny;
            let at = at.min(written.len());
            let sign = if negative { "-" } else { "" };
            let mut with_tiny = written.clone();
            with_tiny.insert(at, format!("{sign}0{mark}{}{digit}", "0".repeat(zeros)));
            let refs: Vec<&str> = with_tiny.iter().map(String::as_str).collect();
            prop_assert_eq!(
                sort_order(&refs, kind, descending, Columns::default()),
                Err(NotANumber(at)),
                "{}",
                with_tiny[at]
            );
        }
    }
}

// MARK: - Emoji tag sequences (CFG-DEV-9)

/// The byte ranges a reference scan marks as the tags of an RGI emoji tag sequence: the black
/// flag, then tag characters spelling `gbeng`, `gbsct` or `gbwls`, then the cancel tag.
fn tag_sequence_bytes(text: &str) -> Vec<std::ops::Range<usize>> {
    let mut ranges = Vec::new();
    for (base, _) in text.match_indices('\u{1F3F4}') {
        let start = base + '\u{1F3F4}'.len_utf8();
        let mut code = String::new();
        for (at, c) in text[start..].char_indices() {
            match c {
                '\u{E007F}' => {
                    if ["gbeng", "gbsct", "gbwls"].contains(&code.as_str()) {
                        ranges.push(start..start + at + c.len_utf8());
                    }
                    break;
                }
                '\u{E0020}'..='\u{E007E}' => {
                    code.push(char::from_u32(c as u32 - 0xE0000).expect("ASCII"));
                }
                _ => break,
            }
        }
    }
    ranges
}

fn tag(s: &str) -> String {
    s.chars()
        .map(|c| char::from_u32(0xE0000 + c as u32).expect("tag"))
        .collect()
}

/// Each of the three RGI flag sequences, whole, in a random order, between runs of pieces that
/// include malformed sequences (no cancel, a short, long or upper-case code, a stray cancel).
fn tag_text() -> impl Strategy<Value = String> {
    let flag = |code: &str| format!("\u{1F3F4}{}\u{E007F}", tag(code));
    let pieces = vec![
        "\u{1F3F4}".to_owned(),
        "\u{E007F}".to_owned(),
        tag("gbeng"),
        tag("gbsct"),
        tag("gbwls"),
        tag("gb"),
        tag("eng"),
        tag("abcdef"),
        tag("g"),
        format!("\u{1F3F4}{}", tag("gbeng")),
        flag("gben"),
        flag("gbengx"),
        flag("GBENG"),
        "a".to_owned(),
        "\u{1F600}".to_owned(),
        "\u{E0001}".to_owned(),
    ];
    let run = prop::collection::vec(prop::sample::select(pieces), 0..5).prop_map(|v| v.concat());
    let flags = Just(vec![flag("gbeng"), flag("gbsct"), flag("gbwls")]).prop_shuffle();
    (flags, prop::collection::vec(run, 4)).prop_map(|(flags, runs)| {
        let mut text = runs[0].clone();
        for (flag, run) in flags.iter().zip(&runs[1..]) {
            text.push_str(flag);
            text.push_str(run);
        }
        text
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// CFG-DEV-9: a tag character hides only inside one of the three RGI flag sequences; every
    /// other tag, and every offset that is not a character's start, stays shown. Guards
    /// `symbols::in_emoji_tag_sequence` (cog 8). Would have caught 45b9154d (only the three RGI
    /// sequences hide their tags), 6b762bb1 (a tag sequence draws as its emoji) and 2c7d9cbc
    /// (bidi controls and tag characters stay visible).
    #[test]
    fn only_rgi_flag_sequences_hide_their_tags(text in tag_text()) {
        let hidden = tag_sequence_bytes(&text);
        prop_assert!(hidden.len() >= 3, "every run holds the three RGI sequences");
        for offset in 0..=text.len() + 1 {
            let expected = text.is_char_boundary(offset)
                && hidden.iter().any(|range| range.contains(&offset));
            prop_assert_eq!(
                in_emoji_tag_sequence(&text, offset),
                expected,
                "offset {} of {:?}",
                offset,
                text.escape_unicode().to_string()
            );
        }
    }
}

// MARK: - Find in Files filters (Wine's PathMatchSpecW)

/// A unit's simple upper case, as `towupper` gives it for these characters.
fn upper(unit: u16) -> u16 {
    char::from_u32(u32::from(unit))
        .map(|c| {
            let mut upper = c.to_uppercase();
            match (upper.next(), upper.next()) {
                (Some(single), None) if (single as u32) <= 0xFFFF => single as u16,
                _ => unit,
            }
        })
        .unwrap_or(unit)
}

/// Wine's `path_match_maskW`, backtracking, transcribed: the mask runs to its `;` or its end.
fn wine_mask(name: &[u16], mask: &[u16]) -> bool {
    let (star, question, semicolon) = (u16::from(b'*'), u16::from(b'?'), u16::from(b';'));
    let (mut n, mut m) = (0, 0);
    while n < name.len() && m < mask.len() && mask[m] != semicolon {
        if mask[m] == star {
            return (n..=name.len()).any(|from| wine_mask(&name[from..], &mask[m + 1..]));
        }
        if upper(mask[m]) != upper(name[n]) && mask[m] != question {
            return false;
        }
        n += 1;
        m += 1;
    }
    if n == name.len() {
        while m < mask.len() && mask[m] == star {
            m += 1;
        }
        return m == mask.len() || mask[m] == semicolon;
    }
    false
}

/// Wine's `PathMatchSpecW`: `*.*` matches all; each mask after leading spaces, `;`-separated.
fn wine_spec(name: &str, spec: &str) -> bool {
    if spec == "*.*" {
        return true;
    }
    let name: Vec<u16> = name.encode_utf16().collect();
    let mask: Vec<u16> = spec.encode_utf16().collect();
    let mut at = 0;
    while at < mask.len() {
        while at < mask.len() && mask[at] == u16::from(b' ') {
            at += 1;
        }
        if wine_mask(&name, &mask[at..]) {
            return true;
        }
        while at < mask.len() && mask[at] != u16::from(b';') {
            at += 1;
        }
        if at < mask.len() {
            at += 1;
        }
    }
    false
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// Find in Files' filter masks answer as Wine's backtracking `PathMatchSpecW` does, by UTF-16
    /// unit and case-insensitively, for every non-empty name. Guards `matches_mask` (cog 12) and
    /// `matches_file` (cog 8). Would have caught 4f8fdce7 (masks matched by character, not by
    /// UTF-16 unit, so a supplementary character took one `?` instead of two).
    #[test]
    fn filter_masks_match_as_wine_does(
        name in prop::collection::vec(
            prop::sample::select(&["a", "A", "b", ".", "\u{e9}", "\u{c9}", "\u{1f600}"][..]), 1..8,
        ).prop_map(|v| v.concat()),
        spec in prop::collection::vec(
            prop::sample::select(&["a", "B", ".", "*", "?", ";", " ", "\u{e9}", "\u{1f600}"][..]), 0..10,
        ).prop_map(|v| v.concat()),
    ) {
        prop_assert_eq!(path_match_spec(&name, &spec), wine_spec(&name, &spec), "{:?} {:?}", name, spec);
    }
}

// MARK: - EditorConfig section globs

/// A reference glob over characters, by backtracking: `**` (any run of `*` longer than one)
/// matches anything and, followed by `/`, any run of whole folders; `*` any run without `/`;
/// `?` one character other than `/`.
fn glob(pattern: &[char], name: &[char]) -> bool {
    match pattern.split_first() {
        None => name.is_empty(),
        Some(('*', _)) => {
            let stars = pattern.iter().take_while(|&&c| c == '*').count();
            let rest = &pattern[stars..];
            if stars == 1 {
                let run = name.iter().take_while(|&&c| c != '/').count();
                (0..=run).any(|skip| glob(rest, &name[skip..]))
            } else if let Some(('/', after)) = rest.split_first() {
                glob(after, name)
                    || (0..name.len())
                        .filter(|&at| name[at] == '/')
                        .any(|at| glob(after, &name[at + 1..]))
            } else {
                (0..=name.len()).any(|skip| glob(rest, &name[skip..]))
            }
        }
        Some((&c, rest)) => match name.split_first() {
            Some((&n, tail)) if (c == '?' && n != '/') || c == n => glob(rest, tail),
            _ => false,
        },
    }
}

/// The section glob as Tessera applies it: a pattern without `/` matches the file name, one
/// with `/` the whole relative path; `*` and `**` alone match every file; a pattern over 256
/// bytes or a target over 4096 bytes matches nothing; the first `{a,b}` expands to at most 32
/// trimmed alternatives. `[` and `]` are literal: Tessera has no character classes.
fn section_matches(pattern: &str, path: &str) -> bool {
    if pattern == "*" || pattern == "**" {
        return true;
    }
    let target = if pattern.contains('/') {
        path.trim_start_matches('/')
    } else {
        path.rsplit('/').next().unwrap_or(path)
    };
    let pattern = pattern.trim_start_matches('/');
    if pattern.len() > 256 || target.len() > 4096 {
        return false;
    }
    let braces = pattern.find('{').and_then(|open| {
        pattern[open + 1..]
            .find('}')
            .map(|close| (open, open + 1 + close))
    });
    let expanded: Vec<String> = match braces {
        Some((open, close)) => pattern[open + 1..close]
            .split(',')
            .take(32)
            .map(|alt| {
                format!(
                    "{}{}{}",
                    &pattern[..open],
                    alt.trim(),
                    &pattern[close + 1..]
                )
            })
            .collect(),
        None => vec![pattern.to_owned()],
    };
    let target: Vec<char> = target.chars().collect();
    expanded
        .iter()
        .any(|p| glob(&p.chars().collect::<Vec<_>>(), &target))
}

fn section_applies(pattern: &str, path: &str) -> bool {
    let config = format!("[{pattern}]\nindent_size = 4\n");
    parse_editorconfig(&config, path).1.tab_size == Some(4)
}

/// The caps count bytes, not characters: two-byte `é` takes a pattern or a name over its cap at
/// half as many characters. A brace takes its first 32 alternatives.
#[test]
fn editorconfig_caps_count_bytes() {
    let e = |n: usize| "\u{e9}".repeat(n);
    assert!(
        section_applies(&e(128), &e(128)),
        "256 bytes is within the pattern cap"
    );
    assert!(
        !section_applies(&e(129), &e(129)),
        "258 bytes, 129 characters, is over it"
    );
    assert!(
        section_applies(&"?".repeat(128), &e(128)),
        "? takes one two-byte character"
    );
    let one_then_any = format!("{}*", e(1));
    assert!(
        section_applies(&one_then_any, &e(2048)),
        "4096 bytes is within the name cap"
    );
    assert!(
        !section_applies(&one_then_any, &e(2049)),
        "4098 bytes, 2049 characters, is over it"
    );
    let alternatives: Vec<String> = (0..33).map(|i| format!("a{i}")).collect();
    let braces = format!("{{{}}}", alternatives.join(","));
    assert!(
        section_applies(&braces, "a31"),
        "the 32nd brace alternative counts"
    );
    assert!(!section_applies(&braces, "a32"), "the 33rd is past the cap");
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// An `.editorconfig` section applies to a file exactly when its glob matches, `?` taking one
    /// character, whatever its UTF-8 length, brace alternatives included. Guards
    /// `glob_match_slice` (cog 59), `editorconfig_glob_matches` (cog 8) and `parse_editorconfig`
    /// (cog 23). Covers the glob bounds of 52fab01c and fee2fcbf.
    #[test]
    fn editorconfig_sections_match_by_character(
        pattern in prop::collection::vec(
            prop::sample::select(&[
                "a", ".", "/", "*", "**", "?", "\u{e9}", "\u{1f600}", "[", "]", "[a\u{e9}]",
                "{", "}", ",", "{\u{e9},\u{1f600}}", "{a, ?}", "{\u{e9}?,a*}",
            ][..]),
            1..7,
        ).prop_map(|v| v.concat()),
        path in prop::collection::vec(
            prop::sample::select(&["a", ".", "/", "\u{e9}", "\u{1f600}", "[", "]", "{", "}", ","][..]),
            1..8,
        ).prop_map(|v| v.concat()),
    ) {
        prop_assert_eq!(
            section_applies(&pattern, &path),
            section_matches(&pattern, &path),
            "[{}] {:?}",
            pattern,
            path
        );
    }
}

// MARK: - Command line -p

fn caret_text() -> impl Strategy<Value = String> {
    prop::collection::vec(
        prop::sample::select(&["a", "\r\n", "\r", "\n", "\u{65e5}", "\u{3042}", "\u{ff71}"][..]),
        0..16,
    )
    .prop_map(|v| v.concat())
}

/// Whether `at` is a caret position: a character's start, not between a CR LF's two bytes.
fn caret_stop(text: &str, at: usize) -> bool {
    text.is_char_boundary(at)
        && !(at > 0 && text[..at].ends_with('\r') && text[at..].starts_with('\n'))
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// `-p<position>` lands on the first caret stop at or after the position, counted in the
    /// document's own bytes: UTF-8's, or the code page's for an ANSI document. Guards
    /// `caret_position` (cog 7). Would have caught 9e629074 (an ANSI document's `-p` counted in
    /// UTF-8 bytes rather than its code page's).
    #[test]
    fn dash_p_lands_on_the_next_caret_stop(text in caret_text(), position in 0u64..80, ansi: bool) {
        let page = ansi.then(|| CodePage::new(932).expect("Shift-JIS"));
        let at = caret_position(&text, page, position);
        prop_assert!(caret_stop(&text, at), "{} in {:?}", at, text);
        // The UTF-8 offset the position names: past as many characters as its bytes cover.
        let wanted = match page {
            None => usize::try_from(position).expect("small").min(text.len()),
            Some(page) => {
                let mut covered = 0u64;
                let mut offset = text.len();
                for (start, c) in text.char_indices() {
                    if covered >= position {
                        offset = start;
                        break;
                    }
                    covered += page.encode(c.encode_utf8(&mut [0; 4])).len() as u64;
                    if covered > position {
                        // Inside the character: Scintilla moves on to the next one.
                        offset = start + c.len_utf8();
                        break;
                    }
                }
                offset
            }
        };
        let expected = (wanted..=text.len()).find(|&at| caret_stop(&text, at)).expect("the end");
        prop_assert_eq!(at, expected, "{:?} position {}", text, position);
    }
}
