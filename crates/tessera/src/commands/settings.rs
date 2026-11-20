//! Tessera's handlers for the Settings menu's commands no Zed action performs. Each cites its
//! `NppCommands.cpp` line at v8.9.9.

use gpui::{Context, Window};
use workspace::Workspace;

/// The `IDM_*` names this module performs that act only on the editor and its open documents
/// (ADR 0021; `tessera-cli run` performs them).
pub(crate) const STAYS_IN: &[&str] = &[];

/// The commands here whose handler reaches past the editor: the configuration files the dialogs save
/// (ADR 0021; `tessera-cli run` refuses them).
pub(crate) const REACHES_OUT: &[&str] = &[
    "IDM_LANGSTYLE_CONFIG_DLG",
    "IDM_SETTING_PREFERENCE",
    "IDM_SETTING_SHORTCUT_MAPPER",
];

pub(crate) fn run(
    name: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> super::Done {
    // `IDM_LANGSTYLE_CONFIG_DLG` (`NppCommands.cpp:3898-3912`): the Style Configurator.
    if name == "IDM_LANGSTYLE_CONFIG_DLG" {
        crate::configurator::StyleConfigurator::show(workspace, window, cx);
    }
    // `IDM_SETTING_PREFERENCE` (`NppCommands.cpp:3509-3519`): the Preferences dialog.
    if name == "IDM_SETTING_PREFERENCE" {
        crate::preferences_dialog::PreferencesDialog::show(workspace, window, cx);
    }
    // `IDM_SETTING_SHORTCUT_MAPPER` (`NppCommands.cpp:3498-3508`): the Shortcut Mapper, on its
    // Main menu tab.
    if name == "IDM_SETTING_SHORTCUT_MAPPER" {
        crate::shortcut_mapper::ShortcutMapper::show(
            npp_core::keys::Tab::MainMenu,
            None,
            workspace,
            window,
            cx,
        );
    }
    super::done()
}

#[cfg(test)]
mod tests {
    use gpui::{Entity, VisualTestContext};
    use npp_core::keys::Tab;
    use workspace::Workspace;

    use crate::commands::edit::tests::{editor_window, send};
    use crate::shortcut_mapper::{ShortcutDialog, ShortcutMapper};

    fn mapper(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Entity<ShortcutMapper> {
        workspace
            .read_with(cx, |workspace, cx| {
                workspace.active_modal::<ShortcutMapper>(cx)
            })
            .expect("the Shortcut Mapper is open")
    }

    fn shortcut_dialog(
        workspace: &Entity<Workspace>,
        cx: &mut VisualTestContext,
    ) -> Entity<ShortcutDialog> {
        workspace
            .read_with(cx, |workspace, cx| {
                workspace.active_modal::<ShortcutDialog>(cx)
            })
            .expect("the Shortcut dialog is open")
    }

    fn file_text(cx: &mut VisualTestContext) -> String {
        let path = cx.update(|_, cx| {
            cx.global::<crate::themes::Themes>()
                .folder
                .join(crate::user_shortcuts::SHORTCUTS)
        });
        std::fs::read_to_string(path).expect("shortcuts.xml")
    }

    /// The commands bound to `keystroke` (GPUI's text, as `alt-cmd-shift-n`).
    fn bound_to(keystroke: &str, cx: &mut VisualTestContext) -> Vec<String> {
        cx.update(|_, cx| {
            let keymap = cx.key_bindings();
            let keymap = keymap.borrow();
            keymap
                .bindings()
                .filter(|binding| {
                    binding.keystrokes().len() == 1
                        && binding.keystrokes()[0]
                            .inner()
                            .unparse(gpui::OperatingSystem::Mac)
                            == keystroke
                })
                .filter_map(|binding| {
                    binding
                        .action()
                        .as_any()
                        .downcast_ref::<crate::menus::NppCommand>()
                        .map(|command| command.id.name.to_string())
                })
                .collect()
        })
    }

    fn row(name: &str) -> usize {
        npp_core::shortcuts::DEFAULT_SHORTCUTS
            .iter()
            .position(|row| row.command.name == name)
            .expect("a default row")
    }

    /// Modify from the Shortcut Mapper writes `shortcuts.xml` through the settings door and
    /// rebinds the key (`ShortcutMapper.cpp:945-985`, `Accelerator::updateShortcuts`); the five
    /// tabs list their rows and the filter keeps the rows matching every word.
    #[gpui::test]
    async fn modify_writes_file_and_rebinds(cx: &mut gpui::TestAppContext) {
        let (window, workspace, _) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        cx.update(|_, cx| {
            crate::user_shortcuts::set_key(&[3; 32], cx);
            crate::keymap::load(cx);
        });
        send("IDM_SETTING_SHORTCUT_MAPPER", &workspace, cx);
        let dialog = mapper(&workspace, cx);
        let count = |tab, dialog: &Entity<ShortcutMapper>, cx: &mut VisualTestContext| {
            dialog.update(cx, |dialog, cx| {
                dialog.set_tab(tab, cx);
                dialog.visible(cx).len()
            })
        };
        let shipped = npp_core::formats::shortcuts::ShortcutsFile::shipped().shortcuts;
        assert_eq!(
            count(Tab::MainMenu, &dialog, cx),
            npp_core::shortcuts::DEFAULT_SHORTCUTS.len()
        );
        assert_eq!(count(Tab::Macros, &dialog, cx), shipped.macros.len());
        assert_eq!(
            count(Tab::RunCommands, &dialog, cx),
            shipped.user_commands.len()
        );
        assert_eq!(count(Tab::PluginCommands, &dialog, cx), 0);
        assert_eq!(
            count(Tab::ScintillaCommands, &dialog, cx),
            npp_core::shortcuts::SCINTILLA_COMMANDS.len()
        );
        dialog.update_in(cx, |dialog, window, cx| {
            dialog.set_tab(Tab::MainMenu, cx);
            dialog.set_filter("new ctrl+n", window, cx);
        });
        cx.run_until_parked();
        let visible = dialog.read_with(cx, |dialog, cx| dialog.visible(cx));
        assert!(
            visible.contains(&("New".to_string(), "Ctrl+N".to_string())),
            "{visible:?}"
        );
        assert!(visible.iter().all(|(name, keys)| {
            name.to_lowercase().contains("new") && keys.to_lowercase().contains("ctrl+n")
        }));

        assert_eq!(bound_to("cmd-n", cx), ["IDM_FILE_NEW"]);
        let new = row("IDM_FILE_NEW");
        dialog.update_in(cx, |dialog, window, cx| {
            dialog.select(new, cx);
            dialog.modify(window, cx);
        });
        cx.run_until_parked();
        let shortcut = shortcut_dialog(&workspace, cx);
        shortcut.update_in(cx, |shortcut, window, cx| {
            shortcut.set_fields(None, "Ctrl+Alt+Shift+N", window, cx)
        });
        cx.run_until_parked();
        shortcut.update_in(cx, |shortcut, window, cx| {
            shortcut.confirm(&menu::Confirm, window, cx)
        });
        cx.run_until_parked();
        assert!(
            file_text(cx)
                .contains(r#"<Shortcut id="41001" Ctrl="yes" Alt="yes" Shift="yes" Key="78" />"#),
            "{}",
            file_text(cx)
        );
        assert_eq!(bound_to("alt-cmd-shift-n", cx), ["IDM_FILE_NEW"]);
        assert!(bound_to("cmd-n", cx).is_empty(), "the old key is free");
        // The Mapper is back on the row it modified.
        let dialog = mapper(&workspace, cx);

        // Clear leaves the row without a key.
        dialog.update_in(cx, |dialog, window, cx| {
            dialog.select(new, cx);
            dialog.clear(window, cx);
        });
        cx.run_until_parked();
        assert!(
            file_text(cx)
                .contains(r#"<Shortcut id="41001" Ctrl="no" Alt="no" Shift="no" Key="0" />"#)
        );
        assert!(bound_to("alt-cmd-shift-n", cx).is_empty());

        // Delete asks first, then removes the macro.
        dialog.update_in(cx, |dialog, window, cx| {
            dialog.set_tab(Tab::Macros, cx);
            dialog.select(0, cx);
            dialog.delete(window, cx);
        });
        cx.run_until_parked();
        let (question, _) = cx.pending_prompt().expect("the question");
        assert_eq!(question, "Are you sure?");
        cx.simulate_prompt_answer("OK");
        cx.run_until_parked();
        let macros = cx.update(|_, cx| crate::user_shortcuts::shortcuts(cx).macros.len());
        assert_eq!(macros, shipped.macros.len() - 1);
        assert!(!file_text(cx).contains(&shipped.macros[0].name));
    }

    /// A key another row has is reported in the dialog and the Mapper, and bound to one command
    /// only (`findKeyConflicts`, `ShortcutMapper.h:103-109`; CMD-MAC-1 step 5); a chord that hides
    /// a base editing key is reported too (CMD-KEY-2).
    #[gpui::test]
    async fn conflict_shown_not_bound(cx: &mut gpui::TestAppContext) {
        let (window, workspace, _) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        cx.update(|_, cx| crate::user_shortcuts::set_key(&[3; 32], cx));
        send("IDM_SETTING_SHORTCUT_MAPPER", &workspace, cx);
        let open = row("IDM_FILE_OPEN");
        mapper(&workspace, cx).update_in(cx, |dialog, window, cx| {
            dialog.select(open, cx);
            dialog.modify(window, cx);
        });
        cx.run_until_parked();
        let shortcut = shortcut_dialog(&workspace, cx);
        shortcut.update_in(cx, |shortcut, window, cx| {
            shortcut.set_fields(None, "Ctrl+S", window, cx)
        });
        cx.run_until_parked();
        let shown = shortcut.read_with(cx, |shortcut, _| shortcut.shown_conflicts().to_vec());
        assert!(
            shown
                .iter()
                .any(|line| line.starts_with("Main menu  |") && line.contains("Save  ( Ctrl+S )")),
            "{shown:?}"
        );
        shortcut.update_in(cx, |shortcut, window, cx| {
            shortcut.set_fields(None, "Ctrl+Left", window, cx)
        });
        cx.run_until_parked();
        let shown = shortcut.read_with(cx, |shortcut, _| shortcut.shown_conflicts().to_vec());
        assert!(
            shown
                .iter()
                .any(|line| line.contains("hides the editing key editor::MoveToBeginningOfLine")),
            "{shown:?}"
        );
        shortcut.update_in(cx, |shortcut, window, cx| {
            shortcut.set_fields(None, "Ctrl+S", window, cx);
        });
        cx.run_until_parked();
        shortcut.update_in(cx, |shortcut, window, cx| {
            shortcut.confirm(&menu::Confirm, window, cx)
        });
        cx.run_until_parked();
        // One command keeps ⌘S; the Mapper's info names the other row.
        assert_eq!(bound_to("cmd-s", cx).len(), 1);
        let info = mapper(&workspace, cx).update(cx, |dialog, cx| {
            dialog.select(row("IDM_FILE_SAVE"), cx);
            dialog.info_text(cx)
        });
        assert!(info.contains("Open...  ( Ctrl+S )"), "{info}");
        // A letter alone is refused, as `Shortcut::isValid` refuses it.
        mapper(&workspace, cx).update_in(cx, |dialog, window, cx| {
            dialog.select(open, cx);
            dialog.modify(window, cx);
        });
        cx.run_until_parked();
        let shortcut = shortcut_dialog(&workspace, cx);
        shortcut.update_in(cx, |shortcut, window, cx| {
            shortcut.set_fields(None, "Shift+Q", window, cx);
            shortcut.confirm(&menu::Confirm, window, cx);
        });
        cx.run_until_parked();
        assert!(
            shortcut_dialog(&workspace, cx) == shortcut,
            "the dialog stays open"
        );
    }

    /// A `shortcuts.xml` changed outside Tessera is never signed by a Tessera write: the Shortcut
    /// Mapper refuses the change and shows Notepad++'s warning, so only Validate, the user's
    /// review, trusts content Tessera did not write (SHORT-TRUST-1).
    #[gpui::test]
    async fn untrusted_file_is_not_signed_by_a_change(cx: &mut gpui::TestAppContext) {
        use crate::user_shortcuts::Trust;
        let (window, workspace, _) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        cx.update(|_, cx| {
            crate::user_shortcuts::set_key(&[3; 32], cx);
            crate::keymap::load(cx);
        });
        let path = cx.update(|_, cx| {
            cx.global::<crate::themes::Themes>()
                .folder
                .join(crate::user_shortcuts::SHORTCUTS)
        });
        let tampered = npp_core::formats::shortcuts::SHIPPED_FILE.replace(
            "<UserDefinedCommands>",
            "<UserDefinedCommands>\r\n        <Command name=\"Planted\" Ctrl=\"no\" Alt=\"no\" Shift=\"no\" Key=\"0\">/usr/bin/true</Command>",
        );
        std::fs::write(&path, &tampered).expect("write");
        // The next launch reads it.
        cx.update(|_, cx| crate::user_shortcuts::init(cx));
        let trust = |cx: &mut VisualTestContext| {
            let check = cx.update(|_, cx| crate::user_shortcuts::check(cx));
            cx.run_until_parked();
            cx.foreground_executor().block_on(check)
        };
        assert_eq!(trust(cx), Trust::Missing);

        send("IDM_SETTING_SHORTCUT_MAPPER", &workspace, cx);
        mapper(&workspace, cx).update_in(cx, |dialog, window, cx| {
            dialog.select(row("IDM_FILE_NEW"), cx);
            dialog.modify(window, cx);
        });
        cx.run_until_parked();
        let shortcut = shortcut_dialog(&workspace, cx);
        shortcut.update_in(cx, |shortcut, window, cx| {
            shortcut.set_fields(None, "Ctrl+Alt+Shift+N", window, cx);
        });
        cx.run_until_parked();
        shortcut.update_in(cx, |shortcut, window, cx| {
            shortcut.confirm(&menu::Confirm, window, cx)
        });
        cx.run_until_parked();
        assert_eq!(trust(cx), Trust::Missing, "not signed");
        assert_eq!(
            std::fs::read_to_string(&path).expect("read"),
            tampered,
            "not written"
        );
        assert!(bound_to("alt-cmd-shift-n", cx).is_empty());
        let (message, _) = cx.pending_prompt().expect("the warning");
        assert_eq!(message, "Security Warning");
        cx.simulate_prompt_answer("OK");
    }
}
