//! `?` › Debug Info... and Command Line Arguments... (`WinControls/AboutDlg/AboutDlg.cpp`).

/// What Debug Info reports about the running app, gathered by the caller.
pub struct DebugInfo<'a> {
    /// Tessera's version, without the `v`.
    pub version: &'a str,
    /// `aarch64` or `x86_64`.
    pub arch: &'a str,
    /// The Zed tag Tessera is built on, in the place Notepad++ names Scintilla's version.
    pub zed: &'a str,
    pub path: &'a str,
    pub command_line: &'a str,
    /// The OS's own version string.
    pub os_version: &'a str,
}

/// The Debug Info text, in Notepad++'s order, keeping the lines macOS has an answer for.
/// Build time, compiler, the bundled libraries, admin and cloud modes, the Windows rendering
/// and display lines and the ANSI code page have no macOS counterpart and are left out.
pub fn debug_info(info: &DebugInfo) -> String {
    // AboutDlg.cpp:272-274: the version and the build's architecture.
    let bits = if info.arch == "aarch64" {
        "ARM 64-bit"
    } else {
        "64-bit"
    };
    [
        format!("Tessera v{}   ({bits})", info.version),
        // 299-306: "Scintilla/Lexilla included".
        format!("Zed included: {}", info.zed),
        // 326-330
        format!("Path: {}", info.path),
        // 334-336, filled at 693-696.
        format!("Command Line: {}", info.command_line),
        // 546-557
        "OS Name: macOS".to_string(),
        format!("OS Version: {}", info.os_version),
        // 598-600: Tessera loads no plugins.
        "Plugins: none".to_string(),
    ]
    .iter()
    .map(|line| format!("{line}\n"))
    .collect()
}

/// The Command Line Arguments text, Notepad++'s usage (`COMMAND_ARG_HELP`, AboutDlg.cpp:706-750),
/// shown by ? > Command Line Arguments... and by `--help` at launch: "Notepad++" reads "Tessera"
/// and the two Windows example paths are macOS ones; docs/spec/11-cli-and-launch.md says what
/// Tessera does with each flag.
pub const COMMAND_LINE_HELP: &str = "\
    Usage:\n\
    \n\
    tessera [--help] [-multiInst] [-noPlugin] [-lLanguage] [-udl=\"My UDL Name\"]\n\
    [-LlangCode] [-nLineNumber] [-cColumnNumber] [-pPosition] [-xLeftPos] [-yTopPos]\n\
    [-monitor] [-monitoringMode] [-nosession] [-notabbar] [-systemtray] [-loadingTime]\n\
    [-alwaysOnTop] [-ro] [-fullReadOnly] [-fullReadOnlySavingForbidden] [-openSession] [-r]\n\
    [-qn=\"Easter egg name\" | -qt=\"a text to display.\" | -qf=\"/my quote.txt\"]\n\
    [-qSpeed1|2|3] [-quickPrint] [-settingsDir=\"/your settings dir/\"]\n\
    [-openFoldersAsWorkspace]  [-titleAdd=\"additional title bar text\"]\n\
    [filePath]\n\
    \n\
    --help: This help message\n\
    -multiInst: Launch another Tessera instance\n\
    -noPlugin: Launch Tessera without loading any plugin\n\
    -l: Open file or Ghost type with syntax highlighting of choice\n\
    -udl=\"My UDL Name\": Open file by applying User Defined Language\n\
    -L: Apply indicated localization, langCode is browser language code\n\
    -n: Scroll to indicated line on filePath\n\
    -c: Scroll to indicated column on filePath\n\
    -p: Scroll to indicated position on filePath\n\
    -x: Move Tessera to indicated left side position on the screen\n\
    -y: Move Tessera to indicated top position on the screen\n\
    -monitor: Open files given in arguments with file monitoring enabled\n\
    -monitoringMode: Monitoring all files opened in Tessera\n\
    -nosession: Launch Tessera without previous session\n\
    -notabbar: Launch Tessera without tab bar\n\
    -ro: Make the filePath read-only\n\
    -fullReadOnly: Open all files read-only by default, toggling the R/O off and saving is allowed\n\
    -fullReadOnlySavingForbidden: Open all files read-only by default, toggling the R/O off and saving is disabled\n\
    -systemtray: Launch Tessera directly in system tray\n\
    -loadingTime: Display Tessera loading time\n\
    -alwaysOnTop: Make Tessera always on top\n\
    -openSession: Open a session. filePath must be a session file\n\
    -r: Open files recursively. This argument will be ignored if filePath contains no wildcard character\n\
    -qn=\"Easter egg name\": Ghost type easter egg via its name\n\
    -qt=\"text to display.\": Ghost type the given text\n\
    -qf=\"/my quote.txt\": Ghost type a file content via the file path\n\
    -qSpeed: Ghost typing speed. Value from 1 to 3 for slow, fast and fastest\n\
    -quickPrint: Print the file given as argument then quit Tessera\n\
    -settingsDir=\"/your settings dir/\": Override the default settings dir\n\
    -openFoldersAsWorkspace: open filePath of folder(s) as workspace\n\
    -titleAdd=\"string\": add string to Tessera title bar\n\
    filePath: file or folder name to open (absolute or relative path name)\n";

