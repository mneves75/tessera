//! Tessera's handlers for the Settings menu's commands no Zed action performs. Each cites its
//! `NppCommands.cpp` line at v8.9.9.

use gpui::{Context, Window};
use workspace::Workspace;

/// The `IDM_*` names this module performs that act only on the editor and its open documents
/// (ADR 0021; `tessera-cli run` performs them).
pub(crate) const STAYS_IN: &[&str] = &[];

/// The commands here whose handler reaches past the editor: the configuration files the dialogs save
/// (ADR 0021; `tessera-cli run` refuses them).
pub(crate) const REACHES_OUT: &[&str] = &["IDM_LANGSTYLE_CONFIG_DLG", "IDM_SETTING_PREFERENCE"];

pub(crate) fn run(
    name: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> super::Done {
    // `IDM_LANGSTYLE_CONFIG_DLG` (`NppCommands.cpp:3898-3912`): the Style Configurator.
    if name == "IDM_LANGSTYLE_CONFIG_DLG" {
        crate::configurator::StyleConfigurator::show(workspace, window, cx);
    }
    // `IDM_SETTING_PREFERENCE` (`NppCommands.cpp:3509-3519`): the Preferences dialog.
    if name == "IDM_SETTING_PREFERENCE" {
        crate::preferences_dialog::PreferencesDialog::show(workspace, window, cx);
    }
    super::done()
}
