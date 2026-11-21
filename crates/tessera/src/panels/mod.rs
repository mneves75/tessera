//! Notepad++'s docked panels (docs/spec/07-panels.md), each a Zed dock `Panel`.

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

/// A panel that opens again at launch when it was open at the last exit (DockingManager's
/// `PluginDlg`, by its command): its command, whether it shows, and how it is shown.
struct Docked {
    id: i32,
    shown: fn(&Workspace, &gpui::App) -> bool,
    show: fn(&mut Workspace, &mut Window, &mut Context<Workspace>),
}

fn docked<T: Panel>(id: i32) -> Docked {
    Docked {
        id,
        shown: is_shown::<T>,
        show: |workspace, window, cx| workspace.open_panel::<T>(window, cx),
    }
}

/// Every panel but Folder as Workspace, whose launch is its own (FAW-CONFIG-2).
fn docked_panels() -> [Docked; 8] {
    [
        docked::<function_list::FunctionListPanel>(44084),
        docked::<document_list::DocumentListPanel>(44070),
        docked::<clipboard_history::ClipboardHistoryPanel>(42052),
        docked::<char_panel::CharacterPanel>(42051),
        docked::<project::ProjectPanel<1>>(44081),
        docked::<project::ProjectPanel<2>>(44082),
        docked::<project::ProjectPanel<3>>(44083),
        Docked {
            id: 44080,
            shown: |_, cx| document_map::is_shown(cx),
            show: |_, _, cx| document_map::toggle(cx),
        },
    ]
}

fn front_window(cx: &gpui::App) -> Option<gpui::WindowHandle<workspace::MultiWorkspace>> {
    cx.active_window()
        .and_then(|window| window.downcast::<workspace::MultiWorkspace>())
        .or_else(|| {
            cx.windows()
                .into_iter()
                .find_map(|window| window.downcast::<workspace::MultiWorkspace>())
        })
}

/// At launch, after the session (`Notepad_plus_Window.cpp:311-318`; `Notepad_plus.cpp:897-933`):
/// each panel open at the last exit opens again in the front window; under `-nosession` only
/// when Preferences' "Panel state and -nosession" keeps it (`multiInst`,
/// `npp_core::formats::session::panel_reopens`; PANEL-KEEP-1).
pub(crate) fn reopen_at_launch(cx: &mut gpui::App) {
    let Some(config) = cx
        .try_global::<crate::preferences::Preferences>()
        .map(|preferences| &preferences.config)
    else {
        return;
    };
    let no_session = crate::lifecycle::no_session(cx);
    let reopened: Vec<Docked> = docked_panels()
        .into_iter()
        .filter(|panel| {
            npp_core::formats::session::panel_reopens(
                panel.id,
                config.internal_panel_shown(panel.id),
                no_session,
                |attr| config.value("multiInst", Some(attr)) == Some("yes"),
            )
        })
        .collect();
    let Some(window) = front_window(cx).filter(|_| !reopened.is_empty()) else {
        return;
    };
    let shown = window.update(cx, |multi, window, cx| {
        multi.workspace().update(cx, |workspace, cx| {
            for panel in &reopened {
                if !(panel.shown)(workspace, cx) {
                    (panel.show)(workspace, window, cx);
                }
            }
        })
    });
    if let Err(error) = shown {
        log::error!("reopening the panels: {error:#}");
    }
}

