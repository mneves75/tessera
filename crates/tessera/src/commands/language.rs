//! Tessera's handlers for the Language menu's commands that set no language. Each cites its
//! `NppCommands.cpp` line at v8.9.9.

use gpui::{Context, Window};
use workspace::Workspace;

/// The `IDM_*` names this module performs that act only on the editor and its open documents
/// (ADR 0021; `tessera-cli run` performs them).
pub(crate) const STAYS_IN: &[&str] = &[];

/// The commands here whose handler reaches past the editor: Finder (the user-defined languages folder)
/// and the UDL dialog, which writes the settings folder and imports and exports files
/// (ADR 0021; `tessera-cli run` refuses them).
pub(crate) const REACHES_OUT: &[&str] = &["IDM_LANG_OPENUDLDIR", "IDM_LANG_USER_DLG"];

pub(crate) fn run(
    name: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> super::Done {
    // `IDM_LANG_USER_DLG` (`NppCommands.cpp:1990-2040`): the UDL dialog (UDL-DLG-1).
    if name == "IDM_LANG_USER_DLG" {
        crate::udl_dialog::open(workspace, window, cx);
    }
    // `IDM_LANG_OPENUDLDIR` (`NppCommands.cpp:4024-4029`): the UDL folder opens in the Finder,
    // as `ShellExecute(L"open")` opens it in Explorer (UDL-LOC-3).
    if name == "IDM_LANG_OPENUDLDIR" {
        let folder = crate::udls::folder_of(&cx.global::<crate::themes::Themes>().folder);
        cx.open_with_system(&folder);
    }
    super::done()
}
