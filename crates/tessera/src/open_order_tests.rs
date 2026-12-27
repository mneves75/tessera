//! VIEW-OPEN-1 rule 5: several files open as tabs in the order given, whatever order their loads
//! finish in (`loadCommandlineParams`, `Notepad_plus.cpp:7141-7146`; `fileOpen`,
//! `NppIO.cpp:2400-2404`; the drop loop, `Notepad_plus.cpp:4754-4761`). Each path that opens
//! several files is driven with a large first file and a small second one, so the second's load
//! finishes first.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use gpui::{TestAppContext, WindowHandle};
use workspace::{AppState, MultiWorkspace};

/// Large enough that its load ends well after a two-byte file's.
const LARGE: usize = 40 << 20;

struct Files {
    _dir: tempfile::TempDir,
    a: PathBuf,
    b: PathBuf,
}

/// `a.txt`, large, and `b.txt`, small; `a` sorts first, so an order by name is no help.
fn files() -> Files {
    let dir = tempfile::tempdir().expect("folder");
    let root = dir.path().canonicalize().expect("canonical");
    let (a, b) = (root.join("a.txt"), root.join("b.txt"));
    std::fs::write(&a, "a\n".repeat(LARGE / 2)).expect("seed a");
    std::fs::write(&b, b"b\n").expect("seed b");
    Files { _dir: dir, a, b }
}

fn last_window(cx: &mut TestAppContext) -> WindowHandle<MultiWorkspace> {
    cx.update(|cx| cx.windows().last()?.downcast::<MultiWorkspace>())
        .expect("a workspace window")
}

fn app_state(cx: &mut TestAppContext) -> Arc<AppState> {
    cx.update(|cx| AppState::global(cx))
}

/// The files of `window`'s active pane, in tab order.
fn tab_paths(window: WindowHandle<MultiWorkspace>, cx: &mut TestAppContext) -> Vec<PathBuf> {
    window
        .read_with(cx, |multi, cx| {
            let workspace = multi.workspace().read(cx);
            let project = workspace.project().read(cx);
            workspace
                .active_pane()
                .read(cx)
                .items()
                .filter_map(|item| item.project_path(cx))
                .filter_map(|path| project.absolute_path(&path, cx))
                .collect()
        })
        .expect("window")
}

