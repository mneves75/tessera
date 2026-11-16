//! Edit › Line Operations › Sort Lines (docs/spec/03-editing.md, EDIT-SORT-1): the
//! sorters of Notepad++ v8.9.9's `MISC/Common/Sorters.h` and `SortLocale.cpp`, ported to pure
//! functions. Comparisons run on UTF-16 code units, as Notepad++'s `std::wstring` does, and
//! columns count UTF-16 code units.
//!
//! One departure: without columns Notepad++ uses `std::sort`, which may reorder lines whose keys
//! compare equal; Tessera always sorts stably, which is one of the orders `std::sort` may give.

use std::cmp::Ordering;

use icu_collator::options::{AlternateHandling, CaseLevel, CollatorOptions, Strength};
use icu_collator::preferences::CollationNumericOrdering;
use icu_collator::{CollatorBorrowed, CollatorPreferences};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortKind {
    /// `LexicographicSorter`, `Sorters.h:74-113`.
    Lexicographic,
    /// `LexicographicCaseInsensitiveSorter`, `Sorters.h:116-154`: `_wcsicmp` in the C locale
    /// (Notepad++ never calls `setlocale`), which lowercases `A-Z` only.
    LexicographicIgnoreCase,
    /// `IntegerSorter`, `Sorters.h:156-500`: digit runs compare as numbers of any length.
    Integer,
    /// `DecimalCommaSorter`, `Sorters.h:603-617`.
    DecimalComma,
    /// `DecimalDotSorter`, `Sorters.h:620-633`.
    DecimalDot,
    /// `LineLengthSorter`, `Sorters.h:660-701`.
    Length,
    /// `ReverseSorter`, `Sorters.h:635-643`: ignores direction and columns.
    Reverse,
    /// `RandomSorter`, `Sorters.h:645-657`: a shuffle from `seed`, ignoring direction and
    /// columns. Notepad++ seeds `std::default_random_engine` with `time(NULL)`; its sequence is
    /// the C++ library's, so Tessera only keeps the contract: one seed, one order.
    Random { seed: u64 },
}

/// The column range of a rectangular or thin selection (`NppCommands.cpp:950-985`), in UTF-16
/// code units. `to == 0` means the whole line (`Sorters.h:61-64`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Columns {
    pub from: usize,
    pub to: usize,
}

/// A decimal sort stopped at this line, counted from 0 within `lines`. Notepad++ reports it as
/// "Unable to perform numeric sorting due to line N" with N one-based in the document
/// (`NppCommands.cpp:1044-1055`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotANumber(pub usize);

/// `ISorter::getSortKey`, `Sorters.h:36-60`.
fn sort_key(line: &[u16], columns: Columns) -> &[u16] {
    if columns.to == 0 {
        line
    } else if line.len() < columns.from {
        &[]
    } else if columns.from == columns.to {
        &line[columns.from..]
    } else {
        let end = line.len().min(columns.to);
        &line[columns.from..end]
    }
}

/// The order Notepad++'s sorter of `kind` puts `lines` in: `order[i]` is the index of the line
/// that goes `i`th. Only the decimal sorters can fail.
pub fn sort_order(
    lines: &[&str],
    kind: SortKind,
    descending: bool,
    columns: Columns,
) -> Result<Vec<usize>, NotANumber> {
    let units: Vec<Vec<u16>> = lines.iter().map(|l| l.encode_utf16().collect()).collect();
    let keys: Vec<&[u16]> = units.iter().map(|u| sort_key(u, columns)).collect();
    let mut order: Vec<usize> = (0..lines.len()).collect();
    let directed = |ordering: Ordering| {
        if descending {
            ordering.reverse()
        } else {
            ordering
        }
    };
    match kind {
        SortKind::Reverse => order.reverse(),
        SortKind::Lexicographic => order.sort_by(|&a, &b| directed(keys[a].cmp(keys[b]))),
        SortKind::LexicographicIgnoreCase => {
            order.sort_by(|&a, &b| directed(ascii_lowercase_cmp(keys[a], keys[b])))
        }
        SortKind::Integer => merge_sort_by(&mut order, |&a, &b| {
            directed(integer_compare(keys[a], keys[b]).cmp(&0))
        }),
        SortKind::Length => order.sort_by(|&a, &b| directed(keys[a].len().cmp(&keys[b].len()))),
        SortKind::DecimalComma | SortKind::DecimalDot => {
            order = decimal_order(&keys, kind == SortKind::DecimalComma, descending)?;
        }
        SortKind::Random { seed } => shuffle(&mut order, seed),
    }
    Ok(order)
}

