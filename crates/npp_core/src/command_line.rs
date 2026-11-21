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
    /// `-ro` (`FLAG_READONLY`, `winmain.cpp:342, 730`): the named files open read-only.
    pub read_only: bool,
    /// `-n<line>`, 1-based.
    pub line: Option<u32>,
    /// `-c<column>`, 1-based.
    pub column: Option<u32>,
    /// `-l<lang>`: a `langs.xml` language name.
    pub lang: Option<String>,
    /// `-settingsDir=<path>`: the settings folder for this run, as given.
    pub settings_dir: Option<String>,
    /// `-r` (`FLAG_RECURSIVE`, `winmain.cpp:352, 738`): a wildcard matches in sub-folders too.
    pub recursive: bool,
    /// `-openFoldersAsWorkspace` (`winmain.cpp:356, 739`): the arguments are Folder as
    /// Workspace's roots, none is opened.
    pub open_folders_as_workspace: bool,
    /// `-openSession` (`winmain.cpp:351, 737`): the one argument is a session file.
    pub open_session: bool,
    /// `-fullReadOnly` (`winmain.cpp:343, 731`): every document starts read-only.
    pub full_read_only: bool,
    /// `-fullReadOnlySavingForbidden` (`winmain.cpp:344, 732`): read-only for good, no save.
    pub full_read_only_saving_forbidden: bool,
    /// `-udl=<name>` (`winmain.cpp:359, 792-804`): the named files' user-defined language.
    pub udl: Option<String>,
    /// `-monitor` (`winmain.cpp:361, 740`): the named files are monitored.
    pub monitor: bool,
    /// `-monitoringMode` (`winmain.cpp:362, 741`): every file opened in the run is monitored.
    pub monitoring_mode: bool,
    /// `-noPlugin` (`FLAG_NO_PLUGIN`, `winmain.cpp:341, 729`): no plugin starts.
    pub no_plugin: bool,
    /// `-notabbar` (`winmain.cpp:346, 728`): the tab bar is hidden for the run.
    pub no_tab_bar: bool,
    /// `-loadingTime` (`winmain.cpp:348, 736`): the loading times are shown once launched.
    pub loading_time: bool,
    /// `--help` (`winmain.cpp:349, 727`): the Command Line Arguments dialog once launched.
    pub help: bool,
    /// `-alwaysOnTop` (`winmain.cpp:350, 735`).
    pub always_on_top: bool,
    /// `-export=functionList` (`winmain.cpp:353, 723`): writes the front document's function
    /// list beside it and quits.
    pub export_function_list: bool,
    /// `-quickPrint` (`winmain.cpp:354, 724`): prints the front document and quits.
    pub quick_print: bool,
    /// `-titleAdd=<text>` (`winmain.cpp:358, 780-791`): appended to every window title.
    pub title_add: Option<String>,
    /// `-pluginMessage=<text>` (`winmain.cpp:360, 747-756`): given to every plugin.
    pub plugin_message: Option<String>,
    /// `-p<position>` (`winmain.cpp:761`): the caret's byte offset, over `-n` and `-c`.
    pub position: Option<u64>,
    /// `-x<left>` and `-y<top>` (`winmain.cpp:762-763`): the window's top-left corner.
    pub x: Option<i32>,
    pub y: Option<i32>,
    /// `-L<code>` (`winmain.cpp:275-282, 744`): the shipped localization file for the run.
    pub localization: Option<&'static str>,
    /// `-qn=`, `-qt=` or `-qf=` (`winmain.cpp:296-323, 745`): what to type in a new document.
    pub quote: Option<crate::quotes::Source>,
    /// `-qSpeed<n>` (`winmain.cpp:325-337, 746`): how fast a `-qt=` or `-qf=` text is typed.
    pub ghost_speed: Option<crate::quotes::Speed>,
}

