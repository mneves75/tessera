//! View › Move/Clone Current Document › Move to New Instance and Open in New Instance
//! (`IDM_VIEW_GOTO_NEW_INSTANCE`, `IDM_VIEW_LOAD_IN_NEW_INSTANCE`, `NppCommands.cpp:3555-3561`;
//! `docOpenInNewInstance`, `Notepad_plus.cpp:5121-5175`; docs/spec/03-editing.md, VIEW-INST-1).
//! A saved, clean document opens in a second Tessera process with Notepad++'s arguments
//! (`npp_core::command_line::new_instance`). Move keeps the document here: no instance can yet
//! confirm that it opened the file, and closing first could lose it.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use editor::Editor;
use gpui::{App, Global, Window};
use workspace::Workspace;

type Context<'a> = gpui::Context<'a, Workspace>;

/// The `IDM_*` names this module performs that act only on the editor and its open documents
/// (ADR 0021; `tessera-cli run` performs them).
pub(crate) const STAYS_IN: &[&str] = &[];

/// The commands here whose handler reaches past the editor: a second Tessera process (ADR 0021;
/// `tessera-cli run` refuses them).
pub(crate) const REACHES_OUT: &[&str] = &[
    "IDM_VIEW_GOTO_NEW_INSTANCE",
    "IDM_VIEW_LOAD_IN_NEW_INSTANCE",
];

/// Starts a process: the program and its arguments.
type Start = Arc<dyn Fn(&Path, &[String]) -> std::io::Result<()> + Send + Sync>;

/// How a new instance is started; tests put a recorder here.
pub(crate) struct Launcher(pub(crate) Start);

impl Global for Launcher {}

pub(crate) fn run(
    _name: &str,
    workspace: &mut Workspace,
    _window: &mut Window,
    cx: &mut Context,
) -> super::Done {
    let Some(editor) = workspace.active_item_as::<Editor>(cx) else {
        return super::done();
    };
    let Some(args) = arguments(&editor, cx) else {
        return super::done();
    };
    let start = cx
        .try_global::<Launcher>()
        .map(|launcher| launcher.0.clone())
        .unwrap_or_else(|| Arc::new(start_process));
    let program = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("tessera"));
    if let Err(error) = start(&program, &args) {
        log::error!("starting a new instance: {error}");
    }
    super::done()
}

/// The new instance's arguments for the active document (`Notepad_plus.cpp:5123-5166`): none for
/// an untitled or unsaved one, which Notepad++ leaves where it is.
fn arguments(editor: &gpui::Entity<Editor>, cx: &mut Context) -> Option<Vec<String>> {
    let buffer = editor.read(cx).buffer().read(cx).as_singleton()?;
    let read = buffer.read(cx);
    if read.has_unsaved_edits() {
        return None;
    }
    let path = read.file()?.as_local()?.abs_path(cx);
    let lang = crate::documents::global(cx)
        .and_then(|documents| documents.language(buffer.entity_id()))
        .filter(|lang| *lang != npp_core::formats::langs::LangType::User)
        .map(|lang| lang.lang_name());
    let (row, column) = editor.update(cx, |editor, cx| {
        let display = editor.display_snapshot(cx);
        let caret = editor.selections.newest::<text::Point>(&display).head();
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let start = text::Point::new(caret.row, 0);
        let line: String = snapshot.text_for_range(start..caret).collect();
        // `getCurrentColumnNumber` (`SCI_GETCOLUMN`, `:5163`): a display column, which the new
        // instance's `-c` finds again (`SCI_FINDCOLUMN`, `:7175-7179`).
        (caret.row, display_column(&line))
    });
    Some(npp_core::command_line::new_instance(
        &path.to_string_lossy(),
        lang,
        row + 1,
        column as u32 + 1,
    ))
}

/// `SCI_GETCOLUMN`: the display column at the end of `line`, tabs to `TAB` stops; the inverse
/// of `cli_server`'s `SCI_FINDCOLUMN`. It walks whole characters, so a multibyte one is a column.
fn display_column(line: &str) -> usize {
    use crate::cli_server::TAB;
    line.chars().fold(0, |at, c| {
        if c == '\t' {
            (at / TAB + 1) * TAB
        } else {
            at + 1
        }
    })
}

