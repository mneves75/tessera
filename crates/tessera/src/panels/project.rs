//! The Project panels 1-3 (07-panels, PRJ-PANEL-*): a `.workspace` tree (`npp_core::project`)
//! with projects, folders and files, read and written through `safe_save`. Sources:
//! `ProjectPanel.cpp` (`pp:`) at v8.9.9.

use std::collections::HashSet;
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
use ui::{ContextMenu, Icon, IconName, IconSize, Label, LabelSize, h_flex, prelude::*, v_flex};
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
        toggle::<1>(workspace, window, cx);
    });
    workspace.register_action(|workspace, _: &ToggleProjectPanel2, window, cx| {
        toggle::<2>(workspace, window, cx);
    });
    workspace.register_action(|workspace, _: &ToggleProjectPanel3, window, cx| {
        toggle::<3>(workspace, window, cx);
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

/// View > Project > Project Panel n (`NppCommands.cpp:1168-1198`): shows the panel through
/// `launchProjectPanel` ([`relaunch`]), or hides it once `checkIfNeedSave` lets it (Yes saved or
/// No; Cancel keeps it shown).
pub(crate) fn toggle<const N: usize>(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    if !super::is_shown::<ProjectPanel<N>>(workspace, cx) {
        relaunch::<N>(workspace, window, cx);
        workspace.open_panel::<ProjectPanel<N>>(window, cx);
        return;
    }
    let Some(panel) = workspace.panel::<ProjectPanel<N>>(cx) else {
        return;
    };
    let asking = panel.update(cx, |panel, cx| panel.check_if_need_save(window, cx));
    cx.spawn_in(window, async move |workspace, cx| {
        if asking.await {
            workspace
                .update_in(cx, |workspace, window, cx| {
                    workspace.close_panel::<ProjectPanel<N>>(window, cx)
                })
                .ok();
        }
    })
    .detach();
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

/// `IDM_VIEW_SWITCHTO_PROJECT_PANEL_n` (NppCommands.cpp:1200-1208): `launchProjectPanel`
/// ([`relaunch`]), shown or not, then panel `n` takes focus.
fn switch_to<const N: usize>(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    relaunch::<N>(workspace, window, cx);
    workspace.focus_panel::<ProjectPanel<N>>(window, cx);
}

/// `launchProjectPanel` (`Notepad_plus.cpp:7865-7912`): a panel launched before in this run
/// reopens config.xml's workspace file ([`ProjectPanel::reopen`]); the first launch is the
/// dock's, as the panel shows ([`ProjectPanel::launch`]).
fn relaunch<const N: usize>(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    if let Some(panel) = workspace.panel::<ProjectPanel<N>>(cx)
        && panel.read(cx).launched
    {
        panel.update(cx, |panel, cx| panel.reopen(window, cx));
    }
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

/// A key the tree takes (PRJ-KEY-1).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum TreeKey {
    Previous,
    Next,
    MoveUp,
    MoveDown,
    Enter,
    Remove,
    Rename,
}

/// The tree's keys (PRJ-KEY-1): Notepad++'s `TVN_KEYDOWN` keys (pp:747-787), with Command for
/// its Ctrl, and the tree view's own Up and Down. The keymap loads them after the menu keys, in
/// the panels' context, so they win while a panel has the focus, as Notepad++ hands a docked
/// panel its key before the accelerator table sees it (`IsDialogMessage` in
/// `Notepad_plus_Window::isDlgsMsg`, `Notepad_plus_Window.cpp:456-473`, before
/// `TranslateAccelerator`, `winmain.cpp:990-992`); F2 there is Next Bookmark's.
pub(crate) fn key_bindings() -> Vec<gpui::KeyBinding> {
    const CONTEXT: Option<&str> = Some("ProjectPanels");
    vec![
        gpui::KeyBinding::new("up", project_tree::SelectPrevious, CONTEXT),
        gpui::KeyBinding::new("down", project_tree::SelectNext, CONTEXT),
        gpui::KeyBinding::new("cmd-up", project_tree::MoveUp, CONTEXT),
        gpui::KeyBinding::new("cmd-down", project_tree::MoveDown, CONTEXT),
        gpui::KeyBinding::new("enter", project_tree::Enter, CONTEXT),
        gpui::KeyBinding::new("delete", project_tree::Remove, CONTEXT),
        gpui::KeyBinding::new("backspace", project_tree::Remove, CONTEXT),
        gpui::KeyBinding::new("f2", project_tree::Rename, CONTEXT),
    ]
}

mod project_tree {
    gpui::actions!(
        project_tree,
        [
            SelectPrevious,
            SelectNext,
            MoveUp,
            MoveDown,
            Enter,
            Remove,
            Rename
        ]
    );
}

/// What a label edit applies to when it ends (`TVN_ENDLABELEDIT`, pp:681-724).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Edit {
    /// A project's or folder's name.
    Name,
    /// A file's label, the name at the end of its path (F2).
    Label,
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
    /// The files the tree names that are not on disk (`INDEX_LEAF_INVALID`, pp:604).
    missing: HashSet<String>,
}

/// The files of `nodes` that are not files on disk (`doesFileExist`).
fn missing_files(nodes: &[Node], missing: &mut HashSet<String>) {
    for node in nodes {
        match node {
            Node::File(path) if !Path::new(path).is_file() => {
                missing.insert(path.clone());
            }
            Node::File(_) => {}
            Node::Folder(folder) => missing_files(&folder.children, missing),
        }
    }
}

/// A drag of a tree node (`TVN_BEGINDRAG`, pp:809-813), by its address.
#[derive(Clone)]
struct DraggedNode(At);

/// What a drag shows under the pointer: the node's label.
struct DragLabel(String);

impl Render for DragLabel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().child(Label::new(self.0.clone()).size(LabelSize::Small))
    }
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
    /// What the label edit applies to.
    edit: Edit,
    /// The tree's selection (`TreeView::getSelection`), which the keys act on.
    selected: Option<At>,
    /// Files shown with the invalid-file icon (`INDEX_LEAF_INVALID`).
    missing: HashSet<String>,
    /// The root's fold (`TVIS_EXPANDED`); projects and folders keep theirs in the tree.
    root_expanded: bool,
    menu: Option<Menu>,
    position: DockPosition,
    /// The folder Add Files from Directory last added (`_selDirOfFilesFromDirDlg`, pp:1388).
    added_from: Option<PathBuf>,
    /// Whether the panel was launched in this run (`launchProjectPanel` created it), so it took
    /// config.xml's workspace file (PRJ-CONFIG-1).
    launched: bool,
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
            edit: Edit::Name,
            selected: None,
            missing: HashSet::new(),
            root_expanded: true,
            menu: None,
            position: DockPosition::Left,
            added_from: None,
            launched: false,
        }
    }

    /// `launchProjectPanel`'s first launch (`Notepad_plus.cpp:7865-7873`) and the panel's
    /// `WM_INITDIALOG` (pp:113-115): the panel opens the workspace file config.xml's
    /// `<ProjectPanels>` names for it. A file that does not load leaves the new workspace, with no
    /// file and no message (`openWorkSpace` fails into `newWorkSpace`, pp:341-356, :391-398).
    /// The read is Open Workspace's, bound and off the UI thread; an edit made meanwhile keeps
    /// the tree.
    fn launch(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.launched, true) {
            return;
        }
        let Some(path) = cx
            .try_global::<crate::preferences::Preferences>()
            .map(|preferences| preferences.config.workspace_files[N - 1].clone())
            .filter(|path| !path.is_empty())
        else {
            return;
        };
        let edits = self.edits;
        let loading = Self::load_workspace(PathBuf::from(path), cx);
        cx.spawn(async move |panel, cx| {
            let Some(loaded) = loading.await else {
                return;
            };
            panel
                .update(cx, |panel, cx| {
                    if panel.edits == edits && panel.file.is_none() {
                        panel.replace(loaded, cx);
                    }
                })
                .ok();
        })
        .detach();
    }

    /// `launchProjectPanel`'s `else` (`Notepad_plus.cpp:7904-7907`): a panel launched before
    /// runs `openWorkSpace(getWorkSpaceFilePath(panelID))` (pp:341-389, `force` off) on
    /// config.xml's file for it (PRJ-CONFIG-4). A tree with that file stays as it is; a tree with
    /// another file asks `saveWorkspaceRequest`'s question about unsaved edits first (pp:935-962;
    /// Yes saves, No goes on, Cancel keeps the tree); a new workspace is not asked about, as the
    /// hide already asked `checkIfNeedSave`. A file that is not there or does not load keeps the
    /// tree (pp:355-369). The read is Open Workspace's; an edit made meanwhile keeps the tree.
    fn reopen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let path = cx
            .try_global::<crate::preferences::Preferences>()
            .map(|preferences| PathBuf::from(&preferences.config.workspace_files[N - 1]))
            .unwrap_or_default();
        let question = match &self.file {
            Some((known, _)) if *known == path => return,
            Some(_) => self.dirty.then(|| self.ask_to_save(window, cx)),
            None => None,
        };
        let workspace_file = path;
        cx.spawn_in(window, async move |panel, cx| {
            if let Some(question) = question
                && !Self::settle(question, &panel, cx).await
            {
                return;
            }
            if workspace_file.as_os_str().is_empty() {
                return;
            }
            let Ok((edits, loading)) = panel.update(cx, |panel, cx| {
                (panel.edits, Self::load_workspace(workspace_file, cx))
            }) else {
                return;
            };
            let Some(loaded) = loading.await else {
                return;
            };
            panel
                .update(cx, |panel, cx| {
                    if panel.edits == edits {
                        panel.replace(loaded, cx);
                    }
                })
                .ok();
        })
        .detach();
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
            let mut missing = HashSet::new();
            for project in &projects {
                missing_files(&project.children, &mut missing);
            }
            Some(Loaded {
                path,
                projects,
                binding,
                missing,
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
        self.missing = loaded.missing;
        // `openWorkSpace` expands the root only (pp:386).
        self.root_expanded = true;
        self.selected = None;
        self.dirty = false;
        cx.notify();
    }

    /// `writeWorkSpace` (pp:416-468) to `path` through Tessera's file door (`crate::fs::FilesDoor`,
    /// ADR 0018), bound to the file last read or written there, or to what is at a new path now.
    /// Refused while a document shows or loads the file.
    pub(crate) fn save_to(&mut self, path: &Path, cx: &mut Context<Self>) -> anyhow::Result<()> {
        let written = self.write_to(path, cx)?;
        self.file = Some((path.to_path_buf(), written));
        self.dirty = false;
        cx.notify();
        Ok(())
    }

    /// Save a Copy As (`saveWorkSpaceAs(true)`, pp:1250-1270): the tree written to `path`, its
    /// file paths made relative to the copy's folder by `getRelativePath`, through the same door; the panel keeps its
    /// file and its unsaved mark. A copy over the panel's own file is a save.
    pub(crate) fn save_copy_to(
        &mut self,
        path: &Path,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        if self.file.as_ref().is_some_and(|(known, _)| known == path) {
            return self.save_to(path, cx);
        }
        self.write_to(path, cx).map(|_| ())
    }

    /// `writeWorkSpace`'s write: the tree to `path` through Tessera's file door.
    fn write_to(&self, path: &Path, cx: &mut Context<Self>) -> anyhow::Result<FileBinding> {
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
        Ok(written)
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
            expanded: false,
        });
        // pp:1013-1014: the root opens to show it.
        self.root_expanded = true;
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
                expanded: false,
            }));
            folder.expanded = true;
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
            folder.expanded = true;
            self.touch(cx);
        }
    }

    /// `addFilesFromDirectory` (pp:1368-1393): the folder's tree at the end.
    pub(crate) fn add_directory(&mut self, at: &[usize], dir: &Path, cx: &mut Context<Self>) {
        // Folder levels left under the cap, keeping one for the deepest folder's files.
        let nodes = prj::folder_nodes(dir, prj::MAX_DEPTH.saturating_sub(at.len() + 2));
        if let Some(folder) = self.folder_mut(at) {
            folder.children.extend(nodes);
            folder.expanded = true;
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
            self.selected = None;
            self.touch(cx);
        }
    }

    /// Move Up and Move Down (`IDM_PROJECT_MOVEUP`, `IDM_PROJECT_MOVEDOWN`, pp:1061-1073): the
    /// node swaps with its sibling; at the end of its list nothing changes.
    pub(crate) fn move_entry(&mut self, at: &[usize], up: bool, cx: &mut Context<Self>) {
        if let Some(moved) = prj::move_sibling(&mut self.projects, at, up) {
            // The selection goes with the node (`swapTreeViewItem` selects it, `TreeView.cpp:670`).
            if self.selected.as_deref() == Some(at) {
                self.selected = Some(moved);
            }
            self.touch(cx);
        }
    }

    /// A drop of the node at `dragged` on the node at `target` (`WM_LBUTTONUP`, pp:149-152;
    /// `npp_core::project::drop_node`'s rules).
    pub(crate) fn drop_entry(
        &mut self,
        dragged: &[usize],
        target: &[usize],
        cx: &mut Context<Self>,
    ) {
        if prj::drop_node(&mut self.projects, dragged, target).is_some() {
            self.selected = None;
            self.touch(cx);
        }
    }

    /// A project's, folder's or the root's fold (`TVN_ITEMEXPANDED`, pp:789-807).
    pub(crate) fn toggle_fold(&mut self, at: &[usize], cx: &mut Context<Self>) {
        if at.is_empty() {
            self.root_expanded = !self.root_expanded;
        } else if let Some(folder) = self.folder_mut(at) {
            folder.expanded = !folder.expanded;
        }
        cx.notify();
    }

    /// Modify File Path's end (`IDM_PROJECT_MODIFYFILEPATH`, pp:1214-1245): the file node takes
    /// the new full path, an empty one too, and its icon follows whether the file exists; the
    /// same path changes nothing.
    pub(crate) fn modify_path(&mut self, at: &[usize], path: &str, cx: &mut Context<Self>) {
        let Some((last, parent)) = at.split_last() else {
            return;
        };
        let Some(Node::File(current)) = self
            .folder_mut(parent)
            .and_then(|folder| folder.children.get_mut(*last))
        else {
            return;
        };
        if current == path {
            return;
        }
        *current = path.to_owned();
        self.touch(cx);
        // The icon follows once the file is stat'ed off the UI thread, where a slow or network
        // volume would stall it.
        let path = path.to_owned();
        cx.spawn(async move |panel, cx| {
            let probe = PathBuf::from(&path);
            let exists = cx.background_spawn(async move { probe.is_file() }).await;
            panel
                .update(cx, |panel, cx| {
                    if exists {
                        panel.missing.remove(&path);
                    } else {
                        panel.missing.insert(path);
                    }
                    cx.notify();
                })
                .ok();
        })
        .detach();
    }

    /// `IDM_PROJECT_NEWWS` (pp:1020-1046): with unsaved edits, Notepad++'s New Workspace question
    /// (Yes saves first, Cancel stops); then an empty tree with no file.
    fn new_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let question = self.dirty.then(|| {
            self.ask(
                "ProjectPanelNewDoSaveDirtyWsOrNot",
                "New Workspace",
                "The current workspace was modified. Do you want to save the current project?",
                window,
                cx,
            )
        });
        cx.spawn_in(window, async move |panel, cx| {
            if let Some(question) = question
                && !Self::settle(question, &panel, cx).await
            {
                return;
            }
            panel
                .update(cx, |panel, cx| {
                    panel.projects.clear();
                    panel.selected = None;
                    panel.file = None;
                    panel.missing.clear();
                    panel.root_expanded = true;
                    panel.dirty = false;
                    cx.notify();
                })
                .ok();
        })
        .detach();
    }

    /// `IDM_PROJECT_RELOADWS` (pp:1116-1144): with unsaved edits, asks whether to discard them
    /// (Yes goes on); a workspace file no longer on disk says "Cannot find the file to reload.",
    /// and one that does not load keeps the tree. Tessera's addition, as its load does not block:
    /// an edit made after the question is kept, and the reload dropped.
    fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let asked_at = self.edits;
        let question = self.dirty.then(|| {
            self.ask_with(
                "ProjectPanelReloadDirty",
                "Reload Workspace",
                "The current workspace was modified. Reloading will discard all modifications.\nDo you want to continue?",
                &["Yes", "No"],
                window,
                cx,
            )
        });
        let path = self.file.as_ref().map(|(path, _)| path.clone());
        cx.spawn_in(window, async move |panel, cx| {
            if let Some(question) = question
                && question.await != Ok(0)
            {
                return;
            }
            let exists = match path.clone() {
                Some(path) => cx.background_spawn(async move { path.is_file() }).await,
                None => false,
            };
            let (Some(path), true) = (path, exists) else {
                panel
                    .update_in(cx, |panel, window, cx| {
                        drop(panel.ask_with(
                            "ProjectPanelReloadError",
                            "Reload Workspace",
                            "Cannot find the file to reload.",
                            &["OK"],
                            window,
                            cx,
                        ));
                    })
                    .ok();
                return;
            };
            let Ok(loading) = panel.update(cx, |_, cx| Self::load_workspace(path, cx)) else {
                return;
            };
            if let Some(loaded) = loading.await {
                panel
                    .update(cx, |panel, cx| {
                        if panel.edits == asked_at {
                            panel.replace(loaded, cx);
                        }
                    })
                    .ok();
            }
        })
        .detach();
    }

    /// `checkIfNeedSave` (pp:224-254), asked when the panel is hidden by its View command
    /// (`NppCommands.cpp:1176-1190`): with unsaved edits, "The workspace was modified. Do you
    /// want to save it?" titled with the workspace file's name or the panel's; Yes saves and
    /// hides only once saved, No hides, Cancel keeps the panel. Resolves to whether to hide.
    pub(crate) fn check_if_need_save(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<bool> {
        if !self.dirty {
            return Task::ready(true);
        }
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
            "ProjectPanelChanged",
            "$STR_REPLACE$",
            "The workspace was modified. Do you want to save it?",
            0,
            Some(&name),
        );
        let question = window.prompt(
            PromptLevel::Info,
            &title,
            Some(&text),
            &["Yes", "No", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |panel, cx| {
            Self::settle(question, &panel, cx).await
        })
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
        self.start_edit(at, name, Edit::Name, window, cx);
    }

    /// F2 on a file (`IDM_PROJECT_RENAME`, pp:1049-1051): its label in an edit field; Enter
    /// replaces the name at the end of its path (PRJ-KEY-1).
    fn start_relabel(&mut self, at: At, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Node::File(path)) = self.node(&at) else {
            return;
        };
        let label = prj::label(path).to_owned();
        self.start_edit(at, label, Edit::Label, window, cx);
    }

    /// A label edit of the node at `at`, starting from `text`, all selected.
    fn start_edit(
        &mut self,
        at: At,
        text: String,
        edit: Edit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let editor = cx.new(|cx| {
            let mut editor = Editor::single_line(window, cx);
            editor.set_text(text, window, cx);
            editor.select_all(&editor::actions::SelectAll, window, cx);
            editor
        });
        window.focus(&editor.focus_handle(cx), cx);
        self.renaming = Some((at, editor));
        self.edit = edit;
        cx.notify();
    }

    /// The end of a label edit: Enter applies it, and the tree takes the keys again.
    fn finish_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((at, editor)) = self.renaming.take() {
            let text = editor.read(cx).text(cx);
            match self.edit {
                Edit::Name => self.rename(&at, &text, cx),
                // An empty label is refused, as an empty name is.
                Edit::Label if text.is_empty() => {}
                Edit::Label => {
                    if let Some(Node::File(path)) = self.node(&at) {
                        let path = prj::relabel(path, &text);
                        self.modify_path(&at, &path, cx);
                    }
                }
            }
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// `TVN_KEYDOWN` (pp:747-787) and the tree view's own arrows (PRJ-KEY-1): Up and Down move
    /// the selection through the rows shown; Move Up and Move Down swap the node; Enter opens a
    /// file and folds or unfolds any other node; Delete removes a project, folder or file,
    /// asking as the menu's Remove does; F2 renames a project or folder and edits a file's
    /// label. The root is neither removed nor renamed.
    fn tree_key(&mut self, key: TreeKey, window: &mut Window, cx: &mut Context<Self>) {
        if self.renaming.is_some() {
            return;
        }
        if let TreeKey::Previous | TreeKey::Next = key {
            let rows: Vec<At> = self.rows().into_iter().map(|(at, ..)| at).collect();
            let next = match self
                .selected
                .as_ref()
                .and_then(|at| rows.iter().position(|row| row == at))
            {
                Some(ix) if key == TreeKey::Previous => ix.saturating_sub(1),
                Some(ix) => (ix + 1).min(rows.len() - 1),
                None => 0,
            };
            self.selected = rows.get(next).cloned();
            cx.notify();
            return;
        }
        let Some(at) = self.selected.clone() else {
            return;
        };
        let kind = match (at.len(), self.node(&at)) {
            (0, _) => Kind::Root,
            (1, _) => Kind::Project,
            (_, Some(Node::Folder(_))) => Kind::Folder,
            (_, Some(Node::File(_))) => Kind::File,
            (_, None) => return,
        };
        match (key, kind) {
            (TreeKey::MoveUp, _) => self.move_entry(&at, true, cx),
            (TreeKey::MoveDown, _) => self.move_entry(&at, false, cx),
            (TreeKey::Enter, Kind::File) => {
                if let Some(Node::File(path)) = self.node(&at) {
                    let path = path.clone();
                    self.open_file(&path, window, cx);
                }
            }
            (TreeKey::Enter, _) => self.toggle_fold(&at, cx),
            (TreeKey::Remove, Kind::Root) | (TreeKey::Rename, Kind::Root) => {}
            (TreeKey::Remove, _) => self.confirm_remove(at, window, cx),
            (TreeKey::Rename, Kind::File) => self.start_relabel(at, window, cx),
            (TreeKey::Rename, _) => self.start_rename(at, window, cx),
            (TreeKey::Previous | TreeKey::Next, _) => {}
        }
    }

    /// Modify File Path (`IDM_PROJECT_MODIFYFILEPATH`, pp:1214-1245): `FileRelocalizerDlg`
    /// (pp:1392-1466), a modal dialog whose one box holds the file's full path; OK applies the
    /// box's text, Cancel keeps the path. The file node is the one the dialog opened on: a tree
    /// that changed under it is left alone.
    fn start_modify(&mut self, at: At, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Node::File(path)) = self.node(&at).cloned() else {
            return;
        };
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let panel = cx.entity().downgrade();
        let shown = path.clone();
        let apply = move |text: String, cx: &mut App| {
            panel
                .update(cx, |panel, cx| {
                    if panel.node(&at) == Some(&Node::File(path)) {
                        panel.modify_path(&at, &text, cx);
                    }
                })
                .ok();
        };
        workspace.update(cx, |workspace, cx| {
            crate::dialog::open(workspace, window, cx, |window, cx| {
                FileRelocalizer::new(&shown, Box::new(apply), window, cx)
            });
        });
    }

    /// `saveWorkspaceRequest`'s question (pp:935-962).
    fn ask_to_save(&self, window: &mut Window, cx: &mut App) -> oneshot::Receiver<usize> {
        self.ask(
            "ProjectPanelOpenDoSaveDirtyWsOrNot",
            "Open Workspace",
            "The current workspace was modified. Do you want to save the current project?",
            window,
            cx,
        )
    }

    /// A Yes, No and Cancel question, localized by `key`.
    fn ask(
        &self,
        key: &str,
        title: &str,
        text: &str,
        window: &mut Window,
        cx: &mut App,
    ) -> oneshot::Receiver<usize> {
        self.ask_with(key, title, text, &["Yes", "No", "Cancel"], window, cx)
    }

    /// A question with `answers`, localized by `key`.
    fn ask_with(
        &self,
        key: &str,
        title: &str,
        text: &str,
        answers: &[&str],
        window: &mut Window,
        cx: &mut App,
    ) -> oneshot::Receiver<usize> {
        let (title, text) = crate::localization::message(cx, key, title, text, 0, None);
        window.prompt(PromptLevel::Info, &title, Some(&text), answers, cx)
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

    /// Save a Copy As... (`IDM_PROJECT_SAVEACOPYASWS`, pp:1146-1151): the save dialog, then
    /// [`Self::save_copy_to`]; a failed write is reported.
    fn prompt_save_copy(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let directory = self.dialog_folder(cx);
        let chosen = cx.prompt_for_new_path(&directory, Some("Workspace.workspace"));
        cx.spawn_in(window, async move |panel, cx| {
            let Some(path) = chosen.await.ok().and_then(Result::ok).flatten() else {
                return;
            };
            panel
                .update_in(cx, |panel, window, cx| {
                    if let Err(error) = panel.save_copy_to(&path, cx) {
                        panel.report(&error, window, cx);
                    }
                })
                .ok();
        })
        .detach();
    }

    /// The save dialog's folder: the workspace file's (`setFolder`, pp:1255), else the open and
    /// save folder (FILE-DIR-1, `CustomFileDialog.cpp:744-748`).
    fn dialog_folder(&self, cx: &App) -> PathBuf {
        self.file
            .as_ref()
            .and_then(|(path, _)| path.parent().map(Path::to_path_buf))
            .filter(|folder| folder.is_dir())
            .or_else(|| {
                self.workspace
                    .read_with(cx, crate::commands::file::starting_folder)
                    .ok()
            })
            .unwrap_or_default()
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
        let directory = self.dialog_folder(cx);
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

    /// `openSelectFile` (pp:627-653): a double-clicked file opens when it exists, and its icon
    /// follows: one gone from disk opens nothing and shows the invalid-file icon.
    /// The file is stat'ed off the UI thread, where a slow or network volume would stall it.
    fn open_file(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        let path = path.to_owned();
        cx.spawn_in(window, async move |panel, cx| {
            let probe = PathBuf::from(&path);
            let exists = cx.background_spawn(async move { probe.is_file() }).await;
            panel
                .update_in(cx, |panel, window, cx| {
                    if !exists {
                        panel.missing.insert(path);
                        cx.notify();
                        return;
                    }
                    panel.missing.remove(&path);
                    let Some(workspace) = panel.workspace.upgrade() else {
                        return;
                    };
                    workspace.update(cx, |workspace, cx| {
                        workspace
                            .open_abs_path(PathBuf::from(path), OpenOptions::default(), window, cx)
                            .detach_and_log_err(cx);
                    });
                })
                .ok();
        })
        .detach();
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
                    let menu = entry(menu, "New Workspace", |p, _, w, cx| p.new_workspace(w, cx));
                    let menu = entry(menu, "Open Workspace...", |p, _, w, cx| {
                        p.prompt_open(w, cx)
                    });
                    let menu = entry(menu, "Reload Workspace", |p, _, w, cx| p.reload(w, cx));
                    let menu = entry(menu, "Save", |p, _, w, cx| p.prompt_save(false, w, cx));
                    let menu = entry(menu, "Save As...", |p, _, w, cx| p.prompt_save(true, w, cx));
                    let menu = entry(menu, "Save a Copy As...", |p, _, w, cx| {
                        p.prompt_save_copy(w, cx)
                    });
                    let menu = entry(menu.separator(), "Add New Project", |p, _, _, cx| {
                        p.new_project(cx)
                    });
                    entry(
                        menu.separator(),
                        "Find in Projects...",
                        Self::find_in_projects,
                    )
                }
                Kind::Project | Kind::Folder => {
                    let menu = entry(menu, "Move Up", |p, at, _, cx| p.move_entry(&at, true, cx));
                    let menu = entry(menu, "Move Down", |p, at, _, cx| {
                        p.move_entry(&at, false, cx)
                    });
                    let menu = entry(menu.separator(), "Rename", |p, at, w, cx| {
                        p.start_rename(at, w, cx)
                    });
                    let menu = entry(menu, "Add Folder", |p, at, _, cx| p.new_folder(&at, cx));
                    let menu = entry(menu, "Add Files...", |p, at, w, cx| {
                        p.prompt_files(at, false, w, cx)
                    });
                    let menu = entry(menu, "Add Files from Directory...", |p, at, w, cx| {
                        p.prompt_files(at, true, w, cx)
                    });
                    entry(menu, "Remove", |p, at, w, cx| p.confirm_remove(at, w, cx))
                }
                Kind::File => {
                    let menu = entry(menu, "Move Up", |p, at, _, cx| p.move_entry(&at, true, cx));
                    let menu = entry(menu, "Move Down", |p, at, _, cx| {
                        p.move_entry(&at, false, cx)
                    });
                    let menu = entry(menu.separator(), "Remove", |p, at, w, cx| {
                        p.confirm_remove(at, w, cx)
                    });
                    entry(menu, "Modify File Path", |p, at, w, cx| {
                        p.start_modify(at, w, cx)
                    })
                }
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
                        if folder.expanded {
                            walk(&folder.children, at, out);
                        }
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
        if !self.root_expanded {
            return out;
        }
        for (ix, project) in self.projects.iter().enumerate() {
            let mut at = vec![ix];
            out.push((at.clone(), Kind::Project, project.name.clone(), 1));
            if project.expanded {
                walk(&project.children, &mut at, &mut out);
            }
        }
        out
    }
}

