//! Seam probes for M1 (docs/specs/m1-encodings/plan.md, ticket 1): the Zed behaviors the encoding
//! design reads but had not run. They stay as canaries for each Zed bump: a failing probe means a
//! seam moved and the plan's fallback for it applies.

use std::{
    io::Cursor,
    path::{Path, PathBuf},
    pin::Pin,
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::Result;
use async_tar::Archive;
use editor::Editor;
use fs::{
    CopyOptions, CreateOptions, FileHandle, Fs, JobEventReceiver, Metadata, PathEvent, ReadSeek,
    RemoveOptions, RenameOptions, TrashId, TrashRestoreError, Watcher,
};
use futures::{AsyncRead, Stream};
use git::repository::GitRepository;
use gpui::{AppContext as _, BorrowAppContext as _, Entity, TestAppContext, WindowHandle};
use language::Buffer;
use rope::Rope;
use text::LineEnding;
use workspace::{AppState, MultiWorkspace, Pane, SaveIntent, Workspace, item::Item as _};

const BOM: &[u8] = b"\xEF\xBB\xBF";

/// One call through a door that carries document bytes.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Call {
    pub(crate) door: &'static str,
    pub(crate) path: PathBuf,
    pub(crate) bytes: Vec<u8>,
}

/// Tessera's file system (`TesseraFs` over `RealFs`) with every document door recorded.
pub(crate) struct Recorder {
    pub(crate) inner: Arc<dyn Fs>,
    pub(crate) calls: Mutex<Vec<Call>>,
    /// Each save or write that returned: its call's index, and the file's bytes read right after
    /// it succeeded (None when it was refused).
    pub(crate) landed: Mutex<Vec<(usize, Option<Vec<u8>>)>>,
}

impl Recorder {
    fn record(&self, door: &'static str, path: &Path, bytes: &[u8]) -> usize {
        let mut calls = self.calls.lock().expect("calls");
        calls.push(Call {
            door,
            path: path.to_path_buf(),
            bytes: bytes.to_vec(),
        });
        calls.len() - 1
    }

    fn landed(&self, index: usize, path: &Path, result: &Result<()>) {
        let disk = result
            .is_ok()
            .then(|| std::fs::read(path).unwrap_or_default());
        self.landed.lock().expect("landed").push((index, disk));
    }

    pub(crate) fn calls(&self) -> Vec<Call> {
        self.calls.lock().expect("calls").clone()
    }
}

#[async_trait::async_trait]
impl Fs for Recorder {
    async fn save(&self, path: &Path, text: &Rope, line_ending: LineEnding) -> Result<()> {
        let mut bytes = Vec::new();
        for chunk in text::chunks_with_line_ending(text, line_ending) {
            bytes.extend_from_slice(chunk.as_bytes());
        }
        let index = self.record("save", path, &bytes);
        let result = self.inner.save(path, text, line_ending).await;
        self.landed(index, path, &result);
        result
    }
    async fn write(&self, path: &Path, content: &[u8]) -> Result<()> {
        let index = self.record("write", path, content);
        let result = self.inner.write(path, content).await;
        self.landed(index, path, &result);
        result
    }
    async fn open_sync(&self, path: &Path) -> Result<Box<dyn ReadSeek + Send + Sync>> {
        // Through the inner open door, which `TesseraFs` decodes at (the interleaving test).
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut self.inner.open_sync(path).await?, &mut bytes)?;
        self.record("open_sync", path, &bytes);
        Ok(Box::new(Cursor::new(bytes)))
    }
    async fn load_bytes(&self, path: &Path) -> Result<Vec<u8>> {
        let bytes = self.inner.load_bytes(path).await?;
        self.record("load_bytes", path, &bytes);
        Ok(bytes)
    }

    async fn create_dir(&self, path: &Path) -> Result<()> {
        self.inner.create_dir(path).await
    }
    async fn create_symlink(&self, path: &Path, target: PathBuf) -> Result<()> {
        self.inner.create_symlink(path, target).await
    }
    async fn create_file(&self, path: &Path, options: CreateOptions) -> Result<()> {
        self.inner.create_file(path, options).await
    }
    async fn create_file_with(
        &self,
        path: &Path,
        content: Pin<&mut (dyn AsyncRead + Send)>,
    ) -> Result<()> {
        self.inner.create_file_with(path, content).await
    }
    async fn extract_tar_file(
        &self,
        path: &Path,
        content: Archive<Pin<&mut (dyn AsyncRead + Send)>>,
    ) -> Result<()> {
        self.inner.extract_tar_file(path, content).await
    }
    async fn copy_file(&self, source: &Path, target: &Path, options: CopyOptions) -> Result<()> {
        self.inner.copy_file(source, target, options).await
    }
    async fn rename(&self, source: &Path, target: &Path, options: RenameOptions) -> Result<()> {
        self.inner.rename(source, target, options).await
    }
    async fn remove_dir(&self, path: &Path, options: RemoveOptions) -> Result<()> {
        self.inner.remove_dir(path, options).await
    }
    async fn lock_file(&self, path: &Path, kind: ::fs::FileLockKind) -> Result<::fs::FileLock> {
        self.inner.lock_file(path, kind).await
    }
    async fn try_lock_file(
        &self,
        path: &Path,
        kind: ::fs::FileLockKind,
    ) -> Result<Option<::fs::FileLock>> {
        self.inner.try_lock_file(path, kind).await
    }
    async fn trash(&self, path: &Path, options: RemoveOptions) -> Result<TrashId> {
        self.inner.trash(path, options).await
    }
    async fn remove_file(&self, path: &Path, options: RemoveOptions) -> Result<()> {
        self.inner.remove_file(path, options).await
    }
    async fn open_handle(&self, path: &Path) -> Result<Arc<dyn FileHandle>> {
        self.inner.open_handle(path).await
    }
    async fn load(&self, path: &Path) -> Result<String> {
        self.inner.load(path).await
    }
    async fn atomic_write(&self, path: PathBuf, text: String) -> Result<()> {
        self.inner.atomic_write(path, text).await
    }
    async fn canonicalize(&self, path: &Path) -> Result<PathBuf> {
        self.inner.canonicalize(path).await
    }
    async fn is_file(&self, path: &Path) -> bool {
        self.inner.is_file(path).await
    }
    async fn is_dir(&self, path: &Path) -> bool {
        self.inner.is_dir(path).await
    }
    async fn metadata(&self, path: &Path) -> Result<Option<Metadata>> {
        self.inner.metadata(path).await
    }
    async fn is_symlink(&self, path: &Path) -> Result<bool> {
        self.inner.is_symlink(path).await
    }
    async fn read_link(&self, path: &Path) -> Result<PathBuf> {
        self.inner.read_link(path).await
    }
    async fn read_dir(
        &self,
        path: &Path,
    ) -> Result<Pin<Box<dyn Send + Stream<Item = Result<PathBuf>>>>> {
        self.inner.read_dir(path).await
    }
    fn start_native_watcher(&self) -> Result<()> {
        self.inner.start_native_watcher()
    }
    fn record_watcher_diagnostics(&self) -> Option<fs::fs_watcher::WatchRecording> {
        self.inner.record_watcher_diagnostics()
    }
    fn path_exists(&self, path: &Path) -> bool {
        self.inner.path_exists(path)
    }
    fn is_path_case_sensitive(&self, path: &Path) -> bool {
        self.inner.is_path_case_sensitive(path)
    }
    fn requires_poll_watcher(&self, path: &Path) -> bool {
        self.inner.requires_poll_watcher(path)
    }
    async fn watch(
        &self,
        path: &Path,
        latency: Duration,
    ) -> (
        Pin<Box<dyn Send + Stream<Item = Vec<PathEvent>>>>,
        Arc<dyn Watcher>,
    ) {
        self.inner.watch(path, latency).await
    }
    fn open_repo(
        &self,
        abs_dot_git: &Path,
        system_git_binary_path: Option<&Path>,
    ) -> Result<Arc<dyn GitRepository>> {
        self.inner.open_repo(abs_dot_git, system_git_binary_path)
    }
    async fn git_init(
        &self,
        abs_work_directory: &Path,
        fallback_branch_name: String,
    ) -> Result<()> {
        self.inner
            .git_init(abs_work_directory, fallback_branch_name)
            .await
    }
    async fn git_clone(&self, abs_work_directory: &Path, repo_url: &str) -> Result<()> {
        self.inner.git_clone(abs_work_directory, repo_url).await
    }
    async fn git_config(&self, abs_work_directory: &Path, args: Vec<String>) -> Result<String> {
        self.inner.git_config(abs_work_directory, args).await
    }
    async fn git_command(
        &self,
        git_binary_path: &Path,
        abs_work_directory: &Path,
        args: Vec<String>,
    ) -> Result<String> {
        self.inner
            .git_command(git_binary_path, abs_work_directory, args)
            .await
    }
    fn is_fake(&self) -> bool {
        self.inner.is_fake()
    }
    async fn is_case_sensitive(&self) -> bool {
        self.inner.is_case_sensitive().await
    }
    fn subscribe_to_jobs(&self) -> JobEventReceiver {
        self.inner.subscribe_to_jobs()
    }
    fn original_path_for_trash_id(&self, trash_id: TrashId) -> Option<PathBuf> {
        self.inner.original_path_for_trash_id(trash_id)
    }
    async fn restore(&self, trash_id: TrashId) -> std::result::Result<PathBuf, TrashRestoreError> {
        self.inner.restore(trash_id).await
    }
}

