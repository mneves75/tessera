//! Macro playback's core (docs/spec/09-macros-run-tools.md, MACRO-PLAY-1; plan, Decisions ›
//! Playback): run steps one after another on the active pane editor, as
//! `Notepad_plus::macroPlayback` does (`NppCommands.cpp:83-153`). Ticket 8 maps recorded steps
//! onto `Step`; this module owns the three rules the seam probes found:
//!
//! - **The active editor is resolved before each step**, as Notepad++ reads
//!   `getCurrentBuffer()` per step (`NppCommands.cpp:104`). Dispatch walks the last drawn frame
//!   (`gpui/src/window.rs:637-644`), so after a step that may change the active editor a frame is
//!   drawn first; without it the step is dropped (`seams.rs`,
//!   `dispatch_after_a_tab_switch_misses_the_new_editor`).
//! - **File commands are awaited.** The `Save` action detaches its task
//!   (`workspace/src/workspace.rs:8299-8306`), so a Close right after it asks about unsaved edits
//!   (`save_then_close_does_not_prompt`). Playback runs `save_active_item` and
//!   `close_active_item` and waits for each task.
//! - **One undo step per document, isolated.** Each document's transaction opens at its first
//!   step and closes when the macro ends (`NppCommands.cpp:104-123`, 128-150), and both
//!   boundaries are finalized so Zed's 300 ms grouping (`text/src/text.rs:225-230`, 288-295) joins
//!   neither the typing before the macro nor the typing right after it: Scintilla's
//!   `BeginUndoAction` and `EndUndoAction` both stop the previous action coalescing
//!   (`scintilla/src/UndoHistory.cxx:335-352` in the Notepad++ tree).

use std::time::Instant;

use anyhow::{Context as _, Result};
use editor::Editor;
use gpui::{Action, App, AsyncWindowContext, Entity, EntityId, Focusable as _, WeakEntity, Window};
use workspace::{SaveIntent, Workspace, pane::CloseActiveItem};

/// An edit Tessera performs on a pane editor with its own model.
pub(crate) type ModelEdit = dyn Fn(&Entity<Editor>, &mut Window, &mut App);

pub(crate) enum Step {
    /// An editor action, run on the active pane editor.
    Editor(Box<dyn Action>),
    /// An editor action run after each selection collapses to its caret, for Scintilla messages
    /// that act from the caret whatever the selection.
    FromCaret(Box<dyn Action>),
    /// An edit Tessera performs itself on the active pane editor, as Notepad++'s model of a
    /// Scintilla message does it.
    Model(Box<ModelEdit>),
    /// A pane or workspace action that takes effect at once, such as Next Tab.
    Workspace(Box<dyn Action>),
    /// File › Save of the active document, awaited.
    Save,
    /// File › Close of the active document, awaited.
    Close,
    /// File › New, awaited: Zed adds the new editor asynchronously
    /// (`editor/src/editor.rs:3017-3035`).
    New,
}

/// Runs `steps` in order. On an error the steps after it are skipped; the documents' undo steps
/// are closed either way.
pub(crate) async fn play(
    steps: Vec<Step>,
    workspace: WeakEntity<Workspace>,
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    let mut touched: Vec<Entity<Editor>> = Vec::new();
    let result = run(steps, &workspace, &mut touched, cx).await;
    cx.update(|_, cx| {
        for editor in &touched {
            editor.update(cx, |editor, cx| {
                editor.end_transaction_at(Instant::now(), cx);
                editor
                    .buffer()
                    .update(cx, |buffer, cx| buffer.finalize_last_transaction(cx));
            });
        }
    })?;
    result
}

