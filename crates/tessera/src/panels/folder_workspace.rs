//! Folder as Workspace (07-panels, FAW-*): Zed's project panel, one root per folder added, inside
//! a guard that refuses the actions that delete files, undo file operations or run git; the
//! vendored panel itself moves, copies, renames and creates no entry (FAW-MOVE-1). Sources:
//! `fileBrowser.cpp` (`fb:`) and `NppCommands.cpp` at v8.9.9.

use std::{
    any::TypeId,
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
};

use gpui::{
    AnyElement, App, Context, DispatchPhase, Element, Entity, EventEmitter, ExternalPaths,
    FocusHandle, Focusable, GlobalElementId, InspectorElementId, IntoElement, LayoutId,
    MouseUpEvent, PromptLevel, Subscription, WeakEntity, Window, div, prelude::*, px,
};
use npp_core::file_browser::{AddRoot, add_root};
use npp_core::formats::session::{BrowserRoot, FileBrowser};
use project_panel::ProjectPanel;
use ui::{ContextMenu, IconButton, IconName, Tooltip, prelude::*};
use workspace::{
    OpenOptions, OpenVisible, Workspace,
    dock::{DockPosition, Panel, PanelEvent},
};

gpui::actions!(tessera, [ToggleFolderAsWorkspace]);

/// The actions the guard refuses (07-panels, FAW-GUARD-1). Zed's Trash and Delete remove files
/// outside File > Move to Recycle Bin; its Undo and Redo replay creations as trashing; the git
/// actions run git or reach a remote.
pub(crate) const REFUSED: &[&str] = &[
    "project_panel::Trash",
    "project_panel::Delete",
    "project_panel::Undo",
    "project_panel::Redo",
    "project_panel::OpenMarkdownPreview",
    "project_panel::OpenSvgPreview",
    "git::RestoreFile",
    "git::AddToGitignore",
    "git::AddToGitInfoExclude",
    "git::FileHistory",
    "git::OpenFilePermalink",
    "git::CopyFilePermalink",
    "git::Clone",
];

pub fn register(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    let refused: Rc<[TypeId]> = REFUSED
        .iter()
        .filter_map(|name| match cx.build_action(name, None) {
            Ok(action) => Some((*action).type_id()),
            Err(error) => {
                log::error!("Folder as Workspace cannot refuse {name}: {error}");
                None
            }
        })
        .collect();
    // `ProjectPanel::new` is private; `load` takes the workspace this hook is updating.
    cx.spawn_in(window, async move |workspace, cx| {
        let inner = ProjectPanel::load(workspace.clone(), cx.clone()).await?;
        workspace.update_in(cx, |workspace, window, cx| {
            let weak = cx.entity().downgrade();
            let panel = cx.new(|cx| FolderPanel::new(inner, refused, weak, cx));
            workspace.add_panel(panel, window, cx);
        })
    })
    .detach_and_log_err(cx);
    workspace.register_action(|workspace, _: &ToggleFolderAsWorkspace, window, cx| {
        toggle(workspace, window, cx);
    });
    cx.set_global(project_panel::ExtraMenu(Rc::new(extra_menu)));
    cx.set_global(project_panel::EmptyAreaMenu(Rc::new(empty_area_menu)));
    let weak = cx.entity().downgrade();
    let catcher = cx.new(|_| FolderDrop {
        workspace: weak,
        dragged: Rc::default(),
    });
    workspace.status_bar().update(cx, |status_bar, cx| {
        status_bar.add_left_item(catcher, window, cx);
    });
}

/// Preferences > MISC.'s "Allow symbolic links in Folder as Workspace" (`isFawSymlinkAllowed`,
/// off by default): off, the panel's next listing leaves every link out (FAW-LINK-1,
/// `fileBrowser.cpp:1009`, `Parameters.cpp:7032`).
pub(crate) fn apply_links(config: &npp_core::formats::config::Config, cx: &mut App) {
    if config.value("MISC", Some("isFawSymlinkAllowed")) == Some("yes") {
        if cx.has_global::<project_panel::HideLinks>() {
            cx.remove_global::<project_panel::HideLinks>();
        }
    } else {
        cx.set_global(project_panel::HideLinks);
    }
}

/// What a drop from Finder does (`Notepad_plus::dropFiles`, src/Notepad_plus.cpp:4702-4762).
#[derive(Debug, PartialEq, Eq)]
enum Dropped {
    /// No path at all: nothing.
    Nothing,
    /// Files only, or Preferences' "Open all files of folder instead of launching Folder as
    /// Workspace on folder dropping" (`isFolderDroppedOpenFiles`): the files open.
    Files(Vec<PathBuf>),
    /// Folders only: each becomes a root (`launchFileBrowser`, :4776-4781).
    Folders(Vec<PathBuf>),
    /// Folders and files together: refused with a message, nothing opens.
    Mixed,
}

/// Sorts a drop's paths as `dropFiles` does: a path that is a folder is a folder, anything else a
/// file. In the "open all files" mode Tessera opens only the files dropped (07-panels,
/// Deviations).
fn dropped(paths: &[PathBuf], open_folder_files: bool) -> Dropped {
    let (folders, files): (Vec<PathBuf>, Vec<PathBuf>) =
        paths.iter().cloned().partition(|path| path.is_dir());
    if files.is_empty() && (folders.is_empty() || open_folder_files) {
        Dropped::Nothing
    } else if open_folder_files || folders.is_empty() {
        Dropped::Files(files)
    } else if files.is_empty() {
        Dropped::Folders(folders)
    } else {
        Dropped::Mixed
    }
}

/// Preferences > Default Directory's "Open all files of folder instead of launching Folder as
/// Workspace on folder dropping" (`isFolderDroppedOpenFiles`, off by default).
fn open_folder_files(cx: &App) -> bool {
    cx.try_global::<crate::preferences::Preferences>()
        .and_then(|preferences| {
            preferences
                .config
                .value("MISC", Some("isFolderDroppedOpenFiles"))
        })
        == Some("yes")
}

/// Does what [`dropped`] decided for a Finder drop on this window.
fn apply_drop(workspace: &WeakEntity<Workspace>, drop: Dropped, window: &mut Window, cx: &mut App) {
    workspace
        .update(cx, |workspace, cx| match drop {
            Dropped::Nothing => {}
            Dropped::Files(files) => {
                let options = OpenOptions {
                    visible: Some(OpenVisible::None),
                    ..Default::default()
                };
                workspace
                    .open_paths(files, options, None, window, cx)
                    .detach();
            }
            Dropped::Folders(folders) => {
                for folder in folders {
                    add_folder(workspace, &folder, window, cx);
                }
            }
            Dropped::Mixed => {
                // `DroppingFolderAsProjectModeWarning` (src/Notepad_plus.cpp:4769-4777).
                let (title, text) = crate::localization::message(
                    cx,
                    "DroppingFolderAsProjectModeWarning",
                    "Invalid action",
                    MIXED_DROP,
                    0,
                    None,
                );
                let answer = window.prompt(PromptLevel::Warning, &title, Some(&text), &["OK"], cx);
                cx.background_spawn(answer).detach();
            }
        })
        .ok();
}

const MIXED_DROP: &str = "You can only drop files or folders but not both, because you're in \
dropping Folder as Project mode.\nYou have to enable \"Open all files of folder instead of \
launching Folder as Workspace on folder dropping\" in \"Default Directory\" section of \
Preferences dialog to make this operation work.";

/// Catches Finder drops that hold a folder anywhere on the window, before Zed's panes (which
/// would add the folder as a project root without Folder as Workspace's rules) see them
/// (FAW-DROP-2). A drop of files only is left to the pane under it, which opens them there, as
/// `dropFiles` switches to the view it lands on. It lives in the status bar, which every frame
/// paints; it draws nothing.
struct FolderDrop {
    workspace: WeakEntity<Workspace>,
    /// The paths of the Finder drag in progress, from its last move anywhere on the window.
    dragged: Rc<RefCell<Vec<PathBuf>>>,
}

impl Render for FolderDrop {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let moved = self.dragged.clone();
        div()
            // A drag-move listener runs in the capture phase wherever the pointer is.
            .on_drag_move::<ExternalPaths>(move |event, _, cx| {
                *moved.borrow_mut() = event.drag(cx).paths().to_vec();
            })
            .child(DropCatcher {
                workspace: self.workspace.clone(),
                dragged: self.dragged.clone(),
            })
    }
}

impl workspace::StatusItemView for FolderDrop {
    fn set_active_pane_item(
        &mut self,
        _: Option<&dyn workspace::ItemHandle>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) {
    }

    fn hide_setting(&self, _: &App) -> Option<workspace::HideStatusItem> {
        None
    }
}

/// [`FolderDrop`]'s window-wide mouse-up listener, in the capture phase.
struct DropCatcher {
    workspace: WeakEntity<Workspace>,
    dragged: Rc<RefCell<Vec<PathBuf>>>,
}

