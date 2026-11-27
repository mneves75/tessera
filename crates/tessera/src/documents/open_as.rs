//! `doOpen`'s first look at a file (`NppIO.cpp:332-345`): a file whose extension is config.xml's
//! `sessionExt` loads as a session, one with `workspaceExt` opens in Project Panel 1, and neither
//! opens as a document (docs/spec/06-commands.md, FILE-OPEN-EXT-1). The load door asks
//! [`Documents::opens_as_other`] before it reads a file to open.

use std::path::{Path, PathBuf};

use futures::{StreamExt as _, channel::mpsc};
use gpui::App;
use npp_core::formats::session::has_defined_ext;

use super::Documents;

/// What a file of a defined extension opens as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OpenAs {
    Session,
    Workspace,
}

/// config.xml's `sessionExt` and `workspaceExt`, kept for the load door's threads, and the
/// channel to the main thread that opens such files.
#[derive(Default)]
pub(super) struct Door {
    session_ext: String,
    workspace_ext: String,
    send: Option<mpsc::UnboundedSender<(PathBuf, OpenAs)>>,
    /// Files the load door refused to open as documents, until Zed's "could not open" tab for
    /// each is taken away ([`Documents::turned_away`]).
    turned_away: std::collections::HashSet<PathBuf>,
    /// Paths a plugin's `openFile` is opening, with how many such opens are in flight: they open
    /// as documents whatever their extension ([`Documents::open_as_document`]).
    as_document: std::collections::HashMap<PathBuf, usize>,
}

/// A plugin's open of a path in flight ([`Documents::open_as_document`]); the path is the user's
/// to open as a session or workspace again once every such open has ended.
pub(crate) struct AsDocument {
    documents: std::sync::Arc<Documents>,
    path: PathBuf,
}

impl Drop for AsDocument {
    fn drop(&mut self) {
        let mut state = self.documents.lock();
        let opens = &mut state.open_as.as_document;
        if let Some(count) = opens.get_mut(&self.path) {
            *count -= 1;
            if *count == 0 {
                opens.remove(&self.path);
            }
        }
    }
}

fn extensions(cx: &App) -> (String, String) {
    let value = |name: &str| {
        cx.try_global::<crate::preferences::Preferences>()
            .and_then(|preferences| preferences.config.value(name, None))
            .unwrap_or_default()
            .trim()
            .to_owned()
    };
    (value("sessionExt"), value("workspaceExt"))
}

pub(super) fn init(documents: std::sync::Arc<Documents>, cx: &mut App) {
    let set = |documents: &Documents, cx: &App| {
        let (session_ext, workspace_ext) = extensions(cx);
        let mut state = documents.lock();
        state.open_as.session_ext = session_ext;
        state.open_as.workspace_ext = workspace_ext;
    };
    set(&documents, cx);
    let watched = documents.clone();
    cx.observe_global::<crate::preferences::Preferences>(move |cx| set(&watched, cx))
        .detach();
    let (send, mut opened) = mpsc::unbounded();
    documents.lock().open_as.send = Some(send);
    cx.spawn(async move |cx| {
        while let Some((path, kind)) = opened.next().await {
            cx.update(|cx| crate::commands::file::open_as(path, kind, cx));
        }
    })
    .detach();
}

impl Documents {
    /// What `name` opens as, by its extension alone (`isFileSession`, `isFileWorkspace`).
    pub(crate) fn defined_kind(&self, name: &str) -> Option<OpenAs> {
        let state = self.lock();
        if has_defined_ext(name, &state.open_as.session_ext) {
            Some(OpenAs::Session)
        } else if has_defined_ext(name, &state.open_as.workspace_ext) {
            Some(OpenAs::Workspace)
        } else {
            None
        }
    }

    /// The load door refused to open `path` as a document: Notepad++ shows nothing in its place.
    pub(crate) fn turn_away(&self, path: &Path) {
        self.lock().open_as.turned_away.insert(path.to_path_buf());
    }

    /// Whether a "could not open" tab for `path` stands for a file the door turned away; the
    /// mark goes with the answer.
    pub(crate) fn turned_away(&self, path: &Path) -> bool {
        self.lock().open_as.turned_away.remove(path)
    }

    /// A plugin's `openFile` of `path` opens it as a document, never as a session or workspace,
    /// until the guard drops: loading a session would open, as the user's, files the user never
    /// allowed that plugin (review 5, P1; ADR 0020).
    pub(crate) fn open_as_document(self: &std::sync::Arc<Self>, path: &Path) -> AsDocument {
        *self
            .lock()
            .open_as
            .as_document
            .entry(path.to_path_buf())
            .or_default() += 1;
        AsDocument {
            documents: self.clone(),
            path: path.to_path_buf(),
        }
    }

