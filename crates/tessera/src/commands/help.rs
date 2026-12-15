//! Tessera's handlers for the `?` menu commands no Zed action performs and the Language menu's
//! web link (docs/specs/command-wave/map.md, SMALL rows). Each cites its `NppCommands.cpp` line at
//! v8.9.9.

use gpui::{ClipboardItem, Context, PromptLevel, Window};
use workspace::Workspace;

/// The `IDM_*` names this module performs that act only on the editor and its open documents
/// (ADR 0021; `tessera-cli run` performs them).
pub(crate) const STAYS_IN: &[&str] = &["IDM_CMDLINEARGUMENTS"];

/// The commands here whose handler reaches past the editor: URLs, and the clipboard (Debug Info's Copy) (ADR 0021; `tessera-cli
/// run` refuses them).
pub(crate) const REACHES_OUT: &[&str] = &[
    "IDM_HOMESWEETHOME",
    "IDM_PROJECTPAGE",
    "IDM_ONLINEDOCUMENT",
    "IDM_FORUM",
    "IDM_LANG_UDLCOLLECTION_PROJECT_SITE",
    "IDM_DEBUGINFO",
];

/// The Zed tag Tessera is built on (the workspace `Cargo.toml`, ADR 0011).
const ZED_TAG: &str = "v1.28.1";

/// The page each command opens in the default browser, as Notepad++'s `ShellExecute(…, L"open",
/// url)` does. The user's click is the request AGENTS.md's "Local only" rule asks for.
fn url(name: &str) -> Option<&'static str> {
    Some(match name {
        // NppCommands.cpp:3787
        "IDM_HOMESWEETHOME" => "https://notepad-plus-plus.org/",
        // NppCommands.cpp:3792
        "IDM_PROJECTPAGE" => "https://github.com/notepad-plus-plus/notepad-plus-plus/",
        // NppCommands.cpp:3798
        "IDM_ONLINEDOCUMENT" => "https://npp-user-manual.org/",
        // NppCommands.cpp:3810
        "IDM_FORUM" => "https://community.notepad-plus-plus.org/",
        // NppCommands.cpp:4031
        "IDM_LANG_UDLCOLLECTION_PROJECT_SITE" => {
            "https://github.com/notepad-plus-plus/userDefinedLanguages"
        }
        _ => return None,
    })
}
/// Performs `name`; every command here is done when it returns.
pub(crate) fn run(
    name: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> super::Done {
    perform(name, workspace, window, cx);
    super::done()
}

fn perform(name: &str, _: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    match name {
        // NppCommands.cpp:3735-3742: the Debug Info dialog (Notepad_plus.rc:1425-1434).
        "IDM_DEBUGINFO" => debug_info(window, cx),
        // NppCommands.cpp:3804-3808: the Command Line Arguments dialog (Notepad_plus.rc:1436-1444).
        "IDM_CMDLINEARGUMENTS" => {
            let answer = window.prompt(
                PromptLevel::Info,
                "Command Line Arguments",
                Some(npp_core::about::COMMAND_LINE_HELP),
                &["OK"],
                cx,
            );
            cx.background_executor().spawn(answer).detach();
        }
        _ => {
            if let Some(url) = url(name) {
                cx.open_url(url);
            }
        }
    }
}

/// Debug Info as an alert. Its Copy button closes the alert, where Notepad++'s keeps the dialog
/// open (AboutDlg.cpp:644-651).
fn debug_info(window: &mut Window, cx: &mut Context<Workspace>) {
    let path = std::env::current_exe()
        .map(|path| path.display().to_string())
        .unwrap_or_default();
    let command_line = std::env::args().collect::<Vec<_>>().join(" ");
    let text = npp_core::about::debug_info(&npp_core::about::DebugInfo {
        version: env!("CARGO_PKG_VERSION"),
        arch: std::env::consts::ARCH,
        zed: ZED_TAG,
        path: &path,
        command_line: &command_line,
        os_version: &os_version(),
    });
    let answer = window.prompt(
        PromptLevel::Info,
        "Debug Info",
        Some(&text),
        &["Copy debug info to clipboard", "OK"],
        cx,
    );
    cx.spawn(async move |_, cx| {
        if answer.await == Ok(0) {
            cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string(text)));
        }
    })
    .detach();
}