#[cfg(test)]
mod tests {
    use super::*;

    /// AboutDlg.cpp:272-336, 546-557 and 598-600, one line each.
    #[test]
    fn debug_info_lists_notepad_plus_plus_lines_macos_has() {
        let text = debug_info(&DebugInfo {
            version: "0.4.0",
            arch: "aarch64",
            zed: "v1.28.1",
            path: "/Applications/Tessera.app/Contents/MacOS/tessera",
            command_line: "tessera a.txt",
            os_version: "Version 26.3 (Build 25D125)",
        });
        assert_eq!(
            text,
            "Tessera v0.4.0   (ARM 64-bit)\n\
             Zed included: v1.28.1\n\
             Path: /Applications/Tessera.app/Contents/MacOS/tessera\n\
             Command Line: tessera a.txt\n\
             OS Name: macOS\n\
             OS Version: Version 26.3 (Build 25D125)\n\
             Plugins: none\n"
        );
        let intel = debug_info(&DebugInfo {
            arch: "x86_64",
            version: "0.4.0",
            zed: "",
            path: "",
            command_line: "",
            os_version: "",
        });
        assert!(intel.starts_with("Tessera v0.4.0   (64-bit)\n"));
    }

    /// AboutDlg.cpp:706-750, read from the clone `TESSERA_NPP_ORACLE` names: the same text but for
    /// the product name and the two example paths.
    #[test]
    fn command_line_help_is_notepad_plus_plus_usage() {
        assert!(COMMAND_LINE_HELP.starts_with("Usage:\n\ntessera [--help] [-multiInst]"));
        assert!(!COMMAND_LINE_HELP.contains("Notepad++") && !COMMAND_LINE_HELP.contains('\r'));
        let Some(clone) = std::env::var_os("TESSERA_NPP_ORACLE") else {
            eprintln!("skipped: set TESSERA_NPP_ORACLE to the Notepad++ v8.9.9 clone");
            return;
        };
        let source = std::fs::read_to_string(
            std::path::Path::new(&clone).join("PowerEditor/src/WinControls/AboutDlg/AboutDlg.cpp"),
        )
        .expect("AboutDlg.cpp")
        .replace("\r\n", "\n");
        let start = source.find("COMMAND_ARG_HELP[] = L\"").expect("the text") + 23;
        let end = start + source[start..].find("\";").expect("its end");
        let mut text = String::new();
        let mut chars = source[start..end].replace("\\r\\n\\\n", "\n");
        while let Some(at) = chars.find('\\') {
            text.push_str(&chars[..at]);
            text.push_str(&chars[at + 1..at + 2]);
            chars = chars[at + 2..].to_owned();
        }
        text.push_str(&chars);
        let text = text
            .replace("notepad++ ", "tessera ")
            .replace("Notepad++", "Tessera")
            .replace("d:\\your settings dir\\", "/your settings dir/")
            .replace("D:\\my quote.txt", "/my quote.txt");
        assert_eq!(COMMAND_LINE_HELP, text);
    }
}
