//! Notepad++'s docked panels (docs/spec/07-panels.md), each a Zed dock `Panel`.

use std::path::PathBuf;

use gpui::{Context, Window};
use workspace::{Workspace, dock::Panel};

pub mod char_panel;
pub mod clipboard_history;
pub mod document_list;
pub mod document_map;
pub mod folder_workspace;
pub mod function_list;
pub mod project;

pub fn register(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    // Once per workspace: a second registration would add each panel twice, which Zed's dock
    // refuses (two panels with one activation priority). Tests that build two app states run
    // two `observe_new` hooks on the same workspace.
    if workspace
        .panel::<function_list::FunctionListPanel>(cx)
        .is_some()
    {
        return;
    }
    function_list::register(workspace, window, cx);
    document_list::register(workspace, window, cx);
    project::register(workspace, window, cx);
    folder_workspace::register(workspace, window, cx);
    clipboard_history::register(workspace, window, cx);
    char_panel::register(workspace, window, cx);
}

/// A panel command shows its panel when it is hidden and hides it when it is shown, as
/// Notepad++'s View commands do (e.g. `IDM_VIEW_FUNC_LIST`, `NppCommands.cpp:1288-1303`).
pub(crate) fn toggle<T: Panel>(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    if is_shown::<T>(workspace, cx) {
        workspace.close_panel::<T>(window, cx);
    } else {
        workspace.open_panel::<T>(window, cx);
    }
}

pub(crate) fn is_shown<T: Panel>(workspace: &Workspace, cx: &gpui::App) -> bool {
    let Some(panel) = workspace.panel::<T>(cx) else {
        return false;
    };
    workspace.all_docks().iter().any(|dock| {
        let dock = dock.read(cx);
        dock.is_open()
            && dock
                .visible_panel()
                .is_some_and(|visible| visible.panel_id() == panel.entity_id())
    })
}

/// The folder that holds Notepad++'s file tree (01-architecture, "Settings location"): the parent
/// of Zed's data folder, `~/Library/Application Support/Tessera/` (or the parent of
/// `TESSERA_DATA_DIR`).
pub(crate) fn settings_root() -> Option<PathBuf> {
    paths::data_dir().parent().map(PathBuf::from)
}

/// The menu command named `name`, for the panels' tests.
#[cfg(test)]
pub(crate) fn command(name: &str) -> npp_core::menu::CommandId {
    use npp_core::menu::{CommandId, MAIN_MENU, MenuEntry};
    fn find(entries: &'static [MenuEntry], name: &str) -> Option<CommandId> {
        entries.iter().find_map(|entry| match entry {
            MenuEntry::Popup(_, items) => find(items, name),
            MenuEntry::Item(_, id) if id.name == name => Some(*id),
            _ => None,
        })
    }
    find(MAIN_MENU, name).expect("a menu command")
}