/// Tessera's app state (isolated Zed folders, Tessera's settings) on a recorded file system,
/// with Zed's built-in path prompts (`use_system_path_prompts` off), as the plan's Save As needs.
///
/// The recorder wraps a plain `RealFs`, not `TesseraFs`, and Tessera's document writer is unset:
/// these probes watch Zed's own seams, and `TesseraFs` decodes at `open_sync` and writes documents
/// itself (ADR 0018), which would hide what Zed does with raw bytes.
fn recorded_app_state(cx: &mut TestAppContext) -> (Arc<AppState>, Arc<Recorder>) {
    let real = crate::tests::real_app_state(cx);
    cx.update(|cx| {
        cx.remove_global::<project::buffer_store::BufferWriter>();
        cx.remove_global::<language::ReloadByteLoader>();
    });
    let raw: Arc<dyn Fs> = cx.update(|cx| fs::RealFs::new(None, cx.background_executor().clone()));
    let recorder = Arc::new(Recorder {
        inner: raw,
        calls: Mutex::default(),
        landed: Mutex::default(),
    });
    let app_state = Arc::new(AppState {
        fs: recorder.clone(),
        languages: real.languages.clone(),
        client: real.client.clone(),
        user_store: real.user_store.clone(),
        workspace_store: real.workspace_store.clone(),
        build_window_options: real.build_window_options,
        managed_resources: real.managed_resources.clone(),
        session: real.session.clone(),
    });
    cx.update(|cx| {
        cx.update_global::<settings::SettingsStore, _>(|store, cx| {
            store.update_user_settings(cx, |content| {
                content.workspace.use_system_path_prompts = Some(false);
            });
        });
    });
    (app_state, recorder)
}

/// A canonical temporary folder: macOS's `/var` is itself a symlink, which would hide the one a
/// probe makes on purpose.
fn canonical_folder() -> (tempfile::TempDir, PathBuf) {
    let folder = tempfile::tempdir().expect("temporary folder");
    let path = folder.path().canonicalize().expect("canonical");
    (folder, path)
}

/// Opens `paths` in a new window (as a launch does) and waits until `count` editors are open.
async fn window_with_editors(
    paths: Vec<PathBuf>,
    count: usize,
    app_state: Arc<AppState>,
    cx: &mut TestAppContext,
) -> (WindowHandle<MultiWorkspace>, Vec<Entity<Editor>>) {
    cx.update(|cx| crate::open_in_new_window(paths, app_state, cx))
        .await
        .expect("window");
    let window = cx
        .update(|cx| cx.windows()[0].downcast::<MultiWorkspace>())
        .expect("a workspace window");
    let mut editors = Vec::new();
    for _ in 0..400 {
        cx.run_until_parked();
        editors = window
            .read_with(cx, |multi, cx| {
                multi
                    .workspace()
                    .read(cx)
                    .items(cx)
                    .filter_map(|item| item.act_as::<Editor>(cx))
                    .collect::<Vec<_>>()
            })
            .expect("window");
        if editors.len() == count {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(editors.len(), count, "editors open");
    (window, editors)
}

fn workspace_of(
    window: WindowHandle<MultiWorkspace>,
    cx: &mut TestAppContext,
) -> Entity<Workspace> {
    window
        .read_with(cx, |multi, _| multi.workspace().clone())
        .expect("window")
}

fn singleton(editor: &Entity<Editor>, cx: &mut TestAppContext) -> Entity<Buffer> {
    editor.read_with(cx, |editor, cx| {
        editor.buffer().read(cx).as_singleton().expect("one buffer")
    })
}

/// Runs the app until `done` holds, letting real file system threads finish.
fn run_until(cx: &mut TestAppContext, mut done: impl FnMut(&mut TestAppContext) -> bool) {
    for _ in 0..400 {
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("condition never held");
}

/// Plan, "Detection bypass, NUL, binary": bytes that start with a UTF-8 BOM skip Zed's binary and
/// UTF-16 gate, its ESC bail and chardetng, on open (`open_sync`) and on reload (`load_bytes`).
/// Saves no longer pass `Fs` (ADR 0018), so the BOM matters only on the way in.
#[gpui::test]
async fn bom_prefixed_text_bypasses_detection(cx: &mut TestAppContext) {
    let (app_state, recorder) = recorded_app_state(cx);
    let (_folder, dir) = canonical_folder();
    // A PNG signature as UTF-8 (U+0089 "PNG" CR LF SUB LF) first, then NUL, ESC and a non-ASCII
    // letter that a chardetng re-decode would change.
    let text = "\u{89}PNG\r\n\x1a\ncaf\u{e9}\0\x1b[0m\nend";
    let prefixed = [BOM, text.as_bytes()].concat();

    // Control: the same bytes without the BOM are refused as binary, so the fixture trips the gate
    // the BOM bypasses. (With the PNG signature mid-text instead, Zed misread them as UTF-16LE.)
    let bare = dir.join("bare.txt");
    std::fs::write(&bare, text).expect("write");
    let (window, _) = window_with_editors(Vec::new(), 1, app_state, cx).await;
    let project =
        workspace_of(window, cx).read_with(cx, |workspace, _| workspace.project().clone());
    let refused = project
        .update(cx, |project, cx| project.open_local_buffer(&bare, cx))
        .await
        .expect_err("bytes without the BOM are refused");
    assert!(
        format!("{refused:#}").contains("Binary files are not supported"),
        "{refused:#}"
    );

    let path = dir.join("prefixed.txt");
    std::fs::write(&path, &prefixed).expect("write");
    let buffer = project
        .update(cx, |project, cx| project.open_local_buffer(&path, cx))
        .await
        .expect("BOM-prefixed bytes open as text");
    buffer.read_with(cx, |buffer, _| {
        assert_eq!(buffer.text(), "\u{89}PNG\n\x1a\ncaf\u{e9}\0\x1b[0m\nend");
        assert_eq!(buffer.line_ending(), LineEnding::Windows);
        assert_eq!(buffer.encoding(), encoding_rs::UTF_8);
        assert!(buffer.has_bom());
    });
    assert!(
        recorder
            .calls()
            .iter()
            .any(|call| call.door == "open_sync" && call.path == path && call.bytes == prefixed),
        "the open read through open_sync"
    );

    // Reload: other BOM-prefixed bytes on disk come in through `load_bytes`, undetected.
    let reloaded = "second\n\0\x1b\u{89}PNG\u{e9}";
    std::fs::write(&path, [BOM, reloaded.as_bytes()].concat()).expect("rewrite");
    let reload = buffer.update(cx, |buffer, cx| buffer.reload(cx));
    run_until(cx, |cx| {
        buffer.read_with(cx, |buffer, _| buffer.text() == reloaded)
    });
    drop(reload);
    buffer.read_with(cx, |buffer, _| {
        assert_eq!(buffer.encoding(), encoding_rs::UTF_8);
        assert!(buffer.has_bom());
    });
    assert!(
        recorder
            .calls()
            .iter()
            .any(|call| call.door == "load_bytes" && call.path == path),
        "the reload read through load_bytes"
    );
}

/// The installed `language::ReloadByteLoader` seam (ADR 0018) keeps BOM-prefixed decoding intact
/// and allows an explicit `arm_reload` (`File › Reload` / `View › Monitoring`) to succeed even
/// after a pending watcher `ReloadNeeded` event queued a `Watched` trigger for the same buffer.
#[gpui::test]
async fn reload_byte_loader_preserves_bom_and_allows_armed_reload(cx: &mut TestAppContext) {
    let app_state = crate::tests::real_app_state(cx);
    let (_folder, dir) = canonical_folder();
    let path = dir.join("reload_seam.txt");
    let first = "first\r\ncaf\u{e9}";
    std::fs::write(&path, [BOM, first.as_bytes()].concat()).expect("write initial");

    let (window, _) = window_with_editors(Vec::new(), 1, app_state, cx).await;
    let project = workspace_of(window, cx).update(cx, |workspace, _| {
        crate::documents::register(workspace);
        workspace.project().clone()
    });
    let buffer = project
        .update(cx, |project, cx| project.open_local_buffer(&path, cx))
        .await
        .expect("open BOM-prefixed file");
    cx.run_until_parked();
    let buffer_id = buffer.entity_id();
    let docs = cx
        .update(|cx| crate::documents::global(cx))
        .expect("documents installed");

    // Simulate an external write + explicit arm_reload (`File › Reload` / `View › Monitoring`).
    let updated = "second\n\0\x1b\u{89}PNG\u{e9}";
    std::fs::write(&path, [BOM, updated.as_bytes()].concat()).expect("rewrite externally");
    docs.arm_reload(buffer_id);

    let reload = buffer.update(cx, |buffer, cx| buffer.reload(cx));
    run_until(cx, |cx| {
        buffer.read_with(cx, |buffer, _| buffer.text() == updated)
    });
    drop(reload);
    buffer.read_with(cx, |buffer, _| {
        assert_eq!(buffer.encoding(), encoding_rs::UTF_8);
        assert!(buffer.has_bom());
    });
}

/// Plan, "Conversions dirty": dirty is structural, so replacing one non-break character with
/// itself dirties a clean buffer; undo cleans it and redo dirties it again; `forget_transaction`
/// takes it out of undo.
#[gpui::test]
fn noop_replace_dirties_undo_cleans(cx: &mut TestAppContext) {
    crate::tests::real_app_state(cx);
    let buffer = cx.new(|cx| Buffer::local("abc\n", cx));
    buffer.update(cx, |buffer, cx| {
        assert!(!buffer.is_dirty());
        let marker = mark(buffer, cx).expect("the no-op replace is a transaction");
        assert_eq!(buffer.text(), "abc\n");
        assert!(buffer.is_dirty(), "the marker dirties");
        assert_eq!(buffer.undo(cx), Some(marker));
        assert!(!buffer.is_dirty(), "undo cleans");
        assert_eq!(buffer.redo(cx), Some(marker));
        assert!(buffer.is_dirty(), "redo dirties");
        assert!(buffer.forget_transaction(marker).is_some());
        assert_eq!(buffer.undo(cx), None, "the marker left undo");
        assert!(buffer.is_dirty(), "a forgotten marker stays applied");
    });

    // Forgetting the marker does not empty undo, and what stays there is damaged: the marker
    // replaced the character an earlier edit typed, so undoing that edit hides a fragment that is
    // already hidden and the text does not change. ENC-MENU-1's "empty undo" needs more than
    // `forget_transaction`: every earlier transaction must go too.
    let buffer = cx.new(|cx| Buffer::local("abc\n", cx));
    buffer.update(cx, |buffer, cx| {
        buffer.edit([(0..0, "z")], None, cx);
        buffer.finalize_last_transaction();
        let marker = mark(buffer, cx).expect("marker");
        buffer.forget_transaction(marker);
        assert!(
            buffer.undo(cx).is_some(),
            "the earlier edit is still in undo"
        );
        assert_eq!(
            buffer.text(),
            "zabc\n",
            "but undoing it no longer removes its text"
        );
        assert!(buffer.is_dirty());
        assert_eq!(buffer.undo(cx), None);
    });

    // Away from the marker, forgetting it leaves an earlier edit undoable as usual; the buffer stays
    // dirty because the forgotten marker remains applied.
    let buffer = cx.new(|cx| Buffer::local("abc\n", cx));
    buffer.update(cx, |buffer, cx| {
        buffer.edit([(3..3, "z")], None, cx);
        buffer.finalize_last_transaction();
        let marker = mark(buffer, cx).expect("marker");
        buffer.forget_transaction(marker);
        assert!(buffer.undo(cx).is_some());
        assert_eq!(buffer.text(), "abc\n");
        assert!(buffer.is_dirty());
        assert_eq!(buffer.undo(cx), None);
    });
}

/// The conversion marker: the first character replaced with itself, in its own transaction.
fn mark(buffer: &mut Buffer, cx: &mut gpui::Context<Buffer>) -> Option<text::TransactionId> {
    buffer.finalize_last_transaction();
    buffer.start_transaction();
    let first = buffer.text()[..1].to_string();
    buffer.edit([(0..1, first)], None, cx);
    let id = buffer.end_transaction(cx);
    buffer.finalize_last_transaction();
    id
}

/// Save As passes the item being saved to the chooser. The chosen path stays spelled as it was
/// selected, including a linked parent, so the writer and the new tab refer to the same path.
#[gpui::test]
async fn path_prompts_reach_tessera(cx: &mut TestAppContext) {
    let (app_state, _) = recorded_app_state(cx);
    let (_folder, dir) = canonical_folder();
    std::fs::create_dir(dir.join("real")).expect("folder");
    std::os::unix::fs::symlink(dir.join("real"), dir.join("link")).expect("symlink");
    let chosen = dir.join("link").join("saved.txt");

    let (window, _) = window_with_editors(Vec::new(), 1, app_state, cx).await;
    let workspace = workspace_of(window, cx);
    // A second untitled tab, made active; the first is the one saved.
    window
        .update(cx, |_, window, cx| {
            workspace.update(cx, |workspace, cx| {
                Editor::new_file(workspace, &workspace::NewFile, window, cx)
            });
        })
        .expect("window");
    cx.run_until_parked();
    let (first, second) = workspace.read_with(cx, |workspace, cx| {
        let items: Vec<_> = workspace.items(cx).map(|item| item.boxed_clone()).collect();
        assert_eq!(items.len(), 2);
        (items[0].boxed_clone(), items[1].boxed_clone())
    });
    let first_editor = cx.update(|cx| first.act_as::<Editor>(cx)).expect("editor");
    workspace.read_with(cx, |workspace, cx| {
        let active = workspace.active_item(cx).expect("active");
        assert_eq!(
            active.item_id(),
            second.item_id(),
            "the second tab is active"
        );
    });
    window
        .update(cx, |_, window, cx| {
            first_editor.update(cx, |editor, cx| editor.insert("saved text", window, cx));
        })
        .expect("window");

    let asked = Arc::new(Mutex::new(None));
    workspace.update(cx, |workspace, _| {
        let asked = asked.clone();
        let chosen = chosen.clone();
        workspace.set_prompt_for_item_path(Box::new(move |item, suggested_name, _, _| {
            *asked.lock().expect("asked") = Some((item.item_id(), suggested_name));
            gpui::Task::ready(Some(workspace::ItemSavePath {
                path: chosen.clone(),
                prepare: Box::new(|_| true),
                format_after_save: false,
            }))
        }));
    });

    let pane = workspace.read_with(cx, |workspace, _| workspace.active_pane().clone());
    let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
    let save = window
        .update(cx, |_, window, cx| {
            let item = first.boxed_clone();
            window.spawn(cx, async move |cx| {
                Pane::save_item(project, pane, item.as_ref(), SaveIntent::SaveAs, cx).await
            })
        })
        .expect("window");
    run_until(cx, |_| chosen.exists());
    let saved = save.await.expect("Save As");
    assert!(saved);

    let (item, suggested_name) = asked
        .lock()
        .expect("asked")
        .take()
        .expect("the callback ran");
    assert_eq!(item, first.item_id());
    assert_eq!(suggested_name.as_deref(), Some("new 1"));

    let buffer = singleton(&first_editor, cx);
    let file_path = buffer.read_with(cx, |buffer, cx| {
        buffer
            .file()
            .and_then(|file| file.as_local())
            .expect("a local file")
            .abs_path(cx)
    });
    assert_eq!(
        file_path, chosen,
        "the buffer's file keeps the symlinked path"
    );
    assert_eq!(
        std::fs::read(dir.join("real").join("saved.txt")).expect("on disk"),
        b"saved text"
    );
}

/// Plan, "\"new N\"": `MultiBuffer::set_title` names an untitled editor's tab.
///
/// REFUTES plan ("`MultiBuffer::set_title` (`multi_buffer.rs:2257`) outranks the file name
/// (`2199`) and cannot be cleared, so Tessera re-sets it on `FileHandleChanged`"): the title
/// outranks the file name only in `MultiBuffer::title`. The tab text (`Editor::tab_content_text`,
/// `editor/src/items.rs:732`) asks `path_for_buffer` first, so after Save As the tab shows the
/// file name on its own while `title()` and `suggested_filename` still say "new 1". Fallback: the
/// tab needs no re-set, but Tessera must still re-set the title to the file name on
/// `FileHandleChanged`, or every reader of `title()` (a later Save As's suggested name among them)
/// keeps "new 1".
///
/// Since ticket 6 Tessera does that re-set (`documents::init`), and this probe, which runs with it,
/// checks that all three name the file after Save As.
#[gpui::test]
async fn set_title_names_the_tab(cx: &mut TestAppContext) {
    let (app_state, _) = recorded_app_state(cx);
    let (_folder, dir) = canonical_folder();
    let chosen = dir.join("named.txt");
    let (window, editors) = window_with_editors(Vec::new(), 1, app_state, cx).await;
    let editor = editors[0].clone();
    let workspace = workspace_of(window, cx);
    window
        .update(cx, |_, window, cx| {
            editor.update(cx, |editor, cx| {
                editor.insert("body", window, cx);
                editor
                    .buffer()
                    .update(cx, |buffer, cx| buffer.set_title("new 1".into(), cx));
            });
        })
        .expect("window");
    let names = |cx: &mut TestAppContext| {
        editor.read_with(cx, |editor, cx| {
            (
                editor.tab_content_text(0, cx).to_string(),
                editor.buffer().read(cx).title(cx).to_string(),
                editor.suggested_filename(cx).to_string(),
            )
        })
    };
    assert_eq!(
        names(cx),
        ("new 1".into(), "new 1".into(), "new 1".into()),
        "the title names an untitled tab"
    );

    let save = window
        .update(cx, |_, window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.save_active_item(SaveIntent::SaveAs, window, cx)
            })
        })
        .expect("window");
    cx.run_until_parked();
    let selected = chosen.clone();
    cx.simulate_new_path_selection(move |_| Some(selected));
    run_until(cx, |_| chosen.exists());
    save.await.expect("Save As");
    // Tessera's re-set on `FileHandleChanged` (`documents::init`) names the title too.
    assert_eq!(
        names(cx),
        ("named.txt".into(), "named.txt".into(), "named.txt".into()),
        "after Save As the tab, the title and the suggested name are the file's"
    );
}

