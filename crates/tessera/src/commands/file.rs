//! Tessera's handlers for the File menu commands no Zed action performs
//! (docs/specs/command-wave/map.md, SMALL rows). Each cites its `NppCommands.cpp` line at v8.9.9.

use std::path::PathBuf;

use editor::Editor;
use gpui::{Entity, PromptLevel, Window};
use language::Buffer;
use project::DirectoryLister;
use workspace::notifications::DetachAndPromptErr as _;
use workspace::{Item as _, Workspace};

type Context<'a> = gpui::Context<'a, Workspace>;

/// The `IDM_*` names this module performs that act only on the editor and its open documents
/// (ADR 0021; `tessera-cli run` performs them).
pub(crate) const STAYS_IN: &[&str] = &[];

/// The commands here whose handler reaches past the editor: the disk, Terminal, the default viewer, a folder chosen in a panel (ADR 0021; `tessera-cli
/// run` refuses them).
pub(crate) const REACHES_OUT: &[&str] = &[
    "IDM_FILE_OPEN_CMD",
    "IDM_FILE_OPEN_POWERSHELL",
    "IDM_FILE_OPEN_DEFAULT_VIEWER",
    "IDM_FILE_RELOAD",
    "IDM_FILE_SAVECOPYAS",
    "IDM_FILE_DELETE",
    "IDM_FILE_OPENFOLDERASWORKSPACE",
    "IDM_EDIT_TOGGLESYSTEMREADONLY",
];

pub(crate) fn run(
    name: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context,
) -> super::Done {
    match name {
        "IDM_FILE_RELOAD" => return reload(workspace, window, cx),
        // NppCommands.cpp:325-359
        "IDM_FILE_OPENFOLDERASWORKSPACE" => {
            crate::panels::folder_workspace::open_folder(window, cx)
        }
        "IDM_FILE_SAVECOPYAS" => return save_a_copy_as(workspace, window, cx),
        "IDM_FILE_DELETE" => return move_to_trash(workspace, window, cx),
        "IDM_EDIT_TOGGLESYSTEMREADONLY" => return toggle_system_read_only(workspace, window, cx),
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
    // `DocReloadWarning` (`NppIO.cpp:592`): its message is the question.
    let (_, question) = crate::localization::message(
        cx,
        "DocReloadWarning",
        "Reload",
        "Are you sure you want to reload the current file and lose the changes made in Notepad++?",
        0,
        None,
    );
    let question = crate::menus::rename_app(&question);
    let answer = window.prompt(PromptLevel::Warning, &question, None, &["Yes", "No"], cx);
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
/// encoded as Save encodes it, is written to a chosen path through M1's document door
/// (`crate::fs::save_copy`, `safe_save`; ADR 0018), never Zed's raw `Fs`. The document keeps its
/// path and its unsaved state (Buffer.cpp:1706-1710). A path open in another tab is refused, and
/// that tab is shown, as Notepad++ does (NppIO.cpp:2076); the door refuses any other claim.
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
        cx.update(|_, cx| crate::fs::save_copy(&buffer, &path, cx))?
            .await
    });
    let prompted = saved.prompt_err("Failed to save a copy", window, cx, |_, _, _| None);
    cx.spawn(async move |_, _| {
        prompted.await;
        Ok(())
    })
}

/// NppCommands.cpp:399 (`fileDelete`, NppIO.cpp:2346): asks (`doDeleteOrNot`,
/// Notepad_plus.cpp:2681), then M1's document door (`crate::fs::trash`; ADR 0018) moves the file
/// to the Trash (windows-mapping: Recycle Bin) and closes its tabs in every pane without asking to
/// save them (`doClose`). A refusal or failure is Notepad++'s "Delete File failed", with the
/// reason.
fn move_to_trash(workspace: &mut Workspace, window: &mut Window, cx: &mut Context) -> super::Done {
    let Some((_, buffer, path)) = existing_file(workspace, cx) else {
        return super::done();
    };
    let question = format!(
        "The file \"{}\"\nwill be moved to your Trash and this document will be closed.\nContinue?",
        path.display()
    );
    let answer = window.prompt(PromptLevel::Info, &question, None, &["OK", "Cancel"], cx);
    cx.spawn_in(window, async move |workspace, cx| {
        if answer.await? != 0 {
            return anyhow::Ok(());
        }
        let trashing = cx.update(|_, cx| crate::fs::trash(&buffer, cx))?;
        if let Err(error) = trashing.await {
            let reason = error.to_string();
            let failed = workspace.update_in(cx, |_, window, cx| {
                window.prompt(
                    PromptLevel::Warning,
                    "Delete File failed",
                    Some(&reason),
                    &["OK"],
                    cx,
                )
            })?;
            failed.await.ok();
        }
        Ok(())
    })
}

