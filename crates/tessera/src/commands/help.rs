//! Tessera's handlers for the `?` menu commands no Zed action performs and the Language menu's
//! web link (docs/specs/command-wave/map.md, SMALL rows). Each cites its `NppCommands.cpp` line at
//! v8.9.9.

use gpui::{Context, Window};
use workspace::Workspace;

/// The `IDM_*` names this module performs.
pub(crate) const COMMANDS: &[&str] = &[
    "IDM_HOMESWEETHOME",
    "IDM_PROJECTPAGE",
    "IDM_ONLINEDOCUMENT",
    "IDM_FORUM",
    "IDM_LANG_UDLCOLLECTION_PROJECT_SITE",
];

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

pub(crate) fn run(name: &str, _: &mut Workspace, _: &mut Window, cx: &mut Context<Workspace>) {
    if let Some(url) = url(name) {
        cx.open_url(url);
    }
}

#[cfg(test)]
mod tests {
    use super::super::file::tests::window_with_files;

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
        assert_eq!(cases.len(), super::COMMANDS.len());
        for (name, url) in cases {
            window
                .update(cx, |_, window, cx| {
                    workspace.update(cx, |workspace, cx| {
                        assert!(crate::commands::run(name, workspace, window, cx));
                    })
                })
                .expect("window");
            assert_eq!(cx.opened_url().as_deref(), Some(url), "{name}");
        }
    }
}
