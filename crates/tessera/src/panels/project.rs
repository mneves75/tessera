//! The Project panels 1-3 (07-panels, PRJ-PANEL-*): a `.workspace` tree (`npp_core::project`)
//! with projects, folders and files, read and written through `safe_save`. Sources:
//! `ProjectPanel.cpp` (`pp:`) at v8.9.9.

use std::path::{Path, PathBuf};

use editor::Editor;
use futures::channel::oneshot;
use gpui::{
    App, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable, MouseButton, Pixels,
    Point, PromptLevel, Subscription, Task, WeakEntity, Window, anchored, deferred, prelude::*, px,
};
use npp_core::project::{self as prj, Folder, Node};
use npp_core::search::filters::Filters;
use safe_save::FileBinding;
use ui::{ContextMenu, IconName, Label, LabelSize, h_flex, prelude::*, v_flex};
use workspace::{
    OpenOptions, Workspace,
    dock::{DockPosition, Panel, PanelEvent},
};

gpui::actions!(
    tessera,
    [
        ToggleProjectPanel1,
        ToggleProjectPanel2,
        ToggleProjectPanel3,
        SwitchToProjectPanel1,
        SwitchToProjectPanel2,
        SwitchToProjectPanel3
    ]
);

pub fn register(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    add::<1>(workspace, window, cx);
    add::<2>(workspace, window, cx);
    add::<3>(workspace, window, cx);
    workspace.register_action(|workspace, _: &ToggleProjectPanel1, window, cx| {
        super::toggle::<ProjectPanel<1>>(workspace, window, cx);
    });
    workspace.register_action(|workspace, _: &ToggleProjectPanel2, window, cx| {
        super::toggle::<ProjectPanel<2>>(workspace, window, cx);
    });
    workspace.register_action(|workspace, _: &ToggleProjectPanel3, window, cx| {
        super::toggle::<ProjectPanel<3>>(workspace, window, cx);
    });
    // Notepad++ offers these in its shortcut table only, not in a menu (Parameters.cpp).
    workspace.register_action(|workspace, _: &SwitchToProjectPanel1, window, cx| {
        switch_to::<1>(workspace, window, cx);
    });
    workspace.register_action(|workspace, _: &SwitchToProjectPanel2, window, cx| {
        switch_to::<2>(workspace, window, cx);
    });
    workspace.register_action(|workspace, _: &SwitchToProjectPanel3, window, cx| {
        switch_to::<3>(workspace, window, cx);
    });
}

fn add<const N: usize>(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let weak = cx.entity().downgrade();
    let panel = cx.new(|cx| ProjectPanel::<N>::new(weak, cx));
    workspace.add_panel(panel, window, cx);
}

/// `IDM_VIEW_SWITCHTO_PROJECT_PANEL_n` (NppCommands.cpp:1200-1208): shows panel `n` and gives
/// it focus.
fn switch_to<const N: usize>(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    workspace.focus_panel::<ProjectPanel<N>>(window, cx);
}

/// A node's address: `[]` is the workspace root, `[p]` project `p`, then child indices.
type At = Vec<usize>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Root,
    Project,
    Folder,
    File,
}

struct Menu {
    menu: Entity<ContextMenu>,
    position: Point<Pixels>,
    _dismissed: Subscription,
}

/// A workspace file read and parsed, not yet in the tree.
struct Loaded {
    path: PathBuf,
    projects: Vec<Folder>,
    binding: FileBinding,
}

pub struct ProjectPanel<const N: usize> {
    workspace: WeakEntity<Workspace>,
    focus: FocusHandle,
    /// The workspace file and the binding of the file last read or written there.
    file: Option<(PathBuf, FileBinding)>,
    projects: Vec<Folder>,
    dirty: bool,
    /// Counts the edits, so Open Workspace sees one made after its question.
    edits: u64,
    renaming: Option<(At, Entity<Editor>)>,
    menu: Option<Menu>,
    position: DockPosition,
    /// The folder Add Files from Directory last added (`_selDirOfFilesFromDirDlg`, pp:1388).
    added_from: Option<PathBuf>,
}

impl<const N: usize> ProjectPanel<N> {
    fn new(workspace: WeakEntity<Workspace>, cx: &mut Context<Self>) -> Self {
        Self {
            workspace,
            focus: cx.focus_handle(),
            file: None,
            projects: Vec::new(),
            dirty: false,
            edits: 0,
            renaming: None,
            menu: None,
            position: DockPosition::Left,
            added_from: None,
        }
    }

    /// The root's label: the workspace file's name, or "Workspace" for a new one (pp:374,
    /// pp:391-398).
    fn root_label(&self) -> String {
        let name = self
            .file
            .as_ref()
            .and_then(|(path, _)| path.file_name())
            .map_or("Workspace".to_owned(), |n| n.to_string_lossy().into_owned());
        if self.dirty {
            format!("{name} *")
        } else {
            name
        }
    }

    /// `openWorkSpace` (pp:341-389): reads the file through `safe_save` off the UI thread, at most
    /// `MAX_FILE_BYTES` (PRJ-FMT-7); a file that is not a workspace, or is cut short (PRJ-FMT-6),
    /// is refused. Only the workspace file is read: none of the files it names opens, wherever
    /// its paths point (PRJ-FMT-3).
    fn load_workspace(path: PathBuf, cx: &mut Context<Self>) -> Task<Option<Loaded>> {
        cx.background_spawn(async move {
            let (bytes, binding) =
                safe_save::read_bound_at_most(&path, prj::MAX_FILE_BYTES).ok()?;
            let text = String::from_utf8_lossy(&bytes);
            let projects = prj::parse(&text, &path.to_string_lossy())?;
            Some(Loaded {
                path,
                projects,
                binding,
            })
        })
    }

    /// The workspace file the tree was last read from or written to.
    #[cfg(test)]
    pub(crate) fn workspace_file(&self) -> Option<PathBuf> {
        self.file.as_ref().map(|(path, _)| path.clone())
    }

    /// `enumWorkSpaceFiles` (pp:500-531): every file of the tree, project after project in tree
    /// order, whose name (its label) passes `filters` (`matchInList`).
    pub(crate) fn files_matching(&self, filters: &Filters) -> Vec<PathBuf> {
        fn walk(nodes: &[Node], filters: &Filters, files: &mut Vec<PathBuf>) {
            for node in nodes {
                match node {
                    Node::File(path) if filters.matches_file(prj::label(path)) => {
                        files.push(PathBuf::from(path));
                    }
                    Node::File(_) => {}
                    Node::Folder(folder) => walk(&folder.children, filters, files),
                }
            }
        }
        let mut files = Vec::new();
        for project in &self.projects {
            walk(&project.children, filters, &mut files);
        }
        files
    }

