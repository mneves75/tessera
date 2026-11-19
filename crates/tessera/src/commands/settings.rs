//! Tessera's handlers for the Settings menu's commands no Zed action performs, and Edit's Change
//! Search Engine..., which opens Preferences. Each cites its `NppCommands.cpp` line at v8.9.9.

use gpui::{Context, Window};
use workspace::Workspace;

use crate::preferences_dialog::PreferencesDialog;

/// The `IDM_*` names this module performs.
pub(crate) const COMMANDS: &[&str] = &[
    "IDM_LANGSTYLE_CONFIG_DLG",
    "IDM_SETTING_PREFERENCE",
    "IDM_EDIT_CHANGESEARCHENGINE",
];

pub(crate) fn run(
    name: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> super::Done {
    match name {
        // `IDM_LANGSTYLE_CONFIG_DLG` (`NppCommands.cpp:3898-3912`): the Style Configurator.
        "IDM_LANGSTYLE_CONFIG_DLG" => {
            crate::configurator::StyleConfigurator::show(workspace, window, cx)
        }
        // `IDM_SETTING_PREFERENCE` (`NppCommands.cpp:3509-3519`): the Preferences dialog.
        "IDM_SETTING_PREFERENCE" => PreferencesDialog::show(workspace, window, cx),
        // `IDM_EDIT_CHANGESEARCHENGINE` (`NppCommands.cpp:888-893`): Preferences at its Search
        // Engine page.
        "IDM_EDIT_CHANGESEARCHENGINE" => {
            PreferencesDialog::show_page(workspace, Some("SearchEngine"), window, cx)
        }
        _ => {}
    }
    super::done()
}
