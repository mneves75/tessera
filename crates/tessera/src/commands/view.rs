//! Tessera's handlers for the View menu commands no Zed action performs
//! (docs/specs/command-wave/map.md, SMALL rows). Each cites its `NppCommands.cpp` line at v8.9.9.

use gpui::{Context, Window};
use workspace::Workspace;

/// The `IDM_*` names this module performs.
pub(crate) const COMMANDS: &[&str] = &[
    "IDM_VIEW_FUNC_LIST",
    "IDM_VIEW_DOCLIST",
    "IDM_VIEW_DOC_MAP",
    "IDM_VIEW_FILEBROWSER",
    "IDM_VIEW_PROJECT_PANEL_1",
    "IDM_VIEW_PROJECT_PANEL_2",
    "IDM_VIEW_PROJECT_PANEL_3",
];

pub(crate) fn run(
    name: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    use crate::panels::{
        document_list::DocumentListPanel, folder_workspace::FolderPanel,
        function_list::FunctionListPanel, project::ProjectPanel,
    };
    // Each shows its panel when hidden and hides it when shown.
    match name {
        // NppCommands.cpp:1288-1303
        "IDM_VIEW_FUNC_LIST" => crate::panels::toggle::<FunctionListPanel>(workspace, window, cx),
        // NppCommands.cpp:1146-1166
        "IDM_VIEW_DOCLIST" => crate::panels::toggle::<DocumentListPanel>(workspace, window, cx),
        // NppCommands.cpp:1249-1269
        "IDM_VIEW_DOC_MAP" => crate::panels::document_map::toggle(cx),
        // NppCommands.cpp:1211-1247
        "IDM_VIEW_FILEBROWSER" => crate::panels::toggle::<FolderPanel>(workspace, window, cx),
        // NppCommands.cpp:1168-1198
        "IDM_VIEW_PROJECT_PANEL_1" => {
            crate::panels::toggle::<ProjectPanel<1>>(workspace, window, cx)
        }
        "IDM_VIEW_PROJECT_PANEL_2" => {
            crate::panels::toggle::<ProjectPanel<2>>(workspace, window, cx)
        }
        "IDM_VIEW_PROJECT_PANEL_3" => {
            crate::panels::toggle::<ProjectPanel<3>>(workspace, window, cx)
        }
        _ => {}
    }
}