    /// The workspace menu's Find in Projects... (`IDM_PROJECT_FINDINPROJECTSWS`, pp:1159-1163):
    /// the Find window on its Find in Projects tab with this panel alone checked.
    fn find_in_projects(&mut self, _: At, window: &mut Window, cx: &mut Context<Self>) {
        let editor = self
            .workspace
            .upgrade()
            .and_then(|workspace| workspace.read(cx).active_item_as::<Editor>(cx));
        crate::find_window::open_in_projects(N, editor, window, cx);
    }

    /// Replaces the tree with a loaded workspace, dropping any unsaved edit: the caller has asked.
    fn replace(&mut self, loaded: Loaded, cx: &mut Context<Self>) {
        self.projects = loaded.projects;
        self.file = Some((loaded.path, loaded.binding));
        self.dirty = false;
        cx.notify();
    }

    /// `writeWorkSpace` (pp:416-468) to `path` through Tessera's file door (`crate::fs::FilesDoor`,
    /// ADR 0018), bound to the file last read or written there, or to what is at a new path now.
    /// Refused while a document shows or loads the file.
    pub(crate) fn save_to(&mut self, path: &Path, cx: &mut Context<Self>) -> anyhow::Result<()> {
        let binding = match &self.file {
            Some((known, binding)) if known == path => binding.clone(),
            _ => FileBinding::destination(path)?,
        };
        let text = prj::write(&self.projects, &path.to_string_lossy()).ok_or_else(|| {
            anyhow::anyhow!("the tree is nested deeper than {} levels", prj::MAX_DEPTH)
        })?;
        let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
            anyhow::bail!("{} names no file", path.display());
        };
        let door = crate::fs::files_door(cx)?;
        let folder = safe_save::Folder::open(parent)?;
        let Some(written) = door.write(&folder, name, text.as_bytes(), &binding)? else {
            anyhow::bail!("{} is open in Tessera", path.display());
        };
        self.file = Some((path.to_path_buf(), written));
        self.dirty = false;
        cx.notify();
        Ok(())
    }

    fn folder_mut(&mut self, at: &[usize]) -> Option<&mut Folder> {
        let (first, rest) = at.split_first()?;
        let mut folder = self.projects.get_mut(*first)?;
        for ix in rest {
            match folder.children.get_mut(*ix)? {
                Node::Folder(inner) => folder = inner,
                Node::File(_) => return None,
            }
        }
        Some(folder)
    }

    fn node(&self, at: &[usize]) -> Option<&Node> {
        let (first, rest) = at.split_first()?;
        let (last, path) = rest.split_last()?;
        let mut folder = self.projects.get(*first)?;
        for ix in path {
            match folder.children.get(*ix)? {
                Node::Folder(inner) => folder = inner,
                Node::File(_) => return None,
            }
        }
        folder.children.get(*last)
    }

    fn touch(&mut self, cx: &mut Context<Self>) {
        self.dirty = true;
        self.edits += 1;
        cx.notify();
    }

    /// `IDM_PROJECT_NEWPROJECT` (pp:1006-1018): a project named "Project Name" at the end.
    pub(crate) fn new_project(&mut self, cx: &mut Context<Self>) {
        self.projects.push(Folder {
            name: "Project Name".to_owned(),
            children: Vec::new(),
        });
        self.touch(cx);
    }

    /// `IDM_PROJECT_NEWFOLDER` (pp:1053-1059, `addFolder`): a folder named "Folder Name" at the
    /// end of a project or folder.
    pub(crate) fn new_folder(&mut self, at: &[usize], cx: &mut Context<Self>) {
        // The new folder sits at level `at.len() + 2`; it must leave room for its files (PRJ-FMT-5).
        if at.len() + 2 >= prj::MAX_DEPTH {
            return;
        }
        if let Some(folder) = self.folder_mut(at) {
            folder.children.push(Node::Folder(Folder {
                name: "Folder Name".to_owned(),
                children: Vec::new(),
            }));
            self.touch(cx);
        }
    }

    /// `addFiles` (pp:1288-1309): the chosen files at the end, in the order chosen.
    pub(crate) fn add_files(&mut self, at: &[usize], files: Vec<PathBuf>, cx: &mut Context<Self>) {
        if files.is_empty() {
            return;
        }
        if let Some(folder) = self.folder_mut(at) {
            folder.children.extend(
                files
                    .into_iter()
                    .map(|path| Node::File(path.to_string_lossy().into_owned())),
            );
            self.touch(cx);
        }
    }

    /// `addFilesFromDirectory` (pp:1368-1393): the folder's tree at the end.
    pub(crate) fn add_directory(&mut self, at: &[usize], dir: &Path, cx: &mut Context<Self>) {
        // Folder levels left under the cap, keeping one for the deepest folder's files.
        let nodes = prj::folder_nodes(dir, prj::MAX_DEPTH.saturating_sub(at.len() + 2));
        if let Some(folder) = self.folder_mut(at) {
            folder.children.extend(nodes);
            self.touch(cx);
        }
    }

    /// The end of a label edit (`TVN_ENDLABELEDIT`, pp:723-760): a project or folder takes the
    /// new name; an empty name is refused.
    pub(crate) fn rename(&mut self, at: &[usize], name: &str, cx: &mut Context<Self>) {
        if name.is_empty() {
            return;
        }
        if let Some(folder) = self.folder_mut(at)
            && folder.name != name
        {
            folder.name = name.to_owned();
            self.touch(cx);
        }
    }

    /// Removes the node at `at`, without asking (the panel asks first, `confirm_remove`).
    pub(crate) fn remove(&mut self, at: &[usize], cx: &mut Context<Self>) {
        let Some((last, parent)) = at.split_last() else {
            return;
        };
        let removed = if parent.is_empty() {
            (*last < self.projects.len())
                .then(|| self.projects.remove(*last))
                .is_some()
        } else {
            self.folder_mut(parent)
                .filter(|folder| *last < folder.children.len())
                .map(|folder| folder.children.remove(*last))
                .is_some()
        };
        if removed {
            self.touch(cx);
        }
    }

    /// `IDM_PROJECT_DELETEFOLDER` and `IDM_PROJECT_DELETEFILE` (pp:1165-1205): a file always
    /// asks, a project or folder asks when it has content.
    fn confirm_remove(&mut self, at: At, window: &mut Window, cx: &mut Context<Self>) {
        // `ProjectPanelRemoveFileFromProject` and `…RemoveFolderFromProject` (pp:1172, pp:1199).
        const FOLDER: (&str, &str, &str) = (
            "ProjectPanelRemoveFolderFromProject",
            "Remove folder from project",
            "All the sub-items will be removed.\nAre you sure you want to remove this folder from the project?",
        );
        let question = match self.node(&at) {
            Some(Node::File(_)) => Some((
                "ProjectPanelRemoveFileFromProject",
                "Remove file from project",
                "Are you sure you want to remove this file from the project?",
            )),
            Some(Node::Folder(folder)) if !folder.children.is_empty() => Some(FOLDER),
            None if at.len() == 1
                && self
                    .projects
                    .get(at[0])
                    .is_some_and(|p| !p.children.is_empty()) =>
            {
                Some(FOLDER)
            }
            _ => None,
        };
        let Some((key, title, text)) = question else {
            self.remove(&at, cx);
            return;
        };
        let (title, text) = crate::localization::message(cx, key, title, text, 0, None);
        let answer = window.prompt(
            PromptLevel::Warning,
            &title,
            Some(&text),
            &["Yes", "No"],
            cx,
        );
        cx.spawn_in(window, async move |panel, cx| {
            if answer.await == Ok(0) {
                panel.update(cx, |panel, cx| panel.remove(&at, cx)).ok();
            }
        })
        .detach();
    }

    fn start_rename(&mut self, at: At, window: &mut Window, cx: &mut Context<Self>) {
        let name = self
            .folder_mut(&at)
            .map(|f| f.name.clone())
            .unwrap_or_default();
        let editor = cx.new(|cx| {
            let mut editor = Editor::single_line(window, cx);
            editor.set_text(name, window, cx);
            editor.select_all(&editor::actions::SelectAll, window, cx);
            editor
        });
        window.focus(&editor.focus_handle(cx), cx);
        self.renaming = Some((at, editor));
        cx.notify();
    }

    fn finish_rename(&mut self, cx: &mut Context<Self>) {
        if let Some((at, editor)) = self.renaming.take() {
            let name = editor.read(cx).text(cx);
            self.rename(&at, &name, cx);
        }
        cx.notify();
    }

    /// `saveWorkspaceRequest`'s question (pp:935-962).
    fn ask_to_save(&self, window: &mut Window, cx: &mut App) -> oneshot::Receiver<usize> {
        let (title, text) = crate::localization::message(
            cx,
            "ProjectPanelOpenDoSaveDirtyWsOrNot",
            "Open Workspace",
            "The current workspace was modified. Do you want to save the current project?",
            0,
            None,
        );
        window.prompt(
            PromptLevel::Info,
            &title,
            Some(&text),
            &["Yes", "No", "Cancel"],
            cx,
        )
    }

    /// `IDM_PROJECT_OPENWS` (pp:1092-1114): with unsaved edits, `saveWorkspaceRequest`
    /// (pp:935-962) asks first: Yes saves (stopping if the save fails or is cancelled), No goes
    /// on, Cancel stops before the file dialog. Then the chosen file replaces the tree, unless
    /// the tree was edited after the question (during the dialog or the load): then the question
    /// is asked again, and the tree is replaced only once those edits are saved or answered No.
    fn prompt_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open(None, window, cx);
    }

    /// Open Workspace with the file chosen in the file dialog, or `chosen` with no dialog: a file
    /// of `workspaceExt` opened as a document (`doOpen`'s `isFileWorkspace`, NppIO.cpp:338-345).
    pub(crate) fn open(
        &mut self,
        chosen: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut asked_at = self.edits;
        let question = self.dirty.then(|| self.ask_to_save(window, cx));
        let workspace = self.workspace.clone();
        cx.spawn_in(window, async move |panel, cx| {
            if let Some(question) = question
                && !Self::settle(question, &panel, cx).await
            {
                return;
            }
            let path = match chosen {
                Some(path) => path,
                None => {
                    // Open Workspace starts in the open and save folder (FILE-DIR-1, pp:1097-1099).
                    let Ok(paths) = cx.update(|_, cx| {
                        let options = gpui::PathPromptOptions {
                            files: true,
                            directories: false,
                            multiple: false,
                            prompt: None,
                        };
                        crate::commands::file::open_panel_in(workspace, None, options, cx)
                    }) else {
                        return;
                    };
                    let Some(path) = paths
                        .await
                        .ok()
                        .and_then(Result::ok)
                        .flatten()
                        .and_then(|p| p.into_iter().next())
                    else {
                        return;
                    };
                    path
                }
            };
            let Ok(loading) = panel.update(cx, |_, cx| Self::load_workspace(path.clone(), cx))
            else {
                return;
            };
            let Some(loaded) = loading.await else {
                panel
                    .update_in(cx, |_, window, cx| {
                        // `ProjectPanelOpenFailed` (pp:1105-1110), with the file named.
                        let (title, text) = crate::localization::message(
                            cx,
                            "ProjectPanelOpenFailed",
                            "Open Workspace",
                            "The workspace could not be opened.\nIt seems the file to open is not a valid project file.",
                            0,
                            None,
                        );
                        let detail = format!("{text}\n\n{}", path.display());
                        drop(window.prompt(
                            PromptLevel::Warning,
                            &title,
                            Some(&detail),
                            &["OK"],
                            cx,
                        ));
                    })
                    .ok();
                return;
            };
            let mut loaded = Some(loaded);
            loop {
                let Ok(question) = panel.update_in(cx, |panel, window, cx| {
                    if !panel.dirty || panel.edits == asked_at {
                        if let Some(loaded) = loaded.take() {
                            panel.replace(loaded, cx);
                        }
                        return None;
                    }
                    asked_at = panel.edits;
                    Some(panel.ask_to_save(window, cx))
                }) else {
                    return;
                };
                let Some(question) = question else {
                    return;
                };
                if !Self::settle(question, &panel, cx).await {
                    return;
                }
            }
        })
        .detach();
    }

    /// Acts on the answer to `ask_to_save`: Yes saves, No goes on, Cancel stops. Resolves to
    /// whether the caller goes on.
    async fn settle(
        question: oneshot::Receiver<usize>,
        panel: &WeakEntity<Self>,
        cx: &mut gpui::AsyncWindowContext,
    ) -> bool {
        match question.await {
            Ok(0) => {
                let Ok(saving) =
                    panel.update_in(cx, |panel, window, cx| panel.save(false, window, cx))
                else {
                    return false;
                };
                saving.await
            }
            Ok(1) => true,
            _ => false,
        }
    }

    fn prompt_save(&mut self, save_as: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.save(save_as, window, cx).detach();
    }

    /// `saveWorkSpace` (pp:400-414): to its file, or through Save As for a new workspace; a
    /// failed write is reported. Resolves to whether the workspace was saved.
    fn save(&mut self, save_as: bool, window: &mut Window, cx: &mut Context<Self>) -> Task<bool> {
        if !save_as && let Some((path, _)) = self.file.clone() {
            let saved = self.save_to(&path, cx);
            if let Err(error) = &saved {
                self.report(error, window, cx);
            }
            return Task::ready(saved.is_ok());
        }
        // The workspace file's folder (`setFolder`, pp:1255), else the open and save folder
        // (FILE-DIR-1, `CustomFileDialog.cpp:744-748`).
        let directory = self
            .file
            .as_ref()
            .and_then(|(path, _)| path.parent().map(Path::to_path_buf))
            .filter(|folder| folder.is_dir())
            .or_else(|| {
                self.workspace
                    .read_with(cx, crate::commands::file::starting_folder)
                    .ok()
            })
            .unwrap_or_default();
        let chosen = cx.prompt_for_new_path(&directory, Some("Workspace.workspace"));
        cx.spawn_in(window, async move |panel, cx| {
            let Some(path) = chosen.await.ok().and_then(Result::ok).flatten() else {
                return false;
            };
            cx.update(|_, cx| crate::commands::file::remember_folder(&path, cx))
                .ok();
            panel
                .update_in(cx, |panel, window, cx| {
                    let saved = panel.save_to(&path, cx);
                    if let Err(error) = &saved {
                        panel.report(error, window, cx);
                    }
                    saved.is_ok()
                })
                .unwrap_or(false)
        })
    }

    /// `ProjectPanelSaveError` (pp:448-462): a failed write says so, titled with the workspace
    /// file's name or the panel's; the workspace is not saved.
    fn report(&self, error: &anyhow::Error, window: &mut Window, cx: &mut Context<Self>) {
        let name = self
            .file
            .as_ref()
            .and_then(|(path, _)| path.file_name())
            .map_or_else(
                || format!("Project Panel {N}"),
                |name| name.to_string_lossy().into_owned(),
            );
        let (title, text) = crate::localization::message(
            cx,
            "ProjectPanelSaveError",
            "$STR_REPLACE$",
            "An error occurred while writing your workspace file.\nYour workspace has not been saved.",
            0,
            Some(&name),
        );
        let detail = format!("{text}\n\n{error}");
        drop(window.prompt(PromptLevel::Critical, &title, Some(&detail), &["OK"], cx));
    }

    fn prompt_files(
        &mut self,
        at: At,
        directories: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Add Files starts in the open and save folder (FILE-DIR-1, pp:1290-1293); Add Files from
        // Directory in the folder it last added, else the workspace file's (pp:1370-1388).
        let initial = directories
            .then(|| {
                self.added_from.clone().or_else(|| {
                    let (path, _) = self.file.as_ref()?;
                    path.parent().map(Path::to_path_buf)
                })
            })
            .flatten();
        let options = gpui::PathPromptOptions {
            files: !directories,
            directories,
            multiple: !directories,
            prompt: None,
        };
        let paths =
            crate::commands::file::open_panel_in(self.workspace.clone(), initial, options, cx);
        cx.spawn_in(window, async move |panel, cx| {
            let Some(paths) = paths.await.ok().and_then(Result::ok).flatten() else {
                return;
            };
            panel
                .update(cx, |panel, cx| {
                    if directories {
                        if let Some(dir) = paths.first() {
                            panel.add_directory(&at, dir, cx);
                            panel.added_from = Some(dir.clone());
                        }
                    } else {
                        panel.add_files(&at, paths, cx);
                    }
                })
                .ok();
        })
        .detach();
    }

    /// `openSelectFile` (pp:627-653): a double-clicked file opens.
    fn open_file(&self, path: &str, window: &mut Window, cx: &mut App) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let path = PathBuf::from(path);
        workspace.update(cx, |workspace, cx| {
            workspace
                .open_abs_path(path, OpenOptions::default(), window, cx)
                .detach_and_log_err(cx);
        });
    }

    /// The context menus (`initMenus`, pp:256-331), the entries Tessera performs.
    fn deploy_menu(
        &mut self,
        at: At,
        kind: Kind,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let panel = cx.entity().downgrade();
        let menu = ContextMenu::build(window, cx, move |menu, _, _| {
            let entry =
                |menu: ContextMenu,
                 label: &'static str,
                 run: fn(&mut Self, At, &mut Window, &mut Context<Self>)| {
                    let panel = panel.clone();
                    let at = at.clone();
                    menu.entry(label, None, move |window, cx| {
                        panel
                            .update(cx, |panel, cx| run(panel, at.clone(), window, cx))
                            .ok();
                    })
                };
            match kind {
                Kind::Root => {
                    let menu = entry(menu, "Open Workspace...", |p, _, w, cx| {
                        p.prompt_open(w, cx)
                    });
                    let menu = entry(menu, "New Project", |p, _, _, cx| p.new_project(cx));
                    let menu = entry(menu, "Save", |p, _, w, cx| p.prompt_save(false, w, cx));
                    let menu = entry(menu, "Save As...", |p, _, w, cx| p.prompt_save(true, w, cx));
                    entry(menu, "Find in Projects...", Self::find_in_projects)
                }
                Kind::Project | Kind::Folder => {
                    let menu = entry(menu, "Rename", |p, at, w, cx| p.start_rename(at, w, cx));
                    let menu = entry(menu, "Add Folder", |p, at, _, cx| p.new_folder(&at, cx));
                    let menu = entry(menu, "Add Files...", |p, at, w, cx| {
                        p.prompt_files(at, false, w, cx)
                    });
                    let menu = entry(menu, "Add Files from Directory...", |p, at, w, cx| {
                        p.prompt_files(at, true, w, cx)
                    });
                    entry(menu, "Remove", |p, at, w, cx| p.confirm_remove(at, w, cx))
                }
                Kind::File => entry(menu, "Remove", |p, at, w, cx| p.confirm_remove(at, w, cx)),
            }
        });
        window.focus(&menu.focus_handle(cx), cx);
        let dismissed = cx.subscribe(&menu, |panel, _, _: &DismissEvent, cx| {
            panel.menu = None;
            cx.notify();
        });
        self.menu = Some(Menu {
            menu,
            position,
            _dismissed: dismissed,
        });
        cx.notify();
    }

    /// The rows in tree order: (address, kind, label, depth).
    fn rows(&self) -> Vec<(At, Kind, String, usize)> {
        fn walk(children: &[Node], at: &mut At, out: &mut Vec<(At, Kind, String, usize)>) {
            for (ix, node) in children.iter().enumerate() {
                at.push(ix);
                match node {
                    Node::Folder(folder) => {
                        out.push((at.clone(), Kind::Folder, folder.name.clone(), at.len()));
                        walk(&folder.children, at, out);
                    }
                    Node::File(path) => out.push((
                        at.clone(),
                        Kind::File,
                        prj::label(path).to_owned(),
                        at.len(),
                    )),
                }
                at.pop();
            }
        }
        let mut out = vec![(Vec::new(), Kind::Root, self.root_label(), 0)];
        for (ix, project) in self.projects.iter().enumerate() {
            let mut at = vec![ix];
            out.push((at.clone(), Kind::Project, project.name.clone(), 1));
            walk(&project.children, &mut at, &mut out);
        }
        out
    }
}

