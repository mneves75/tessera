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

/// The Command Line Arguments text: Notepad++'s dialog shows its own usage (`COMMAND_ARG_HELP`,
/// AboutDlg.cpp:706-750); Tessera lists the arguments it parses, which are only files
/// (`crates/tessera/src/main.rs`).
pub const COMMAND_LINE_HELP: &str = "Usage:\n\n\
    tessera [filePath ...]\n\n\
    filePath: a file to open. Each must exist, or Tessera does not start.\n";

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

    #[test]
    fn command_line_help_lists_only_files() {
        assert!(COMMAND_LINE_HELP.starts_with("Usage:\n\ntessera [filePath ...]\n"));
        assert!(!COMMAND_LINE_HELP.contains("-multiInst"));
    }
}