/// A stable bottom-up merge sort that never panics, whatever `compare` answers. The integer
/// comparison is not a total order (`integer_compare`), and `slice::sort_by` may panic on one
/// since Rust 1.81; Notepad++'s `std::sort` and `std::stable_sort` are undefined behavior on it
/// (C++ [alg.sorting]/3 requires a strict weak ordering), so the order such keys get is
/// implementation-defined. For a consistent comparison this is the one stable order.
fn merge_sort_by<T: Copy>(items: &mut [T], mut compare: impl FnMut(&T, &T) -> Ordering) {
    let len = items.len();
    let mut buffer = items.to_vec();
    let mut width = 1;
    while width < len {
        let mut start = 0;
        while start < len {
            let middle = (start + width).min(len);
            let end = (start + 2 * width).min(len);
            let (mut left, mut right) = (start, middle);
            for slot in &mut buffer[start..end] {
                // The right item goes first only when it is strictly less: equal items keep
                // their order.
                let take_right = left == middle
                    || (right < end && compare(&items[right], &items[left]) == Ordering::Less);
                if take_right {
                    *slot = items[right];
                    right += 1;
                } else {
                    *slot = items[left];
                    left += 1;
                }
            }
            start = end;
        }
        items.copy_from_slice(&buffer);
        width *= 2;
    }
}

/// Fisher-Yates over xorshift64, which needs a non-zero state.
fn shuffle(order: &mut [usize], seed: u64) {
    let mut state = seed | 1;
    for i in (1..order.len()).rev() {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        order.swap(i, (state % (i as u64 + 1)) as usize);
    }
}

/// `_wcsicmp` on `c_str()`: each key ends at its first NUL, and `A-Z` fold to lowercase.
fn ascii_lowercase_cmp(a: &[u16], b: &[u16]) -> Ordering {
    let lower = |unit: &u16| match *unit {
        unit @ 0x41..=0x5A => unit + 0x20,
        unit => unit,
    };
    let c_str = |s: &[u16]| {
        s.iter()
            .take_while(|unit| **unit != 0)
            .map(lower)
            .collect::<Vec<_>>()
    };
    c_str(a).cmp(&c_str(b))
}

fn is_digit(unit: u16) -> bool {
    (u16::from(b'0')..=u16::from(b'9')).contains(&unit)
}

const MINUS: u16 = b'-' as u16;
const ZERO: u16 = b'0' as u16;

fn signum(ordering: Ordering) -> i64 {
    match ordering {
        Ordering::Less => -1,
        Ordering::Equal => 0,
        Ordering::Greater => 1,
    }
}