impl IntoElement for DropCatcher {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for DropCatcher {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<gpui::ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (window.request_layout(gpui::Style::default(), [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: gpui::Bounds<gpui::Pixels>,
        _: &mut (),
        _window: &mut Window,
        _cx: &mut App,
    ) {
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: gpui::Bounds<gpui::Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        _cx: &mut App,
    ) {
        let (workspace, dragged) = (self.workspace.clone(), self.dragged.clone());
        window.on_mouse_event(move |_: &MouseUpEvent, phase, window, cx| {
            if phase != DispatchPhase::Capture {
                return;
            }
            let paths = std::mem::take(&mut *dragged.borrow_mut());
            if paths.is_empty() || !cx.has_active_drag() {
                return;
            }
            let drop = dropped(&paths, open_folder_files(cx));
            if matches!(drop, Dropped::Nothing | Dropped::Files(_)) {
                return;
            }
            if !cx.stop_active_drag(window) {
                return;
            }
            cx.stop_propagation();
            apply_drop(&workspace, drop, window, cx);
        });
    }
}

/// View > Folder as Workspace (`IDM_VIEW_FILEBROWSER`, NppCommands.cpp:1211-1247): the first time
/// in a run the panel is launched with config.xml's `<FileBrowser>` (`launchFileBrowser` with
/// `getFileBrowserRoots`, :1214-1225); afterwards it hides or shows the panel.
pub(crate) fn toggle(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    if launched(workspace, cx) {
        super::toggle::<FolderPanel>(workspace, window, cx);
    } else {
        let browser = cx
            .try_global::<crate::preferences::Preferences>()
            .and_then(|preferences| preferences.config.file_browser.clone())
            .unwrap_or_default();
        launch(workspace, &browser, window, cx);
    }
}

/// `IDM_VIEW_FILEBROWSER` (`menuCmdID.h:366`): the command, and the `id` of the panel's
/// `PluginDlg` in config.xml's `DockingManager`.
const PANEL_ID: i32 = 44085;

/// At launch, after the session (`Notepad_plus_Window.cpp:311-318`, the `_internalFuncIDs` of
/// `Notepad_plus.cpp:897-933`): a panel open at the last exit (its `PluginDlg` in
/// `DockingManager` has `isVisible="yes"`) is launched again with config.xml's `<FileBrowser>`,
/// as View > Folder as Workspace's first launch does. Under `-nosession` only when Preferences'
/// "Panel state and -nosession" keeps Folder as Workspace's (`multiInst` `folderAsWorkspace`,
/// `_fileBrowserKeepState`, :904-923). A window whose panel is launched already keeps it.
pub(crate) fn reopen_at_launch(cx: &mut App) {
    reopen_folder_panel(cx);
    // The other panels (PANEL-KEEP-1).
    super::reopen_at_launch(cx);
}

fn reopen_folder_panel(cx: &mut App) {
    let Some(config) = cx
        .try_global::<crate::preferences::Preferences>()
        .map(|preferences| &preferences.config)
    else {
        return;
    };
    let kept = config.value("multiInst", Some("folderAsWorkspace")) == Some("yes");
    if !config.internal_panel_shown(PANEL_ID) || (crate::lifecycle::no_session(cx) && !kept) {
        return;
    }
    let Some(window) = cx
        .windows()
        .into_iter()
        .find_map(|window| window.downcast::<workspace::MultiWorkspace>())
    else {
        return;
    };
    let reopened = window.update(cx, |multi, window, cx| {
        multi.workspace().update(cx, |workspace, cx| {
            if !launched(workspace, cx) {
                toggle(workspace, window, cx);
            }
        })
    });
    if let Err(error) = reopened {
        log::error!("reopening Folder as Workspace: {error:#}");
    }
}

/// Whether the panel was launched in this run (Notepad++'s `_pFileBrowser` is set): shown by
/// View > Folder as Workspace, given a folder, or filled by a session.
pub(crate) fn launched(workspace: &Workspace, cx: &App) -> bool {
    workspace
        .panel::<FolderPanel>(cx)
        .is_some_and(|panel| panel.read(cx).launched)
}

fn mark_launched(workspace: &Workspace, cx: &mut App) {
    if let Some(panel) = workspace.panel::<FolderPanel>(cx) {
        panel.update(cx, |panel, _| panel.launched = true);
    }
}

/// `launchFileBrowser` from scratch with roots (Notepad_plus.cpp:7752-7826): the roots there
/// before are removed and the panel shows; each root that is a folder is added by FAW-ROOT-1's
/// rules (`addRootFolder`, a nested one refused with its message); once the roots are scanned,
/// the listed folders are expanded and every other one folded (`applyExpandState`), then the
/// selected item is selected and shown (`selectItemFromPath`).
pub(crate) fn launch(
    workspace: &mut Workspace,
    browser: &FileBrowser,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let project = workspace.project().clone();
    let old: Vec<_> = project
        .read(cx)
        .visible_worktrees(cx)
        .map(|worktree| worktree.read(cx).id())
        .collect();
    project.update(cx, |project, cx| {
        for id in old {
            project.remove_worktree(id, cx);
        }
    });
    mark_launched(workspace, cx);
    if !super::is_shown::<FolderPanel>(workspace, cx) {
        workspace.open_panel::<FolderPanel>(window, cx);
    }
    let mut roots: Vec<String> = Vec::new();
    let mut adding = Vec::new();
    for root in &browser.roots {
        let folder = Path::new(&root.folder);
        if !folder.is_dir() {
            continue;
        }
        match add_root(&roots, &root.folder) {
            AddRoot::Added(path) => {
                adding.push(project.update(cx, |project, cx| {
                    project.find_or_create_worktree(&path, true, cx)
                }));
                roots.push(path);
            }
            AddRoot::ContainsRoot(_) => subfolder_exists(folder, window, cx),
            AddRoot::AlreadyRoot | AddRoot::InsideRoot(_) => {}
        }
    }
    let expanded: Vec<PathBuf> = browser
        .roots
        .iter()
        .flat_map(|root| &root.expanded)
        .map(PathBuf::from)
        .collect();
    let selected =
        (!browser.selected_item.is_empty()).then(|| PathBuf::from(&browser.selected_item));
    let Some(panel) = workspace.panel::<FolderPanel>(cx) else {
        return;
    };
    let inner = panel.read(cx).inner.clone();
    cx.spawn_in(window, async move |_, cx| {
        for task in adding {
            let Ok((worktree, _)) = task.await else {
                continue;
            };
            let scan = worktree.read_with(cx, |worktree, _| {
                worktree.as_local().map(|local| local.scan_complete())
            });
            if let Some(scan) = scan {
                scan.await;
            }
        }
        inner.update_in(cx, |inner, window, cx| {
            inner.set_expanded_paths(&expanded, window, cx)
        })?;
        if let Some(selected) = selected {
            project.update(cx, |project, cx| {
                let entry = project
                    .find_project_path(&selected, cx)
                    .and_then(|path| project.entry_for_path(&path, cx))
                    .map(|entry| entry.id);
                if let Some(entry) = entry {
                    cx.emit(project::Event::RevealInProjectPanel(entry));
                }
            });
        }
        anyhow::Ok(())
    })
    .detach_and_log_err(cx);
}

/// The panel as Notepad++ saves it (`getRoots`, `getSelectedItemPath`,
/// `getExpandedPathsFromFaW`): each root with the expanded folders whose path starts with the
/// root's, ignoring case, as `fileSaveSession` and `writeFileBrowserSettings` assign them
/// (NppIO.cpp:2943-2955, Parameters.cpp:5703-5712). `None` without the panel.
pub(crate) fn browser(workspace: &Workspace, cx: &App) -> Option<FileBrowser> {
    let panel = workspace.panel::<FolderPanel>(cx)?;
    let inner = panel.read(cx).inner.read(cx);
    let text = |path: &Path| path.to_string_lossy().into_owned();
    let selected_item = inner
        .selected_entry(cx)
        .map(|(worktree, entry)| text(&worktree.absolutize(&entry.path)))
        .unwrap_or_default();
    let expanded: Vec<String> = inner.expanded_paths(cx).iter().map(|p| text(p)).collect();
    let roots = workspace
        .project()
        .read(cx)
        .visible_worktrees(cx)
        .map(|worktree| {
            let folder = text(&worktree.read(cx).abs_path());
            let lower = folder.to_lowercase();
            BrowserRoot {
                expanded: expanded
                    .iter()
                    .filter(|path| path.to_lowercase().starts_with(&lower))
                    .cloned()
                    .collect(),
                folder,
                ..BrowserRoot::default()
            }
        })
        .collect();
    Some(FileBrowser {
        selected_item,
        roots,
    })
}

/// At quit, `saveFileBrowserParam` (Notepad_plus.cpp:1048-1058, NppBigSwitch.cpp:2972): the
/// panel of the front window that launched it this run goes to config.xml's `<FileBrowser>`,
/// and whether it is open to its `DockingManager` `PluginDlg` (`saveDockingParams`, :1061-1150),
/// written at exit with the other preferences through the settings door. A run that never
/// launched the panel leaves both as they were. `-nosession` keeps the roots' write, as in
/// Notepad++, and leaves `DockingManager` as read (Parameters.cpp:7636-7650, 8295-8298).
pub(crate) fn before_quit(cx: &mut App) {
    // The other panels (PANEL-KEEP-1).
    super::before_quit(cx);
    let state = cx
        .windows()
        .into_iter()
        .filter_map(|window| window.downcast::<workspace::MultiWorkspace>())
        .filter_map(|window| window.read(cx).ok())
        .flat_map(|multi| multi.workspaces().cloned().collect::<Vec<_>>())
        .find_map(|workspace| {
            let workspace = workspace.read(cx);
            let shown = super::is_shown::<FolderPanel>(workspace, cx);
            launched(workspace, cx)
                .then(|| browser(workspace, cx))
                .flatten()
                .map(|state| (state, shown))
        });
    let no_session = crate::lifecycle::no_session(cx);
    if let Some((state, shown)) = state
        && cx.has_global::<crate::preferences::Preferences>()
    {
        let config = &mut cx.global_mut::<crate::preferences::Preferences>().config;
        config.file_browser = Some(state);
        if !no_session {
            config.set_internal_panel_shown(PANEL_ID, shown);
        }
    }
}

/// File > Open Folder as Workspace (`IDM_FILE_OPENFOLDERASWORKSPACE`, NppCommands.cpp:325-359):
/// asks for a folder, shows the panel and adds the folder. The panel starts in the open and save
/// folder (FILE-DIR-1; `folderBrowser`, `Common.cpp:224-240`, sets no folder of its own).
pub(crate) fn open_folder(window: &mut Window, cx: &mut Context<Workspace>) {
    let paths = crate::commands::file::open_panel(
        gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Select a folder to add in Folder as Workspace panel".into()),
        },
        cx,
    );
    cx.spawn_in(window, async move |workspace, cx| {
        let Some(folder) = paths
            .await
            .ok()
            .and_then(Result::ok)
            .flatten()
            .and_then(|paths| paths.into_iter().next())
        else {
            return anyhow::Ok(());
        };
        workspace.update_in(cx, |workspace, window, cx| {
            add_folder(workspace, &folder, window, cx)
        })?;
        anyhow::Ok(())
    })
    .detach_and_log_err(cx);
}

/// File > Open Containing Folder > Folder as Workspace (`IDM_FILE_CONTAININGFOLDERASWORKSPACE`,
/// NppCommands.cpp:273-295, FAW-PANEL-2): the active document's folder becomes a root and the file
/// is selected in it (`launchFileBrowser`, Notepad_plus.cpp:7752-7824). A document with no file
/// does nothing. The panel only reads the folder.
pub(crate) fn open_containing_folder(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let file = workspace
        .active_item(cx)
        .and_then(|item| item.project_path(cx))
        .and_then(|path| workspace.project().read(cx).absolute_path(&path, cx));
    let Some((file, folder)) =
        file.and_then(|file| Some((file.clone(), file.parent()?.to_path_buf())))
    else {
        return;
    };
    add_folder_selecting(workspace, &folder, Some(file), window, cx);
}

/// Shows the panel and adds `folder` as a root, as `FileBrowser::addRootFolder` does (fb:1047-1089,
/// FAW-ROOT-1): a folder inside a root is revealed there, and a folder holding a root is refused.
pub(crate) fn add_folder(
    workspace: &mut Workspace,
    folder: &Path,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    add_folder_selecting(workspace, folder, None, window, cx);
}

/// A Notepad++ FileBrowser entry the vendored panel's menu lacks (07-panels, FAW-MENU-2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Extra {
    /// `IDM_FILEBROWSER_ADDROOT` (fb:959-969): asks for a folder and adds it as a root
    /// (FAW-ROOT-1).
    Add,
    /// `IDM_FILEBROWSER_REMOVEALLROOTS` (fb:944-957): every root leaves the panel.
    RemoveAll,
    /// `IDM_FILEBROWSER_OPENINNPP` (fb:938-942, `openSelectFile`, :545-557): the file opens in
    /// the editor when it is on disk.
    Open,
    /// `IDM_FILEBROWSER_COPYFILENAME` (fb:922-928): the file's name on the clipboard, as
    /// `str2Clipboard` puts it, with no line end.
    CopyFileName,
    /// `IDM_FILEBROWSER_FINDINFILES` (fb:930-936, `NPPM_LAUNCHFINDINFILESDLG`,
    /// `NppBigSwitch.cpp:532-545`): the Find in Files dialog on the folder.
    FindInFiles,
    /// `IDM_FILEBROWSER_EXPLORERHERE` (fb:844-869): Finder selects the entry in its parent's
    /// window, a folder too, so a package folder is never launched.
    ExplorerHere,
    /// `IDM_FILEBROWSER_CMDHERE` (fb:871-910): Terminal opens at the folder, a file's parent.
    CmdHere,
}

/// The entries Notepad++'s root, folder and file menus add to Zed's (`initPopupMenus`,
/// fb:400-448), with their macOS labels: a file's Open and Copy File Name (Zed's Copy Path and
/// Open in Default App stand for Copy path and Run by system), a folder's or root's Find in
/// Files (Zed's Copy Path and Remove from Project stand for Copy path and Remove), and Explorer
/// here and cmd here on every entry (PowerShell here has no macOS counterpart).
fn extra_entries(is_dir: bool) -> Vec<(&'static str, Extra)> {
    let mut entries = Vec::new();
    if is_dir {
        entries.push(("Find in Files...", Extra::FindInFiles));
    } else {
        entries.push(("Open", Extra::Open));
        entries.push(("Copy File Name", Extra::CopyFileName));
    }
    entries.push(("Reveal in Finder", Extra::ExplorerHere));
    entries.push(("Open in Terminal", Extra::CmdHere));
    entries
}

/// The vendored panel's [`project_panel::ExtraMenu`]: [`extra_entries`] after a separator.
fn extra_menu(menu: ContextMenu, path: &Path, _is_root: bool, is_dir: bool) -> ContextMenu {
    let mut menu = menu.separator();
    for (label, extra) in extra_entries(is_dir) {
        let path = path.to_path_buf();
        menu = menu.entry(label, None, move |window, cx| {
            run_extra(extra, &path, is_dir, window, cx)
        });
    }
    menu
}

/// The empty area's menu (`_hGlobalMenu`, fb:415-417), the one place Notepad++ shows Add and
/// Remove All; the vendored panel's [`project_panel::EmptyAreaMenu`].
fn empty_area_menu(menu: ContextMenu) -> ContextMenu {
    [("Add", Extra::Add), ("Remove All", Extra::RemoveAll)]
        .into_iter()
        .fold(menu, |menu, (label, extra)| {
            menu.entry(label, None, move |window, cx| {
                run_extra(extra, Path::new(""), true, window, cx)
            })
        })
}

/// The workspace of `window`.
fn window_workspace(window: &Window, cx: &App) -> Option<Entity<Workspace>> {
    window
        .root::<workspace::MultiWorkspace>()
        .flatten()
        .map(|multi| multi.read(cx).workspace().clone())
}

/// Performs `extra` on the entry at `path`; a path no longer on disk does nothing, as
/// `doesPathExist` stops Notepad++ (fb:848, :878).
fn run_extra(extra: Extra, path: &Path, is_dir: bool, window: &mut Window, cx: &mut App) {
    let Some(workspace) = window_workspace(window, cx) else {
        return;
    };
    match extra {
        Extra::Add => workspace.update(cx, |_, cx| open_folder(window, cx)),
        Extra::RemoveAll => {
            let project = workspace.read(cx).project().clone();
            project.update(cx, |project, cx| {
                let roots: Vec<_> = project
                    .visible_worktrees(cx)
                    .map(|worktree| worktree.read(cx).id())
                    .collect();
                for id in roots {
                    project.remove_worktree(id, cx);
                }
            });
        }
        Extra::FindInFiles => {
            let editor = workspace.read(cx).active_item_as::<editor::Editor>(cx);
            crate::find_window::open(
                editor,
                npp_core::search::dialog::Tab::FindInFiles,
                window,
                cx,
            );
            if let Some(dialog) = crate::find_window::dialog(cx) {
                let directory = path.to_string_lossy().into_owned();
                dialog.update(cx, |dialog, cx| {
                    dialog.directory = directory;
                    cx.notify();
                });
            }
        }
        Extra::Open if path.is_file() => {
            let path = path.to_path_buf();
            workspace.update(cx, |workspace, cx| {
                workspace
                    .open_abs_path(path, OpenOptions::default(), window, cx)
                    .detach_and_log_err(cx);
            });
        }
        Extra::CopyFileName => {
            if let Some(name) = path.file_name() {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                    name.to_string_lossy().into_owned(),
                ));
            }
        }
        // Revealed (`open -R`), a folder too: opening a folder that is a package (`x.app`,
        // `.pkg`, `.workflow`) would launch it (threat T1).
        Extra::ExplorerHere if path.exists() => crate::commands::run::host(cx).reveal(path, cx),
        Extra::CmdHere => {
            let folder = if is_dir { Some(path) } else { path.parent() };
            if let Some(folder) = folder.filter(|folder| folder.is_dir()) {
                crate::commands::run::host(cx).terminal(folder, cx);
            }
        }
        Extra::ExplorerHere | Extra::Open => {}
    }
}

