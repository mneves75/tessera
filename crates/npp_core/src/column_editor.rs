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

/// The dialog's fields as `config.xml`'s `<ColumnEditor>` keeps them, `ColumnEditorParam`
/// (`Parameters.h:1201-1214`). A number Notepad++ holds as `-1` is `None`: an empty field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Params {
    /// `_mainChoice`: Text to Insert rather than Number to Insert.
    pub text_mode: bool,
    pub text: String,
    pub initial: Option<i32>,
    pub increase: Option<i32>,
    pub repeat: Option<i32>,
    pub base: Base,
    pub leading: Leading,
}

impl Default for Params {
    /// Number to Insert (`_mainChoice = activeNumeric`, `NppConstants.h:164-165`), empty fields,
    /// decimal, no leading.
    fn default() -> Self {
        Params {
            text_mode: false,
            text: String::new(),
            initial: None,
            increase: None,
            repeat: None,
            base: Base::Decimal,
            leading: Leading::None,
        }
    }
}

/// A number field's text when the dialog opens (`setNumericFields`, `columnEditor.cpp:677-745`):
/// empty for none; decimal as `SetDlgItemInt(…, FALSE)`, unsigned 32-bit; another base in its
/// digits, upper case for Hex A-F.
pub fn field_text(base: Base, value: Option<i32>) -> String {
    let Some(value) = value else {
        return String::new();
    };
    // `variedFormatNumber2String` takes a `size_t`: a negative number is its 64-bit pattern.
    let wide = i64::from(value) as u64;
    match base {
        Base::Decimal => (value as u32).to_string(),
        Base::Hex => format!("{wide:x}"),
        Base::HexUppercase => format!("{wide:X}"),
        Base::Octal => format!("{wide:o}"),
        Base::Binary => format!("{wide:b}"),
    }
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

/// What the dialog's OK inserts: "Text to Insert" or "Number to Insert" with its fields parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Insert {
    Text(String),
    Numbers {
        initial: i32,
        increase: i32,
        repeat: i32,
        base: Base,
        leading: Leading,
    },
}

impl Insert {
    /// The `count` strings written, one per line or selection in position order.
    pub fn texts(&self, count: usize) -> Vec<String> {
        match self {
            Insert::Text(text) => vec![text.clone(); count],
            Insert::Numbers {
                initial,
                increase,
                repeat,
                base,
                leading,
            } => number_column(*initial, *increase, *repeat, count, *base, *leading),
        }
    }
}

/// The balloon a field that does not parse shows, titled "Invalid Numeric Entry"
/// (`sendValidationErrorMessage`, `columnEditor.cpp:793-821`).
pub fn invalid_field_message(base: Base, field: &str) -> String {
    let note = match base {
        Base::Hex | Base::HexUppercase => "Hex numbers use 0-9, A-F!",
        Base::Octal => "Oct numbers only use 0-7!",
        Base::Binary => "Bin numbers only use 0-1!",
        Base::Decimal => "Decimal numbers only use 0-9!",
    };
    if field.is_empty() {
        note.to_string()
    } else {
        format!("Entered string \"{field}\":\n{note}")
    }
}

/// `Document::GetColumn` (`scintilla/src/Document.cxx:1831-1857`) of the end of `prefix`, a line's
/// text before a position: a tab moves to the next multiple of `tab_width`, any other character
/// is one column.
pub fn column_of(prefix: &str, tab_width: usize) -> usize {
    let tab_width = tab_width.max(1);
    prefix.chars().fold(0, |column, c| {
        if c == '\t' {
            (column / tab_width + 1) * tab_width
        } else {
            column + 1
        }
    })
}

/// `Document::FindColumn` (`Document.cxx:1886-1906`): the byte offset of `line` where `column`
/// is reached; a tab that would pass it is not crossed, and a line too short gives its length.
pub fn find_column(line: &str, column: usize, tab_width: usize) -> usize {
    let tab_width = tab_width.max(1);
    let mut current = 0;
    for (at, c) in line.char_indices() {
        if current >= column {
            return at;
        }
        if c == '\t' {
            current = (current / tab_width + 1) * tab_width;
            if current > column {
                return at;
            }
        } else {
            current += 1;
        }
    }
    line.len()
}

