//! Notepad++ commands Tessera performs in its own code, one module per menu
//! (docs/specs/command-wave/spec.md). `menus.rs` routes an `IDM_*` name here when a module lists it.

use gpui::{Context, Window};
use workspace::Workspace;

mod binary;
mod change_history;
pub(crate) mod close;
mod column;
mod comment;
mod edit;
pub(crate) mod file;
mod fold;
mod hash;
mod help;
mod hide_lines;
mod instance;
mod language;
pub(crate) mod launch_flags;
mod macros;
pub(crate) mod monitoring;
#[cfg(not(test))]
mod native_file_panel;
mod path_completion;
mod print;
pub(crate) mod quote;
pub(crate) mod representations;
pub(crate) mod run;
mod search;
mod settings;
mod switcher;
mod symbols;
mod sync;
pub(crate) mod tab_colours;
mod tools;
mod view;
mod window;
pub(crate) mod words;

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

#[cfg(test)]
thread_local! {
    /// Tests: how many times `document_view` materialized a document's full text.
    pub(crate) static TEXT_COPIES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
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
    #[cfg(test)]
    TEXT_COPIES.with(|copies| copies.set(copies.get() + 1));
    let marks = npp_core::symbols::eol_marks(&text, Some(eol), &exceptions);
    let (view, to_view) = npp_core::summary::view(&text, &marks);
    (mode, eol, view, to_view)
}

type Run = fn(&str, &mut Workspace, &mut Window, &mut Context<Workspace>) -> Done;

/// Each module's commands, split by what their handler reaches (ADR 0021): the editor and its open
/// documents only, or past them (the disk, the clipboard, a directory listing, another program or
/// the network); and its runner. A command a module performs is in exactly one of the two lists, so
/// `tessera-cli run` derives its allowlist from them.
const MODULES: &[(&[&str], &[&str], Run)] = &[
    (binary::STAYS_IN, binary::REACHES_OUT, binary::run),
    (
        change_history::STAYS_IN,
        change_history::REACHES_OUT,
        change_history::run,
    ),
    (close::STAYS_IN, close::REACHES_OUT, close::run),
    (column::STAYS_IN, column::REACHES_OUT, column::run),
    (comment::STAYS_IN, comment::REACHES_OUT, comment::run),
    (edit::STAYS_IN, edit::REACHES_OUT, edit::run),
    (file::STAYS_IN, file::REACHES_OUT, file::run),
    (fold::STAYS_IN, fold::REACHES_OUT, fold::run),
    (hash::STAYS_IN, hash::REACHES_OUT, hash::run),
    (help::STAYS_IN, help::REACHES_OUT, help::run),
    (
        hide_lines::STAYS_IN,
        hide_lines::REACHES_OUT,
        hide_lines::run,
    ),
    (instance::STAYS_IN, instance::REACHES_OUT, instance::run),
    (language::STAYS_IN, language::REACHES_OUT, language::run),
    (macros::STAYS_IN, macros::REACHES_OUT, macros::run),
    (
        crate::matching::STAYS_IN,
        crate::matching::REACHES_OUT,
        crate::matching::run,
    ),
    (
        monitoring::STAYS_IN,
        monitoring::REACHES_OUT,
        monitoring::run,
    ),
    (
        path_completion::STAYS_IN,
        path_completion::REACHES_OUT,
        path_completion::run,
    ),
    (
        crate::plugins::STAYS_IN,
        crate::plugins::REACHES_OUT,
        crate::plugins::run_menu,
    ),
    (print::STAYS_IN, print::REACHES_OUT, print::run),
    (
        representations::STAYS_IN,
        representations::REACHES_OUT,
        representations::run,
    ),
    (run::STAYS_IN, run::REACHES_OUT, run::run),
    (search::STAYS_IN, search::REACHES_OUT, search::run),
    (settings::STAYS_IN, settings::REACHES_OUT, settings::run),
    (switcher::STAYS_IN, switcher::REACHES_OUT, switcher::run),
    (symbols::STAYS_IN, symbols::REACHES_OUT, symbols::run),
    (sync::STAYS_IN, sync::REACHES_OUT, sync::run),
    (
        tab_colours::STAYS_IN,
        tab_colours::REACHES_OUT,
        tab_colours::run,
    ),
    (tools::STAYS_IN, tools::REACHES_OUT, tools::run),
    (view::STAYS_IN, view::REACHES_OUT, view::run),
    (window::STAYS_IN, window::REACHES_OUT, window::run),
];