/// Ticket 5 follow-up A: an edit typed while a reload's read is in flight, the buffer clean.
///
/// Upstream Zed v1.28.1's `Buffer::reload_impl` diffed the buffer's *current* text against the
/// bytes and applied it whenever no edit landed during the diff itself, so the typed text was
/// replaced and the buffer read clean. Tessera's vendored `language` (ADR 0016) adopts the file
/// only if nothing was typed since the reload began: the typed text stays, unsaved, on plain
/// `RealFs` and on `TesseraFs` alike.
#[gpui::test]
async fn reload_in_flight_keeps_typed_edit(cx: &mut TestAppContext) {
    let (recorded, _) = recorded_app_state(cx);
    let tessera = crate::tests::real_app_state(cx);
    let (window, _) = window_with_editors(Vec::new(), 1, recorded, cx).await;
    let raw_project =
        workspace_of(window, cx).read_with(cx, |workspace, _| workspace.project().clone());
    cx.update(|cx| crate::open_in_new_window(Vec::new(), tessera, cx))
        .await
        .expect("window");
    let tessera_window = cx
        .update(|cx| cx.windows()[1].downcast::<MultiWorkspace>())
        .expect("a second window");
    let tessera_project =
        workspace_of(tessera_window, cx).read_with(cx, |workspace, _| workspace.project().clone());

    for (name, project) in [("RealFs", raw_project), ("TesseraFs", tessera_project)] {
        let (_folder, dir) = canonical_folder();
        let path = dir.join("doc.txt");
        std::fs::write(&path, "disk one\n").expect("write");
        let buffer = project
            .update(cx, |project, cx| project.open_local_buffer(&path, cx))
            .await
            .expect("opened");
        std::fs::write(&path, "disk two\n").expect("rewrite");
        // The reload starts (as `ReloadNeeded` starts it), and a key is typed before its read
        // returns.
        let reload = buffer.update(cx, |buffer, cx| buffer.reload(cx));
        buffer.update(cx, |buffer, cx| buffer.edit([(0..0, "typed ")], None, cx));
        let abandoned = reload.await;
        cx.run_until_parked();
        assert!(abandoned.is_err(), "{name}: the reload is abandoned");
        buffer.read_with(cx, |buffer, _| {
            assert_eq!(
                buffer.text(),
                "typed disk one\n",
                "{name}: the typed text stays"
            );
            assert!(buffer.is_dirty(), "{name}: unsaved");
        });
    }
}

