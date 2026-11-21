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

/// The run's modes, which only a starting app reads (`Notepad_plus_Window.cpp:94-95, 177-178`;
/// a running one is never sent them, `CmdLineParamsDTO`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Modes {
    /// `-fullReadOnly` or `-fullReadOnlySavingForbidden`: every document starts read-only
    /// (`Buffer::Buffer`, Buffer.cpp:118-119), file, untitled or session one alike.
    read_only: bool,
    /// `-fullReadOnlySavingForbidden`: no document leaves read-only (`setUserReadOnly`,
    /// Buffer.cpp:821-826) and no save is written ([`saving_forbidden`]).
    saving_forbidden: bool,
    /// `-monitoringMode`: every file opened is monitored (`doOpen`, NppIO.cpp:466-470), not an
    /// untitled document, nor one a snapshot loaded dirty.
    monitoring: bool,
}

impl gpui::Global for Modes {}

/// The documents [`Modes`] took already, so a tab moved or cloned is not taken again.
#[derive(Default)]
struct Taken(std::collections::HashSet<gpui::EntityId>);

impl gpui::Global for Taken {}

/// Sets the run's modes from the launch's command line; with any, every document of every
/// window, open now or later, takes them as it opens.
pub(crate) fn init(line: &CommandLine, cx: &mut App) {
    let modes = Modes {
        read_only: line.full_read_only || line.full_read_only_saving_forbidden,
        saving_forbidden: line.full_read_only_saving_forbidden,
        monitoring: line.monitoring_mode,
    };
    if modes == Modes::default() {
        return;
    }
    cx.set_global(modes);
    cx.observe_new(|workspace: &mut Workspace, window, cx| {
        if let Some(window) = window {
            watch(workspace, window, cx);
        }
    })
    .detach();
    for window in cx.windows() {
        if let Some(window) = window.downcast::<MultiWorkspace>() {
            let watched = window.update(cx, |multi, window, cx| {
                multi
                    .workspace()
                    .update(cx, |workspace, cx| watch(workspace, window, cx))
            });
            if let Err(error) = watched {
                log::error!("the command line's modes: {error:#}");
            }
        }
    }
}

/// `-fullReadOnlySavingForbidden` holds for this run: [`crate::fs`] writes no document save.
pub(crate) fn saving_forbidden(cx: &App) -> bool {
    cx.try_global::<Modes>()
        .is_some_and(|modes| modes.saving_forbidden)
}

fn watch(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    let editors: Vec<_> = workspace.items_of_type::<Editor>(cx).collect();
    for editor in editors {
        take(&editor, workspace, window, cx);
    }
    cx.subscribe_in(&cx.entity(), window, |workspace, _, event, window, cx| {
        if let workspace::Event::ItemAdded { item } = event
            && let Some(editor) = item.act_as::<Editor>(cx)
        {
            take(&editor, workspace, window, cx);
        }
    })
    .detach();
}