/// `IntegerSorter`'s comparison, `Sorters.h:161-327`, step for step: a negative result means `a`
/// sorts first.
fn integer_compare(a: &[u16], b: &[u16]) -> i64 {
    let mut result: i64 = 0;
    let (mut ai, mut bi) = (0usize, 0usize);
    while result == 0 {
        if ai >= a.len() || bi >= b.len() {
            result = signum(a[ai.min(a.len())..].cmp(&b[bi.min(b.len())..]));
            break;
        }
        let mut a_is_number = is_digit(a[ai]);
        let mut a_sign = 1i64;
        if !a_is_number && ai + 1 < a.len() {
            a_is_number = a[ai] == MINUS && is_digit(a[ai + 1]);
            a_sign = -1;
        }
        let mut b_is_number = is_digit(b[bi]);
        let mut b_sign = 1i64;
        if !b_is_number && bi + 1 < b.len() {
            b_is_number = b[bi] == MINUS && is_digit(b[bi + 1]);
            b_sign = -1;
        }
        if a_is_number != b_is_number {
            result = i64::from(a[ai]) - i64::from(b[bi]);
            ai += 1;
            bi += 1;
        } else if a_is_number {
            if a_sign != b_sign {
                result = if a_sign == 1 { 1 } else { -1 };
            } else {
                if a_sign == -1 {
                    ai += 1;
                    bi += 1;
                }
                let digits_end = |s: &[u16], from: usize| {
                    s[from..]
                        .iter()
                        .position(|u| !is_digit(*u))
                        .map_or(s.len(), |p| from + p)
                };
                let a_end = digits_end(a, ai);
                let b_end = digits_end(b, bi);
                let mut a_zeros = 0i64;
                while ai < a.len() && a[ai] == ZERO {
                    a_zeros += 1;
                    ai += 1;
                }
                let mut b_zeros = 0i64;
                while bi < b.len() && b[bi] == ZERO {
                    b_zeros += 1;
                    bi += 1;
                }
                let (a_length, b_length) = (a_end - ai, b_end - bi);
                if a_length != b_length {
                    result = signum(a_length.cmp(&b_length)) * a_sign;
                } else {
                    while result == 0
                        && ai < a.len()
                        && is_digit(a[ai])
                        && bi < b.len()
                        && is_digit(b[bi])
                    {
                        result = (i64::from(a[ai]) - i64::from(b[bi])) * a_sign;
                        ai += 1;
                        bi += 1;
                    }
                    if result == 0 {
                        result = b_zeros - a_zeros;
                    }
                }
            }
        } else {
            if a[ai] == MINUS {
                ai += 1;
            }
            if b[bi] == MINUS {
                bi += 1;
            }
            let chunk_end = |s: &[u16], from: usize| {
                s[from..]
                    .iter()
                    .position(|u| is_digit(*u) || *u == MINUS)
                    .map(|p| from + p)
            };
            let a_end = chunk_end(a, ai);
            let b_end = chunk_end(b, bi);
            result = signum(a[ai..a_end.unwrap_or(a.len())].cmp(&b[bi..b_end.unwrap_or(b.len())]));
            // npos: the next pass compares what is left, which is nothing on that side.
            ai = a_end.unwrap_or(usize::MAX);
            bi = b_end.unwrap_or(usize::MAX);
        }
    }
    result
}

/// `NumericSorter<double>::sort`, `Sorters.h:524-582`: lines whose prepared key is only
/// whitespace keep their order and go first ascending, last descending.
fn decimal_order(keys: &[&[u16]], comma: bool, descending: bool) -> Result<Vec<usize>, NotANumber> {
    let mut empties = Vec::new();
    let mut numbers = Vec::new();
    for (index, key) in keys.iter().enumerate() {
        let prepared = prepare_decimal(key, comma);
        if prepared.iter().all(|u| is_space(*u)) {
            empties.push(index);
        } else {
            numbers.push((index, wcstod(&prepared).ok_or(NotANumber(index))?));
        }
    }
    merge_sort_by(&mut numbers, |a, b| {
        let ordering = a.1.partial_cmp(&b.1).unwrap_or(Ordering::Equal);
        if descending {
            ordering.reverse()
        } else {
            ordering
        }
    });
    let numbers = numbers.into_iter().map(|(index, _)| index);
    Ok(if descending {
        numbers.chain(empties).collect()
    } else {
        empties.into_iter().chain(numbers).collect()
    })
}

fn is_space(unit: u16) -> bool {
    matches!(unit, 0x20 | 0x09 | 0x0D | 0x0A)
}

