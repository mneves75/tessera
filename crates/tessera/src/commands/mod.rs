//! Notepad++ commands Tessera performs in its own code, one module per menu
//! (docs/specs/command-wave/spec.md). `menus.rs` routes an `IDM_*` name here when a module lists it.

use gpui::{Context, Window};
use workspace::Workspace;

mod case_fold;
mod char_class;
mod edit;
mod file;
mod help;
mod macros;
// Run has no menu entry yet: the Run dialog and saved commands (ticket 4) call it.
#[allow(dead_code)]
mod run;
mod search;
mod tools;
mod view;
mod window;

type Run = fn(&str, &mut Workspace, &mut Window, &mut Context<Workspace>);

const MODULES: &[(&[&str], Run)] = &[
    (edit::COMMANDS, edit::run),
    (file::COMMANDS, file::run),
    (help::COMMANDS, help::run),
    (macros::COMMANDS, macros::run),
    (search::COMMANDS, search::run),
    (tools::COMMANDS, tools::run),
    (view::COMMANDS, view::run),
    (window::COMMANDS, window::run),
];

pub(crate) use edit::begin_select_mode;
pub(crate) use macros::{after_command, before_command};
pub(crate) use view::always_on_top;

pub(crate) fn init(cx: &mut gpui::App) {
    view::init(cx);
    macros::init(cx);
}

/// Whether a macro is being recorded (Start and Stop grey each other out).
pub(crate) fn recording(cx: &gpui::App) -> bool {
    macros::recording(cx)
}

/// Whether the current macro has steps (Playback is greyed without).
pub(crate) fn has_macro(cx: &gpui::App) -> bool {
    !macros::recorded(cx).is_empty()
}

/// The View Current File in commands whose browser Launch Services cannot find.
pub(crate) fn missing_browsers() -> Vec<&'static str> {
    use run::Host as _;
    run::BROWSERS
        .iter()
        .filter(|(_, bundle_id)| run::System.find_app(bundle_id).is_none())
        .map(|(name, _)| *name)
        .collect()
}

pub(crate) fn handles(name: &str) -> bool {
    MODULES.iter().any(|(names, _)| names.contains(&name))
}

/// Runs `name` when a module performs it; returns whether one did.
pub(crate) fn run(
    name: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> bool {
    let Some((_, run)) = MODULES.iter().find(|(names, _)| names.contains(&name)) else {
        return false;
    };
    run(name, workspace, window, cx);
    true
}

#[cfg(test)]
mod tests {
    use npp_core::menu::{MAIN_MENU, MenuEntry};

    fn menu_names(entries: &'static [MenuEntry], names: &mut Vec<&'static str>) {
        for entry in entries {
            match entry {
                MenuEntry::Popup(_, items) => menu_names(items, names),
                MenuEntry::Item(_, id) => names.push(id.name),
                MenuEntry::Separator => {}
            }
        }
    }

    /// Every name a module lists is a menu command or a command only a key reaches (Toggle macro
    /// recording), listed by one module only, and not one a Zed action already performs.
    #[test]
    fn each_command_is_a_menu_command_owned_by_one_module() {
        let mut menu = Vec::new();
        menu_names(MAIN_MENU, &mut menu);
        let mut seen = std::collections::HashSet::new();
        for (names, _) in super::MODULES {
            for name in *names {
                let keyed = npp_core::shortcuts::DEFAULT_SHORTCUTS
                    .iter()
                    .any(|row| row.command.name == *name);
                assert!(menu.contains(name) || keyed, "{name} is not a command");
                assert!(seen.insert(*name), "{name} is listed twice");
                assert!(
                    !crate::menus::zed_performs(name),
                    "{name} is a Zed action's"
                );
            }
        }
    }
}