/// At quit (`saveDockingParams`, `Notepad_plus.cpp:1061-1150`): whether each panel is open in the
/// front window goes to its DockingManager `PluginDlg`, written with config.xml through the
/// settings door. `-nosession` leaves DockingManager as read (`Parameters.cpp:8295-8298`).
pub(crate) fn before_quit(cx: &mut gpui::App) {
    if crate::lifecycle::no_session(cx) || !cx.has_global::<crate::preferences::Preferences>() {
        return;
    }
    let Some(window) = front_window(cx) else {
        return;
    };
    let Ok(multi) = window.read(cx) else {
        return;
    };
    let workspace = multi.workspace().read(cx);
    let shown: Vec<(i32, bool)> = docked_panels()
        .iter()
        .map(|panel| (panel.id, (panel.shown)(workspace, cx)))
        .collect();
    let config = &mut cx.global_mut::<crate::preferences::Preferences>().config;
    for (id, shown) in shown {
        config.set_internal_panel_shown(id, shown);
    }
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

/// The menu command named `name`.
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

#[cfg(test)]
mod launch_tests {
    use gpui::{Entity, TestAppContext};
    use workspace::{MultiWorkspace, Workspace};

    use super::document_list::DocumentListPanel;

    fn shown(workspace: &Entity<Workspace>, cx: &mut TestAppContext) -> (bool, bool) {
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, cx| {
            (
                super::is_shown::<DocumentListPanel>(workspace, cx),
                super::document_map::is_shown(cx),
            )
        })
    }

    fn config(cx: &mut TestAppContext, edit: impl FnOnce(&mut npp_core::formats::config::Config)) {
        cx.update(|cx| edit(&mut cx.global_mut::<crate::preferences::Preferences>().config));
    }

    fn recorded(id: i32, cx: &mut TestAppContext) -> bool {
        cx.update(|cx| {
            cx.global::<crate::preferences::Preferences>()
                .config
                .internal_panel_shown(id)
        })
    }

    /// Notepad_plus.cpp:897-933, 1061-1150; Parameters.cpp:6948-6961, 8295-8298: a panel open at
    /// the last exit opens again at launch; under `-nosession` only when "Panel state and
    /// -nosession" keeps it; quit records each panel, except under `-nosession`.
    #[gpui::test]
    async fn panels_open_at_the_last_exit_reopen_at_launch(cx: &mut TestAppContext) {
        let folder = tempfile::tempdir().expect("folder");
        let file = folder
            .path()
            .canonicalize()
            .expect("canonical")
            .join("a.txt");
        std::fs::write(&file, "a\n").expect("seed");
        let settings = tempfile::tempdir().expect("settings");
        let settings_dir = settings.path().canonicalize().expect("canonical");
        cx.update(|cx| crate::lifecycle::init(settings_dir, false, cx));
        let app_state = crate::tests::real_app_state(cx);
        cx.update(|cx| crate::open_in_new_window(vec![file], app_state, cx))
            .await
            .expect("window");
        let window = cx
            .update(|cx| cx.windows()[0].downcast::<MultiWorkspace>())
            .expect("a workspace window");
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("window");
        assert_eq!(shown(&workspace, cx), (false, false));

        config(cx, |config| {
            config.set_internal_panel_shown(44070, true);
            config.set_internal_panel_shown(44080, true);
        });
        cx.update(super::reopen_at_launch);
        assert_eq!(shown(&workspace, cx), (true, true), "open at the last exit");

        let close = |cx: &mut TestAppContext| {
            window
                .update(cx, |_, window, cx| {
                    workspace.update(cx, |workspace, cx| {
                        workspace.close_panel::<DocumentListPanel>(window, cx)
                    });
                    super::document_map::toggle(cx);
                })
                .expect("window");
        };
        close(cx);
        assert_eq!(shown(&workspace, cx), (false, false));
        cx.update(|cx| crate::lifecycle::set_no_session(true, cx));
        cx.update(super::reopen_at_launch);
        assert_eq!(
            shown(&workspace, cx),
            (false, false),
            "-nosession keeps none"
        );
        config(cx, |config| {
            config.set("multiInst", Some("documentList"), "yes");
        });
        cx.update(super::reopen_at_launch);
        assert_eq!(
            shown(&workspace, cx),
            (true, false),
            "-nosession keeps the list"
        );

        cx.update(super::before_quit);
        assert!(
            recorded(44070, cx) && recorded(44080, cx),
            "-nosession records nothing"
        );
        cx.update(|cx| crate::lifecycle::set_no_session(false, cx));
        cx.update(super::before_quit);
        assert!(recorded(44070, cx), "the list is open at quit");
        assert!(!recorded(44080, cx), "the map is closed at quit");
    }

    /// The front window's workspace after `open_in_new_window(paths)`.
    async fn new_window(
        paths: Vec<std::path::PathBuf>,
        app_state: std::sync::Arc<workspace::AppState>,
        cx: &mut TestAppContext,
    ) -> Entity<Workspace> {
        let before = cx.update(|cx| cx.windows().len());
        cx.update(|cx| crate::open_in_new_window(paths, app_state, cx))
            .await
            .expect("window");
        cx.run_until_parked();
        let window = cx
            .update(|cx| cx.windows()[before].downcast::<MultiWorkspace>())
            .expect("a workspace window");
        window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("window")
    }

    /// PANEL-KEEP-1: which panels a window shows comes from config.xml's DockingManager alone
    /// (`Notepad_plus.cpp:897-933`). Zed's dock state, which its quit serializes for an empty
    /// workspace (`default_dock_state`) and for one with files, is not restored into a new
    /// window, empty or on the same file.
    #[gpui::test]
    async fn a_new_window_does_not_take_zeds_saved_docks(cx: &mut TestAppContext) {
        let folder = tempfile::tempdir().expect("folder");
        let file = folder
            .path()
            .canonicalize()
            .expect("canonical")
            .join("a.txt");
        std::fs::write(&file, "a\n").expect("seed");
        let app_state = crate::tests::real_app_state(cx);
        for paths in [vec![], vec![file.clone()]] {
            let workspace = new_window(paths.clone(), app_state.clone(), cx).await;
            let window = cx
                .update(|cx| cx.windows().last().copied())
                .expect("window");
            window
                .update(cx, |_, window, cx| {
                    workspace.update(cx, |workspace, cx| {
                        workspace.open_panel::<DocumentListPanel>(window, cx)
                    })
                })
                .expect("window");
            assert_eq!(shown(&workspace, cx).0, true);
            let quitting = cx.update(crate::lifecycle::quit);
            cx.run_until_parked();
            assert!(quitting.await, "nothing to ask");

            let next = new_window(paths, app_state.clone(), cx).await;
            assert_eq!(
                shown(&next, cx).0,
                false,
                "config.xml records no open panel"
            );
        }
    }
}
