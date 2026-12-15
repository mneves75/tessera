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

/// `CURRENTWORD_MAXLENGTH` (`RunDlg.h:25`): the size of a variable's value buffer.
pub const CURRENTWORD_MAXLENGTH: usize = 2048;

/// The eleven `$(NAME)` variables (`RunDlg.h:27-37`, numbered in
/// `MISC/PluginsManager/Notepad_plus_msgs.h:1041-1054`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Var {
    FullCurrentPath,
    CurrentDirectory,
    FileName,
    NamePart,
    ExtPart,
    CurrentWord,
    NppDirectory,
    NppFullFilePath,
    CurrentLine,
    CurrentColumn,
    CurrentLineStr,
}

impl Var {
    pub const ALL: [Var; 11] = [
        Var::FullCurrentPath,
        Var::CurrentDirectory,
        Var::FileName,
        Var::NamePart,
        Var::ExtPart,
        Var::CurrentWord,
        Var::NppDirectory,
        Var::NppFullFilePath,
        Var::CurrentLine,
        Var::CurrentColumn,
        Var::CurrentLineStr,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Var::FullCurrentPath => "FULL_CURRENT_PATH",
            Var::CurrentDirectory => "CURRENT_DIRECTORY",
            Var::FileName => "FILE_NAME",
            Var::NamePart => "NAME_PART",
            Var::ExtPart => "EXT_PART",
            Var::CurrentWord => "CURRENT_WORD",
            Var::NppDirectory => "NPP_DIRECTORY",
            Var::NppFullFilePath => "NPP_FULL_FILE_PATH",
            Var::CurrentLine => "CURRENT_LINE",
            Var::CurrentColumn => "CURRENT_COLUMN",
            Var::CurrentLineStr => "CURRENT_LINESTR",
        }
    }

    /// `whichVar` (`RunDlg.cpp:96-122`): an exact, case-sensitive match (`lstrcmp`).
    pub fn from_name(name: &str) -> Option<Var> {
        Var::ALL.into_iter().find(|var| var.name() == name)
    }
}

/// `expandNppEnvironmentStrs` (`RunDlg.cpp:124-200`) into a buffer of `dest_len` units: the
/// result holds at most `dest_len - 1`.
pub fn expand_vars(src: &str, dest_len: usize, mut value: impl FnMut(Var) -> String) -> String {
    let src = units(src);
    let mut out: Vec<u16> = Vec::new();
    let cap = dest_len.saturating_sub(1);
    let mut i = 0;
    while i < src.len() && out.len() < cap {
        let named = (src[i] == b'$' as u16 && src.get(i + 1) == Some(&(b'(' as u16)))
            .then(|| {
                let begin = i + 2;
                let close = src[begin..].iter().position(|&unit| unit == b')' as u16)?;
                let var = Var::from_name(&String::from_utf16_lossy(&src[begin..begin + close]))?;
                Some((var, begin + close))
            })
            .flatten();
        match named {
            Some((var, close)) => {
                // The value comes through a CURRENTWORD_MAXLENGTH buffer (162-172).
                let value = units(&value(var));
                let room = (cap - out.len()).min(CURRENTWORD_MAXLENGTH - 1);
                out.extend_from_slice(&value[..value.len().min(room)]);
                i = close + 1;
            }
            // Not a variable: only this unit is copied, and the scan goes on from the next
            // (`i = iBegin - 2`, 146 and 184).
            None => {
                out.push(src[i]);
                i += 1;
            }
        }
    }
    text(&out)
}

/// What the eleven variables read from the editor (`NppBigSwitch.cpp:1071-1243`).
#[derive(Debug, Clone, Default)]
pub struct Values {
    /// The active document's full path; an untitled tab's is its name (`new 1`).
    pub path: String,
    /// The selection, or the word at the caret when nothing is selected.
    pub word: String,
    /// The caret's line, from 0.
    pub line: usize,
    /// The caret's column, from 0, as [`column`] counts it.
    pub column: usize,
    /// The caret's line with its line ending.
    pub line_text: String,
    /// The application's own path (Notepad++'s `GetModuleFileName`).
    pub app_path: String,
}

