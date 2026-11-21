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
    /// Set once [`after_launch`] is done: a plugin started later is not part of the launch.
    ended: bool,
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
        ended: false,
    });
}

/// The run's command line; none in tests that do not set it.
pub(crate) fn flags(cx: &App) -> Option<&CommandLine> {
    cx.try_global::<Launch>().map(|launch| &launch.line)
}

/// `-pluginMessage=`'s text for a plugin run that starts now, while the launch lasts: Notepad++
/// sends it to the plugins it loads at start (`Notepad_plus_Window.cpp:113-120`).
pub(crate) fn launch_plugin_message(cx: &App) -> Option<String> {
    let launch = cx.try_global::<Launch>().filter(|launch| !launch.ended)?;
    launch.line.plugin_message.clone()
}

/// Applies the flags that act on the first window, `opened` being when it came up and
/// `restored` when its session was restored.
pub(crate) async fn after_launch(opened: Instant, restored: Instant, cx: &mut AsyncApp) {
    let Some((line, started)) = cx.update(|cx| {
        cx.try_global::<Launch>()
            .map(|launch| (launch.line.clone(), launch.started))
    }) else {
        return;
    };
    let Some(front) = cx.update(|cx| front_window(cx)) else {
        end_launch(cx);
        return;
    };
    // The document flags act on the files the command line opens, and the loading time counts
    // their opening as Notepad++'s `loadCommandlineParams` (`Notepad_plus_Window.cpp:323-327`).
    if line.position.is_some() || line.loading_time || line.export_function_list || line.quick_print
    {
        wait_for_files(&line.files, front, cx).await;
    }
    front
        .update(cx, |multi, window, cx| {
            let workspace = multi.workspace().clone();
            workspace.update(cx, |workspace, cx| apply(&line, workspace, window, cx));
        })
        .ok();
    let handled = Instant::now();
    // Notepad_plus_Window.cpp:419-429. Plugins start in their own processes beside the first
    // window (PLUG-RUN-1), so the launch spends no time loading them.
    if line.loading_time {
        let text = npp_core::command_line::loading_time(
            opened.saturating_duration_since(started),
            Duration::ZERO,
            restored.saturating_duration_since(opened),
            handled.saturating_duration_since(restored),
        );
        let answer = front.update(cx, |_, window, cx| {
            window.prompt(
                gpui::PromptLevel::Info,
                npp_core::command_line::LOADING_TIME_TITLE,
                Some(&text),
                &["OK"],
                cx,
            )
        });
        if let Ok(answer) = answer {
            answer.await.ok();
        }
    }
    // Notepad_plus_Window.cpp:431-434: `--help` opens ? > Command Line Arguments...
    if line.help {
        front
            .update(cx, |multi, window, cx| {
                multi.workspace().clone().update(cx, |workspace, cx| {
                    if let Some(done) = super::run("IDM_CMDLINEARGUMENTS", workspace, window, cx) {
                        done.detach();
                    }
                })
            })
            .ok();
    }
    // NPPM_INTERNAL_EXPORTFUNCLISTANDQUIT (`NppBigSwitch.cpp:788-797`), then File > Exit.
    if line.export_function_list {
        let job = front
            .read_with(cx, |multi, cx| {
                let editor = multi.workspace().read(cx).active_item_as::<Editor>(cx)?;
                crate::panels::function_list::export(&editor, cx)
            })
            .ok()
            .flatten();
        if let Some((out, json)) = job {
            let json = json.await;
            let written = cx
                .background_executor()
                .spawn(async move { write_export(&out, json.as_bytes()) })
                .await;
            if let Err(error) = written {
                log::error!("-export=functionList: {error}");
            }
        }
        end_launch(cx);
        quit(cx);
        return;
    }
    // NPPM_INTERNAL_PRNTANDQUIT (`NppBigSwitch.cpp:800-805`): Print Now, then File > Exit.
    if line.quick_print {
        front
            .update(cx, |multi, _, cx| {
                multi.workspace().clone().update(cx, |workspace, cx| {
                    super::print::print_now_and_wait(workspace, cx)
                })
            })
            .ok();
        end_launch(cx);
        quit(cx);
        return;
    }
    end_launch(cx);
}

/// The export goes to disk through safe_save (ENC-SAVE-1), over a file already there as
/// Notepad++'s `std::ofstream` replaces it.
fn write_export(path: &std::path::Path, bytes: &[u8]) -> Result<(), safe_save::SaveError> {
    let binding = safe_save::FileBinding::destination(path)?;
    safe_save::write_atomically(path, bytes, &binding).map(drop)
}