    /// The load door's check before it reads a file to open (`NppIO.cpp:332-345`): an existing
    /// file of a defined extension is not read as a document; it is sent to open as what it is,
    /// unless a plugin is opening it.
    pub(crate) fn opens_as_other(&self, path: &Path) -> bool {
        let Some(kind) = self.defined_kind(&path.to_string_lossy()) else {
            return false;
        };
        if self.lock().open_as.as_document.contains_key(path) {
            return false;
        }
        if !path.is_file() {
            return false;
        }
        if let Some(send) = &self.lock().open_as.send {
            send.unbounded_send((path.to_path_buf(), kind)).ok();
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use editor::Editor;
    use gpui::{Entity, TestAppContext};
    use npp_core::formats::session::{FileEntry, Session, SessionFile};
    use workspace::{MultiWorkspace, Workspace, invalid_item_view::InvalidItemView};

    fn until(cx: &mut TestAppContext, mut done: impl FnMut(&mut TestAppContext) -> bool) {
        for _ in 0..400 {
            cx.run_until_parked();
            if done(cx) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("condition never held");
    }

    /// The names of the files the workspace's editors show, and how many "could not open" tabs
    /// it has.
    fn tabs(workspace: &Entity<Workspace>, cx: &mut TestAppContext) -> (Vec<String>, usize) {
        workspace.read_with(cx, |workspace, cx| {
            let names = workspace
                .items(cx)
                .filter_map(|item| item.act_as::<Editor>(cx))
                .filter_map(|editor| {
                    let buffer = editor.read(cx).buffer().read(cx).as_singleton()?;
                    Some(buffer.read(cx).file()?.file_name(cx).to_owned())
                })
                .collect();
            let broken = workspace
                .items(cx)
                .filter(|item| item.downcast::<InvalidItemView>().is_some())
                .count();
            (names, broken)
        })
    }

    async fn window_on(
        file: std::path::PathBuf,
        cx: &mut TestAppContext,
    ) -> (gpui::WindowHandle<MultiWorkspace>, Entity<Workspace>) {
        let app_state = crate::tests::real_app_state(cx);
        cx.update(|cx| crate::open_in_new_window(vec![file], app_state, cx))
            .await
            .expect("window");
        let window = cx
            .update(|cx| cx.windows()[0].downcast::<MultiWorkspace>())
            .expect("a workspace window");
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("window");
        until(cx, |cx| tabs(&workspace, cx).0.len() == 1);
        (window, workspace)
    }

    fn open(
        window: gpui::WindowHandle<MultiWorkspace>,
        workspace: &Entity<Workspace>,
        path: std::path::PathBuf,
        cx: &mut TestAppContext,
    ) {
        let opening = window
            .update(cx, |_, window, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.open_abs_path(path, Default::default(), window, cx)
                })
            })
            .expect("window");
        cx.spawn(async move |_| opening.await.ok()).detach();
    }

    fn prefer(entry: &str, raw: &str, cx: &mut TestAppContext) {
        cx.update(|cx| {
            cx.global_mut::<crate::preferences::Preferences>()
                .change(entry, None, raw)
        });
        cx.run_until_parked();
    }

    /// NppIO.cpp:332-336, 2435-2457: a file of `sessionExt` opened as any file is loads as a
    /// session; it opens as no document and leaves no "could not open" tab. Without the
    /// extension defined it is a document.
    #[gpui::test]
    async fn a_session_extension_file_loads_as_a_session(cx: &mut TestAppContext) {
        let folder = tempfile::tempdir().expect("folder");
        let root = folder.path().canonicalize().expect("canonical");
        let (small, listed) = (root.join("small.txt"), root.join("listed.txt"));
        std::fs::write(&small, "s\n").expect("small");
        std::fs::write(&listed, "l\n").expect("listed");
        let mut session = Session::default();
        session.main_view.files = vec![FileEntry::new(listed.to_string_lossy())];
        let file = root.join("work.TSess");
        std::fs::write(&file, SessionFile::from(session).to_bytes().expect("bytes")).expect("seed");
        let (window, workspace) = window_on(small, cx).await;
        prefer("sessionExt", ".tsess", cx);
        open(window, &workspace, file.clone(), cx);
        until(cx, |cx| tabs(&workspace, cx).0.len() == 2);
        assert_eq!(
            tabs(&workspace, cx),
            (vec!["small.txt".to_owned(), "listed.txt".to_owned()], 0)
        );
        prefer("sessionExt", "", cx);
        open(window, &workspace, file, cx);
        until(cx, |cx| tabs(&workspace, cx).0.len() == 3);
        assert!(tabs(&workspace, cx).0.contains(&"work.TSess".to_owned()));
    }

