//! Tessera's handlers for the Search menu commands no Zed action performs
//! (docs/specs/command-wave/map.md, SMALL rows). Each cites its `NppCommands.cpp` line at v8.9.9.

use editor::Editor;
use gpui::{Context, Window};
use npp_core::search::Direction;
use workspace::Workspace;

/// The `IDM_*` names this module performs.
pub(crate) const COMMANDS: &[&str] = &[
    "IDM_SEARCH_FIND",
    "IDM_SEARCH_FINDNEXT",
    "IDM_SEARCH_FINDPREV",
    "IDM_SEARCH_SETANDFINDNEXT",
    "IDM_SEARCH_SETANDFINDPREV",
    "IDM_SEARCH_VOLATILE_FINDNEXT",
    "IDM_SEARCH_VOLATILE_FINDPREV",
];

pub(crate) fn run(
    name: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let editor = workspace.active_item_as::<Editor>(cx);
    if name == "IDM_SEARCH_FIND" {
        // NppCommands.cpp:1556-1575.
        crate::find_window::open(editor, window, cx);
        return;
    }
    let Some(editor) = editor else {
        return;
    };
    match name {
        // NppCommands.cpp:1601-1634.
        "IDM_SEARCH_FINDNEXT" => {
            crate::find_window::find_next_from_menu(&editor, Direction::Down, window, cx);
        }
        "IDM_SEARCH_FINDPREV" => {
            crate::find_window::find_next_from_menu(&editor, Direction::Up, window, cx);
        }
        // NppCommands.cpp:1636-1670.
        "IDM_SEARCH_SETANDFINDNEXT" => {
            crate::find_window::set_and_find(&editor, Direction::Down, window, cx);
        }
        "IDM_SEARCH_SETANDFINDPREV" => {
            crate::find_window::set_and_find(&editor, Direction::Up, window, cx);
        }
        // NppCommands.cpp:1691-1712.
        "IDM_SEARCH_VOLATILE_FINDNEXT" => {
            crate::find_window::volatile(&editor, Direction::Down, window, cx);
        }
        "IDM_SEARCH_VOLATILE_FINDPREV" => {
            crate::find_window::volatile(&editor, Direction::Up, window, cx);
        }
        _ => {}
    }
}
