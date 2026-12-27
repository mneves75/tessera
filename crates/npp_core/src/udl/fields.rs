//! The UDL dialog's fields over the lists that pack several of them (UDL-DLG-3,
//! `UserDefineDialog.cpp`): the `Comments` list holds five fields under the prefixes `00`–`04`,
//! the `Delimiters` list twenty-four under `00`–`23`. Every other list is one field as stored.

/// The `Comments` list's fields, in prefix order (`CommentStyleDialog::updateDlg`, `:616-627`):
/// line open, line continue, line close, block open, block close.
pub const COMMENT_FIELDS: usize = 5;
/// The `Delimiters` list's fields: open, escape and close of each of the eight delimiters
/// (`SymbolsStyleDialog::updateDlg`, `:653-690`).
pub const DELIMITER_FIELDS: usize = 24;

/// The two-digit prefix of field `index`: `_itow` after a `0` below ten, alone from ten
/// (`:681-685`).
fn prefix(index: usize) -> [char; 2] {
    let digit = |n: usize| char::from(b'0' + (n % 10) as u8);
    [digit(index / 10), digit(index)]
}

/// The text of field `index` of a packed list: `retrieve` (`CommentStyleDialog::retrieve`,
/// `:575-614`; `SymbolsStyleDialog::retrieve`, `:770-805`, is the same). Each word after the
/// prefix at the start or after a space is taken; a `((` group runs to its `))` across spaces.
pub fn field(list: &str, index: usize) -> String {
    let c: Vec<char> = list.chars().collect();
    let at = |i: isize| -> char {
        usize::try_from(i)
            .ok()
            .and_then(|i| c.get(i).copied())
            .unwrap_or('\0')
    };
    let [p0, p1] = prefix(index);
    let mut out = String::new();
    let (mut copying, mut in_group) = (false, false);
    let mut i = 0isize;
    while (i as usize) < c.len() {
        if (i == 0 || at(i - 1) == ' ') && at(i) == p0 && at(i + 1) == p1 {
            if !out.is_empty() {
                out.push(' ');
            }
            copying = true;
            i += 2;
            continue;
        }
        if at(i) == '(' && at(i + 1) == '(' && !in_group && copying {
            in_group = true;
        }
        if at(i) != ')' && at(i - 1) == ')' && at(i - 2) == ')' && in_group {
            in_group = false;
        }
        if at(i) == ' ' && copying {
            copying = false;
        }
        if copying || in_group {
            out.push(at(i));
        }
        i += 1;
    }
    out
}

/// The packed list of `fields`, in order: `convertTo` (`:65-112`) run over each field with its
/// prefix (`CommentStyleDialog::setKeywords2List`, `:541-567`; `SymbolsStyleDialog`, `:828-897`).
/// Every word gets the prefix, a `((` group only once; an empty field is its prefix alone.
pub fn pack(fields: &[String]) -> String {
    let mut dest = String::new();
    for (index, text) in fields.iter().enumerate() {
        convert_to(&mut dest, text, prefix(index));
    }
    dest
}

fn convert_to(dest: &mut String, text: &str, [p0, p1]: [char; 2]) {
    let c: Vec<char> = text.chars().collect();
    let at = |i: isize| -> char {
        usize::try_from(i)
            .ok()
            .and_then(|i| c.get(i).copied())
            .unwrap_or('\0')
    };
    if !dest.is_empty() {
        dest.push(' ');
    }
    dest.push(p0);
    dest.push(p1);
    let mut in_group = false;
    let mut i = 0isize;
    while (i as usize) < c.len() {
        if i == 0 && at(0) == '(' && at(1) == '(' {
            in_group = true;
        } else if at(i) == ' ' && at(i + 1) == '(' && at(i + 2) == '(' {
            in_group = true;
            dest.push(' ');
            dest.push(p0);
            dest.push(p1);
            i += 1;
        }
        if in_group && at(i - 1) == ')' && at(i - 2) == ')' {
            in_group = false;
        }
        if at(i) == ' ' {
            if at(i + 1) != ' ' && at(i + 1) != '\0' {
                dest.push(' ');
                if !in_group {
                    dest.push(p0);
                    dest.push(p1);
                }
            }
        } else {
            dest.push(at(i));
        }
        i += 1;
    }
}

#[cfg(test)]
mod tests;
