//! Tessera's handlers for the File menu commands no Zed action performs
//! (docs/specs/command-wave/map.md, SMALL rows). Each cites its `NppCommands.cpp` line at v8.9.9.

use gpui::{Context, Window};
use workspace::Workspace;

/// The `IDM_*` names this module performs.
pub(crate) const COMMANDS: &[&str] = &["IDM_FILE_OPENFOLDERASWORKSPACE"];

pub(crate) fn run(
    name: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let _ = workspace;
    // NppCommands.cpp:325-359
    if name == "IDM_FILE_OPENFOLDERASWORKSPACE" {
        crate::panels::folder_workspace::open_folder(window, cx);
    }
}