/// The Column Editor with one caret (`columnEditor.cpp:217-262` for text, `325-399` for
/// numbers): every line from the caret's to the document's last gets `texts[i]` at the caret's
/// column; a line that ends before that column is first padded with spaces to it. `lines` are
/// those lines without their breaks; each result is the byte offset in its line and the text
/// inserted there.
pub fn caret_insertions(
    lines: &[&str],
    column: usize,
    tab_width: usize,
    texts: &[String],
) -> Vec<(usize, String)> {
    lines
        .iter()
        .zip(texts)
        .map(|(line, text)| {
            let end = column_of(line, tab_width);
            if end < column {
                (line.len(), format!("{}{text}", " ".repeat(column - end)))
            } else {
                (find_column(line, column, tab_width), text.clone())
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

    /// `GetColumn` and `FindColumn` with a tab width of 4: a tab goes to the next stop, a
    /// multibyte character is one column, and `FindColumn` stops before a tab that would pass the
    /// column (`Document.cxx:1831-1906`).
    #[test]
    fn columns_count_as_scintilla() {
        assert_eq!(column_of("", 4), 0);
        assert_eq!(column_of("ab", 4), 2);
        assert_eq!(column_of("a\t", 4), 4);
        assert_eq!(column_of("a\tb", 4), 5);
        assert_eq!(column_of("é€", 4), 2);
        assert_eq!(find_column("abcdef", 3, 4), 3);
        assert_eq!(find_column("ab", 5, 4), 2);
        assert_eq!(find_column("a\tb", 2, 4), 1, "the tab would pass column 2");
        assert_eq!(find_column("a\tb", 4, 4), 2);
        assert_eq!(find_column("é€x", 2, 4), 5);
    }

    /// One caret at column 2: each line from it gets its text at that column; a shorter line is
    /// padded with spaces first, an empty last line too (`columnEditor.cpp:229-261`).
    #[test]
    fn caret_mode_inserts_down_to_the_last_line() {
        let texts = number_column(1, 1, 1, 4, Base::Decimal, Leading::None);
        assert_eq!(
            caret_insertions(&["abcd", "x", "\tz", ""], 2, 4, &texts),
            [
                (2, "1".to_string()),
                (1, " 2".to_string()),
                (0, "3".to_string()),
                (0, "  4".to_string()),
            ]
        );
        let texts = vec!["--".to_string(); 2];
        assert_eq!(
            caret_insertions(&["", "ab"], 0, 4, &texts),
            [(0, "--".to_string()), (0, "--".to_string())]
        );
    }

    /// Text repeats on every line; numbers follow `number_column`; the balloon names the field's
    /// text and the base's digits (`columnEditor.cpp:806-820`).
    #[test]
    fn inserts_and_messages_follow_the_dialog() {
        assert_eq!(Insert::Text("ab".into()).texts(2), ["ab", "ab"]);
        let numbers = Insert::Numbers {
            initial: 9,
            increase: 1,
            repeat: 1,
            base: Base::Decimal,
            leading: Leading::Zeros,
        };
        assert_eq!(numbers.texts(2), ["09", "10"]);
        assert_eq!(
            invalid_field_message(Base::Octal, "9"),
            "Entered string \"9\":\nOct numbers only use 0-7!"
        );
        assert_eq!(
            invalid_field_message(Base::Hex, ""),
            "Hex numbers use 0-9, A-F!"
        );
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

    /// The fields reopen as `setNumericFields` writes them (`columnEditor.cpp:677-745`).
    #[test]
    fn field_text_follows_set_numeric_fields() {
        assert_eq!(field_text(Base::Decimal, None), "");
        assert_eq!(field_text(Base::Decimal, Some(12)), "12");
        assert_eq!(field_text(Base::Decimal, Some(-2)), "4294967294");
        assert_eq!(field_text(Base::Hex, Some(255)), "ff");
        assert_eq!(field_text(Base::HexUppercase, Some(255)), "FF");
        assert_eq!(field_text(Base::Octal, Some(8)), "10");
        assert_eq!(field_text(Base::Binary, Some(5)), "101");
        assert_eq!(field_text(Base::Hex, Some(-1 - 1)), "fffffffffffffffe");
        assert!(!Params::default().text_mode, "Number to Insert by default");
    }
}
