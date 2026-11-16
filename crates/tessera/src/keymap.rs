//! Tessera's keymap (docs/spec/06-commands.md, CMD-KEY-1): Zed's bindings are cleared, then
//! Tessera's base layer (`keymap-base.json`) and Notepad++'s default keys, each bound to its
//! command's `NppCommand`, are loaded in that order. The user's `shortcuts.xml` layer comes with
//! ticket 4.

use gpui::{App, KeyBinding};
use npp_core::keys::{OptionLayout, default_bindings};
use settings::{KeymapFile, KeymapFileLoadResult};

use crate::menus::{Coverage, NppCommand, coverage};

const BASE: &str = include_str!("keymap-base.json");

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

/// Notepad++'s defaults for the commands Tessera performs; a missing command's key stays free, so
/// it never swallows a keystroke for nothing.
fn defaults(cx: &App) -> Vec<KeyBinding> {
    default_bindings(OptionLayout::TypesCharacters)
        .into_iter()
        .filter(|(id, _)| coverage(*id) != Coverage::Missing)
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
