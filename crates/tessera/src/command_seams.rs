//! Ticket 1 of docs/specs/m5-commands/plan.md: probes of the Zed seams the M5 design rests on.
//! Each test states what it shows. A probe that fails is a finding: the design falls back to the
//! plan's rejected alternative (Decisions table), and the probe stays to say so.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use editor::actions::{HandleInput, MoveLeft, MoveRight, MoveToEnd, Newline};
use editor::{Editor, EditorEvent, Inlay, MultiBufferOffset};
use gpui::{
    Entity, Focusable as _, KeyBinding, MenuItem, TestAppContext, VisualTestContext, WindowHandle,
};
use workspace::{MultiWorkspace, NewFile, Save, Workspace, pane::CloseActiveItem};

use crate::menus::NppCommand;

/// What the keystroke observer saw: the key, the action's name, whether a pane editor had focus.
type Seen = Rc<RefCell<Vec<(String, Option<&'static str>, bool)>>>;

/// A workspace window set up as `main` sets Tessera up, holding one untitled editor.
async fn editor_window(
    cx: &mut TestAppContext,
) -> (
    WindowHandle<MultiWorkspace>,
    Entity<Workspace>,
    Entity<Editor>,
) {
    let app_state = crate::tests::real_app_state(cx);
    let project = project::Project::test(app_state.fs.clone(), [], cx).await;
    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project, window, cx));
    let workspace = window
        .read_with(cx, |multi, _| multi.workspace().clone())
        .expect("window");
    new_file(&window, &workspace, cx);
    let editor = workspace
        .read_with(cx, |workspace, cx| workspace.active_item_as::<Editor>(cx))
        .expect("an untitled editor");
    (window, workspace, editor)
}

fn new_file(
    window: &WindowHandle<MultiWorkspace>,
    workspace: &Entity<Workspace>,
    cx: &mut TestAppContext,
) {
    window
        .update(cx, |_, window, cx| {
            workspace.update(cx, |workspace, cx| {
                Editor::new_file(workspace, &NewFile, window, cx)
            })
        })
        .expect("window");
    cx.run_until_parked();
}

/// Sets the text, puts the caret at `caret` and focuses the editor.
fn set_text(editor: &Entity<Editor>, text: &str, caret: usize, cx: &mut VisualTestContext) {
    editor.update_in(cx, |editor, window, cx| {
        editor.set_text(text, window, cx);
        editor.change_selections(Default::default(), window, cx, |s| {
            s.select_ranges([MultiBufferOffset(caret)..MultiBufferOffset(caret)])
        });
        editor
            .buffer()
            .update(cx, |buffer, cx| buffer.finalize_last_transaction(cx));
        window.focus(&editor.focus_handle(cx), cx);
    });
    cx.run_until_parked();
}

