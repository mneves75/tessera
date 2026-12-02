//! Tessera's keymap (docs/spec/06-commands.md, CMD-KEY-1): Zed's bindings are cleared, then
//! Tessera's base layer (`keymap-base.json`) and Notepad++'s menu keys, each bound to its
//! command's `NppCommand`, are loaded in that order. The menu keys are the defaults with the
//! changes of the user's `shortcuts.xml` ([`UserShortcuts`]) applied.

use gpui::{App, Global, KeyBinding};
use npp_core::formats::shortcuts::ShortcutsFile;
use npp_core::keys::{OptionLayout, bindings};
use settings::{KeymapFile, KeymapFileLoadResult};
use workspace::notifications::NotificationId;

use crate::menus::{Coverage, NppCommand, coverage};

const BASE: &str = include_str!("keymap-base.json");

/// The user's `shortcuts.xml` as read at launch; without it the keys are Notepad++'s defaults.
pub struct UserShortcuts(pub ShortcutsFile);

impl Global for UserShortcuts {}

/// A base binding a menu key hides (CMD-KEY-2): the menu key, loaded last and with no context,
/// wins wherever the base binding's context holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shadowed {
    /// GPUI keystroke text, as `cmd-backspace`.
    pub keystroke: String,
    /// The menu command now on the keystroke.
    pub command: &'static str,
    /// The base binding's action, as `editor::DeleteToBeginningOfLine`.
    pub action: &'static str,
    /// The base binding's context, as `Editor`; `None` for a binding with none.
    pub context: Option<String>,
}

/// Replaces every binding with Tessera's layers, and returns the base bindings the menu keys
/// hide.
pub fn load(cx: &mut App) -> Vec<Shadowed> {
    let base = base(cx);
    let defaults = defaults(cx);
    let shadowed = shadowed(&base, &defaults);
    for hidden in &shadowed {
        log::warn!(
            "keymap: {} is {}'s; it hides {} ({})",
            hidden.keystroke,
            hidden.command,
            hidden.action,
            hidden.context.as_deref().unwrap_or("every context")
        );
    }
    cx.clear_key_bindings();
    cx.bind_keys(base);
    cx.bind_keys(defaults);
    // Running plugins' keys, after every other command's (PLUG-MENU-1).
    let plugins = crate::plugins::bindings(cx);
    cx.bind_keys(plugins);
    // A docked panel's own keys, after every command's, so they win where the panel has the
    // focus (PRJ-KEY-1).
    cx.bind_keys(crate::panels::project::key_bindings());
    shadowed
}

/// The base bindings a menu key hides, as GPUI resolves a keystroke: a binding with no context
/// ranks with the deepest context, and of two at one depth the later wins
/// (`Z/gpui/src/keymap.rs:150-160`). The menu keys have no context and load last, so each takes
/// its keystroke from every base binding whose keystrokes it matches.
fn shadowed(base: &[KeyBinding], menu: &[KeyBinding]) -> Vec<Shadowed> {
    menu.iter()
        .filter_map(|menu| {
            let command = menu.action().as_any().downcast_ref::<NppCommand>()?.id.name;
            Some((menu, command))
        })
        .flat_map(|(menu, command)| {
            base.iter()
                .filter(|binding| binding.match_keystrokes(menu.keystrokes()) == Some(false))
                .map(move |binding| Shadowed {
                    keystroke: menu.keystrokes()[0]
                        .inner()
                        .unparse(gpui::OperatingSystem::Mac),
                    command,
                    action: binding.action().name(),
                    context: binding.predicate().map(|predicate| predicate.to_string()),
                })
        })
        .collect()
}

/// Shows the hidden base bindings once, as a notice in the first workspace window that opens.
pub fn notify_once(shadowed: Vec<Shadowed>, cx: &mut App) {
    if shadowed.is_empty() {
        return;
    }
    let mut message = String::from("Keyboard shortcuts that hide an editing key:");
    for hidden in &shadowed {
        message.push_str(&format!(
            "\n{} is {}'s, so {} no longer runs",
            hidden.keystroke, hidden.command, hidden.action
        ));
    }
    let pending = std::cell::Cell::new(Some(message));
    cx.observe_new(move |workspace: &mut workspace::Workspace, _, cx| {
        if let Some(message) = pending.take() {
            workspace.show_toast(
                workspace::Toast::new(NotificationId::unique::<Shadowed>(), message),
                cx,
            );
        }
    })
    .detach();
}