impl Values {
    pub fn get(&self, var: Var) -> String {
        // PathRemoveFileSpec, PathFindFileName, PathFindExtension (NppBigSwitch.cpp:1077-1091),
        // with `/` as the separator.
        let slash = self.path.rfind('/');
        let file = slash.map_or(self.path.as_str(), |at| &self.path[at + 1..]);
        let dot = file
            .rfind('.')
            .filter(|&at| !file[at..].contains(' '))
            .unwrap_or(file.len());
        let parent = |path: &str| match path.rfind('/') {
            Some(0) => "/".to_string(),
            Some(at) => path[..at].to_string(),
            None => String::new(),
        };
        let capped = |value: &str| {
            let cut: Vec<u16> = value
                .encode_utf16()
                .take(CURRENTWORD_MAXLENGTH - 1)
                .collect();
            text(&cut)
        };
        let value = match var {
            Var::FullCurrentPath => self.path.clone(),
            Var::CurrentDirectory => parent(&self.path),
            Var::FileName => file.to_string(),
            Var::NamePart => file[..dot].to_string(),
            Var::ExtPart => file[dot..].to_string(),
            // wcsncpy_s(…, _TRUNCATE) into 2048 units (1120-1124).
            Var::CurrentWord => capped(&self.word),
            Var::NppDirectory => parent(&self.app_path),
            Var::NppFullFilePath => self.app_path.clone(),
            // SCI_LINEFROMPOSITION and SCI_GETCOLUMN, both from 0 (1235-1243,
            // ScintillaEditView.h:505-507, 545-547), printed by std::to_wstring (RunDlg.cpp:167).
            Var::CurrentLine => self.line.to_string(),
            Var::CurrentColumn => self.column.to_string(),
            // getLine leaves the buffer empty when SCI_LINELENGTH, in bytes, is 2048 or more
            // (ScintillaEditView.cpp:2991-3008).
            Var::CurrentLineStr if self.line_text.len() >= CURRENTWORD_MAXLENGTH => String::new(),
            Var::CurrentLineStr => self.line_text.clone(),
        };
        match value.find('\0') {
            Some(nul) => value[..nul].to_string(),
            None => value,
        }
    }
}

/// `SCI_GETCOLUMN` (`scintilla/src/Document.cxx:1831-1857`) for the text before the caret.
pub fn column(before_caret: &str, tab_width: usize) -> usize {
    before_caret
        .chars()
        .take_while(|&c| c != '\n' && c != '\r')
        .fold(0, |column, c| {
            if c == '\t' && tab_width > 0 {
                (column / tab_width + 1) * tab_width
            } else {
                column + 1
            }
        })
}

/// `ExpandEnvironmentStrings` (`RunDlg.cpp:220-230`) into `dest_len` units, from `lookup`
/// (Tessera: its own environment). A `%NAME%` that is not defined stays as written.
pub fn expand_env(src: &str, dest_len: usize, lookup: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut rest = src;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('%') else {
            out.push_str(&rest[start..]);
            rest = "";
            break;
        };
        let name = &after[..end];
        match lookup(name).filter(|_| !name.is_empty()) {
            Some(value) => out.push_str(&value),
            None => out.push_str(&rest[start..start + end + 2]),
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    let out = units(&out);
    text(&out[..out.len().min(dest_len.saturating_sub(1))])
}

/// The program and arguments `ShellExecute` receives (`RunDlg.cpp:219-235`): split, then
/// `%NAME%`, then `$(NAME)`, each into the buffer Notepad++ gives it. The program's quotes are the
/// line's grouping syntax (`extractArgs`, 61-62), which `ShellExecute` takes off the file it
/// opens; they are removed after the split and before any substitution, so a quote a value
/// brings stays in the name. The 260-unit cuts then count the program without its quotes.
pub fn expand_command(line: &str, env: impl Fn(&str) -> Option<String>, values: &Values) -> Split {
    let Split { program, arguments } = extract_args(line);
    let program: String = program.chars().filter(|&c| c != '"').collect();
    let program = expand_env(&program, MAX_PATH, &env);
    let arguments = expand_env(&arguments, 2 * MAX_PATH, &env);
    Split {
        program: expand_vars(&program, MAX_PATH, |var| values.get(var)),
        arguments: expand_vars(&arguments, CURRENTWORD_MAXLENGTH + 2 * MAX_PATH, |var| {
            values.get(var)
        }),
    }
}

/// The arguments as the program Notepad++ starts would read them. `ShellExecute` passes the
/// arguments as one string (`RunDlg.cpp:238`) and a Windows program splits it with the Microsoft
/// C runtime's rules ("Parsing C command-line arguments", learn.microsoft.com, read 2026-11-16):
/// spaces and tabs separate, double quotes group and are removed, `""` inside quotes is a quote,
/// and backslashes are literal except before a quote. No shell reads the text, so a value can
/// change where arguments split but can never run anything.
pub fn split_args(arguments: &str) -> Vec<String> {
    let chars: Vec<char> = arguments.chars().collect();
    let mut args = Vec::new();
    let mut current = String::new();
    let mut started = false;
    let mut quoted = false;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if !quoted && (c == ' ' || c == '\t') {
            if started {
                args.push(std::mem::take(&mut current));
                started = false;
            }
            i += 1;
            continue;
        }
        started = true;
        if c == '\\' {
            let run = chars[i..].iter().take_while(|&&c| c == '\\').count();
            i += run;
            if chars.get(i) == Some(&'"') {
                // A pair of backslashes gives one; an odd one left escapes the quote.
                current.extend(std::iter::repeat_n('\\', run / 2));
                if run % 2 == 1 {
                    current.push('"');
                    i += 1;
                }
            } else {
                current.extend(std::iter::repeat_n('\\', run));
            }
            continue;
        }
        if c == '"' {
            if quoted && chars.get(i + 1) == Some(&'"') {
                // A pair of quotes inside quotes is one literal quote.
                current.push('"');
                i += 2;
            } else {
                quoted = !quoted;
                i += 1;
            }
            continue;
        }
        current.push(c);
        i += 1;
    }
    if started {
        args.push(current);
    }
    args
}