/// `stringTakeWhileAdmissable` (`Common.cpp:899-911`) over `" \t\r\n0123456789,-"` then `,` to
/// `.` (comma), or over `" \t\r\n0123456789.-"` (dot).
fn prepare_decimal(key: &[u16], comma: bool) -> Vec<u16> {
    let separator = if comma { b',' } else { b'.' };
    key.iter()
        .take_while(|u| {
            is_space(**u) || is_digit(**u) || **u == MINUS || **u == u16::from(separator)
        })
        .map(|u| {
            if *u == u16::from(b',') {
                u16::from(b'.')
            } else {
                *u
            }
        })
        .collect()
}

/// `stodLocale` (`Common.cpp:914-932`): `_wcstod_l` in en-US on an admissible string, so the
/// longest prefix of spaces, an optional `-`, digits and at most one `.` with a digit somewhere.
/// `None` when nothing parses or `stodLocale` would see `ERANGE` (`Common.cpp:927-928`):
/// overflow, an underflow to zero from a non-zero mantissa, and a subnormal result, which UCRT
/// reports as `ERANGE` too. The subnormal boundary is unverified without a Windows run.
fn wcstod(prepared: &[u16]) -> Option<f64> {
    let mut i = prepared.iter().take_while(|u| is_space(**u)).count();
    let start = i;
    if prepared.get(i) == Some(&MINUS) {
        i += 1;
    }
    let integer = prepared[i..].iter().take_while(|u| is_digit(**u)).count();
    i += integer;
    let mut fraction = 0;
    if prepared.get(i) == Some(&u16::from(b'.')) {
        fraction = prepared[i + 1..]
            .iter()
            .take_while(|u| is_digit(**u))
            .count();
        if integer + fraction > 0 {
            i += 1 + fraction;
        }
    }
    if integer + fraction == 0 {
        return None;
    }
    let text = String::from_utf16_lossy(&prepared[start..i]);
    let value: f64 = text.parse().ok()?;
    let nonzero_digit = text.bytes().any(|b| (b'1'..=b'9').contains(&b));
    let underflow = if value == 0.0 {
        nonzero_digit
    } else {
        value.abs() < f64::MIN_POSITIVE
    };
    if value.is_infinite() || underflow {
        return None;
    }
    Some(value)
}

/// `SortLocale`'s options (`SortLocale.h:34-37`); Notepad++ v8.9.9 never changes the defaults.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocaleOptions {
    pub case_sensitive: bool,
    pub digits_as_numbers: bool,
    pub ignore_diacritics: bool,
    pub ignore_symbols: bool,
}

impl Default for LocaleOptions {
    fn default() -> Self {
        LocaleOptions {
            case_sensitive: false,
            digits_as_numbers: true,
            ignore_diacritics: false,
            ignore_symbols: false,
        }
    }
}