impl<const N: usize> EventEmitter<PanelEvent> for ProjectPanel<N> {}

impl<const N: usize> Focusable for ProjectPanel<N> {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl<const N: usize> Render for ProjectPanel<N> {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.rows();
        let renaming = self.renaming.clone();
        v_flex()
            .key_context("ProjectPanel")
            .track_focus(&self.focus)
            .size_full()
            .p_2()
            .on_action(cx.listener(|panel, _: &menu::Confirm, _, cx| panel.finish_rename(cx)))
            .on_action(cx.listener(|panel, _: &menu::Cancel, _, cx| {
                panel.renaming = None;
                cx.notify();
            }))
            .child(
                v_flex()
                    .id("prj-tree")
                    .flex_1()
                    .overflow_y_scroll()
                    .children(rows.into_iter().enumerate().map(
                        |(ix, (at, kind, label, depth))| {
                            let editing = renaming
                                .as_ref()
                                .filter(|(target, _)| *target == at)
                                .map(|(_, editor)| editor.clone());
                            let file = match (kind, self.node(&at)) {
                                (Kind::File, Some(Node::File(path))) => Some(path.clone()),
                                _ => None,
                            };
                            let menu_at = at.clone();
                            h_flex()
                                .id(("prj-row", ix))
                                .pl(px(12. * depth as f32))
                                .map(|row| match editing {
                                    Some(editor) => row.child(div().flex_1().child(editor)),
                                    None => {
                                        row.child(Label::new(label).size(LabelSize::Small).color(
                                            if kind == Kind::Root {
                                                Color::Muted
                                            } else {
                                                Color::Default
                                            },
                                        ))
                                    }
                                })
                                .on_click(cx.listener(
                                    move |panel, event: &gpui::ClickEvent, window, cx| {
                                        if event.click_count() >= 2
                                            && let Some(path) = &file
                                        {
                                            panel.open_file(path, window, cx);
                                        }
                                    },
                                ))
                                .on_mouse_down(
                                    MouseButton::Right,
                                    cx.listener(
                                        move |panel, event: &gpui::MouseDownEvent, window, cx| {
                                            panel.deploy_menu(
                                                menu_at.clone(),
                                                kind,
                                                event.position,
                                                window,
                                                cx,
                                            );
                                        },
                                    ),
                                )
                        },
                    )),
            )
            .children(self.menu.as_ref().map(|menu| {
                deferred(anchored().position(menu.position).child(menu.menu.clone()))
                    .with_priority(3)
            }))
    }
}

