//! Property tests (proptest) for the replacement formatter, with Boost itself as the oracle.

use npp_regex::{EmptyMatch, Error, FindFlags, SearchDocument};
use proptest::prelude::*;

const FIND_NEXT: FindFlags = FindFlags {
    match_case: true,
    whole_word: false,
    dot_matches_newline: false,
    empty_match: EmptyMatch::All,
    allow_empty_at_start: false,
    skip_crlf_as_one: true,
};

/// What `format_all` must give for a piece of a replacement.
#[derive(Clone, Debug)]
enum Out {
    /// Boost's output after a match of `a` captured as `k`.
    Text(String),
    /// Formatted, as Boost's own `format_perl` decides (an unterminated `$+{` name).
    Formatted,
    /// Refused: a `\x{…}` escape above FFFF, which Boost would put as one wide unit.
    Refused,
}

/// One piece of a replacement, with what `format_all` must give for it.
fn token() -> impl Strategy<Value = (String, Out)> {
    let literal = prop::sample::select(&["a", "x", "{", "}", "1", "F", " "][..])
        .prop_map(|s| (s.to_owned(), Out::Text(s.to_owned())));
    // A unit outside the surrogates (and not NUL, which ends Boost's C string), or a value above
    // FFFF, with optional leading zeros.
    let hex = (
        prop_oneof![1u32..0xD800, 0xE000u32..=0xFFFF, 0x1_0000u32..0x20_0000],
        0usize..3,
        any::<bool>(),
    )
        .prop_map(|(value, zeros, upper)| {
            let digits = if upper {
                format!("{value:X}")
            } else {
                format!("{value:x}")
            };
            let written = format!("\\x{{{}{digits}}}", "0".repeat(zeros));
            let out = match char::from_u32(value).filter(|_| value <= 0xFFFF) {
                Some(c) => Out::Text(String::from(c)),
                None => Out::Refused,
            };
            (written, out)
        });
    let fixed = prop::sample::select(vec![
        ("\\\\", Out::Text("\\".to_owned())),
        ("$&", Out::Text("a".to_owned())),
        ("$+{k}", Out::Text("a".to_owned())),
        ("\\n", Out::Text("\n".to_owned())),
        // The `$+{…}` syntax never hides a wide escape from the guard: inside a name, right
        // after one, after `$$`, or after a name left open.
        ("$+{\\x{1F600}}", Out::Refused),
        ("$+{k}\\x{10000}", Out::Refused),
        ("$$+{\\x{1F600}}", Out::Refused),
        ("$+{", Out::Formatted),
    ])
    .prop_map(|(w, out)| (w.to_owned(), out));
    prop_oneof![3 => literal, 2 => hex, 3 => fixed]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// A replacement is refused exactly when it holds a `\x{…}` escape above FFFF, which Boost
    /// would put as one wide unit and overflow its UTF-8 conversion, wherever `$+{…}` syntax puts
    /// it; otherwise the result is the one Boost's own formatter gives, an escaped backslash,
    /// `$&` and `$+{…}` spans included. Guards `wide_hex_escape` (cog 23) against the real
    /// formatter. Would have caught 19781a99 (refuse `\x{…}` wider than one UTF-16 unit),
    /// c47161a8 (refuse only what Boost emits above FFFF: leading zeros, upper and lower case)
    /// and 5c59f3b5 (never skip `$+{…}` spans).
    #[test]
    fn wide_hex_escapes_are_refused_and_the_rest_formats_as_boost_does(
        tokens in prop::collection::vec(token(), 0..8),
    ) {
        let format: String = tokens.iter().map(|(w, _)| w.as_str()).collect();
        let expected = tokens.iter().try_fold(Some(String::new()), |text, (_, out)| match out {
            Out::Refused => None,
            Out::Formatted => Some(None),
            Out::Text(piece) => Some(text.map(|t| t + piece)),
        });
        let mut doc = SearchDocument::new("a");
        prop_assert_eq!(doc.find("(?<k>a)", 0, 1, FIND_NEXT), Ok(Some(0..1)));
        match (doc.format_all(&format), expected) {
            (Ok(out), Some(Some(expected))) => prop_assert_eq!(out, expected, "{:?}", format),
            (Ok(_), Some(None)) | (Err(Error::Format(_)), None) => {}
            (got, expected) => {
                prop_assert!(false, "{:?}: got {:?}, expected {:?}", format, got, expected);
            }
        }
    }
}