    /// NppIO.cpp:338-345, 2459-2481: a file of `workspaceExt` opens in Project Panel 1.
    #[gpui::test]
    async fn a_workspace_extension_file_opens_in_project_panel_1(cx: &mut TestAppContext) {
        let folder = tempfile::tempdir().expect("folder");
        let root = folder.path().canonicalize().expect("canonical");
        let small = root.join("small.txt");
        std::fs::write(&small, "s\n").expect("small");
        let file = root.join("web.tws");
        std::fs::write(
            &file,
            "<NotepadPlus><Project name=\"Web\"><File name=\"a.txt\" /></Project></NotepadPlus>",
        )
        .expect("seed");
        let (window, workspace) = window_on(small, cx).await;
        prefer("workspaceExt", "tws", cx);
        open(window, &workspace, file.clone(), cx);
        let panel = |cx: &mut TestAppContext| {
            workspace.read_with(cx, |workspace, cx| {
                workspace
                    .panel::<crate::panels::project::ProjectPanel<1>>(cx)
                    .and_then(|panel| panel.read(cx).workspace_file())
            })
        };
        until(cx, |cx| panel(cx).is_some());
        assert_eq!(panel(cx), Some(file.clone()));
        assert_eq!(tabs(&workspace, cx), (vec!["small.txt".to_owned()], 0));
        // `setWorkSpaceFilePath(0, …)` (NppIO.cpp:340): the panel shown again reopens it.
        assert_eq!(
            cx.update(|cx| cx
                .global::<crate::preferences::Preferences>()
                .config
                .workspace_files[0]
                .clone()),
            file.to_string_lossy()
        );
    }

    /// Review 5, P2: a session file opened as a file is asked the 2 GB question first, as a
    /// document is (`Buffer.cpp:2042-2084`); No opens nothing and loads nothing. The file is
    /// sparse.
    #[gpui::test]
    async fn a_2gb_session_file_asks_first(cx: &mut TestAppContext) {
        let folder = tempfile::tempdir().expect("folder");
        let root = folder.path().canonicalize().expect("canonical");
        let small = root.join("small.txt");
        std::fs::write(&small, "s\n").expect("small");
        let huge = root.join("huge.tsess");
        std::fs::File::create(&huge)
            .and_then(|file| file.set_len(i32::MAX as u64))
            .expect("sparse");
        let (window, workspace) = window_on(small, cx).await;
        prefer("sessionExt", "tsess", cx);
        open(window, &workspace, huge, cx);
        until(cx, |cx| cx.has_pending_prompt());
        let (message, _) = cx.pending_prompt().expect("asked");
        assert!(message.contains("2GB+"), "{message}");
        cx.simulate_prompt_answer("No");
        until(cx, |cx| !cx.has_pending_prompt());
        assert_eq!(tabs(&workspace, cx), (vec!["small.txt".to_owned()], 0));
    }

    /// Review 5, P2: a session file opened as a file is read bound with session.xml's byte cap,
    /// off the UI thread: one past it loads nothing and says the session is not valid.
    #[gpui::test]
    async fn a_session_file_past_the_cap_loads_nothing(cx: &mut TestAppContext) {
        let folder = tempfile::tempdir().expect("folder");
        let root = folder.path().canonicalize().expect("canonical");
        let (small, listed) = (root.join("small.txt"), root.join("listed.txt"));
        std::fs::write(&small, "s\n").expect("small");
        std::fs::write(&listed, "l\n").expect("listed");
        let mut session = Session::default();
        session.main_view.files = vec![FileEntry::new(listed.to_string_lossy())];
        let mut bytes = SessionFile::from(session).to_bytes().expect("bytes");
        // Trailing white space keeps it a valid session, one byte past the cap.
        bytes.resize(crate::lifecycle::SESSION_LIMIT + 1, b' ');
        let file = root.join("big.tsess");
        std::fs::write(&file, &bytes).expect("seed");
        let (window, workspace) = window_on(small, cx).await;
        prefer("sessionExt", "tsess", cx);
        open(window, &workspace, file, cx);
        until(cx, |cx| cx.has_pending_prompt());
        let (message, _) = cx.pending_prompt().expect("asked");
        assert!(message.contains("Could not Load Session"), "{message}");
        cx.simulate_prompt_answer("OK");
        until(cx, |cx| !cx.has_pending_prompt());
        assert_eq!(tabs(&workspace, cx), (vec!["small.txt".to_owned()], 0));
    }
}