/// `FileRelocalizerDlg` (pp:1392-1466, `ProjectPanel.rc:30-39`): "Change file full path name",
/// one box holding the path, OK and Cancel. OK hands the box's text, as `GetDlgItemText` reads
/// it into a `MAX_PATH` buffer (`npp_core::project::edit_box_text`), to the panel.
pub(crate) struct FileRelocalizer {
    field: Entity<Editor>,
    apply: Option<Apply>,
}

/// What OK does with the box's text.
type Apply = Box<dyn FnOnce(String, &mut App)>;

impl FileRelocalizer {
    fn new(path: &str, apply: Apply, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field = crate::dialog::field(path, window, cx);
        // The dialog opens with the box focused, its text selected.
        field.update(cx, |field, cx| {
            field.select_all(&editor::actions::SelectAll, window, cx)
        });
        Self {
            field,
            apply: Some(apply),
        }
    }

    /// The box's text, as the panel will take it.
    #[cfg(test)]
    pub(crate) fn text(&self, cx: &App) -> String {
        crate::dialog::text(&self.field, cx)
    }

    #[cfg(test)]
    pub(crate) fn set_text(&self, text: &str, window: &mut Window, cx: &mut App) {
        self.field
            .update(cx, |field, cx| field.set_text(text, window, cx));
    }

