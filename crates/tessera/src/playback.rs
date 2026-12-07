//! Macro playback's core (docs/spec/09-macros-run-tools.md, MACRO-PLAY-1; plan, Decisions ›
//! Playback): run steps one after another on the active pane editor, as
//! `Notepad_plus::macroPlayback` does (`NppCommands.cpp:83-153`). Ticket 8 maps recorded steps
//! onto `Step`; this module owns the three rules the seam probes found:
//!
//! - **The active editor is resolved before each step**, as Notepad++ reads
//!   `getCurrentBuffer()` per step (`NppCommands.cpp:104`). Dispatch walks the last drawn frame
//!   (`gpui/src/window.rs:637-644`), so after a step that may change the active editor a frame is
//!   drawn first; without it the step is dropped (`command_seams.rs`,
//!   `dispatch_after_a_tab_switch_misses_the_new_editor`).
//! - **Commands are awaited.** A command step returns a task that resolves when its effect is
//!   done, and the steps after it wait for it. Zed's actions detach theirs: the `Save` action's
//!   (`workspace/src/workspace.rs:8299-8306`) would let a Close right after it ask about unsaved
//!   edits (`save_then_close_does_not_prompt`).
//! - **One undo step per document, isolated.** Each document's transaction opens at its first
//!   step and closes when the macro ends (`NppCommands.cpp:104-123`, 128-150), and both
//!   boundaries are finalized so Zed's 300 ms grouping (`text/src/text.rs:225-230`, 288-295) joins
//!   neither the typing before the macro nor the typing right after it: Scintilla's
//!   `BeginUndoAction` and `EndUndoAction` both stop the previous action coalescing
//!   (`scintilla/src/UndoHistory.cxx:335-352` in the Notepad++ tree).

use std::time::Instant;

use anyhow::{Context as _, Result};
use editor::{Editor, MultiBuffer};
use gpui::{
    Action, App, AsyncWindowContext, Context, Entity, EntityId, Focusable as _, Task, WeakEntity,
    Window,
};
use workspace::Workspace;

/// An edit Tessera performs on a pane editor with its own model.
pub(crate) type ModelEdit = dyn Fn(&Entity<Editor>, &mut Window, &mut App) -> Result<()>;

/// A command run on the workspace; its task resolves when the command's effect is done.
pub(crate) type Command =
    dyn FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>) -> Task<Result<()>>;

pub(crate) enum Step {
    /// An editor action, run on the active pane editor.
    Editor(Box<dyn Action>),
    /// An edit Tessera performs itself on the active pane editor, as Notepad++'s model of a
    /// Scintilla message does it.
    Model(Box<ModelEdit>),
    /// A pane or workspace action that takes effect at once, such as Next Tab.
    Workspace(Box<dyn Action>),
    /// Playback's own state, changed between steps; it needs no editor.
    App(Box<dyn FnOnce(&mut App)>),
    /// A command whose task resolves when its effect is done, prompts answered included; the
    /// steps after it wait for it.
    Command(Box<Command>),
}

impl Step {
    /// File › Save of the active document.
    pub(crate) fn save() -> Self {
        Step::Command(Box::new(|workspace, window, cx| {
            let pane = workspace.active_pane().clone();
            let Some(item) = pane.read(cx).active_item() else {
                return Task::ready(Ok(()));
            };
            let project = workspace.project().clone();
            window.spawn(cx, async move |cx| {
                crate::documents::save_document(project, pane, item, cx).await
            })
        }))
    }

    /// File › Close of the active document, with Notepad++'s question (`fileClose`).
    pub(crate) fn close() -> Self {
        Step::Command(Box::new(crate::commands::close::close_active))
    }

    /// File › New: Zed adds the new editor asynchronously (`editor/src/editor.rs:3017-3035`).
    pub(crate) fn new_document() -> Self {
        Step::Command(Box::new(|workspace, window, cx| {
            let created = Editor::new_in_workspace(workspace, window, cx);
            cx.spawn(async move |_, _| {
                created.await?;
                Ok(())
            })
        }))
    }
}