/// Ticket 8: ENC-MENU-1's "empty undo" (`SCI_EMPTYUNDOBUFFER`) without a Zed patch. Forgetting
/// every transaction on the undo and redo stacks empties both and leaves the text and the dirty
/// state as they are; the probe in `noop_replace_dirties_undo_cleans` showed that forgetting only
/// the marker is not enough.
#[gpui::test]
fn forgetting_every_transaction_empties_undo(cx: &mut TestAppContext) {
    crate::tests::real_app_state(cx);
    let buffer = cx.new(|cx| Buffer::local("abc\n", cx));
    buffer.update(cx, |buffer, cx| {
        for (at, text) in [(0, "x"), (2, "y"), (5, "z")] {
            buffer.edit([(at..at, text)], None, cx);
            buffer.finalize_last_transaction();
        }
        buffer.undo(cx);
        assert!(buffer.peek_redo_stack().is_some());
        let marker = mark(buffer, cx).expect("marker");
        assert!(
            buffer
                .peek_undo_stack()
                .is_some_and(|entry| entry.transaction_id() == marker)
        );
        while let Some(id) = buffer
            .peek_undo_stack()
            .or_else(|| buffer.peek_redo_stack())
            .map(|entry| entry.transaction_id())
        {
            buffer.forget_transaction(id);
        }
        assert_eq!(buffer.undo(cx), None, "undo is empty");
        assert_eq!(buffer.redo(cx), None, "redo is empty");
        assert_eq!(buffer.text(), "xaybc\n");
        assert!(buffer.is_dirty(), "the forgotten marker stays applied");
    });
}

/// A new window's project on `app_state`'s file system, with `folder` as a folder worktree.
async fn project_on(
    folder: &Path,
    app_state: Arc<AppState>,
    cx: &mut TestAppContext,
) -> Entity<project::Project> {
    let before = cx.update(|cx| cx.windows());
    cx.update(|cx| crate::open_in_new_window(Vec::new(), app_state, cx))
        .await
        .expect("window");
    let window = cx
        .update(|cx| {
            cx.windows()
                .into_iter()
                .find(|window| !before.contains(window))?
                .downcast::<MultiWorkspace>()
        })
        .expect("a new workspace window");
    let project =
        workspace_of(window, cx).read_with(cx, |workspace, _| workspace.project().clone());
    project
        .update(cx, |project, cx| {
            project.find_or_create_worktree(folder, true, cx)
        })
        .await
        .expect("a folder worktree");
    cx.run_until_parked();
    project
}

/// What a save leaves: the file Zed gave the buffer and the buffer's own state, with absolute
/// paths made relative to `root`.
fn after_save(buffer: &Entity<Buffer>, root: &Path, cx: &mut TestAppContext) -> String {
    buffer.read_with(cx, |buffer, cx| {
        let file = buffer.file().expect("a file");
        let local = file.as_local().expect("a local file");
        let abs = local.abs_path(cx);
        let disk = match file.disk_state() {
            language::DiskState::Present { size, .. } => format!("present {size}"),
            other => format!("{other:?}"),
        };
        format!(
            "{} rel {:?} disk {disk} entry {} private {} local {} dirty {} conflict {} saved {}",
            abs.strip_prefix(root).unwrap_or(&abs).display(),
            file.path().as_unix_str(),
            project::File::from_dyn(Some(file))
                .and_then(|file| file.project_entry_id())
                .is_some(),
            file.is_private(),
            file.is_local(),
            buffer.is_dirty(),
            buffer.has_conflict(),
            *buffer.saved_version() == buffer.version(),
        )
    })
}

/// ADR 0018: Tessera's writer ends a save as `Worktree::write_file` does (`worktree.rs:1885-1917`).
/// The same edits are saved once through the writer on `TesseraFs` and once through upstream on a
/// plain `RealFs`, in a folder worktree, for a path the worktree excludes (`.DS_Store`, which
/// `refresh_entry` leaves without an entry), in a single-file worktree, as a Save As, and as a Save
/// As into folders that do not exist yet; the file each gives the buffer, the buffer's state and
/// the bytes match.
#[gpui::test]
async fn hooked_save_matches_write_file(cx: &mut TestAppContext) {
    use project::buffer_store::BufferWriter;
    let real = crate::tests::real_app_state(cx);
    let raw_fs: Arc<dyn Fs> =
        cx.update(|cx| fs::RealFs::new(None, cx.background_executor().clone()));
    let raw = Arc::new(AppState {
        fs: raw_fs,
        languages: real.languages.clone(),
        client: real.client.clone(),
        user_store: real.user_store.clone(),
        workspace_store: real.workspace_store.clone(),
        build_window_options: real.build_window_options,
        managed_resources: real.managed_resources.clone(),
        session: real.session.clone(),
    });
    let (_hooked_folder, hooked_root) = canonical_folder();
    let (_raw_folder, raw_root) = canonical_folder();
    for root in [&hooked_root, &raw_root] {
        std::fs::create_dir(root.join("tree")).expect("folder");
        std::fs::write(root.join("tree/a.txt"), "a\n").expect("write");
        std::fs::write(root.join("tree/.DS_Store"), "d\n").expect("write");
        std::fs::write(root.join("single.txt"), "s\n").expect("write");
    }
    let hooked = project_on(&hooked_root.join("tree"), real, cx).await;
    let raw_project = project_on(&raw_root.join("tree"), raw, cx).await;
    let save = async |project: &Entity<project::Project>,
                      root: &Path,
                      name: &str,
                      save_as: Option<&str>,
                      hook: bool,
                      cx: &mut TestAppContext| {
        let buffer = project
            .update(cx, |project, cx| {
                project.open_local_buffer(root.join(name), cx)
            })
            .await
            .expect("opened");
        buffer.update(cx, |buffer, cx| buffer.edit([(0..0, "x")], None, cx));
        let writer = (!hook).then(|| cx.update(|cx| cx.remove_global::<BufferWriter>()));
        let saved = match save_as {
            None => {
                project
                    .update(cx, |project, cx| project.save_buffer(buffer.clone(), cx))
                    .await
            }
            Some(target) => {
                let worktree_id = buffer
                    .read_with(cx, |buffer, cx| {
                        buffer.file().map(|file| file.worktree_id(cx))
                    })
                    .expect("a worktree");
                let path = util::rel_path::RelPath::from_unix_str(target)
                    .expect("relative")
                    .into();
                // The panel returned the path: what is there now is approved.
                if let Some(documents) = cx.update(|cx| crate::documents::global(cx)) {
                    documents.approve(
                        buffer.entity_id(),
                        &root.join(name).parent().expect("a folder").join(target),
                    );
                }
                project
                    .update(cx, |project, cx| {
                        project.save_buffer_as(
                            buffer.clone(),
                            project::ProjectPath { worktree_id, path },
                            cx,
                        )
                    })
                    .await
            }
        };
        if let Some(writer) = writer {
            cx.update(|cx| cx.set_global(writer));
        }
        saved.expect("saved");
        cx.run_until_parked();
        let written = save_as.map_or_else(
            || root.join(name),
            |target| root.join(name).parent().expect("a folder").join(target),
        );
        (
            after_save(&buffer, root, cx),
            std::fs::read(written).expect("read back"),
        )
    };
    for (name, save_as) in [
        ("tree/a.txt", None),
        ("tree/.DS_Store", None),
        ("single.txt", None),
        ("tree/a.txt", Some("b.txt")),
        // A Save As into a folder that does not exist yet: upstream creates it (`fs.rs:1027`).
        ("tree/b.txt", Some("new/deeper/c.txt")),
    ] {
        let ours = save(&hooked, &hooked_root, name, save_as, true, cx).await;
        let upstream = save(&raw_project, &raw_root, name, save_as, false, cx).await;
        assert_eq!(ours, upstream, "{name} saved as {save_as:?}");
    }
    let excluded = save(&hooked, &hooked_root, "tree/.DS_Store", None, true, cx).await;
    assert!(
        excluded.0.contains("entry false"),
        "the excluded path has no entry: {}",
        excluded.0
    );
}

/// Seam probes for M2 (docs/specs/m2-lifecycle/plan.md, ticket 2; ADR 0015): the Zed behaviors
/// the lifecycle design reads but had not run. A failing probe selects the plan's fallback.
mod m2 {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    use ::fs::{FakeFs, Fs as _, MTime};
    use gpui::{AppContext as _, Entity, TestAppContext};
    use language::{Buffer, BufferEvent, DiskState};
    use workspace::{SplitDirection, item::ItemHandle as _};

    use super::{canonical_folder, recorded_app_state, singleton, window_with_editors};

    const PATH: &str = "/f/a.txt";

    /// A buffer open on "disk one\n" over Zed's fake file system.
    async fn fake_buffer(cx: &mut TestAppContext) -> (Arc<FakeFs>, Entity<Buffer>) {
        crate::tests::isolate_zed_folders();
        cx.update(|cx| {
            let store = settings::SettingsStore::test(cx);
            cx.set_global(store);
        });
        let fs = FakeFs::new(cx.executor());
        fs.insert_tree("/f", serde_json::json!({ "a.txt": "disk one\n" }))
            .await;
        let project = project::Project::test(fs.clone(), ["/f".as_ref()], cx).await;
        let buffer = project
            .update(cx, |project, cx| project.open_local_buffer(PATH, cx))
            .await
            .expect("open");
        cx.run_until_parked();
        (fs, buffer)
    }