/// Edit › Read-Only Attribute in Windows (NppCommands.cpp:2301-2326; EDIT-RO-2): Windows'
/// `FILE_ATTRIBUTE_READONLY` is macOS's owner write bit, flipped through the document door
/// (`crate::fs::toggle_owner_write`), then the buffer's capability follows as
/// `buf->setFileReadOnly` does. A failure is Notepad++'s "Changing file read-only attribute
/// failed", with the reason.
fn toggle_system_read_only(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context,
) -> super::Done {
    let Some((_, buffer, _)) = existing_file(workspace, cx) else {
        return super::done();
    };
    let toggling = crate::fs::toggle_owner_write(&buffer, cx);
    cx.spawn_in(window, async move |workspace, cx| {
        match toggling.await {
            Ok(read_only) => buffer.update(cx, |buffer, cx| {
                use language::Capability;
                // Zed keeps one read-only flag: a writable file clears Edit › Read-Only too.
                match (read_only, buffer.capability()) {
                    (true, Capability::ReadWrite) => buffer.set_capability(Capability::Read, cx),
                    (false, Capability::Read) => buffer.set_capability(Capability::ReadWrite, cx),
                    _ => {}
                }
            }),
            Err(error) => {
                let reason = error.to_string();
                let failed = workspace.update_in(cx, |_, window, cx| {
                    window.prompt(
                        PromptLevel::Warning,
                        "Changing file read-only attribute failed",
                        Some(&reason),
                        &["OK"],
                        cx,
                    )
                })?;
                failed.await.ok();
            }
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

    /// A folder outside Tessera's data and temporary folders, where Zed's raw writes are refused
    /// (ADR 0018): a command that reached `Fs` instead of the document door fails here.
    fn user_folder() -> (tempfile::TempDir, std::path::PathBuf) {
        let folder = tempfile::tempdir_in(std::env::current_dir().expect("cwd")).expect("folder");
        let root = folder.path().canonicalize().expect("canonical");
        (folder, root)
    }

    /// Runs the executor until `done` or about four seconds, letting the door's blocking threads
    /// finish; whether `done` held.
    fn reached(cx: &mut TestAppContext, mut done: impl FnMut(&mut TestAppContext) -> bool) -> bool {
        for _ in 0..400 {
            cx.run_until_parked();
            if done(cx) {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        false
    }

    fn until(cx: &mut TestAppContext, done: impl FnMut(&mut TestAppContext) -> bool) {
        assert!(reached(cx, done), "condition never held");
    }

    /// A window on Tessera's own file system over this Mac's disk, as `main` opens one, with
    /// `paths` opened as tabs in order, the last one active.
    async fn window_on_disk(
        cx: &mut TestAppContext,
        paths: &[std::path::PathBuf],
    ) -> (WindowHandle<MultiWorkspace>, Entity<Workspace>) {
        let app_state = crate::tests::real_app_state(cx);
        cx.update(|cx| crate::open_in_new_window(vec![paths[0].clone()], app_state, cx))
            .await
            .expect("window");
        let window = cx
            .update(|cx| cx.windows().last()?.downcast::<MultiWorkspace>())
            .expect("a workspace window");
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("window");
        until(cx, |cx| {
            workspace.read_with(cx, |workspace, cx| workspace.items(cx).count() == 1)
        });
        for path in &paths[1..] {
            let open = window
                .update(cx, |_, window, cx| {
                    workspace.update(cx, |workspace, cx| {
                        workspace.open_abs_path(path.clone(), OpenOptions::default(), window, cx)
                    })
                })
                .expect("window");
            open.await.expect("opened");
        }
        cx.run_until_parked();
        (window, workspace)
    }

    fn utf16(text: &str) -> Vec<u8> {
        let mut bytes = vec![0xFF, 0xFE];
        bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        bytes
    }

    /// NppIO.cpp:1994 with isSaveCopy: the copy has the document's encoding, byte order mark and
    /// line ending; the document keeps its path and stays unsaved. On this Mac's disk, outside
    /// Tessera's own folders, through the document door (`crate::fs::save_copy`).
    #[gpui::test]
    async fn save_a_copy_writes_the_document_as_it_would_be_saved(cx: &mut TestAppContext) {
        let (_folder, root) = user_folder();
        let a = root.join("a.txt");
        std::fs::write(&a, utf16("one\r\ntwo")).expect("seed");
        let (window, workspace) = window_on_disk(cx, std::slice::from_ref(&a)).await;
        let worktrees = |cx: &mut TestAppContext| {
            workspace.read_with(cx, |workspace, cx| {
                workspace.project().read(cx).worktrees(cx).count()
            })
        };
        let before = worktrees(cx);
        let editor = active_editor(cx, &workspace);
        let titles = tabs(cx, &workspace);
        type_text(cx, window, &editor, "x");
        let copy = root.join("copy.txt");
        run(cx, window, &workspace, "IDM_FILE_SAVECOPYAS");
        let chosen = copy.clone();
        cx.simulate_new_path_selection(move |_| Some(chosen));
        until(cx, |cx| copy.exists() || cx.has_pending_prompt());
        assert!(!cx.has_pending_prompt(), "the copy was not refused");
        assert_eq!(
            std::fs::read(&copy).expect("the copy"),
            utf16("xone\r\ntwo")
        );
        assert_eq!(std::fs::read(&a).expect("original"), utf16("one\r\ntwo"));
        assert!(dirty(cx, &editor), "the document is still unsaved");
        assert_eq!(tabs(cx, &workspace), titles, "one tab, its title unchanged");

        // Outside the document's folder too, and no worktree is made for it.
        let (_elsewhere, other) = user_folder();
        let copy = other.join("copy.txt");
        run(cx, window, &workspace, "IDM_FILE_SAVECOPYAS");
        let chosen = copy.clone();
        cx.simulate_new_path_selection(move |_| Some(chosen));
        until(cx, |cx| copy.exists() || cx.has_pending_prompt());
        assert!(!cx.has_pending_prompt(), "the copy was not refused");
        assert_eq!(
            std::fs::read(&copy).expect("the copy"),
            utf16("xone\r\ntwo")
        );
        assert_eq!(worktrees(cx), before, "no worktree for the copy");
    }

    /// NppIO.cpp:2076: a copy onto a file open in another tab is refused and that tab is shown.
    #[gpui::test]
    async fn save_a_copy_onto_an_open_file_is_refused(cx: &mut TestAppContext) {
        let (_folder, root) = user_folder();
        let (a, b) = (root.join("a.txt"), root.join("b.txt"));
        std::fs::write(&a, "a").expect("seed");
        std::fs::write(&b, "bee").expect("seed");
        let (window, workspace) = window_on_disk(cx, &[b.clone(), a.clone()]).await;
        run(cx, window, &workspace, "IDM_FILE_SAVECOPYAS");
        let chosen = b.clone();
        cx.simulate_new_path_selection(move |_| Some(chosen));
        until(cx, |cx| cx.has_pending_prompt());
        answer(cx, "OK");
        let editor = active_editor(cx, &workspace);
        assert_eq!(text(cx, &editor), "bee", "b.txt is shown, unchanged");
        assert_eq!(std::fs::read(&b).expect("read"), b"bee");
    }

    /// EDIT-RO-2: Read-Only Attribute in Windows clears and sets the owner write bit of the bound
    /// file by descriptor, and the buffer's read-only state follows (NppCommands.cpp:2301-2326).
    #[gpui::test]
    async fn read_only_attribute_flips_the_owner_write_bit(cx: &mut TestAppContext) {
        use std::os::unix::fs::PermissionsExt as _;
        let (_folder, root) = user_folder();
        let a = root.join("a.txt");
        std::fs::write(&a, "a").expect("seed");
        std::fs::set_permissions(&a, std::fs::Permissions::from_mode(0o640)).expect("chmod");
        let (window, workspace) = window_on_disk(cx, std::slice::from_ref(&a)).await;
        let editor = active_editor(cx, &workspace);
        let buffer = editor.read_with(cx, |editor, cx| {
            editor.buffer().read(cx).as_singleton().expect("one buffer")
        });
        let mode = || std::fs::metadata(&a).expect("stat").permissions().mode() & 0o7777;
        let capability = |cx: &mut TestAppContext| buffer.read_with(cx, |b, _| b.capability());
        run(cx, window, &workspace, "IDM_EDIT_TOGGLESYSTEMREADONLY");
        assert!(reached(cx, |_| mode() == 0o440), "u-w: {:o}", mode());
        assert!(reached(cx, |cx| capability(cx) == language::Capability::Read));
        run(cx, window, &workspace, "IDM_EDIT_TOGGLESYSTEMREADONLY");
        assert!(reached(cx, |_| mode() == 0o640), "u+w: {:o}", mode());
        assert!(reached(cx, |cx| capability(cx) == language::Capability::ReadWrite));
        assert!(!cx.has_pending_prompt());
    }

    /// EDIT-RO-2: a file replaced on disk since it was read is not the bound file: its mode stays
    /// and Notepad++'s failure title says why.
    #[gpui::test]
    async fn read_only_attribute_refuses_a_replaced_file(cx: &mut TestAppContext) {
        use std::os::unix::fs::PermissionsExt as _;
        let (_folder, root) = user_folder();
        let a = root.join("a.txt");
        std::fs::write(&a, "a").expect("seed");
        let (window, workspace) = window_on_disk(cx, std::slice::from_ref(&a)).await;
        let other = root.join("other.txt");
        std::fs::write(&other, "b").expect("seed");
        std::fs::set_permissions(&other, std::fs::Permissions::from_mode(0o644)).expect("chmod");
        std::fs::rename(&other, &a).expect("replace");
        run(cx, window, &workspace, "IDM_EDIT_TOGGLESYSTEMREADONLY");
        assert!(
            reached(cx, |cx| cx.has_pending_prompt()),
            "the failure is said"
        );
        let mode = std::fs::metadata(&a).expect("stat").permissions().mode() & 0o7777;
        assert_eq!(mode, 0o644);
        answer(cx, "OK");
    }

    /// NppIO.cpp:2346: Move to Recycle Bin asks; OK moves the file to this Mac's Trash through
    /// the document door (`crate::fs::trash`) and closes its tab without asking to save it.
    #[gpui::test]
    async fn move_to_trash_asks_then_trashes_and_closes(cx: &mut TestAppContext) {
        let (_folder, root) = user_folder();
        let (a, b) = (root.join("a.txt"), root.join("b.txt"));
        std::fs::write(&a, "a").expect("seed");
        std::fs::write(&b, "b").expect("seed");
        let (window, workspace) = window_on_disk(cx, &[b.clone(), a.clone()]).await;
        // Puts the file back even when an assertion fails.
        let restorer = crate::fs::TrashRestorer::new(cx);
        let editor = active_editor(cx, &workspace);
        type_text(cx, window, &editor, "unsaved");
        run(cx, window, &workspace, "IDM_FILE_DELETE");
        answer(cx, "Cancel");
        assert!(a.exists());
        assert_eq!(tabs(cx, &workspace).len(), 2);
        run(cx, window, &workspace, "IDM_FILE_DELETE");
        answer(cx, "OK");
        // The tab closes once the door has recorded the trashed file.
        let closed = reached(cx, |cx| {
            tabs(cx, &workspace).len() == 1 || cx.has_pending_prompt()
        });
        let refused = cx.has_pending_prompt();
        let gone = !a.exists();
        let left = tabs(cx, &workspace);
        // Back out of the Trash before any assertion can fail.
        let restored = restorer.restore();
        assert!(!refused, "no question about the unsaved edit, no failure");
        assert!(
            closed && gone,
            "the file left its folder and its tab closed"
        );
        assert_eq!(restored.len(), 1);
        assert_eq!(left.len(), 1);
        assert!(left[0].ends_with("b.txt"), "{left:?}");
    }
}