    /// OK (`IDOK`, pp:1444-1451).
    fn confirm(&mut self, _: &menu::Confirm, _: &mut Window, cx: &mut Context<Self>) {
        let text = prj::edit_box_text(&crate::dialog::text(&self.field, cx)).to_owned();
        if let Some(apply) = self.apply.take() {
            apply(text, cx);
        }
        cx.emit(DismissEvent);
    }

    /// Cancel (`IDCANCEL`, pp:1453-1455).
    fn cancel(&mut self, _: &menu::Cancel, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(DismissEvent);
    }
}

impl EventEmitter<DismissEvent> for FileRelocalizer {}

impl workspace::ModalView for FileRelocalizer {}

impl Focusable for FileRelocalizer {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.field.focus_handle(cx)
    }
}

impl Render for FileRelocalizer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::dialog::frame("FileRelocalizer", "Change file full path name", cx)
            .on_action(cx.listener(Self::confirm))
            .on_action(cx.listener(Self::cancel))
            .child(crate::dialog::boxed(&self.field, cx))
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        ui::Button::new("relocalizer-cancel", "Cancel")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                    )
                    .child(ui::Button::new("relocalizer-ok", "OK").on_click(
                        cx.listener(|this, _, window, cx| this.confirm(&menu::Confirm, window, cx)),
                    )),
            )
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
        let selected_bg = cx.theme().colors().element_selected;
        v_flex()
            .key_context("ProjectPanels")
            .track_focus(&self.focus)
            .size_full()
            .p_2()
            .on_action(
                cx.listener(|panel, _: &menu::Confirm, window, cx| panel.finish_rename(window, cx)),
            )
            .on_action(cx.listener(|panel, _: &menu::Cancel, window, cx| {
                if panel.renaming.take().is_some() {
                    window.focus(&panel.focus, cx);
                }
                cx.notify();
            }))
            .on_action(
                cx.listener(|panel, _: &project_tree::SelectPrevious, window, cx| {
                    panel.tree_key(TreeKey::Previous, window, cx)
                }),
            )
            .on_action(
                cx.listener(|panel, _: &project_tree::SelectNext, window, cx| {
                    panel.tree_key(TreeKey::Next, window, cx)
                }),
            )
            .on_action(cx.listener(|panel, _: &project_tree::MoveUp, window, cx| {
                panel.tree_key(TreeKey::MoveUp, window, cx)
            }))
            .on_action(
                cx.listener(|panel, _: &project_tree::MoveDown, window, cx| {
                    panel.tree_key(TreeKey::MoveDown, window, cx)
                }),
            )
            .on_action(cx.listener(|panel, _: &project_tree::Enter, window, cx| {
                panel.tree_key(TreeKey::Enter, window, cx)
            }))
            .on_action(cx.listener(|panel, _: &project_tree::Remove, window, cx| {
                panel.tree_key(TreeKey::Remove, window, cx)
            }))
            .on_action(cx.listener(|panel, _: &project_tree::Rename, window, cx| {
                panel.tree_key(TreeKey::Rename, window, cx)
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
                            let (fold_at, drag_at, drop_at) = (at.clone(), at.clone(), at.clone());
                            let is_selected = self.selected.as_ref() == Some(&at);
                            let expanded = match kind {
                                Kind::Root => Some(self.root_expanded),
                                Kind::Project | Kind::Folder => {
                                    match prj::node_at(&self.projects, &at) {
                                        Some(prj::NodeRef::Folder(folder)) => Some(folder.expanded),
                                        _ => None,
                                    }
                                }
                                Kind::File => None,
                            };
                            // The tree's images (pp:98-101): open and closed folders, a file,
                            // and a file not on disk (`INDEX_LEAF_INVALID`).
                            let icon = match (kind, &file, expanded) {
                                (Kind::File, Some(path), _) if self.missing.contains(path) => {
                                    Some(Icon::new(IconName::Warning).color(Color::Error))
                                }
                                (Kind::File, ..) => {
                                    Some(Icon::new(IconName::File).color(Color::Muted))
                                }
                                (Kind::Root, ..) => None,
                                (_, _, Some(true)) => {
                                    Some(Icon::new(IconName::FolderOpen).color(Color::Muted))
                                }
                                _ => Some(Icon::new(IconName::Folder).color(Color::Muted)),
                            };
                            let chevron = expanded.map(|open| {
                                if open {
                                    IconName::ChevronDown
                                } else {
                                    IconName::ChevronRight
                                }
                            });
                            let drag_label = label.clone();
                            let draggable = at.len() >= 2;
                            h_flex()
                                .id(("prj-row", ix))
                                .gap_1()
                                .pl(px(12. * depth as f32))
                                .when(is_selected, |row| row.bg(selected_bg))
                                .debug_selector(move || format!("prj-row-{ix}"))
                                .child(div().w(px(12.)).children(chevron.map(|chevron| {
                                    div()
                                        .id(("prj-fold", ix))
                                        .child(Icon::new(chevron).size(IconSize::XSmall))
                                        .on_click(cx.listener(move |panel, _, _, cx| {
                                            cx.stop_propagation();
                                            panel.toggle_fold(&fold_at, cx);
                                        }))
                                })))
                                .children(icon.map(|icon| icon.size(IconSize::Small)))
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
                                // `TVN_BEGINDRAG` (pp:809-813): folders and files drag, the root
                                // and projects do not (pp:109-111).
                                .when(draggable, |row| {
                                    row.on_drag(DraggedNode(drag_at), move |_, _, _, cx| {
                                        let label = drag_label.clone();
                                        cx.new(|_| DragLabel(label))
                                    })
                                })
                                .drag_over::<DraggedNode>(|style, _, _, cx| {
                                    style.bg(cx.theme().colors().drop_target_background)
                                })
                                .on_drop(cx.listener(move |panel, dragged: &DraggedNode, _, cx| {
                                    panel.drop_entry(&dragged.0, &drop_at, cx);
                                }))
                                .on_click(cx.listener(
                                    move |panel, event: &gpui::ClickEvent, window, cx| {
                                        // A click selects the node and gives the tree the keys.
                                        panel.selected = Some(at.clone());
                                        window.focus(&panel.focus, cx);
                                        cx.notify();
                                        if event.click_count() >= 2 {
                                            match &file {
                                                Some(path) => panel.open_file(path, window, cx),
                                                // A tree view's double click folds a node.
                                                None => panel.toggle_fold(&at, cx),
                                            }
                                        }
                                    },
                                ))
                                .on_mouse_down(
                                    MouseButton::Right,
                                    cx.listener(
                                        move |panel, event: &gpui::MouseDownEvent, window, cx| {
                                            panel.selected = Some(menu_at.clone());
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

    /// The dock shows the panel: the first time in a run, it is launched (PRJ-CONFIG-1), whether
    /// by its View command, the launch's reopening (PANEL-KEEP-1) or a workspace file opened.
    fn set_active(&mut self, active: bool, _window: &mut Window, cx: &mut Context<Self>) {
        if active {
            self.launch(cx);
        }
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

/// `saveProjectPanelsParams` as an instance exits (`Notepad_plus.cpp:1026-1046`, from WM_CLOSE at
/// `NppBigSwitch.cpp:2971`): at quit over every window, at a window's close over that window.
/// Each window's Project Panels 1, 2 and 3 in turn ask `checkIfNeedSave`'s question about
/// unsaved edits, shown or hidden (a hide answered No keeps them); Yes saves through the file
/// door, No goes on, and Cancel, or a save that fails, stops the exit before any later panel is
/// asked. Once all have answered, each panel's workspace file goes to config.xml (PRJ-CONFIG-2,
/// [`record_workspace_files`]). Resolves to whether the exit may go on.
pub(crate) async fn ask_at_exit(
    windows: &[gpui::WindowHandle<workspace::MultiWorkspace>],
    cx: &mut gpui::AsyncApp,
) -> bool {
    async fn ask<const N: usize>(
        window: gpui::WindowHandle<workspace::MultiWorkspace>,
        workspace: &Entity<Workspace>,
        cx: &mut gpui::AsyncApp,
    ) -> bool {
        let asking = window.update(cx, |_, window, cx| {
            let panel = workspace.read(cx).panel::<ProjectPanel<N>>(cx)?;
            Some(panel.update(cx, |panel, cx| panel.check_if_need_save(window, cx)))
        });
        match asking {
            Ok(Some(asking)) => asking.await,
            // A window already gone, or one without the panel, has nothing to ask about.
            _ => true,
        }
    }
    for window in windows {
        let Ok(workspaces) = window.read_with(cx, |multi, _| {
            multi.workspaces().cloned().collect::<Vec<_>>()
        }) else {
            continue;
        };
        for workspace in &workspaces {
            if !ask::<1>(*window, workspace, cx).await
                || !ask::<2>(*window, workspace, cx).await
                || !ask::<3>(*window, workspace, cx).await
            {
                return false;
            }
        }
    }
    cx.update(|cx| record_workspace_files(windows, cx));
    true
}

/// `saveProjectPanelsParams`' `setWorkSpaceFilePath` (`Notepad_plus.cpp:1031-1044`): each panel
/// launched in this run puts its workspace file, `""` for a new workspace, in config.xml's
/// `<ProjectPanels>`, written at exit with the other preferences through the settings door
/// (`writeProjectPanelsSettings`, `Parameters.cpp:5646-5672`); a panel never launched leaves the
/// file read. Tessera's addition, as it has several windows: the first window, in `windows`'
/// order, that launched the panel gives it. Each Notepad++ instance writes its own
/// `<ProjectPanels>` as it exits (`saveConfig_xml`, `NppBigSwitch.cpp:3026`), so the last to
/// exit names the files: a window closed before quit records its panels here when it closes, and
/// the windows left at quit record theirs over it, for the panels they launched.
fn record_workspace_files(windows: &[gpui::WindowHandle<workspace::MultiWorkspace>], cx: &mut App) {
    fn file<const N: usize>(workspaces: &[Entity<Workspace>], cx: &App) -> Option<String> {
        workspaces.iter().find_map(|workspace| {
            let panel = workspace.read(cx).panel::<ProjectPanel<N>>(cx)?;
            let panel = panel.read(cx);
            panel.launched.then(|| {
                panel
                    .file
                    .as_ref()
                    .map_or_else(String::new, |(path, _)| path.to_string_lossy().into_owned())
            })
        })
    }
    if !cx.has_global::<crate::preferences::Preferences>() {
        return;
    }
    let workspaces: Vec<Entity<Workspace>> = windows
        .iter()
        .filter_map(|window| window.read(cx).ok())
        .flat_map(|multi| multi.workspaces().cloned().collect::<Vec<_>>())
        .collect();
    let files = [
        file::<1>(&workspaces, cx),
        file::<2>(&workspaces, cx),
        file::<3>(&workspaces, cx),
    ];
    let config = &mut cx.global_mut::<crate::preferences::Preferences>().config;
    for (recorded, file) in config.workspace_files.iter_mut().zip(files) {
        if let Some(file) = file {
            *recorded = file;
        }
    }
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
        // The whole tree, every fold open.
        panel.update(cx, |p, _| {
            fn unfold(nodes: &mut [Node]) {
                for node in nodes {
                    if let Node::Folder(folder) = node {
                        folder.expanded = true;
                        unfold(&mut folder.children);
                    }
                }
            }
            p.root_expanded = true;
            for project in &mut p.projects {
                project.expanded = true;
                unfold(&mut project.children);
            }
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

    /// A window with Project Panel 1 shown and `ws` loaded into it.
    async fn panel_with(
        cx: &mut gpui::TestAppContext,
        ws: &Path,
    ) -> (
        Entity<Workspace>,
        Entity<ProjectPanel<1>>,
        gpui::VisualTestContext,
    ) {
        let app_state = crate::tests::real_app_state(cx);
        cx.update(|cx| crate::open_in_new_window(vec![], app_state, cx))
            .await
            .expect("window");
        let window = cx
            .update(|cx| cx.windows()[0].downcast::<workspace::MultiWorkspace>())
            .expect("a workspace window");
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("window");
        let mut vcx = gpui::VisualTestContext::from_window(window.into(), cx);
        let cx = &mut vcx;
        workspace.update_in(cx, toggle::<1>);
        cx.run_until_parked();
        let panel = workspace
            .read_with(cx, |w, cx| w.panel::<ProjectPanel<1>>(cx))
            .expect("registered");
        let opening = panel.update(cx, |p, cx| open_workspace(p, ws.to_path_buf(), cx));
        assert!(opening.await);
        (workspace, panel, vcx)
    }

    /// The rows as the panel shows them, folds included.
    fn shown<const N: usize>(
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

    /// PRJ-MENU-2: the root's, a project's and a file's menus carry Notepad++'s entries
    /// (pp:256-331).
    #[gpui::test]
    async fn the_menus_carry_notepad_plus_pluss_entries(cx: &mut gpui::TestAppContext) {
        let folder = tempfile::tempdir().expect("temporary folder");
        let dir = folder.path().canonicalize().expect("canonical");
        let ws = dir.join("one.workspace");
        std::fs::write(
            &ws,
            "<NotepadPlus><Project name=\"P\"><File name=\"a.txt\" /></Project></NotepadPlus>",
        )
        .expect("write");
        let (_, panel, mut cx) = panel_with(cx, &ws).await;
        let cx = &mut cx;
        let position = gpui::point(px(20.), px(20.));
        for (at, kind, labels) in [
            (
                vec![],
                Kind::Root,
                &[
                    "New Workspace",
                    "Open Workspace...",
                    "Reload Workspace",
                    "Save",
                    "Save As...",
                    "Save a Copy As...",
                    "Add New Project",
                    "Find in Projects...",
                ][..],
            ),
            (
                vec![0],
                Kind::Project,
                &["Move Up", "Move Down", "Rename"][..],
            ),
            (
                vec![0, 0],
                Kind::File,
                &["Move Up", "Move Down", "Remove", "Modify File Path"][..],
            ),
        ] {
            panel.update_in(cx, |p, window, cx| {
                p.deploy_menu(at.clone(), kind, position, window, cx)
            });
            cx.run_until_parked();
            for label in labels {
                assert!(
                    cx.debug_bounds(format!("MENU_ITEM-{label}").leak())
                        .is_some(),
                    "{kind:?} has {label}"
                );
            }
        }
    }

    /// PRJ-WS-2 and PRJ-WS-3: New Workspace asks about unsaved edits (Cancel keeps them, No
    /// empties the tree, with no file); Reload asks before discarding (No keeps, Yes reloads)
    /// and says it cannot find a file gone from disk (pp:1020-1046, :1116-1144).
    #[gpui::test]
    async fn new_and_reload_workspace_ask_about_unsaved_edits(cx: &mut gpui::TestAppContext) {
        let folder = tempfile::tempdir().expect("temporary folder");
        let dir = folder.path().canonicalize().expect("canonical");
        let ws = dir.join("one.workspace");
        std::fs::write(&ws, "<NotepadPlus><Project name=\"One\" /></NotepadPlus>").expect("write");
        let (_, panel, mut cx) = panel_with(cx, &ws).await;
        let cx = &mut cx;

        panel.update(cx, |p, cx| p.new_project(cx));
        let edited = ["one.workspace *", "  One", "  Project Name"];
        assert_eq!(shown(&panel, cx), edited);
        panel.update_in(cx, |p, window, cx| p.reload(window, cx));
        cx.run_until_parked();
        let (title, text) = cx.pending_prompt().expect("asked");
        assert!(
            format!("{title} {text}").contains("Reloading will discard all modifications"),
            "{title} {text}"
        );
        cx.simulate_prompt_answer("No");
        cx.run_until_parked();
        assert_eq!(shown(&panel, cx), edited, "No keeps the edits");
        panel.update_in(cx, |p, window, cx| p.reload(window, cx));
        cx.run_until_parked();
        cx.simulate_prompt_answer("Yes");
        cx.run_until_parked();
        assert_eq!(shown(&panel, cx), ["one.workspace", "  One"], "Yes reloads");

        std::fs::remove_file(&ws).expect("remove");
        panel.update_in(cx, |p, window, cx| p.reload(window, cx));
        cx.run_until_parked();
        let (title, text) = cx.pending_prompt().expect("told");
        assert!(
            format!("{title} {text}").contains("Cannot find the file to reload."),
            "{title} {text}"
        );
        cx.simulate_prompt_answer("OK");
        cx.run_until_parked();
        assert_eq!(shown(&panel, cx), ["one.workspace", "  One"]);

        panel.update(cx, |p, cx| p.new_project(cx));
        panel.update_in(cx, |p, window, cx| p.new_workspace(window, cx));
        cx.run_until_parked();
        let (title, text) = cx.pending_prompt().expect("asked");
        assert!(
            format!("{title} {text}").contains("New Workspace"),
            "{title}"
        );
        cx.simulate_prompt_answer("Cancel");
        cx.run_until_parked();
        assert_eq!(shown(&panel, cx), edited, "Cancel keeps the tree");
        panel.update_in(cx, |p, window, cx| p.new_workspace(window, cx));
        cx.run_until_parked();
        cx.simulate_prompt_answer("No");
        cx.run_until_parked();
        assert_eq!(shown(&panel, cx), ["Workspace"]);
        assert!(panel.read_with(cx, |p, _| p.file.is_none() && !p.dirty));
        // Clean, New Workspace asks nothing.
        panel.update_in(cx, |p, window, cx| p.new_workspace(window, cx));
        cx.run_until_parked();
        assert!(!cx.has_pending_prompt());
    }

    /// PRJ-WS-4: Save a Copy As writes the tree to the chosen file through the file door,
    /// paths as `getRelativePath` makes them for the copy, and leaves the panel's file and unsaved mark (pp:1250-1270).
    #[gpui::test]
    async fn save_a_copy_as_keeps_the_workspace_and_its_mark(cx: &mut gpui::TestAppContext) {
        let folder = tempfile::tempdir().expect("temporary folder");
        let dir = folder.path().canonicalize().expect("canonical");
        let ws = dir.join("one.workspace");
        std::fs::write(
            &ws,
            "<NotepadPlus><Project name=\"One\"><File name=\"a.txt\" /></Project></NotepadPlus>",
        )
        .expect("write");
        std::fs::create_dir(dir.join("sub")).expect("mkdir");
        let copy = dir.join("sub").join("copy.workspace");
        let (_, panel, mut cx) = panel_with(cx, &ws).await;
        let cx = &mut cx;
        panel.update(cx, |p, cx| p.new_project(cx));
        panel.update_in(cx, |p, window, cx| p.prompt_save_copy(window, cx));
        cx.run_until_parked();
        assert!(cx.did_prompt_for_new_path());
        let chosen = copy.clone();
        cx.simulate_new_path_selection(move |_| Some(chosen));
        cx.run_until_parked();
        let written = std::fs::read_to_string(&copy).expect("the copy");
        assert!(written.contains("Project Name"), "{written}");
        // `getRelativePath` (pp:533-546) strips only the copy's own folder, so a.txt, beside
        // the workspace file and outside sub/, stays absolute.
        let absolute = format!("name=\"{}\"", dir.join("a.txt").display());
        assert!(written.contains(&absolute), "{written}");
        assert_eq!(shown(&panel, cx)[0], "one.workspace *");
        assert!(
            !std::fs::read_to_string(&ws)
                .expect("read")
                .contains("Project Name"),
            "the workspace file is untouched"
        );
    }

    /// PRJ-MOVE-1, PRJ-DND-1, PRJ-FOLD-1 and PRJ-ICON-1: Move Up and Down and a drop reorder the
    /// tree and mark it unsaved; a workspace opens with the root open and its projects folded,
    /// and adding to a folder opens it (pp:386, :927, :1306); a file not on disk is marked,
    /// opens nothing, and Modify File Path to a file on disk clears the mark (pp:604,
    /// :627-653, :1214-1245).
    #[gpui::test]
    async fn the_tree_moves_folds_and_marks_missing_files(cx: &mut gpui::TestAppContext) {
        let folder = tempfile::tempdir().expect("temporary folder");
        let dir = folder.path().canonicalize().expect("canonical");
        let ws = dir.join("one.workspace");
        std::fs::write(dir.join("a.txt"), "a\n").expect("write");
        std::fs::write(
            &ws,
            "<NotepadPlus><Project name=\"P\"><Folder name=\"F\" /><File name=\"a.txt\" /><File name=\"gone.txt\" /></Project><Project name=\"Q\" /></NotepadPlus>",
        )
        .expect("write");
        let (workspace, panel, mut cx) = panel_with(cx, &ws).await;
        let cx = &mut cx;
        assert_eq!(shown(&panel, cx), ["one.workspace", "  P", "  Q"], "folded");
        panel.update(cx, |p, cx| p.toggle_fold(&[0], cx));
        assert_eq!(
            shown(&panel, cx),
            [
                "one.workspace",
                "  P",
                "    F",
                "    a.txt",
                "    gone.txt",
                "  Q"
            ]
        );
        let gone = dir.join("gone.txt").to_string_lossy().into_owned();
        assert!(panel.read_with(cx, |p, _| p.missing.contains(&gone)));

        let items = |workspace: &Entity<Workspace>, cx: &mut gpui::VisualTestContext| {
            workspace.read_with(cx, |w, cx| w.items(cx).count())
        };
        let before = items(&workspace, cx);
        panel.update_in(cx, |p, window, cx| p.open_file(&gone, window, cx));
        cx.run_until_parked();
        assert_eq!(
            items(&workspace, cx),
            before,
            "a missing file opens nothing"
        );

        panel.update(cx, |p, cx| p.move_entry(&[0, 1], true, cx));
        assert_eq!(
            shown(&panel, cx),
            [
                "one.workspace *",
                "  P",
                "    a.txt",
                "    F",
                "    gone.txt",
                "  Q"
            ]
        );
        panel.update(cx, |p, cx| p.move_entry(&[1], true, cx));
        assert_eq!(shown(&panel, cx)[1], "  Q");
        panel.update(cx, |p, cx| p.move_entry(&[0], true, cx));
        assert_eq!(shown(&panel, cx)[1], "  Q", "the first stays first");
        panel.update(cx, |p, cx| p.move_entry(&[1], true, cx));

        // gone.txt into F: F stays folded until opened.
        panel.update(cx, |p, cx| p.drop_entry(&[0, 2], &[0, 1], cx));
        assert_eq!(
            shown(&panel, cx),
            ["one.workspace *", "  P", "    a.txt", "    F", "  Q"]
        );
        panel.update(cx, |p, cx| p.drop_entry(&[0], &[1], cx));
        assert_eq!(shown(&panel, cx)[1], "  P", "a project does not move");
        panel.update(cx, |p, cx| p.new_folder(&[1], cx));
        assert_eq!(
            shown(&panel, cx),
            [
                "one.workspace *",
                "  P",
                "    a.txt",
                "    F",
                "  Q",
                "    Folder Name"
            ],
            "adding opens the parent"
        );
        panel.update(cx, |p, cx| p.toggle_fold(&[0, 1], cx));
        assert_eq!(shown(&panel, cx)[4], "      gone.txt");

        let found = dir.join("a.txt").to_string_lossy().into_owned();
        panel.update(cx, |p, cx| p.modify_path(&[0, 1, 0], &found, cx));
        cx.run_until_parked();
        assert!(panel.read_with(cx, |p, _| !p.missing.contains(&found)));
        assert_eq!(shown(&panel, cx)[4], "      a.txt");
        panel.update(cx, |p, cx| p.modify_path(&[0, 1, 0], &gone, cx));
        cx.run_until_parked();
        assert!(panel.read_with(cx, |p, _| p.missing.contains(&gone)));
        panel.update(cx, |p, cx| p.toggle_fold(&[], cx));
        assert_eq!(shown(&panel, cx), ["one.workspace *"], "the root folds too");
    }

    /// PRJ-HIDE-1: hiding a panel with unsaved edits asks `checkIfNeedSave`'s question, titled
    /// with the workspace file's name; Cancel keeps it shown, No hides it (pp:224-254,
    /// `NppCommands.cpp:1176-1190`); a clean panel hides without asking.
    #[gpui::test]
    async fn hiding_an_unsaved_workspace_asks_to_save_it(cx: &mut gpui::TestAppContext) {
        let folder = tempfile::tempdir().expect("temporary folder");
        let dir = folder.path().canonicalize().expect("canonical");
        let ws = dir.join("one.workspace");
        std::fs::write(&ws, "<NotepadPlus><Project name=\"One\" /></NotepadPlus>").expect("write");
        let (workspace, panel, mut cx) = panel_with(cx, &ws).await;
        let cx = &mut cx;
        let id = super::super::command("IDM_VIEW_PROJECT_PANEL_1");
        let send = |cx: &mut gpui::VisualTestContext| {
            cx.update(|window, cx| {
                window.dispatch_action(Box::new(crate::menus::NppCommand { id }), cx)
            });
            cx.run_until_parked();
        };
        let is_shown = |cx: &mut gpui::VisualTestContext| {
            workspace.read_with(cx, super::super::is_shown::<ProjectPanel<1>>)
        };
        assert!(is_shown(cx));
        panel.update(cx, |p, cx| p.new_project(cx));
        send(cx);
        let (title, text) = cx.pending_prompt().expect("asked");
        assert_eq!(title, "one.workspace");
        assert!(text.contains("The workspace was modified. Do you want to save it?"));
        cx.simulate_prompt_answer("Cancel");
        cx.run_until_parked();
        assert!(is_shown(cx), "Cancel keeps the panel");
        send(cx);
        cx.simulate_prompt_answer("No");
        cx.run_until_parked();
        assert!(!is_shown(cx), "No hides it");
        send(cx);
        // Shown again, it reopens config.xml's file, none here: `openWorkSpace("")` asks about
        // the edits of a tree with another file, then finds no file (PRJ-CONFIG-4).
        let (title, _) = cx.pending_prompt().expect("saveWorkspaceRequest asks");
        assert_eq!(title, "Open Workspace");
        cx.simulate_prompt_answer("No");
        cx.run_until_parked();
        assert!(is_shown(cx));
        assert!(panel.read_with(cx, |p, _| p.dirty), "No saved nothing");
        send(cx);
        cx.simulate_prompt_answer("Yes");
        cx.run_until_parked();
        assert!(!is_shown(cx), "Yes saves, then hides");
        assert!(
            std::fs::read_to_string(&ws)
                .expect("read")
                .contains("Project Name")
        );
        send(cx);
        send(cx);
        assert!(
            !cx.has_pending_prompt(),
            "a clean panel hides without asking"
        );
        assert!(!is_shown(cx));
    }

    /// Double-clicks the panel's row `ix`.
    fn double_click(ix: usize, cx: &mut gpui::VisualTestContext) {
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let at = cx
            .debug_bounds(format!("prj-row-{ix}").leak())
            .expect("the row is drawn")
            .center();
        cx.simulate_event(gpui::MouseDownEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: gpui::Modifiers::none(),
            click_count: 2,
            first_mouse: false,
        });
        cx.simulate_event(gpui::MouseUpEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: gpui::Modifiers::none(),
            click_count: 2,
        });
        cx.run_until_parked();
    }

    /// PRJ-PANEL-4 and PRJ-FOLD-1: a double click on a project unfolds it and one on a file
    /// opens that file (pp:627-653).
    #[gpui::test]
    async fn a_double_click_opens_a_file(cx: &mut gpui::TestAppContext) {
        let folder = tempfile::tempdir().expect("temporary folder");
        let dir = folder.path().canonicalize().expect("canonical");
        let ws = dir.join("one.workspace");
        let file = dir.join("a.txt");
        std::fs::write(&file, "a\n").expect("write");
        std::fs::write(
            &ws,
            "<NotepadPlus><Project name=\"P\"><File name=\"a.txt\" /></Project></NotepadPlus>",
        )
        .expect("write");
        let (workspace, panel, mut cx) = panel_with(cx, &ws).await;
        let cx = &mut cx;
        assert_eq!(shown(&panel, cx), ["one.workspace", "  P"]);
        double_click(1, cx);
        assert_eq!(shown(&panel, cx), ["one.workspace", "  P", "    a.txt"]);
        double_click(2, cx);
        // The open reads the real disk, off the test executor.
        let mut active = None;
        for _ in 0..200 {
            active = workspace.read_with(cx, |w, cx| {
                let editor = w.active_item_as::<Editor>(cx)?;
                let buffer = editor.read(cx).buffer().read(cx).as_singleton()?;
                let path = buffer.read(cx).file()?.as_local()?.abs_path(cx);
                Some(path)
            });
            if active.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
            cx.run_until_parked();
        }
        assert_eq!(active, Some(file));
    }

    /// PRJ-KEY-1: Up and Down move the selection through the rows shown, Enter folds a project
    /// and opens a file (one gone from disk takes the invalid icon), Command+Down and Command+Up
    /// are Move Down and Move Up with the selection following the node, F2 edits a file's label
    /// into its path, Delete asks before removing a file, and the root takes neither F2 nor
    /// Delete (pp:747-787, :1049-1051, :685-686).
    #[gpui::test]
    async fn the_tree_takes_notepad_plus_pluss_keys(cx: &mut gpui::TestAppContext) {
        let folder = tempfile::tempdir().expect("temporary folder");
        let dir = folder.path().canonicalize().expect("canonical");
        let ws = dir.join("one.workspace");
        std::fs::write(
            &ws,
            "<NotepadPlus><Project name=\"P\"><File name=\"a.txt\" /><File name=\"b.txt\" /></Project></NotepadPlus>",
        )
        .expect("write");
        let (_, panel, mut cx) = panel_with(cx, &ws).await;
        let cx = &mut cx;
        // The app's keymap: Notepad++'s menu keys (F2 is Next Bookmark) and the base layer.
        cx.update(|_, cx| drop(crate::keymap::load(cx)));
        panel.update_in(cx, |p, window, cx| window.focus(&p.focus, cx));
        let selected =
            |cx: &mut gpui::VisualTestContext| panel.read_with(cx, |p, _| p.selected.clone());

        cx.simulate_keystrokes("down down");
        assert_eq!(selected(cx), Some(vec![0]), "the last row stays");
        cx.simulate_keystrokes("enter");
        assert_eq!(
            shown(&panel, cx),
            ["one.workspace", "  P", "    a.txt", "    b.txt"]
        );
        cx.simulate_keystrokes("down cmd-down");
        assert_eq!(
            shown(&panel, cx),
            ["one.workspace *", "  P", "    b.txt", "    a.txt"]
        );
        assert_eq!(
            selected(cx),
            Some(vec![0, 1]),
            "the selection follows the node"
        );
        cx.simulate_keystrokes("cmd-up");
        assert_eq!(shown(&panel, cx)[2], "    a.txt");
        assert_eq!(selected(cx), Some(vec![0, 0]));

        cx.simulate_keystrokes("f2");
        cx.run_until_parked();
        assert!(
            panel.read_with(cx, |p, _| p.renaming.is_some()),
            "a label edit"
        );
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.simulate_input("c.txt");
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        let renamed = dir.join("c.txt").to_string_lossy().into_owned();
        assert_eq!(
            panel.read_with(cx, |p, _| p.node(&[0, 0]).cloned()),
            Some(Node::File(renamed.clone()))
        );
        assert!(panel.read_with(cx, |p, _| p.missing.contains(&renamed)));
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        assert_eq!(
            selected(cx),
            Some(vec![0, 0]),
            "the tree has the keys again"
        );

        cx.simulate_keystrokes("delete");
        cx.run_until_parked();
        let (title, _) = cx.pending_prompt().expect("asked");
        assert_eq!(title, "Remove file from project");
        cx.simulate_prompt_answer("No");
        cx.run_until_parked();
        assert_eq!(shown(&panel, cx).len(), 4, "No keeps the file");
        cx.simulate_keystrokes("backspace");
        cx.run_until_parked();
        cx.simulate_prompt_answer("Yes");
        cx.run_until_parked();
        assert_eq!(shown(&panel, cx), ["one.workspace *", "  P", "    b.txt"]);

        cx.simulate_keystrokes("up up up f2 delete");
        cx.run_until_parked();
        assert_eq!(selected(cx), Some(vec![]));
        assert!(!cx.has_pending_prompt(), "the root is not removed");
        assert!(
            panel.read_with(cx, |p, _| p.renaming.is_none()),
            "nor renamed"
        );
        cx.simulate_keystrokes("enter");
        assert_eq!(
            shown(&panel, cx),
            ["one.workspace *"],
            "Enter folds the root"
        );
    }

    /// PRJ-PATH-1: Modify File Path opens `FileRelocalizerDlg`, a modal whose box holds the
    /// file's full path; Cancel keeps the path, OK applies the box, an empty one too, marking
    /// the workspace unsaved and the icon following the new path (pp:1214-1245, :1392-1466).
    #[gpui::test]
    async fn modify_file_path_asks_in_a_dialog(cx: &mut gpui::TestAppContext) {
        let folder = tempfile::tempdir().expect("temporary folder");
        let dir = folder.path().canonicalize().expect("canonical");
        let ws = dir.join("one.workspace");
        std::fs::write(dir.join("b.txt"), "b\n").expect("write");
        std::fs::write(
            &ws,
            "<NotepadPlus><Project name=\"P\"><File name=\"a.txt\" /></Project></NotepadPlus>",
        )
        .expect("write");
        let (workspace, panel, mut cx) = panel_with(cx, &ws).await;
        let cx = &mut cx;
        let old = dir.join("a.txt").to_string_lossy().into_owned();
        let dialog = |cx: &mut gpui::VisualTestContext| {
            workspace.read_with(cx, |w, cx| w.active_modal::<FileRelocalizer>(cx))
        };
        let file = |cx: &mut gpui::VisualTestContext| {
            panel.read_with(cx, |p, _| match p.node(&[0, 0]) {
                Some(Node::File(path)) => path.clone(),
                _ => panic!("a file"),
            })
        };

        panel.update_in(cx, |p, window, cx| p.start_modify(vec![0, 0], window, cx));
        cx.run_until_parked();
        let open = dialog(cx).expect("the dialog is open");
        assert_eq!(open.read_with(cx, |d, cx| d.text(cx)), old);
        assert!(
            panel.read_with(cx, |p, _| p.renaming.is_none()),
            "no edit in the tree"
        );
        cx.update(|window, cx| window.dispatch_action(Box::new(menu::Cancel), cx));
        cx.run_until_parked();
        assert!(dialog(cx).is_none());
        assert_eq!(file(cx), old, "Cancel keeps the path");
        assert!(panel.read_with(cx, |p, _| !p.dirty));

        let moved = dir.join("b.txt").to_string_lossy().into_owned();
        panel.update_in(cx, |p, window, cx| p.start_modify(vec![0, 0], window, cx));
        cx.run_until_parked();
        let open = dialog(cx).expect("open again");
        open.update_in(cx, |d, window, cx| d.set_text(&moved, window, cx));
        cx.update(|window, cx| window.dispatch_action(Box::new(menu::Confirm), cx));
        cx.run_until_parked();
        assert!(dialog(cx).is_none());
        assert_eq!(file(cx), moved, "OK applies the box");
        assert!(panel.read_with(cx, |p, _| p.dirty && !p.missing.contains(&moved)));

        panel.update_in(cx, |p, window, cx| p.start_modify(vec![0, 0], window, cx));
        cx.run_until_parked();
        let open = dialog(cx).expect("open again");
        open.update_in(cx, |d, window, cx| d.set_text("", window, cx));
        cx.update(|window, cx| window.dispatch_action(Box::new(menu::Confirm), cx));
        cx.run_until_parked();
        assert_eq!(file(cx), "", "an empty box is taken, as Notepad++ takes it");
        assert!(panel.read_with(cx, |p, _| p.missing.contains("")));
    }

    /// A workspace file holding one project named `name`.
    fn seed_workspace(path: &Path, name: &str) {
        std::fs::write(
            path,
            format!(
                "<NotepadPlus><Project name=\"{name}\"><File name=\"a.txt\" /></Project></NotepadPlus>"
            ),
        )
        .expect("workspace");
    }

    /// A launch whose config.xml's `<ProjectPanels>` names `files` and whose DockingManager had
    /// the panels `open` (44081-44083) open at the last exit: a window, then the launch's
    /// reopening of the panels (PANEL-KEEP-1).
    async fn launch_with(
        files: [&Path; 3],
        open: &[i32],
        cx: &mut gpui::TestAppContext,
    ) -> (Entity<Workspace>, gpui::VisualTestContext) {
        let app_state = crate::tests::real_app_state(cx);
        let panels: String = files
            .iter()
            .enumerate()
            .map(|(id, file)| {
                format!(
                    "<ProjectPanel id=\"{id}\" workSpaceFile=\"{}\" />",
                    file.display()
                )
            })
            .collect();
        let xml = format!("<NotepadPlus><ProjectPanels>{panels}</ProjectPanels></NotepadPlus>");
        let mut config =
            npp_core::formats::config::Config::parse(xml.as_bytes()).expect("config.xml");
        for &id in open {
            config.set_internal_panel_shown(id, true);
        }
        cx.update(|cx| cx.global_mut::<crate::preferences::Preferences>().config = config);
        cx.update(|cx| crate::open_in_new_window(vec![], app_state, cx))
            .await
            .expect("window");
        let window = cx
            .update(|cx| cx.windows()[0].downcast::<workspace::MultiWorkspace>())
            .expect("a workspace window");
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("window");
        cx.update(crate::panels::reopen_at_launch);
        cx.run_until_parked();
        (
            workspace,
            gpui::VisualTestContext::from_window(window.into(), cx),
        )
    }

    fn panel_of<const N: usize>(
        workspace: &Entity<Workspace>,
        cx: &mut gpui::VisualTestContext,
    ) -> Entity<ProjectPanel<N>> {
        workspace
            .read_with(cx, |w, cx| w.panel::<ProjectPanel<N>>(cx))
            .expect("registered")
    }

    /// Hides every dock (a launched panel hidden is recorded as a shown one is, as Notepad++
    /// records every panel it created), quits, then writes config.xml through the settings door
    /// as the app's quit does (`crate::preferences::save`), and reads it back.
    async fn quit_and_read_config(
        workspace: &Entity<Workspace>,
        cx: &mut gpui::VisualTestContext,
    ) -> (npp_core::formats::config::Config, String) {
        workspace.update_in(cx, |w, window, cx| w.close_all_docks(window, cx));
        cx.run_until_parked();
        // From the app, not the window: quit reads every window.
        let quitting = gpui::TestAppContext::update(cx, crate::lifecycle::quit);
        cx.run_until_parked();
        assert!(quitting.await, "nothing to ask: the app quits");
        let path = gpui::TestAppContext::update(cx, |cx| {
            crate::preferences::save(cx);
            cx.global::<crate::themes::Themes>()
                .root
                .as_ref()
                .expect("a settings folder")
                .path()
                .join("config.xml")
        });
        let bytes = std::fs::read(path).expect("config.xml written");
        let config = npp_core::formats::config::Config::parse(&bytes).expect("parses");
        (config, String::from_utf8(bytes).expect("UTF-8"))
    }

    /// PRJ-CONFIG-1 (`launchProjectPanel`, Notepad_plus.cpp:7865-7873; `WM_INITDIALOG`,
    /// pp:113-115): a panel loads config.xml's workspace file when it is launched, at launch for
    /// the panels open at the last exit and at the first View command for the others. A file
    /// that is not there gives an empty Workspace with no file and no message, as
    /// `openWorkSpace` fails into `newWorkSpace` (pp:341-356, :391-398).
    #[gpui::test]
    async fn a_launched_project_panel_loads_config_xmls_workspace(cx: &mut gpui::TestAppContext) {
        let folder = tempfile::tempdir().expect("folder");
        let dir = folder.path().canonicalize().expect("canonical");
        let (gone, two, three) = (
            dir.join("gone.workspace"),
            dir.join("two.workspace"),
            dir.join("three.workspace"),
        );
        seed_workspace(&two, "Two");
        seed_workspace(&three, "Three");
        let (workspace, mut vcx) = launch_with([&gone, &two, &three], &[44081, 44082], cx).await;
        let cx = &mut vcx;
        // Panels 1 and 2 share the left dock, which shows one panel: both were launched.
        assert_eq!(
            workspace.read_with(cx, projects_shown),
            [false, true, false]
        );

        let second = panel_of::<2>(&workspace, cx);
        assert_eq!(
            second.read_with(cx, |p, _| p.workspace_file()),
            Some(two.clone()),
            "panel 2 opens config.xml's workspace at launch"
        );
        assert_eq!(shown(&second, cx), ["two.workspace", "  Two"]);

        let first = panel_of::<1>(&workspace, cx);
        assert_eq!(first.read_with(cx, |p, _| p.workspace_file()), None);
        assert_eq!(
            shown(&first, cx),
            ["Workspace"],
            "a missing file: a new workspace"
        );
        assert!(!cx.has_pending_prompt(), "and no message");

        let third = panel_of::<3>(&workspace, cx);
        assert_eq!(
            third.read_with(cx, |p, _| p.workspace_file()),
            None,
            "a panel not launched is not loaded"
        );
        workspace.update_in(cx, toggle::<3>);
        cx.run_until_parked();
        assert_eq!(
            third.read_with(cx, |p, _| p.workspace_file()),
            Some(three),
            "its first View command loads it"
        );
        assert_eq!(shown(&third, cx), ["three.workspace", "  Three"]);
    }

    /// PRJ-CONFIG-2 (`saveProjectPanelsParams`, Notepad_plus.cpp:1026-1046;
    /// `writeProjectPanelsSettings`, Parameters.cpp:5646-5672): quit puts each launched panel's
    /// workspace file in config.xml's `<ProjectPanels>`, `""` for a new workspace, and the file
    /// is written through the settings door with the panels in order; a panel never launched
    /// keeps the file read, though it is not there.
    #[gpui::test]
    async fn quit_writes_the_project_panels_workspaces_to_config_xml(
        cx: &mut gpui::TestAppContext,
    ) {
        let folder = tempfile::tempdir().expect("folder");
        let dir = folder.path().canonicalize().expect("canonical");
        let (gone, two, fresh) = (
            dir.join("gone.workspace"),
            dir.join("two.workspace"),
            dir.join("fresh.workspace"),
        );
        seed_workspace(&two, "Two");
        let (workspace, mut vcx) = launch_with([&gone, &two, &gone], &[44081, 44082], cx).await;
        let cx = &mut vcx;
        // Panel 1 was launched on a missing file; panel 2's new workspace is saved.
        let second = panel_of::<2>(&workspace, cx);
        second.update_in(cx, |p, window, cx| p.new_workspace(window, cx));
        cx.run_until_parked();
        second.update(cx, |p, cx| {
            p.new_project(cx);
            p.save_to(&fresh, cx).expect("saved");
        });
        let (config, text) = quit_and_read_config(&workspace, cx).await;
        let named = |path: &Path| path.to_string_lossy().into_owned();
        assert_eq!(
            config.workspace_files,
            [String::new(), named(&fresh), named(&gone)]
        );
        let at = |id: &str| text.find(&format!("<ProjectPanel id=\"{id}\"")).expect(id);
        assert!(at("0") < at("1") && at("1") < at("2"), "{text}");

        // Panel 3 launched on its missing file, then switched to another workspace.
        workspace.update_in(cx, toggle::<3>);
        cx.run_until_parked();
        let third = panel_of::<3>(&workspace, cx);
        third.update_in(cx, |p, window, cx| p.open(Some(two.clone()), window, cx));
        cx.run_until_parked();
        assert_eq!(
            third.read_with(cx, |p, _| p.workspace_file()),
            Some(two.clone())
        );
        let (config, _) = quit_and_read_config(&workspace, cx).await;
        assert_eq!(
            config.workspace_files,
            [String::new(), named(&fresh), named(&two)]
        );
    }

    /// PRJ-CONFIG-3 (`doOpen`, NppIO.cpp:338-345): a workspace file opened as a document
    /// (FILE-OPEN-EXT-1) is Project Panel 1's, in place of the one config.xml names there, which
    /// the launch then does not load over it; quit names it in config.xml.
    #[gpui::test]
    async fn a_workspace_opened_as_a_file_is_panel_1s_in_config_xml(cx: &mut gpui::TestAppContext) {
        let folder = tempfile::tempdir().expect("folder");
        let dir = folder.path().canonicalize().expect("canonical");
        let (one, web) = (dir.join("one.workspace"), dir.join("web.workspace"));
        seed_workspace(&one, "One");
        seed_workspace(&web, "Web");
        let none = Path::new("");
        let (workspace, mut vcx) = launch_with([&one, none, none], &[], cx).await;
        let cx = &mut vcx;
        gpui::TestAppContext::update(cx, |cx| {
            crate::commands::file::open_as(
                web.clone(),
                crate::documents::open_as::OpenAs::Workspace,
                cx,
            )
        });
        cx.run_until_parked();
        let first = panel_of::<1>(&workspace, cx);
        assert_eq!(
            first.read_with(cx, |p, _| p.workspace_file()),
            Some(web.clone())
        );
        assert_eq!(shown(&first, cx), ["web.workspace", "  Web"]);
        let (config, _) = quit_and_read_config(&workspace, cx).await;
        assert_eq!(config.workspace_files[0], web.to_string_lossy());
    }

    /// PRJ-CONFIG-1: a workspace that reaches the panel while the launch still reads config.xml's
    /// is kept, whichever read lands last; the launch's is dropped. The order of the two reads
    /// follows the scheduler's seed (seed 2 lands the launch's last), hence the iterations.
    #[gpui::test(iterations = 16)]
    async fn a_workspace_landing_before_the_launch_read_is_kept(cx: &mut gpui::TestAppContext) {
        let folder = tempfile::tempdir().expect("folder");
        let dir = folder.path().canonicalize().expect("canonical");
        let (two, web) = (dir.join("two.workspace"), dir.join("web.workspace"));
        seed_workspace(&two, "Two");
        seed_workspace(&web, "Web");
        let none = Path::new("");
        let (workspace, mut vcx) = launch_with([none, &two, none], &[], cx).await;
        let cx = &mut vcx;
        let second = panel_of::<2>(&workspace, cx);
        let opening = second.update(cx, |p, cx| open_workspace(p, web.clone(), cx));
        workspace.update_in(cx, toggle::<2>);
        assert!(opening.await);
        cx.run_until_parked();
        assert_eq!(second.read_with(cx, |p, _| p.workspace_file()), Some(web));
        assert_eq!(shown(&second, cx), ["web.workspace", "  Web"]);
    }

    /// Closes `window` with its close button and answers each question in turn; returns the
    /// questions asked, and fails on a question past `answers`.
    fn close_answering(
        window: gpui::WindowHandle<workspace::MultiWorkspace>,
        answers: &[&str],
        cx: &mut gpui::TestAppContext,
    ) -> Vec<String> {
        gpui::VisualTestContext::from_window(window.into(), cx).simulate_close();
        let mut asked = Vec::new();
        let mut quiet = 0;
        while quiet < 20 {
            cx.run_until_parked();
            if let Some((message, _)) = cx.pending_prompt() {
                let answer = answers
                    .get(asked.len())
                    .unwrap_or_else(|| panic!("asked once more: {message}; before: {asked:?}"));
                asked.push(message);
                cx.simulate_prompt_answer(answer);
                quiet = 0;
                continue;
            }
            quiet += 1;
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        asked
    }

    /// PRJ-QUIT-1 at a window close: a window that is not the last closes as a Notepad++
    /// instance exits (`WM_CLOSE`, `NppBigSwitch.cpp:2964-2989`), so after `fileCloseAll`'s
    /// questions, whatever they answered, `saveProjectPanelsParams` (`Notepad_plus.cpp:1026-1046`)
    /// asks about each of that window's unsaved workspaces; Cancel keeps the window. Its launched
    /// panels then name their files in config.xml's `<ProjectPanels>`, as the exiting instance
    /// writes its own (PRJ-CONFIG-2); a window that never launched the panel leaves that file.
    #[gpui::test]
    async fn closing_a_window_asks_about_its_unsaved_workspaces(cx: &mut gpui::TestAppContext) {
        let folder = tempfile::tempdir().expect("folder");
        let dir = folder.path().canonicalize().expect("canonical");
        let (gone, other) = (dir.join("gone.workspace"), dir.join("other.workspace"));
        seed_workspace(&other, "Other");
        let (first, mut vcx) = launch_with([&gone, &gone, &gone], &[], cx).await;
        vcx.run_until_parked();
        let (_b_folder, b, b_window, b_buffer) =
            crate::tests::another_window("b.txt", b"b\n", cx).await;
        let second = b_window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("window");
        let mut bcx = gpui::VisualTestContext::from_window(b_window.into(), cx);
        second.update_in(&mut bcx, toggle::<1>);
        bcx.run_until_parked();
        let panel = panel_of::<1>(&second, &mut bcx);
        panel.update_in(&mut bcx, |p, window, cx| {
            p.open(Some(other.clone()), window, cx)
        });
        bcx.run_until_parked();
        panel.update(&mut bcx, |p, cx| p.new_project(cx));
        b_buffer.update(cx, |buffer, cx| buffer.edit([(0..0, "x")], None, cx));
        let windows = |cx: &mut gpui::TestAppContext| {
            cx.update(|cx| {
                cx.windows()
                    .into_iter()
                    .filter(|w| w.downcast::<workspace::MultiWorkspace>().is_some())
                    .count()
            })
        };
        let document = format!("Save file \"{}\" ?", b.display());

        let asked = close_answering(b_window, &["No", "Cancel"], cx);
        assert_eq!(
            asked,
            [document.as_str(), "other.workspace"],
            "the documents first, then the workspace"
        );
        assert_eq!(windows(cx), 2, "the workspace's Cancel keeps the window");

        let asked = close_answering(b_window, &["No"], cx);
        assert_eq!(asked, ["other.workspace"]);
        assert_eq!(windows(cx), 1, "No closes the window");
        let named = |path: &Path| path.to_string_lossy().into_owned();
        assert_eq!(
            cx.update(|cx| cx
                .global::<crate::preferences::Preferences>()
                .config
                .workspace_files
                .clone()),
            [named(&other), named(&gone), named(&gone)],
            "the closed window's launched panel names its file"
        );

        let (config, _) = quit_and_read_config(&first, &mut vcx).await;
        assert_eq!(
            config.workspace_files,
            [named(&other), named(&gone), named(&gone)],
            "a window that never launched panel 1 leaves the file"
        );
    }

    /// Runs until parked, answering each question in turn; returns the questions asked, and
    /// fails on a question past `answers`.
    fn answering(cx: &mut gpui::VisualTestContext, answers: &[&str]) -> Vec<String> {
        let mut asked = Vec::new();
        let mut quiet = 0;
        while quiet < 10 {
            cx.run_until_parked();
            if let Some((message, _)) = cx.pending_prompt() {
                let answer = answers
                    .get(asked.len())
                    .unwrap_or_else(|| panic!("asked once more: {message}; before: {asked:?}"));
                asked.push(message);
                cx.simulate_prompt_answer(answer);
                quiet = 0;
                continue;
            }
            quiet += 1;
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        asked
    }

    /// PRJ-CONFIG-4 (`launchProjectPanel`'s `else`, Notepad_plus.cpp:7904-7907; `openWorkSpace`,
    /// pp:341-389): a panel shown again reopens config.xml's workspace file. A tree with a file
    /// keeps it when it is that file; another file's unsaved edits are asked about first
    /// (`saveWorkspaceRequest`, pp:935-962), Cancel keeping the tree. A new workspace, whose
    /// edits the hide already asked about, is replaced without a question.
    #[gpui::test]
    async fn a_project_panel_shown_again_reopens_config_xmls_workspace(
        cx: &mut gpui::TestAppContext,
    ) {
        let folder = tempfile::tempdir().expect("folder");
        let dir = folder.path().canonicalize().expect("canonical");
        let (one, other) = (dir.join("one.workspace"), dir.join("other.workspace"));
        seed_workspace(&one, "One");
        seed_workspace(&other, "Other");
        let none = Path::new("");
        let (workspace, mut vcx) = launch_with([&one, none, none], &[44081], cx).await;
        let cx = &mut vcx;
        let panel = panel_of::<1>(&workspace, cx);
        let file =
            |cx: &mut gpui::VisualTestContext| panel.read_with(cx, |p, _| p.workspace_file());
        assert_eq!(file(cx), Some(one.clone()));
        let hide_and_show = |answers: &[&str], cx: &mut gpui::VisualTestContext| {
            workspace.update_in(cx, toggle::<1>);
            let mut asked = answering(cx, &answers[..answers.len().min(1)]);
            workspace.update_in(cx, toggle::<1>);
            asked.extend(answering(cx, &answers[asked.len().min(answers.len())..]));
            asked
        };

        panel.update_in(cx, |p, window, cx| p.open(Some(other.clone()), window, cx));
        cx.run_until_parked();
        assert_eq!(file(cx), Some(other.clone()));
        assert!(
            hide_and_show(&[], cx).is_empty(),
            "a clean tree: nothing asked"
        );
        assert_eq!(
            file(cx),
            Some(one.clone()),
            "shown again, config.xml's file"
        );
        assert_eq!(shown(&panel, cx), ["one.workspace", "  One"]);

        panel.update_in(cx, |p, window, cx| p.open(Some(other.clone()), window, cx));
        cx.run_until_parked();
        panel.update(cx, |p, cx| p.new_project(cx));
        assert_eq!(
            hide_and_show(&["No", "Cancel"], cx),
            ["other.workspace", "Open Workspace"],
            "the hide's question, then saveWorkspaceRequest's"
        );
        assert_eq!(file(cx), Some(other.clone()), "Cancel keeps the tree");
        assert!(panel.read_with(cx, |p, _| p.dirty));
        assert_eq!(
            hide_and_show(&["No", "No"], cx),
            ["other.workspace", "Open Workspace"]
        );
        assert_eq!(file(cx), Some(one.clone()), "No reopens config.xml's file");
        assert!(!panel.read_with(cx, |p, _| p.dirty));

        panel.update_in(cx, |p, window, cx| p.new_workspace(window, cx));
        cx.run_until_parked();
        panel.update(cx, |p, cx| p.new_project(cx));
        assert_eq!(file(cx), None);
        assert_eq!(
            hide_and_show(&["No"], cx),
            ["Project Panel 1"],
            "a new workspace is replaced without saveWorkspaceRequest"
        );
        assert_eq!(file(cx), Some(one.clone()));
        assert_eq!(shown(&panel, cx), ["one.workspace", "  One"]);

        assert!(hide_and_show(&[], cx).is_empty());
        assert_eq!(file(cx), Some(one), "the same file is kept");
    }
}