    fn count_reloads(buffer: &Entity<Buffer>, cx: &mut TestAppContext) -> Arc<AtomicUsize> {
        let reloads = Arc::new(AtomicUsize::new(0));
        let counted = reloads.clone();
        cx.update(|cx| {
            cx.subscribe(buffer, move |_, event: &BufferEvent, _| {
                if matches!(event, BufferEvent::Reloaded) {
                    counted.fetch_add(1, Ordering::SeqCst);
                }
            })
            .detach()
        });
        reloads
    }

    /// Plan, "Silent reload (R)": a reload whose read fails ends at `load_bytes_task.await?`
    /// (`buffer.rs:1711`) with the buffer untouched: its text, versions and conflict state, and no
    /// `Reloaded`. Tessera's load door can therefore refuse a reload it did not arm.
    #[gpui::test]
    async fn unarmed_load_leaves_buffer_untouched(cx: &mut TestAppContext) {
        let (fs, buffer) = fake_buffer(cx).await;
        let reloads = count_reloads(&buffer, cx);
        fs.pause_events();
        fs.remove_file(PATH.as_ref(), Default::default())
            .await
            .expect("remove");
        let (version, saved) = buffer.read_with(cx, |buffer, _| {
            (buffer.version(), buffer.saved_version().clone())
        });
        let reload = buffer.update(cx, |buffer, cx| buffer.reload(cx));
        cx.run_until_parked();
        assert!(reload.await.is_err(), "the reload ended without a result");
        buffer.read_with(cx, |buffer, _| {
            assert_eq!(buffer.text(), "disk one\n");
            assert_eq!(buffer.version(), version);
            assert_eq!(*buffer.saved_version(), saved);
            assert!(!buffer.is_dirty());
            assert!(!buffer.has_conflict());
        });
        assert_eq!(reloads.load(Ordering::SeqCst), 0, "no Reloaded");
    }

    /// Plan, "Zed's conflict state (R)": a dirty buffer whose file changed is in conflict
    /// (`buffer.rs:2558-2572`). `did_reload` with the saved version kept and the file's new time
    /// acknowledges the change: no conflict, and the edits stay unsaved. The file's new time is
    /// set as `BufferStore` sets it on a worktree change (`Buffer::file_updated`), since Tessera
    /// detects changes with its own `stat`, not Zed's watcher.
    #[gpui::test]
    async fn acknowledged_time_silences_zeds_conflict(cx: &mut TestAppContext) {
        let (_fs, buffer) = fake_buffer(cx).await;
        buffer.update(cx, |buffer, cx| {
            buffer.edit([(0..0, "mine ")], None, cx);
            let file = project::File::from_dyn(buffer.file()).expect("a local file");
            let changed = project::File {
                worktree: file.worktree.clone(),
                path: file.path.clone(),
                disk_state: DiskState::Present {
                    mtime: MTime::from_seconds_and_nanos(4_000_000_000, 0),
                    size: 9,
                },
                entry_id: file.entry_id,
                is_local: true,
                is_private: file.is_private,
            };
            buffer.file_updated(Arc::new(changed), cx);
            assert!(buffer.has_conflict(), "the file changed under the edits");
        });
        buffer.update(cx, |buffer, cx| {
            let saved = buffer.saved_version().clone();
            let mtime = buffer.file().and_then(|file| file.disk_state().mtime());
            let line_ending = buffer.line_ending();
            buffer.did_reload(saved, line_ending, mtime, cx);
        });
        cx.run_until_parked();
        buffer.read_with(cx, |buffer, _| {
            assert!(!buffer.has_conflict(), "the new time is acknowledged");
            assert!(buffer.has_unsaved_edits(), "the edits stay unsaved");
            assert_eq!(buffer.text(), "mine disk one\n");
        });
    }

    /// Plan, "Restore (R)": a snapshot's payload applied over the file's text as one forgotten
    /// transaction leaves the buffer dirty, and undo cannot take the payload away.
    #[gpui::test]
    async fn payload_edit_is_dirty_and_undo_keeps_it(cx: &mut TestAppContext) {
        let (_fs, buffer) = fake_buffer(cx).await;
        buffer.update(cx, |buffer, cx| {
            buffer.start_transaction();
            let end = buffer.len();
            buffer.edit([(0..end, "payload\n")], None, cx);
            let id = buffer.end_transaction(cx).expect("a transaction");
            buffer.forget_transaction(id);
            assert!(buffer.undo(cx).is_none(), "nothing to undo");
        });
        buffer.read_with(cx, |buffer, _| {
            assert_eq!(buffer.text(), "payload\n");
            assert!(buffer.is_dirty());
            assert!(buffer.has_unsaved_edits());
        });
    }

    /// Plan, "Close questions (R)": `Pane::remove_item` (`pane.rs:2106`) closes a dirty tab without
    /// a question and without reading the file again, so No discards without a reload.
    #[gpui::test]
    async fn remove_item_discards_without_reload(cx: &mut TestAppContext) {
        let (app_state, recorder) = recorded_app_state(cx);
        let (_folder, dir) = canonical_folder();
        let path = dir.join("a.txt");
        std::fs::write(&path, b"disk\n").expect("write");
        let (window, editors) = window_with_editors(vec![path.clone()], 1, app_state, cx).await;
        let editor = editors[0].clone();
        let buffer = singleton(&editor, cx);
        buffer.update(cx, |buffer, cx| buffer.edit([(0..0, "unsaved ")], None, cx));
        let workspace = super::workspace_of(window, cx);
        let pane = workspace.read_with(cx, |workspace, _| workspace.active_pane().clone());
        let id = editor.item_id();
        window
            .update(cx, |_, window, cx| {
                pane.update(cx, |pane, cx| pane.remove_item(id, false, true, window, cx))
            })
            .expect("window");
        cx.run_until_parked();
        assert!(!cx.has_pending_prompt(), "nothing was asked");
        // The last tab's place goes to a new untitled document (VIEW-CLOSE-1 rule 6).
        assert!(pane.read_with(cx, |pane, _| pane.items().all(|item| item.item_id() != id)));
        assert!(
            !recorder
                .calls()
                .iter()
                .any(|call| call.door == "load_bytes"),
            "no reload"
        );
        assert_eq!(
            std::fs::read(&path).expect("read"),
            b"disk\n",
            "nothing saved"
        );
    }

    /// Plan, "Views (R)": Clone to Other View is Zed's split and clone (`editor/src/items.rs:880`),
    /// whose editor shows the same buffer, so the two share text and undo; and a pane emptied by
    /// `remove_item` with `close_pane_if_empty` goes, so the session never has an empty view.
    #[gpui::test]
    async fn clone_shares_text_and_undo(cx: &mut TestAppContext) {
        let (_folder, window, workspace, original, clone) = cloned(cx).await;
        let (one, two) = (singleton(&original, cx), singleton(&clone, cx));
        assert_eq!(one.entity_id(), two.entity_id(), "one buffer");
        two.update(cx, |buffer, cx| buffer.edit([(0..0, "x")], None, cx));
        assert_eq!(one.read_with(cx, |buffer, _| buffer.text()), "xdisk\n");
        one.update(cx, |buffer, cx| buffer.undo(cx));
        assert_eq!(two.read_with(cx, |buffer, _| buffer.text()), "disk\n");
        drop((window, workspace));
    }

    #[gpui::test]
    async fn emptied_pane_is_removed(cx: &mut TestAppContext) {
        let (_folder, window, workspace, _original, clone) = cloned(cx).await;
        let pane = workspace
            .read_with(cx, |workspace, _| {
                workspace.pane_for(&clone).map(|pane| pane.downgrade())
            })
            .and_then(|pane| pane.upgrade())
            .expect("the clone's pane");
        let id = clone.item_id();
        window
            .update(cx, |_, window, cx| {
                pane.update(cx, |pane, cx| pane.remove_item(id, false, true, window, cx))
            })
            .expect("window");
        cx.run_until_parked();
        assert_eq!(
            workspace.read_with(cx, |workspace, _| workspace.panes().len()),
            1
        );
    }

