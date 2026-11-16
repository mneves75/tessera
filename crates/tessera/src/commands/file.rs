//! Tessera's handlers for the File menu commands no Zed action performs
//! (docs/specs/command-wave/map.md, SMALL rows). Each cites its `NppCommands.cpp` line at v8.9.9.

use std::path::PathBuf;

use editor::Editor;
use fs::RemoveOptions;
use gpui::{Entity, PromptLevel, Window};
use language::Buffer;
use project::DirectoryLister;
use workspace::notifications::DetachAndPromptErr as _;
use workspace::{Item as _, SaveIntent, Workspace};

type Context<'a> = gpui::Context<'a, Workspace>;

/// The `IDM_*` names this module performs.
pub(crate) const COMMANDS: &[&str] = &[
    "IDM_FILE_OPEN_CMD",
    "IDM_FILE_OPEN_POWERSHELL",
    "IDM_FILE_OPEN_DEFAULT_VIEWER",
    "IDM_FILE_RELOAD",
    "IDM_FILE_SAVECOPYAS",
    "IDM_FILE_DELETE",
];

pub(crate) fn run(
    name: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context,
) -> super::Done {
    match name {
        "IDM_FILE_RELOAD" => return reload(workspace, window, cx),
        "IDM_FILE_SAVECOPYAS" => return save_a_copy_as(workspace, window, cx),
        "IDM_FILE_DELETE" => return move_to_trash(workspace, window, cx),
        "IDM_FILE_OPEN_DEFAULT_VIEWER" => {
            if let Some(path) = default_viewer_target(workspace, cx) {
                cx.open_with_system(&path);
            }
        }
        "IDM_FILE_OPEN_CMD" | "IDM_FILE_OPEN_POWERSHELL" => {
            super::run::open_terminal(workspace, cx, &super::run::System)
        }
        _ => {}
    }
    super::done()
}

/// The active editor, its buffer and the file it was read from, when that file exists on disk.
/// Notepad++ enables Reload, Move to Recycle Bin and Open in Default Viewer only then
/// (Notepad_plus.cpp:2788-2795); Tessera's menu items cannot be disabled per document, so the
/// commands do nothing otherwise.
fn existing_file(
    workspace: &Workspace,
    cx: &gpui::App,
) -> Option<(Entity<Editor>, Entity<Buffer>, PathBuf)> {
    let editor = workspace.active_item_as::<Editor>(cx)?;
    let buffer = editor.read(cx).buffer().read(cx).as_singleton()?;
    let file = buffer.read(cx).file()?;
    if !matches!(file.disk_state(), language::DiskState::Present { .. }) {
        return None;
    }
    let path = file.as_local()?.abs_path(cx);
    Some((editor, buffer, path))
}

/// NppCommands.cpp:297: `ShellExecute(…, L"open", path)` opens the file with the application
/// the system associates with it; on macOS, as the Finder's double-click does.
fn default_viewer_target(workspace: &Workspace, cx: &gpui::App) -> Option<PathBuf> {
    existing_file(workspace, cx).map(|(_, _, path)| path)
}

/// NppCommands.cpp:362 (`fileReload`, NppIO.cpp:2427; `doReload`, NppIO.cpp:588): a document with
/// unsaved edits asks first, and only Yes reloads. Done once the file is read again.
fn reload(workspace: &mut Workspace, window: &mut Window, cx: &mut Context) -> super::Done {
    let Some((editor, buffer, _)) = existing_file(workspace, cx) else {
        return super::done();
    };
    let project = workspace.project().clone();
    if !buffer.read(cx).is_dirty() {
        return editor.update(cx, |editor, cx| editor.reload(project, window, cx));
    }
    let answer = window.prompt(
        PromptLevel::Warning,
        "Are you sure you want to reload the current file and lose the changes made in Tessera?",
        None,
        &["Yes", "No"],
        cx,
    );
    let editor = editor.downgrade();
    window.spawn(cx, async move |cx| {
        if answer.await? == 0 {
            editor
                .update_in(cx, |editor, window, cx| editor.reload(project, window, cx))?
                .await?;
        }
        anyhow::Ok(())
    })
}