/// Reads `args` (without the program): an argument starting with `-` is an option, any other a
/// file (`winmain.cpp:390-470`). An option Tessera does not read is skipped, never taken for a
/// file; a malformed number is skipped too, as `getNumberFromParam` gives up on it.
pub fn parse<I: IntoIterator<Item = String>>(args: I) -> CommandLine {
    let mut line = CommandLine::default();
    let mut quotes: [Option<String>; 3] = Default::default();
    let mut speed = None;
    for arg in notepad_style(args.into_iter().collect()) {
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
        } else if let Some(name) = option.strip_prefix("udl=") {
            // winmain.cpp:792-804: the first one, its enclosing quotes stripped.
            if line.udl.is_none() {
                let quoted = name.len() >= 2 && name.starts_with('"') && name.ends_with('"');
                let name = if quoted {
                    &name[1..name.len() - 1]
                } else {
                    name
                };
                line.udl = Some(name.to_owned());
            }
        } else if option == "r" {
            line.recursive = true;
        } else if option == "openFoldersAsWorkspace" {
            line.open_folders_as_workspace = true;
        } else if option == "openSession" {
            line.open_session = true;
        } else if option == "fullReadOnly" {
            line.full_read_only = true;
        } else if option == "fullReadOnlySavingForbidden" {
            line.full_read_only_saving_forbidden = true;
        } else if option == "monitor" {
            line.monitor = true;
        } else if option == "monitoringMode" {
            line.monitoring_mode = true;
        } else if option == "notepadStyleCmdline" {
            // `notepad_style` read it; it is never `-n`.
        } else if option == "multiInst" {
            line.multi_inst = true;
        } else if option == "ro" {
            line.read_only = true;
        } else if option == "nosession" {
            line.no_session = true;
        } else if option == "noPlugin" {
            line.no_plugin = true;
        } else if option == "notabbar" {
            line.no_tab_bar = true;
        } else if option == "loadingTime" {
            line.loading_time = true;
        } else if option == "-help" {
            line.help = true;
        } else if option == "alwaysOnTop" {
            line.always_on_top = true;
        } else if option == "export=functionList" {
            line.export_function_list = true;
        } else if option == "quickPrint" {
            line.quick_print = true;
        } else if option == "systemtray" {
            // No tray on macOS (docs/spec/windows-mapping.md): read, so it is no file.
        } else if let Some(text) = option.strip_prefix("titleAdd=") {
            line.title_add
                .get_or_insert_with(|| unquoted(text).to_owned());
        } else if let Some(text) = option.strip_prefix("pluginMessage=") {
            line.plugin_message
                .get_or_insert_with(|| unquoted(text).to_owned());
        } else if let Some((at, value)) = ["qn=", "qt=", "qf="]
            .iter()
            .enumerate()
            .find_map(|(at, flag)| Some((at, option.strip_prefix(flag)?)))
        {
            // getParamValFromString: the first of each (`winmain.cpp:247-265`).
            quotes[at].get_or_insert_with(|| value.to_owned());
        } else if let Some(value) = option.strip_prefix("qSpeed") {
            speed = speed.or(Some(value.to_owned()));
        } else if let Some(code) = option.strip_prefix('L') {
            // winmain.cpp:744, 806-810: an unknown code names no file and changes nothing.
            line.localization = line.localization.or(localization_file(code));
        } else if let Some(number) = option.strip_prefix('p') {
            // A negative position is none (`positionNumber >= 0`, Notepad_plus.cpp:7160).
            line.position = line.position.or(number.parse().ok());
        } else if let Some(number) = option.strip_prefix('x') {
            line.x = line.x.or(number.parse().ok());
        } else if let Some(number) = option.strip_prefix('y') {
            line.y = line.y.or(number.parse().ok());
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
    let [name, text, file] = &quotes;
    line.quote =
        crate::quotes::Source::from_params(name.as_deref(), text.as_deref(), file.as_deref());
    line.ghost_speed = speed.as_deref().and_then(crate::quotes::Speed::from_param);
    // Parameters.cpp:1408: an empty `-settingsDir=` is no folder.
    if line.settings_dir.as_deref() == Some("") {
        line.settings_dir = None;
    }
    // winmain.cpp:823-828: exporting or printing never goes to a running instance and keeps
    // no session.
    if line.export_function_list || line.quick_print {
        line.multi_inst = true;
        line.no_session = true;
    }
    line
}

/// The rewrite Notepad++ makes before it reads any flag (`winmain.cpp:712-718`): `-z` and the
/// argument after it go (`stripIgnoredParams`, `:386-400`), and the arguments after those are
/// one file name, joined by spaces, as `parseCommandLine` keeps the rest of the command line
/// whole after `-z`'s argument (`:103-200`) for the Notepad replacement syntax; macOS hands the
/// arguments over already split. With `-notepadStyleCmdline`, `/p` and `/P` become
/// `-quickPrint` (`convertParamsToNotepadStyle`, `:203-214`).
pub fn notepad_style(mut args: Vec<String>) -> Vec<String> {
    if let Some(at) = args.iter().position(|arg| arg == "-z") {
        let rest = args.split_off(at);
        let tail = rest.get(2..).unwrap_or_default();
        if !tail.is_empty() {
            args.push(tail.join(" "));
        }
    }
    if let Some(at) = args.iter().position(|arg| arg == "-notepadStyleCmdline") {
        args.remove(at);
        for arg in &mut args {
            if arg == "/p" || arg == "/P" {
                *arg = "-quickPrint".into();
            }
        }
    }
    args
}

/// A `-titleAdd=` or `-pluginMessage=` value without its enclosing double quotes, when it has
/// both (`winmain.cpp:750-753, 783-788`: two characters at least).
fn unquoted(text: &str) -> &str {
    match text
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
    {
        Some(inner) if text.len() >= 2 => inner,
        _ => text,
    }
}

/// Where `-p<position>` puts the caret in `text`, the document as Notepad++ holds it
/// (`Notepad_plus.cpp:7160-7169`), as a UTF-8 offset: past the end is the end, and a position
/// inside a character or between a CR LF pair's two bytes moves on to the next character, as
/// `SCI_POSITIONBEFORE` then `SCI_POSITIONAFTER` do. `position` counts the document's own bytes:
/// UTF-8's, or `code_page`'s for an ANSI document, which Scintilla holds in that code page.
pub fn caret_position(
    text: &str,
    code_page: Option<crate::codepage::CodePage>,
    position: u64,
) -> usize {
    let position = usize::try_from(position).unwrap_or(usize::MAX);
    let position = match code_page {
        Some(page) => utf8_offset(text, page, position),
        None => position,
    }
    .min(text.len());
    if position == 0 {
        return 0;
    }
    let bytes = text.as_bytes();
    // SCI_POSITIONBEFORE: back over a whole CR LF, else to the start of the character before.
    let before = if position >= 2 && &bytes[position - 2..position] == b"\r\n" {
        position - 2
    } else {
        (0..position)
            .rev()
            .find(|&at| text.is_char_boundary(at))
            .unwrap_or(0)
    };
    // SCI_POSITIONAFTER: on over a whole CR LF, else to the start of the next character.
    if bytes.get(before..before + 2) == Some(b"\r\n") {
        before + 2
    } else {
        (before + 1..=text.len())
            .find(|&at| text.is_char_boundary(at))
            .unwrap_or(text.len())
    }
}

/// The UTF-8 offset of byte `position` of `text` in `page`; inside a character of several bytes
/// there, one byte into it, so [`caret_position`] moves on past it.
fn utf8_offset(text: &str, page: crate::codepage::CodePage, position: usize) -> usize {
    let mut bytes = 0;
    let mut buffer = [0u8; 4];
    for (offset, character) in text.char_indices() {
        if bytes == position {
            return offset;
        }
        bytes += page.encode(character.encode_utf8(&mut buffer)).len();
        if bytes > position {
            return offset + 1;
        }
    }
    text.len()
}

/// `-loadingTime`'s message box title (`Notepad_plus_Window.cpp:428`).
pub const LOADING_TIME_TITLE: &str = "Tessera loading time (hh:mm:ss.ms)";

/// `-loadingTime`'s message (`Notepad_plus_Window.cpp:419-429`): each phase and their sum as
/// `std::chrono::hh_mm_ss` of milliseconds writes it.
pub fn loading_time(
    init: std::time::Duration,
    plugins: std::time::Duration,
    session: std::time::Duration,
    command_line: std::time::Duration,
) -> String {
    let shown = |phase: std::time::Duration| {
        let ms = phase.as_millis();
        format!(
            "{:02}:{:02}:{:02}.{:03}",
            ms / 3_600_000,
            ms / 60_000 % 60,
            ms / 1000 % 60,
            ms % 1000
        )
    };
    let total = init + plugins + session + command_line;
    format!(
        "Tessera initialization: {}\nPlugins loading: {}\nLast session loading: {}\n\
         Command line params handling: {}\nTotal loading time: {}",
        shown(init),
        shown(plugins),
        shown(session),
        shown(command_line),
        shown(total)
    )
}

/// The localization file `-L<code>` names (`getLocalizationPathFromParam`, `winmain.cpp:275-282`:
/// lower case, `_` read as `-`; `NppParameters::getLocPathFromStr`, `Parameters.cpp:5789-5979`).
pub fn localization_file(code: &str) -> Option<&'static str> {
    let code = code.replace('_', "-").to_lowercase();
    LOCALIZATION_CODES
        .iter()
        .find(|(codes, _)| codes.contains(&code.as_str()))
        .map(|(_, file)| *file)
}

