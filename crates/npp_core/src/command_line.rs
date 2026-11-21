//! Notepad++'s command line (`winmain.cpp:390-470`, `NppParameters` `CmdLineParams`), as far as
//! Tessera reads it, and the one a new instance is started with (`docOpenInNewInstance`,
//! `Notepad_plus.cpp:5121-5175`). Docs: docs/spec/03-editing.md, VIEW-INST-1.

/// What a command line asks for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommandLine {
    /// The files to open, in order.
    pub files: Vec<String>,
    /// `-multiInst`: a new instance, even when one runs.
    pub multi_inst: bool,
    /// `-nosession`: no session is restored at launch, and none is saved.
    pub no_session: bool,
    /// `-n<line>`, 1-based.
    pub line: Option<u32>,
    /// `-c<column>`, 1-based.
    pub column: Option<u32>,
    /// `-l<lang>`: a `langs.xml` language name.
    pub lang: Option<String>,
    /// `-settingsDir=<path>`: the settings folder for this run, as given.
    pub settings_dir: Option<String>,
}

/// Reads `args` (without the program): an argument starting with `-` is an option, any other a
/// file (`winmain.cpp:390-470`). An option Tessera does not read is skipped, never taken for a
/// file; a malformed number is skipped too, as `getNumberFromParam` gives up on it.
pub fn parse<I: IntoIterator<Item = String>>(args: I) -> CommandLine {
    let mut line = CommandLine::default();
    for arg in args {
        let Some(option) = arg.strip_prefix('-') else {
            line.files.push(arg);
            continue;
        };
        if let Some(path) = option.strip_prefix("settingsDir=") {
            // winmain.cpp:769-778: the first match only, its enclosing quotes stripped.
            if line.settings_dir.is_none() {
                // A lone `"` is both ends: `substr(1, npos)` leaves nothing.
                let path = match path.strip_prefix('"') {
                    Some("") => "",
                    Some(rest) => rest.strip_suffix('"').unwrap_or(path),
                    None => path,
                };
                line.settings_dir = Some(path.to_owned());
            }
        } else if option == "multiInst" {
            line.multi_inst = true;
        } else if option == "nosession" {
            line.no_session = true;
        } else if let Some(number) = option.strip_prefix('n') {
            line.line = number.parse().ok().or(line.line);
        } else if let Some(number) = option.strip_prefix('c') {
            line.column = number.parse().ok().or(line.column);
        } else if let Some(lang) = option.strip_prefix('l')
            && !lang.is_empty()
        {
            line.lang = Some(lang.to_owned());
        }
    }
    // Parameters.cpp:1408: an empty `-settingsDir=` is no folder.
    if line.settings_dir.as_deref() == Some("") {
        line.settings_dir = None;
    }
    line
}

/// The message Notepad++ shows when `-settingsDir=` names no folder, before it goes on with the
/// default one (`Parameters.cpp:1410-1417`, title "Invalid directory"); its `\r` are line breaks.
pub fn invalid_settings_dir(path: &str) -> String {
    format!(
        "The given path\n{path}\nvia command line \"-settingsDir=\" is not a valid directory.\n\
         This argument will be ignored."
    )
}

/// The arguments a new instance gets for `file` (`Notepad_plus.cpp:5130-5166`): the file,
/// `-multiInst -nosession`, the language unless it is a UDL's, and the caret's 1-based line and
/// column.
pub fn new_instance(file: &str, lang: Option<&str>, line: u32, column: u32) -> Vec<String> {
    let mut args = vec![file.to_owned(), "-multiInst".into(), "-nosession".into()];
    if let Some(lang) = lang {
        args.push(format!("-l{lang}"));
    }
    args.push(format!("-n{line}"));
    args.push(format!("-c{column}"));
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|arg| arg.to_string()).collect()
    }

    #[test]
    fn options_are_read_and_never_taken_for_files() {
        let line = parse(args(&[
            "/a b.txt",
            "-multiInst",
            "-nosession",
            "-n12",
            "-c3",
            "-lcpp",
            "-ro",
            "-nX",
            "/c.txt",
        ]));
        assert_eq!(line.files, ["/a b.txt", "/c.txt"]);
        assert!(line.multi_inst && line.no_session);
        assert_eq!((line.line, line.column), (Some(12), Some(3)));
        assert_eq!(line.lang.as_deref(), Some("cpp"));
        assert_eq!(
            parse(args(&["/x"])),
            CommandLine {
                files: args(&["/x"]),
                ..CommandLine::default()
            }
        );
    }

    /// `-settingsDir=` (`winmain.cpp:769-778`): the first one is taken (`getParamValFromString`
    /// erases the first match, `:247-265`), enclosing double quotes go, and an empty value is no
    /// folder (`Parameters.cpp:1408`). Never a file.
    #[test]
    fn settings_dir_is_read() {
        let line = parse(args(&[
            "/a",
            "-settingsDir=/s 1",
            "-settingsDir=/s2",
            "-n3",
        ]));
        assert_eq!(line.settings_dir.as_deref(), Some("/s 1"));
        assert_eq!((line.files.len(), line.line), (1, Some(3)));
        let quoted = parse(args(&["-settingsDir=\"/my folder/\""]));
        assert_eq!(quoted.settings_dir.as_deref(), Some("/my folder/"));
        assert_eq!(parse(args(&["-settingsDir="])).settings_dir, None);
        assert_eq!(
            parse(args(&["-settingsDir=", "-settingsDir=/x"])).settings_dir,
            None
        );
        assert_eq!(parse(args(&["-settingsDir=\""])).settings_dir, None);
        assert_eq!(
            parse(args(&["-settingsDir=\"/a"])).settings_dir.as_deref(),
            Some("\"/a")
        );
        assert_eq!(parse(args(&["-settingsdir=/x"])).settings_dir, None);
        assert_eq!(
            invalid_settings_dir("/nowhere"),
            "The given path\n/nowhere\nvia command line \"-settingsDir=\" is not a valid \
             directory.\nThis argument will be ignored."
        );
    }

    #[test]
    fn a_new_instance_gets_notepad_plus_plus_arguments() {
        assert_eq!(
            new_instance("/a.txt", Some("cpp"), 4, 7),
            args(&["/a.txt", "-multiInst", "-nosession", "-lcpp", "-n4", "-c7"])
        );
        assert_eq!(
            new_instance("/a.txt", None, 1, 1),
            args(&["/a.txt", "-multiInst", "-nosession", "-n1", "-c1"])
        );
        let round = parse(new_instance("/a.txt", Some("php"), 9, 2));
        assert_eq!(round.files, ["/a.txt"]);
        assert_eq!((round.line, round.column), (Some(9), Some(2)));
    }
}