/// How Tessera carries out a Run command where Notepad++ calls `ShellExecute(…, "open", …)`
/// (`RunDlg.cpp:238`; ADR 0019).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Launch {
    /// A URL, opened without a filesystem lookup.
    Url(String),
    /// An existing document, opened with its default application.
    Open(String),
    /// A program only Windows has: reported, not run.
    WindowsOnly(String),
    /// Anything else: this program runs with [`split_args`] of the arguments as its argv.
    Run(String),
}

/// Classifies the expanded program ([`expand_command`]); `document` tells whether a path is an
/// existing document, not a program (ADR 0019: "an existing document path is opened"). It is
/// asked only about a name with a `/`: a bare name is a program looked up on `PATH`, never a file
/// in the document's folder.
pub fn launch(program: &str, document: impl Fn(&str) -> bool) -> Launch {
    let target = program.to_string();
    // A scheme of two or more characters, so a drive letter (`C:\x.exe`) is not a URL.
    let url = target.split_once(':').is_some_and(|(scheme, _)| {
        let mut chars = scheme.chars();
        scheme.len() >= 2
            && chars.next().is_some_and(|c| c.is_ascii_alphabetic())
            && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    });
    if url {
        return Launch::Url(target);
    }
    let name = target
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    if matches!(
        name.as_str(),
        "cmd" | "cmd.exe" | "powershell" | "powershell.exe"
    ) || name.ends_with(".exe")
        || name.ends_with(".bat")
    {
        return Launch::WindowsOnly(target);
    }
    if target.contains('/') && document(&target) {
        return Launch::Open(target);
    }
    Launch::Run(target)
}

/// The Run dialog's earlier commands (RUN-HIST-1): its combo box's list, which `RunDlg` keeps in
/// memory for the life of the process and never saves (`RunDlg.cpp:394-410`, `:459-478`,
/// `:506-522`). The combo is `CBS_SORT` (`RunDlg.rc:34`) and `CB_FINDSTRINGEXACT` ignores case,
/// so the list stays sorted without case and holds one spelling of each command.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct History(Vec<String>);

impl History {
    /// `addTextToCombo`, after a run that started or a file the browse button picked: the
    /// command takes its sorted place unless it is listed already in any case; the result is
    /// the index of the entry the combo then selects.
    pub fn add(&mut self, command: &str) -> usize {
        if let Some(at) = self.find(command) {
            return at;
        }
        let key = command.to_lowercase();
        let at = self.0.partition_point(|item| item.to_lowercase() <= key);
        self.0.insert(at, command.to_owned());
        at
    }

    /// `removeTextFromCombo`, after a run that failed: the command's entry, in any case, goes.
    pub fn remove(&mut self, command: &str) {
        if let Some(at) = self.find(command) {
            self.0.remove(at);
        }
    }

