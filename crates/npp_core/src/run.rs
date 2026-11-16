//! Run › Run… and the saved Run commands (docs/spec/09-macros-run-tools.md, RUN-EXEC-1):
//! `Command::run` (`WinControls/StaticDialog/RunDlg/RunDlg.cpp:207-260`) as data. Every length
//! counts UTF-16 units, because Notepad++'s buffers are `wchar_t`.

/// `MAX_PATH`: the size of the program and argument buffers (`RunDlg.cpp:212-217`).
pub const MAX_PATH: usize = 260;

const SPACE: u16 = b' ' as u16;
const QUOTE: u16 = b'"' as u16;

/// The command line as `wcslen` sees it: UTF-16 units up to the first NUL.
fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().take_while(|&unit| unit != 0).collect()
}

/// A cut can end on the first half of a surrogate pair; that half is dropped, since Rust text
/// cannot hold it.
fn text(units: &[u16]) -> String {
    let units = match units.last() {
        Some(0xD800..=0xDBFF) => &units[..units.len() - 1],
        _ => units,
    };
    String::from_utf16_lossy(units)
}

/// A command line split as `extractArgs` splits it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Split {
    pub program: String,
    pub arguments: String,
}

/// `Command::extractArgs` (`RunDlg.cpp:46-94`), called with two `MAX_PATH` buffers (219).
pub fn extract_args(line: &str) -> Split {
    let line = units(line);
    // Longer than the shorter buffer: cmdEntierLen = MAX_PATH - 1 (53-56).
    let len = if line.len() > MAX_PATH {
        MAX_PATH - 1
    } else {
        line.len()
    };
    let mut i = 0;
    let mut quoted = false;
    while i < len {
        if line[i] == SPACE && !quoted {
            break;
        }
        if line[i] == QUOTE {
            quoted = !quoted;
        }
        i += 1;
    }
    let program = text(&line[..i]);
    while i < len && line[i] == SPACE {
        i += 1;
    }
    if i >= len {
        // Nothing after the spaces: Notepad++ skips the copy (74) and then reads `args[-1]`
        // (82), out of bounds; the arguments stay empty.
        return Split {
            program,
            arguments: String::new(),
        };
    }
    // `i <= len2` (76): the copy includes index `len`, the NUL of an uncut line or, on a cut
    // line, its 260th unit.
    let copied = &line[i..(len + 1).min(line.len())];
    // The trim (82-87) never tests the first unit, which is not a space here.
    let end = copied
        .iter()
        .rposition(|&unit| unit != SPACE)
        .map_or(0, |last| last + 1);
    Split {
        program,
        arguments: text(&copied[..end]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split(line: &str) -> (String, String) {
        let Split { program, arguments } = extract_args(line);
        (program, arguments)
    }

    #[test]
    fn extract_args_splits_as_rundlg() {
        let s = |a: &str, b: &str| (a.to_string(), b.to_string());
        // The first space outside quotes ends the program; quotes stay (59-68).
        assert_eq!(split("notepad a.txt"), s("notepad", "a.txt"));
        assert_eq!(
            split("\"C:\\My Apps\\x.exe\" -n  f "),
            s("\"C:\\My Apps\\x.exe\"", "-n  f")
        );
        // Leading spaces of the arguments are skipped, trailing ones trimmed (72, 82-87).
        assert_eq!(split("prog    a b   "), s("prog", "a b"));
        // Only a space splits; a tab is part of the program.
        assert_eq!(split("prog\targ"), s("prog\targ", ""));
        // A leading space gives an empty program.
        assert_eq!(split(" prog arg"), s("", "prog arg"));
        // An unbalanced quote takes the rest of the line into the program.
        assert_eq!(split("\"prog arg"), s("\"prog arg", ""));
        // Spaces only after the program: no copy (74), so no arguments.
        assert_eq!(split("prog   "), s("prog", ""));
        // wcslen stops at a NUL.
        assert_eq!(split("prog a\0b"), s("prog", "a"));
    }

    #[test]
    fn extract_args_cut_scans_259_and_copies_260() {
        let a = |n: usize| "a".repeat(n);
        // 260 units or fewer: no cut.
        assert_eq!(split(&format!("x {}", a(258))), ("x".to_string(), a(258)));
        // Longer: cmdEntierLen = 259 (53-56); the copy runs through index 259 (`i <= len2`, 76),
        // so index 259 is kept and index 260 is not.
        assert_eq!(
            split(&format!("x {}bc", a(257))),
            ("x".to_string(), format!("{}b", a(257)))
        );
        assert_eq!(split(&format!("x {}", a(259))), ("x".to_string(), a(258)));
        // The program scan stops at index 258 (`i < cmdEntierLen`, 59).
        assert_eq!(
            split(&format!("{} y", "p".repeat(300))),
            ("p".repeat(259), String::new())
        );
        // A cut through a surrogate pair drops its first half.
        let program = format!("{}😀z", "p".repeat(258));
        assert_eq!(split(&program), ("p".repeat(258), String::new()));
    }
}