fn caret(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> usize {
    editor.update(cx, |editor, cx| {
        let snapshot = editor.display_snapshot(cx);
        editor
            .selections
            .newest::<MultiBufferOffset>(&snapshot)
            .head()
            .0
    })
}

fn text(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> String {
    editor.read_with(cx, |editor, cx| editor.text(cx))
}

fn command(name: &str) -> npp_core::menu::CommandId {
    npp_core::menu::commands()
        .into_iter()
        .map(|(_, _, id)| id)
        .find(|id| id.name == name)
        .expect("a menu command")
}

fn find_action(items: &[MenuItem], wanted: &NppCommand) -> Option<Box<dyn gpui::Action>> {
    items.iter().find_map(|item| match item {
        MenuItem::Action { action, .. } if action.partial_eq(wanted) => Some(action.boxed_clone()),
        MenuItem::Submenu(menu) => find_action(&menu.items, wanted),
        _ => None,
    })
}

/// Shows: a binding of `NppCommand { id }` is the one GPUI finds for that menu item's action
/// (`Keymap::bindings_for_action` compares actions with `partial_eq`, so the id counts, as the
/// macOS menu's key-equivalent lookup needs, `gpui_macos/src/platform.rs:346`), another id's
/// binding is not, and the chord performs the command through Tessera's funnel.
/// Fallback if it fails: `capture_action` per Zed type at the workspace root.
#[gpui::test]
async fn funnel_binding_is_found_for_its_menu_item(cx: &mut TestAppContext) {
    let (window, _workspace, editor) = editor_window(cx).await;
    let reverse = NppCommand {
        id: command("IDM_EDIT_SORTLINES_REVERSE_ORDER"),
    };
    let randomly = NppCommand {
        id: command("IDM_EDIT_SORTLINES_RANDOMLY"),
    };
    let menu_action = crate::menus::app_menus(&crate::menus::MenuState::default(), None)
        .iter()
        .find_map(|menu| find_action(&menu.items, &reverse))
        .expect("Reverse Line Order is a menu item");
    cx.update(|cx| {
        cx.bind_keys([
            KeyBinding::new("cmd-shift-9", reverse.clone(), Some("Editor")),
            KeyBinding::new("cmd-shift-8", randomly, Some("Editor")),
        ])
    });
    let found: Vec<String> = cx.update(|cx| {
        cx.key_bindings()
            .borrow()
            .bindings_for_action(menu_action.as_ref())
            .flat_map(|binding| binding.keystrokes().to_vec())
            .map(|keystroke| keystroke.inner().unparse(gpui::OperatingSystem::Mac))
            .collect()
    });
    assert_eq!(found, ["cmd-shift-9"]);

    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    set_text(&editor, "a\nb\nc", 0, cx);
    cx.simulate_keystrokes("cmd-shift-9");
    assert_eq!(text(&editor, cx), "c\nb\na", "the chord reached the funnel");
}

/// Shows: `App::observe_keystrokes` (`gpui/src/app.rs:2705`) reports a motion key in a pane
/// editor with the action it resolved to (`editor::MoveDown`) while the pane editor holds
/// focus, and a typed character with no action at all: the observer gives motion, not text.
/// Fallback if it fails: record keystrokes, which is not Notepad++'s file format.
#[gpui::test]
async fn observer_sees_pane_editor_motion_only(cx: &mut TestAppContext) {
    let (window, workspace, editor) = editor_window(cx).await;
    cx.update(|cx| {
        cx.bind_keys([KeyBinding::new(
            "down",
            zed_actions::editor::MoveDown,
            Some("Editor"),
        )])
    });
    let seen: Seen = Rc::default();
    let _observer = cx.update({
        let seen = seen.clone();
        let workspace = workspace.clone();
        move |cx| {
            cx.observe_keystrokes(move |event, window, cx| {
                // `simulate_input` splits on "", which also sends empty keystrokes.
                if event.keystroke.key.is_empty() {
                    return;
                }
                let in_pane_editor = workspace
                    .read(cx)
                    .active_item_as::<Editor>(cx)
                    .is_some_and(|editor| editor.focus_handle(cx).contains_focused(window, cx));
                seen.borrow_mut().push((
                    event.keystroke.key.clone(),
                    event.action.as_ref().map(|action| action.name()),
                    in_pane_editor,
                ));
            })
        }
    });
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    set_text(&editor, "one\ntwo", 0, cx);
    cx.simulate_keystrokes("down");
    cx.simulate_input("x");
    assert_eq!(
        *seen.borrow(),
        [
            ("down".to_string(), Some("editor::MoveDown"), true),
            ("x".to_string(), None, true),
        ]
    );
    assert_eq!(text(&editor, cx), "one\nxtwo");
}

/// Shows: text typed into a pane editor arrives as `EditorEvent::InputHandled` with the typed
/// text (`editor/src/input.rs:2917`), one event per character, as Zed's vim records it
/// (`vim/src/state.rs:761`). Fallback if it fails: record keystrokes.
#[gpui::test]
async fn typed_text_arrives_as_input_handled(cx: &mut TestAppContext) {
    let (window, _workspace, editor) = editor_window(cx).await;
    let typed: Rc<RefCell<Vec<String>>> = Rc::default();
    cx.update({
        let typed = typed.clone();
        let editor = editor.clone();
        move |cx| {
            cx.subscribe(&editor, move |_, event: &EditorEvent, _| {
                if let EditorEvent::InputHandled { text, .. } = event {
                    typed.borrow_mut().push(text.to_string());
                }
            })
            .detach()
        }
    });
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    set_text(&editor, "", 0, cx);
    cx.simulate_input("ab");
    assert_eq!(*typed.borrow(), ["a", "b"]);
    assert_eq!(text(&editor, cx), "ab");
}

/// Shows: `FocusHandle::dispatch_action` (`gpui/src/window.rs:637`) runs an action on the
/// active pane editor while nothing holds focus, synchronously (the edit is there before the
/// call returns), and does not move focus. An editor in a background tab is not in the rendered
/// frame, so the same call does nothing there: playback acts on the active editor only.
/// Fallback if it fails: `Window::dispatch_action`, deferred and focus-dependent.
#[gpui::test]
async fn dispatch_reaches_unfocused_editor(cx: &mut TestAppContext) {
    let (window, workspace, editor) = editor_window(cx).await;
    {
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        set_text(&editor, "ab", 0, cx);
        let (synchronous, focused) = cx.update(|window, cx| {
            window.blur(cx);
            let handle = editor.focus_handle(cx);
            handle.dispatch_action(&MoveToEnd, window, cx);
            handle.dispatch_action(&HandleInput("x".into()), window, cx);
            (
                editor.read(cx).text(cx),
                handle.contains_focused(window, cx),
            )
        });
        assert_eq!(synchronous, "abx");
        assert!(!focused, "dispatching does not focus the editor");
    }
    new_file(&window, &workspace, cx);
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    cx.run_until_parked();
    cx.update(|window, cx| {
        editor
            .focus_handle(cx)
            .dispatch_action(&HandleInput("y".into()), window, cx)
    });
    assert_eq!(text(&editor, cx), "abx", "a background tab is not reached");
}

/// Shows: inside one update, with no frame drawn between, a tab switch and then a dispatch to the
/// newly active editor's focus handle drop the step. The pane changes its active item at once
/// (`workspace/src/pane.rs:1495-1516`) but the dispatch walks the frame drawn before the switch,
/// where the new editor has no node, and skips it without a word (`gpui/src/window.rs:637-644`).
/// Tests draw after every update, which hid this; a macro's steps run back to back. Playback
/// therefore draws a frame before an editor step whenever the active editor may have changed
/// (`playback.rs`, `playback_follows_a_tab_switch`).
#[gpui::test]
async fn dispatch_after_a_tab_switch_misses_the_new_editor(cx: &mut TestAppContext) {
    let (window, workspace, first) = editor_window(cx).await;
    new_file(&window, &workspace, cx);
    let second = workspace
        .read_with(cx, |workspace, cx| workspace.active_item_as::<Editor>(cx))
        .expect("a second editor");
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    set_text(&first, "", 0, cx);
    set_text(&second, "", 0, cx);
    cx.update(|window, cx| {
        let pane = workspace.read(cx).active_pane().clone();
        pane.focus_handle(cx).dispatch_action(
            &workspace::pane::ActivateNextItem { wrap_around: true },
            window,
            cx,
        );
        let active = workspace
            .read(cx)
            .active_item_as::<Editor>(cx)
            .expect("an active editor");
        assert_eq!(active, first, "the pane switched at once");
        active
            .focus_handle(cx)
            .dispatch_action(&HandleInput("x".into()), window, cx);
    });
    assert_eq!(text(&first, cx), "", "the insert was dropped");
    assert_eq!(text(&second, cx), "");
}

/// Shows: steps dispatched between `Editor::start_transaction_at` and `end_transaction_at` undo
/// as one step, as Notepad++ wraps a playback in one undo action per document
/// (`NppCommands.cpp:83-153`); without the wrapper, one Undo reverts only the last step.
/// Fallback if it fails: replay each step inside `Editor::transact` as one edit.
///
/// Test buffers group nothing (`text/src/text.rs:225-230`), so this shows the wrapper only.
/// Isolation from typing just before and after under the real 300 ms grouping is
/// `playback::tests::playback_undo_stands_alone_with_real_grouping`.
#[gpui::test]
async fn playback_is_one_undo_per_document(cx: &mut TestAppContext) {
    let (window, _workspace, editor) = editor_window(cx).await;
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    let steps = |wrapped: bool, cx: &mut VisualTestContext| {
        set_text(&editor, "one", 3, cx);
        if wrapped {
            editor.update_in(cx, |editor, window, cx| {
                editor.start_transaction_at(Instant::now(), window, cx);
            });
        }
        for step in [
            Box::new(Newline) as Box<dyn gpui::Action>,
            Box::new(HandleInput("two".into())),
            Box::new(Newline),
            Box::new(HandleInput("three".into())),
        ] {
            cx.update(|window, cx| {
                editor
                    .focus_handle(cx)
                    .dispatch_action(step.as_ref(), window, cx);
                if !wrapped {
                    editor.update(cx, |editor, cx| {
                        editor
                            .buffer()
                            .update(cx, |buffer, cx| buffer.finalize_last_transaction(cx))
                    });
                }
            });
        }
        if wrapped {
            editor.update(cx, |editor, cx| {
                editor.end_transaction_at(Instant::now(), cx)
            });
        }
        assert_eq!(text(&editor, cx), "one\ntwo\nthree");
        editor.update_in(cx, |editor, window, cx| {
            editor.undo(&editor::actions::Undo, window, cx);
            editor.text(cx)
        })
    };
    assert_eq!(steps(true, cx), "one", "one Undo reverts the playback");
    assert_eq!(
        steps(false, cx),
        "one\ntwo\n",
        "unwrapped, one Undo reverts one step"
    );
}

/// Shows: Save then Close dispatched back to back, as the shipped macro "Trim Trailing Space and
/// Save" followed by Close would run them (41006, then 41003), close the saved document without
/// asking whether to save it. Fallback if it fails: playback waits for each file command's task
/// before the next step.
///
/// Finding (2026-11-16): it fails. Zed's close runs before the asynchronous save has cleared the
/// dirty flag and asks "This buffer contains unsaved edits. Do you want to save it?". Playback
/// takes the fallback; the probe stays, ignored, to show when Zed changes.
#[gpui::test]
#[ignore = "finding: Close after Save prompts; playback awaits file commands (plan, ticket 1)"]
async fn save_then_close_does_not_prompt(cx: &mut TestAppContext) {
    let app_state = crate::tests::real_app_state(cx);
    let folder = tempfile::tempdir().expect("temporary folder");
    let path = folder.path().join("a.txt");
    std::fs::write(&path, "a\n").expect("write");
    cx.update(|cx| crate::open_in_new_window(vec![path.clone()], app_state, cx))
        .await
        .expect("window");
    let window = cx
        .update(|cx| cx.windows()[0].downcast::<MultiWorkspace>())
        .expect("a workspace window");
    let workspace = window
        .read_with(cx, |multi, _| multi.workspace().clone())
        .expect("window");
    let mut editor = None;
    for _ in 0..200 {
        cx.run_until_parked();
        editor = workspace.read_with(cx, |workspace, cx| workspace.active_item_as::<Editor>(cx));
        if editor.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let editor = editor.expect("a.txt open");
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    set_text(&editor, "xa\n", 0, cx);
    cx.update(|window, cx| {
        let handle = editor.focus_handle(cx);
        handle.dispatch_action(&Save { save_intent: None }, window, cx);
        handle.dispatch_action(
            &CloseActiveItem {
                save_intent: None,
                close_pinned: false,
            },
            window,
            cx,
        );
    });
    let mut prompt = None;
    let mut open = 1;
    for _ in 0..400 {
        cx.run_until_parked();
        prompt = cx.pending_prompt();
        open = workspace.read_with(cx, |workspace, cx| workspace.items(cx).count());
        if prompt.is_some() || open == 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(prompt, None, "no question about saving");
    assert_eq!(open, 0, "the document closed");
    assert_eq!(std::fs::read_to_string(&path).expect("read"), "xa\n");
}

/// Shows: an end-of-line mark drawn as an inlay (`Editor::splice_inlays`,
/// `editor/src/inlays.rs:153`) is in the display text but not in the document, and the caret
/// steps over it: Right at a line's end lands on the next line's start, Left comes back to the
/// line's end. Fallback if it fails: no Show End of Line (a recorded reason).
#[gpui::test]
async fn eol_inlays_do_not_take_the_caret(cx: &mut TestAppContext) {
    let (window, _workspace, editor) = editor_window(cx).await;
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    set_text(&editor, "ab\ncd", 2, cx);
    editor.update(cx, |editor, cx| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let position = snapshot.anchor_after(MultiBufferOffset(2));
        editor.splice_inlays(&[], vec![Inlay::repl_result(0, position, "LF")], cx);
    });
    cx.run_until_parked();
    let display = editor.update(cx, |editor, cx| editor.display_text(cx));
    assert_eq!(display, "abLF\ncd");
    assert_eq!(text(&editor, cx), "ab\ncd");
    editor.update_in(cx, |editor, window, cx| {
        editor.move_right(&MoveRight, window, cx)
    });
    assert_eq!(caret(&editor, cx), 3, "Right goes to the next line");
    editor.update_in(cx, |editor, window, cx| {
        editor.move_left(&MoveLeft, window, cx)
    });
    assert_eq!(caret(&editor, cx), 2, "Left comes back to the line's end");
}
