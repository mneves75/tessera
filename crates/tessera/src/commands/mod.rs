//! Notepad++ commands Tessera performs in its own code, one module per menu
//! (docs/specs/command-wave/spec.md). `menus.rs` routes an `IDM_*` name here when a module lists it.

use gpui::{Context, Window};
use workspace::Workspace;

mod case_fold;
mod edit;
mod file;
mod help;
mod macros;
// Run has no menu entry yet: the Run dialog and saved commands (ticket 4) call it.
#[allow(dead_code)]
mod run;
mod search;
mod symbols;
mod tools;
mod view;
mod window;

/// A command's completion. For a recordable command the task resolves when its effect is done,
/// prompts answered included, and macro playback waits for it (MACRO-STEP-1); the menu path
/// detaches it.
pub(crate) type Done = gpui::Task<anyhow::Result<()>>;

/// The completion of a command done when it returns.
pub(crate) fn done() -> Done {
    gpui::Task::ready(Ok(()))
}

/// The document's EOL mode, the ending Scintilla gives a new break (ENC-EOL-1): M1's registry
/// holds it, since Zed's buffer keeps `\n` and reports `LineEnding::Unix` for every document
/// Tessera decoded. A buffer the registry does not hold (one on Zed's fake file system in tests)
/// keeps Zed's own. A mixed document's exceptions are not this mode.
pub(crate) fn document_eol(
    buffer: &gpui::Entity<language::Buffer>,
    cx: &gpui::App,
) -> &'static str {
    use npp_core::doc::Eol;
    let format = crate::documents::global(cx)
        .and_then(|documents| documents.format_of(buffer, cx))
        .and_then(|(format, _)| format);
    match format {
        Some(format) => match format.eol.unwrap_or(Eol::Unix) {
            Eol::Windows => "\r\n",
            Eol::Mac => "\r",
            Eol::Unix => "\n",
        },
        None => buffer.read(cx).line_ending().as_str(),
    }
}

type Run = fn(&str, &mut Workspace, &mut Window, &mut Context<Workspace>) -> Done;

const MODULES: &[(&[&str], Run)] = &[
    (edit::COMMANDS, edit::run),
    (file::COMMANDS, file::run),
    (help::COMMANDS, help::run),
    (macros::COMMANDS, macros::run),
    (search::COMMANDS, search::run),
    (symbols::COMMANDS, symbols::run),
    (tools::COMMANDS, tools::run),
    (view::COMMANDS, view::run),
    (window::COMMANDS, window::run),
];

pub(crate) use edit::begin_select_mode;
pub(crate) use macros::{after_command, before_command};
pub(crate) use symbols::{all_characters_shown, end_of_line_shown};
pub(crate) use view::always_on_top;

pub(crate) fn init(cx: &mut gpui::App) {
    view::init(cx);
    symbols::init(cx);
    macros::init(cx);
}

/// Whether View › Show Symbol › Show Space and Tab is on.
pub(crate) fn space_and_tab_shown(cx: &gpui::App) -> bool {
    view::space_and_tab_shown(cx)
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

/// Runs `name` when a module performs it, returning its completion.
pub(crate) fn run(
    name: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Option<Done> {
    let (_, run) = MODULES.iter().find(|(names, _)| names.contains(&name))?;
    Some(run(name, workspace, window, cx))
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
