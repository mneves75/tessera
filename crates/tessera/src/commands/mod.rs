//! Notepad++ commands Tessera performs in its own code, one module per menu
//! (docs/specs/command-wave/spec.md). `menus.rs` routes an `IDM_*` name here when a module lists it.

use gpui::{Context, Window};
use workspace::Workspace;

mod case_fold;
mod column;
mod edit;
mod file;
mod hash;
mod help;
mod language;
mod macros;
mod path_completion;
mod print;
// Run has no menu entry yet: the Run dialog and saved commands (ticket 4) call it.
#[allow(dead_code)]
mod run;
mod search;
mod settings;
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

/// How `buffer`'s document is held: its Unicode mode, EOL mode and the breaks that differ from it
/// (`npp_core::doc::Format`). M1's registry holds them, since Zed's buffer keeps `\n` and reports
/// `LineEnding::Unix` for every document Tessera decoded. A buffer the registry does not hold (one
/// on Zed's fake file system in tests) or cannot decode is UTF-8 with Zed's one line ending.
pub(crate) fn document_format(
    buffer: &gpui::Entity<::language::Buffer>,
    cx: &gpui::App,
) -> (
    npp_core::doc::UniMode,
    npp_core::doc::Eol,
    Vec<(usize, npp_core::doc::Eol)>,
) {
    use npp_core::doc::{Eol, UniMode};
    let format = crate::documents::global(cx)
        .and_then(|documents| documents.format_of(buffer, cx))
        .and_then(|(format, _)| format);
    match format {
        // No break: written as Unix (`Format::eol`).
        Some(format) => (
            format.mode,
            format.eol.unwrap_or(Eol::Unix),
            format.exceptions,
        ),
        None => (
            UniMode::Utf8NoBom,
            match buffer.read(cx).line_ending() {
                text::LineEnding::Windows => Eol::Windows,
                text::LineEnding::Unix => Eol::Unix,
            },
            Vec::new(),
        ),
    }
}

/// The document's EOL mode, the ending Scintilla gives a new break (ENC-EOL-1); a mixed
/// document's exceptions are not this mode.
pub(crate) fn document_eol(
    buffer: &gpui::Entity<::language::Buffer>,
    cx: &gpui::App,
) -> &'static str {
    match document_format(buffer, cx).1 {
        npp_core::doc::Eol::Windows => "\r\n",
        npp_core::doc::Eol::Mac => "\r",
        npp_core::doc::Eol::Unix => "\n",
    }
}

/// The document as Scintilla holds it, every break as its own bytes (`npp_core::summary::view`),
/// with its Unicode and EOL modes and a map from a Zed offset to a view offset.
pub(crate) fn document_view(
    buffer: &gpui::Entity<::language::Buffer>,
    cx: &gpui::App,
) -> (
    npp_core::doc::UniMode,
    npp_core::doc::Eol,
    String,
    impl Fn(usize) -> usize + use<>,
) {
    let (mode, eol, exceptions) = document_format(buffer, cx);
    let text = buffer.read(cx).text();
    let marks = npp_core::symbols::eol_marks(&text, Some(eol), &exceptions);
    let (view, to_view) = npp_core::summary::view(&text, &marks);
    (mode, eol, view, to_view)
}

type Run = fn(&str, &mut Workspace, &mut Window, &mut Context<Workspace>) -> Done;

/// Each module's commands, those of them whose handler reaches past the editor (the disk, the
/// clipboard, a directory listing, another program or the network; ADR 0021), and its runner.
const MODULES: &[(&[&str], &[&str], Run)] = &[
    (column::COMMANDS, &[], column::run),
    (edit::COMMANDS, edit::REACHES_OUT, edit::run),
    (file::COMMANDS, file::REACHES_OUT, file::run),
    (hash::COMMANDS, hash::REACHES_OUT, hash::run),
    (help::COMMANDS, help::REACHES_OUT, help::run),
    (language::COMMANDS, &[], language::run),
    (macros::COMMANDS, macros::REACHES_OUT, macros::run),
    (
        path_completion::COMMANDS,
        path_completion::REACHES_OUT,
        path_completion::run,
    ),
    (print::COMMANDS, print::REACHES_OUT, print::run),
    (search::COMMANDS, search::REACHES_OUT, search::run),
    (settings::COMMANDS, &[], settings::run),
    (symbols::COMMANDS, &[], symbols::run),
    (tools::COMMANDS, tools::REACHES_OUT, tools::run),
    (view::COMMANDS, view::REACHES_OUT, view::run),
    (window::COMMANDS, &[], window::run),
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
    MODULES.iter().any(|(names, _, _)| names.contains(&name))
}

/// Whether the module performing `name` lists it as reaching past the editor.
pub(crate) fn reaches_out(name: &str) -> bool {
    MODULES.iter().any(|(_, out, _)| out.contains(&name))
}

/// Runs `name` when a module performs it, returning its completion.
pub(crate) fn run(
    name: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Option<Done> {
    let (_, _, run) = MODULES.iter().find(|(names, _, _)| names.contains(&name))?;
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
        for (names, out, _) in super::MODULES {
            for name in *out {
                assert!(
                    names.contains(name),
                    "{name} reaches out but is not the module's"
                );
            }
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