/// Starts `program` with `args`, the macOS way: inside an app bundle, `open -n` starts a new
/// instance of the bundle; otherwise the same executable (`-multiInst` keeps it a second one).
fn start_process(program: &Path, args: &[String]) -> std::io::Result<()> {
    let bundle = program.ancestors().find(|ancestor| {
        ancestor
            .extension()
            .is_some_and(|extension| extension == "app")
    });
    let mut command = match bundle {
        Some(bundle) => {
            let mut open = std::process::Command::new("/usr/bin/open");
            open.arg("-n").arg(bundle).arg("--args");
            open
        }
        None => std::process::Command::new(program),
    };
    let mut child = command.args(args).spawn()?;
    // Reaped on its own thread, so no zombie is left while this instance runs.
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// Preferences' multi-instance setting (VIEW-INST-2, `npp_core::multi_inst`).
pub(crate) fn multi_inst(cx: &App) -> npp_core::multi_inst::MultiInst {
    cx.try_global::<crate::preferences::Preferences>()
        .map(|preferences| npp_core::multi_inst::MultiInst::read(&preferences.config))
        .unwrap_or(npp_core::multi_inst::MultiInst::Mono)
}

/// Whether a later launch or a Finder open makes a new window, as Notepad++'s "Always in
/// multi-instance mode" makes a new instance (`winmain.cpp:841-849`, `:871`).
pub(crate) fn launch_is_new_instance(cx: &App) -> bool {
    multi_inst(cx).launch_is_new_instance()
}

/// `isEmptyNpp` (`NppIO.cpp:2884-2890`): every view holds at most one tab, an untitled one with
/// no edit.
pub(crate) fn is_empty(workspace: &Workspace, cx: &App) -> bool {
    workspace.panes().iter().all(|pane| {
        let pane = pane.read(cx);
        pane.items_len() <= 1
            && pane
                .items()
                .all(|item| item.project_path(cx).is_none() && !item.is_dirty(cx))
    })
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use gpui::TestAppContext;

    use super::super::file::tests::{run, window_with_files};

    type Started = Arc<Mutex<Vec<Vec<String>>>>;

    /// `SCI_GETCOLUMN`: a tab goes to its stop and a multibyte character is one column.
    #[test]
    fn the_display_column_counts_characters_and_tab_stops() {
        assert_eq!(super::display_column("é\t"), 4);
        assert_eq!(super::display_column("é\tz"), 5);
        assert_eq!(super::display_column(""), 0);
        assert_eq!(super::display_column("日本"), 2);
    }

    fn record(cx: &mut TestAppContext) -> Started {
        let started: Started = Arc::default();
        let into = started.clone();
        cx.update(|cx| {
            cx.set_global(super::Launcher(Arc::new(move |_, args| {
                into.lock().expect("lock").push(args.to_vec());
                Ok(())
            })))
        });
        started
    }

    /// Notepad_plus.cpp:5121-5175: a saved document starts a new instance on its file, with its
    /// caret's line and display column, a tab counted to its stop (`SCI_GETCOLUMN`, `:5163`);
    /// Move keeps it here until an instance can confirm (VIEW-INST-1).
    #[gpui::test]
    async fn a_new_instance_starts_on_the_document(cx: &mut TestAppContext) {
        let (window, workspace) = window_with_files(cx, &[("a.txt", "one\n\ttwo")]).await;
        let started = record(cx);
        let editor = super::super::file::tests::active_editor(cx, &workspace);
        window
            .update(cx, |_, window, cx| {
                editor.update(cx, |editor, cx| {
                    editor.change_selections(Default::default(), window, cx, |s| {
                        s.select_ranges([text::Point::new(1, 2)..text::Point::new(1, 2)])
                    })
                })
            })
            .expect("window");
        run(cx, window, &workspace, "IDM_VIEW_LOAD_IN_NEW_INSTANCE");
        run(cx, window, &workspace, "IDM_VIEW_GOTO_NEW_INSTANCE");
        let started = started.lock().expect("lock").clone();
        assert_eq!(started.len(), 2);
        assert_eq!(started[0][..3], ["/root/a.txt", "-multiInst", "-nosession"]);
        assert_eq!(started[0][started[0].len() - 2..], ["-n2", "-c6"]);
        assert_eq!(
            super::super::file::tests::tabs(cx, &workspace).len(),
            1,
            "Move keeps the document"
        );
    }

    /// `winmain.cpp:841-849`, `:871` (VIEW-INST-2): under "Always in multi-instance mode" a
    /// Finder open is a launch of its own, a new window; mono-instance hands it to the front one.
    #[gpui::test]
    async fn a_finder_open_makes_a_window_when_always_multi_instance(cx: &mut TestAppContext) {
        let folder = tempfile::tempdir().expect("folder");
        let root = folder.path().canonicalize().expect("real");
        let (x, y, z) = (root.join("x.txt"), root.join("y.txt"), root.join("z.txt"));
        for path in [&x, &y, &z] {
            std::fs::write(path, "text").expect("seed");
        }
        let (_, _) = super::super::file::tests::window_on_disk(cx, std::slice::from_ref(&x)).await;
        let app_state = cx
            .update(|cx| workspace::AppState::try_global(cx))
            .expect("app state");
        let count = |cx: &mut TestAppContext| {
            cx.update(|cx| {
                cx.windows()
                    .into_iter()
                    .filter_map(|window| window.downcast::<workspace::MultiWorkspace>())
                    .count()
            })
        };
        cx.update(|cx| crate::open_in_front_window(vec![y], app_state.clone(), cx));
        cx.run_until_parked();
        assert_eq!(count(cx), 1, "mono-instance: the front window");
        cx.update(|cx| {
            cx.global_mut::<crate::preferences::Preferences>().change(
                "multiInst",
                Some("setting"),
                "2",
            );
        });
        cx.update(|cx| crate::open_in_front_window(vec![z], app_state, cx));
        for _ in 0..200 {
            cx.run_until_parked();
            if count(cx) == 2 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(count(cx), 2, "a new window");
    }

    /// Notepad_plus.cpp:5125: an untitled or unsaved document starts nothing.
    #[gpui::test]
    async fn an_unsaved_document_starts_nothing(cx: &mut TestAppContext) {
        let (window, workspace) = window_with_files(cx, &[("a.txt", "a")]).await;
        let started = record(cx);
        let editor = super::super::file::tests::active_editor(cx, &workspace);
        window
            .update(cx, |_, window, cx| {
                editor.update(cx, |editor, cx| editor.insert("x", window, cx))
            })
            .expect("window");
        run(cx, window, &workspace, "IDM_VIEW_LOAD_IN_NEW_INSTANCE");
        assert!(started.lock().expect("lock").is_empty());
    }
}
