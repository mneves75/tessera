//! Tessera's handlers for the Search menu commands no Zed action performs
//! (docs/specs/command-wave/map.md, SMALL rows). Each cites its `NppCommands.cpp` line at v8.9.9.

use editor::Editor;
use gpui::{Context, Window};
use npp_core::search::Direction;
use workspace::Workspace;

/// The `IDM_*` names this module performs.
pub(crate) const COMMANDS: &[&str] = &[
    "IDM_SEARCH_VOLATILE_FINDNEXT",
    "IDM_SEARCH_VOLATILE_FINDPREV",
];

pub(crate) fn run(
    name: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let Some(editor) = workspace.active_item_as::<Editor>(cx) else {
        return;
    };
    match name {
        // NppCommands.cpp:1691-1712.
        "IDM_SEARCH_VOLATILE_FINDNEXT" => {
            crate::find::volatile(&editor, Direction::Down, window, cx);
        }
        "IDM_SEARCH_VOLATILE_FINDPREV" => {
            crate::find::volatile(&editor, Direction::Up, window, cx);
        }
        _ => {}
    }
}
