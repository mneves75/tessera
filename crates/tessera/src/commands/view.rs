//! Tessera's handlers for the View menu commands no Zed action performs
//! (docs/specs/command-wave/map.md, SMALL rows). Each cites its `NppCommands.cpp` line at v8.9.9.

use gpui::{Context, Window};
use workspace::Workspace;

/// The `IDM_*` names this module performs.
pub(crate) const COMMANDS: &[&str] =
    &["IDM_VIEW_FUNC_LIST", "IDM_VIEW_DOCLIST", "IDM_VIEW_DOC_MAP"];

pub(crate) fn run(
    name: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    use crate::panels::{document_list::DocumentListPanel, function_list::FunctionListPanel};
    // Each shows its panel when hidden and hides it when shown.
    match name {
        // NppCommands.cpp:1288-1303
        "IDM_VIEW_FUNC_LIST" => crate::panels::toggle::<FunctionListPanel>(workspace, window, cx),
        // NppCommands.cpp:1146-1166
        "IDM_VIEW_DOCLIST" => crate::panels::toggle::<DocumentListPanel>(workspace, window, cx),
        // NppCommands.cpp:1249-1269
        "IDM_VIEW_DOC_MAP" => crate::panels::document_map::toggle(cx),
        _ => {}
    }
}
