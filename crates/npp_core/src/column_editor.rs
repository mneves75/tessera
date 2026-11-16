//! Edit › Column Editor › Number to Insert (docs/spec/03-editing.md, EDIT-COLNUM-1): the
//! numbers Notepad++ v8.9.9 writes down a column, from `ColumnEditorDlg::run_dlgProc` (`ScintillaComponent/columnEditor.cpp:269-400`),
//! `ScintillaEditView::columnReplace` (`ScintillaEditView.cpp:3985-4075`), `getNbDigits`
//! (`ScintillaEditView.cpp:331-342`) and `variedFormatNumber2String`
//! (`ScintillaEditView.h:92-191`).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Base {
    Decimal,
    Hex,
    HexUppercase,
    Octal,
    Binary,
}

impl Base {
    fn radix(self) -> u32 {
        match self {
            Base::Decimal => 10,
            Base::Hex | Base::HexUppercase => 16,
            Base::Octal => 8,
            Base::Binary => 2,
        }
    }
}

/// `ColumnEditorParam::leadingChoice`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Leading {
    /// Left-aligned, padded with trailing spaces (`ScintillaEditView.h:173-178`).
    None,
    Zeros,
    Spaces,
}

/// `getNumericFieldValueFromText` (`columnEditor.cpp:750-791`): `std::stoi` in the field's base,
/// with the whole field consumed. Empty reads as 0. `None` is Notepad++'s `-1`, which flashes the
/// field red, so a typed `-1` is refused too. Other negatives are kept.
pub fn parse_field(base: Base, text: &str) -> Option<i32> {
    if text.is_empty() {
        return Some(0);
    }
    let radix = base.radix();
    let mut rest = text.trim_start_matches([' ', '\t', '\n', '\x0B', '\x0C', '\r']);
    let negative = rest.starts_with('-');
    rest = rest.strip_prefix(['-', '+']).unwrap_or(rest);
    if radix == 16 {
        // wcstol skips "0x" only when a hex digit follows.
        if let Some(after) = rest.strip_prefix("0x").or_else(|| rest.strip_prefix("0X"))
            && after.starts_with(|c: char| c.is_ascii_hexdigit())
        {
            rest = after;
        }
    }
    if rest.is_empty() || !rest.chars().all(|c| c.is_digit(radix)) {
        return None;
    }
    let magnitude = i64::from_str_radix(rest, radix).ok()?;
    let value = i32::try_from(if negative { -magnitude } else { magnitude }).ok()?;
    (value != -1).then_some(value)
}

/// `getNbDigits`: digits of `number` in `radix`, at least one.
fn digit_count(mut number: u64, radix: u64) -> usize {
    let mut count = 0;
    loop {
        count += 1;
        number /= radix;
        if number == 0 {
            return count;
        }
    }
}