/// NppCommands.cpp:453 (`fileSaveAs(BUFFER_INVALID, true)`, NppIO.cpp:1994): the document's text,
/// in its encoding, byte order mark and line ending, is written to a chosen path through the
/// project's file system (Tessera's `safe_save`, by Zed's own `Worktree::write_file`). The
/// document keeps its path and its unsaved state. A path open in another tab is refused, and that
/// tab is shown, as Notepad++ does (NppIO.cpp:2076).
fn save_a_copy_as(workspace: &mut Workspace, window: &mut Window, cx: &mut Context) -> super::Done {
    let Some(editor) = workspace.active_item_as::<Editor>(cx) else {
        return super::done();
    };
    let Some(buffer) = editor.read(cx).buffer().read(cx).as_singleton() else {
        return super::done();
    };
    let project = workspace.project().clone();
    let lister = DirectoryLister::Local(project.clone(), project.read(cx).fs().clone());
    let suggested = buffer
        .read(cx)
        .file()
        .map(|file| file.file_name(cx).to_string());
    let chosen = workspace.prompt_for_new_path(lister, suggested, window, cx);
    let saved = cx.spawn_in(window, async move |workspace, cx| {
        let Some(path) = chosen.await.ok().flatten().into_iter().flatten().next() else {
            return anyhow::Ok(());
        };
        let other = workspace.update_in(cx, |workspace, window, cx| {
            let other = workspace.items(cx).find(|item| {
                let item_buffer = item
                    .act_as::<Editor>(cx)
                    .and_then(|editor| editor.read(cx).buffer().read(cx).as_singleton());
                item_buffer.as_ref() != Some(&buffer)
                    && item_buffer
                        .and_then(|buffer| buffer.read(cx).file().cloned())
                        .and_then(|file| file.as_local().map(|file| file.abs_path(cx)))
                        .is_some_and(|open| open == path)
            });
            let other = other.map(|item| item.boxed_clone());
            if let Some(other) = &other {
                workspace.activate_item(other.as_ref(), true, true, window, cx);
            }
            other.is_some()
        })?;
        if other {
            let answer = workspace.update_in(cx, |_, window, cx| {
                window.prompt(
                    PromptLevel::Critical,
                    "The file is already opened in Tessera.",
                    None,
                    &["OK"],
                    cx,
                )
            })?;
            answer.await.ok();
            return Ok(());
        }
        let known = project.read_with(cx, |project, cx| {
            project
                .worktrees(cx)
                .map(|worktree| worktree.read(cx).id())
                .collect::<Vec<_>>()
        });
        let (worktree, relative) = project
            .update(cx, |project, cx| {
                project.find_or_create_worktree(&path, false, cx)
            })
            .await?;
        let (text, line_ending, encoding, bom) = buffer.read_with(cx, |buffer, _| {
            (
                buffer.as_rope().clone(),
                buffer.line_ending(),
                buffer.encoding(),
                buffer.has_bom(),
            )
        });
        let written = worktree
            .update(cx, |worktree, cx| {
                worktree.write_file(relative, text, line_ending, encoding, bom, cx)
            })
            .await;
        // A worktree made only to reach the copy's folder goes again.
        let id = worktree.read_with(cx, |worktree, _| worktree.id());
        if !known.contains(&id) {
            project.update(cx, |project, cx| project.remove_worktree(id, cx));
        }
        written?;
        Ok(())
    });
    let prompted = saved.prompt_err("Failed to save a copy", window, cx, |_, _, _| None);
    cx.spawn(async move |_, _| {
        prompted.await;
        Ok(())
    })
}