    /// A window on one file, split and cloned into a second pane.
    async fn cloned(
        cx: &mut TestAppContext,
    ) -> (
        tempfile::TempDir,
        gpui::WindowHandle<workspace::MultiWorkspace>,
        Entity<workspace::Workspace>,
        Entity<editor::Editor>,
        Entity<editor::Editor>,
    ) {
        let app_state = crate::tests::real_app_state(cx);
        let (folder, dir) = canonical_folder();
        let path = dir.join("a.txt");
        std::fs::write(&path, b"disk\n").expect("write");
        let (window, editors) = window_with_editors(vec![path], 1, app_state, cx).await;
        let workspace = super::workspace_of(window, cx);
        let pane = workspace.read_with(cx, |workspace, _| workspace.active_pane().clone());
        let split = window
            .update(cx, |_, window, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.split_and_clone(pane, SplitDirection::Right, window, cx)
                })
            })
            .expect("window");
        cx.run_until_parked();
        let new_pane = split.await.expect("a second pane");
        let clone = new_pane
            .read_with(cx, |pane, cx| {
                pane.active_item()
                    .and_then(|item| item.act_as::<editor::Editor>(cx))
            })
            .expect("the clone");
        assert_eq!(
            workspace.read_with(cx, |workspace, _| workspace.panes().len()),
            2
        );
        (folder, window, workspace, editors[0].clone(), clone)
    }
    /// The other half of Zed's conflict state: a reload abandoned for typing (ADR 0016) sets the
    /// `has_conflict` flag (`buffer.rs:1766`), which `did_reload` never clears; only `did_save`
    /// does (`buffer.rs:1661`), and it emits `Saved`. So "No" cannot acknowledge this conflict
    /// through `did_reload` alone (plan, ticket 2 results).
    #[gpui::test]
    async fn abandoned_reload_conflict_outlives_an_acknowledged_time(cx: &mut TestAppContext) {
        let (fs, buffer) = fake_buffer(cx).await;
        fs.pause_events();
        fs.insert_file(PATH, b"disk two\n".to_vec()).await;
        let reload = buffer.update(cx, |buffer, cx| {
            let reload = buffer.reload(cx);
            buffer.edit([(0..0, "typed ")], None, cx);
            reload
        });
        cx.run_until_parked();
        assert!(reload.await.is_err(), "the reload was abandoned");
        let saves = Arc::new(AtomicUsize::new(0));
        let counted = saves.clone();
        cx.update(|cx| {
            cx.subscribe(&buffer, move |_, event: &BufferEvent, _| {
                if matches!(event, BufferEvent::Saved) {
                    counted.fetch_add(1, Ordering::SeqCst);
                }
            })
            .detach()
        });
        buffer.update(cx, |buffer, cx| {
            assert!(buffer.has_conflict(), "the abandoned reload set the flag");
            let saved = buffer.saved_version().clone();
            let mtime = buffer.file().and_then(|file| file.disk_state().mtime());
            let line_ending = buffer.line_ending();
            buffer.did_reload(saved.clone(), line_ending, mtime, cx);
            assert!(buffer.has_conflict(), "did_reload leaves the flag");
            buffer.did_save(saved, mtime, cx);
            assert!(!buffer.has_conflict(), "did_save clears it");
            assert!(buffer.has_unsaved_edits(), "the edits stay unsaved");
        });
        assert_eq!(saves.load(Ordering::SeqCst), 1, "did_save emits Saved");
    }

    /// The question a probe's prompt builder shows, and the view that answers it.
    struct Asked {
        focus: gpui::FocusHandle,
    }

    impl gpui::EventEmitter<gpui::PromptResponse> for Asked {}

    impl gpui::Focusable for Asked {
        fn focus_handle(&self, _: &gpui::App) -> gpui::FocusHandle {
            self.focus.clone()
        }
    }

    impl gpui::Render for Asked {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            gpui::div()
        }
    }

    /// What the builder was asked (Zed's message and buttons) and what it showed.
    #[derive(Default)]
    struct Shown {
        zed: Vec<(String, Vec<String>)>,
        tessera: Vec<String>,
        view: Option<Entity<Asked>>,
    }

    /// Plan, "Close questions (R)": a close Zed owns (the tab's close button calls
    /// `close_item_by_id`, `pane.rs:3066`) asks through `App::set_prompt_builder`
    /// (`gpui/src/app.rs:3102`). Zed activates the tab first (`pane.rs:2409`) and asks while it
    /// updates the pane, so a builder reads the tab after that update to name it as its tab does
    /// and show Notepad++'s `Save file "<name>" ?`
    /// (`Notepad_plus.cpp:2585`, `:2613`); Cancel keeps the tab.
    #[gpui::test]
    async fn zed_close_question_shows_notepad_wording(cx: &mut TestAppContext) {
        let app_state = crate::tests::real_app_state(cx);
        let (window, editors) = window_with_editors(Vec::new(), 1, app_state, cx).await;
        let editor = editors[0].clone();
        singleton(&editor, cx).update(cx, |buffer, cx| buffer.edit([(0..0, "x")], None, cx));
        let shown = Arc::new(std::sync::Mutex::new(Shown::default()));
        let record = shown.clone();
        cx.update(|cx| {
            cx.set_prompt_builder(move |_, message, _, answers, handle, window, cx| {
                let view = cx.new(|cx| Asked {
                    focus: cx.focus_handle(),
                });
                {
                    let mut shown = record.lock().expect("shown");
                    shown.zed.push((
                        message.to_string(),
                        answers
                            .iter()
                            .map(|answer| answer.label().to_string())
                            .collect(),
                    ));
                    shown.view = Some(view.clone());
                }
                // Zed asks while it updates the pane, so the tab is read once that update ends,
                // as a prompt view's render would read it.
                let windows = window
                    .window_handle()
                    .downcast::<workspace::MultiWorkspace>();
                let named = record.clone();
                cx.defer(move |cx| {
                    let name = windows
                        .and_then(|multi| multi.read(cx).ok())
                        .and_then(|multi| multi.workspace().read(cx).active_item(cx))
                        .map(|item| item.tab_content_text(0, cx).to_string())
                        .unwrap_or_default();
                    let wording = format!("Save file \"{name}\" ?");
                    named.lock().expect("shown").tessera.push(wording);
                });
                handle.with_view(view, window, cx)
            })
        });
        let workspace = super::workspace_of(window, cx);
        let pane = workspace.read_with(cx, |workspace, _| workspace.active_pane().clone());
        let id = editor.item_id();
        let close = window
            .update(cx, |_, window, cx| {
                pane.update(cx, |pane, cx| {
                    pane.close_item_by_id(id, workspace::SaveIntent::Close, window, cx)
                })
            })
            .expect("window");
        cx.run_until_parked();
        let view = {
            let shown = shown.lock().expect("shown");
            assert_eq!(shown.tessera, ["Save file \"new 1\" ?"]);
            let (message, answers) = &shown.zed[0];
            // Zed's own words for an untitled buffer (`dirty_message_for`), which the builder
            // replaces.
            assert_eq!(
                message,
                "This buffer contains unsaved edits. Do you want to save it?"
            );
            assert_eq!(answers, &["Save", "Don't Save", "Cancel"]);
            shown.view.clone().expect("the question's view")
        };
        view.update(cx, |_, cx| cx.emit(gpui::PromptResponse(2)));
        cx.run_until_parked();
        close.await.ok();
        assert_eq!(
            pane.read_with(cx, |pane, _| pane.items_len()),
            1,
            "Cancel keeps it"
        );
        cx.update(|cx| cx.reset_prompt_builder());
    }
}

// M4 probes (docs/specs/m4-languages/plan.md, ticket 0; red-team item 1): the Zed seams the
// language design relies on, kept as bump canaries like the M1 probes above. A failing probe
// means the seam moved and the plan's fallback for it applies.

mod m4 {
    use std::{ops::Range, sync::Arc};

    use editor::{Anchor, MultiBufferOffset};
    use editor::{
        Editor, HighlightKey,
        display_map::{BlockPlacement, BlockProperties, BlockStyle, DisplayRow},
    };
    use gpui::{
        AppContext as _, BorrowAppContext as _, Entity, FontStyle, FontWeight, HighlightStyle,
        Hsla, IntoElement as _, Styled as _, TestAppContext, VisualTestContext,
    };
    use language::{Buffer, LanguageAwareStyling};

