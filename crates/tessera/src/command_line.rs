//! What the command line asks of the files it names beyond opening them as tabs (CLI-APP-1 and
//! CLI-TOOL-1 in docs/spec/11-cli-and-launch.md): a folder or a wildcard opens the files it
//! matches (`doOpen`, `NppIO.cpp:513-560`). The launch and `tessera-cli` (`cli_server`) both
//! call it before VIEW-OPEN-1.2's "Create it?", which a wildcard never gets (`NppIO.cpp:364`).

use std::path::{Path, PathBuf};

use editor::Editor;
use gpui::{AnyWindowHandle, App, AsyncApp, Context, PromptLevel, Window};
use npp_core::command_line::CommandLine;
use npp_core::formats::session::{BrowserRoot, FileBrowser};
use npp_core::search::filters::{Filters, Walk};
use workspace::{MultiWorkspace, Workspace};

use crate::find_in_files::{Files, Scope};

/// The launch's files that open as tabs (`loadCommandlineParams`, `Notepad_plus.cpp:7098-7140`):
/// none when they are Folder as Workspace's roots (`-openFoldersAsWorkspace`), or when the one
/// file is a session (`-openSession`); [`after_launch`] takes them then.
pub(crate) fn tabs(line: &CommandLine, named: &[PathBuf]) -> Vec<PathBuf> {
    if line.open_folders_as_workspace || (line.open_session && named.len() == 1) {
        Vec::new()
    } else {
        named.to_vec()
    }
}

/// The launch's command line once its tabs and the session are open, in the front window: the
/// one `-openSession` file loads as a session (`Notepad_plus.cpp:7107-7120`, an invalid one
/// ignored, as `loadSession` fails quietly there); `-openFoldersAsWorkspace` launches Folder as
/// Workspace from scratch with the folders named (`launchFileBrowser(fns, "", true)`,
/// `Notepad_plus_Window.cpp:330-336`); otherwise the named files take `-udl=` and `-monitor`.
pub(crate) fn after_launch(line: &CommandLine, named: &[PathBuf], cx: &mut App) {
    let Some(window) = cx
        .windows()
        .into_iter()
        .find_map(|window| window.downcast::<MultiWorkspace>())
    else {
        return;
    };
    let named = named.to_vec();
    let line = line.clone();
    let applied = window.update(cx, |multi, window, cx| {
        multi.workspace().update(cx, |workspace, cx| {
            if line.open_session && named.len() == 1 && !line.open_folders_as_workspace {
                load_session(named[0].clone(), window, cx);
            } else if line.open_folders_as_workspace {
                let browser = FileBrowser {
                    selected_item: String::new(),
                    roots: named
                        .iter()
                        .map(|folder| BrowserRoot {
                            folder: folder.to_string_lossy().into_owned(),
                            ..BrowserRoot::default()
                        })
                        .collect(),
                };
                crate::panels::folder_workspace::launch(workspace, &browser, window, cx);
            } else {
                let each = Each {
                    read_only: false,
                    udl: line.udl.clone(),
                    monitor: line.monitor,
                };
                each.apply(&named, None, workspace, window, cx);
            }
        })
    });
    if let Err(error) = applied {
        log::error!("the command line: {error:#}");
    }
}

/// `-openSession`'s file, loaded in this window as `loadSession` loads it; one that is no
/// session is logged.
pub(crate) fn load_session(path: PathBuf, window: &mut Window, cx: &mut Context<Workspace>) {
    cx.spawn_in(window, async move |workspace, cx| {
        if let Err(error) = crate::lifecycle::load_session(path.clone(), workspace, cx).await {
            log::warn!("-openSession {}: {error:#}", path.display());
        }
    })
    .detach();
}