/// Runs the steps `next` gives, run after run, until it gives none, each run's steps in order,
/// inside one undo step per document: Run a Macro Multiple Times passes one list of affected documents to every
/// `macroPlayback` and closes their undo actions once, after the last run
/// (`NppBigSwitch.cpp:1755-1818`), so one Undo reverts every run. `next` sees the state the run
/// before left. An error skips the steps after it and stops the runs; the undo steps are closed either way.
pub(crate) async fn play_runs(
    mut next: impl FnMut(&mut AsyncWindowContext) -> Result<Option<Vec<Step>>>,
    workspace: WeakEntity<Workspace>,
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    let _playing = cx.update(|_, cx| crate::autocomplete::PlayingMacro::start(cx))?;
    let mut undo = UndoSteps {
        open: Vec::new(),
        cx: cx.clone(),
    };
    let mut result = Ok(());
    loop {
        let steps = match next(cx) {
            Ok(Some(steps)) => steps,
            Ok(None) => break,
            Err(error) => {
                result = Err(error);
                break;
            }
        };
        if let Err(error) = run(steps, &workspace, &mut undo, cx).await {
            result = Err(error);
            break;
        }
    }
    cx.update(|_, cx| undo.close_all(cx))?;
    result
}

/// The macro's open undo step in each document, one per buffer: views of one document share
/// their buffer (`editor/src/editor.rs:1904`), and Zed counts nested transactions per buffer
/// (`text/src/text.rs:244`). Each is opened and closed through the editor that opened it, which
/// keeps Zed's selection history for the step. Dropping this closes every step still open, so an
/// error or an unwind leaves no document inside a transaction.
struct UndoSteps {
    /// Each buffer with an open step, and the editor that opened it.
    open: Vec<(Entity<MultiBuffer>, Entity<Editor>)>,
    cx: AsyncWindowContext,
}

impl UndoSteps {
    fn opener(&self, editor: &Entity<Editor>, cx: &App) -> Option<Entity<Editor>> {
        let buffer = editor.read(cx).buffer();
        self.open
            .iter()
            .find(|(open, _)| open == buffer)
            .map(|(_, opener)| opener.clone())
    }

    /// Opens `editor`'s document's step unless it is open, finalizing the history before it so
    /// typing before the macro does not join it.
    fn open(&mut self, editor: &Entity<Editor>, window: &mut Window, cx: &mut App) {
        if self.opener(editor, cx).is_some() {
            return;
        }
        begin(editor, window, cx);
        self.open
            .push((editor.read(cx).buffer().clone(), editor.clone()));
    }

    /// Closes `editor`'s document's step for a step that needs none open (Undo, Redo); removes it
    /// from `self.open` before closing so a panic during the dispatched action never causes
    /// `Drop` to double-end the transaction.
    fn suspend(&mut self, editor: &Entity<Editor>, cx: &mut App) -> Option<Entity<Editor>> {
        let buffer = editor.read(cx).buffer().clone();
        let index = self.open.iter().position(|(open, _)| *open == buffer)?;
        let (_, opener) = self.open.remove(index);
        end(&opener, cx);
        Some(opener)
    }

    fn resume(&mut self, opener: Entity<Editor>, window: &mut Window, cx: &mut App) {
        begin(&opener, window, cx);
        self.open.push((opener.read(cx).buffer().clone(), opener));
    }

    fn close_all(&mut self, cx: &mut App) {
        for (_, opener) in self.open.drain(..) {
            end(&opener, cx);
        }
    }
}

impl Drop for UndoSteps {
    fn drop(&mut self) {
        if self.open.is_empty() {
            return;
        }
        let open = std::mem::take(&mut self.open);
        // Never panics: the update fails, with nothing to close, when the app is released, busy
        // (`try_borrow_mut`) or quitting, or when the window is gone and its workspace's
        // documents with it (`gpui/src/app/async_context.rs:88-98`).
        let _ = self.cx.update(|_, cx| {
            for (_, opener) in open {
                end(&opener, cx);
            }
        });
    }
}

fn begin(editor: &Entity<Editor>, window: &mut Window, cx: &mut App) {
    editor.update(cx, |editor, cx| {
        editor
            .buffer()
            .update(cx, |buffer, cx| buffer.finalize_last_transaction(cx));
        editor.start_transaction_at(Instant::now(), window, cx);
    });
}

fn end(editor: &Entity<Editor>, cx: &mut App) {
    editor.update(cx, |editor, cx| {
        editor.end_transaction_at(Instant::now(), cx);
        editor
            .buffer()
            .update(cx, |buffer, cx| buffer.finalize_last_transaction(cx));
    });
}