    fn init(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let store = settings::SettingsStore::test(cx);
            cx.set_global(store);
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            editor::init(cx);
        });
    }

    fn colour(hex: u32) -> Hsla {
        gpui::rgb(hex).into()
    }

    /// A window holding one editor over `text`, with `language` if given.
    fn editor_window<'a>(
        text: &str,
        language: Option<Arc<language::Language>>,
        cx: &'a mut TestAppContext,
    ) -> (Entity<Editor>, &'a mut VisualTestContext) {
        let buffer = cx.new(|cx| {
            let buffer = Buffer::local(text, cx);
            match language {
                Some(language) => buffer.with_language(language, cx),
                None => buffer,
            }
        });
        cx.run_until_parked();
        let (editor, cx) =
            cx.add_window_view(|window, cx| Editor::for_buffer(buffer, None, window, cx));
        cx.run_until_parked();
        (editor, cx)
    }

    fn anchors(
        editor: &Entity<Editor>,
        range: Range<usize>,
        cx: &mut VisualTestContext,
    ) -> Range<Anchor> {
        editor.update(cx, |editor, cx| {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            snapshot.anchor_after(MultiBufferOffset(range.start))
                ..snapshot.anchor_before(MultiBufferOffset(range.end))
        })
    }

    /// The style of each chunk of the first display row, as the editor's element shapes it.
    fn row_styles(
        editor: &Entity<Editor>,
        syntax: &Arc<theme::SyntaxTheme>,
        cx: &mut VisualTestContext,
    ) -> Vec<(String, Option<HighlightStyle>)> {
        let style = editor::EditorStyle {
            syntax: syntax.clone(),
            ..Default::default()
        };
        editor.update(cx, |editor, cx| {
            editor
                .display_snapshot(cx)
                .highlighted_chunks(
                    DisplayRow(0)..DisplayRow(1),
                    LanguageAwareStyling {
                        tree_sitter: true,
                        diagnostics: false,
                    },
                    &style,
                )
                .map(|chunk| (chunk.text.to_owned(), chunk.style))
                .collect()
        })
    }

    fn style_of(chunks: &[(String, Option<HighlightStyle>)], text: &str) -> HighlightStyle {
        chunks
            .iter()
            .find(|(chunk, _)| chunk == text)
            .unwrap_or_else(|| panic!("a chunk {text:?} in {chunks:?}"))
            .1
            .unwrap_or_else(|| panic!("{text:?} has a style"))
    }

    /// Plan, "Seam": a `highlight_text_key` overlay under `ConsoleAnsiHighlight` beats the syntax
    /// highlight field by field (`display_map.rs:1990-1997`, `HighlightStyle::highlight`): the
    /// fields it sets (colour, weight, italic, background) win, the ones it leaves unset keep the
    /// syntax value. Read from `highlighted_chunks`, which the editor element shapes runs from.
    #[gpui::test]
    async fn overlay_beats_syntax_keeps_bold_italic_bg(cx: &mut TestAppContext) {
        init(cx);
        let red = colour(0xcc0000);
        let syntax = Arc::new(theme::SyntaxTheme::new([(
            "keyword".to_owned(),
            HighlightStyle {
                color: Some(red),
                font_weight: Some(FontWeight::LIGHT),
                ..Default::default()
            },
        )]));
        let rust = language::rust_lang();
        rust.set_theme(&syntax);
        let (editor, cx) = editor_window("fn main() {}\n", Some(rust), cx);

        let fn_style = style_of(&row_styles(&editor, &syntax, cx), "fn");
        assert_eq!(fn_style.color, Some(red), "the syntax colours `fn`");

        let (blue, green, yellow) = (colour(0x0000cc), colour(0x00aa00), colour(0xdddd00));
        let range = anchors(&editor, 0..2, cx);
        editor.update(cx, |editor, cx| {
            editor.highlight_text_key(
                HighlightKey::ConsoleAnsiHighlight(1),
                vec![range.clone()],
                HighlightStyle {
                    color: Some(blue),
                    font_weight: Some(FontWeight::BOLD),
                    font_style: Some(FontStyle::Italic),
                    background_color: Some(green),
                    ..Default::default()
                },
                false,
                cx,
            )
        });
        let full = style_of(&row_styles(&editor, &syntax, cx), "fn");
        assert_eq!(full.color, Some(blue));
        assert_eq!(full.font_weight, Some(FontWeight::BOLD));
        assert_eq!(full.font_style, Some(FontStyle::Italic));
        assert_eq!(full.background_color, Some(green));

        editor.update(cx, |editor, cx| {
            editor.clear_highlights(HighlightKey::ConsoleAnsiHighlight(1), cx);
            editor.highlight_text_key(
                HighlightKey::ConsoleAnsiHighlight(2),
                vec![range],
                HighlightStyle {
                    background_color: Some(yellow),
                    ..Default::default()
                },
                false,
                cx,
            )
        });
        let partial = style_of(&row_styles(&editor, &syntax, cx), "fn");
        assert_eq!(partial.background_color, Some(yellow));
        assert_eq!(
            partial.color,
            Some(red),
            "an unset colour keeps the syntax colour"
        );
        assert_eq!(partial.font_weight, Some(FontWeight::LIGHT));
    }

    /// Plan, "Language identity": Zed re-detects a buffer's language when the registry changes
    /// (a Plain Text buffer is detected again, `lsp_store.rs:5544-5550`) and when its path
    /// changes (`lsp_store.rs:5138`), and says so with `BufferEvent::LanguageChanged`. A
    /// subscriber that reasserts Tessera's choice on that event keeps it: here a `.rs` file the
    /// user set to Normal Text (Zed's Plain Text) stays Plain Text through both.
    #[gpui::test]
    async fn zed_redetect_leaves_tessera_language(cx: &mut TestAppContext) {
        init(cx);
        let fs = fs::FakeFs::new(cx.executor());
        fs.insert_tree("/root", serde_json::json!({ "a.rs": "fn main() {}\n" }))
            .await;
        let project = project::Project::test(fs, ["/root".as_ref()], cx).await;
        project.read_with(cx, |project, _| {
            project.languages().add(language::rust_lang())
        });
        let buffer = project
            .update(cx, |project, cx| {
                project.open_local_buffer("/root/a.rs", cx)
            })
            .await
            .expect("buffer");
        cx.run_until_parked();
        let name = |buffer: &Entity<Buffer>, cx: &mut TestAppContext| {
            buffer.read_with(cx, |buffer, _| {
                buffer.language().map(|l| l.name().to_string())
            })
        };
        assert_eq!(
            name(&buffer, cx).as_deref(),
            Some("Rust"),
            "Zed detects Rust"
        );

        let tessera = language::PLAIN_TEXT.clone();
        let changes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let _reassert = cx.update(|cx| {
            let tessera = tessera.clone();
            let changes = changes.clone();
            cx.subscribe(&buffer, move |buffer, event, cx| {
                if let language::BufferEvent::LanguageChanged(_) = event
                    && buffer.read(cx).language() != Some(&tessera)
                {
                    changes.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    let tessera = tessera.clone();
                    buffer.update(cx, |buffer, cx| buffer.set_language(Some(tessera), cx));
                }
            })
        });
        buffer.update(cx, |buffer, cx| {
            buffer.set_language(Some(tessera.clone()), cx)
        });
        cx.run_until_parked();
        assert_eq!(name(&buffer, cx).as_deref(), Some("Plain Text"));

        // A registry change: Zed detects Rust again; the subscriber puts Plain Text back.
        project.read_with(cx, |project, _| {
            project.languages().add(language::json_lang())
        });
        cx.run_until_parked();
        assert_eq!(name(&buffer, cx).as_deref(), Some("Plain Text"));
        let after_registry = changes.load(std::sync::atomic::Ordering::SeqCst);
        assert!(
            after_registry >= 1,
            "the registry change re-detected the buffer"
        );

        // A path change (Save As).
        let path = project
            .read_with(cx, |project, cx| {
                project.find_project_path("/root/b.rs", cx)
            })
            .expect("project path");
        project
            .update(cx, |project, cx| {
                project.save_buffer_as(buffer.clone(), path, cx)
            })
            .await
            .expect("save as");
        cx.run_until_parked();
        assert_eq!(name(&buffer, cx).as_deref(), Some("Plain Text"));
        assert!(
            changes.load(std::sync::atomic::Ordering::SeqCst) > after_registry,
            "the path change re-detected the buffer"
        );
    }

    /// Plan, "Themes": a `theme::Theme` built in code, inserted with
    /// `ThemeRegistry::insert_themes` (`theme/src/registry.rs:174`) and named in the settings,
    /// becomes the active theme and reaches the painted editor: its editor background is a
    /// painted quad. Tessera's theme has an empty syntax table.
    #[gpui::test]
    async fn theme_from_struct_applies(cx: &mut TestAppContext) {
        init(cx);
        let (_editor, cx) = editor_window("text\n", None, cx);
        let background = colour(0x123456);
        cx.update(|_, cx| {
            let mut theme = theme::ActiveTheme::theme(cx).as_ref().clone();
            theme.id = "tessera-probe".into();
            theme.name = "Tessera Probe".into();
            theme.styles.colors.editor_background = background;
            theme.styles.syntax = Arc::new(theme::SyntaxTheme::new([]));
            theme::ThemeRegistry::global(cx).insert_themes([theme]);
            cx.update_global::<settings::SettingsStore, _>(|store, cx| {
                store.update_user_settings(cx, |content| {
                    content.theme.theme = Some(settings::ThemeSelection::Static(
                        settings::ThemeName("Tessera Probe".into()),
                    ));
                });
            });
        });
        cx.run_until_parked();
        cx.update(|window, cx| {
            let theme = theme::ActiveTheme::theme(cx);
            assert_eq!(theme.name.as_ref(), "Tessera Probe");
            assert_eq!(theme.colors().editor_background, background);
            let painted = window
                .painted_quads()
                .iter()
                .any(|quad| quad.background == background.into());
            assert!(painted, "the editor background is painted");
        });
    }

    /// Times one windowed refresh as `highlight.rs` will do it after a scroll: the visible rows
    /// plus one screen above and below, each token a range under one of 40
    /// `ConsoleAnsiHighlight` keys (Lexilla's style ids), every key replaced, then the visible
    /// rows' `highlighted_chunks`, which the element shapes from the re-sorted highlights
    /// (`display_map.rs:1140`). Returns each refresh's duration, sorted.
    fn windowed_refreshes(
        lines: usize,
        scrolls: usize,
        cx: &mut TestAppContext,
    ) -> Vec<[std::time::Duration; 4]> {
        init(cx);
        let line = "    let value = call(argument, 42); // a note on it\n";
        let (editor, cx) = editor_window(&line.repeat(lines), None, cx);
        let visible = editor
            .update(cx, |editor, _| editor.visible_row_count())
            .unwrap_or(60) as usize;
        let style = editor::EditorStyle {
            syntax: Arc::new(theme::SyntaxTheme::new([])),
            ..Default::default()
        };
        let styles: Vec<HighlightStyle> = (0..40u32)
            .map(|key| HighlightStyle {
                color: Some(gpui::rgb(0x10_0000 * (key + 1) + key).into()),
                font_weight: (key % 3 == 0).then_some(FontWeight::BOLD),
                background_color: (key % 5 == 0).then(|| gpui::rgb(0xeeeeee).into()),
                ..Default::default()
            })
            .collect();
        // Token offsets within one line: the runs between spaces.
        let mut tokens = Vec::new();
        let mut start = None;
        for (i, ch) in line.char_indices() {
            match (ch.is_whitespace(), start) {
                (false, None) => start = Some(i),
                (true, Some(s)) => {
                    tokens.push(s..i);
                    start = None;
                }
                _ => {}
            }
        }
        let mut times = Vec::new();
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        for _ in 0..scrolls {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let top = (seed % (lines - visible) as u64) as usize;
            editor.update_in(cx, |editor, window, cx| {
                editor.set_scroll_position(gpui::point(0., top as f64), window, cx);
            });
            let started = std::time::Instant::now();
            let mut split = [std::time::Duration::ZERO; 3];
            editor.update(cx, |editor, cx| {
                let snapshot = editor.buffer().read(cx).snapshot(cx);
                let first = top.saturating_sub(visible);
                let last = (top + 2 * visible).min(lines);
                let mut ranges: Vec<Vec<Range<Anchor>>> = vec![Vec::new(); 40];
                let mut key = 0;
                for row in first..last {
                    let base = row * line.len();
                    for token in &tokens {
                        ranges[key % 40].push(
                            snapshot.anchor_after(MultiBufferOffset(base + token.start))
                                ..snapshot.anchor_before(MultiBufferOffset(base + token.end)),
                        );
                        key += 1;
                    }
                }
                split[0] = started.elapsed();
                for (key, ranges) in ranges.into_iter().enumerate() {
                    editor.highlight_text_key(
                        HighlightKey::ConsoleAnsiHighlight(key),
                        ranges,
                        styles[key],
                        false,
                        cx,
                    );
                }
                split[1] = started.elapsed();
                let styled = editor
                    .display_snapshot(cx)
                    .highlighted_chunks(
                        DisplayRow(top as u32)..DisplayRow((top + visible) as u32),
                        LanguageAwareStyling {
                            tree_sitter: false,
                            diagnostics: false,
                        },
                        &style,
                    )
                    .filter(|chunk| chunk.style.is_some())
                    .count();
                assert!(styled >= visible, "the visible rows are styled");
            });
            let total = started.elapsed();
            times.push([split[0], split[1] - split[0], total - split[1], total]);
        }
        times
    }

    /// Prints the medians of each part and the 95th percentile of the whole; returns the latter.
    fn report(times: &[[std::time::Duration; 4]]) -> std::time::Duration {
        let part = |i: usize, at: usize| {
            let mut column: Vec<_> = times.iter().map(|t| t[i]).collect();
            column.sort();
            column[column.len() * at / 100]
        };
        let p95 = part(3, 95);
        eprintln!(
            "40 keys, 1,000,000 lines, {} scrolls: median anchors {:?}, 40 highlight_text_key {:?}, \
             visible-row chunks {:?}, total {:?}; p95 total {p95:?}",
            times.len(),
            part(0, 50),
            part(1, 50),
            part(2, 50),
            part(3, 50),
        );
        p95
    }

    /// Red-team item 1: with 40 keys over a 1,000,000-line buffer, a scroll's refresh fits the
    /// frame budget: a quarter of a 60 Hz frame (4.2 ms) at the 95th percentile, leaving the
    /// rest of the frame to Zed's layout and paint. The visible-row chunks are paid on every
    /// frame, not only on a scroll (element.rs:3244).
    ///
    /// Ignored: the budget holds for an optimised build, and a debug build of Zed is far slower.
    /// Measured on 2026-11-16 in debug (Apple silicon), 40 scrolls, 45 visible rows: anchors
    /// 7-9 ms, the 40 calls 0.3-0.7 ms, visible-row chunks 19-28 ms (0.2-0.3 ms with no
    /// highlights), p95 total 34.6 and 40.3 ms in two runs. Optimised on 2026-11-17 (`--release`,
    /// thin LTO off, 16 codegen units): anchors 0.5 ms, the calls 0.025 ms, visible-row chunks
    /// 1.7-1.8 ms, p95 total 2.92 and 2.67 ms: within budget. Run:
    /// `cargo test --release -p tessera forty_keys -- --ignored --nocapture`.
    #[gpui::test]
    #[ignore = "frame budget for an optimised build (p95 2.7-2.9 ms); debug p95 is 35-40 ms"]
    async fn forty_keys_window_within_frame_budget(cx: &mut TestAppContext) {
        let p95 = report(&windowed_refreshes(1_000_000, 40, cx));
        assert!(p95 < std::time::Duration::from_micros(4_200), "p95 {p95:?}");
    }

    /// Plan, "Decisions taken", call tips: a block placed below the caret's row
    /// (`BlockPlacement::Below`) is laid out and painted under that row, and follows it. The
    /// block's element sizes itself: a `h_full` child gets no height and is not painted.
    #[gpui::test]
    async fn block_below_caret_renders(cx: &mut TestAppContext) {
        init(cx);
        let (editor, cx) = editor_window("first\nsecond\nthird\n", None, cx);
        let tip = colour(0xab12cd);
        let block_top = |row: usize, cx: &mut VisualTestContext| {
            // The caret at the end of `row`, where a call tip opens.
            let at = editor.update_in(cx, |editor, window, cx| {
                let snapshot = editor.buffer().read(cx).snapshot(cx);
                let offset = snapshot
                    .text()
                    .match_indices('\n')
                    .nth(row)
                    .map_or(0, |(i, _)| i);
                editor.change_selections(Default::default(), window, cx, |s| {
                    s.select_ranges([MultiBufferOffset(offset)..MultiBufferOffset(offset)])
                });
                snapshot.anchor_before(MultiBufferOffset(offset))
            });
            let ids = editor.update(cx, |editor, cx| {
                editor.insert_blocks(
                    [BlockProperties {
                        placement: BlockPlacement::Below(at),
                        height: Some(2),
                        style: BlockStyle::Fixed,
                        render: Arc::new(move |_| {
                            gpui::div()
                                .w(gpui::px(200.))
                                .h(gpui::px(20.))
                                .bg(tip)
                                .into_any_element()
                        }),
                        priority: 0,
                    }],
                    None,
                    cx,
                )
            });
            cx.run_until_parked();
            let top = cx.update(|window, _| {
                window
                    .painted_quads()
                    .iter()
                    .find(|quad| quad.background == tip.into())
                    .map(|quad| quad.bounds.origin.y.as_f32())
            });
            editor.update(cx, |editor, cx| {
                editor.remove_blocks(ids.into_iter().collect(), None, cx)
            });
            cx.run_until_parked();
            top.expect("the block is painted")
        };
        let below_first = block_top(0, cx);
        let below_second = block_top(1, cx);
        // One row down per row: the block sits right under the caret's row.
        assert!(below_first > 0.0, "the block is under the first row");
        assert_eq!(
            below_second - below_first,
            below_first,
            "the block follows the caret's row"
        );
    }
}