impl<const N: usize> Panel for ProjectPanel<N> {
    fn persistent_name() -> &'static str {
        ["ProjectPanel1", "ProjectPanel2", "ProjectPanel3"][N - 1]
    }

    fn panel_key() -> &'static str {
        Self::persistent_name()
    }

    fn position(&self, _window: &Window, _cx: &App) -> DockPosition {
        self.position
    }

    fn position_is_valid(&self, position: DockPosition) -> bool {
        matches!(position, DockPosition::Left | DockPosition::Right)
    }

    fn set_position(
        &mut self,
        position: DockPosition,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.position = position;
        cx.notify();
    }

    fn default_size(&self, _window: &Window, _cx: &App) -> gpui::Pixels {
        px(260.)
    }

    fn icon(&self, _window: &Window, _cx: &App) -> Option<IconName> {
        Some(IconName::Folder)
    }

    fn icon_tooltip(&self, _window: &Window, _cx: &App) -> Option<&'static str> {
        Some(["Project Panel 1", "Project Panel 2", "Project Panel 3"][N - 1])
    }

    fn toggle_action(&self) -> Box<dyn gpui::Action> {
        match N {
            1 => Box::new(ToggleProjectPanel1),
            2 => Box::new(ToggleProjectPanel2),
            _ => Box::new(ToggleProjectPanel3),
        }
    }

    fn activation_priority(&self) -> u32 {
        10 + N as u32
    }
}