async fn run(
    steps: Vec<Step>,
    workspace: &WeakEntity<Workspace>,
    undo: &mut UndoSteps,
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    let mut steps = steps.into_iter().peekable();
    // The editor the last drawn frame was checked for; `None` at the start and after any step
    // that may have changed the active editor.
    let mut drawn_for: Option<EntityId> = None;
    loop {
        // The steps up to the next file command run back to back in one update, as Notepad++'s
        // loop does: no frame is drawn between them unless playback draws one.
        let yielded = cx.update(|window, cx| -> Result<bool> {
            while let Some(step) = steps.next_if(|step| {
                matches!(
                    step,
                    Step::Editor(_) | Step::Model(_) | Step::Workspace(_) | Step::App(_)
                )
            }) {
                match step {
                    step @ (Step::Editor(_) | Step::Model(_)) => {
                        let editor = workspace
                            .read_with(cx, |workspace, cx| workspace.active_item_as::<Editor>(cx))?
                            .context("no active editor")?;
                        if drawn_for != Some(editor.entity_id()) {
                            window.draw(cx).clear(cx);
                            drawn_for = Some(editor.entity_id());
                        }
                        undo.open(&editor, window, cx);
                        let action = match step {
                            Step::Model(edit) => {
                                edit(&editor, window, cx)?;
                                continue;
                            }
                            Step::Editor(action) => action,
                            _ => unreachable!("matched above"),
                        };
                        // Undo and Redo need no open transaction (`text/src/text.rs:399`). Closing
                        // it first undoes what the macro did so far, as Scintilla's Undo inside
                        // the macro's undo group does (`S/Document.cxx:1605-1616`); the steps
                        // after it open a new one, which the final Undo reverts.
                        let history = matches!(action.name(), "editor::Undo" | "editor::Redo");
                        let suspended = if history {
                            undo.suspend(&editor, cx)
                        } else {
                            None
                        };
                        editor
                            .focus_handle(cx)
                            .dispatch_action(action.as_ref(), window, cx);
                        if let Some(opener) = suspended {
                            undo.resume(opener, window, cx);
                        }
                    }
                    Step::Workspace(action) => {
                        let pane = workspace
                            .read_with(cx, |workspace, _| workspace.active_pane().clone())?;
                        pane.focus_handle(cx)
                            .dispatch_action(action.as_ref(), window, cx);
                        drawn_for = None;
                        // Focus, and the workspace's active pane with it, moves when this update's
                        // effects flush, so the next step starts a new update.
                        return Ok(true);
                    }
                    Step::App(change) => change(cx),
                    // `next_if` let only the kinds above through.
                    Step::Command(_) => {}
                }
            }
            Ok(false)
        })??;
        if yielded {
            continue;
        }
        match steps.next() {
            None => return Ok(()),
            Some(Step::Command(command)) => {
                let done = workspace
                    .update_in(cx, |workspace, window, cx| command(workspace, window, cx))?;
                done.await?;
                drawn_for = None;
            }
            // The loop above ran every editor and workspace step.
            Some(_) => {}
        }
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

    use super::{Step, play_runs};

    /// One run of `steps`, as Playback plays the recorded macro.
    async fn play(
        steps: Vec<Step>,
        workspace: gpui::WeakEntity<workspace::Workspace>,
        cx: &mut gpui::AsyncWindowContext,
    ) -> anyhow::Result<()> {
        let mut steps = Some(steps);
        play_runs(|_| Ok(steps.take()), workspace, cx).await
    }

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
        run(
            vec![input("x"), Step::save(), Step::close()],
            &workspace,
            cx,
        )
        .expect("plays");
        assert_eq!(cx.pending_prompt(), None, "no question about saving");
        // The last tab's place goes to a new untitled document (VIEW-CLOSE-1 rule 6).
        let open = workspace.read_with(cx, |workspace, cx| {
            workspace
                .items(cx)
                .filter(|item| item.project_path(cx).is_some())
                .count()
        });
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

    /// Two views of one document share its buffer (`editor/src/editor.rs:1904`): typing in both
    /// and then Undo opens one transaction for the buffer, so Undo finds none open
    /// (`text/src/text.rs:399`) and reverts both views' typing, and one Undo after the macro
    /// reverts what followed.
    #[gpui::test]
    async fn clones_share_one_undo_step(cx: &mut TestAppContext) {
        let (window, workspace, first) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        cx.simulate_input("xy");
        cx.dispatch_action(workspace::pane::SplitRight::default());
        cx.run_until_parked();
        let clone = workspace.read_with(cx, |w, cx| w.active_item_as::<Editor>(cx).expect("clone"));
        assert_ne!(clone.entity_id(), first.entity_id());
        // The first view's caret goes to the start; the clone's stays at the end.
        first.update_in(cx, |editor, window, cx| {
            editor.change_selections(Default::default(), window, cx, |s| {
                s.select_ranges([editor::MultiBufferOffset(0)..editor::MultiBufferOffset(0)])
            })
        });
        run(
            vec![
                input("a"),
                Step::Workspace(Box::new(workspace::ActivatePreviousPane)),
                input("b"),
            ],
            &workspace,
            cx,
        )
        .expect("plays");
        assert_eq!(text(&first, cx), "bxya", "each view took its insert");
        run(
            vec![
                input("c"),
                Step::Workspace(Box::new(workspace::ActivateNextPane)),
                input("d"),
                Step::Editor(Box::new(Undo)),
                input("e"),
            ],
            &workspace,
            cx,
        )
        .expect("plays");
        assert_eq!(text(&first, cx), "bxyae");
        cx.update(|window, cx| first.focus_handle(cx).dispatch_action(&Undo, window, cx));
        cx.run_until_parked();
        assert_eq!(text(&first, cx), "bxya");
    }

    /// A step that fails stops the macro, and the transactions it opened are closed: the document
    /// takes edits again and one Undo reverts the macro's.
    #[gpui::test]
    async fn an_error_mid_macro_closes_the_undo_step(cx: &mut TestAppContext) {
        let (window, workspace, editor) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        let failed = run(
            vec![
                input("a"),
                Step::Model(Box::new(|_, _, _| Err(anyhow::anyhow!("forced")))),
                input("b"),
            ],
            &workspace,
            cx,
        );
        assert!(failed.is_err());
        assert_eq!(text(&editor, cx), "a");
        // Undo asserts that no transaction is open (`text/src/text.rs:374`).
        cx.dispatch_action(Undo);
        cx.run_until_parked();
        assert_eq!(text(&editor, cx), "");
    }

    /// Playback dropped while it waits, here on Save's path prompt for an untitled document:
    /// the guard closes the transaction it opened, so Undo finds none open
    /// (`text/src/text.rs:374`) and reverts the macro's edit.
    #[gpui::test]
    async fn a_dropped_playback_closes_the_undo_step(cx: &mut TestAppContext) {
        let (window, workspace, editor) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        let weak = workspace.downgrade();
        let task = cx.update(|window, cx| {
            window.spawn(cx, async move |cx| {
                play(vec![input("a"), Step::save()], weak, cx).await
            })
        });
        cx.run_until_parked();
        assert_eq!(text(&editor, cx), "a");
        assert!(
            cx.has_pending_prompt() || cx.did_prompt_for_new_path(),
            "Save is waiting"
        );
        drop(task);
        cx.run_until_parked();
        cx.dispatch_action(Undo);
        cx.run_until_parked();
        assert_eq!(text(&editor, cx), "");
    }

    #[gpui::test]
    async fn suspend_removes_opener_so_drop_does_not_double_end(cx: &mut TestAppContext) {
        let (window, _workspace, editor) = editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        let async_cx = cx.update(|window, cx| window.to_async(cx));
        cx.update(|window, cx| {
            let mut undo = super::UndoSteps {
                open: Vec::new(),
                cx: async_cx,
            };
            undo.open(&editor, window, cx);
            assert_eq!(undo.open.len(), 1);
            let suspended = undo.suspend(&editor, cx);
            assert!(suspended.is_some());
            assert!(
                undo.open.is_empty(),
                "suspended opener must leave UndoSteps.open so Drop never double-ends"
            );
            drop(undo);
            if let Some(opener) = suspended {
                // Reopen and close via a fresh UndoSteps? No: transaction is already closed,
                // so Undo works cleanly without asserting open transaction.
                let _ = opener;
            }
        });
    }
}