#[cfg(test)]
thread_local! {
    /// How many times the launch quit, in place of quitting the tests.
    static QUITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn quit(_: &mut AsyncApp) {
    QUITS.with(|quits| quits.set(quits.get() + 1));
}

/// File > Exit (`IDM_FILE_EXIT`), as Notepad++ posts it after exporting or printing.
#[cfg(not(test))]
fn quit(cx: &mut AsyncApp) {
    cx.update(|cx| crate::menus::quit(&crate::menus::Quit, cx));
}

fn end_launch(cx: &mut AsyncApp) {
    cx.update(|cx| {
        if cx.has_global::<Launch>() {
            cx.global_mut::<Launch>().ended = true;
        }
    });
}

/// The flags that act on the front window's active document, once it is open.
fn apply(
    line: &CommandLine,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut gpui::Context<Workspace>,
) {
    // Notepad_plus_Window.cpp:129-132: both `-x` and `-y`, or neither (`isPointValid`).
    if let (Some(x), Some(y)) = (line.x, line.y) {
        move_window(window, x, y);
    }
    // Notepad_plus_Window.cpp:181-182: View > Always on Top, as its menu item does.
    if line.always_on_top
        && let Some(done) = super::run("IDM_VIEW_ALWAYSONTOP", workspace, window, cx)
    {
        done.detach();
    }
    if let Some(position) = line.position
        && let Some(editor) = workspace.active_item_as::<Editor>(cx)
    {
        go_to_position(&editor, position, window, cx);
    }
}

#[cfg(test)]
thread_local! {
    /// The window moves the tests asked for, in place of AppKit.
    static MOVED: std::cell::RefCell<Vec<(i32, i32)>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(test)]
fn move_window(_: &Window, x: i32, y: i32) {
    MOVED.with(|moved| moved.borrow_mut().push((x, y)));
}

/// `-x` and `-y` (`::MoveWindow`, `Notepad_plus_Window.cpp:131`): the window's top-left corner at
/// `x`, `y` from the top-left of the main screen, its size kept. Windows counts screen pixels from
/// that corner; AppKit counts points up from the bottom-left (`-[NSWindow
/// setFrameTopLeftPoint:]`), so `y` is measured down from the main screen's top.
#[cfg(not(test))]
fn move_window(window: &Window, x: i32, y: i32) {
    use objc2::encode::{Encode, Encoding};
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Point {
        x: f64,
        y: f64,
    }
    // SAFETY: the layout of CGPoint on 64-bit macOS, with its Objective-C name.
    unsafe impl Encode for Point {
        const ENCODING: Encoding = Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Size {
        width: f64,
        height: f64,
    }
    // SAFETY: the layout of CGSize on 64-bit macOS, with its Objective-C name.
    unsafe impl Encode for Size {
        const ENCODING: Encoding = Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]);
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Rect {
        origin: Point,
        size: Size,
    }
    // SAFETY: the layout of CGRect on 64-bit macOS, with its Objective-C name.
    unsafe impl Encode for Rect {
        const ENCODING: Encoding = Encoding::Struct("CGRect", &[Point::ENCODING, Size::ENCODING]);
    }

    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return;
    };
    // SAFETY: AppKit calls on the main thread with the argument types their selectors declare;
    // the view is GPUI's live NSView for `window`. `+[NSScreen screens]`' first screen is the
    // one with the menu bar, whose bottom-left is the origin of the screen coordinates.
    unsafe {
        let view = handle.ns_view.as_ptr().cast::<AnyObject>();
        let ns_window: *mut AnyObject = msg_send![view, window];
        let screens: *mut AnyObject = msg_send![class!(NSScreen), screens];
        let (Some(ns_window), Some(screens)) = (ns_window.as_ref(), screens.as_ref()) else {
            return;
        };
        let count: usize = msg_send![screens, count];
        if count == 0 {
            return;
        }
        let main: *mut AnyObject = msg_send![screens, objectAtIndex: 0usize];
        let Some(main) = main.as_ref() else {
            return;
        };
        let frame: Rect = msg_send![main, frame];
        let top_left = Point {
            x: f64::from(x),
            y: frame.size.height - f64::from(y),
        };
        let _: () = msg_send![ns_window, setFrameTopLeftPoint: top_left];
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

    /// `-x` and `-y` move the window only together (`isPointValid`, `Notepad_plus_Window.cpp:
    /// 129-132`); `-alwaysOnTop` turns View > Always on Top on (`:181-182`).
    #[gpui::test]
    async fn window_flags_place_the_window_and_keep_it_on_top(cx: &mut TestAppContext) {
        let (window, workspace) = window_with_files(cx, &[("a.txt", "a")]).await;
        apply(cx, window, &workspace, &["-x10"]);
        apply(cx, window, &workspace, &["-x-5", "-y30"]);
        assert_eq!(super::MOVED.with(|moved| moved.take()), [(-5, 30)]);
        let on_top = |cx: &mut TestAppContext| {
            cx.read(|cx| crate::commands::always_on_top(window.window_id(), cx))
        };
        assert!(!on_top(cx));
        apply(cx, window, &workspace, &["-alwaysOnTop"]);
        assert!(on_top(cx));
    }

    /// `-loadingTime` then `--help` (`Notepad_plus_Window.cpp:419-434`): the loading times, and
    /// once they are answered the Command Line Arguments text.
    #[gpui::test]
    async fn loading_time_then_help_are_shown_once_launched(cx: &mut TestAppContext) {
        let (window, _) = window_with_files(cx, &[("a.txt", "a")]).await;
        let now = std::time::Instant::now();
        cx.update(|cx| super::init(&line(&["-loadingTime", "--help"]), now, cx));
        let launched = cx.spawn(async move |mut cx| super::after_launch(now, now, &mut cx).await);
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        cx.run_until_parked();
        let (title, detail) = cx.pending_prompt().expect("the loading times");
        assert_eq!(title, npp_core::command_line::LOADING_TIME_TITLE);
        assert!(
            detail.starts_with("Tessera initialization: 00:00:00."),
            "{detail}"
        );
        cx.simulate_prompt_answer("OK");
        cx.run_until_parked();
        let (title, detail) = cx.pending_prompt().expect("the help");
        assert_eq!(title, "Command Line Arguments");
        assert_eq!(detail, npp_core::about::COMMAND_LINE_HELP);
        cx.simulate_prompt_answer("OK");
        cx.run_until_parked();
        assert!(launched.is_ready());
    }

    /// `-export=functionList` (`NppBigSwitch.cpp:788-797`, panel:174-238): the front document's
    /// function list goes to `<path>.result.json`, over what was there, and the app quits.
    #[gpui::test]
    async fn export_writes_the_function_list_beside_the_file_and_quits(cx: &mut TestAppContext) {
        let source = "class Point:\n    def move(self, dx):\n        pass\n\ndef zeta():\n    pass\n\ndef alpha():\n    pass\n";
        let (_folder, path, _window, _buffer) =
            crate::tests::one_document("shapes.py", source.as_bytes(), cx).await;
        let out = path.with_file_name("shapes.py.result.json");
        std::fs::write(&out, b"old").expect("an earlier export");
        let now = std::time::Instant::now();
        let file = path.to_string_lossy().into_owned();
        cx.update(|cx| super::init(&line(&["-export=functionList", &file]), now, cx));
        let launched = cx.spawn(async move |mut cx| super::after_launch(now, now, &mut cx).await);
        for _ in 0..500 {
            cx.run_until_parked();
            if launched.is_ready() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(launched.is_ready());
        assert_eq!(
            std::fs::read_to_string(&out).expect("written"),
            r#"{"leaves":["zeta()","alpha()"],"nodes":[{"leaves":["move(self, dx)"],"name":"Point"}],"root":"shapes.py"}"#
        );
        assert_eq!(super::QUITS.with(|quits| quits.take()), 1);
    }

    /// `-quickPrint` (`NppBigSwitch.cpp:800-805`): the launch's document goes to the printer
    /// with no dialog, then the app quits.
    #[gpui::test]
    async fn quick_print_prints_the_file_then_quits(cx: &mut TestAppContext) {
        let (_folder, path, _window, _buffer) =
            crate::tests::one_document("a.txt", b"printed\n", cx).await;
        let now = std::time::Instant::now();
        let file = path.to_string_lossy().into_owned();
        cx.update(|cx| super::init(&line(&["-quickPrint", &file]), now, cx));
        let launched = cx.spawn(async move |mut cx| super::after_launch(now, now, &mut cx).await);
        for _ in 0..500 {
            cx.run_until_parked();
            if launched.is_ready() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(launched.is_ready());
        let jobs = super::super::print::PRINTED.with(|printed| printed.take());
        assert_eq!(jobs.len(), 1);
        assert_eq!(
            (jobs[0].title.as_str(), jobs[0].show_dialog),
            ("a.txt", false)
        );
        assert!(jobs[0].text.contains("printed"));
        assert_eq!(super::QUITS.with(|quits| quits.take()), 1);
    }

    /// `-notabbar` hides every tab bar for the run (`NPPM_HIDETABBAR`,
    /// `Notepad_plus_Window.cpp:165-173`), and config.xml's `TabBar hide` is left as it was
    /// (`_forceTabbarVisible`).
    #[gpui::test]
    async fn no_tab_bar_hides_the_tab_bar_for_the_run(cx: &mut TestAppContext) {
        let (window, _) = window_with_files(cx, &[("a.txt", "a")]).await;
        let shown = |cx: &mut TestAppContext| {
            window
                .update(cx, |_, window, cx| {
                    crate::commands::view::shows_tab_bar(window, cx)
                })
                .expect("window")
        };
        assert!(shown(cx));
        cx.update(|cx| super::init(&line(&["-notabbar"]), std::time::Instant::now(), cx));
        assert!(!shown(cx));
    }

    /// `-titleAdd=` (`Notepad_plus.cpp:4387-4392`): " - " and the text after the app's name.
    #[gpui::test]
    async fn title_add_ends_every_title(cx: &mut TestAppContext) {
        let (window, workspace) = window_with_files(cx, &[("a.txt", "a")]).await;
        cx.update(|cx| {
            super::init(
                &line(&["-titleAdd=\"my run\""]),
                std::time::Instant::now(),
                cx,
            )
        });
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        // A switch of document sets the title again.
        workspace.update_in(cx, |workspace, window, cx| {
            editor::Editor::new_file(workspace, &workspace::NewFile, window, cx)
        });
        cx.run_until_parked();
        assert_eq!(
            cx.window_title().as_deref(),
            Some("new 1 - Tessera - my run")
        );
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