/// The tabs once `window` shows `count` of them, after nothing is left to run.
fn tabs(
    window: WindowHandle<MultiWorkspace>,
    count: usize,
    cx: &mut TestAppContext,
) -> Vec<PathBuf> {
    for _ in 0..3000 {
        cx.run_until_parked();
        if tab_paths(window, cx).len() >= count {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    cx.run_until_parked();
    tab_paths(window, cx)
}

fn active_path(window: WindowHandle<MultiWorkspace>, cx: &mut TestAppContext) -> Option<PathBuf> {
    window
        .read_with(cx, |multi, cx| {
            let workspace = multi.workspace().read(cx);
            let path = workspace.active_item(cx)?.project_path(cx)?;
            workspace.project().read(cx).absolute_path(&path, cx)
        })
        .expect("window")
}

/// A window holding `open.txt`, the one the later opens go into.
async fn front(
    cx: &mut TestAppContext,
) -> (tempfile::TempDir, PathBuf, WindowHandle<MultiWorkspace>) {
    let (folder, path, window, _buffer) = crate::tests::one_document("open.txt", b"o\n", cx).await;
    (folder, path, window)
}

#[gpui::test]
async fn the_launch_opens_the_files_in_the_order_given(cx: &mut TestAppContext) {
    let app_state = crate::tests::real_app_state(cx);
    let f = files();
    cx.update(|cx| crate::open_in_new_window(vec![f.a.clone(), f.b.clone()], app_state, cx))
        .await
        .expect("window");
    let window = last_window(cx);
    assert_eq!(tabs(window, 2, cx), [f.a.clone(), f.b.clone()]);
    assert_eq!(
        active_path(window, cx),
        Some(f.b.clone()),
        "the last one given"
    );
}

/// `application:openFiles:` (Finder's Open With, a drop on the Dock icon) into the front window.
#[gpui::test]
async fn finder_opens_the_files_in_the_order_given(cx: &mut TestAppContext) {
    let (_folder, open, window) = front(cx).await;
    let f = files();
    let app_state = app_state(cx);
    cx.update(|cx| crate::open_in_front_window(vec![f.a.clone(), f.b.clone()], app_state, cx));
    assert_eq!(tabs(window, 3, cx), [open, f.a.clone(), f.b.clone()]);
}

#[gpui::test]
async fn file_open_opens_the_files_in_the_order_chosen(cx: &mut TestAppContext) {
    let (_folder, open, window) = front(cx).await;
    let f = files();
    let id = npp_core::menu::commands()
        .into_iter()
        .map(|(_, _, id)| id)
        .find(|id| id.name == "IDM_FILE_OPEN")
        .expect("File > Open");
    window
        .update(cx, |multi, window, cx| {
            multi.workspace().update(cx, |workspace, cx| {
                crate::menus::run(workspace, id, window, cx)
            })
        })
        .expect("window");
    cx.run_until_parked();
    assert!(cx.did_prompt_for_paths(), "the open panel");
    let chosen = vec![f.a.clone(), f.b.clone()];
    cx.simulate_path_prompt_response(move |_| Some(chosen));
    assert_eq!(tabs(window, 3, cx), [open, f.a.clone(), f.b.clone()]);
}

/// Files dropped on the window's pane (Zed's `Pane::handle_external_paths_drop`).
#[gpui::test]
async fn a_drop_opens_the_files_in_the_order_dropped(cx: &mut TestAppContext) {
    let (_folder, open, window) = front(cx).await;
    let f = files();
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    visual.update(|window, cx| window.draw(cx).clear(cx));
    let size = visual.update(|window, _| window.viewport_size());
    let position = gpui::point(size.width * 0.6, size.height * 0.5);
    visual.simulate_event(gpui::FileDropEvent::Entered {
        position,
        paths: gpui::ExternalPaths([f.a.clone(), f.b.clone()].into_iter().collect()),
    });
    visual.simulate_event(gpui::FileDropEvent::Submit { position });
    assert_eq!(tabs(window, 3, cx), [open, f.a.clone(), f.b.clone()]);
}

fn cli_open(paths: Vec<PathBuf>, cx: &mut TestAppContext) -> tessera_cli::Reply {
    let app_state = app_state(cx);
    let task = cx.spawn(async move |mut cx| {
        let request = tessera_cli::Request::Open {
            paths,
            line: None,
            column: None,
            language: None,
            read_only: false,
            new_window: false,
            wait: false,
            no_session: false,
            params: Default::default(),
        };
        crate::cli_server::handle(request, app_state, &mut cx).await
    });
    for _ in 0..3000 {
        cx.run_until_parked();
        if task.is_ready() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    cx.foreground_executor().block_on(task)
}

/// `tessera-cli open a b`; then opening one of them again activates its tab where it is
/// (VIEW-OPEN-1 rule 1).
#[gpui::test]
async fn tessera_cli_opens_the_files_in_the_order_given(cx: &mut TestAppContext) {
    let (_folder, open, window) = front(cx).await;
    let f = files();
    let reply = cli_open(vec![f.a.clone(), f.b.clone()], cx);
    assert_eq!(reply.error, None);
    let order = [open.clone(), f.a.clone(), f.b.clone()];
    assert_eq!(tabs(window, 3, cx), order);

    let reply = cli_open(vec![f.a.clone()], cx);
    assert_eq!(reply.error, None);
    assert_eq!(tabs(window, 3, cx), order, "an open file keeps its place");
    assert_eq!(active_path(window, cx), Some(f.a.clone()));
    let app_state = app_state(cx);
    let first: &Path = &open;
    cx.update(|cx| crate::open_in_front_window(vec![first.to_owned()], app_state, cx));
    assert_eq!(tabs(window, 3, cx), order, "an open file keeps its place");
    assert_eq!(active_path(window, cx), Some(open));
}

#[gpui::test]
async fn new_tabs_append_when_an_earlier_tab_is_active(cx: &mut TestAppContext) {
    let (_folder, first, window) = front(cx).await;
    let second = first.with_file_name("second.txt");
    let third = first.with_file_name("third.txt");
    std::fs::write(&second, b"second\n").expect("seed second");
    std::fs::write(&third, b"third\n").expect("seed third");
    assert_eq!(cli_open(vec![second.clone()], cx).error, None);
    assert_eq!(cli_open(vec![first.clone()], cx).error, None);
    assert_eq!(active_path(window, cx), Some(first.clone()));

    let id = npp_core::menu::commands()
        .into_iter()
        .map(|(_, _, id)| id)
        .find(|id| id.name == "IDM_FILE_NEW")
        .expect("File > New");
    window
        .update(cx, |multi, window, cx| {
            multi.workspace().update(cx, |workspace, cx| {
                crate::menus::run(workspace, id, window, cx);
            });
        })
        .expect("window");
    for _ in 0..400 {
        cx.run_until_parked();
        if tab_count(window, cx) == 3 {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(tab_count(window, cx), 3);
    assert_eq!(active_path(window, cx), None);
    assert!(
        window
            .read_with(cx, |multi, cx| {
                let pane = multi.workspace().read(cx).active_pane().read(cx);
                pane.items()
                    .next_back()
                    .is_some_and(|item| item.project_path(cx).is_none())
            })
            .expect("window"),
        "File > New puts the untitled tab last"
    );

    assert_eq!(cli_open(vec![first.clone()], cx).error, None);
    assert_eq!(cli_open(vec![third.clone()], cx).error, None);
    assert_eq!(tabs(window, 3, cx), [first, second, third]);
    assert!(
        window
            .read_with(cx, |multi, cx| {
                let pane = multi.workspace().read(cx).active_pane().read(cx);
                let active = pane.active_item().map(|item| item.item_id());
                pane.items().next_back().map(|item| item.item_id()) == active
            })
            .expect("window"),
        "Open puts the new active file after the untitled tab"
    );
}

/// VIEW-OPEN-1 rule 3 (`loadBufferIntoView`, `Notepad_plus.cpp:4930-4953`): a window whose only
/// tab is a clean "new 1", and a small file to open into it.
async fn lone_new_1(
    cx: &mut TestAppContext,
) -> (tempfile::TempDir, PathBuf, WindowHandle<MultiWorkspace>) {
    let app_state = crate::tests::real_app_state(cx);
    let dir = tempfile::tempdir().expect("folder");
    let file = dir.path().canonicalize().expect("canonical").join("f.txt");
    std::fs::write(&file, b"f\n").expect("seed");
    cx.update(|cx| crate::open_in_new_window(Vec::new(), app_state, cx))
        .await
        .expect("window");
    let window = last_window(cx);
    for _ in 0..300 {
        cx.run_until_parked();
        if tab_count(window, cx) == 1 {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(tab_count(window, cx), 1, "new 1");
    (dir, file, window)
}

fn tab_count(window: WindowHandle<MultiWorkspace>, cx: &mut TestAppContext) -> usize {
    window
        .read_with(cx, |multi, cx| {
            multi
                .workspace()
                .read(cx)
                .active_pane()
                .read(cx)
                .items_len()
        })
        .expect("window")
}

/// The window's only tab is `file`'s: the untitled document it replaced is gone.
fn only(window: WindowHandle<MultiWorkspace>, file: &Path, cx: &mut TestAppContext) {
    assert_eq!(tabs(window, 1, cx), [file.to_owned()]);
    assert_eq!(tab_count(window, cx), 1, "new 1 closed");
}

#[gpui::test]
async fn finder_replaces_a_lone_clean_new_1(cx: &mut TestAppContext) {
    let (_dir, file, window) = lone_new_1(cx).await;
    let app_state = app_state(cx);
    cx.update(|cx| crate::open_in_front_window(vec![file.clone()], app_state, cx));
    only(window, &file, cx);
}

#[gpui::test]
async fn tessera_cli_replaces_a_lone_clean_new_1(cx: &mut TestAppContext) {
    let (_dir, file, window) = lone_new_1(cx).await;
    assert_eq!(cli_open(vec![file.clone()], cx).error, None);
    only(window, &file, cx);
}

#[gpui::test]
async fn file_open_replaces_a_lone_clean_new_1(cx: &mut TestAppContext) {
    let (_dir, file, window) = lone_new_1(cx).await;
    let id = npp_core::menu::commands()
        .into_iter()
        .map(|(_, _, id)| id)
        .find(|id| id.name == "IDM_FILE_OPEN")
        .expect("File > Open");
    window
        .update(cx, |multi, window, cx| {
            multi.workspace().update(cx, |workspace, cx| {
                crate::menus::run(workspace, id, window, cx)
            })
        })
        .expect("window");
    cx.run_until_parked();
    let chosen = vec![file.clone()];
    cx.simulate_path_prompt_response(move |_| Some(chosen));
    only(window, &file, cx);
}

/// File > New is the one caller that keeps the untitled document (`dontClose`,
/// `NppIO.cpp:2421`); an edited "new 1" is never replaced (`buf->isDirty()`,
/// `Notepad_plus.cpp:4936`).
#[gpui::test]
async fn new_keeps_a_lone_new_1(cx: &mut TestAppContext) {
    let (_dir, _file, window) = lone_new_1(cx).await;
    let new = npp_core::menu::commands()
        .into_iter()
        .map(|(_, _, id)| id)
        .find(|id| id.name == "IDM_FILE_NEW")
        .expect("File > New");
    window
        .update(cx, |multi, window, cx| {
            multi.workspace().update(cx, |workspace, cx| {
                crate::menus::run(workspace, new, window, cx)
            })
        })
        .expect("window");
    for _ in 0..300 {
        cx.run_until_parked();
        if tab_count(window, cx) == 2 {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(tab_count(window, cx), 2, "new 1 and new 2");
}

#[gpui::test]
async fn a_dirty_new_1_keeps_its_tab(cx: &mut TestAppContext) {
    let (_dir, file, edited) = lone_new_1(cx).await;
    edited
        .update(cx, |multi, window, cx| {
            let editor = multi
                .workspace()
                .read(cx)
                .active_item_as::<editor::Editor>(cx)
                .expect("new 1");
            editor.update(cx, |editor, cx| editor.insert("draft", window, cx));
        })
        .expect("window");
    assert_eq!(cli_open(vec![file.clone()], cx).error, None);
    let opened = tabs(edited, 1, cx);
    assert_eq!(opened, std::slice::from_ref(&file));
    assert_eq!(
        tab_count(edited, cx),
        2,
        "the edited new 1 stays beside the file"
    );
}