/// Sort Lines in Locale Order (`SortLocale.cpp:28-317`): the stable order of `keys` under the
/// user's locale. Notepad++ asks Windows for `LCMapStringEx` sort keys; Tessera maps its flags
/// onto Unicode collation (ignore case: secondary strength; ignore diacritics: primary; digits
/// as numbers: numeric ordering; ignore symbols: shifted). Unverified against Windows: the two
/// tables can disagree on ties and on symbols.
pub fn locale_order(
    keys: &[&str],
    locale: &str,
    options: LocaleOptions,
    descending: bool,
) -> Vec<usize> {
    let locale =
        icu_locale_core::Locale::try_from_str(locale).unwrap_or(icu_locale_core::Locale::UNKNOWN);
    let mut preferences = CollatorPreferences::from(&locale);
    if options.digits_as_numbers {
        preferences.numeric_ordering = Some(CollationNumericOrdering::True);
    }
    let mut collator_options = CollatorOptions::default();
    collator_options.strength = Some(match (options.ignore_diacritics, options.case_sensitive) {
        (true, _) => Strength::Primary,
        (false, false) => Strength::Secondary,
        (false, true) => Strength::Tertiary,
    });
    if options.ignore_diacritics && options.case_sensitive {
        collator_options.case_level = Some(CaseLevel::On);
    }
    if options.ignore_symbols {
        collator_options.alternate_handling = Some(AlternateHandling::Shifted);
    }
    let mut order: Vec<usize> = (0..keys.len()).collect();
    let Ok(collator) = CollatorBorrowed::try_new(preferences, collator_options) else {
        return order;
    };
    merge_sort_by(&mut order, |&a, &b| {
        let ordering = collator.compare(keys[a], keys[b]);
        if descending {
            ordering.reverse()
        } else {
            ordering
        }
    });
    order
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `IntegerSorter`'s comparison is not a total order (a lone `-` reads differently by what
    /// follows it, and non-numbers subtract code units), and Rust's `sort_by` may panic on such a
    /// comparator. Lines drawn from digits, `-`, `.`, `,`, spaces and letters, from fixed seeds,
    /// go through every numeric kind both ways: none panics, and each order is a permutation.
    #[test]
    fn numeric_sorts_never_panic_on_any_lines() {
        const ALPHABET: &[u8] = b"0123456789--..,,  aZ";
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let kinds = [
            SortKind::Integer,
            SortKind::DecimalComma,
            SortKind::DecimalDot,
        ];
        for case in 0..2400 {
            let count = (next() % 64) as usize;
            let lines: Vec<String> = (0..count)
                .map(|_| {
                    let len = (next() % 7) as usize;
                    (0..len)
                        .map(|_| ALPHABET[(next() % ALPHABET.len() as u64) as usize] as char)
                        .collect()
                })
                .collect();
            let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
            for kind in kinds {
                for descending in [false, true] {
                    if let Ok(mut order) = sort_order(&lines, kind, descending, Columns::default())
                    {
                        order.sort_unstable();
                        assert!(order.iter().copied().eq(0..count), "case {case}: {lines:?}");
                    }
                }
            }
        }
    }

    fn sorted<'a>(
        lines: &[&'a str],
        kind: SortKind,
        descending: bool,
        columns: Columns,
    ) -> Vec<&'a str> {
        sort_order(lines, kind, descending, columns)
            .expect("sorts")
            .into_iter()
            .map(|i| lines[i])
            .collect()
    }

    const WHOLE: Columns = Columns { from: 0, to: 0 };

    /// Expectations walk `Sorters.h:161-327` by hand: digits sort before letters (`'3' - 'a'`);
    /// a `-` before a digit makes a negative number, and positive beats negative; longer digit
    /// runs are larger whatever their length; at equal value more leading zeros sort first
    /// (`bZeroNum - aZeroNum`); an empty line sorts first.
    #[test]
    fn integer_sort_matches() {
        let input = [
            "b",
            "a10",
            "x123456789012345678901234567890",
            "a9",
            "-5",
            "a-1",
            "",
            "3",
            "a09",
            "-10",
            "x99",
        ];
        let ascending = [
            "",
            "-10",
            "-5",
            "3",
            "a-1",
            "a09",
            "a9",
            "a10",
            "b",
            "x99",
            "x123456789012345678901234567890",
        ];
        assert_eq!(sorted(&input, SortKind::Integer, false, WHOLE), ascending);
        let mut descending = ascending;
        descending.reverse();
        assert_eq!(sorted(&input, SortKind::Integer, true, WHOLE), descending);

        // Columns 1..3 take substr(1, 2); a line shorter than `from` has an empty key.
        let columns = Columns { from: 1, to: 3 };
        assert_eq!(
            sorted(
                &["z20", "a10", "q3x", ""],
                SortKind::Integer,
                false,
                columns
            ),
            ["", "q3x", "a10", "z20"]
        );
        // from == to takes the rest of the line.
        let rest = Columns { from: 2, to: 2 };
        assert_eq!(
            sorted(&["xx100", "yy20", "zz3"], SortKind::Integer, false, rest),
            ["zz3", "yy20", "xx100"]
        );
        // "-a" and "a" compare equal (the string branch skips a lone `-`): input order stays.
        assert_eq!(
            sorted(&["-a", "a"], SortKind::Integer, false, WHOLE),
            ["-a", "a"]
        );
    }

    /// `NumericSorter` and `stodLocale` by hand: the key is cut at the first character outside
    /// the admissible set, whitespace-only keys are set aside (first ascending, last
    /// descending), and a key that does not parse stops the sort at its line.
    #[test]
    fn decimal_sorts() {
        let input = ["10.5", "", "2", "  ", "-1.25", "3.75abc", "1e5"];
        assert_eq!(
            sorted(&input, SortKind::DecimalDot, false, WHOLE),
            ["", "  ", "-1.25", "1e5", "2", "3.75abc", "10.5"]
        );
        assert_eq!(
            sorted(&input, SortKind::DecimalDot, true, WHOLE),
            ["10.5", "3.75abc", "2", "1e5", "-1.25", "", "  "]
        );
        // Comma: `,` is the separator and `.` ends the key, so "1.5" reads as 1.
        assert_eq!(
            sorted(
                &["1,5", "1.5", "-0,25", "2"],
                SortKind::DecimalComma,
                false,
                WHOLE
            ),
            ["-0,25", "1.5", "1,5", "2"]
        );
        // Dot: `,` ends the key, so "1,5" reads as 1.
        assert_eq!(
            sorted(&["1,5", "0.5", "2"], SortKind::DecimalDot, false, WHOLE),
            ["0.5", "1,5", "2"]
        );
        // "abc" keeps nothing, so it is empty, not an error; "-" alone does not parse.
        assert_eq!(
            sort_order(&["1", "abc", "-"], SortKind::DecimalDot, false, WHOLE),
            Err(NotANumber(2))
        );
        // Overflow is ERANGE.
        let huge = format!("1{}", "0".repeat(400));
        assert_eq!(
            sort_order(&["1", &huge], SortKind::DecimalDot, false, WHOLE),
            Err(NotANumber(1))
        );
        // A subnormal result (1e-308) is ERANGE under UCRT, so it stops the sort; 1e-307 is a
        // normal double and sorts. The boundary is unverified without a Windows run.
        let subnormal = format!("0.{}1", "0".repeat(307));
        assert_eq!(
            sort_order(&["1", &subnormal], SortKind::DecimalDot, false, WHOLE),
            Err(NotANumber(1))
        );
        let normal = format!("0.{}1", "0".repeat(306));
        assert_eq!(
            sorted(&["1", &normal], SortKind::DecimalDot, false, WHOLE),
            [normal.as_str(), "1"]
        );
        // Equal values keep their order (stable_sort); columns pick the key.
        assert_eq!(
            sorted(&["2a", "1", "2b"], SortKind::DecimalDot, false, WHOLE),
            ["1", "2a", "2b"]
        );
        assert_eq!(
            sorted(
                &["a|9", "b|10", "c|"],
                SortKind::DecimalDot,
                false,
                Columns { from: 2, to: 2 }
            ),
            ["c|", "a|9", "b|10"]
        );
    }

    #[test]
    fn lexicographic_length_and_reverse() {
        let input = ["b", "_x", "A", "a"];
        assert_eq!(
            sorted(&input, SortKind::Lexicographic, false, WHOLE),
            ["A", "_x", "a", "b"]
        );
        // `_wcsicmp` lowercases, so `_` (0x5F) sorts before `a` (0x61) and A/a tie.
        assert_eq!(
            sorted(&input, SortKind::LexicographicIgnoreCase, false, WHOLE),
            ["_x", "A", "a", "b"]
        );
        assert_eq!(
            sorted(&["ccc", "a", "bb"], SortKind::Length, true, WHOLE),
            ["ccc", "bb", "a"]
        );
        assert_eq!(
            sorted(
                &["1", "3", "2"],
                SortKind::Reverse,
                false,
                Columns { from: 1, to: 4 }
            ),
            ["2", "3", "1"]
        );
        // `_wcsicmp` reads C strings, so both keys end at a NUL and "a\0z" ties "a\0a" (stable, with
        // or without columns); `std::wstring::compare` reads the whole key (Sorters.h:79-110).
        let nul = ["a\0z", "a\0a"];
        for columns in [WHOLE, Columns { from: 0, to: 3 }] {
            assert_eq!(
                sorted(&nul, SortKind::LexicographicIgnoreCase, false, columns),
                nul
            );
            assert_eq!(
                sorted(&nul, SortKind::Lexicographic, false, columns),
                ["a\0a", "a\0z"]
            );
        }
        // UTF-16 units, not bytes: "é" (U+00E9) sorts before "😀" (D83D DE00) and after "z".
        assert_eq!(
            sorted(&["😀", "é", "z"], SortKind::Lexicographic, false, WHOLE),
            ["z", "é", "😀"]
        );
    }

    /// `RandomSorter`'s contract: a permutation of the lines, the same for the same seed.
    #[test]
    fn random_order_is_a_seeded_permutation() {
        let lines: Vec<String> = (0..20).map(|i| i.to_string()).collect();
        let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
        let order =
            |seed| sort_order(&lines, SortKind::Random { seed }, false, WHOLE).expect("sorts");
        let first = order(7);
        assert_eq!(first, order(7), "one seed, one order");
        assert_ne!(first, order(8), "another seed, another order");
        assert_ne!(first, (0..20).collect::<Vec<_>>(), "the lines moved");
        let mut seen = first.clone();
        seen.sort_unstable();
        assert_eq!(seen, (0..20).collect::<Vec<_>>(), "every line once");
        assert!(
            sort_order(&[], SortKind::Random { seed: 7 }, false, WHOLE)
                .expect("sorts")
                .is_empty()
        );
    }

    /// Unverified: no Windows `LCMapStringEx` to compare against. These are the orders Unicode
    /// collation gives for English under Notepad++'s default flags.
    #[test]
    fn locale_sort() {
        let keys = ["file10", "zebra", "éclair", "File2", "eclair", "Apple"];
        let order = |options, descending| -> Vec<&str> {
            locale_order(&keys, "en", options, descending)
                .into_iter()
                .map(|i| keys[i])
                .collect()
        };
        let ascending = ["Apple", "eclair", "éclair", "File2", "file10", "zebra"];
        assert_eq!(order(LocaleOptions::default(), false), ascending);
        let mut descending = ascending;
        descending.reverse();
        assert_eq!(order(LocaleOptions::default(), true), descending);

        // Case-insensitive by default: B and b tie and keep their order.
        let ties = ["B", "b"];
        let tied = |options| -> Vec<&str> {
            locale_order(&ties, "en", options, false)
                .into_iter()
                .map(|i| ties[i])
                .collect()
        };
        assert_eq!(tied(LocaleOptions::default()), ["B", "b"]);
        let case_sensitive = LocaleOptions {
            case_sensitive: true,
            ..LocaleOptions::default()
        };
        assert_eq!(tied(case_sensitive), ["b", "B"]);

        // Ignoring symbols drops the `-`, so "ab" sorts before "a-c".
        let symbols = ["a-c", "ab"];
        let ignore_symbols = LocaleOptions {
            ignore_symbols: true,
            ..LocaleOptions::default()
        };
        assert_eq!(
            locale_order(&symbols, "en", LocaleOptions::default(), false),
            [0, 1]
        );
        assert_eq!(locale_order(&symbols, "en", ignore_symbols, false), [1, 0]);
    }
}