/// The toolbar's Locate Current File (`FB_CMD_AIMFILE`, `selectCurrentEditingFile`, fb:305-309,
/// :489-496): the active document's row is selected when a root holds it.
fn locate_current_file(workspace: &mut Workspace, cx: &mut Context<Workspace>) {
    let Some(path) = workspace
        .active_item_as::<editor::Editor>(cx)
        .and_then(|editor| {
            let buffer = editor.read(cx).buffer().read(cx).as_singleton()?;
            Some(buffer.read(cx).file()?.as_local()?.abs_path(cx))
        })
    else {
        return;
    };
    let project = workspace.project().clone();
    let held = project
        .read(cx)
        .find_worktree(&path, cx)
        .is_some_and(|(worktree, _)| worktree.read(cx).is_visible());
    if held {
        reveal(project, path, cx);
    }
}

/// Selects `path` in the panel once its root is scanned (`FileBrowser::selectItemFromPath`).
fn reveal(project: Entity<project::Project>, path: PathBuf, cx: &mut Context<Workspace>) {
    cx.spawn(async move |_, cx| {
        let worktree = project.read_with(cx, |project, cx| {
            project
                .find_worktree(&path, cx)
                .map(|(worktree, _)| worktree)
        });
        let scanned = worktree.and_then(|worktree| {
            worktree.read_with(cx, |worktree, _| {
                worktree.as_local().map(|local| local.scan_complete())
            })
        });
        if let Some(scanned) = scanned {
            scanned.await;
        }
        project.update(cx, |project, cx| {
            let entry = project
                .find_project_path(&path, cx)
                .and_then(|found| project.entry_for_path(&found, cx))
                .map(|entry| entry.id);
            if let Some(entry) = entry {
                cx.emit(project::Event::RevealInProjectPanel(entry));
            }
        });
    })
    .detach();
}

/// [`add_folder`], then `select` selected in the panel when given.
fn add_folder_selecting(
    workspace: &mut Workspace,
    folder: &Path,
    select: Option<PathBuf>,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    if !folder.is_dir() {
        return;
    }
    mark_launched(workspace, cx);
    if !super::is_shown::<FolderPanel>(workspace, cx) {
        workspace.open_panel::<FolderPanel>(window, cx);
    }
    let project = workspace.project().clone();
    let roots: Vec<String> = project
        .read(cx)
        .visible_worktrees(cx)
        .map(|worktree| worktree.read(cx).abs_path().to_string_lossy().into_owned())
        .collect();
    match add_root(&roots, &folder.to_string_lossy()) {
        AddRoot::Added(root) => {
            let added = project.update(cx, |project, cx| {
                project.find_or_create_worktree(root, true, cx)
            });
            cx.spawn(async move |workspace, cx| {
                added.await?;
                if let Some(path) = select {
                    workspace.update(cx, |_, cx| reveal(project, path, cx))?;
                }
                anyhow::Ok(())
            })
            .detach_and_log_err(cx);
        }
        AddRoot::AlreadyRoot | AddRoot::InsideRoot(_) if select.is_some() => {
            if let Some(path) = select {
                reveal(project, path, cx);
            }
        }
        AddRoot::AlreadyRoot => {}
        AddRoot::InsideRoot(_) => {
            let entry = project
                .read(cx)
                .find_project_path(folder, cx)
                .and_then(|path| {
                    project
                        .read(cx)
                        .entry_for_path(&path, cx)
                        .map(|entry| entry.id)
                });
            if let Some(entry) = entry {
                project.update(cx, |_, cx| {
                    cx.emit(project::Event::RevealInProjectPanel(entry))
                });
            }
        }
        AddRoot::ContainsRoot(_) => subfolder_exists(folder, window, cx),
    }
}

/// `FolderAsWorspaceSubfolderExists` (fb:1079-1085): `folder` holds a root already.
fn subfolder_exists(folder: &Path, window: &mut Window, cx: &mut App) {
    let (title, detail) = crate::localization::message(
        cx,
        "FolderAsWorspaceSubfolderExists",
        "Folder as Workspace adding folder problem",
        "A sub-folder of the folder you want to add exists.\nPlease remove its root from the panel before you add folder \"$STR_REPLACE$\".",
        0,
        Some(&folder.display().to_string()),
    );
    let answer = window.prompt(PromptLevel::Warning, &title, Some(&detail), &["OK"], cx);
    cx.background_spawn(answer).detach();
}

pub struct FolderPanel {
    inner: Entity<ProjectPanel>,
    refused: Rc<[TypeId]>,
    workspace: WeakEntity<Workspace>,
    /// The files of the drag in progress, if it came from Finder (FAW-DROP-1).
    dragged: Rc<RefCell<Vec<PathBuf>>>,
    position: DockPosition,
    /// Launched in this run ([`launched`]).
    launched: bool,
    _events: Subscription,
}

