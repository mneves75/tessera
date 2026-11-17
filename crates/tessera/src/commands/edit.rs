//! Tessera's handlers for the Edit menu commands no Zed action performs
//! (docs/specs/command-wave/map.md, SMALL rows). Each cites its `NppCommands.cpp` line at v8.9.9.

use editor::Editor;
use gpui::{Context, Window};
use workspace::Workspace;

use crate::autocomplete;

/// The `IDM_*` names this module performs.
pub(crate) const COMMANDS: &[&str] = &[
    "IDM_EDIT_AUTOCOMPLETE",
    "IDM_EDIT_FUNCCALLTIP",
    "IDM_EDIT_FUNCCALLTIP_PREVIOUS",
    "IDM_EDIT_FUNCCALLTIP_NEXT",
];

/// Edit > Auto-Completion (`NppCommands.cpp:3874-3896`), on the active editor.
pub(crate) fn run(
    name: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let Some(editor) = workspace.active_item_as::<Editor>(cx) else {
        return;
    };
    editor.update(cx, |editor, cx| match name {
        "IDM_EDIT_AUTOCOMPLETE" => autocomplete::function_completion(editor, window, cx),
        "IDM_EDIT_FUNCCALLTIP" => autocomplete::function_parameters_hint(editor, cx),
        "IDM_EDIT_FUNCCALLTIP_PREVIOUS" => autocomplete::other_overload(editor, false, cx),
        "IDM_EDIT_FUNCCALLTIP_NEXT" => autocomplete::other_overload(editor, true, cx),
        _ => {}
    });
}