/// Whether a binding's command runs: a saved macro or Run command always does.
fn performed(id: npp_core::menu::CommandId) -> bool {
    matches!(id.name, "ID_MACRO" | "ID_USER_CMD") || coverage(id) != Coverage::Missing
}

/// The menu layer `file` gives, for the Shortcut Mapper's conflict check: which command loses a
/// keystroke to which (CMD-MAC-1, step 5).
pub fn menu_layer(file: &npp_core::formats::shortcuts::Shortcuts) -> npp_core::keys::Bindings {
    bindings(OptionLayout::TypesCharacters, file, performed)
}

/// The base bindings `chord` would hide as a menu key, found as [`load`] finds them (CMD-KEY-2).
pub fn hides(chord: npp_core::keys::Chord, cx: &App) -> Vec<Shadowed> {
    let id = npp_core::menu::CommandId { name: "", value: 0 };
    match KeyBinding::load(
        &chord.keystroke(),
        Box::new(NppCommand { id }),
        None,
        false,
        None,
        cx,
    ) {
        Ok(binding) => shadowed(&base(cx), &[binding]),
        Err(_) => Vec::new(),
    }
}

fn base(cx: &App) -> Vec<KeyBinding> {
    match load_base(cx) {
        KeymapFileLoadResult::Success { key_bindings } => key_bindings,
        // The asset is Tessera's own; a binding it cannot load is a bug the tests catch.
        KeymapFileLoadResult::SomeFailedToLoad {
            key_bindings,
            error_message,
        } => {
            log::error!("keymap: base bindings skipped: {}", error_message.0);
            key_bindings
        }
        KeymapFileLoadResult::JsonParseFailure { error } => {
            log::error!("keymap: {error:#}");
            Vec::new()
        }
    }
}

fn load_base(cx: &App) -> KeymapFileLoadResult {
    KeymapFile::load(BASE, cx)
}