/// NppCommands.cpp:399 (`fileDelete`, NppIO.cpp:2346): asks (`doDeleteOrNot`,
/// Notepad_plus.cpp:2681), moves the file to the Trash (windows-mapping: Recycle Bin), then closes
/// its tabs in every pane without asking to save them (`doClose`).
fn move_to_trash(workspace: &mut Workspace, window: &mut Window, cx: &mut Context) -> super::Done {
    let Some((_, buffer, path)) = existing_file(workspace, cx) else {
        return super::done();
    };
    let fs = workspace.project().read(cx).fs().clone();
    let question = format!(
        "The file \"{}\"\nwill be moved to your Trash and this document will be closed.\nContinue?",
        path.display()
    );
    let answer = window.prompt(PromptLevel::Info, &question, None, &["OK", "Cancel"], cx);
    cx.spawn_in(window, async move |workspace, cx| {
        if answer.await? != 0 {
            return anyhow::Ok(());
        }
        if fs.trash(&path, RemoveOptions::default()).await.is_err() {
            let failed = workspace.update_in(cx, |_, window, cx| {
                window.prompt(
                    PromptLevel::Warning,
                    "Delete File failed",
                    None,
                    &["OK"],
                    cx,
                )
            })?;
            failed.await.ok();
            return Ok(());
        }
        let closing = workspace.update_in(cx, |workspace, window, cx| {
            let mut closing = Vec::new();
            for pane in workspace.panes().to_vec() {
                let items: Vec<_> = pane
                    .read(cx)
                    .items()
                    .filter(|item| {
                        item.act_as::<Editor>(cx)
                            .and_then(|editor| editor.read(cx).buffer().read(cx).as_singleton())
                            .is_some_and(|open| open == buffer)
                    })
                    .map(|item| item.item_id())
                    .collect();
                for item in items {
                    closing.push(pane.update(cx, |pane, cx| {
                        pane.close_item_by_id(item, SaveIntent::Skip, window, cx)
                    }));
                }
            }
            closing
        })?;
        for closed in closing {
            closed.await?;
        }
        Ok(())
    })
}

#[cfg(test)]
pub(super) mod tests {
    use std::sync::Arc;

    use editor::Editor;
    use gpui::{Entity, TestAppContext, WindowHandle};
    use workspace::{MultiWorkspace, OpenOptions, OpenVisible, Workspace};

    /// A workspace window over a `FakeFs` folder `/root` holding `files`, each opened as a tab in
    /// order, the last one active. Set up as `main` does (`real_app_state` isolates Zed's folders
    /// first); the project's file system is fake, so nothing reaches this Mac's disk or Trash.
    pub(in crate::commands) async fn window_with_files(
        cx: &mut TestAppContext,
        files: &[(&str, &str)],
    ) -> (WindowHandle<MultiWorkspace>, Entity<Workspace>) {
        let fs = fake_fs(cx, files).await;
        window_on(cx, fs, files).await
    }

    pub(in crate::commands) async fn fake_fs(
        cx: &mut TestAppContext,
        files: &[(&str, &str)],
    ) -> Arc<fs::FakeFs> {
        crate::tests::real_app_state(cx);
        let fs = fs::FakeFs::new(cx.executor());
        let tree: serde_json::Map<String, serde_json::Value> = files
            .iter()
            .map(|(name, text)| (name.to_string(), serde_json::Value::from(*text)))
            .collect();
        fs.insert_tree("/root", serde_json::Value::Object(tree))
            .await;
        fs
    }