/// What each file the command line names takes once open (`loadCommandlineParams`,
/// `Notepad_plus.cpp:7142-7195`); a file a folder or wildcard matched takes none of it, as
/// `doOpen` opens those with its defaults (`NppIO.cpp:545-547`).
#[derive(Clone, Debug, Default)]
pub(crate) struct Each {
    /// `-ro`, for a file this request opened (`doOpen`'s `isReadOnly`, `NppIO.cpp:477-479`).
    pub(crate) read_only: bool,
    /// `-udl=`: the user-defined language, by name (`setLangType(L_USER, udl)`, `:7151-7154`).
    pub(crate) udl: Option<String>,
    /// `-monitor` (`:7190-7194`).
    pub(crate) monitor: bool,
}

impl Each {
    /// Applies to the documents of `workspace` whose file is one of `named` (as given or by its
    /// real path); `-ro` only to those among `opened`, when given, as a document open already
    /// keeps its state (`NppIO.cpp:315-328`).
    pub(crate) fn apply(
        &self,
        named: &[PathBuf],
        opened: Option<&[gpui::Entity<Editor>]>,
        workspace: &mut Workspace,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let named: Vec<PathBuf> = named
            .iter()
            .flat_map(|path| {
                [
                    path.clone(),
                    std::fs::canonicalize(path).unwrap_or_default(),
                ]
            })
            .collect();
        let editors: Vec<_> = workspace.items_of_type::<Editor>(cx).collect();
        let mut seen = Vec::new();
        for editor in editors {
            let Some(buffer) = editor.read(cx).buffer().read(cx).as_singleton() else {
                continue;
            };
            let path = buffer
                .read(cx)
                .file()
                .and_then(|file| file.as_local())
                .map(|file| file.abs_path(cx));
            if seen.contains(&buffer.entity_id()) || !path.is_some_and(|path| named.contains(&path))
            {
                continue;
            }
            seen.push(buffer.entity_id());
            if self.read_only && opened.is_none_or(|opened| opened.contains(&editor)) {
                buffer.update(cx, |buffer, cx| {
                    if buffer.capability() == language::Capability::ReadWrite {
                        buffer.set_capability(language::Capability::Read, cx);
                    }
                });
            }
            if let Some(udl) = &self.udl {
                let user = npp_core::formats::langs::LangType::User;
                crate::highlight::set_language(&buffer, user, udl, cx);
            }
            if self.monitor {
                crate::commands::monitoring::monitor(buffer, workspace, window, cx);
            }
        }
    }
}

/// More files than this from one argument are asked about first (`NppIO.cpp:533`).
const MANY: usize = 200;

/// The files a folder or wildcard argument opens (`doOpen`, `NppIO.cpp:355-360, 513-531`), in
/// `getMatchedFileNames`' order over Find in Files' walk (SRCH-FIF-1), hidden folders left out:
/// a folder, every file under it; a path with `*` or `?` that names nothing, the files of its
/// folder whose name its last part matches (`PathMatchSpec`, ignoring case), in sub-folders too
/// with `-r`. `None` for any other argument, which opens as a file: one that exists, whatever its
/// name, or one VIEW-OPEN-1.2 asks about.
fn matched(path: &Path, recursive: bool) -> Option<Vec<PathBuf>> {
    let (folder, pattern, sub_folders) = match std::fs::metadata(path) {
        Ok(metadata) if metadata.is_dir() => (path.to_path_buf(), "*".to_owned(), true),
        Ok(_) => return None,
        Err(_) => {
            if !path.as_os_str().to_string_lossy().contains(['*', '?']) {
                return None;
            }
            let pattern = path.file_name()?.to_string_lossy().into_owned();
            (path.parent()?.to_path_buf(), pattern, recursive)
        }
    };
    let scope = Scope {
        folder,
        filters: Filters::single(&pattern),
        walk: Walk {
            sub_folders,
            hidden_folders: false,
        },
    };
    // A folder that does not open (a wildcard in it) matches nothing, as `FindFirstFile` fails.
    Some(Files::of(scope).map(Files::paths).unwrap_or_default())
}