/// Which Project panels are shown, as their View menu items are checked.
pub(crate) fn projects_shown(workspace: &Workspace, cx: &gpui::App) -> [bool; 3] {
    [
        super::is_shown::<ProjectPanel<1>>(workspace, cx),
        super::is_shown::<ProjectPanel<2>>(workspace, cx),
        super::is_shown::<ProjectPanel<3>>(workspace, cx),
    ]
}

/// `createFilelistForProjects` (`Notepad_plus.cpp:2023-2045`): the files of each `checked` panel
/// that is shown, panel 1 first (a file in two panels is searched twice, as there); None when no checked panel is shown.
pub(crate) fn files_in_projects(
    workspace: &Workspace,
    checked: [bool; 3],
    filters: &Filters,
    cx: &gpui::App,
) -> Option<Vec<PathBuf>> {
    let shown = projects_shown(workspace, cx);
    let on = |n: usize| checked[n] && shown[n];
    if !(0..3).any(on) {
        return None;
    }
    let mut files = Vec::new();
    if on(0) {
        files.extend(
            workspace
                .panel::<ProjectPanel<1>>(cx)?
                .read(cx)
                .files_matching(filters),
        );
    }
    if on(1) {
        files.extend(
            workspace
                .panel::<ProjectPanel<2>>(cx)?
                .read(cx)
                .files_matching(filters),
        );
    }
    if on(2) {
        files.extend(
            workspace
                .panel::<ProjectPanel<3>>(cx)?
                .read(cx)
                .files_matching(filters),
        );
    }
    Some(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Loads `path` and replaces the tree with it, as Open Workspace does once it has asked.
    fn open_workspace<const N: usize>(
        _: &mut ProjectPanel<N>,
        path: PathBuf,
        cx: &mut Context<ProjectPanel<N>>,
    ) -> Task<bool> {
        let loading = ProjectPanel::<N>::load_workspace(path, cx);
        cx.spawn(async move |panel, cx| {
            let Some(loaded) = loading.await else {
                return false;
            };
            panel
                .update(cx, |panel, cx| panel.replace(loaded, cx))
                .is_ok()
        })
    }

    fn labels<const N: usize>(
        panel: &Entity<ProjectPanel<N>>,
        cx: &mut gpui::VisualTestContext,
    ) -> Vec<String> {
        panel.read_with(cx, |p, _| {
            p.rows()
                .into_iter()
                .map(|(_, _, label, depth)| format!("{}{label}", "  ".repeat(depth)))
                .collect()
        })
    }

    /// PRJ-PANEL-1: the three panel commands are Tessera's; View > Project Panel 2 shows its panel; a
    /// workspace opens into its tree; Add Folder, Add Files, Rename and Remove (asking for a
    /// file) change it; Save writes Notepad++'s format through safe_save; a file that is not a
    /// workspace is refused and the tree stays; Switch to Project Panel 3 shows that panel.
    #[gpui::test]
    async fn a_project_panel_opens_edits_and_saves_a_workspace(cx: &mut gpui::TestAppContext) {
        let app_state = crate::tests::real_app_state(cx);
        let folder = tempfile::tempdir().expect("temporary folder");
        let dir = folder.path().canonicalize().expect("canonical");
        let ws = dir.join("site.workspace");
        std::fs::write(
            &ws,
            "<NotepadPlus>\r\n    <Project name=\"Web\">\r\n        <File name=\"a.txt\" />\r\n    </Project>\r\n</NotepadPlus>\r\n",
        )
        .expect("write");
        let bad = dir.join("bad.workspace");
        std::fs::write(&bad, "<Other />").expect("write");
        cx.update(|cx| crate::open_in_new_window(vec![], app_state, cx))
            .await
            .expect("window");
        let window = cx
            .update(|cx| cx.windows()[0].downcast::<workspace::MultiWorkspace>())
            .expect("a workspace window");
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("window");
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);

        for name in [
            "IDM_VIEW_PROJECT_PANEL_1",
            "IDM_VIEW_PROJECT_PANEL_2",
            "IDM_VIEW_PROJECT_PANEL_3",
        ] {
            let id = super::super::command(name);
            assert_eq!(
                crate::menus::coverage(id),
                crate::menus::Coverage::Tessera,
                "{name}"
            );
        }
        let id = super::super::command("IDM_VIEW_PROJECT_PANEL_2");
        cx.update(|window, cx| {
            window.dispatch_action(Box::new(crate::menus::NppCommand { id }), cx)
        });
        cx.run_until_parked();
        assert!(workspace.read_with(cx, super::super::is_shown::<ProjectPanel<2>>));
        let panel = workspace
            .read_with(cx, |w, cx| w.panel::<ProjectPanel<2>>(cx))
            .expect("registered");

        // Absolute and `..` names load as Notepad++ loads them, and opening opens none of them.
        let far = dir.join("far.workspace");
        std::fs::write(
            &far,
            "<NotepadPlus><Project name=\"Far\"><File name=\"/etc/hosts\" /><File name=\"../up.txt\" /></Project></NotepadPlus>",
        )
        .expect("write");
        let items =
            |cx: &mut gpui::VisualTestContext| workspace.read_with(cx, |w, cx| w.items(cx).count());
        let before = items(cx);
        let opening = panel.update(cx, |p, cx| open_workspace(p, far.clone(), cx));
        assert!(opening.await);
        assert_eq!(
            labels(&panel, cx),
            ["far.workspace", "  Far", "    hosts", "    up.txt"]
        );
        let up = dir.parent().expect("a parent").join("up.txt");
        assert_eq!(
            panel.read_with(cx, |p, _| p.projects[0].children.clone()),
            [
                Node::File("/etc/hosts".to_owned()),
                Node::File(up.to_string_lossy().into_owned())
            ]
        );
        cx.run_until_parked();
        assert_eq!(items(cx), before, "no file the workspace names opens");

        let opening = panel.update(cx, |p, cx| open_workspace(p, ws.clone(), cx));
        assert!(opening.await);
        assert_eq!(labels(&panel, cx), ["site.workspace", "  Web", "    a.txt"]);

        let b = dir.join("b.txt");
        panel.update(cx, |p, cx| {
            p.new_folder(&[0], cx);
            p.rename(&[0, 1], "docs", cx);
            p.add_files(&[0, 1], vec![b.clone()], cx);
            p.rename(&[0, 1], "", cx);
        });
        assert_eq!(
            labels(&panel, cx),
            [
                "site.workspace *",
                "  Web",
                "    a.txt",
                "    docs",
                "      b.txt"
            ]
        );

        // Removing a file asks first; No keeps it, Yes removes it.
        panel.update_in(cx, |p, window, cx| p.confirm_remove(vec![0, 0], window, cx));
        cx.run_until_parked();
        assert!(cx.has_pending_prompt());
        cx.simulate_prompt_answer("No");
        cx.run_until_parked();
        assert_eq!(labels(&panel, cx).len(), 5);
        panel.update_in(cx, |p, window, cx| p.confirm_remove(vec![0, 0], window, cx));
        cx.run_until_parked();
        cx.simulate_prompt_answer("Yes");
        cx.run_until_parked();
        assert_eq!(
            labels(&panel, cx),
            ["site.workspace *", "  Web", "    docs", "      b.txt"]
        );

        panel.update(cx, |p, cx| p.save_to(&ws, cx)).expect("saved");
        assert_eq!(
            std::fs::read_to_string(&ws).expect("read"),
            "<NotepadPlus>\r\n    <Project name=\"Web\">\r\n        <Folder name=\"docs\">\r\n            <File name=\"b.txt\" />\r\n        </Folder>\r\n    </Project>\r\n</NotepadPlus>\r\n"
        );
        assert_eq!(labels(&panel, cx)[0], "site.workspace");

        let opening = panel.update(cx, |p, cx| open_workspace(p, bad.clone(), cx));
        assert!(!opening.await);
        // A file past the cap is refused before it is read (PRJ-FMT-7).
        let huge = dir.join("huge.workspace");
        let file = std::fs::File::create(&huge).expect("create");
        file.set_len(prj::MAX_FILE_BYTES + 1).expect("grow");
        let opening = panel.update(cx, |p, cx| open_workspace(p, huge.clone(), cx));
        assert!(!opening.await);
        assert_eq!(labels(&panel, cx)[1], "  Web");

        cx.update(|window, cx| window.dispatch_action(Box::new(SwitchToProjectPanel3), cx));
        cx.run_until_parked();
        assert!(workspace.read_with(cx, super::super::is_shown::<ProjectPanel<3>>));
    }

    /// Save writes the workspace file through Tessera's file door (ADR 0018): while a document
    /// shows that file, the save is refused and the file stays as it was.
    #[gpui::test]
    async fn save_refuses_a_workspace_file_a_document_shows(cx: &mut gpui::TestAppContext) {
        let app_state = crate::tests::real_app_state(cx);
        let folder = tempfile::tempdir().expect("temporary folder");
        let dir = folder.path().canonicalize().expect("canonical");
        let ws = dir.join("open.workspace");
        let original = "<NotepadPlus>\r\n    <Project name=\"Web\" />\r\n</NotepadPlus>\r\n";
        std::fs::write(&ws, original).expect("write");
        cx.update(|cx| crate::open_in_new_window(vec![ws.clone()], app_state, cx))
            .await
            .expect("window");
        let window = cx
            .update(|cx| cx.windows()[0].downcast::<workspace::MultiWorkspace>())
            .expect("a workspace window");
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("window");
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        // The document loads on the real file system.
        for _ in 0..200 {
            cx.run_until_parked();
            if workspace.read_with(cx, |w, cx| w.items(cx).count()) == 1 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(workspace.read_with(cx, |w, cx| w.items(cx).count()), 1);
        let id = super::super::command("IDM_VIEW_PROJECT_PANEL_1");
        cx.update(|window, cx| {
            window.dispatch_action(Box::new(crate::menus::NppCommand { id }), cx)
        });
        cx.run_until_parked();
        let panel = workspace
            .read_with(cx, |w, cx| w.panel::<ProjectPanel<1>>(cx))
            .expect("registered");
        let opening = panel.update(cx, |p, cx| open_workspace(p, ws.clone(), cx));
        assert!(opening.await);
        panel.update(cx, |p, cx| p.new_folder(&[0], cx));

        let saved = panel.update(cx, |p, cx| p.save_to(&ws, cx));
        assert!(saved.is_err(), "a file a document shows is not written");
        assert_eq!(std::fs::read_to_string(&ws).expect("read"), original);
        assert!(
            panel.read_with(cx, |p, _| p.dirty),
            "the edits stay unsaved"
        );
    }

    /// FILE-DIR-1: Open Workspace and Add Files start in the open and save folder (pp:1097-1099,
    /// :1290-1293); Add Files from Directory in the workspace file's folder, then in the folder it
    /// last added (pp:1370-1388); Save As of a workspace with no file in the open and save folder
    /// (pp:1252-1257, `CustomFileDialog.cpp:744-748`).
    #[gpui::test]
    async fn the_project_panels_start_in_the_open_save_dir_folder(cx: &mut gpui::TestAppContext) {
        let app_state = crate::tests::real_app_state(cx);
        let folder = tempfile::tempdir().expect("temporary folder");
        let dir = folder.path().canonicalize().expect("canonical");
        let (default, kept, added) = (dir.join("default"), dir.join("kept"), dir.join("added"));
        for folder in [&default, &kept, &added] {
            std::fs::create_dir(folder).expect("mkdir");
        }
        let ws = kept.join("one.workspace");
        std::fs::write(&ws, "<NotepadPlus><Project name=\"One\" /></NotepadPlus>").expect("write");
        cx.update(|cx| crate::open_in_new_window(vec![], app_state, cx))
            .await
            .expect("window");
        let window = cx
            .update(|cx| cx.windows()[0].downcast::<workspace::MultiWorkspace>())
            .expect("a workspace window");
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("window");
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        cx.update(|_, cx| {
            let preferences = cx.global_mut::<crate::preferences::Preferences>();
            preferences.change("openSaveDir", Some("value"), "2");
            preferences.change(
                "openSaveDir",
                Some("defaultDirPath"),
                &default.to_string_lossy(),
            );
        });
        let started = |cx: &mut gpui::VisualTestContext, answer: Option<PathBuf>| {
            cx.run_until_parked();
            assert!(cx.did_prompt_for_paths());
            let folder = cx.update(|_, cx| {
                let folder = cx
                    .try_global::<crate::commands::file::PanelFolder>()
                    .map(|folder| folder.0.clone());
                if folder.is_some() {
                    cx.remove_global::<crate::commands::file::PanelFolder>();
                }
                folder
            });
            cx.simulate_path_prompt_response(move |_| answer.map(|path| vec![path]));
            cx.run_until_parked();
            folder.expect("the panel's folder")
        };
        let panel = workspace
            .read_with(cx, |w, cx| w.panel::<ProjectPanel<1>>(cx))
            .expect("registered");
        panel.update_in(cx, |p, window, cx| p.prompt_open(window, cx));
        assert_eq!(started(cx, Some(ws.clone())), default, "Open Workspace");
        assert_eq!(labels(&panel, cx), ["one.workspace", "  One"]);
        panel.update_in(cx, |p, window, cx| {
            p.prompt_files(vec![0], false, window, cx)
        });
        assert_eq!(started(cx, None), default, "Add Files");
        panel.update_in(cx, |p, window, cx| {
            p.prompt_files(vec![0], true, window, cx)
        });
        assert_eq!(
            started(cx, Some(added.clone())),
            kept,
            "Add Files from Directory"
        );
        panel.update_in(cx, |p, window, cx| {
            p.prompt_files(vec![0], true, window, cx)
        });
        assert_eq!(started(cx, None), added, "then the folder it added");

        let fresh = workspace
            .read_with(cx, |w, cx| w.panel::<ProjectPanel<2>>(cx))
            .expect("registered");
        let saving = fresh.update_in(cx, |p, window, cx| p.save(true, window, cx));
        cx.run_until_parked();
        let seen = std::rc::Rc::new(std::cell::RefCell::new(PathBuf::new()));
        let into = seen.clone();
        cx.simulate_new_path_selection(move |folder| {
            *into.borrow_mut() = folder.to_path_buf();
            None
        });
        assert!(!saving.await);
        assert_eq!(seen.take(), default, "Save As of a new workspace");
    }

    /// PRJ-PANEL-5: Open Workspace with unsaved edits asks Notepad++'s Yes/No/Cancel question
    /// first; Cancel keeps the tree and shows no file dialog, No opens the chosen file over the
    /// edits, Yes saves them first.
    #[gpui::test]
    async fn open_workspace_asks_before_replacing_unsaved_edits(cx: &mut gpui::TestAppContext) {
        let app_state = crate::tests::real_app_state(cx);
        let folder = tempfile::tempdir().expect("temporary folder");
        let dir = folder.path().canonicalize().expect("canonical");
        let ws = dir.join("one.workspace");
        std::fs::write(&ws, "<NotepadPlus><Project name=\"One\" /></NotepadPlus>").expect("write");
        let other = dir.join("two.workspace");
        std::fs::write(
            &other,
            "<NotepadPlus><Project name=\"Two\" /></NotepadPlus>",
        )
        .expect("write");
        cx.update(|cx| crate::open_in_new_window(vec![], app_state, cx))
            .await
            .expect("window");
        let window = cx
            .update(|cx| cx.windows()[0].downcast::<workspace::MultiWorkspace>())
            .expect("a workspace window");
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("window");
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        workspace.update_in(cx, |w, window, cx| {
            super::super::toggle::<ProjectPanel<1>>(w, window, cx)
        });
        cx.run_until_parked();
        let panel = workspace
            .read_with(cx, |w, cx| w.panel::<ProjectPanel<1>>(cx))
            .expect("registered");
        let opening = panel.update(cx, |p, cx| open_workspace(p, ws.clone(), cx));
        assert!(opening.await);
        panel.update(cx, |p, cx| p.new_project(cx));
        let edited = ["one.workspace *", "  One", "  Project Name"];
        assert_eq!(labels(&panel, cx), edited);

        panel.update_in(cx, |p, window, cx| p.prompt_open(window, cx));
        cx.run_until_parked();
        assert!(cx.has_pending_prompt(), "asked before the file dialog");
        assert!(!cx.did_prompt_for_paths());
        cx.simulate_prompt_answer("Cancel");
        cx.run_until_parked();
        assert!(!cx.did_prompt_for_paths(), "Cancel shows no file dialog");
        assert_eq!(labels(&panel, cx), edited);

        panel.update_in(cx, |p, window, cx| p.prompt_open(window, cx));
        cx.run_until_parked();
        cx.simulate_prompt_answer("No");
        cx.run_until_parked();
        let chosen = other.clone();
        cx.simulate_path_prompt_response(move |_| Some(vec![chosen]));
        cx.run_until_parked();
        assert_eq!(labels(&panel, cx), ["two.workspace", "  Two"]);
        assert_eq!(
            std::fs::read_to_string(&ws).expect("read"),
            "<NotepadPlus><Project name=\"One\" /></NotepadPlus>",
            "No saves nothing"
        );

        panel.update(cx, |p, cx| p.new_project(cx));
        panel.update_in(cx, |p, window, cx| p.prompt_open(window, cx));
        cx.run_until_parked();
        cx.simulate_prompt_answer("Yes");
        cx.run_until_parked();
        assert_eq!(labels(&panel, cx)[0], "two.workspace", "Yes saved first");
        assert!(
            std::fs::read_to_string(&other)
                .expect("read")
                .contains("Project Name")
        );
        assert!(cx.did_prompt_for_paths(), "then the file dialog");
        cx.simulate_path_prompt_response(|_| None);
        cx.run_until_parked();
        assert_eq!(
            labels(&panel, cx),
            ["two.workspace", "  Two", "  Project Name"]
        );
    }

    /// PRJ-PANEL-5: an edit made after the question, while the chosen file loads, is never
    /// dropped: the question is asked again, Cancel keeps the edit, and No replaces it.
    #[gpui::test]
    async fn an_edit_made_while_loading_is_asked_about(cx: &mut gpui::TestAppContext) {
        let app_state = crate::tests::real_app_state(cx);
        let folder = tempfile::tempdir().expect("temporary folder");
        let dir = folder.path().canonicalize().expect("canonical");
        let other = dir.join("two.workspace");
        std::fs::write(
            &other,
            "<NotepadPlus><Project name=\"Two\" /></NotepadPlus>",
        )
        .expect("write");
        cx.update(|cx| crate::open_in_new_window(vec![], app_state, cx))
            .await
            .expect("window");
        let window = cx
            .update(|cx| cx.windows()[0].downcast::<workspace::MultiWorkspace>())
            .expect("a workspace window");
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("window");
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        workspace.update_in(cx, |w, window, cx| {
            super::super::toggle::<ProjectPanel<1>>(w, window, cx)
        });
        cx.run_until_parked();
        let panel = workspace
            .read_with(cx, |w, cx| w.panel::<ProjectPanel<1>>(cx))
            .expect("registered");

        // A clean tree asks nothing before the file dialog; the edit lands before the load.
        panel.update_in(cx, |p, window, cx| p.prompt_open(window, cx));
        cx.run_until_parked();
        assert!(!cx.has_pending_prompt());
        let chosen = other.clone();
        cx.simulate_path_prompt_response(move |_| Some(vec![chosen]));
        panel.update(cx, |p, cx| p.new_project(cx));
        cx.run_until_parked();
        assert!(cx.has_pending_prompt(), "asked about the edit");
        cx.simulate_prompt_answer("Cancel");
        cx.run_until_parked();
        assert_eq!(labels(&panel, cx), ["Workspace *", "  Project Name"]);

        // Asked first and answered No; a second edit lands before the load: asked again.
        panel.update_in(cx, |p, window, cx| p.prompt_open(window, cx));
        cx.run_until_parked();
        cx.simulate_prompt_answer("No");
        cx.run_until_parked();
        let chosen = other.clone();
        cx.simulate_path_prompt_response(move |_| Some(vec![chosen]));
        panel.update(cx, |p, cx| p.new_project(cx));
        cx.run_until_parked();
        assert!(cx.has_pending_prompt(), "asked again");
        assert_eq!(labels(&panel, cx).len(), 3, "the edit is still there");
        cx.simulate_prompt_answer("No");
        cx.run_until_parked();
        assert_eq!(labels(&panel, cx), ["two.workspace", "  Two"]);
    }
}
