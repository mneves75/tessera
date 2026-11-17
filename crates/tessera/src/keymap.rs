//! Tessera's keymap (docs/spec/06-commands.md, CMD-KEY-1): Zed's bindings are cleared, then
//! Tessera's base layer (`keymap-base.json`) and Notepad++'s menu keys, each bound to its
//! command's `NppCommand`, are loaded in that order. The menu keys are the defaults with the
//! changes of the user's `shortcuts.xml` ([`UserShortcuts`]) applied.

use gpui::{App, Global, KeyBinding};
use npp_core::formats::shortcuts::ShortcutsFile;
use npp_core::keys::{OptionLayout, bindings};
use settings::{KeymapFile, KeymapFileLoadResult};

use crate::menus::{Coverage, NppCommand, coverage};

const BASE: &str = include_str!("keymap-base.json");

/// The user's `shortcuts.xml` as read at launch; without it the keys are Notepad++'s defaults.
pub struct UserShortcuts(pub ShortcutsFile);

impl Global for UserShortcuts {}

/// Replaces every binding with Tessera's layers.
pub fn load(cx: &mut App) {
    let base = base(cx);
    let defaults = defaults(cx);
    cx.clear_key_bindings();
    cx.bind_keys(base);
    cx.bind_keys(defaults);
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
    let layer = bindings(OptionLayout::TypesCharacters, &file, |id| {
        coverage(id) != Coverage::Missing
    });
    for conflict in &layer.conflicts {
        // The Shortcut Mapper marks these rows (ShortcutMapper.h:103-109); until it exists the
        // log says which command lost the keystroke.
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

    /// After `load`, the keymap is exactly the base layer and the defaults: none of Zed's own
    /// bindings is left, and no binding is a multi-key chord.
    #[gpui::test]
    fn keymap_holds_no_zed_binding(cx: &mut TestAppContext) {
        crate::tests::real_app_state(cx);
        cx.update(|cx| {
            let expected = base(cx).len() + defaults(cx).len();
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
                    name == "tessera::NppCommand" || BASE.contains(&format!("\"{name}\"")),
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
    /// Open Folder as Workspace (41022, missing) leaves ⌘S with Save.
    #[gpui::test]
    fn a_missing_command_takes_no_keystroke(cx: &mut TestAppContext) {
        crate::tests::real_app_state(cx);
        cx.update(|cx| {
            let file = ShortcutsFile::parse(
                b"<NotepadPlus><InternalCommands>\
                  <Shortcut id=\"41022\" Ctrl=\"yes\" Alt=\"no\" Shift=\"no\" Key=\"83\" />\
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
    /// the nth tab, one GPUI keystroke each. The markers are missing until M3, so the tabs keep
    /// ⌘1..⌘5.
    #[gpui::test]
    fn the_tab_keys_keep_cmd_digits_while_the_markers_are_missing(cx: &mut TestAppContext) {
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
                assert_eq!(owners, [format!("IDM_VIEW_TAB{n}")], "{keystroke}");
            }
        });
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