    /// The entries, in the combo's order.
    pub fn items(&self) -> &[String] {
        &self.0
    }

    fn find(&self, command: &str) -> Option<usize> {
        let key = command.to_lowercase();
        self.0.iter().position(|item| item.to_lowercase() == key)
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

    fn values() -> Values {
        Values {
            path: "/Users/me/src/main.rs".into(),
            word: "hello".into(),
            line: 4,
            column: 7,
            line_text: "let x = 1;\r\n".into(),
            app_path: "/Applications/Tessera.app".into(),
        }
    }

    fn expand(src: &str) -> String {
        let values = values();
        expand_vars(src, 2048 + 2 * MAX_PATH, |var| values.get(var))
    }

    #[test]
    fn variables_expand_as_rundlg() {
        let cases = [
            ("FULL_CURRENT_PATH", "/Users/me/src/main.rs"),
            ("CURRENT_DIRECTORY", "/Users/me/src"),
            ("FILE_NAME", "main.rs"),
            ("NAME_PART", "main"),
            ("EXT_PART", ".rs"),
            ("CURRENT_WORD", "hello"),
            ("NPP_DIRECTORY", "/Applications"),
            ("NPP_FULL_FILE_PATH", "/Applications/Tessera.app"),
            ("CURRENT_LINE", "4"),
            ("CURRENT_COLUMN", "7"),
            ("CURRENT_LINESTR", "let x = 1;\r\n"),
        ];
        assert_eq!(cases.len(), Var::ALL.len());
        for (name, value) in cases {
            assert_eq!(
                expand(&format!("<$({name})>")),
                format!("<{value}>"),
                "{name}"
            );
        }
        // Unknown, lower-case, empty and unclosed names stay literal (144-150, 182-189).
        assert_eq!(
            expand("$(HOME) $(file_name) $() $(FILE_NAME"),
            "$(HOME) $(file_name) $() $(FILE_NAME"
        );
        // An unknown name emits only `$` and the scan resumes at `(`.
        assert_eq!(expand("$(X$(FILE_NAME))"), "$(Xmain.rs)");
        assert_eq!(expand("$$(FILE_NAME)$"), "$main.rs$");
        // A value is never scanned again.
        let looped = expand_vars("$(CURRENT_WORD)", 100, |_| "$(FILE_NAME)".into());
        assert_eq!(looped, "$(FILE_NAME)");
    }

    #[test]
    fn expansion_stops_at_the_buffer() {
        // At most strDestLen - 1 units (151, 175, 195).
        assert_eq!(expand_vars("abcdef", 4, |_| String::new()), "abc");
        assert_eq!(expand_vars("a$(FILE_NAME)z", 4, |_| "xyz".into()), "axy");
        // A value is read from a CURRENTWORD_MAXLENGTH buffer: 2047 units at most (162).
        let long = expand_vars("$(CURRENT_WORD)", 10_000, |_| "w".repeat(3000));
        assert_eq!(long.len(), CURRENTWORD_MAXLENGTH - 1);
    }

    #[test]
    fn path_parts_as_shlwapi() {
        let parts = |path: &str| {
            let v = Values {
                path: path.into(),
                ..Values::default()
            };
            Var::ALL[..5]
                .iter()
                .map(|&var| v.get(var))
                .collect::<Vec<_>>()
        };
        // An untitled tab has no folder (PathRemoveFileSpec of a bare name).
        assert_eq!(parts("new 1"), ["new 1", "", "new 1", "new 1", ""]);
        assert_eq!(
            parts("/a.tar.gz"),
            ["/a.tar.gz", "/", "a.tar.gz", "a.tar", ".gz"]
        );
        // PathFindExtension: the last dot of the name, even the first character.
        assert_eq!(
            parts("/r/.gitignore"),
            ["/r/.gitignore", "/r", ".gitignore", "", ".gitignore"]
        );
        assert_eq!(
            parts("/r.d/Makefile"),
            ["/r.d/Makefile", "/r.d", "Makefile", "Makefile", ""]
        );
        // "A valid file name extension cannot contain a space" (PathFindExtension's page).
        assert_eq!(parts("/r/a.b c"), ["/r/a.b c", "/r", "a.b c", "a.b c", ""]);
        assert_eq!(parts("/r/a b.c"), ["/r/a b.c", "/r", "a b.c", "a b", ".c"]);
    }

    #[test]
    fn line_column_and_word_as_editview() {
        // SCI_GETCOLUMN: a tab goes to the next stop, any other character counts one.
        assert_eq!(column("", 4), 0);
        assert_eq!(column("ab\tc", 4), 5);
        assert_eq!(column("\t\t", 4), 8);
        assert_eq!(column("é😀x", 4), 3);
        let at = |line: usize, column: usize| Values {
            line,
            column,
            ..values()
        };
        assert_eq!(at(0, 0).get(Var::CurrentLine), "0");
        assert_eq!(at(0, 0).get(Var::CurrentColumn), "0");
        // Every value ends at a NUL, as the wchar_t copies do (wcslen).
        let nul = Values {
            word: "ab\0cd".into(),
            path: "/r/x\0y".into(),
            ..values()
        };
        assert_eq!(nul.get(Var::CurrentWord), "ab");
        assert_eq!(nul.get(Var::FullCurrentPath), "/r/x");
        // CURRENT_WORD is cut at 2047 units (wcsncpy_s _TRUNCATE, NppBigSwitch.cpp:1120-1124).
        let word = Values {
            word: "😀".repeat(1100),
            ..values()
        }
        .get(Var::CurrentWord);
        assert_eq!(word.encode_utf16().count(), 2046);
        // A line of 2048 bytes or more gives nothing (ScintillaEditView.cpp:2994-2996).
        let line = |text: String| {
            Values {
                line_text: text,
                ..values()
            }
            .get(Var::CurrentLineStr)
        };
        assert_eq!(line(format!("{}\n", "a".repeat(2046))).len(), 2047);
        assert_eq!(line(format!("{}\n", "a".repeat(2047))), "");
        assert_eq!(line(format!("{}\n", "é".repeat(1024))), "");
    }

    fn env(name: &str) -> Option<String> {
        match name {
            "HOME" => Some("/Users/me".into()),
            "TOOL" => Some("$(FILE_NAME)".into()),
            "My Var" => Some("spaced".into()),
            _ => None,
        }
    }

    #[test]
    fn env_expands_from_the_mac_environment() {
        let e = |src: &str| expand_env(src, 1000, env);
        assert_eq!(e("%HOME%/x"), "/Users/me/x");
        // Not defined, empty, or unclosed: left as written.
        assert_eq!(e("%NOPE% %% 100%"), "%NOPE% %% 100%");
        assert_eq!(e("a%HOME"), "a%HOME");
        assert_eq!(expand_env("%HOME%", 4, env), "/Us");
        // Split first, then %NAME%, then $(NAME) (219-233): an environment value is scanned for
        // variables, a variable's value is not.
        let values = values();
        let got = expand_command("%TOOL% -o \"%HOME%\" $(CURRENT_WORD)", env, &values);
        assert_eq!(
            got,
            Split {
                program: "main.rs".into(),
                arguments: "-o \"/Users/me\" hello".into()
            }
        );
        // The program is cut at 259 units after expansion (227, 232).
        let long = Values {
            word: "w".repeat(400),
            ..values.clone()
        };
        assert_eq!(
            expand_command("$(CURRENT_WORD)", env, &long).program.len(),
            259
        );
        // The arguments are cut at 2567 (args2ExecLen - 1).
        let word = Values {
            word: "w".repeat(2047),
            ..values
        };
        let many = format!("p {}", ["$(CURRENT_WORD)"; 2].join(" "));
        assert_eq!(expand_command(&many, env, &word).arguments.len(), 2567);
    }

    #[test]
    fn arguments_split_as_the_msvc_runtime() {
        let split = |line: &str| split_args(line);
        // Microsoft's own table.
        assert_eq!(split(r#""a b c" d e"#), ["a b c", "d", "e"]);
        assert_eq!(split(r#""ab\"c" "\\" d"#), [r#"ab"c"#, "\\", "d"]);
        assert_eq!(split(r#"a\\\b d"e f"g h"#), [r"a\\\b", "de fg", "h"]);
        assert_eq!(split(r#"a\\\"b c d"#), [r#"a\"b"#, "c", "d"]);
        assert_eq!(split(r#"a\\\\"b c" d e"#), [r"a\\b c", "d", "e"]);
        assert_eq!(split(r#"a"b"" c d"#), [r#"ab" c d"#]);
        // Tabs separate too, runs of blanks give no empty argument, an unclosed quote ends the line.
        assert_eq!(split(" a\t\tb  "), ["a", "b"]);
        assert_eq!(split(r#"x "y z"#), ["x", "y z"]);
        assert_eq!(split(r#""""#), [""]);
        assert!(split("").is_empty());
        // Shell syntax is plain text.
        assert_eq!(
            split("$((1+1)) `id` $(id) a;b 'q'"),
            ["$((1+1))", "`id`", "$(id)", "a;b", "'q'"]
        );
    }

    /// Only the quotes the command line wrote are command syntax: a quote that a substitution
    /// produced is part of the name, so the executable `/tmp/a"b` is not run as `/tmp/ab`.
    #[test]
    fn value_quotes_stay_in_the_program() {
        let v = Values {
            path: "/tmp/a\"b".into(),
            ..values()
        };
        let none = |_: &str| None;
        let run = |line: &str, env: &dyn Fn(&str) -> Option<String>| {
            let Split { program, .. } = expand_command(line, env, &v);
            launch(&program, |_| false)
        };
        assert_eq!(
            run("$(FULL_CURRENT_PATH) x", &none),
            Launch::Run("/tmp/a\"b".into())
        );
        let quote = |name: &str| (name == "Q").then(|| "c\"d".to_string());
        assert_eq!(run("/bin/%Q%", &quote), Launch::Run("/bin/c\"d".into()));
        // The line's own quotes still group the program and go.
        assert_eq!(
            run("\"/Apps/My Tool\" $(FILE_NAME)", &none),
            Launch::Run("/Apps/My Tool".into())
        );
        assert_eq!(
            run("\"$(CURRENT_DIRECTORY)/my tool\"", &none),
            Launch::Run("/tmp/my tool".into())
        );
    }

    #[test]
    fn launch_opens_urls_and_paths_and_refuses_windows_programs() {
        let exists = |path: &str| path == "/Applications/Tessera.app" || path == "/tmp/a b.txt";
        let open = |t: &str| Launch::Open(t.to_string());
        let url = |t: &str| Launch::Url(t.to_string());
        let windows = |t: &str| Launch::WindowsOnly(t.to_string());
        // The shipped commands (NppConstants.h:447-449).
        assert_eq!(
            launch("https://www.php.net/hello", exists),
            url("https://www.php.net/hello")
        );
        assert_eq!(
            launch("/Applications/Tessera.app", exists),
            open("/Applications/Tessera.app")
        );
        assert_eq!(launch("mailto:a@b.c", exists), url("mailto:a@b.c"));
        assert_eq!(launch("/tmp/a b.txt", exists), open("/tmp/a b.txt"));
        // A URL is opened even when it names an .exe.
        assert_eq!(
            launch("https://x.org/setup.exe", exists),
            url("https://x.org/setup.exe")
        );
        assert_eq!(launch("cmd", exists), windows("cmd"));
        assert_eq!(launch("PowerShell.EXE", exists), windows("PowerShell.EXE"));
        assert_eq!(
            launch("C:\\Tools\\x.exe", exists),
            windows("C:\\Tools\\x.exe")
        );
        assert_eq!(launch("C:\\run.bat", exists), windows("C:\\run.bat"));
        assert_eq!(launch("wc", exists), Launch::Run("wc".into()));
        assert_eq!(
            launch("/tmp/missing.txt", exists),
            Launch::Run("/tmp/missing.txt".into())
        );
        assert_eq!(launch("1a:b", exists), Launch::Run("1a:b".into()));
        assert_eq!(
            launch("/Apps/My Tool", exists),
            Launch::Run("/Apps/My Tool".into())
        );
    }

    /// RUN-HIST-1: a started command joins the sorted list once, whatever its case; a failed one
    /// leaves it; the browse button's quoted path is an entry like any other.
    #[test]
    fn run_history_is_a_sorted_combo() {
        let mut history = History::default();
        assert_eq!(history.add("notepad"), 0);
        assert_eq!(history.add("\"/Applications/My App.app\""), 0);
        assert_eq!(history.add("Calc"), 1);
        assert_eq!(history.add("CALC"), 1, "listed already");
        assert_eq!(
            history.items(),
            ["\"/Applications/My App.app\"", "Calc", "notepad"]
        );
        history.remove("NOTEPAD");
        history.remove("missing");
        assert_eq!(history.items(), ["\"/Applications/My App.app\"", "Calc"]);
    }
}