fn take(
    editor: &gpui::Entity<Editor>,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    use language::{BufferEvent, Capability};
    let Some(buffer) = editor.read(cx).buffer().read(cx).as_singleton() else {
        return;
    };
    if !cx.default_global::<Taken>().0.insert(buffer.entity_id()) {
        return;
    }
    let modes = *cx.global::<Modes>();
    let to_read_only = |buffer: &mut language::Buffer, cx: &mut Context<language::Buffer>| {
        if buffer.capability() == Capability::ReadWrite {
            buffer.set_capability(Capability::Read, cx);
        }
    };
    if modes.read_only {
        buffer.update(cx, to_read_only);
    }
    if modes.saving_forbidden {
        // Whatever clears read-only (Toggle Read-Only, Clear Read-Only Flag of All, the end of
        // monitoring), the document goes back to it.
        cx.subscribe(&buffer, move |_, buffer, event, cx| {
            if let BufferEvent::CapabilityChanged = event {
                buffer.update(cx, to_read_only);
            }
        })
        .detach();
    }
    let read = buffer.read(cx);
    // The buffer's own record of the file, which its load stat'ed off the UI thread.
    let on_disk = read.file().is_some_and(|file| file.disk_state().exists());
    if modes.monitoring && on_disk && !read.has_unsaved_edits() {
        crate::commands::monitoring::monitor(buffer, workspace, window, cx);
    }
}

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
/// `Notepad_plus_Window.cpp:330-336`); otherwise the named files take what [`Each`] holds. The
/// caller waits for them to open first, as `loadCommandlineParams` opens each before it applies
/// anything to it: `opened` are the documents the window's open gave, and `-ro` leaves those of
/// a file in `session`, the session the launch restored, as the session loads first
/// (`Notepad_plus_Window.cpp:188, 326`) and `doOpen` returns a file found open before it sets
/// read-only (`NppIO.cpp:317-328`, `:478-479`). Both sets of paths are looked up off the UI
/// thread ([`with_real_paths`]).
pub(crate) async fn after_launch(
    line: &CommandLine,
    named: &[PathBuf],
    opened: &[gpui::Entity<Editor>],
    session: &[PathBuf],
    cx: &mut AsyncApp,
) {
    let Some(window) = cx.update(|cx| {
        cx.windows()
            .into_iter()
            .find_map(|window| window.downcast::<MultiWorkspace>())
    }) else {
        return;
    };
    let named = named.to_vec();
    let matched = with_real_paths(named.clone(), cx).await;
    let session = with_real_paths(session.to_vec(), cx).await;
    let line = line.clone();
    let applied = window.update(cx, |multi, window, cx| {
        let restored = |editor: &gpui::Entity<Editor>, cx: &App| {
            editor
                .read(cx)
                .buffer()
                .read(cx)
                .as_singleton()
                .and_then(|buffer| Some(buffer.read(cx).file()?.as_local()?.abs_path(cx)))
                .is_some_and(|path| session.contains(&path))
        };
        let fresh: Vec<gpui::Entity<Editor>> = opened
            .iter()
            .filter(|editor| !restored(editor, cx))
            .cloned()
            .collect();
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
                    read_only: line.read_only,
                    udl: line.udl.clone(),
                    lang: line.lang.clone(),
                    line: line.line,
                    column: line.column,
                    position: line.position,
                    monitor: line.monitor,
                };
                each.apply(&matched, Some(&fresh), workspace, window, cx);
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
    /// `-l`: a `langs.xml` language name, under `-udl=` (`:7155-7158`); an unknown one is none
    /// (`getLangIDFromStr`, `Parameters.cpp:5765-5790`, gives `L_EXTERNAL`).
    pub(crate) lang: Option<String>,
    /// `-n`, 1-based (`:7160, 7171-7174`).
    pub(crate) line: Option<u32>,
    /// `-c`, 1-based, a display column on `-n`'s line (`SCI_FINDCOLUMN`, `:7175-7179`).
    pub(crate) column: Option<u32>,
    /// `-p`, the document's byte offset, over `-n` and `-c` (`:7160-7170`).
    pub(crate) position: Option<u64>,
    /// `-monitor` (`:7190-7194`).
    pub(crate) monitor: bool,
}

impl Each {
    /// Applies to the documents of `workspace` whose file is one of `matched`, the named files
    /// as given and by their real paths ([`with_real_paths`]); `-ro` only to those among
    /// `opened`, when given, as a document open already keeps its state (`NppIO.cpp:315-328`).
    pub(crate) fn apply(
        &self,
        matched: &[PathBuf],
        opened: Option<&[gpui::Entity<Editor>]>,
        workspace: &mut Workspace,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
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
            if seen.contains(&buffer.entity_id())
                || !path.is_some_and(|path| matched.contains(&path))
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
            } else if let Some(lang) = self.lang.as_deref().and_then(|name| {
                npp_core::formats::langs::LangType::ALL
                    .iter()
                    .copied()
                    .find(|lang| lang.lang_name() == name)
            }) {
                crate::highlight::set_language(&buffer, lang, "", cx);
            }
            if let Some(position) = self.position {
                crate::commands::launch_flags::go_to_position(&editor, position, window, cx);
            } else if let Some(line) = self.line {
                editor.update(cx, |editor, cx| {
                    crate::cli_server::place_caret(editor, line, self.column, window, cx)
                });
            }
            if self.monitor {
                crate::commands::monitoring::monitor(buffer, workspace, window, cx);
            }
        }
    }
}