/// `paths` with each folder or wildcard replaced by the files it matches, walked off the UI
/// thread; more than 200 from one argument ask `NbFileToOpenImportantWarning` in `window` first,
/// and No leaves them all out (`NppIO.cpp:533-549`).
pub(crate) async fn open_arguments(
    paths: Vec<PathBuf>,
    recursive: bool,
    window: AnyWindowHandle,
    cx: &mut AsyncApp,
) -> Vec<PathBuf> {
    let mut kept = Vec::with_capacity(paths.len());
    for path in paths {
        let probe = path.clone();
        let found = cx
            .background_executor()
            .spawn(async move { matched(&probe, recursive) })
            .await;
        let Some(files) = found else {
            kept.push(path);
            continue;
        };
        if files.len() > MANY && !many_ok(files.len(), window, cx).await {
            continue;
        }
        kept.extend(files);
    }
    kept
}

/// Yes to `NbFileToOpenImportantWarning` (`NppIO.cpp:535-541`).
async fn many_ok(count: usize, window: AnyWindowHandle, cx: &mut AsyncApp) -> bool {
    let answer = window.update(cx, |_, window, cx| {
        let (_, text) = crate::localization::message(
            cx,
            "NbFileToOpenImportantWarning",
            "Amount of files to open is too large",
            "$INT_REPLACE$ files are about to be opened.\rAre you sure to open them?",
            count as i64,
            None,
        );
        window.prompt(PromptLevel::Warning, &text, None, &["Yes", "No"], cx)
    });
    match answer {
        Ok(answer) => answer.await.ok() == Some(0),
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use gpui::TestAppContext;
    use npp_core::command_line::CommandLine;
    use workspace::MultiWorkspace;

    /// CLI-APP-1 (`Notepad_plus.cpp:7107-7140`): a session file or Folder as Workspace's folders
    /// open no tab; other files do.
    #[test]
    fn a_session_or_workspace_launch_opens_no_tab() {
        let named = vec![PathBuf::from("/a"), PathBuf::from("/b")];
        let plain = CommandLine::default();
        assert_eq!(super::tabs(&plain, &named), named);
        let workspace = CommandLine {
            open_folders_as_workspace: true,
            ..CommandLine::default()
        };
        assert!(super::tabs(&workspace, &named).is_empty());
        let session = CommandLine {
            open_session: true,
            ..CommandLine::default()
        };
        assert_eq!(
            super::tabs(&session, &named),
            named,
            "two files are no session"
        );
        assert!(super::tabs(&session, &named[..1]).is_empty());
    }

    /// CLI-APP-1 (`Notepad_plus_Window.cpp:330-336`): a launch's `-openFoldersAsWorkspace`
    /// launches Folder as Workspace from scratch with the folders named.
    #[gpui::test]
    async fn a_workspace_launch_makes_the_folders_roots(cx: &mut TestAppContext) {
        let (_folder, _path, window, _buffer) =
            crate::tests::one_document("a.txt", b"a\n", cx).await;
        let tree = tempfile::tempdir().expect("folder");
        let root = tree.path().canonicalize().expect("canonical");
        let line = CommandLine {
            open_folders_as_workspace: true,
            ..CommandLine::default()
        };
        cx.update(|cx| super::after_launch(&line, std::slice::from_ref(&root), cx));
        cx.run_until_parked();
        let (launched, roots) = window
            .read_with(cx, |multi: &MultiWorkspace, cx| {
                let workspace = multi.workspace().read(cx);
                let roots: Vec<PathBuf> = workspace
                    .project()
                    .read(cx)
                    .visible_worktrees(cx)
                    .map(|worktree| worktree.read(cx).abs_path().to_path_buf())
                    .collect();
                (
                    crate::panels::folder_workspace::launched(workspace, cx),
                    roots,
                )
            })
            .expect("window");
        assert!(launched);
        assert_eq!(roots, [root]);
    }
}
