//! Tessera's handlers for the Edit menu commands no Zed action performs
//! (docs/specs/command-wave/map.md, SMALL rows). Each cites its `NppCommands.cpp` line at v8.9.9.

use gpui::{Context, Window};
use workspace::Workspace;

/// The `IDM_*` names this module performs.
pub(crate) const COMMANDS: &[&str] = &["IDM_EDIT_CLIPBOARDHISTORY_PANEL"];

pub(crate) fn run(
    name: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    use crate::panels::clipboard_history::ClipboardHistoryPanel;
    // NppCommands.cpp:1113-1128
    if name == "IDM_EDIT_CLIPBOARDHISTORY_PANEL" {
        crate::panels::toggle::<ClipboardHistoryPanel>(workspace, window, cx);
    }
}