/// `getLocPathFromStr`'s codes and the file each names, in its order (`Parameters.cpp:5789-5979`).
#[rustfmt::skip]
const LOCALIZATION_CODES: &[(&[&str], &str)] = &[
    (&["en", "en-au", "en-bz", "en-ca", "en-cb", "en-gb", "en-ie", "en-jm", "en-nz", "en-ph", "en-tt", "en-us", "en-za", "en-zw"], "english.xml"),
    (&["af"], "afrikaans.xml"),
    (&["sq"], "albanian.xml"),
    (&["ar", "ar-dz", "ar-bh", "ar-eg", "ar-iq", "ar-jo", "ar-kw", "ar-lb", "ar-ly", "ar-ma", "ar-om", "ar-qa", "ar-sa", "ar-sy", "ar-tn", "ar-ae", "ar-ye"], "arabic.xml"),
    (&["an"], "aragonese.xml"),
    (&["az"], "azerbaijani.xml"),
    (&["eu"], "basque.xml"),
    (&["be"], "belarusian.xml"),
    (&["bn"], "bengali.xml"),
    (&["bs"], "bosnian.xml"),
    (&["pt-br"], "brazilian_portuguese.xml"),
    (&["br-fr"], "breton.xml"),
    (&["bg"], "bulgarian.xml"),
    (&["ca"], "catalan.xml"),
    (&["zh-tw", "zh-hk", "zh-sg"], "taiwaneseMandarin.xml"),
    (&["zh", "zh-cn"], "chineseSimplified.xml"),
    (&["co", "co-fr"], "corsican.xml"),
    (&["hr"], "croatian.xml"),
    (&["cs"], "czech.xml"),
    (&["da"], "danish.xml"),
    (&["nl", "nl-be"], "dutch.xml"),
    (&["eo"], "esperanto.xml"),
    (&["et"], "estonian.xml"),
    (&["fa"], "farsi.xml"),
    (&["fi"], "finnish.xml"),
    (&["fr", "fr-be", "fr-ca", "fr-fr", "fr-lu", "fr-mc", "fr-ch"], "french.xml"),
    (&["fur"], "friulian.xml"),
    (&["gl"], "galician.xml"),
    (&["ka"], "georgian.xml"),
    (&["de", "de-at", "de-de", "de-li", "de-lu", "de-ch"], "german.xml"),
    (&["el"], "greek.xml"),
    (&["gu"], "gujarati.xml"),
    (&["he"], "hebrew.xml"),
    (&["hi"], "hindi.xml"),
    (&["hu"], "hungarian.xml"),
    (&["id"], "indonesian.xml"),
    (&["it", "it-ch"], "italian.xml"),
    (&["ja"], "japanese.xml"),
    (&["kn"], "kannada.xml"),
    (&["kk"], "kazakh.xml"),
    (&["ko", "ko-kp", "ko-kr"], "korean.xml"),
    (&["ku"], "kurdish.xml"),
    (&["ky"], "kyrgyz.xml"),
    (&["lv"], "latvian.xml"),
    (&["lt"], "lithuanian.xml"),
    (&["lb"], "luxembourgish.xml"),
    (&["mk"], "macedonian.xml"),
    (&["ms"], "malay.xml"),
    (&["ml"], "malayalam.xml"),
    (&["mr"], "marathi.xml"),
    (&["mn"], "mongolian.xml"),
    (&["no", "nb"], "norwegian.xml"),
    (&["nn"], "nynorsk.xml"),
    (&["oc"], "occitan.xml"),
    (&["pl"], "polish.xml"),
    (&["pt", "pt-pt"], "portuguese.xml"),
    (&["pa", "pa-in"], "punjabi.xml"),
    (&["ro", "ro-mo"], "romanian.xml"),
    (&["ru", "ru-mo"], "russian.xml"),
    (&["sc"], "sardinian.xml"),
    (&["sr"], "serbian.xml"),
    (&["sr-cyrl-ba", "sr-cyrl-sp"], "serbianCyrillic.xml"),
    (&["si"], "sinhala.xml"),
    (&["sk"], "slovak.xml"),
    (&["sl"], "slovenian.xml"),
    (&["es", "es-bo", "es-cl", "es-co", "es-cr", "es-do", "es-ec", "es-sv", "es-gt", "es-hn", "es-mx", "es-ni", "es-pa", "es-py", "es-pe", "es-pr", "es-es", "es-uy", "es-ve"], "spanish.xml"),
    (&["es-ar"], "spanish_ar.xml"),
    (&["sv"], "swedish.xml"),
    (&["tl"], "tagalog.xml"),
    (&["tg-cyrl-tj"], "tajikCyrillic.xml"),
    (&["ta"], "tamil.xml"),
    (&["tt"], "tatar.xml"),
    (&["te"], "telugu.xml"),
    (&["th"], "thai.xml"),
    (&["tr"], "turkish.xml"),
    (&["uk"], "ukrainian.xml"),
    (&["ur", "ur-pk"], "urdu.xml"),
    (&["ug-cn"], "uyghur.xml"),
    (&["uz"], "uzbek.xml"),
    (&["uz-cyrl-uz"], "uzbekCyrillic.xml"),
    (&["vec"], "venetian.xml"),
    (&["vi", "vi-vn"], "vietnamese.xml"),
    (&["cy-gb"], "welsh.xml"),
    (&["zu", "zu-za"], "zulu.xml"),
    (&["ne", "nep"], "nepali.xml"),
    (&["oc-aranes"], "aranese.xml"),
    (&["exy"], "extremaduran.xml"),
    (&["kab"], "kabyle.xml"),
    (&["lij"], "ligurian.xml"),
    (&["ga"], "irish.xml"),
    (&["sgs"], "samogitian.xml"),
    (&["yue"], "hongKongCantonese.xml"),
    (&["ab", "abk"], "abkhazian.xml"),
];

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
        assert!(line.multi_inst && line.no_session && line.read_only);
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

    /// How files open (`winmain.cpp:731-741`, `:792-804`): each flag is a whole argument
    /// (`isInList`), never a file, `-notepadStyleCmdline` is not taken for `-n`, and `-udl=` keeps
    /// its first value with enclosing quotes stripped.
    #[test]
    fn the_flags_of_how_files_open_are_read() {
        let line = parse(args(&[
            "-r",
            "/a",
            "-openFoldersAsWorkspace",
            "-openSession",
            "-fullReadOnly",
            "-fullReadOnlySavingForbidden",
            "-udl=\"My Lang\"",
            "-udl=Other",
            "-monitor",
            "-monitoringMode",
            "-notepadStyleCmdline",
            "-n4",
        ]));
        assert_eq!(line.files, ["/a"]);
        assert!(line.recursive && line.open_folders_as_workspace && line.open_session);
        assert!(line.full_read_only && line.full_read_only_saving_forbidden);
        assert!(line.monitor && line.monitoring_mode);
        assert_eq!(line.udl.as_deref(), Some("My Lang"));
        assert_eq!(line.line, Some(4));
        assert_eq!(parse(args(&["-udl=\""])).udl.as_deref(), Some("\""));
        assert_eq!(parse(args(&["-udl="])).udl.as_deref(), Some(""));
        assert_eq!(parse(args(&["/a"])).udl, None);
    }

    /// `-z` drops itself and the argument after it (`stripIgnoredParams`, `winmain.cpp:386-400`)
    /// and the rest of the command line is one file name (`parseCommandLine`, `:103-200`); with
    /// `-notepadStyleCmdline`, `/p` and `/P` are `-quickPrint` (`convertParamsToNotepadStyle`,
    /// `:203-214`, applied at `:714-718`).
    #[test]
    fn notepad_style_takes_the_rest_as_one_file() {
        let line = parse(args(&[
            "-notepadStyleCmdline",
            "-z",
            "/Applications/TextEdit.app",
            "/my folder/my",
            "file.txt",
        ]));
        assert_eq!(line.files, ["/my folder/my file.txt"]);
        assert_eq!(
            notepad_style(args(&["-notepadStyleCmdline", "/P", "/a"])),
            args(&["-quickPrint", "/a"])
        );
        assert_eq!(notepad_style(args(&["/p", "/a"])), args(&["/p", "/a"]));
        assert_eq!(notepad_style(args(&["/a", "-z"])), args(&["/a"]));
        assert!(parse(args(&["/p"])).files == ["/p"]);
    }

    /// The app and window flags (`winmain.cpp:340-362`, read at `:716-791`): each exact flag
    /// is taken before the one-letter ones (`isInList` runs first, so `-notabbar` is no `-n` and
    /// `-loadingTime` no `-l`), `-pluginMessage=` before `-p`, and each value flag's first
    /// well-formed occurrence counts (`getParamVal` takes the first match).
    #[test]
    fn app_and_window_flags_are_read() {
        let line = parse(args(&[
            "-noPlugin",
            "-notabbar",
            "-loadingTime",
            "--help",
            "-alwaysOnTop",
            "-titleAdd=\"my title\"",
            "-titleAdd=second",
            "-pluginMessage=\"A=1;B=2\"",
            "-p42",
            "-p7",
            "-x-10",
            "-y20",
            "-LPT_br",
            "-systemtray",
            "/f.txt",
        ]));
        assert_eq!(line.files, ["/f.txt"]);
        assert!(line.no_plugin && line.no_tab_bar && line.loading_time);
        assert!(line.help && line.always_on_top);
        assert_eq!((line.line, line.lang.as_deref()), (None, None));
        assert_eq!(line.title_add.as_deref(), Some("my title"));
        assert_eq!(line.plugin_message.as_deref(), Some("A=1;B=2"));
        assert_eq!(
            (line.position, line.x, line.y),
            (Some(42), Some(-10), Some(20))
        );
        assert_eq!(line.localization, Some("brazilian_portuguese.xml"));
        assert!(!line.export_function_list && !line.quick_print && !line.no_session);
        // winmain.cpp:785-788, 750-753: one quote is no pair; an unknown code is no file.
        let odd = parse(args(&["-titleAdd=\"", "-pluginMessage=\"", "-Lxx", "-p-1"]));
        assert_eq!(odd.title_add.as_deref(), Some("\""));
        assert_eq!(odd.plugin_message.as_deref(), Some("\""));
        assert_eq!((odd.localization, odd.position), (None, None));
        assert_eq!(localization_file("en_GB"), Some("english.xml"));
        assert_eq!(localization_file("ab"), Some("abkhazian.xml"));
        // winmain.cpp:823-828: exporting or printing is a silent instance with no session.
        for flag in ["-export=functionList", "-quickPrint"] {
            let quiet = parse(args(&[flag, "/f.txt"]));
            assert!(quiet.multi_inst && quiet.no_session, "{flag}");
            assert!(quiet.export_function_list || quiet.quick_print, "{flag}");
        }
    }

    /// `-qn=`, `-qt=`, `-qf=` and `-qSpeed` (`winmain.cpp:296-337, 745-746`): never files, the
    /// first of each, `-qn=` over `-qt=` over `-qf=`.
    #[test]
    fn quote_flags_are_read() {
        use crate::quotes::{Source, Speed};
        let line = parse(args(&[
            "-qt=\"one\"",
            "-qf=/q",
            "-qt=two",
            "-qSpeed3",
            "-qSpeed1",
            "/f",
        ]));
        assert_eq!(line.files, ["/f"]);
        assert_eq!(line.quote, Some(Source::Text("one".into())));
        assert_eq!(line.ghost_speed, Some(Speed::SpeedOfLight));
        let named = parse(args(&["-qf=/q", "-qn=random"]));
        assert_eq!(named.quote, Some(Source::Name("random".into())));
        assert_eq!(
            parse(args(&["-qf=q.txt"])).quote,
            Some(Source::File("q.txt".into()))
        );
        assert_eq!(parse(args(&["-qSpeed9"])).ghost_speed, None);
        assert_eq!(parse(args(&["/f"])).quote, None);
    }

    /// Notepad_plus.cpp:7160-7169: `-p` lands on a character start, never inside "é" (two bytes)
    /// or between CR and LF, and stops at the end.
    #[test]
    fn position_lands_on_a_character() {
        let text = "aé\r\nb";
        assert_eq!(caret_position(text, None, 0), 0);
        assert_eq!(caret_position(text, None, 1), 1);
        assert_eq!(caret_position(text, None, 2), 3, "inside é");
        assert_eq!(caret_position(text, None, 3), 3);
        assert_eq!(caret_position(text, None, 4), 5, "between CR and LF");
        assert_eq!(caret_position(text, None, 5), 5);
        assert_eq!(caret_position(text, None, 6), 6);
        assert_eq!(caret_position(text, None, 99), 6);
        assert_eq!(
            caret_position("a\rb", None, 2),
            2,
            "a lone CR is one character"
        );
    }

    /// Notepad_plus.cpp:7160-7169: in an ANSI document Scintilla holds the code page's bytes, so
    /// `-p` counts them, not UTF-8's: in CP1252 "é" is one byte, in CP932 "あ" two.
    #[test]
    fn position_counts_the_code_page_bytes() {
        let cp1252 = crate::codepage::CodePage::new(1252).ok();
        assert_eq!(
            caret_position("éab", cp1252, 2),
            3,
            "after a, past é's two UTF-8 bytes"
        );
        assert_eq!(caret_position("éab", cp1252, 1), 2);
        assert_eq!(caret_position("é\r\nb", cp1252, 2), 4, "between CR and LF");
        assert_eq!(caret_position("éab", cp1252, 9), 4);
        let cp932 = crate::codepage::CodePage::new(932).ok();
        assert_eq!(
            caret_position("あb", cp932, 1),
            3,
            "inside あ goes after it"
        );
        assert_eq!(caret_position("あb", cp932, 2), 3);
        assert_eq!(caret_position("あb", cp932, 3), 4);
        assert_eq!(
            caret_position("éab", None, 2),
            2,
            "UTF-8 counts its own bytes"
        );
    }

    /// Notepad_plus_Window.cpp:419-429: five lines, `hh:mm:ss.mmm` each, the last their sum.
    #[test]
    fn loading_time_lists_each_phase_and_the_total() {
        use std::time::Duration;
        let text = loading_time(
            Duration::from_micros(1_234_567),
            Duration::ZERO,
            Duration::from_millis(61_005),
            Duration::from_millis(3_600_000),
        );
        assert_eq!(
            text,
            "Tessera initialization: 00:00:01.234\n\
             Plugins loading: 00:00:00.000\n\
             Last session loading: 00:01:01.005\n\
             Command line params handling: 01:00:00.000\n\
             Total loading time: 01:01:02.239"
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