/// `-[NSProcessInfo operatingSystemVersionString]`, such as "Version 26.3 (Build 25D125)".
fn os_version() -> String {
    use objc2::rc::{Retained, autoreleasepool};
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    // SAFETY: each message goes to a live, retained object with the return type its selector
    // declares; `UTF8String` is checked for null and copied before the pool, which owns it,
    // drains.
    autoreleasepool(|_| unsafe {
        let info: Retained<AnyObject> = msg_send![class!(NSProcessInfo), processInfo];
        let version: Retained<AnyObject> = msg_send![&*info, operatingSystemVersionString];
        let utf8: *const std::ffi::c_char = msg_send![&*version, UTF8String];
        if utf8.is_null() {
            return String::new();
        }
        std::ffi::CStr::from_ptr(utf8)
            .to_string_lossy()
            .into_owned()
    })
}

#[cfg(test)]
mod tests {
    use super::super::file::tests::window_with_files;

    /// Debug Info shows its text, and its Copy button puts that text on the clipboard
    /// (AboutDlg.cpp:644-651); Command Line Arguments shows Tessera's usage (AboutDlg.cpp:760).
    #[gpui::test]
    async fn debug_info_and_arguments_show_their_text(cx: &mut gpui::TestAppContext) {
        let (window, workspace) = window_with_files(cx, &[]).await;
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        let send = |name: &str, cx: &mut gpui::VisualTestContext| {
            workspace.update_in(cx, |workspace, window, cx| {
                crate::commands::run(name, workspace, window, cx)
                    .expect(name)
                    .detach();
            });
            cx.run_until_parked();
        };
        send("IDM_DEBUGINFO", cx);
        let (message, detail) = cx.pending_prompt().expect("Debug Info");
        assert_eq!(message, "Debug Info");
        assert!(detail.starts_with(&format!("Tessera v{}   (", env!("CARGO_PKG_VERSION"))));
        assert!(detail.contains("Zed included: v1.28.1\n"), "{detail}");
        assert!(detail.contains("OS Version: Version "), "{detail}");
        cx.simulate_prompt_answer("Copy debug info to clipboard");
        cx.run_until_parked();
        assert_eq!(
            cx.read_from_clipboard().and_then(|item| item.text()),
            Some(detail)
        );
        send("IDM_CMDLINEARGUMENTS", cx);
        let (message, detail) = cx.pending_prompt().expect("Command Line Arguments");
        assert_eq!(message, "Command Line Arguments");
        assert_eq!(detail, npp_core::about::COMMAND_LINE_HELP);
        cx.simulate_prompt_answer("OK");
    }

    /// Each link opens Notepad++'s page, recorded by GPUI's test platform instead of a browser.
    #[gpui::test]
    async fn each_link_opens_its_page(cx: &mut gpui::TestAppContext) {
        let (window, workspace) = window_with_files(cx, &[]).await;
        let cases = [
            ("IDM_HOMESWEETHOME", "https://notepad-plus-plus.org/"),
            (
                "IDM_PROJECTPAGE",
                "https://github.com/notepad-plus-plus/notepad-plus-plus/",
            ),
            ("IDM_ONLINEDOCUMENT", "https://npp-user-manual.org/"),
            ("IDM_FORUM", "https://community.notepad-plus-plus.org/"),
            (
                "IDM_LANG_UDLCOLLECTION_PROJECT_SITE",
                "https://github.com/notepad-plus-plus/userDefinedLanguages",
            ),
        ];
        let links = super::STAYS_IN
            .iter()
            .chain(super::REACHES_OUT)
            .filter(|name| super::url(name).is_some());
        assert_eq!(cases.len(), links.count());
        for (name, url) in cases {
            window
                .update(cx, |_, window, cx| {
                    workspace.update(cx, |workspace, cx| {
                        crate::commands::run(name, workspace, window, cx)
                            .expect(name)
                            .detach();
                    })
                })
                .expect("window");
            assert_eq!(cx.opened_url().as_deref(), Some(url), "{name}");
        }
    }
}