pub(crate) use change_history::stopped as change_history_stopped;
pub(crate) use edit::begin_select_mode;
pub(crate) use instance::launch_is_new_instance;
pub(crate) use macros::{after_command, before_command, macro_saved, play_saved_macro};
pub(crate) use monitoring::monitored;
#[cfg(test)]
pub(crate) use representations::exclusive as representations_exclusive;
pub(crate) use representations::{cc_uni_eol_shown, npc_shown, wrap_symbol_shown};
pub(crate) use run::run_saved_command;
pub(crate) use symbols::{all_characters_shown, end_of_line_shown};
pub(crate) use sync::checks as sync_checks;
pub(crate) use view::always_on_top;

pub(crate) fn init(cx: &mut gpui::App) {
    change_history::init(cx);
    view::init(cx);
    symbols::init(cx);
    sync::init(cx);
    macros::init(cx);
    tab_colours::init(cx);
    crate::incremental::init(cx);
    column::init(cx);
    crate::menus::watch_selections(cx);
    representations::init(cx);
}

/// Brings the View menu's symbol states to `config.xml`'s (`ScintillaPrimaryView`), after it is
/// read or changed.
pub(crate) fn apply_view_state(cx: &mut gpui::App) {
    representations::apply(cx);
    symbols::apply(cx);
}

/// Whether View › Show Symbol › Show Space and Tab is on.
pub(crate) fn space_and_tab_shown(cx: &gpui::App) -> bool {
    view::space_and_tab_shown(cx)
}

/// Whether a macro is being recorded (Start and Stop grey each other out).
pub(crate) fn recording(cx: &gpui::App) -> bool {
    macros::recording(cx)
}

/// The current macro's steps.
#[cfg(test)]
pub(crate) fn recorded_steps(cx: &gpui::App) -> Vec<npp_core::macros::Step> {
    macros::recorded(cx)
}

/// Whether the current macro has steps (Playback is greyed without).
pub(crate) fn has_macro(cx: &gpui::App) -> bool {
    !macros::recorded(cx).is_empty()
}

/// The View Current File in commands whose browser Launch Services cannot find.
pub(crate) fn missing_browsers() -> Vec<&'static str> {
    use run::Host as _;
    let mut missing: Vec<&'static str> = run::BROWSERS
        .iter()
        .filter(|(_, bundle_id)| run::System.find_app(bundle_id).is_none())
        .map(|(name, _)| *name)
        .collect();
    if run::System.default_browser().is_none() {
        missing.push("IDM_VIEW_IN_IE");
    }
    missing
}

pub(crate) fn handles(name: &str) -> bool {
    reach(name).is_some()
}

/// What the module performing `name` says its handler reaches (ADR 0021), or `None` when no
/// module performs it.
pub(crate) fn reach(name: &str) -> Option<crate::menus::Reach> {
    use crate::menus::Reach;
    MODULES.iter().find_map(|(stays, out, _)| {
        if stays.contains(&name) {
            Some(Reach::Editor)
        } else if out.contains(&name) {
            Some(Reach::Outside)
        } else {
            None
        }
    })
}

/// Runs `name` when a module performs it, returning its completion.
pub(crate) fn run(
    name: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Option<Done> {
    let (_, _, run) = MODULES
        .iter()
        .find(|(stays, out, _)| stays.contains(&name) || out.contains(&name))?;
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
        for (stays, out, _) in super::MODULES {
            for name in stays.iter().chain(*out) {
                let keyed = npp_core::shortcuts::DEFAULT_SHORTCUTS
                    .iter()
                    .any(|row| row.command.name == *name);
                // The recent files' commands are added to the File menu at run time
                // (`lastRecentFileList.cpp:84-125`).
                let recent = crate::recent::COMMANDS
                    .iter()
                    .any(|(_, id)| id.name == *name);
                assert!(
                    menu.contains(name) || keyed || recent,
                    "{name} is not a command"
                );
                assert!(seen.insert(*name), "{name} is listed twice");
                assert!(
                    !crate::menus::zed_performs(name),
                    "{name} is a Zed action's"
                );
            }
        }
    }
}