    pub(in crate::commands) async fn window_on(
        cx: &mut TestAppContext,
        fs: Arc<fs::FakeFs>,
        files: &[(&str, &str)],
    ) -> (WindowHandle<MultiWorkspace>, Entity<Workspace>) {
        let project = project::Project::test(fs, ["/root".as_ref()], cx).await;
        let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project, window, cx));
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("window");
        for (name, _) in files {
            let open = window
                .update(cx, |_, window, cx| {
                    workspace.update(cx, |workspace, cx| {
                        workspace.open_abs_path(
                            format!("/root/{name}").into(),
                            OpenOptions {
                                visible: Some(OpenVisible::All),
                                ..Default::default()
                            },
                            window,
                            cx,
                        )
                    })
                })
                .expect("window");
            open.await.expect("opened");
        }
        cx.run_until_parked();
        (window, workspace)
    }

    /// Runs `name` as the menu does, asserting a module performs it.
    pub(in crate::commands) fn run(
        cx: &mut TestAppContext,
        window: WindowHandle<MultiWorkspace>,
        workspace: &Entity<Workspace>,
        name: &str,
    ) {
        window
            .update(cx, |_, window, cx| {
                workspace.update(cx, |workspace, cx| {
                    crate::commands::run(name, workspace, window, cx)
                        .unwrap_or_else(|| panic!("{name} is not performed"))
                        .detach();
                })
            })
            .expect("window");
        cx.run_until_parked();
    }

    /// The tab titles of the active pane, in order.
    pub(in crate::commands) fn tabs(
        cx: &mut TestAppContext,
        workspace: &Entity<Workspace>,
    ) -> Vec<String> {
        workspace.read_with(cx, |workspace, cx| {
            workspace
                .active_pane()
                .read(cx)
                .items()
                .map(|item| item.tab_content_text(0, cx).to_string())
                .collect()
        })
    }

    pub(in crate::commands) fn active_editor(
        cx: &mut TestAppContext,
        workspace: &Entity<Workspace>,
    ) -> Entity<Editor> {
        workspace
            .read_with(cx, |workspace, cx| workspace.active_item_as::<Editor>(cx))
            .expect("an editor")
    }

    fn type_text(
        cx: &mut TestAppContext,
        window: WindowHandle<MultiWorkspace>,
        editor: &Entity<Editor>,
        text: &str,
    ) {
        window
            .update(cx, |_, window, cx| {
                editor.update(cx, |editor, cx| editor.insert(text, window, cx))
            })
            .expect("window");
        cx.run_until_parked();
    }

    fn text(cx: &mut TestAppContext, editor: &Entity<Editor>) -> String {
        editor.read_with(cx, |editor, cx| editor.text(cx))
    }

    fn dirty(cx: &mut TestAppContext, editor: &Entity<Editor>) -> bool {
        editor.read_with(cx, |editor, cx| {
            editor
                .buffer()
                .read(cx)
                .as_singleton()
                .expect("one buffer")
                .read(cx)
                .is_dirty()
        })
    }

    fn answer(cx: &mut TestAppContext, button: &str) {
        assert!(cx.has_pending_prompt(), "a question before {button}");
        cx.simulate_prompt_answer(button);
        cx.run_until_parked();
    }

    /// Notepad_plus.cpp:2795: a saved file opens with the system's application; an untitled
    /// document has nothing to open.
    #[gpui::test]
    async fn default_viewer_opens_only_a_file_on_disk(cx: &mut TestAppContext) {
        let (window, workspace) = window_with_files(cx, &[("a.txt", "a")]).await;
        let target = |cx: &mut TestAppContext| {
            workspace.read_with(cx, |workspace, cx| {
                super::default_viewer_target(workspace, cx)
            })
        };
        assert_eq!(target(cx), Some(std::path::PathBuf::from("/root/a.txt")));
        window
            .update(cx, |_, window, cx| {
                workspace.update(cx, |workspace, cx| {
                    Editor::new_file(workspace, &workspace::NewFile, window, cx)
                })
            })
            .expect("window");
        cx.run_until_parked();
        assert_eq!(target(cx), None);
        // GPUI's test platform does not record `open_with_system`; with no file, nothing is sent.
        run(cx, window, &workspace, "IDM_FILE_OPEN_DEFAULT_VIEWER");
    }

    /// NppIO.cpp:588: with unsaved edits Reload asks, and only Yes discards them.
    #[gpui::test]
    async fn reload_asks_before_discarding_edits(cx: &mut TestAppContext) {
        let (window, workspace) = window_with_files(cx, &[("a.txt", "alpha")]).await;
        let editor = active_editor(cx, &workspace);
        type_text(cx, window, &editor, "x");
        run(cx, window, &workspace, "IDM_FILE_RELOAD");
        answer(cx, "No");
        assert_eq!(text(cx, &editor), "xalpha");
        run(cx, window, &workspace, "IDM_FILE_RELOAD");
        answer(cx, "Yes");
        assert_eq!(text(cx, &editor), "alpha");
        assert!(!dirty(cx, &editor));
    }

    /// NppIO.cpp:1994 with isSaveCopy: the copy has the document's encoding, byte order mark and
    /// line ending; the document keeps its path and stays unsaved.
    #[gpui::test]
    async fn save_a_copy_writes_the_document_as_it_would_be_saved(cx: &mut TestAppContext) {
        let fs = fake_fs(cx, &[]).await;
        let utf16 = |text: &str| {
            let mut bytes = vec![0xFF, 0xFE];
            bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
            bytes
        };
        fs.insert_file("/root/a.txt", utf16("one\r\ntwo")).await;
        let (window, workspace) = window_on(cx, fs.clone(), &[("a.txt", "")]).await;
        let editor = active_editor(cx, &workspace);
        type_text(cx, window, &editor, "x");
        run(cx, window, &workspace, "IDM_FILE_SAVECOPYAS");
        cx.simulate_new_path_selection(|_| Some("/root/copy.txt".into()));
        cx.run_until_parked();
        use fs::Fs as _;
        let copy = fs
            .load_bytes("/root/copy.txt".as_ref())
            .await
            .expect("the copy");
        assert_eq!(copy, utf16("xone\r\ntwo"));
        let original = fs
            .load_bytes("/root/a.txt".as_ref())
            .await
            .expect("original");
        assert_eq!(original, utf16("one\r\ntwo"));
        assert!(dirty(cx, &editor), "the document is still unsaved");
        assert_eq!(tabs(cx, &workspace), ["a.txt"]);
        let worktrees = workspace.read_with(cx, |workspace, cx| {
            workspace.project().read(cx).worktrees(cx).count()
        });
        assert_eq!(worktrees, 1, "no worktree is left for the copy");

        // Outside the project's folder too.
        fs.create_dir("/elsewhere".as_ref()).await.expect("folder");
        run(cx, window, &workspace, "IDM_FILE_SAVECOPYAS");
        cx.simulate_new_path_selection(|_| Some("/elsewhere/copy.txt".into()));
        cx.run_until_parked();
        let copy = fs
            .load_bytes("/elsewhere/copy.txt".as_ref())
            .await
            .expect("the copy");
        assert_eq!(copy, utf16("xone\r\ntwo"));
        let worktrees = workspace.read_with(cx, |workspace, cx| {
            workspace.project().read(cx).worktrees(cx).count()
        });
        assert_eq!(worktrees, 1, "the copy's worktree went again");
    }

    /// NppIO.cpp:2076: a copy onto a file open in another tab is refused and that tab is shown.
    #[gpui::test]
    async fn save_a_copy_onto_an_open_file_is_refused(cx: &mut TestAppContext) {
        let (window, workspace) = window_with_files(cx, &[("b.txt", "bee"), ("a.txt", "a")]).await;
        run(cx, window, &workspace, "IDM_FILE_SAVECOPYAS");
        cx.simulate_new_path_selection(|_| Some("/root/b.txt".into()));
        cx.run_until_parked();
        answer(cx, "OK");
        let editor = active_editor(cx, &workspace);
        assert_eq!(text(cx, &editor), "bee", "b.txt is shown, unchanged");
    }

    /// NppIO.cpp:2346: Move to Recycle Bin asks; OK moves the file to the Trash and closes its
    /// tab without asking to save it.
    #[gpui::test]
    async fn move_to_trash_asks_then_trashes_and_closes(cx: &mut TestAppContext) {
        let fs = fake_fs(cx, &[("a.txt", "a"), ("b.txt", "b")]).await;
        let (window, workspace) =
            window_on(cx, fs.clone(), &[("b.txt", "b"), ("a.txt", "a")]).await;
        let editor = active_editor(cx, &workspace);
        type_text(cx, window, &editor, "unsaved");
        run(cx, window, &workspace, "IDM_FILE_DELETE");
        answer(cx, "Cancel");
        assert!(fs.trashed_paths().is_empty());
        assert_eq!(tabs(cx, &workspace).len(), 2);
        run(cx, window, &workspace, "IDM_FILE_DELETE");
        answer(cx, "OK");
        assert!(
            !cx.has_pending_prompt(),
            "no question about the unsaved edit"
        );
        assert_eq!(
            fs.trashed_paths(),
            [std::path::PathBuf::from("/root/a.txt")]
        );
        assert_eq!(tabs(cx, &workspace), ["b.txt"]);
    }
}