/// Plan, "Seam", paint order: Zed paints run backgrounds (`paint_lines_background`) before
/// selections (`paint_highlights`, a layer above) and the text after both (element.rs:5952-5955),
/// so a selection shows over a Lexilla style's background. Selections are paths, which the test
/// window does not expose, so this renders the frame with Metal (`HeadlessAppContext`) and reads
/// the pixels: inside the run background, a selected pixel differs from an unselected one.
#[test]
fn selection_paints_over_run_background() {
    use editor::{Editor, HighlightKey, MultiBufferOffset};
    use gpui::{AppContext as _, BorrowAppContext as _, HighlightStyle, Hsla, px, size};

    // MacPlatform must be made on the main thread, which a test is not on; its text system alone
    // need not.
    let text_system: Arc<dyn gpui::PlatformTextSystem> =
        Arc::new(gpui_apple::AppleTextSystem::new());
    let mut cx = gpui::HeadlessAppContext::with_platform(
        text_system,
        Arc::new(()),
        gpui_platform::current_headless_renderer,
    );
    cx.update(|cx| {
        let store = settings::SettingsStore::test(cx);
        cx.set_global(store);
        theme_settings::init(theme::LoadThemes::JustBase, cx);
        editor::init(cx);
        // Square selection corners, so the selected area is the whole run.
        cx.update_global::<settings::SettingsStore, _>(|store, cx| {
            store.update_user_settings(cx, |content| {
                content.editor.rounded_selection = Some(false);
            });
        });
    });
    let run_background: Hsla = gpui::rgb(0xff0000).into();
    let line = "x".repeat(40);
    let window = cx
        .open_window(size(px(600.), px(200.)), |window, cx| {
            cx.new(|cx| {
                let buffer = cx.new(|cx| language::Buffer::local(format!("{line}\n{line}\n"), cx));
                let mut editor = Editor::for_buffer(buffer, None, window, cx);
                let snapshot = editor.buffer().read(cx).snapshot(cx);
                // Both rows carry the run background; only the first is selected.
                let whole = snapshot.anchor_after(MultiBufferOffset(0))
                    ..snapshot.anchor_before(MultiBufferOffset(2 * line.len() + 1));
                editor.highlight_text_key(
                    HighlightKey::ConsoleAnsiHighlight(0),
                    vec![whole],
                    HighlightStyle {
                        background_color: Some(run_background),
                        ..Default::default()
                    },
                    false,
                    cx,
                );
                editor.change_selections(Default::default(), window, cx, |s| {
                    s.select_ranges([MultiBufferOffset(0)..MultiBufferOffset(line.len())])
                });
                editor
            })
        })
        .expect("window");
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        let _ = window.draw(cx);
    })
    .expect("draw");
    let image = cx
        .capture_screenshot(window.into())
        .expect("Metal renders headless");

    // The unselected row is where the run background shows as itself; the selected row is the
    // one above it, over the same columns. Each row's most common colour is its background.
    let red = [255u8, 0, 0, 255];
    let pure: Vec<(u32, u32)> = image
        .enumerate_pixels()
        .filter(|(_, _, p)| p.0 == red)
        .map(|(x, y, _)| (x, y))
        .collect();
    assert!(!pure.is_empty(), "the run background is painted");
    let (top, bottom) = (
        pure.iter().map(|p| p.1).min().unwrap_or(0),
        pure.iter().map(|p| p.1).max().unwrap_or(0),
    );
    let (left, right) = (
        pure.iter().map(|p| p.0).min().unwrap_or(0),
        pure.iter().map(|p| p.0).max().unwrap_or(0),
    );
    let line_height = bottom + 1 - top;
    assert!(top >= line_height, "the unselected run is the second row");
    let most_common = |rows: std::ops::Range<u32>| {
        let mut counts = std::collections::HashMap::<[u8; 4], usize>::new();
        for y in rows {
            for x in left..=right {
                *counts.entry(image.get_pixel(x, y).0).or_default() += 1;
            }
        }
        counts
            .into_iter()
            .max_by_key(|(_, count)| *count)
            .map(|(colour, _)| colour)
            .unwrap_or_default()
    };
    let unselected = most_common(top..bottom + 1);
    let selected = most_common(top - line_height..top);
    assert_eq!(unselected, red);
    // Over the run background, not under it (it would read pure red) nor replacing it (no red).
    assert!(
        selected != red && selected[0] > selected[1].max(selected[2]),
        "{selected:?}"
    );
}