impl FolderPanel {
    fn new(
        inner: Entity<ProjectPanel>,
        refused: Rc<[TypeId]>,
        workspace: WeakEntity<Workspace>,
        cx: &mut Context<Self>,
    ) -> Self {
        // Zed's panel asks to be shown when it reveals an entry.
        let events = cx.subscribe(&inner, |_, _, event: &PanelEvent, cx| match event {
            PanelEvent::Activate => cx.emit(PanelEvent::Activate),
            PanelEvent::Close => cx.emit(PanelEvent::Close),
            PanelEvent::ZoomIn | PanelEvent::ZoomOut => {}
        });
        Self {
            inner,
            refused,
            workspace,
            dragged: Rc::default(),
            position: DockPosition::Left,
            launched: false,
            _events: events,
        }
    }

    #[cfg(test)]
    pub(crate) fn inner(&self) -> &Entity<ProjectPanel> {
        &self.inner
    }
}

impl EventEmitter<PanelEvent> for FolderPanel {}

impl Focusable for FolderPanel {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.inner.focus_handle(cx)
    }
}

impl Render for FolderPanel {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let (moved, exited) = (self.dragged.clone(), self.dragged.clone());
        let workspace = self.workspace.clone();
        // The toolbar's Locate Current File (`FB_CMD_AIMFILE`, fb:146-190).
        let toolbar = h_flex().px_1().child(
            IconButton::new("faw-locate", IconName::Crosshair)
                .icon_size(ui::IconSize::Small)
                .tooltip(Tooltip::text("Locate Current File"))
                .on_click(move |_, _, cx| {
                    workspace.update(cx, locate_current_file).ok();
                }),
        );
        // A drag's payload is private to GPUI; its moves over the panel hand it over, so the last
        // one is kept. It is cleared when the drag leaves the panel or the window (a cancel) and
        // taken by the drop, so a later drop never opens a finished drag's files.
        div()
            .size_full()
            .on_drag_move::<ExternalPaths>(move |event, _, cx| {
                *moved.borrow_mut() = if event.bounds.contains(&event.event.position) {
                    event.drag(cx).paths().to_vec()
                } else {
                    Vec::new()
                };
            })
            .on_file_drop_exit(move |_, _, _| exited.borrow_mut().clear())
            .flex()
            .flex_col()
            .child(toolbar)
            .child(div().flex_1().min_h_0().child(Guard {
                refused: self.refused.clone(),
                inner: self.inner.clone(),
                workspace: self.workspace.clone(),
                dragged: self.dragged.clone(),
                child: self.inner.clone().into_any_element(),
            }))
    }
}

impl Panel for FolderPanel {
    fn persistent_name() -> &'static str {
        "FolderAsWorkspace"
    }

    fn panel_key() -> &'static str {
        "FolderAsWorkspace"
    }

    fn position(&self, _window: &Window, _cx: &App) -> DockPosition {
        self.position
    }

    fn position_is_valid(&self, position: DockPosition) -> bool {
        matches!(position, DockPosition::Left | DockPosition::Right)
    }

    fn set_position(&mut self, position: DockPosition, _: &mut Window, cx: &mut Context<Self>) {
        self.position = position;
        cx.notify();
    }

    fn default_size(&self, _window: &Window, _cx: &App) -> gpui::Pixels {
        px(240.)
    }

    fn icon(&self, _window: &Window, _cx: &App) -> Option<IconName> {
        Some(IconName::FileTree)
    }

    fn icon_tooltip(&self, _window: &Window, _cx: &App) -> Option<&'static str> {
        Some("Folder as Workspace")
    }

    fn toggle_action(&self) -> Box<dyn gpui::Action> {
        Box::new(ToggleFolderAsWorkspace)
    }

    fn activation_priority(&self) -> u32 {
        14
    }

    fn set_active(&mut self, active: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.inner
            .update(cx, |inner, cx| inner.set_active(active, window, cx));
    }
}

/// Paints its child under a dispatch node that stops the refused actions in the capture phase,
/// before Zed's panel (or its context menu, drawn deferred inside it) can handle them. Zed's
/// action types are private, so they are matched by the `TypeId` of an action built by name.
///
/// It also takes every drop on the panel before Zed's rows see it (FAW-DROP-1): Zed's drop moves
/// or copies entries and, after Replace, removes the destination first. Notepad++'s FileBrowser
/// moves nothing on disk; files dropped on its window open (`Notepad_plus::dropFiles`).
struct Guard {
    refused: Rc<[TypeId]>,
    inner: Entity<ProjectPanel>,
    workspace: WeakEntity<Workspace>,
    dragged: Rc<RefCell<Vec<PathBuf>>>,
    child: AnyElement,
}

