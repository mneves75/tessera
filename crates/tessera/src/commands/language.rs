//! Tessera's handlers for the Language menu's commands that set no language. Each cites its
//! `NppCommands.cpp` line at v8.9.9.

use gpui::{Context, Window};
use workspace::Workspace;

/// The `IDM_*` names this module performs.
pub(crate) const COMMANDS: &[&str] = &["IDM_LANG_OPENUDLDIR"];

pub(crate) fn run(
    name: &str,
    _: &mut Workspace,
    _: &mut Window,
    cx: &mut Context<Workspace>,
) -> super::Done {
    // `IDM_LANG_OPENUDLDIR` (`NppCommands.cpp:4024-4029`): the UDL folder opens in the Finder,
    // as `ShellExecute(L"open")` opens it in Explorer (UDL-LOC-3).
    if name == "IDM_LANG_OPENUDLDIR" {
        let folder = crate::udls::folder_of(&cx.global::<crate::themes::Themes>().folder);
        cx.open_with_system(&folder);
    }
    super::done()
}
