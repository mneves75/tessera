//! Tessera's handlers for the View menu commands no Zed action performs
//! (docs/specs/command-wave/map.md, SMALL rows). Each cites its `NppCommands.cpp` line at v8.9.9.

use gpui::{Context, Window};
use workspace::Workspace;

/// The `IDM_*` names this module performs.
pub(crate) const COMMANDS: &[&str] = &["IDM_VIEW_FUNC_LIST"];

pub(crate) fn run(
    name: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    // NppCommands.cpp:1288-1303: shows the panel when hidden, hides it when shown.
    if name == "IDM_VIEW_FUNC_LIST" {
        crate::panels::toggle::<crate::panels::function_list::FunctionListPanel>(
            workspace, window, cx,
        );
    }
}
