//! Notepad++'s app and window flags at launch (docs/spec/11-cli-and-launch.md, CLI-APP-2), applied
//! in the order `Notepad_plus_Window::init` applies them (`Notepad_plus_Window.cpp:80-452`).
//! [`init`] keeps the run's command line before anything reads it; [`after_launch`] acts once the
//! first window is up, its session restored and `-n`, `-c` and `-l` applied.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use editor::{Editor, MultiBufferOffset};
use gpui::{App, AsyncApp, Global, Window, WindowHandle};
use npp_core::command_line::CommandLine;
use workspace::{MultiWorkspace, Workspace};

/// The run's command line and when the process started.
pub(crate) struct Launch {
    line: CommandLine,
    started: Instant,
}

impl Global for Launch {}

/// How long the launch waits for the command line's files to open before acting on the front
/// document anyway.
const OPEN_LIMIT: Duration = Duration::from_secs(10);
const OPEN_POLL: Duration = Duration::from_millis(25);

/// Keeps `line` for the run (called before the first window, the plugins and the localization).
pub(crate) fn init(line: &CommandLine, started: Instant, cx: &mut App) {
    cx.set_global(Launch {
        line: line.clone(),
        started,
    });
}

/// The run's command line; none in tests that do not set it.
pub(crate) fn flags(cx: &App) -> Option<&CommandLine> {
    cx.try_global::<Launch>().map(|launch| &launch.line)
}

/// Applies the flags that act on the first window, `opened` being when it came up and
/// `restored` when its session was restored.
pub(crate) async fn after_launch(opened: Instant, restored: Instant, cx: &mut AsyncApp) {
    let _ = (opened, restored);
    let Some(line) = cx.update(|cx| flags(cx).cloned()) else {
        return;
    };
    let Some(front) = cx.update(|cx| front_window(cx)) else {
        return;
    };
    if line.position.is_some() {
        wait_for_files(&line.files, front, cx).await;
    }
    front
        .update(cx, |multi, window, cx| {
            let workspace = multi.workspace().clone();
            workspace.update(cx, |workspace, cx| apply(&line, workspace, window, cx));
        })
        .ok();
}

/// The flags that act on the front window's active document, once it is open.
fn apply(
    line: &CommandLine,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut gpui::Context<Workspace>,
) {
    if let Some(position) = line.position
        && let Some(editor) = workspace.active_item_as::<Editor>(cx)
    {
        go_to_position(&editor, position, window, cx);
    }
}

fn front_window(cx: &App) -> Option<WindowHandle<MultiWorkspace>> {
    cx.windows()
        .into_iter()
        .find_map(|window| window.downcast::<MultiWorkspace>())
}

/// Waits until each of `files` that is a file on disk is open in `window`, up to [`OPEN_LIMIT`]:
/// the first window opens them after it comes up (VIEW-OPEN-1).
async fn wait_for_files(files: &[String], window: WindowHandle<MultiWorkspace>, cx: &mut AsyncApp) {
    let wanted: Vec<PathBuf> = files
        .iter()
        .filter_map(|file| std::fs::canonicalize(file).ok())
        .filter(|path| path.is_file())
        .collect();
    let deadline = Instant::now() + OPEN_LIMIT;
    while Instant::now() < deadline {
        let open = window
            .read_with(cx, |multi, cx| {
                let open: Vec<PathBuf> = multi
                    .workspace()
                    .read(cx)
                    .items_of_type::<Editor>(cx)
                    .filter_map(|editor| editor.read(cx).buffer().read(cx).as_singleton())
                    .filter_map(|buffer| Some(buffer.read(cx).file()?.as_local()?.abs_path(cx)))
                    .collect();
                wanted.iter().all(|path| open.contains(path))
            })
            .unwrap_or(true);
        if open {
            return;
        }
        cx.background_executor().timer(OPEN_POLL).await;
    }
}

/// `-p` (`Notepad_plus.cpp:7160-7169`): the caret goes to the byte offset of the document as
/// Notepad++ holds it, its own line endings counted, on the character start at or after it.
/// A later launch's `-p` reaches a running app through `tessera-cli` (`COPYDATA_PARAMS`,
/// `NppBigSwitch.cpp:941`), for each file it opens.
pub(crate) fn go_to_position(
    editor: &gpui::Entity<Editor>,
    position: u64,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(buffer) = editor.read(cx).buffer().read(cx).as_singleton() else {
        return;
    };
    let (_, _, view, to_view) = super::document_view(&buffer, cx);
    let at = npp_core::command_line::caret_position(&view, position);
    let len = buffer.read(cx).len();
    let Some(offset) = npp_core::doc::lf_offset(to_view, len, at) else {
        return;
    };
    editor.update(cx, |editor, cx| {
        let offset = MultiBufferOffset(offset);
        editor.change_selections(
            editor::SelectionEffects::scroll(editor::scroll::Autoscroll::center()),
            window,
            cx,
            |selections| selections.select_ranges([offset..offset]),
        );
    });
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;

    use super::super::file::tests::{active_editor, window_with_files};

    fn line(args: &[&str]) -> npp_core::command_line::CommandLine {
        npp_core::command_line::parse(args.iter().map(|arg| arg.to_string()))
    }

    fn apply(
        cx: &mut TestAppContext,
        window: gpui::WindowHandle<workspace::MultiWorkspace>,
        workspace: &gpui::Entity<workspace::Workspace>,
        args: &[&str],
    ) {
        let line = line(args);
        window
            .update(cx, |_, window, cx| {
                workspace.update(cx, |workspace, cx| {
                    super::apply(&line, workspace, window, cx)
                })
            })
            .expect("window");
        cx.run_until_parked();
    }

    fn caret(cx: &mut TestAppContext, workspace: &gpui::Entity<workspace::Workspace>) -> usize {
        let editor = active_editor(cx, workspace);
        editor.update(cx, |editor, cx| {
            let display = editor.display_snapshot(cx);
            editor
                .selections
                .newest::<editor::MultiBufferOffset>(&display)
                .head()
                .0
        })
    }

    /// `-p` (`Notepad_plus.cpp:7160-7169`): a byte offset of the document, onto the next
    /// character start, past the end to the end.
    #[gpui::test]
    async fn position_puts_the_caret_on_a_character(cx: &mut TestAppContext) {
        let (window, workspace) = window_with_files(cx, &[("a.txt", "aé\nbc")]).await;
        apply(cx, window, &workspace, &["-p2"]);
        assert_eq!(caret(cx, &workspace), 3, "inside é goes after it");
        apply(cx, window, &workspace, &["-p4"]);
        assert_eq!(caret(cx, &workspace), 4);
        apply(cx, window, &workspace, &["-p99"]);
        assert_eq!(caret(cx, &workspace), 6);
    }
}
