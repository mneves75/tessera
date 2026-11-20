//! Tessera's handlers for the Settings menu's commands no Zed action performs, and Edit's Change
//! Search Engine..., which opens Preferences. Each cites its `NppCommands.cpp` line at v8.9.9.

use gpui::{Context, Window};
use workspace::Workspace;

use crate::preferences_dialog::PreferencesDialog;

/// The `IDM_*` names this module performs that act only on the editor and its open documents
/// (ADR 0021; `tessera-cli run` performs them).
pub(crate) const STAYS_IN: &[&str] = &[];

/// The commands here whose handler reaches past the editor: the configuration files the dialogs save,
/// contextMenu.xml opened from the settings folder (ADR 0021; `tessera-cli run` refuses them).
pub(crate) const REACHES_OUT: &[&str] = &[
    "IDM_LANGSTYLE_CONFIG_DLG",
    "IDM_SETTING_PREFERENCE",
    "IDM_EDIT_CHANGESEARCHENGINE",
    "IDM_SETTING_EDITCONTEXTMENU",
];

pub(crate) fn run(
    name: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> super::Done {
    match name {
        // `IDM_LANGSTYLE_CONFIG_DLG` (`NppCommands.cpp:3898-3912`): the Style Configurator.
        "IDM_LANGSTYLE_CONFIG_DLG" => {
            crate::configurator::StyleConfigurator::show(workspace, window, cx)
        }
        // `IDM_SETTING_PREFERENCE` (`NppCommands.cpp:3509-3519`): the Preferences dialog.
        "IDM_SETTING_PREFERENCE" => PreferencesDialog::show(workspace, window, cx),
        // `IDM_EDIT_CHANGESEARCHENGINE` (`NppCommands.cpp:888-893`): Preferences at its Search
        // Engine page.
        "IDM_EDIT_CHANGESEARCHENGINE" => {
            PreferencesDialog::show_page(workspace, Some("SearchEngine"), window, cx)
        }
        "IDM_SETTING_EDITCONTEXTMENU" => return edit_context_menu(workspace, window, cx),
        _ => {}
    }
    super::done()
}

/// `IDM_SETTING_EDITCONTEXTMENU` (`NppCommands.cpp:3521-3533`): Notepad++'s notice, then
/// `contextMenu.xml` from the settings folder opens in the editor (written first when missing,
/// as Notepad++ writes it at start-up).
fn edit_context_menu(
    _: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> super::Done {
    let (title, text) = crate::localization::message(
        cx,
        "ContextMenuXmlEditWarning",
        "Editing contextMenu",
        "Editing contextMenu.xml allows you to modify your Notepad++ popup context menu on edit \
         zone.\rYou have to restart your Notepad++ to take effect after modifying contextMenu.xml.",
        0,
        None,
    );
    let text = crate::menus::rename_app(&text.replace('\r', "\n"));
    let title = crate::menus::rename_app(&title);
    let answer = window.prompt(gpui::PromptLevel::Info, &title, Some(&text), &["OK"], cx);
    let Some(path) = crate::context_menu::path(cx) else {
        return super::done();
    };
    cx.spawn_in(window, async move |workspace, cx| {
        answer.await.ok();
        let opening = workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_abs_path(path, Default::default(), window, cx)
        })?;
        opening.await?;
        Ok(())
    })
}