/// Each of `named` as given and by its real path, looked up off the UI thread, where a slow or
/// network volume would stall a stat (01-architecture.md, concurrency).
pub(crate) async fn with_real_paths(named: Vec<PathBuf>, cx: &AsyncApp) -> Vec<PathBuf> {
    cx.background_executor()
        .spawn(async move { as_given_and_real(&named) })
        .await
}

/// Each of `named` as given and by its real path; one that has no real path yet (a file not
/// created, a folder that cannot be read) only as given.
fn as_given_and_real(named: &[PathBuf]) -> Vec<PathBuf> {
    let mut matched = Vec::with_capacity(named.len() * 2);
    for path in named {
        matched.push(path.clone());
        match std::fs::canonicalize(path) {
            Ok(real) => matched.push(real),
            Err(error) => log::debug!("{}: no real path: {error}", path.display()),
        }
    }
    matched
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

/// What the launch and `tessera-cli` open as tabs, asked in `window`: each folder or wildcard
/// as the files it matches ([`open_arguments`]), then each path that names no file as
/// VIEW-OPEN-1.2's "Create it?" answers it.
pub(crate) async fn files_to_open(
    paths: Vec<PathBuf>,
    recursive: bool,
    fs: std::sync::Arc<dyn ::fs::Fs>,
    window: AnyWindowHandle,
    cx: &mut AsyncApp,
) -> Vec<PathBuf> {
    let paths = open_arguments(paths, recursive, window, cx).await;
    crate::documents::missing::settle_missing(paths, fs, window, cx).await
}

/// `paths` with each folder or wildcard replaced by the files it matches, walked off the UI
/// thread; more than 200 from one argument ask `NbFileToOpenImportantWarning` in `window` first,
/// and No leaves them all out (`NppIO.cpp:533-549`).
async fn open_arguments(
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
    use language::Capability;
    use npp_core::command_line::CommandLine;
    use workspace::MultiWorkspace;

    /// A path with no real one (a file not yet created) is matched as given, never as an empty
    /// path.
    #[test]
    fn a_path_with_no_real_one_is_matched_as_given() {
        let folder = tempfile::tempdir().expect("folder");
        let real = folder.path().canonicalize().expect("real");
        std::fs::write(real.join("a.txt"), "a").expect("write");
        let missing = real.join("gone.txt");
        let linked = folder.path().join("a.txt");
        assert_eq!(
            super::as_given_and_real(&[missing.clone(), linked.clone()]),
            [missing, linked, real.join("a.txt")]
        );
    }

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
        let roots = vec![root.clone()];
        cx.spawn(async move |mut cx| super::after_launch(&line, &roots, &[], &[], &mut cx).await)
            .await;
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

    fn capability(buffer: &gpui::Entity<language::Buffer>, cx: &mut TestAppContext) -> Capability {
        buffer.read_with(cx, |buffer, _| buffer.capability())
    }

    fn toggle(window: gpui::WindowHandle<MultiWorkspace>, cx: &mut TestAppContext) {
        cx.dispatch_action(window.into(), workspace::ToggleReadOnlyFile);
        cx.run_until_parked();
    }

    /// Whether the menu bar shows `name` disabled (`Notepad_plus.cpp:2776-2782`).
    fn greyed(
        name: &str,
        window: gpui::WindowHandle<MultiWorkspace>,
        cx: &mut TestAppContext,
    ) -> bool {
        fn find(items: &[gpui::MenuItem], name: &str) -> Option<bool> {
            items.iter().find_map(|item| match item {
                gpui::MenuItem::Submenu(menu) => find(&menu.items, name),
                gpui::MenuItem::Action {
                    action, disabled, ..
                } => {
                    let any = action.as_any();
                    let id = any
                        .downcast_ref::<crate::menus::NppMissing>()
                        .map(|missing| missing.id)
                        .or_else(|| any.downcast_ref::<crate::menus::NppCommand>().map(|c| c.id));
                    (id.map(|id| id.name) == Some(name)).then_some(*disabled)
                }
                _ => None,
            })
        }
        window
            .read_with(cx, |multi, cx| {
                let state = crate::menus::menu_state(multi.workspace().read(cx), cx);
                let menus = crate::menus::app_menus(&state, None);
                menus.iter().find_map(|menu| find(&menu.items, name))
            })
            .expect("window")
            .expect("the item")
    }

    /// CLI-APP-1 (`-fullReadOnly`, Buffer.cpp:118-119): every document starts read-only, and the
    /// user may still clear it (`winmain.cpp:343`).
    #[gpui::test]
    async fn full_read_only_starts_every_document_read_only(cx: &mut TestAppContext) {
        let (_folder, _path, window, buffer) =
            crate::tests::one_document("a.txt", b"a\n", cx).await;
        let line = CommandLine {
            full_read_only: true,
            ..CommandLine::default()
        };
        cx.update(|cx| super::init(&line, cx));
        cx.run_until_parked();
        assert_eq!(capability(&buffer, cx), Capability::Read);
        assert!(!greyed("IDM_EDIT_TOGGLEREADONLY", window, cx));
        toggle(window, cx);
        assert_eq!(capability(&buffer, cx), Capability::ReadWrite);
    }

    /// CLI-APP-1 (`-fullReadOnlySavingForbidden`): read-only for good (`Buffer::setUserReadOnly`,
    /// Buffer.cpp:821-826), the read-only items greyed (`Notepad_plus.cpp:2776-2782`), and no save
    /// written (`FileManager::saveBuffer`, Buffer.cpp:1514-1520; `NppIO.cpp:714-720`).
    #[gpui::test]
    async fn saving_forbidden_keeps_every_document_read_only_and_unsaved(cx: &mut TestAppContext) {
        let (folder, path, window, buffer) = crate::tests::one_document("a.txt", b"a\n", cx).await;
        let line = CommandLine {
            full_read_only_saving_forbidden: true,
            ..CommandLine::default()
        };
        cx.update(|cx| super::init(&line, cx));
        cx.run_until_parked();
        assert_eq!(capability(&buffer, cx), Capability::Read);
        toggle(window, cx);
        assert_eq!(
            capability(&buffer, cx),
            Capability::Read,
            "it stays read-only"
        );
        for name in [
            "IDM_EDIT_TOGGLEREADONLY",
            "IDM_EDIT_SETREADONLYFORALLDOCS",
            "IDM_EDIT_CLEARREADONLYFORALLDOCS",
        ] {
            assert!(greyed(name, window, cx), "{name}");
        }
        let copy = folder.path().join("copy.txt");
        let saving = cx.update(|cx| crate::fs::save_copy(&buffer, &copy, cx));
        let error = saving.await.expect_err("refused");
        assert!(
            format!("{error:#}").contains("full read-only saving forbidden mode"),
            "{error:#}"
        );
        assert!(!copy.exists());
        buffer.update(cx, |buffer, cx| buffer.edit([(0..0, "x")], None, cx));
        let project = window
            .read_with(cx, |multi, cx| multi.workspace().read(cx).project().clone())
            .expect("window");
        let saving = project.update(cx, |project, cx| project.save_buffer(buffer.clone(), cx));
        assert!(saving.await.is_err(), "the save is refused");
        assert_eq!(std::fs::read(&path).expect("file"), b"a\n");
    }

    /// CLI-APP-1 (`-monitoringMode`, NppIO.cpp:466-470): every file opened is monitored.
    #[gpui::test]
    async fn monitoring_mode_monitors_every_file_opened(cx: &mut TestAppContext) {
        let (_folder, _path, _window, buffer) =
            crate::tests::one_document("a.txt", b"a\n", cx).await;
        let line = CommandLine {
            monitoring_mode: true,
            ..CommandLine::default()
        };
        cx.update(|cx| super::init(&line, cx));
        cx.run_until_parked();
        assert!(cx.update(|cx| crate::commands::monitored(buffer.entity_id(), cx)));
    }
}
