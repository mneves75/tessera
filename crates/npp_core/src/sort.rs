//! Edit › Line Operations › Sort Lines (docs/spec/03-editing.md, EDIT-SORT-1): the
//! sorters of Notepad++ v8.9.9's `MISC/Common/Sorters.h` and `SortLocale.cpp`, ported to pure
//! functions. Comparisons run on UTF-16 code units, as Notepad++'s `std::wstring` does, and
//! columns count UTF-16 code units.
//!
//! One departure: without columns Notepad++ uses `std::sort`, which may reorder lines whose keys
//! compare equal; Tessera always sorts stably, which is one of the orders `std::sort` may give.

use std::cmp::Ordering;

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
fn sort_key<T>(line: &[T], columns: Columns) -> &[T] {
    if columns.to == 0 {
        line
    } else if line.len() < columns.from || columns.from > columns.to {
        &[]
    } else if columns.from == columns.to {
        &line[columns.from..]
    } else {
        let end = line.len().min(columns.to);
        &line[columns.from..end]
    }
}

trait CodeUnit: Copy + Ord {
    fn to_u16(self) -> u16;
}

impl CodeUnit for u8 {
    #[inline]
    fn to_u16(self) -> u16 {
        u16::from(self)
    }
}

impl CodeUnit for u16 {
    #[inline]
    fn to_u16(self) -> u16 {
        self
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
    let mut order: Vec<usize> = (0..lines.len()).collect();
    match kind {
        SortKind::Reverse => {
            order.reverse();
            return Ok(order);
        }
        SortKind::Random { seed } => {
            shuffle(&mut order, seed);
            return Ok(order);
        }
        _ => {}
    }

    // Pure-ASCII lines have identical UTF-8 and UTF-16 code units, lengths, and column offsets,
    // so we can sort directly over borrowed byte slices with zero UTF-16 conversion or key copies.
    if lines.iter().all(|l| l.is_ascii()) {
        let keys: Vec<&[u8]> = lines
            .iter()
            .map(|l| sort_key(l.as_bytes(), columns))
            .collect();
        return sort_keys(&keys, order, kind, descending);
    }

    // Pack all UTF-16 code units into one flat buffer instead of one heap allocation per line.
    let total_units: usize = lines.iter().map(|l| l.len()).sum();
    let mut arena: Vec<u16> = Vec::with_capacity(total_units);
    let mut spans: Vec<(usize, usize)> = Vec::with_capacity(lines.len());
    for &line in lines {
        let start = arena.len();
        arena.extend(line.encode_utf16());
        spans.push((start, arena.len()));
    }
    let keys: Vec<&[u16]> = spans
        .iter()
        .map(|&(start, end)| sort_key(&arena[start..end], columns))
        .collect();
    sort_keys(&keys, order, kind, descending)
}

fn sort_keys<U: CodeUnit>(
    keys: &[&[U]],
    mut order: Vec<usize>,
    kind: SortKind,
    descending: bool,
) -> Result<Vec<usize>, NotANumber> {
    let directed = |ordering: Ordering| {
        if descending {
            ordering.reverse()
        } else {
            ordering
        }
    };
    match kind {
        SortKind::Reverse | SortKind::Random { .. } => unreachable!("handled before key encoding"),
        SortKind::Lexicographic => order.sort_by(|&a, &b| directed(keys[a].cmp(keys[b]))),
        SortKind::LexicographicIgnoreCase => {
            order.sort_by(|&a, &b| directed(ascii_lowercase_cmp(keys[a], keys[b])))
        }
        SortKind::Integer => merge_sort_by(&mut order, |&a, &b| {
            directed(integer_compare(keys[a], keys[b]).cmp(&0))
        }),
        SortKind::Length => order.sort_by(|&a, &b| directed(keys[a].len().cmp(&keys[b].len()))),
        SortKind::DecimalComma | SortKind::DecimalDot => {
            order = decimal_order(keys, kind == SortKind::DecimalComma, descending)?;
        }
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
fn ascii_lowercase_cmp<U: CodeUnit>(a: &[U], b: &[U]) -> Ordering {
    let lower = |unit: U| match unit.to_u16() {
        u @ 0x41..=0x5A => u + 0x20,
        u => u,
    };
    a.iter()
        .copied()
        .take_while(|u| u.to_u16() != 0)
        .map(lower)
        .cmp(b.iter().copied().take_while(|u| u.to_u16() != 0).map(lower))
}

#[inline]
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

fn parse_signed_digit<U: CodeUnit>(slice: &[U], idx: usize) -> (bool, i64) {
    let cur = slice[idx].to_u16();
    if is_digit(cur) {
        return (true, 1);
    }
    let neg = idx + 1 < slice.len() && cur == MINUS && is_digit(slice[idx + 1].to_u16());
    (neg, -1)
}

fn compare_numbers<U: CodeUnit>(
    a: &[U],
    ai: &mut usize,
    b: &[U],
    bi: &mut usize,
    a_sign: i64,
    b_sign: i64,
) -> i64 {
    if a_sign != b_sign {
        return if a_sign == 1 { 1 } else { -1 };
    }
    if a_sign == -1 {
        *ai += 1;
        *bi += 1;
    }
    let digits_end = |s: &[U], from: usize| {
        s[from..]
            .iter()
            .position(|u| !is_digit(u.to_u16()))
            .map_or(s.len(), |p| from + p)
    };
    let a_end = digits_end(a, *ai);
    let b_end = digits_end(b, *bi);
    let mut a_zeros = 0i64;
    while *ai < a.len() && a[*ai].to_u16() == ZERO {
        a_zeros += 1;
        *ai += 1;
    }
    let mut b_zeros = 0i64;
    while *bi < b.len() && b[*bi].to_u16() == ZERO {
        b_zeros += 1;
        *bi += 1;
    }
    let (a_length, b_length) = (a_end - *ai, b_end - *bi);
    if a_length != b_length {
        return signum(a_length.cmp(&b_length)) * a_sign;
    }
    while *ai < a.len() && is_digit(a[*ai].to_u16()) && *bi < b.len() && is_digit(b[*bi].to_u16()) {
        let diff = (i64::from(a[*ai].to_u16()) - i64::from(b[*bi].to_u16())) * a_sign;
        *ai += 1;
        *bi += 1;
        if diff != 0 {
            return diff;
        }
    }
    b_zeros - a_zeros
}

fn compare_non_numbers<U: CodeUnit>(a: &[U], ai: &mut usize, b: &[U], bi: &mut usize) -> i64 {
    if a[*ai].to_u16() == MINUS {
        *ai += 1;
    }
    if b[*bi].to_u16() == MINUS {
        *bi += 1;
    }
    let chunk_end = |s: &[U], from: usize| {
        s[from..]
            .iter()
            .position(|u| {
                let v = u.to_u16();
                is_digit(v) || v == MINUS
            })
            .map(|p| from + p)
    };
    let a_end = chunk_end(a, *ai);
    let b_end = chunk_end(b, *bi);
    let result = signum(a[*ai..a_end.unwrap_or(a.len())].cmp(&b[*bi..b_end.unwrap_or(b.len())]));
    // npos: the next pass compares what is left, which is nothing on that side.
    *ai = a_end.unwrap_or(usize::MAX);
    *bi = b_end.unwrap_or(usize::MAX);
    result
}

/// `IntegerSorter`'s comparison, `Sorters.h:161-327`, step for step: a negative result means `a`
/// sorts first.
fn integer_compare<U: CodeUnit>(a: &[U], b: &[U]) -> i64 {
    let mut result: i64 = 0;
    let (mut ai, mut bi) = (0usize, 0usize);
    while result == 0 {
        if ai >= a.len() || bi >= b.len() {
            result = signum(a[ai.min(a.len())..].cmp(&b[bi.min(b.len())..]));
            break;
        }
        let (a_is_number, a_sign) = parse_signed_digit(a, ai);
        let (b_is_number, b_sign) = parse_signed_digit(b, bi);
        if a_is_number != b_is_number {
            result = i64::from(a[ai].to_u16()) - i64::from(b[bi].to_u16());
            ai += 1;
            bi += 1;
        } else if a_is_number {
            result = compare_numbers(a, &mut ai, b, &mut bi, a_sign, b_sign);
        } else {
            result = compare_non_numbers(a, &mut ai, b, &mut bi);
        }
    }
    result
}

/// `NumericSorter<double>::sort`, `Sorters.h:524-582`: lines whose prepared key is only
/// whitespace keep their order and go first ascending, last descending.
fn decimal_order<U: CodeUnit>(
    keys: &[&[U]],
    comma: bool,
    descending: bool,
) -> Result<Vec<usize>, NotANumber> {
    let mut empties = Vec::new();
    let mut numbers = Vec::with_capacity(keys.len());
    let mut scratch = String::with_capacity(64);
    for (index, key) in keys.iter().enumerate() {
        prepare_decimal(key, comma, &mut scratch);
        if scratch.bytes().all(|b| is_space(u16::from(b))) {
            empties.push(index);
        } else {
            numbers.push((index, wcstod(&scratch).ok_or(NotANumber(index))?));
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
/// `.` (comma), or over `" \t\r\n0123456789.-"` (dot). Every admissible unit is ASCII.
fn prepare_decimal<U: CodeUnit>(key: &[U], comma: bool, out: &mut String) {
    out.clear();
    let separator = u16::from(if comma { b',' } else { b'.' });
    for &unit in key {
        let u = unit.to_u16();
        if is_space(u) || is_digit(u) || u == MINUS || u == separator {
            out.push(if u == u16::from(b',') {
                '.'
            } else {
                u as u8 as char
            });
        } else {
            break;
        }
    }
}

/// `stodLocale` (`Common.cpp:914-932`): `_wcstod_l` in en-US on an admissible ASCII string, so
/// the longest prefix of spaces, an optional `-`, digits and at most one `.` with a digit
/// somewhere. `None` when nothing parses or `stodLocale` would see `ERANGE`
/// (`Common.cpp:927-928`): overflow, an underflow to zero from a non-zero mantissa, and a
/// subnormal result, which UCRT reports as `ERANGE` too.
fn wcstod(prepared: &str) -> Option<f64> {
    let bytes = prepared.as_bytes();
    let mut i = bytes
        .iter()
        .take_while(|&&b| is_space(u16::from(b)))
        .count();
    let start = i;
    if bytes.get(i) == Some(&b'-') {
        i += 1;
    }
    let integer = bytes[i..].iter().take_while(|b| b.is_ascii_digit()).count();
    i += integer;
    let mut fraction = 0;
    if bytes.get(i) == Some(&b'.') {
        fraction = bytes[i + 1..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count();
        if integer + fraction > 0 {
            i += 1 + fraction;
        }
    }
    if integer + fraction == 0 {
        return None;
    }
    let text = &prepared[start..i];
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

/// Sort Lines in Locale Order's sort (`SortLocale.cpp:210-212`): `std::stable_sort` of the
/// lines by their keys. Notepad++ compares `LCMapStringEx` sort keys for the user's default
/// locale; the caller supplies the comparison of two keys by index (Tessera's is macOS's
/// localized compare, docs/spec/03-editing.md EDIT-SORT-1). Descending keeps equal keys in their
/// order, as `a.key > b.key` under `stable_sort` does.
pub fn locale_order(
    count: usize,
    descending: bool,
    mut compare: impl FnMut(usize, usize) -> Ordering,
) -> Vec<usize> {
    let mut order: Vec<usize> = (0..count).collect();
    merge_sort_by(&mut order, |&a, &b| {
        let ordering = compare(a, b);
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

    /// The stable sort under the caller's comparison: equal keys keep their order both ways.
    #[test]
    fn locale_sort() {
        let keys = ["b", "A", "B", "a", "c"];
        let fold = |a: usize, b: usize| keys[a].to_lowercase().cmp(&keys[b].to_lowercase());
        let order = |descending| -> Vec<&str> {
            locale_order(keys.len(), descending, fold)
                .into_iter()
                .map(|i| keys[i])
                .collect()
        };
        assert_eq!(order(false), ["A", "a", "b", "B", "c"]);
        assert_eq!(order(true), ["c", "b", "B", "A", "a"]);
        assert!(locale_order(0, false, fold).is_empty());
    }

    proptest::proptest! {
        #[test]
        fn sort_ascii_fast_path_matches_utf16(
            lines in proptest::collection::vec("[a-zA-Z0-9 _.,\\-\x00]{0,20}", 0..24),
            descending in proptest::bool::ANY,
            from in 0usize..6,
            span in 0usize..8,
        ) {
            let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
            let columns = Columns { from, to: from + span };
            let utf16_arena: Vec<u16> = refs.iter().flat_map(|s| s.encode_utf16()).collect();
            let mut ranges = Vec::with_capacity(refs.len());
            let mut cur = 0usize;
            for line in &refs {
                let len = line.encode_utf16().count();
                ranges.push(cur..cur + len);
                cur += len;
            }
            let wide_keys: Vec<&[u16]> = ranges
                .iter()
                .map(|r| super::sort_key(&utf16_arena[r.clone()], columns))
                .collect();
            for kind in [
                SortKind::Lexicographic,
                SortKind::LexicographicIgnoreCase,
                SortKind::Integer,
                SortKind::DecimalComma,
                SortKind::DecimalDot,
                SortKind::Length,
            ] {
                let fast = sort_order(&refs, kind, descending, columns);
                let slow = super::sort_keys(&wide_keys, (0..refs.len()).collect(), kind, descending);
                proptest::prop_assert_eq!(
                    fast,
                    slow,
                    "{:?} desc={} cols={:?}",
                    kind,
                    descending,
                    columns
                );
            }
        }
    }
}