async fn run(
    steps: Vec<Step>,
    workspace: &WeakEntity<Workspace>,
    touched: &mut Vec<Entity<Editor>>,
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    let mut steps = steps.into_iter().peekable();
    // The editor the last drawn frame was checked for; `None` at the start and after any step
    // that may have changed the active editor.
    let mut drawn_for: Option<EntityId> = None;
    loop {
        // The steps up to the next file command run back to back in one update, as Notepad++'s
        // loop does: no frame is drawn between them unless playback draws one.
        cx.update(|window, cx| -> Result<()> {
            while let Some(step) = steps.next_if(|step| {
                matches!(
                    step,
                    Step::Editor(_) | Step::FromCaret(_) | Step::Model(_) | Step::Workspace(_)
                )
            }) {
                let from_caret = matches!(step, Step::FromCaret(_));
                match step {
                    step @ (Step::Editor(_) | Step::FromCaret(_) | Step::Model(_)) => {
                        let editor = workspace
                            .read_with(cx, |workspace, cx| workspace.active_item_as::<Editor>(cx))?
                            .context("no active editor")?;
                        if drawn_for != Some(editor.entity_id()) {
                            window.draw(cx).clear(cx);
                            drawn_for = Some(editor.entity_id());
                        }
                        if !touched.contains(&editor) {
                            editor.update(cx, |editor, cx| {
                                editor
                                    .buffer()
                                    .update(cx, |buffer, cx| buffer.finalize_last_transaction(cx));
                                editor.start_transaction_at(Instant::now(), window, cx);
                            });
                            touched.push(editor.clone());
                        }
                        let action = match step {
                            Step::Model(edit) => {
                                edit(&editor, window, cx);
                                continue;
                            }
                            Step::Editor(action) | Step::FromCaret(action) => action,
                            _ => unreachable!("matched above"),
                        };
                        // Undo and Redo need no open transaction (`text/src/text.rs:399`). Closing
                        // it first undoes what the macro did so far, as Scintilla's Undo inside
                        // the macro's undo group does (`S/Document.cxx:1605-1616`); the steps
                        // after it open a new one, which the final Undo reverts.
                        let history = matches!(action.name(), "editor::Undo" | "editor::Redo");
                        if history {
                            editor.update(cx, |editor, cx| {
                                editor.end_transaction_at(Instant::now(), cx);
                                editor
                                    .buffer()
                                    .update(cx, |buffer, cx| buffer.finalize_last_transaction(cx));
                            });
                        }
                        if from_caret {
                            editor.update(cx, |editor, cx| {
                                editor.change_selections(Default::default(), window, cx, |s| {
                                    s.move_with(&mut |_, selection| {
                                        selection.collapse_to(selection.head(), selection.goal)
                                    })
                                })
                            });
                        }
                        editor
                            .focus_handle(cx)
                            .dispatch_action(action.as_ref(), window, cx);
                        if history {
                            editor.update(cx, |editor, cx| {
                                editor
                                    .buffer()
                                    .update(cx, |buffer, cx| buffer.finalize_last_transaction(cx));
                                editor.start_transaction_at(Instant::now(), window, cx);
                            });
                        }
                    }
                    Step::Workspace(action) => {
                        let pane = workspace
                            .read_with(cx, |workspace, _| workspace.active_pane().clone())?;
                        pane.focus_handle(cx)
                            .dispatch_action(action.as_ref(), window, cx);
                        drawn_for = None;
                    }
                    // `next_if` let only the kinds above through.
                    Step::Save | Step::Close | Step::New => {}
                }
            }
            Ok(())
        })??;
        let task = match steps.next() {
            None => return Ok(()),
            Some(Step::Save) => cx.update(|window, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.save_active_item(SaveIntent::Save, window, cx)
                })
            })??,
            Some(Step::Close) => cx.update(|window, cx| -> Result<_> {
                let pane =
                    workspace.read_with(cx, |workspace, _| workspace.active_pane().clone())?;
                Ok(pane.update(cx, |pane, cx| {
                    pane.close_active_item(
                        &CloseActiveItem {
                            save_intent: None,
                            close_pinned: false,
                        },
                        window,
                        cx,
                    )
                }))
            })??,
            Some(Step::New) => {
                let task = cx.update(|window, cx| {
                    workspace.update(cx, |workspace, cx| {
                        Editor::new_in_workspace(workspace, window, cx)
                    })
                })??;
                task.await?;
                drawn_for = None;
                continue;
            }
            // The loop above ran every editor and workspace step.
            Some(Step::Editor(_) | Step::FromCaret(_) | Step::Model(_) | Step::Workspace(_)) => {
                continue;
            }
        };
        task.await?;
        drawn_for = None;
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::Duration;

    use editor::Editor;
    use editor::actions::{HandleInput, Newline, Undo};
    use gpui::{Entity, Focusable as _, TestAppContext, VisualTestContext, WindowHandle};
    use workspace::{MultiWorkspace, NewFile, Workspace};

    use super::{Step, play};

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
        let editor = active(&workspace, cx);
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

    fn active(workspace: &Entity<Workspace>, cx: &mut TestAppContext) -> Entity<Editor> {
        workspace
            .read_with(cx, |workspace, cx| workspace.active_item_as::<Editor>(cx))
            .expect("an active editor")
    }

    fn text(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> String {
        editor.read_with(cx, |editor, cx| editor.text(cx))
    }

    /// Plays `steps` in the window and waits for it to finish.
    fn run(
        steps: Vec<Step>,
        workspace: &Entity<Workspace>,
        cx: &mut VisualTestContext,
    ) -> anyhow::Result<()> {
        let workspace = workspace.downgrade();
        let done: Rc<RefCell<Option<anyhow::Result<()>>>> = Rc::default();
        cx.update({
            let done = done.clone();
            |window, cx| {
                window
                    .spawn(cx, async move |cx| {
                        let result = play(steps, workspace, cx).await;
                        done.borrow_mut().replace(result);
                    })
                    .detach()
            }
        });
        for _ in 0..400 {
            cx.run_until_parked();
            if done.borrow().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        done.borrow_mut().take().expect("playback finished")
    }

    fn input(text: &str) -> Step {
        Step::Editor(Box::new(HandleInput(text.into())))
    }

    /// Next Tab, then an insert, in one macro: the insert lands in the editor Next Tab made
    /// active, because playback draws a frame before the step (NppCommands.cpp:104).
    #[gpui::test]
    async fn playback_follows_a_tab_switch(cx: &mut TestAppContext) {
        let (window, workspace, first) = editor_window(cx).await;
        new_file(&window, &workspace, cx);
        let second = active(&workspace, cx);
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        run(
            vec![
                input("a"),
                Step::Workspace(Box::new(workspace::pane::ActivateNextItem {
                    wrap_around: true,
                })),
                input("x"),
            ],
            &workspace,
            cx,
        )
        .expect("plays");
        assert_eq!(text(&second, cx), "a");
        assert_eq!(text(&first, cx), "x", "the insert followed the tab switch");
    }

    /// Insert, Save, Close: Close waits for the save, so nothing asks about unsaved edits and the
    /// file holds the insert (the probe `save_then_close_does_not_prompt` shows why).
    #[gpui::test]
    async fn playback_awaits_save_before_close(cx: &mut TestAppContext) {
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
        for _ in 0..200 {
            cx.run_until_parked();
            if workspace
                .read_with(cx, |workspace, cx| workspace.active_item_as::<Editor>(cx))
                .is_some()
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        run(vec![input("x"), Step::Save, Step::Close], &workspace, cx).expect("plays");
        assert_eq!(cx.pending_prompt(), None, "no question about saving");
        let open = workspace.read_with(cx, |workspace, cx| workspace.items(cx).count());
        assert_eq!(open, 0, "the document closed");
        assert_eq!(std::fs::read_to_string(&path).expect("read"), "xa\n");
    }

    /// With Zed's real 300 ms grouping on, typing just before a macro, the macro, and typing just
    /// after it are three undo steps: the macro is one, and joins neither neighbour.
    #[gpui::test]
    async fn playback_undo_stands_alone_with_real_grouping(cx: &mut TestAppContext) {
        let (window, workspace, editor) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        editor.update_in(cx, |editor, window, cx| {
            editor.buffer().update(cx, |buffer, cx| {
                buffer.set_group_interval(Duration::from_millis(300), cx)
            });
            window.focus(&editor.focus_handle(cx), cx);
        });
        let typed = |text: &str, cx: &mut VisualTestContext| {
            editor.update_in(cx, |editor, window, cx| {
                editor.handle_input(text, window, cx);
            });
        };
        typed("a", cx);
        run(
            vec![Step::Editor(Box::new(Newline)), input("b")],
            &workspace,
            cx,
        )
        .expect("plays");
        typed("c", cx);
        assert_eq!(text(&editor, cx), "a\nbc");
        let undo = |cx: &mut VisualTestContext| {
            editor.update_in(cx, |editor, window, cx| {
                editor.undo(&Undo, window, cx);
                editor.text(cx)
            })
        };
        assert_eq!(
            undo(cx),
            "a\nb",
            "the typing after the macro is its own step"
        );
        assert_eq!(undo(cx), "a", "the macro is one step");
        assert_eq!(undo(cx), "", "the typing before the macro is its own step");
    }
}