/// Notepad++'s menu keys, with the user's `shortcuts.xml` applied, for the commands Tessera
/// performs; a missing command's key stays free, so it never swallows a keystroke for nothing.
fn defaults(cx: &App) -> Vec<KeyBinding> {
    let file = cx
        .try_global::<UserShortcuts>()
        .map(|user| user.0.shortcuts.clone())
        .unwrap_or_default();
    // A missing command is left out before the keystrokes are shared out, so it never takes one
    // from a command Tessera performs.
    let layer = bindings(OptionLayout::TypesCharacters, &file, performed);
    for conflict in &layer.conflicts {
        // The Shortcut Mapper reports these when a key is modified; the log says which command
        // lost the keystroke at load.
        log::warn!(
            "keymap: {} is {}'s; {} is not bound to it",
            conflict.keystroke,
            conflict.kept.name,
            conflict.dropped.name
        );
    }
    layer
        .bound
        .into_iter()
        .filter_map(|(id, chord)| {
            let keystroke = chord.keystroke();
            KeyBinding::load(
                &keystroke,
                Box::new(NppCommand { id }),
                None,
                false,
                None,
                cx,
            )
            .inspect_err(|error| log::error!("keymap: {} {keystroke}: {error}", id.name))
            .ok()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use gpui::{Modifiers, TestAppContext};

    use super::*;

    fn keystroke(binding: &KeyBinding) -> (Modifiers, String) {
        let inner = binding.keystrokes()[0].inner();
        (inner.modifiers, inner.key.clone())
    }

    /// After `load`, the keymap is exactly the base layer, the defaults and the Project panels'
    /// keys: none of Zed's own bindings is left, and no binding is a multi-key chord.
    #[gpui::test]
    fn keymap_holds_no_zed_binding(cx: &mut TestAppContext) {
        crate::tests::real_app_state(cx);
        cx.update(|cx| {
            let expected =
                base(cx).len() + defaults(cx).len() + crate::panels::project::key_bindings().len();
            load(cx);
            let keymap = cx.key_bindings();
            let keymap = keymap.borrow();
            let bindings: Vec<&KeyBinding> = keymap.bindings().collect();
            assert_eq!(bindings.len(), expected);
            assert!(base(cx).len() > 60, "the base layer loaded");
            let count = defaults(cx).len();
            assert!(count > 60, "the defaults loaded: {count}");
            // The editing keys every document needs come from Notepad++'s defaults now.
            let keys: HashSet<String> = bindings
                .iter()
                .map(|binding| {
                    binding.keystrokes()[0]
                        .inner()
                        .unparse(gpui::OperatingSystem::Mac)
                })
                .collect();
            assert!(
                matches!(load_base(cx), KeymapFileLoadResult::Success { .. }),
                "every base binding loads"
            );
            for key in [
                "cmd-c",
                "cmd-v",
                "cmd-x",
                "cmd-z",
                "cmd-a",
                "cmd-s",
                "cmd-f",
                "cmd-w",
                "cmd-q",
                "cmd-h",
                "alt-cmd-h",
            ] {
                assert!(keys.contains(key), "{key} is unbound");
            }
            for binding in &bindings {
                assert_eq!(
                    binding.keystrokes().len(),
                    1,
                    "{:?}",
                    binding.action().name()
                );
                let name = binding.action().name();
                assert!(
                    name == "tessera::NppCommand"
                        || name.starts_with("project_tree::")
                        || BASE.contains(&format!("\"{name}\"")),
                    "{name} is not Tessera's"
                );
            }
            // Zed's ⌘B (toggle the left dock) and ⌘K chords are gone.
            assert!(
                !bindings
                    .iter()
                    .any(|binding| binding.action().name() == "workspace::ToggleLeftDock")
            );
        });
    }

    /// A `shortcuts.xml` key replaces the default it names (SHORT-CMD-1): New moves from ⌘N to
    /// ⌥⌘N, and ⌘N is bound to nothing.
    #[gpui::test]
    fn shortcuts_xml_layer_replaces_a_default_key(cx: &mut TestAppContext) {
        crate::tests::real_app_state(cx);
        cx.update(|cx| {
            let file = ShortcutsFile::parse(
                b"<NotepadPlus><InternalCommands>\
                  <Shortcut id=\"41001\" Ctrl=\"yes\" Alt=\"yes\" Shift=\"no\" Key=\"78\" />\
                  </InternalCommands></NotepadPlus>",
            )
            .expect("parses");
            cx.set_global(UserShortcuts(file));
            load(cx);
            let keymap = cx.key_bindings();
            let keymap = keymap.borrow();
            let keys_of = |name: &str| -> Vec<String> {
                keymap
                    .bindings()
                    .filter(|binding| {
                        binding
                            .action()
                            .as_any()
                            .downcast_ref::<NppCommand>()
                            .is_some_and(|command| command.id.name == name)
                    })
                    .map(|binding| {
                        binding.keystrokes()[0]
                            .inner()
                            .unparse(gpui::OperatingSystem::Mac)
                    })
                    .collect()
            };
            assert_eq!(keys_of("IDM_FILE_NEW"), ["alt-cmd-n"]);
            assert!(keymap.bindings().all(|binding| {
                binding.keystrokes()[0]
                    .inner()
                    .unparse(gpui::OperatingSystem::Mac)
                    != "cmd-n"
            }));
        });
    }

    /// A command Tessera does not perform takes no keystroke from one it does: Ctrl+S given to
    /// Open Containing Folder › Folder as Workspace (41025, missing) leaves ⌘S with Save.
    #[gpui::test]
    fn a_missing_command_takes_no_keystroke(cx: &mut TestAppContext) {
        crate::tests::real_app_state(cx);
        cx.update(|cx| {
            let file = ShortcutsFile::parse(
                b"<NotepadPlus><InternalCommands>\
                  <Shortcut id=\"41025\" Ctrl=\"yes\" Alt=\"no\" Shift=\"no\" Key=\"83\" />\
                  </InternalCommands></NotepadPlus>",
            )
            .expect("parses");
            cx.set_global(UserShortcuts(file));
            let save: Vec<_> = defaults(cx)
                .iter()
                .filter(|binding| {
                    binding
                        .action()
                        .as_any()
                        .downcast_ref::<NppCommand>()
                        .is_some_and(|command| command.id.name == "IDM_FILE_SAVE")
                })
                .map(|binding| {
                    binding.keystrokes()[0]
                        .inner()
                        .unparse(gpui::OperatingSystem::Mac)
                })
                .collect();
            assert_eq!(save, ["cmd-s"]);
        });
    }

    /// Notepad++'s defaults give Ctrl+1..5 to Next style of the nth style and Ctrl+Numpad1..5 to
    /// the nth tab, one GPUI keystroke each. M3 performs the markers, which come first in the
    /// accelerator table, so they take ⌘1..⌘5 (CMD-KEY-1).
    #[gpui::test]
    fn the_markers_take_cmd_digits_once_performed(cx: &mut TestAppContext) {
        crate::tests::real_app_state(cx);
        cx.update(|cx| {
            for n in 1..=5 {
                let keystroke = format!("cmd-{n}");
                let owners: Vec<&str> = defaults(cx)
                    .iter()
                    .filter(|binding| {
                        binding.keystrokes()[0]
                            .inner()
                            .unparse(gpui::OperatingSystem::Mac)
                            == keystroke
                    })
                    .filter_map(|binding| {
                        binding
                            .action()
                            .as_any()
                            .downcast_ref::<NppCommand>()
                            .map(|command| command.id.name)
                    })
                    .collect();
                assert_eq!(
                    owners,
                    [format!("IDM_SEARCH_GONEXTMARKER{n}")],
                    "{keystroke}"
                );
            }
        });
    }

    /// Windows Ctrl+Backspace given to New is ⌘⌫, the base editor's Delete to Beginning of Line:
    /// `load` reports that binding as hidden.
    #[gpui::test]
    fn a_menu_key_on_a_base_keystroke_is_reported(cx: &mut TestAppContext) {
        crate::tests::real_app_state(cx);
        cx.update(|cx| {
            let file = ShortcutsFile::parse(
                b"<NotepadPlus><InternalCommands>\
                  <Shortcut id=\"41001\" Ctrl=\"yes\" Alt=\"no\" Shift=\"no\" Key=\"8\" />\
                  </InternalCommands></NotepadPlus>",
            )
            .expect("parses");
            cx.set_global(UserShortcuts(file));
            assert_eq!(
                load(cx),
                [Shadowed {
                    keystroke: "cmd-backspace".to_string(),
                    command: "IDM_FILE_NEW",
                    action: "editor::DeleteToBeginningOfLine",
                    context: Some("Editor".to_string()),
                }]
            );
        });
    }

    /// The notice is shown in the first workspace only.
    #[gpui::test]
    async fn the_hidden_bindings_are_shown_once(cx: &mut TestAppContext) {
        let app_state = crate::tests::real_app_state(cx);
        cx.update(|cx| {
            notify_once(
                vec![Shadowed {
                    keystroke: "cmd-backspace".to_string(),
                    command: "IDM_FILE_NEW",
                    action: "editor::DeleteToBeginningOfLine",
                    context: Some("Editor".to_string()),
                }],
                cx,
            )
        });
        let mut shown = Vec::new();
        for _ in 0..2 {
            let project = project::Project::test(app_state.fs.clone(), [], cx).await;
            let window = cx
                .add_window(|window, cx| workspace::MultiWorkspace::test_new(project, window, cx));
            cx.run_until_parked();
            let workspace = window
                .read_with(cx, |multi, _| multi.workspace().clone())
                .expect("window");
            shown.push(workspace.read_with(cx, |workspace, _| {
                workspace.has_notification(&NotificationId::unique::<Shadowed>())
            }));
        }
        assert_eq!(shown, [true, false]);
    }

    /// Notepad++'s own defaults hide no base binding.
    #[gpui::test]
    fn the_defaults_hide_no_base_binding(cx: &mut TestAppContext) {
        crate::tests::real_app_state(cx);
        cx.update(|cx| assert_eq!(load(cx), []));
    }

    /// No base key is also a Notepad++ default's, in any context: GPUI ranks a no-context binding
    /// with the deepest context (`Z/gpui/src/keymap.rs:150-160`), so the two would compete.
    #[gpui::test]
    fn no_base_binding_shadows_a_default(cx: &mut TestAppContext) {
        crate::tests::real_app_state(cx);
        cx.update(|cx| {
            let defaults: HashSet<_> = defaults(cx).iter().map(keystroke).collect();
            let shadowing: Vec<String> = base(cx)
                .iter()
                .filter(|binding| defaults.contains(&keystroke(binding)))
                .map(|binding| format!("{:?} {}", keystroke(binding), binding.action().name()))
                .collect();
            assert!(shadowing.is_empty(), "{shadowing:#?}");
        });
    }
}