impl IntoElement for Guard {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for Guard {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<gpui::ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: gpui::Bounds<gpui::Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: gpui::Bounds<gpui::Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let (inner, workspace, dragged) = (
            self.inner.clone(),
            self.workspace.clone(),
            self.dragged.clone(),
        );
        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
            if phase != DispatchPhase::Capture {
                return;
            }
            let paths = std::mem::take(&mut *dragged.borrow_mut());
            if !bounds.contains(&event.position) || !cx.stop_active_drag(window) {
                return;
            }
            cx.stop_propagation();
            // Zed's panel clears its drop highlight when it renders with no drag.
            inner.update(cx, |_, cx| cx.notify());
            let drop = dropped(&paths, open_folder_files(cx));
            apply_drop(&workspace, drop, window, cx);
        });
        for &refused in self.refused.iter() {
            window.on_action(refused, |_, phase, _, cx| {
                if phase == DispatchPhase::Capture {
                    log::info!("Folder as Workspace refuses this action (07-panels, FAW-GUARD-1)");
                    cx.stop_propagation();
                }
            });
        }
        self.child.paint(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::super::command;
    use super::*;

    fn roots(workspace: &Entity<Workspace>, cx: &mut gpui::VisualTestContext) -> Vec<String> {
        workspace.read_with(cx, |workspace, cx| {
            workspace
                .project()
                .read(cx)
                .visible_worktrees(cx)
                .map(|w| w.read(cx).abs_path().to_string_lossy().into_owned())
                .collect()
        })
    }

    /// FAW-PANEL-1, FAW-ROOT-1, FAW-GUARD-1: View > Folder as Workspace shows the panel; a folder
    /// is added once, and a folder inside it adds no root; Zed's Delete is refused while Remove
    /// from Project still reaches the panel; the command hides the panel.
    #[gpui::test]
    async fn folder_as_workspace_adds_roots_refuses_delete_and_hides(
        cx: &mut gpui::TestAppContext,
    ) {
        let app_state = crate::tests::real_app_state(cx);
        let folder = tempfile::tempdir().expect("temporary folder");
        let folder_path = folder.path().canonicalize().expect("canonical");
        let kept = folder_path.join("keep.txt");
        std::fs::write(&kept, "kept\n").expect("write");
        std::fs::create_dir(folder_path.join("sub")).expect("mkdir");
        cx.update(|cx| crate::open_in_new_window(Vec::new(), app_state, cx))
            .await
            .expect("window");
        let window = cx
            .update(|cx| cx.windows()[0].downcast::<workspace::MultiWorkspace>())
            .expect("a workspace window");
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("window");
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        cx.run_until_parked();

        for name in ["IDM_VIEW_FILEBROWSER", "IDM_FILE_OPENFOLDERASWORKSPACE"] {
            assert_eq!(
                crate::menus::coverage(command(name)),
                crate::menus::Coverage::Tessera,
                "{name}"
            );
        }
        let id = command("IDM_VIEW_FILEBROWSER");
        cx.update(|window, cx| {
            window.dispatch_action(Box::new(crate::menus::NppCommand { id }), cx)
        });
        cx.run_until_parked();
        assert!(workspace.read_with(cx, super::super::is_shown::<FolderPanel>));

        let root = folder_path.to_string_lossy().into_owned();
        for added in [
            folder_path.clone(),
            folder_path.clone(),
            folder_path.join("sub"),
        ] {
            workspace.update_in(cx, |w, window, cx| add_folder(w, &added, window, cx));
            // The worktree loads on the real file system.
            for _ in 0..200 {
                cx.run_until_parked();
                if !roots(&workspace, cx).is_empty() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            assert_eq!(roots(&workspace, cx), std::slice::from_ref(&root));
        }

        // Select keep.txt once the scan lists it, focus the panel, and ask Zed to delete it.
        let panel = workspace
            .read_with(cx, |w, cx| w.panel::<FolderPanel>(cx))
            .expect("the panel is registered");
        let inner = panel.read_with(cx, |p, _| p.inner().clone());
        let project = workspace.read_with(cx, |w, _| w.project().clone());
        let mut kept_path = None;
        for _ in 0..200 {
            cx.run_until_parked();
            kept_path = project.read_with(cx, |p, cx| {
                p.find_project_path(&kept, cx)
                    .filter(|path| p.entry_for_path(path, cx).is_some())
            });
            if kept_path.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let kept_path = kept_path.expect("the scan lists keep.txt");
        let root_path = project::ProjectPath {
            worktree_id: kept_path.worktree_id,
            path: util::rel_path::RelPath::empty().into(),
        };
        inner.update_in(cx, |inner, window, cx| {
            inner.select_path_for_test(kept_path, cx);
            window.focus(&inner.focus_handle(cx), cx);
        });
        cx.run_until_parked();
        let delete = cx
            .update(|_, cx| {
                cx.build_action(
                    "project_panel::Delete",
                    Some(serde_json::json!({ "skip_prompt": true })),
                )
            })
            .expect("Zed's Delete");
        cx.update(|window, cx| window.dispatch_action(delete, cx));
        // A delete would land on the real file system after the executor parks.
        for _ in 0..100 {
            cx.run_until_parked();
            if !kept.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(kept.exists(), "Delete is refused");

        // Remove from Project is not refused: the root leaves the panel, the folder stays.
        inner.update(cx, |inner, cx| inner.select_path_for_test(root_path, cx));
        let remove = cx
            .update(|_, cx| cx.build_action("project_panel::RemoveFromProject", None))
            .expect("Zed's Remove from Project");
        cx.update(|window, cx| window.dispatch_action(remove, cx));
        cx.run_until_parked();
        assert!(roots(&workspace, cx).is_empty());
        assert!(kept.exists());

        cx.update(|window, cx| {
            window.dispatch_action(Box::new(crate::menus::NppCommand { id }), cx)
        });
        cx.run_until_parked();
        assert!(!workspace.read_with(cx, super::super::is_shown::<FolderPanel>));
    }

    /// FAW-DROP-1: a folder dropped on the panel over a folder of the same name, answered Replace,
    /// leaves the destination as it was (Zed's drop removes it, then copies); a dropped file opens
    /// in the editor and is not copied into the root.
    #[gpui::test]
    async fn a_drop_on_the_panel_moves_and_replaces_nothing(cx: &mut gpui::TestAppContext) {
        let app_state = crate::tests::real_app_state(cx);
        let folder = tempfile::tempdir().expect("temporary folder");
        let root = folder
            .path()
            .canonicalize()
            .expect("canonical")
            .join("root");
        let old = root.join("a").join("b").join("old.txt");
        std::fs::create_dir_all(root.join("a").join("b")).expect("mkdir");
        std::fs::write(&old, "old\n").expect("write");
        let outside = folder
            .path()
            .canonicalize()
            .expect("canonical")
            .join("outside");
        let dropped_dir = outside.join("b");
        std::fs::create_dir_all(&dropped_dir).expect("mkdir");
        std::fs::write(dropped_dir.join("new.txt"), "new\n").expect("write");
        let dropped_file = outside.join("dropped.txt");
        std::fs::write(&dropped_file, "dropped\n").expect("write");

        let (workspace, mut cx) = open_root(cx, app_state, &root, &old).await;
        let cx = &mut cx;
        let project = workspace.read_with(cx, |w, _| w.project().clone());
        // `a` holds only `b`, so Zed folds the row to `a/b`; each component is a drop target.
        let position = cx
            .debug_bounds("project_panel_path_component_a")
            .expect("the folded row is rendered")
            .center();

        for dropped in [&dropped_dir, &dropped_file] {
            cx.simulate_event(gpui::FileDropEvent::Entered {
                position,
                paths: gpui::ExternalPaths([dropped.clone()].into_iter().collect()),
            });
            cx.simulate_event(gpui::FileDropEvent::Submit { position });
            for _ in 0..50 {
                cx.run_until_parked();
                if cx.has_pending_prompt() {
                    cx.simulate_prompt_answer("Replace");
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }

        assert!(old.exists(), "the destination folder is kept");
        assert!(!root.join("a").join("b").join("new.txt").exists());
        assert!(
            !root.join("a").join("dropped.txt").exists(),
            "nothing is copied"
        );
        let opened: Vec<_> = workspace.read_with(cx, |w, cx| {
            w.items(cx)
                .filter_map(|item| item.project_path(cx))
                .filter_map(|path| project.read(cx).absolute_path(&path, cx))
                .collect()
        });
        assert_eq!(
            opened,
            std::slice::from_ref(&dropped_file),
            "the dropped file opens"
        );
    }

    /// FAW-DROP-2: `dropFiles` sorts a drop into files, folders or both (src/Notepad_plus.cpp:
    /// 4702-4762); the "open all files" mode opens only the files.
    #[test]
    fn a_drop_is_files_folders_or_refused() {
        let folder = tempfile::tempdir().expect("temporary folder");
        let dir = folder.path().join("d");
        std::fs::create_dir(&dir).expect("mkdir");
        let file = folder.path().join("f.txt");
        std::fs::write(&file, "f").expect("write");
        let both = [dir.clone(), file.clone()];
        assert_eq!(dropped(&[], false), Dropped::Nothing);
        assert_eq!(
            dropped(std::slice::from_ref(&file), false),
            Dropped::Files(vec![file.clone()])
        );
        assert_eq!(
            dropped(std::slice::from_ref(&dir), false),
            Dropped::Folders(vec![dir.clone()])
        );
        assert_eq!(dropped(&both, false), Dropped::Mixed);
        assert_eq!(dropped(&both, true), Dropped::Files(vec![file.clone()]));
        assert_eq!(dropped(std::slice::from_ref(&dir), true), Dropped::Nothing);
    }

    /// FAW-DROP-2: folders dropped from Finder on the editor become roots and show the panel,
    /// as `launchFileBrowser` adds them (src/Notepad_plus.cpp:4776-4781); a drop of a folder and
    /// a file together is refused with Notepad++'s message and opens nothing; nothing on disk
    /// changes.
    #[gpui::test]
    async fn folders_dropped_on_the_window_become_roots(cx: &mut gpui::TestAppContext) {
        let app_state = crate::tests::real_app_state(cx);
        let folder = tempfile::tempdir().expect("temporary folder");
        let base = folder.path().canonicalize().expect("canonical");
        let first = base.join("first");
        let second = base.join("second");
        for dir in [&first, &second] {
            std::fs::create_dir_all(dir).expect("mkdir");
            std::fs::write(dir.join("x.txt"), "x\n").expect("write");
        }
        let loose = base.join("loose.txt");
        std::fs::write(&loose, "loose\n").expect("write");
        let before = tree(&base);
        cx.update(|cx| crate::open_in_new_window(Vec::new(), app_state, cx))
            .await
            .expect("window");
        let window = cx
            .update(|cx| cx.windows()[0].downcast::<workspace::MultiWorkspace>())
            .expect("a workspace window");
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("window");
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let size = cx.update(|window, _| window.viewport_size());
        let position = gpui::point(size.width * 0.6, size.height * 0.5);
        let drop = |paths: Vec<PathBuf>, cx: &mut gpui::VisualTestContext| {
            cx.simulate_event(gpui::FileDropEvent::Entered {
                position,
                paths: gpui::ExternalPaths(paths.into_iter().collect()),
            });
            cx.simulate_event(gpui::FileDropEvent::Submit { position });
            for _ in 0..50 {
                cx.run_until_parked();
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        };

        drop(vec![first.clone(), loose.clone()], cx);
        assert!(cx.has_pending_prompt(), "a mixed drop is refused");
        cx.simulate_prompt_answer("OK");
        assert!(
            roots(&workspace, cx).is_empty(),
            "no root from a mixed drop"
        );
        let opened = workspace.read_with(cx, |w, cx| {
            w.items(cx).filter_map(|item| item.project_path(cx)).count()
        });
        assert_eq!(opened, 0, "nothing opens from a mixed drop");

        drop(vec![first.clone(), second.clone()], cx);
        for _ in 0..200 {
            cx.run_until_parked();
            if roots(&workspace, cx).len() == 2 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let mut found = roots(&workspace, cx);
        found.sort();
        let mut expected = vec![
            first.to_string_lossy().into_owned(),
            second.to_string_lossy().into_owned(),
        ];
        expected.sort();
        assert_eq!(found, expected);
        assert!(
            workspace.read_with(cx, super::super::is_shown::<FolderPanel>),
            "the panel shows"
        );
        assert_eq!(tree(&base), before, "nothing on disk changes");
    }

    /// Every file and folder under `root` with each file's bytes, sorted.
    fn tree(root: &Path) -> Vec<(PathBuf, Option<Vec<u8>>)> {
        let mut found = Vec::new();
        let mut pending = vec![root.to_path_buf()];
        while let Some(dir) = pending.pop() {
            for entry in std::fs::read_dir(&dir).expect("read_dir") {
                let path = entry.expect("entry").path();
                let relative = path.strip_prefix(root).expect("inside").to_path_buf();
                if path.is_dir() {
                    pending.push(path);
                    found.push((relative, None));
                } else {
                    found.push((relative, Some(std::fs::read(&path).expect("read"))));
                }
            }
        }
        found.sort();
        found
    }

    enum Step {
        Select(&'static str),
        Action(&'static str),
        Type(&'static str),
        FinderPaths,
    }

    /// FAW-MOVE-1: no project-panel action moves, copies, renames or creates an entry, whichever
    /// way it is reached by name: Notepad++'s FileBrowser has no such command (fb:400-448).
    #[gpui::test]
    async fn no_project_panel_action_changes_the_folder(cx: &mut gpui::TestAppContext) {
        use Step::*;
        let app_state = crate::tests::real_app_state(cx);
        let folder = tempfile::tempdir().expect("temporary folder");
        let base = folder.path().canonicalize().expect("canonical");
        let root = base.join("root");
        std::fs::create_dir_all(root.join("a")).expect("mkdir");
        std::fs::create_dir_all(root.join("b")).expect("mkdir");
        let file = root.join("a").join("x.txt");
        std::fs::write(&file, "x\n").expect("write");
        let finder = base.join("finder.txt");
        std::fs::write(&finder, "from Finder\n").expect("write");
        let (workspace, mut cx) = open_root(cx, app_state, &root, &file).await;
        let cx = &mut cx;
        let project = workspace.read_with(cx, |w, _| w.project().clone());
        let panel = workspace
            .read_with(cx, |w, cx| w.panel::<FolderPanel>(cx))
            .expect("the panel is registered");
        let inner = panel.read_with(cx, |p, _| p.inner().clone());
        let before = tree(&root);

        let cases: &[(&str, &[Step])] = &[
            (
                "Cut, Paste",
                &[
                    Select("a/x.txt"),
                    Action("Cut"),
                    Select("b"),
                    Action("Paste"),
                ],
            ),
            (
                "Copy, Paste",
                &[
                    Select("a/x.txt"),
                    Action("Copy"),
                    Select("b"),
                    Action("Paste"),
                ],
            ),
            (
                "Duplicate",
                &[
                    Select("a/x.txt"),
                    Action("Duplicate"),
                    Action("menu::Confirm"),
                ],
            ),
            (
                "Rename",
                &[
                    Select("a/x.txt"),
                    Action("Rename"),
                    Type("renamed.txt"),
                    Action("menu::Confirm"),
                ],
            ),
            (
                "New File",
                &[
                    Select("a"),
                    Action("NewFile"),
                    Type("new.txt"),
                    Action("menu::Confirm"),
                ],
            ),
            (
                "New Folder",
                &[
                    Select("a"),
                    Action("NewDirectory"),
                    Type("new"),
                    Action("menu::Confirm"),
                ],
            ),
            (
                "Paste from Finder",
                &[FinderPaths, Select("b"), Action("Paste")],
            ),
        ];
        for (name, steps) in cases {
            for step in *steps {
                match step {
                    Select(relative) => {
                        let path = project
                            .read_with(cx, |p, cx| p.find_project_path(root.join(relative), cx))
                            .expect("inside the root");
                        inner.update_in(cx, |inner, window, cx| {
                            inner.select_path_for_test(path, cx);
                            window.focus(&inner.focus_handle(cx), cx);
                        });
                    }
                    Action(action) => {
                        let full = if action.contains("::") {
                            action.to_string()
                        } else {
                            format!("project_panel::{action}")
                        };
                        let action = cx
                            .update(|_, cx| cx.build_action(&full, None))
                            .expect("a linked action");
                        cx.update(|window, cx| window.dispatch_action(action, cx));
                    }
                    Type(text) => cx.simulate_input(text),
                    FinderPaths => cx.update(|_, cx| {
                        cx.write_to_clipboard(gpui::ClipboardItem {
                            entries: vec![gpui::ClipboardEntry::ExternalPaths(
                                gpui::ExternalPaths([finder.clone()].into_iter().collect()),
                            )],
                        })
                    }),
                }
                cx.run_until_parked();
            }
            // A move lands on the real file system after the executor parks.
            for _ in 0..30 {
                cx.run_until_parked();
                if cx.has_pending_prompt() {
                    cx.simulate_prompt_answer("Replace");
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            assert_eq!(tree(&root), before, "{name} changed the folder");
        }
    }

    /// FAW-DROP-1: a Finder drag that leaves the window leaves nothing behind, so a later drag of
    /// a row dropped on the panel opens nothing.
    #[gpui::test]
    async fn a_cancelled_finder_drag_opens_nothing_later(cx: &mut gpui::TestAppContext) {
        let app_state = crate::tests::real_app_state(cx);
        let folder = tempfile::tempdir().expect("temporary folder");
        let base = folder.path().canonicalize().expect("canonical");
        let root = base.join("root");
        let kept = root.join("a").join("b").join("kept.txt");
        std::fs::create_dir_all(root.join("a").join("b")).expect("mkdir");
        std::fs::write(&kept, "kept\n").expect("write");
        let finder = base.join("finder.txt");
        std::fs::write(&finder, "from Finder\n").expect("write");
        let (workspace, mut cx) = open_root(cx, app_state, &root, &kept).await;
        let cx = &mut cx;
        let a = cx
            .debug_bounds("project_panel_path_component_a")
            .expect("the folded row is rendered")
            .center();
        let b = cx
            .debug_bounds("project_panel_path_component_b")
            .expect("the folded row is rendered")
            .center();

        cx.simulate_event(gpui::FileDropEvent::Entered {
            position: a,
            paths: gpui::ExternalPaths([finder.clone()].into_iter().collect()),
        });
        cx.simulate_event(gpui::FileDropEvent::Pending { position: b });
        cx.simulate_event(gpui::FileDropEvent::Exited);
        cx.run_until_parked();

        // A row dragged from `b` and dropped on `a`.
        let none = gpui::Modifiers::default();
        let left = gpui::MouseButton::Left;
        cx.simulate_mouse_down(b, left, none);
        cx.simulate_mouse_move(b + gpui::point(gpui::px(0.), gpui::px(20.)), left, none);
        cx.simulate_mouse_move(a, left, none);
        cx.simulate_mouse_up(a, left, none);
        for _ in 0..20 {
            cx.run_until_parked();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let project = workspace.read_with(cx, |w, _| w.project().clone());
        let opened: Vec<_> = workspace.read_with(cx, |w, cx| {
            w.items(cx)
                .filter_map(|item| item.project_path(cx))
                .filter_map(|path| project.read(cx).absolute_path(&path, cx))
                .collect()
        });
        assert!(!opened.contains(&finder), "opened {opened:?}");
    }

    /// FAW-PANEL-2: File > Open Containing Folder > Folder as Workspace adds the current file's
    /// folder as a root, shows the panel and selects the file; again, it adds no second root; the
    /// folder is left as it was; a document with no file adds nothing.
    #[gpui::test]
    async fn the_containing_folder_becomes_a_root_with_the_file_selected(
        cx: &mut gpui::TestAppContext,
    ) {
        let app_state = crate::tests::real_app_state(cx);
        let folder = tempfile::tempdir().expect("temporary folder");
        let dir = folder.path().canonicalize().expect("canonical").join("dir");
        std::fs::create_dir_all(dir.join("sub")).expect("mkdir");
        let file = dir.join("b.txt");
        std::fs::write(dir.join("a.txt"), "a\n").expect("write");
        std::fs::write(&file, "b\n").expect("write");
        let before = tree(&dir);
        cx.update(|cx| crate::open_in_new_window(Vec::new(), app_state, cx))
            .await
            .expect("window");
        let window = cx
            .update(|cx| cx.windows()[0].downcast::<workspace::MultiWorkspace>())
            .expect("a workspace window");
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("window");
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        cx.run_until_parked();
        let id = command("IDM_FILE_CONTAININGFOLDERASWORKSPACE");
        assert_eq!(crate::menus::coverage(id), crate::menus::Coverage::Tessera);

        // An empty window: no file, so no root and no panel.
        cx.update(|window, cx| {
            window.dispatch_action(Box::new(crate::menus::NppCommand { id }), cx)
        });
        cx.run_until_parked();
        assert!(roots(&workspace, cx).is_empty());

        let open = workspace.update_in(cx, |workspace, window, cx| {
            let options = OpenOptions {
                visible: Some(OpenVisible::None),
                ..Default::default()
            };
            workspace.open_abs_path(file.clone(), options, window, cx)
        });
        open.await.expect("opened");
        cx.run_until_parked();
        assert!(roots(&workspace, cx).is_empty());

        let root = dir.to_string_lossy().into_owned();
        let panel = workspace
            .read_with(cx, |w, cx| w.panel::<FolderPanel>(cx))
            .expect("the panel is registered");
        let inner = panel.read_with(cx, |p, _| p.inner().clone());
        let project = workspace.read_with(cx, |w, _| w.project().clone());
        for _ in 0..2 {
            cx.update(|window, cx| {
                window.dispatch_action(Box::new(crate::menus::NppCommand { id }), cx)
            });
            let mut selected = None;
            for _ in 0..300 {
                cx.run_until_parked();
                selected = inner.read_with(cx, |inner, cx| {
                    let path = inner.selected_entry_project_path(cx)?;
                    project.read(cx).absolute_path(&path, cx)
                });
                if selected.as_deref() == Some(file.as_path()) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            assert_eq!(selected.as_deref(), Some(file.as_path()));
            assert_eq!(roots(&workspace, cx), std::slice::from_ref(&root));
            assert!(workspace.read_with(cx, super::super::is_shown::<FolderPanel>));
        }
        assert_eq!(tree(&dir), before, "the folder is read only");
    }

    /// Opens a window, adds `root` to Folder as Workspace and draws it once `listed` is scanned.
    async fn open_root(
        cx: &mut gpui::TestAppContext,
        app_state: std::sync::Arc<workspace::AppState>,
        root: &Path,
        listed: &Path,
    ) -> (Entity<Workspace>, gpui::VisualTestContext) {
        cx.update(|cx| crate::open_in_new_window(Vec::new(), app_state, cx))
            .await
            .expect("window");
        let window = cx
            .update(|cx| cx.windows()[0].downcast::<workspace::MultiWorkspace>())
            .expect("a workspace window");
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("window");
        let mut cx = gpui::VisualTestContext::from_window(window.into(), cx);
        cx.run_until_parked();
        workspace.update_in(&mut cx, |w, window, cx| add_folder(w, root, window, cx));
        let project = workspace.read_with(&cx, |w, _| w.project().clone());
        for _ in 0..300 {
            cx.run_until_parked();
            let found = project.read_with(&cx, |p, cx| {
                p.find_project_path(listed, cx)
                    .is_some_and(|path| p.entry_for_path(&path, cx).is_some())
            });
            if found {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        cx.update(|window, cx| window.draw(cx).clear(cx));
        (workspace, cx)
    }

    /// FAW-MENU-1, FAW-MOVE-1, FAW-MENU-2: a folder's context menu lists no entry Tessera refuses
    /// (Trash, Delete, Undo, Redo) and none that moves, copies, renames or creates an entry; Copy
    /// Path stays, and Notepad++'s Find in Files, Explorer here and cmd here are added.
    #[gpui::test]
    async fn the_context_menu_shows_no_dead_entry(cx: &mut gpui::TestAppContext) {
        let app_state = crate::tests::real_app_state(cx);
        let folder = tempfile::tempdir().expect("temporary folder");
        let root = folder
            .path()
            .canonicalize()
            .expect("canonical")
            .join("root");
        let kept = root.join("a").join("b").join("kept.txt");
        std::fs::create_dir_all(root.join("a").join("b")).expect("mkdir");
        std::fs::write(&kept, "kept\n").expect("write");
        let (_workspace, mut cx) = open_root(cx, app_state, &root, &kept).await;
        let cx = &mut cx;
        let position = cx
            .debug_bounds("project_panel_path_component_a")
            .expect("the folded row is rendered")
            .center();
        let none = gpui::Modifiers::default();
        cx.simulate_mouse_down(position, gpui::MouseButton::Right, none);
        cx.simulate_mouse_up(position, gpui::MouseButton::Right, none);
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(
            cx.debug_bounds("MENU_ITEM-Copy Path").is_some(),
            "the menu is open"
        );
        for dead in [
            "MENU_ITEM-Trash",
            "MENU_ITEM-Delete",
            "MENU_ITEM-Undo",
            "MENU_ITEM-Redo",
            "MENU_ITEM-New File",
            "MENU_ITEM-New Folder",
            "MENU_ITEM-Cut",
            "MENU_ITEM-Copy",
            "MENU_ITEM-Duplicate",
            "MENU_ITEM-Paste",
            "MENU_ITEM-Rename",
        ] {
            assert!(cx.debug_bounds(dead).is_none(), "{dead}");
        }
        for added in [
            "MENU_ITEM-Find in Files...",
            "MENU_ITEM-Reveal in Finder",
            "MENU_ITEM-Open in Terminal",
        ] {
            assert!(cx.debug_bounds(added).is_some(), "{added}");
        }
        assert!(
            cx.debug_bounds("MENU_ITEM-Remove All").is_none(),
            "a folder is no root"
        );
    }

    #[gpui::test]
    async fn the_context_menu_omits_markdown_and_svg_preview(cx: &mut gpui::TestAppContext) {
        let app_state = crate::tests::real_app_state(cx);
        let folder = tempfile::tempdir().expect("temporary folder");
        let root = folder
            .path()
            .canonicalize()
            .expect("canonical")
            .join("root");
        std::fs::create_dir_all(&root).expect("mkdir");
        let md = root.join("README.md");
        let svg = root.join("icon.svg");
        std::fs::write(&md, "# hi\n").expect("write");
        std::fs::write(&svg, "<svg/>\n").expect("write");
        let (workspace, mut cx) = open_root(cx, app_state, &root, &svg).await;
        let cx = &mut cx;
        let panel = workspace
            .read_with(cx, |w, cx| w.panel::<FolderPanel>(cx))
            .expect("the panel is registered");
        let inner = panel.read_with(cx, |p, _| p.inner().clone());
        let project = workspace.read_with(cx, |w, _| w.project().clone());
        // The app registers Zed's Markdown (`languages::init` in `main`), and Zed offers its
        // Markdown preview only for a file it knows as Markdown; the test's registry starts empty.
        let markdown = std::sync::Arc::new(language::Language::new(
            language::LanguageConfig {
                name: "Markdown".into(),
                matcher: std::sync::Arc::new(language::LanguageMatcher {
                    path_suffixes: vec!["md".into()],
                    ..Default::default()
                }),
                ..Default::default()
            },
            None,
        ));
        project.read_with(cx, |project, _| project.languages().add(markdown));
        for (path, forbidden) in [
            (&md, "MENU_ITEM-Open Markdown Preview"),
            (&svg, "MENU_ITEM-Open SVG Preview"),
        ] {
            let mut at = None;
            for _ in 0..300 {
                cx.run_until_parked();
                at = project.read_with(cx, |p, cx| p.find_project_path(path, cx));
                if at.is_some() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            let at = at.expect("listed");
            inner.update_in(cx, |inner, window, cx| {
                inner.select_path_for_test(at, cx);
                window.focus(&inner.focus_handle(cx), cx);
            });
            cx.update(|window, cx| {
                window.dispatch_action(Box::new(project_panel::OpenContextMenu), cx)
            });
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear(cx));
            assert!(
                cx.debug_bounds("MENU_ITEM-Copy Path").is_some(),
                "the menu is open for {}",
                path.display()
            );
            assert!(
                cx.debug_bounds(forbidden).is_none(),
                "{forbidden} must not be offered"
            );
            cx.update(|window, cx| window.dispatch_action(Box::new(menu::Cancel), cx));
            cx.run_until_parked();
        }
    }

    /// FAW-GIT-1: a folder that is a git repository adds no repository to Zed's git store, so no
    /// scan is scheduled and no `git` process starts; Tessera has no git UI.
    #[gpui::test]
    async fn a_repository_folder_starts_no_git(cx: &mut gpui::TestAppContext) {
        let app_state = crate::tests::real_app_state(cx);
        let folder = tempfile::tempdir().expect("temporary folder");
        let root = folder
            .path()
            .canonicalize()
            .expect("canonical")
            .join("repo");
        std::fs::create_dir_all(&root).expect("mkdir");
        let init = std::process::Command::new("git")
            .args(["init", "-q"])
            .arg(&root)
            .status()
            .expect("git init");
        assert!(init.success());
        let kept = root.join("kept.txt");
        std::fs::write(&kept, "kept\n").expect("write");
        let (workspace, mut cx) = open_root(cx, app_state, &root, &kept).await;
        let cx = &mut cx;
        let project = workspace.read_with(cx, |w, _| w.project().clone());
        // Zed's scanner reports the repository after its first pass.
        for _ in 0..100 {
            cx.run_until_parked();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let repositories =
            project.read_with(cx, |p, cx| p.git_store().read(cx).repositories().len());
        assert_eq!(repositories, 0, "no repository, so no git scan");
    }

    /// Final review, finding 10: a repository whose `.git/config` names a filter and a textconv
    /// driver never runs either, because Zed's git store tracks no repository and so runs no
    /// `git`: not for a file opened from it, not for the repository's folder, not for a folder
    /// inside it that its repository encloses (ADR 0011).
    #[gpui::test]
    async fn a_repository_runs_no_filter_driver(cx: &mut gpui::TestAppContext) {
        let app_state = crate::tests::real_app_state(cx);
        let folder = tempfile::tempdir().expect("temporary folder");
        let base = folder.path().canonicalize().expect("canonical");
        let root = base.join("repo");
        let inner = root.join("inner");
        std::fs::create_dir_all(&inner).expect("mkdir");
        let marker = base.join("ran");
        let git = |args: &[&str]| {
            let status = std::process::Command::new("git")
                .arg("-C")
                .arg(&root)
                .args(args)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .status()
                .expect("git");
            assert!(status.success(), "git {args:?}");
        };
        git(&["init", "-q"]);
        let driver = format!("touch '{}'; cat", marker.display());
        git(&["config", "filter.mark.clean", &driver]);
        git(&[
            "config",
            "diff.mark.textconv",
            &format!("sh -c \"{driver}\" --"),
        ]);
        std::fs::write(
            root.join(".git/info/attributes"),
            "* filter=mark diff=mark\n",
        )
        .expect("attributes");
        let kept = root.join("kept.txt");
        let nested = inner.join("nested.txt");
        std::fs::write(&kept, "kept\n").expect("write");
        std::fs::write(&nested, "nested\n").expect("write");
        git(&["add", "kept.txt", "inner/nested.txt"]);
        git(&[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-qm",
            "one",
        ]);
        std::fs::write(&kept, "kept, then changed\n").expect("write");
        std::fs::write(&nested, "nested, then changed\n").expect("write");
        std::fs::remove_file(&marker).expect("the setup ran the driver");

        let (workspace, mut cx) = open_root(cx, app_state, &inner, &nested).await;
        let cx = &mut cx;
        let opening = workspace.update_in(cx, |w, window, cx| {
            let options = workspace::OpenOptions {
                visible: Some(workspace::OpenVisible::None),
                ..Default::default()
            };
            w.open_abs_path(kept.clone(), options, window, cx)
        });
        opening.await.expect("opened");
        workspace.update_in(cx, |w, window, cx| add_folder(w, &root, window, cx));
        let project = workspace.read_with(cx, |w, _| w.project().clone());
        for _ in 0..300 {
            cx.run_until_parked();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let repositories =
            project.read_with(cx, |p, cx| p.git_store().read(cx).repositories().len());
        assert!(!marker.exists(), "the repository's filter driver ran");
        assert_eq!(repositories, 0, "no repository, so no git");
    }

    /// FAW-GUARD-1: every refused name is an action Tessera links, so none is left unguarded by a
    /// typo or a Zed rename.
    #[gpui::test]
    fn every_refused_action_is_registered(cx: &mut gpui::TestAppContext) {
        let _ = crate::tests::real_app_state(cx);
        cx.update(|cx| {
            for name in REFUSED {
                assert!(cx.build_action(name, None).is_ok(), "{name}");
            }
        });
    }

    /// The rows the panel lists, walked with the keyboard from the root: their paths relative
    /// to `root`, the root itself as "".
    fn listed(
        inner: &Entity<ProjectPanel>,
        project: &Entity<project::Project>,
        root: &Path,
        cx: &mut gpui::VisualTestContext,
    ) -> Vec<String> {
        let root_path = project
            .read_with(cx, |p, cx| p.find_project_path(root, cx))
            .expect("the root");
        inner.update_in(cx, |inner, window, cx| {
            inner.select_path_for_test(root_path, cx);
            window.focus(&inner.focus_handle(cx), cx);
        });
        cx.run_until_parked();
        let mut rows = Vec::new();
        loop {
            let selected = inner.read_with(cx, |inner, cx| {
                let path = inner.selected_entry_project_path(cx)?;
                project.read(cx).absolute_path(&path, cx)
            });
            let Some(selected) = selected else { break };
            let row = selected
                .strip_prefix(root)
                .expect("inside the root")
                .to_string_lossy()
                .into_owned();
            if rows.contains(&row) {
                break;
            }
            rows.push(row);
            cx.update(|window, cx| window.dispatch_action(Box::new(menu::SelectNext), cx));
            cx.run_until_parked();
        }
        rows
    }

    /// FAW-LINK-1: with `isFawSymlinkAllowed="no"`, Notepad++'s default, the panel lists no link
    /// to a file or a folder (`fileBrowser.cpp:1009`); with `yes` a folder added next lists them.
    #[gpui::test]
    async fn links_are_listed_only_when_allowed(cx: &mut gpui::TestAppContext) {
        let app_state = crate::tests::real_app_state(cx);
        let folder = tempfile::tempdir().expect("temporary folder");
        let root = folder
            .path()
            .canonicalize()
            .expect("canonical")
            .join("root");
        std::fs::create_dir_all(root.join("sub")).expect("mkdir");
        std::fs::write(root.join("sub").join("in.txt"), "in\n").expect("write");
        let file = root.join("a.txt");
        std::fs::write(&file, "a\n").expect("write");
        std::os::unix::fs::symlink(&file, root.join("file-link.txt")).expect("link");
        std::os::unix::fs::symlink(root.join("sub"), root.join("folder-link")).expect("link");
        let (workspace, mut cx) = open_root(cx, app_state, &root, &file).await;
        let cx = &mut cx;
        let project = workspace.read_with(cx, |w, _| w.project().clone());
        let inner = workspace
            .read_with(cx, |w, cx| w.panel::<FolderPanel>(cx))
            .expect("the panel is registered")
            .read_with(cx, |p, _| p.inner().clone());
        assert_eq!(listed(&inner, &project, &root, cx), ["", "sub", "a.txt"]);

        cx.update(|_, cx| {
            cx.global_mut::<crate::preferences::Preferences>().change(
                "MISC",
                Some("isFawSymlinkAllowed"),
                "yes",
            );
            crate::preferences::apply(cx);
        });
        // As in Notepad++, the folder added next is listed by the new value.
        let id = project
            .read_with(cx, |p, cx| {
                p.find_worktree(&root, cx).map(|(w, _)| w.read(cx).id())
            })
            .expect("the root");
        project.update(cx, |p, cx| p.remove_worktree(id, cx));
        workspace.update_in(cx, |w, window, cx| add_folder(w, &root, window, cx));
        let mut rows = Vec::new();
        for _ in 0..300 {
            cx.run_until_parked();
            rows = listed(&inner, &project, &root, cx);
            if rows.len() == 5 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(rows, ["", "folder-link", "sub", "a.txt", "file-link.txt"]);
    }

    /// What Explorer here and cmd here hand macOS, recorded.
    #[derive(Default)]
    struct Recorder {
        opened: RefCell<Vec<String>>,
        terminals: RefCell<Vec<PathBuf>>,
        viewed: RefCell<Vec<(PathBuf, PathBuf)>>,
        revealed: RefCell<Vec<PathBuf>>,
    }

    impl crate::commands::run::Host for Recorder {
        fn env(&self, _: &str) -> Option<String> {
            None
        }
        fn document(&self, _: &Path) -> bool {
            false
        }
        fn checked_document(&self, path: &Path) -> Result<PathBuf, &'static str> {
            Ok(path.into())
        }
        fn app_path(&self) -> String {
            String::new()
        }
        fn home(&self) -> PathBuf {
            PathBuf::new()
        }
        fn open(&self, target: &str, _: bool, _: &App) {
            self.opened.borrow_mut().push(target.into());
        }
        fn spawn(&self, _: crate::commands::run::Child, _: &App) {
            panic!("nothing is spawned");
        }
        fn terminal(&self, dir: &Path, _: &App) {
            self.terminals.borrow_mut().push(dir.into());
        }
        fn find_app(&self, _: &str) -> Option<PathBuf> {
            None
        }
        fn default_browser(&self) -> Option<PathBuf> {
            None
        }
        fn view_in(&self, app: &Path, file: &Path, _: &App) {
            self.viewed.borrow_mut().push((app.into(), file.into()));
        }
        fn reveal(&self, path: &Path, _: &App) {
            self.revealed.borrow_mut().push(path.into());
        }
    }

    /// FAW-MENU-2: a folder's or root's menu adds Find in Files, a file's Open and Copy File
    /// Name, every entry's Explorer here and cmd here as Reveal in Finder and Open in Terminal
    /// (fb:400-448); Remove All is on no entry's menu.
    #[test]
    fn notepad_plus_plus_entries_follow_the_entry_kind() {
        let labels = |dir| {
            extra_entries(dir)
                .into_iter()
                .map(|(label, _)| label)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            labels(true),
            ["Find in Files...", "Reveal in Finder", "Open in Terminal"]
        );
        assert_eq!(
            labels(false),
            [
                "Open",
                "Copy File Name",
                "Reveal in Finder",
                "Open in Terminal"
            ]
        );
    }

    /// FAW-MENU-2: the empty area's menu is Notepad++'s `_hGlobalMenu`, Add and Remove All
    /// (fb:415-417), not the last root's; a root's menu has neither, nor Zed's Add Folders to
    /// Project, but keeps Remove from Project; a file's has Open and Copy File Name.
    #[gpui::test]
    async fn the_empty_area_has_add_and_remove_all_and_a_root_neither(
        cx: &mut gpui::TestAppContext,
    ) {
        let app_state = crate::tests::real_app_state(cx);
        let folder = tempfile::tempdir().expect("temporary folder");
        let root = folder
            .path()
            .canonicalize()
            .expect("canonical")
            .join("root");
        let kept = root.join("kept.txt");
        std::fs::create_dir_all(&root).expect("mkdir");
        std::fs::write(&kept, "kept\n").expect("write");
        let (workspace, mut cx) = open_root(cx, app_state, &root, &kept).await;
        let cx = &mut cx;
        let menu = |cx: &mut gpui::VisualTestContext| {
            cx.update(|window, cx| window.draw(cx).clear(cx));
            [
                "Add",
                "Remove All",
                "Add Folders to Project…",
                "Remove from Project",
                "Open",
                "Copy File Name",
                "Copy Path",
            ]
            .into_iter()
            .filter(|label| {
                cx.debug_bounds(format!("MENU_ITEM-{label}").leak())
                    .is_some()
            })
            .collect::<Vec<_>>()
        };

        let blank = cx
            .debug_bounds("project-panel-blank-area")
            .expect("the empty area is drawn")
            .center();
        let none = gpui::Modifiers::default();
        cx.simulate_mouse_down(blank, gpui::MouseButton::Right, none);
        cx.simulate_mouse_up(blank, gpui::MouseButton::Right, none);
        cx.run_until_parked();
        assert_eq!(menu(cx), ["Add", "Remove All"]);
        cx.update(|window, cx| window.dispatch_action(Box::new(menu::Cancel), cx));
        cx.run_until_parked();

        let panel = workspace
            .read_with(cx, |w, cx| w.panel::<FolderPanel>(cx))
            .expect("the panel is registered");
        let inner = panel.read_with(cx, |p, _| p.inner().clone());
        let project = workspace.read_with(cx, |w, _| w.project().clone());
        for (path, expected) in [
            (&root, &["Remove from Project", "Copy Path"][..]),
            (&kept, &["Open", "Copy File Name", "Copy Path"][..]),
        ] {
            let at = project
                .read_with(cx, |p, cx| p.find_project_path(path, cx))
                .expect("listed");
            inner.update_in(cx, |inner, window, cx| {
                inner.select_path_for_test(at, cx);
                window.focus(&inner.focus_handle(cx), cx);
            });
            cx.update(|window, cx| {
                window.dispatch_action(Box::new(project_panel::OpenContextMenu), cx)
            });
            cx.run_until_parked();
            assert_eq!(menu(cx), expected, "{}", path.display());
            cx.update(|window, cx| window.dispatch_action(Box::new(menu::Cancel), cx));
            cx.run_until_parked();
        }
    }

    /// FAW-MENU-2: cmd here opens Terminal at a file's folder, Explorer here reveals a folder,
    /// a package folder (`x.app`) and a file in Finder without opening any of them, and does
    /// nothing for a path gone from disk (fb:844-910), Find in Files opens the
    /// dialog on the folder (`NPPM_LAUNCHFINDINFILESDLG`), and Remove All drops every root
    /// (fb:938-951), the folders staying on disk.
    #[gpui::test]
    async fn the_root_menus_entries_act_on_their_entry(cx: &mut gpui::TestAppContext) {
        let app_state = crate::tests::real_app_state(cx);
        let folder = tempfile::tempdir().expect("temporary folder");
        let root = folder
            .path()
            .canonicalize()
            .expect("canonical")
            .join("root");
        let kept = root.join("kept.txt");
        std::fs::create_dir_all(&root).expect("mkdir");
        std::fs::write(&kept, "kept\n").expect("write");
        let (workspace, mut cx) = open_root(cx, app_state, &root, &kept).await;
        let cx = &mut cx;
        let host = Rc::new(Recorder::default());
        cx.update(|_, cx| cx.set_global(crate::commands::run::RunHost(host.clone())));

        cx.update(|window, cx| run_extra(Extra::CmdHere, &kept, false, window, cx));
        assert_eq!(*host.terminals.borrow(), std::slice::from_ref(&root));
        cx.update(|window, cx| run_extra(Extra::ExplorerHere, &root, true, window, cx));
        // A bundle folder is shown in Finder, never opened generically, which would launch it.
        let bundle = root.join("x.app");
        std::fs::create_dir_all(bundle.join("Contents").join("MacOS")).expect("mkdir");
        std::fs::write(
            bundle.join("Contents").join("MacOS").join("x"),
            "#!/bin/sh\n",
        )
        .expect("write");
        cx.update(|window, cx| run_extra(Extra::ExplorerHere, &bundle, true, window, cx));
        let gone = root.join("gone");
        cx.update(|window, cx| run_extra(Extra::ExplorerHere, &gone, true, window, cx));
        cx.update(|window, cx| run_extra(Extra::CmdHere, &gone, true, window, cx));
        cx.update(|window, cx| run_extra(Extra::ExplorerHere, &kept, false, window, cx));
        assert_eq!(
            *host.revealed.borrow(),
            [root.clone(), bundle.clone(), kept.clone()]
        );
        assert!(host.opened.borrow().is_empty(), "no open of any kind");
        assert!(host.viewed.borrow().is_empty(), "no open of any kind");
        assert_eq!(host.terminals.borrow().len(), 1);

        // Copy File Name puts the name alone, with no line end (`str2Clipboard`, fb:922-928);
        // Open opens the file, and does nothing for one gone from disk (fb:545-557).
        cx.update(|window, cx| run_extra(Extra::CopyFileName, &kept, false, window, cx));
        let copied = cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()));
        assert_eq!(copied.as_deref(), Some("kept.txt"));
        let items =
            |cx: &mut gpui::VisualTestContext| workspace.read_with(cx, |w, cx| w.items(cx).count());
        let before = items(cx);
        cx.update(|window, cx| run_extra(Extra::Open, &gone, false, window, cx));
        cx.run_until_parked();
        assert_eq!(items(cx), before, "a path gone from disk opens nothing");
        cx.update(|window, cx| run_extra(Extra::Open, &kept, false, window, cx));
        let mut opened = None;
        for _ in 0..200 {
            cx.run_until_parked();
            opened = workspace.read_with(cx, |w, cx| {
                let editor = w.active_item_as::<editor::Editor>(cx)?;
                let buffer = editor.read(cx).buffer().read(cx).as_singleton()?;
                Some(buffer.read(cx).file()?.as_local()?.abs_path(cx))
            });
            if opened.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(opened.as_ref(), Some(&kept));

        cx.update(|window, cx| run_extra(Extra::FindInFiles, &root, true, window, cx));
        cx.run_until_parked();
        let directory = cx.update(|_, cx| {
            crate::find_window::dialog(cx).map(|dialog| dialog.read(cx).directory.clone())
        });
        assert_eq!(directory, Some(root.to_string_lossy().into_owned()));

        cx.update(|window, cx| run_extra(Extra::RemoveAll, &root, true, window, cx));
        cx.run_until_parked();
        assert!(roots(&workspace, cx).is_empty());
        assert!(kept.exists());
    }

    /// FAW-LOCATE-1: Locate Current File selects the active document's row (fb:489-496).
    #[gpui::test]
    async fn locate_current_file_selects_the_active_document(cx: &mut gpui::TestAppContext) {
        let app_state = crate::tests::real_app_state(cx);
        let folder = tempfile::tempdir().expect("temporary folder");
        let root = folder
            .path()
            .canonicalize()
            .expect("canonical")
            .join("root");
        let kept = root.join("sub").join("kept.txt");
        std::fs::create_dir_all(root.join("sub")).expect("mkdir");
        std::fs::write(&kept, "kept\n").expect("write");
        let (workspace, mut cx) = open_root(cx, app_state, &root, &kept).await;
        let cx = &mut cx;
        workspace
            .update_in(cx, |w, window, cx| {
                w.open_abs_path(kept.clone(), OpenOptions::default(), window, cx)
            })
            .await
            .expect("opened");
        cx.run_until_parked();
        let panel = workspace
            .read_with(cx, |w, cx| w.panel::<FolderPanel>(cx))
            .expect("the panel is registered");
        let inner = panel.read_with(cx, |p, _| p.inner().clone());
        let project = workspace.read_with(cx, |w, _| w.project().clone());
        let root_path = project
            .read_with(cx, |p, cx| p.find_project_path(&root, cx))
            .expect("the root");
        inner.update(cx, |inner, cx| inner.select_path_for_test(root_path, cx));
        let selected = |cx: &mut gpui::VisualTestContext| {
            inner.read_with(cx, |inner, cx| {
                let path = inner.selected_entry_project_path(cx)?;
                project.read(cx).absolute_path(&path, cx)
            })
        };
        assert_eq!(selected(cx), Some(root.clone()));
        workspace.update(cx, locate_current_file);
        cx.run_until_parked();
        assert_eq!(selected(cx), Some(kept));
    }
}
