//! Tessera's handlers for the Settings menu's commands no Zed action performs. Each cites its
//! `NppCommands.cpp` line at v8.9.9.

use gpui::{Context, Window};
use workspace::Workspace;

/// The `IDM_*` names this module performs.
pub(crate) const COMMANDS: &[&str] = &["IDM_LANGSTYLE_CONFIG_DLG"];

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
    super::done()
}