/// The `count` strings the Column Editor writes, one per line or selection, from the dialog's
/// already-parsed fields. A repeat of 0 counts as 1 (`columnEditor.cpp:295-298`). The fields
/// widen to `size_t` as Notepad++ does, so a negative initial value or increase wraps; a
/// negative repeat is then huge and every line gets the initial value, as in a rectangular
/// selection (with a single caret Notepad++ never finishes, `columnEditor.cpp:338-347`).
/// Every number is as wide as the wider of the first and the last (`ScintillaEditView.cpp:
/// 4035-4037`); a number wider than that, possible only after wrapping, is written whole.
pub fn number_column(
    initial: i32,
    increase: i32,
    repeat: i32,
    count: usize,
    base: Base,
    leading: Leading,
) -> Vec<String> {
    let widen = |value: i32| i64::from(value) as u64;
    let repeat = if repeat == 0 { 1 } else { widen(repeat) };
    let mut numbers = Vec::with_capacity(count);
    let mut current = widen(initial);
    while numbers.len() < count {
        let mut copies = 0u64;
        while copies < repeat && numbers.len() < count {
            numbers.push(current);
            copies += 1;
        }
        current = current.wrapping_add(widen(increase));
    }
    let Some(&last) = numbers.last() else {
        return numbers.into_iter().map(|_| String::new()).collect();
    };
    let radix = u64::from(base.radix());
    let width = digit_count(widen(initial), radix).max(digit_count(last, radix));
    numbers
        .into_iter()
        .map(|number| {
            let digits = match base {
                Base::Decimal => number.to_string(),
                Base::Hex => format!("{number:x}"),
                Base::HexUppercase => format!("{number:X}"),
                Base::Octal => format!("{number:o}"),
                Base::Binary => format!("{number:b}"),
            };
            match leading {
                Leading::None => format!("{digits:<width$}"),
                Leading::Zeros => format!("{digits:0>width$}"),
                Leading::Spaces => format!("{digits:>width$}"),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// By hand from `columnEditor.cpp:332-347` (the sequence), `ScintillaEditView.cpp:4035-4037`
    /// (the width: the wider of the first and last number) and `ScintillaEditView.h:155-185`
    /// (zeros and spaces pad on the left, "none" pads with spaces on the right).
    #[test]
    fn column_number_sequences() {
        let one_to_ten = number_column(1, 1, 1, 10, Base::Decimal, Leading::Zeros);
        assert_eq!(one_to_ten[0], "01");
        assert_eq!(one_to_ten[9], "10");
        assert_eq!(
            number_column(8, 1, 1, 3, Base::Decimal, Leading::Spaces),
            [" 8", " 9", "10"]
        );
        assert_eq!(
            number_column(8, 1, 1, 3, Base::Decimal, Leading::None),
            ["8 ", "9 ", "10"]
        );
        // Repeat 3: each value fills three lines before the increase.
        assert_eq!(
            number_column(0, 5, 3, 7, Base::Decimal, Leading::None),
            ["0 ", "0 ", "0 ", "5 ", "5 ", "5 ", "10"]
        );
        // Repeat 0 is repeat 1.
        assert_eq!(
            number_column(1, 2, 0, 3, Base::Decimal, Leading::None),
            ["1", "3", "5"]
        );
        // Hex 250, 253, 256.
        assert_eq!(
            number_column(250, 3, 1, 3, Base::Hex, Leading::Zeros),
            ["0fa", "0fd", "100"]
        );
        assert_eq!(
            number_column(250, 3, 1, 3, Base::HexUppercase, Leading::Zeros),
            ["0FA", "0FD", "100"]
        );
        assert_eq!(
            number_column(7, 1, 1, 2, Base::Octal, Leading::Zeros),
            ["07", "10"]
        );
        assert_eq!(
            number_column(1, 1, 1, 4, Base::Binary, Leading::Zeros),
            ["001", "010", "011", "100"]
        );
        // Counting down: the width comes from the first and the last number.
        assert_eq!(
            number_column(100, -10, 1, 3, Base::Decimal, Leading::Zeros),
            ["100", "090", "080"]
        );
        // A negative repeat widens to a huge size_t: every line gets the initial value.
        assert_eq!(
            number_column(4, 1, -2, 3, Base::Decimal, Leading::None),
            ["4", "4", "4"]
        );
        assert!(number_column(1, 1, 1, 0, Base::Decimal, Leading::None).is_empty());
    }

    /// `std::stoi(str, &end, base)` with `end == length` required (`columnEditor.cpp:775-790`).
    #[test]
    fn column_fields_parse_as_stoi() {
        assert_eq!(parse_field(Base::Decimal, ""), Some(0));
        assert_eq!(parse_field(Base::Decimal, "12"), Some(12));
        assert_eq!(parse_field(Base::Decimal, " 7"), Some(7));
        assert_eq!(parse_field(Base::Decimal, "+7"), Some(7));
        assert_eq!(parse_field(Base::Decimal, "7 "), None);
        assert_eq!(parse_field(Base::Decimal, "-1"), None);
        assert_eq!(parse_field(Base::Decimal, "-2"), Some(-2));
        assert_eq!(parse_field(Base::Decimal, "abc"), None);
        assert_eq!(parse_field(Base::Decimal, "2147483648"), None);
        assert_eq!(parse_field(Base::Hex, "ff"), Some(255));
        assert_eq!(parse_field(Base::HexUppercase, "0xFF"), Some(255));
        assert_eq!(parse_field(Base::Hex, "0x"), None);
        assert_eq!(parse_field(Base::Octal, "17"), Some(15));
        assert_eq!(parse_field(Base::Octal, "8"), None);
        assert_eq!(parse_field(Base::Binary, "102"), None);
    }
}
