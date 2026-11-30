//! The library panel (plan U12): the vault's notes, pinned first and then the most recently
//! changed, filtered as you type, and opened with a click. The index is `notes_core`'s, built off
//! the main thread and kept current from the worktree's change events.

use std::{
    ops::Range,
    path::{Path, PathBuf},
};

use editor::{Editor, EditorEvent};
use gpui::{
    Action, App, Context, DismissEvent, Entity, EntityId, EventEmitter, FocusHandle, Focusable,
    Pixels, Point, SharedString, Subscription, Task, UniformListScrollHandle, WeakEntity, Window,
    actions, anchored, deferred, px, uniform_list,
};
use language::Buffer;
use notes_core::{Index, PathList, Vault, VaultError};
use project::Project;
use theme::ActiveTheme as _;
use ui::{Button, ContextMenu, Icon, IconName, IconSize, Label, ListItem, prelude::*};
use workspace::{
    OpenOptions, Pane, SaveIntent, Workspace,
    dock::{DockPosition, Panel, PanelEvent},
};

use crate::{
    app::{AbrirPasta, AlternarBiblioteca},
    fs::NotesFs,
    ops,
};

actions!(
    agentnotes,
    [
        NovaNota,
        RenomearNota,
        FixarNota,
        ExcluirDosAgentes,
        MoverParaLixo,
        DesfazerOperacao,
        VerLixo
    ]
);

/// More changed paths than this in one batch rebuild the index instead of reading each one.
const REBUILD_ABOVE: usize = 64;

pub struct Library {
    focus: FocusHandle,
    position: DockPosition,
    workspace: WeakEntity<Workspace>,
    vault: Option<PathBuf>,
    notes: Option<Notes>,
    /// A change arrived while the index was being built: build it again when done.
    stale: bool,
    error: Option<SharedString>,
    search: Entity<Editor>,
    rows: Vec<Row>,
    selected: Option<String>,
    scroll: UniformListScrollHandle,
    loading: Option<Task<()>>,
    /// The note being renamed and the field holding its new title.
    renaming: Option<(String, Entity<Editor>)>,
    menu: Option<(Entity<ContextMenu>, Point<Pixels>, Subscription)>,
    undo: Vec<Step>,
    /// The notes in the vault's Trash, while the library shows them instead of the notes.
    trash: Option<Vec<PathBuf>>,
    _subscriptions: Vec<Subscription>,
}

/// One operation the library can undo.
enum Step {
    File(ops::Undo),
    Listed { list: List, path: String, was: bool },
}

/// The two note lists the library keeps under `.agentnotes/`.
#[derive(Clone, Copy)]
enum List {
    Pins,
    /// Notes kept out of every agent's snapshot (R9).
    Excluded,
}

/// What a file operation did, for the library to take in.
#[derive(Default)]
struct Done {
    undo: Option<ops::Undo>,
    /// Notes created, restored or removed (absolute).
    changed: Vec<PathBuf>,
    renamed: Option<(PathBuf, PathBuf)>,
    open: Option<PathBuf>,
    /// The subject's editors close: it moved or left.
    close: bool,
    /// The exclusion list as the operation saved it, under the vault's lock.
    excluded: Option<PathList>,
    /// What the window says once the operation is taken in.
    notice: Option<String>,
}

/// An editor showing a note: its pane, its item and its buffer.
type OpenNote = (Entity<Pane>, EntityId, Entity<Buffer>);

struct Notes {
    vault: Vault,
    index: Index,
    pins: PathList,
    excluded: PathList,
}

impl Notes {
    fn list(&mut self, list: List) -> &mut PathList {
        match list {
            List::Pins => &mut self.pins,
            List::Excluded => &mut self.excluded,
        }
    }
}

struct Row {
    path: String,
    title: SharedString,
    pinned: bool,
    excluded: bool,
}

impl Library {
    pub fn new(workspace: &Workspace, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            let mut editor = Editor::single_line(window, cx);
            editor.set_placeholder_text("Buscar", window, cx);
            editor
        });
        let project = workspace.project().clone();
        let mut subscriptions = vec![
            cx.subscribe(&search, |this, _, event: &EditorEvent, cx| {
                if matches!(event, EditorEvent::BufferEdited) {
                    this.update_rows(cx);
                }
            }),
            cx.subscribe(&project, |this, project, event, cx| match event {
                project::Event::WorktreeAdded(_) if this.vault.is_none() => {
                    this.vault = vault_of(&project, cx);
                    this.load(cx);
                }
                project::Event::WorktreeUpdatedEntries(_, changes) => {
                    let paths = changes
                        .iter()
                        .map(|(path, _, _)| path.as_unix_str().to_owned())
                        .collect();
                    this.refresh(paths, cx);
                }
                _ => {}
            }),
        ];
        if let Some(entity) = workspace.weak_handle().upgrade() {
            // The note open in the window is the one the library's operations act on.
            subscriptions.push(cx.subscribe(&entity, |this, workspace, event, cx| {
                if matches!(event, workspace::Event::ActiveItemChanged)
                    && let Some(path) = active_note(workspace.read(cx), cx)
                    && let Some(rel) = this.relative(&path)
                {
                    this.selected = Some(rel);
                    cx.notify();
                }
            }));
        }
        let mut library = Self {
            focus: cx.focus_handle(),
            position: DockPosition::Left,
            workspace: workspace.weak_handle(),
            vault: vault_of(&project, cx),
            notes: None,
            stale: false,
            error: None,
            search,
            rows: Vec::new(),
            selected: None,
            scroll: UniformListScrollHandle::new(),
            loading: None,
            renaming: None,
            menu: None,
            undo: Vec::new(),
            trash: None,
            _subscriptions: subscriptions,
        };
        library.load(cx);
        library
    }

    pub fn vault(&self) -> Option<&std::path::Path> {
        self.vault.as_deref()
    }

    /// The note the library's operations act on, relative to the vault.
    pub fn selected(&self) -> Option<&str> {
        self.selected.as_deref()
    }

    /// The titles listed now, in order.
    #[cfg(test)]
    pub fn titles(&self) -> Vec<&str> {
        self.rows.iter().map(|row| row.title.as_ref()).collect()
    }

    /// Whether the index is built (or failed), so the list is final.
    #[cfg(test)]
    pub fn is_loaded(&self) -> bool {
        self.loading.is_none()
    }

    pub fn set_query(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.search
            .update(cx, |editor, cx| editor.set_text(query, window, cx));
    }

    /// Opens the note listed at `ix` in the window's active pane.
    pub fn open_row(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.trash.is_some() {
            self.restore_row(ix, window, cx);
            return;
        }
        let (Some(row), Some(root)) = (self.rows.get(ix), self.vault.as_ref()) else {
            return;
        };
        let path = root.join(&row.path);
        self.selected = Some(row.path.clone());
        if let Some(workspace) = self.workspace.upgrade() {
            workspace.update(cx, |workspace, cx| {
                workspace
                    .open_abs_path(path, OpenOptions::default(), window, cx)
                    .detach_and_log_err(cx);
            });
        }
        cx.notify();
    }

    /// Whether the note at `path` is pinned.
    #[cfg(test)]
    pub fn is_pinned(&self, path: &str) -> bool {
        self.notes
            .as_ref()
            .is_some_and(|notes| notes.pins.contains(path))
    }

    /// Creates a note titled after the search, or "Sem título", and opens it.
    pub fn create_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = self.search.read(cx).text(cx);
        self.set_query("", window, cx);
        self.perform(None, window, cx, move |fs, vault| {
            let path = ops::create(fs, vault, &title)?;
            Ok(Done {
                undo: Some(ops::Undo::Created(path.clone())),
                changed: vec![path.clone()],
                open: Some(path),
                ..Done::default()
            })
        });
    }

    /// Opens the title field on the selected note.
    pub fn start_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.selected.clone() else {
            return;
        };
        let title = Path::new(&path)
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default();
        let editor = cx.new(|cx| {
            let mut editor = Editor::single_line(window, cx);
            editor.set_text(title, window, cx);
            editor.select_all(&editor::actions::SelectAll, window, cx);
            editor
        });
        window.focus(&editor.focus_handle(cx), cx);
        self.renaming = Some((path, editor));
        cx.notify();
    }

    /// Renames the note in the title field to what it holds.
    pub fn confirm_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((path, editor)) = self.renaming.take() else {
            return;
        };
        let title = editor.read(cx).text(cx);
        window.focus(&self.focus, cx);
        let Some(from) = self.absolute(&path) else {
            return;
        };
        self.perform(Some(from.clone()), window, cx, move |fs, vault| {
            let Some(ops::Moved { to, excluded }) = ops::rename(fs, vault, &from, &title)? else {
                return Ok(Done::default());
            };
            Ok(Done {
                undo: Some(ops::Undo::Renamed {
                    from: from.clone(),
                    to: to.clone(),
                }),
                renamed: Some((from, to.clone())),
                open: Some(to),
                close: true,
                excluded: Some(excluded),
                ..Done::default()
            })
        });
    }

    fn cancel_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.renaming.take().is_some() {
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    /// Pins the selected note to the top of the list, or unpins it.
    pub fn toggle_pin(&mut self, cx: &mut Context<Self>) {
        self.toggle(List::Pins, cx);
    }

    /// Keeps the selected note out of agents' snapshots, or lets it back in.
    pub fn toggle_excluded(&mut self, cx: &mut Context<Self>) {
        self.toggle(List::Excluded, cx);
    }

    /// The notes excluded from agents as the library holds them, saved or not.
    pub fn excluded(&self) -> Vec<String> {
        self.notes
            .as_ref()
            .map(|notes| notes.excluded.paths().map(str::to_owned).collect())
            .unwrap_or_default()
    }

    #[cfg(test)]
    pub fn is_excluded(&self, path: &str) -> bool {
        self.notes
            .as_ref()
            .is_some_and(|notes| notes.excluded.contains(path))
    }

    fn toggle(&mut self, list: List, cx: &mut Context<Self>) {
        let Some(path) = self.selected.clone() else {
            return;
        };
        let Some(notes) = self.notes.as_mut() else {
            return;
        };
        let was = notes.list(list).contains(&path);
        if self.set_listed(list, path.clone(), !was, cx) {
            self.undo.push(Step::Listed { list, path, was });
        }
    }

    /// Lists or unlists `path` and saves the list. A failed save puts the list back as it is
    /// on disk, so the library never shows an exclusion agents would not honor.
    fn set_listed(
        &mut self,
        list: List,
        path: String,
        listed: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let (Some(notes), Some(root)) = (self.notes.as_mut(), self.vault.clone()) else {
            return false;
        };
        let before = notes.list(list).clone();
        notes.list(list).set(&path, listed);
        let saved = self.save_list(list, &root, cx);
        if !saved && let Some(notes) = self.notes.as_mut() {
            *notes.list(list) = before;
        }
        self.update_rows(cx);
        saved
    }

    /// Saves `list` now, in order with every other change to it: the file is small and the
    /// write atomic, and a save that ran behind a later one would undo it.
    fn save_list(&mut self, list: List, root: &Path, cx: &mut Context<Self>) -> bool {
        let Some(notes) = self.notes.as_mut() else {
            return false;
        };
        match notes.list(list).save(root) {
            Ok(()) => true,
            Err(error) => {
                self.notice(format!("A lista não foi salva: {error}"), cx);
                false
            }
        }
    }

    /// Moves the selected note to the vault's Trash; its edits are saved first.
    pub fn trash_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self
            .selected
            .as_deref()
            .and_then(|path| self.absolute(path))
        else {
            return;
        };
        self.perform(Some(path.clone()), window, cx, move |fs, vault| {
            let (trashed, was_excluded, excluded) = ops::trash(fs, vault, &path)?;
            Ok(Done {
                undo: Some(ops::Undo::Trashed {
                    path: path.clone(),
                    trashed,
                    was_excluded,
                }),
                changed: vec![path],
                close: true,
                excluded: Some(excluded),
                ..Done::default()
            })
        });
    }

    /// Shows the vault's Trash in place of the notes, or the notes again.
    pub fn toggle_trash(&mut self, cx: &mut Context<Self>) {
        if self.trash.take().is_none() {
            let Some(vault) = self.vault.clone() else {
                return;
            };
            match ops::trashed_notes(&vault) {
                Ok(trashed) => self.trash = Some(trashed),
                Err(message) => self.notice(message, cx),
            }
        }
        self.update_rows(cx);
    }

    /// Whether the library shows the Trash.
    #[cfg(test)]
    pub fn is_showing_trash(&self) -> bool {
        self.trash.is_some()
    }

    /// Restores the trashed note listed at `ix` to the vault's top folder, and opens it.
    fn restore_row(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(from) = self.trash.as_ref().and_then(|trash| trash.get(ix)).cloned() else {
            return;
        };
        self.trash = None;
        self.perform(None, window, cx, move |fs, vault| {
            let ops::Moved { to, excluded } = ops::restore(fs, vault, &from)?;
            Ok(Done {
                changed: vec![to.clone()],
                open: Some(to),
                excluded: Some(excluded),
                notice: Some(
                    "A nota restaurada fica fora dos agentes até você incluí-la de novo."
                        .to_owned(),
                ),
                ..Done::default()
            })
        });
    }

    /// Undoes the last create, rename, pin or move to the Trash.
    pub fn undo_last(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.undo.pop() {
            None => {}
            Some(Step::Listed { list, path, was }) => {
                // A failed save keeps the step, so undo can be tried again.
                if !self.set_listed(list, path.clone(), was, cx) {
                    self.undo.push(Step::Listed { list, path, was });
                }
            }
            Some(Step::File(undo)) => {
                let (subject, done) = match &undo {
                    ops::Undo::Created(path) => (
                        Some(path.clone()),
                        Done {
                            changed: vec![path.clone()],
                            close: true,
                            ..Done::default()
                        },
                    ),
                    ops::Undo::Renamed { from, to } => (
                        Some(to.clone()),
                        Done {
                            renamed: Some((to.clone(), from.clone())),
                            close: true,
                            ..Done::default()
                        },
                    ),
                    ops::Undo::Trashed { path, .. } => (
                        None,
                        Done {
                            changed: vec![path.clone()],
                            ..Done::default()
                        },
                    ),
                };
                self.perform(subject, window, cx, move |fs, vault| {
                    let (open, excluded) = ops::undo(fs, vault, undo)?;
                    Ok(Done {
                        open,
                        excluded: Some(excluded),
                        ..done
                    })
                });
            }
        }
    }

    /// Runs `op` off the main thread, after saving the edits of every editor on `subject`, then
    /// takes in what it did.
    fn perform(
        &mut self,
        subject: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
        op: impl FnOnce(&NotesFs, &Path) -> Result<Done, String> + Send + 'static,
    ) {
        let (Some(vault), Some(workspace)) = (self.vault.clone(), self.workspace.upgrade()) else {
            return;
        };
        let Some(fs) = cx.try_global::<NotesFs>().cloned() else {
            return;
        };
        let open = subject
            .as_deref()
            .map(|path| open_notes(workspace.read(cx), path, cx))
            .unwrap_or_default();
        let project = workspace.read(cx).project().clone();
        cx.spawn_in(window, async move |this, cx| {
            for (_, _, buffer) in &open {
                if buffer.read_with(cx, |buffer, _| buffer.is_dirty()) {
                    let saving =
                        project.update(cx, |project, cx| project.save_buffer(buffer.clone(), cx));
                    if let Err(error) = saving.await {
                        this.update(cx, |this, cx| {
                            this.notice(format!("A nota não pôde ser salva antes: {error}"), cx);
                        })
                        .ok();
                        return;
                    }
                }
            }
            let result = cx
                .background_spawn(async move {
                    let result = op(&fs, &vault);
                    #[cfg(test)]
                    tests::after_operation(&vault);
                    result
                })
                .await;
            this.update_in(cx, |this, window, cx| match result {
                Ok(done) => this.take_in(done, open, window, cx),
                Err(message) => this.notice(message, cx),
            })
            .ok();
        })
        .detach();
    }

    fn take_in(
        &mut self,
        done: Done,
        open: Vec<OpenNote>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if done.close {
            for (pane, item, _) in open {
                pane.update(cx, |pane, cx| {
                    pane.close_item_by_id(item, SaveIntent::Skip, window, cx)
                        .detach_and_log_err(cx);
                });
            }
        }
        if let Some(undo) = done.undo {
            self.undo.push(Step::File(undo));
        }
        let vault = self.vault.clone();
        let mut moved = Vec::new();
        if let (Some(notes), Some(root)) = (self.notes.as_mut(), vault.as_deref()) {
            let relative = |path: &Path| {
                path.strip_prefix(root)
                    .ok()
                    .map(|rel| rel.to_string_lossy().into_owned())
            };
            for rel in done.changed.iter().filter_map(|path| relative(path)) {
                if let Err(error) = notes.index.refresh(&notes.vault, &rel) {
                    log::warn!("{error}");
                }
            }
            // The operation moved the exclusions with the note, under the vault's lock. The list on
            // disk is the truth (every change to it is saved at once or undone), and it may have
            // changed since the operation saved it; it is read again, the operation's own list
            // standing in only when the file cannot be read.
            if let Some(excluded) = done.excluded {
                notes.excluded =
                    PathList::agent_exclude_checked(notes.vault.root()).unwrap_or(excluded);
            }
            if let Some((from, to)) = &done.renamed
                && let (Some(from), Some(to)) = (relative(from), relative(to))
            {
                if let Err(error) = notes.index.rename(&notes.vault, &from, &to) {
                    log::warn!("{error}");
                }
                if notes.pins.rename(&from, &to) {
                    moved.push(List::Pins);
                }
                if self.selected.as_deref() == Some(from.as_str()) {
                    self.selected = Some(to);
                }
            }
        }
        if let Some(root) = vault {
            // The note already moved; its pin follows it in memory even when the save fails.
            for list in moved {
                self.save_list(list, &root, cx);
            }
        }
        if let Some(path) = done.open {
            self.selected = self.relative(&path);
            if let Some(workspace) = self.workspace.upgrade() {
                workspace.update(cx, |workspace, cx| {
                    workspace
                        .open_abs_path(path, OpenOptions::default(), window, cx)
                        .detach_and_log_err(cx);
                });
            }
        }
        if let Some(message) = done.notice {
            self.notice(message, cx);
        }
        self.update_rows(cx);
    }

    fn notice(&self, message: String, cx: &mut App) {
        if let Some(workspace) = self.workspace.upgrade() {
            workspace.update(cx, |workspace, cx| {
                crate::app::show_notice(workspace, message, cx);
            });
        }
    }

    fn relative(&self, path: &Path) -> Option<String> {
        let rel = path.strip_prefix(self.vault.as_ref()?).ok()?;
        Some(rel.to_string_lossy().into_owned())
    }

    fn absolute(&self, path: &str) -> Option<PathBuf> {
        Some(self.vault.as_ref()?.join(path))
    }

    fn deploy_menu(
        &mut self,
        ix: usize,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(row) = self.rows.get(ix) else {
            return;
        };
        self.selected = Some(row.path.clone());
        let pin = if row.pinned { "Desafixar" } else { "Fixar" };
        let exclude = if row.excluded {
            "Incluir nos agentes"
        } else {
            "Excluir dos agentes"
        };
        let can_undo = !self.undo.is_empty();
        let focus = self.focus.clone();
        let menu = ContextMenu::build(window, cx, move |menu, _, _| {
            menu.context(focus)
                .action("Nova nota", Box::new(NovaNota))
                .action("Renomear", Box::new(RenomearNota))
                .action(pin, Box::new(FixarNota))
                .action(exclude, Box::new(ExcluirDosAgentes))
                .action("Histórico de versões", Box::new(crate::app::VerVersoes))
                .separator()
                .action("Mover para o Lixo", Box::new(MoverParaLixo))
                .when(can_undo, |menu| {
                    menu.separator()
                        .action("Desfazer", Box::new(DesfazerOperacao))
                })
        });
        window.focus(&menu.focus_handle(cx), cx);
        let dismissed = cx.subscribe_in(&menu, window, |this, _, _: &DismissEvent, _, cx| {
            this.menu = None;
            cx.notify();
        });
        self.menu = Some((menu, position, dismissed));
        cx.notify();
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.vault.clone() else {
            return;
        };
        self.stale = false;
        let building = cx.background_spawn(async move {
            let vault = Vault::open(&root)?;
            let index = Index::build(&vault)?;
            let pins = PathList::pins(&root);
            let excluded = PathList::agent_exclude(&root);
            Ok::<_, VaultError>(Notes {
                vault,
                index,
                pins,
                excluded,
            })
        });
        self.loading = Some(cx.spawn(async move |this, cx| {
            let built = building.await;
            this.update(cx, |this, cx| {
                this.loading = None;
                match built {
                    Ok(notes) => {
                        this.notes = Some(notes);
                        this.error = None;
                    }
                    Err(error) => this.error = Some(error.to_string().into()),
                }
                if this.stale {
                    this.load(cx);
                }
                this.update_rows(cx);
            })
            .ok();
        }));
    }

    /// Takes in what changed on disk, from Agents Notes or any other program.
    fn refresh(&mut self, paths: Vec<String>, cx: &mut Context<Self>) {
        if self.loading.is_some() {
            self.stale = true;
            return;
        }
        let Some(notes) = self.notes.as_mut() else {
            return;
        };
        if paths.len() > REBUILD_ABOVE {
            self.load(cx);
            return;
        }
        for path in paths {
            if let Err(error) = notes.index.refresh(&notes.vault, &path) {
                log::warn!("{error}");
            }
        }
        self.update_rows(cx);
    }

    fn update_rows(&mut self, cx: &mut Context<Self>) {
        if let Some(trash) = &self.trash {
            self.rows = trash
                .iter()
                .map(|path| Row {
                    path: path.to_string_lossy().into_owned(),
                    title: path
                        .file_stem()
                        .map(|stem| stem.to_string_lossy().into_owned())
                        .unwrap_or_default()
                        .into(),
                    pinned: false,
                    excluded: false,
                })
                .collect();
            cx.notify();
            return;
        }
        let query = self.search.read(cx).text(cx);
        self.rows = match &self.notes {
            Some(notes) => notes
                .index
                .search(&query, None, &notes.pins)
                .into_iter()
                .map(|note| Row {
                    path: note.path.clone(),
                    title: note.title.clone().into(),
                    pinned: notes.pins.contains(&note.path),
                    excluded: notes.excluded.contains(&note.path),
                })
                .collect(),
            None => Vec::new(),
        };
        cx.notify();
    }

    fn render_rows(&mut self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<ListItem> {
        range
            .filter_map(|ix| {
                let row = self.rows.get(ix)?;
                let title = match &self.renaming {
                    Some((path, editor)) if *path == row.path => editor.clone().into_any_element(),
                    _ => Label::new(row.title.clone()).truncate().into_any_element(),
                };
                Some(
                    ListItem::new(ix)
                        .toggle_state(self.selected.as_deref() == Some(row.path.as_str()))
                        .when(row.pinned, |item| {
                            item.start_slot(
                                Icon::new(IconName::Pin)
                                    .size(IconSize::Small)
                                    .color(Color::Muted),
                            )
                        })
                        .child(title)
                        .when(row.excluded, |item| {
                            item.end_slot(
                                Icon::new(IconName::Lock)
                                    .size(IconSize::Small)
                                    .color(Color::Muted),
                            )
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_row(ix, window, cx);
                        }))
                        .on_secondary_mouse_down(cx.listener(
                            move |this, event: &gpui::MouseDownEvent, window, cx| {
                                cx.stop_propagation();
                                if this.trash.is_some() {
                                    return;
                                }
                                this.deploy_menu(ix, event.position, window, cx);
                            },
                        )),
                )
            })
            .collect()
    }
}

/// The window's vault: its one visible folder, unless it overlaps the data folder.
fn vault_of(project: &Entity<Project>, cx: &App) -> Option<PathBuf> {
    let worktree = project.read(cx).visible_worktrees(cx).next()?;
    let path = worktree.read(cx).abs_path().to_path_buf();
    let allowed = cx
        .try_global::<crate::fs::NotesFs>()
        .is_none_or(|fs| fs.check_vault(&path).is_ok());
    allowed.then_some(path)
}

/// The note the window's active editor shows.
fn active_note(workspace: &Workspace, cx: &App) -> Option<PathBuf> {
    let editor = workspace.active_item_as::<Editor>(cx)?;
    let buffer = editor.read(cx).buffer().read(cx).as_singleton()?;
    let file = buffer.read(cx).file()?.as_local()?;
    Some(file.abs_path(cx))
}

/// Every editor in the window showing the note at `path`.
fn open_notes(workspace: &Workspace, path: &Path, cx: &App) -> Vec<OpenNote> {
    let mut found = Vec::new();
    for pane in workspace.panes() {
        for item in pane.read(cx).items() {
            let Some(editor) = item.downcast::<Editor>() else {
                continue;
            };
            let Some(buffer) = editor.read(cx).buffer().read(cx).as_singleton() else {
                continue;
            };
            let shows = buffer
                .read(cx)
                .file()
                .and_then(|file| file.as_local())
                .is_some_and(|file| file.abs_path(cx) == path);
            if shows {
                found.push((pane.clone(), item.item_id(), buffer));
            }
        }
    }
    found
}

impl EventEmitter<PanelEvent> for Library {}

impl Focusable for Library {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Library {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors();
        let panel = v_flex()
            .key_context("Biblioteca")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &menu::Confirm, window, cx| {
                this.confirm_rename(window, cx);
            }))
            .on_action(cx.listener(|this, _: &menu::Cancel, window, cx| {
                this.cancel_rename(window, cx);
            }))
            .on_action(cx.listener(|this, _: &RenomearNota, window, cx| {
                this.start_rename(window, cx);
            }))
            .on_action(cx.listener(|this, _: &FixarNota, _, cx| this.toggle_pin(cx)))
            .on_action(cx.listener(|this, _: &ExcluirDosAgentes, _, cx| this.toggle_excluded(cx)))
            .on_action(cx.listener(|this, _: &MoverParaLixo, window, cx| {
                this.trash_selected(window, cx);
            }))
            .on_action(cx.listener(|this, _: &DesfazerOperacao, window, cx| {
                this.undo_last(window, cx);
            }))
            .on_action(cx.listener(|this, _: &VerLixo, _, cx| this.toggle_trash(cx)))
            .size_full()
            .gap_2()
            .p_2()
            .bg(colors.panel_background);
        let Some(vault) = &self.vault else {
            return panel.child(
                Button::new("abrir-pasta", "Abrir pasta…")
                    .on_click(|_, window, cx| window.dispatch_action(AbrirPasta.boxed_clone(), cx)),
            );
        };
        let name = vault
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| vault.display().to_string());
        let list = if let Some(error) = &self.error {
            Label::new(error.clone())
                .color(Color::Error)
                .into_any_element()
        } else if self.notes.is_none() {
            Label::new("Carregando…")
                .color(Color::Muted)
                .into_any_element()
        } else if self.rows.is_empty() && self.trash.is_some() {
            Label::new("O Lixo está vazio")
                .color(Color::Muted)
                .into_any_element()
        } else if self.rows.is_empty() {
            Label::new("Nenhuma nota")
                .color(Color::Muted)
                .into_any_element()
        } else {
            uniform_list(
                "notas",
                self.rows.len(),
                cx.processor(|this, range, _window, cx| this.render_rows(range, cx)),
            )
            .track_scroll(&self.scroll)
            .flex_1()
            .into_any_element()
        };
        let showing_trash = self.trash.is_some();
        let header = h_flex()
            .justify_between()
            .gap_2()
            .child(
                Label::new(if showing_trash {
                    "Lixo".to_owned()
                } else {
                    name
                })
                .truncate(),
            )
            .child(
                h_flex()
                    .gap_1()
                    .child(
                        Button::new("ver-lixo", if showing_trash { "Notas" } else { "Lixo" })
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_trash(cx))),
                    )
                    .child(
                        Button::new("abrir-ajustes", "Ajustes").on_click(cx.listener(
                            |_, _, window, cx| {
                                window.dispatch_action(Box::new(crate::app::AbrirAjustes), cx);
                            },
                        )),
                    ),
            );
        panel
            .child(header)
            .when(!showing_trash, |panel| {
                panel.child(
                    div()
                        .px_2()
                        .py_1()
                        .border_1()
                        .border_color(colors.border)
                        .rounded_sm()
                        .child(self.search.clone()),
                )
            })
            .child(list)
            .children(self.menu.as_ref().map(|(menu, position, _)| {
                deferred(anchored().position(*position).child(menu.clone())).with_priority(3)
            }))
    }
}

impl Panel for Library {
    fn persistent_name() -> &'static str {
        "Biblioteca"
    }

    fn panel_key() -> &'static str {
        "Biblioteca"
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

    fn default_size(&self, _window: &Window, _cx: &App) -> Pixels {
        px(260.)
    }

    fn icon(&self, _window: &Window, _cx: &App) -> Option<IconName> {
        Some(IconName::FileTree)
    }

    fn icon_tooltip(&self, _window: &Window, _cx: &App) -> Option<&'static str> {
        Some("Biblioteca")
    }

    fn toggle_action(&self) -> Box<dyn Action> {
        Box::new(AlternarBiblioteca)
    }

    fn activation_priority(&self) -> u32 {
        1
    }

    fn starts_open(&self, _window: &Window, _cx: &App) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{open_vault, tests::app_state};
    use gpui::{TestAppContext, VisualTestContext};
    use notes_core::VaultLock;
    use run_workspace::{ExcludeSet, RelPath, RunWorkspace, Scope};

    /// Runs the window until `done`, at most `rounds` times, advancing the clock the worktree's
    /// scanner waits on.
    fn settle(
        cx: &mut VisualTestContext,
        rounds: usize,
        mut done: impl FnMut(&mut VisualTestContext) -> bool,
    ) -> bool {
        for _ in 0..rounds {
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(100));
            cx.run_until_parked();
            if done(cx) {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        false
    }

    /// The vault at `vault` open in a window, its library loaded.
    async fn library_of(
        cx: &mut TestAppContext,
        data: &Path,
        vault: &Path,
    ) -> (Entity<Library>, VisualTestContext) {
        let app_state = app_state(cx, data);
        let vault = vault.to_path_buf();
        let opened = cx
            .update(|cx| open_vault(vault, Vec::new(), app_state, cx))
            .await
            .expect("the vault opens");
        let workspace = opened.workspace.clone();
        let mut cx = VisualTestContext::from_window(opened.window.into(), cx);
        let library = workspace
            .read_with(&cx, |w, cx| w.panel::<Library>(cx))
            .expect("the library is docked");
        assert!(settle(&mut cx, 500, |cx| library
            .read_with(cx, |library, _| library.is_loaded())));
        (library, cx)
    }

    fn select(library: &Entity<Library>, cx: &mut VisualTestContext, title: &str) {
        let ix = library
            .read_with(cx, |library, _| {
                library.titles().iter().position(|t| *t == title)
            })
            .expect("listed");
        library.update_in(cx, |library, window, cx| library.open_row(ix, window, cx));
    }

    fn rename_selected(library: &Entity<Library>, cx: &mut VisualTestContext, title: &str) {
        library.update_in(cx, |library, window, cx| {
            library.start_rename(window, cx);
            let editor = library.renaming.as_ref().expect("renaming").1.clone();
            editor.update(cx, |editor, cx| editor.set_text(title, window, cx));
            library.confirm_rename(window, cx);
        });
    }

    /// A snapshot holds the vault's lock from reading the exclusions to its last copy. An
    /// excluded note renamed meanwhile must not reach it under the new name: the rename is
    /// refused while the lock is held, and the note stays where it is.
    #[gpui::test]
    async fn an_excluded_note_is_not_renamed_into_a_running_snapshot(cx: &mut TestAppContext) {
        let scratch = tempfile::tempdir().expect("scratch");
        let root = scratch.path().canonicalize().expect("real path");
        let (data, vault, runs) = (root.join("data"), root.join("vault"), root.join("runs"));
        for folder in [&data, &vault, &runs] {
            std::fs::create_dir_all(folder).expect("folder");
        }
        std::fs::write(vault.join("Segredo.md"), "segredo\n").expect("note");
        std::fs::write(vault.join("Fica.md"), "fica\n").expect("note");
        let (library, mut cx) = library_of(cx, &data, &vault).await;
        select(&library, &mut cx, "Segredo");
        library.update(&mut cx, |library, cx| library.toggle_excluded(cx));
        assert!(settle(&mut cx, 500, |_| PathList::agent_exclude(&vault)
            .contains("Segredo.md")));

        // The snapshot starts: it takes the lock and reads what is excluded.
        let lock = VaultLock::acquire(&vault).expect("the snapshot's lock");
        let listed = library.read_with(&cx, |library, _| library.excluded());
        let exclude = ExcludeSet::new(
            PathList::agent_exclude_checked(&vault)
                .expect("list")
                .paths()
                .map(str::to_owned)
                .chain(listed)
                .map(|path| RelPath::new(&path).expect("relative")),
        );

        rename_selected(&library, &mut cx, "Aberta");
        let moved = vault.join("Aberta.md");
        settle(&mut cx, 50, |_| moved.exists());

        let (run, _) = RunWorkspace::from_vault(&runs, "b1", &vault, &Scope::Vault, &exclude)
            .expect("snapshot");
        drop(lock);
        assert!(
            !run.snapshot_dir().join("Aberta.md").exists(),
            "the excluded note reached the snapshot under its new name"
        );
        assert!(!run.snapshot_dir().join("Segredo.md").exists());
        assert!(run.snapshot_dir().join("Fica.md").exists());
        assert!(
            vault.join("Segredo.md").exists(),
            "the refused rename left it"
        );

        // With the lock free, the rename goes, and the exclusion follows it on disk.
        rename_selected(&library, &mut cx, "Aberta");
        assert!(settle(&mut cx, 500, |_| {
            let excluded = PathList::agent_exclude(&vault);
            moved.exists() && excluded.contains("Aberta.md") && !excluded.contains("Segredo.md")
        }));
    }

    /// The Trash keeps no record of a note's folder, so a note restored from it lands at the
    /// vault's top: an excluded note must stay excluded there.
    #[gpui::test]
    async fn an_excluded_note_restored_from_the_trash_stays_excluded(cx: &mut TestAppContext) {
        let scratch = tempfile::tempdir().expect("scratch");
        let root = scratch.path().canonicalize().expect("real path");
        let (data, vault) = (root.join("data"), root.join("vault"));
        std::fs::create_dir_all(&data).expect("data");
        std::fs::create_dir_all(vault.join("Pasta")).expect("vault");
        std::fs::write(vault.join("Pasta/Segredo.md"), "segredo\n").expect("note");
        let (library, mut cx) = library_of(cx, &data, &vault).await;
        select(&library, &mut cx, "Segredo");
        library.update(&mut cx, |library, cx| library.toggle_excluded(cx));
        assert!(settle(&mut cx, 500, |_| PathList::agent_exclude(&vault)
            .contains("Pasta/Segredo.md")));

        library.update_in(&mut cx, |library, window, cx| {
            library.trash_selected(window, cx)
        });
        assert!(settle(&mut cx, 500, |_| !vault
            .join("Pasta/Segredo.md")
            .exists()));
        library.update(&mut cx, |library, cx| library.toggle_trash(cx));
        library.update_in(&mut cx, |library, window, cx| {
            library.open_row(0, window, cx)
        });
        let back = vault.join("Segredo.md");
        assert!(settle(&mut cx, 500, |_| back.exists()), "restored");
        assert!(
            settle(&mut cx, 100, |_| PathList::agent_exclude(&vault)
                .contains("Segredo.md")),
            "the restored note lost its exclusion: {:?}",
            PathList::agent_exclude(&vault).paths().collect::<Vec<_>>()
        );
    }

    type AfterOperation = Box<dyn FnOnce() + Send>;

    /// What a test has happen in a vault after an operation ends, before the library takes its
    /// result in. Keyed by vault, since tests run side by side.
    static AFTER_OPERATION: std::sync::Mutex<std::collections::BTreeMap<PathBuf, AfterOperation>> =
        std::sync::Mutex::new(std::collections::BTreeMap::new());

    pub(super) fn after_operation(vault: &Path) {
        let then = AFTER_OPERATION
            .lock()
            .ok()
            .and_then(|mut hooks| hooks.remove(vault));
        if let Some(then) = then {
            then();
        }
    }

    /// The list a move saved can be older than the one on disk when the library takes the move
    /// in: an exclusion saved meanwhile (by the library itself, the CLI or another window) must
    /// still show, never be dropped from what the library holds.
    #[gpui::test]
    async fn an_exclusion_saved_as_a_move_ends_is_kept(cx: &mut TestAppContext) {
        let scratch = tempfile::tempdir().expect("scratch");
        let root = scratch.path().canonicalize().expect("real path");
        let (data, vault) = (root.join("data"), root.join("vault"));
        for folder in [&data, &vault] {
            std::fs::create_dir_all(folder).expect("folder");
        }
        std::fs::write(vault.join("Uma.md"), "uma\n").expect("note");
        std::fs::write(vault.join("Outra.md"), "outra\n").expect("note");
        let (library, mut cx) = library_of(cx, &data, &vault).await;
        let at = vault.clone();
        AFTER_OPERATION.lock().expect("hooks").insert(
            vault.clone(),
            Box::new(move || {
                let mut list = PathList::agent_exclude_checked(&at).expect("list");
                list.set("Outra.md", true);
                list.save(&at).expect("save");
            }),
        );
        select(&library, &mut cx, "Uma");
        rename_selected(&library, &mut cx, "Nova");
        assert!(settle(&mut cx, 500, |_| vault.join("Nova.md").exists()));
        settle(&mut cx, 20, |_| false);
        assert!(
            library.read_with(&cx, |library, _| library.is_excluded("Outra.md")),
            "the library dropped an exclusion saved as the move ended"
        );
    }

    /// A snapshot counts the exclusions the library holds besides the saved ones; a move reads
    /// only the saved ones. They agree because the library holds no exclusion it could not
    /// save: while another holds the vault's lock, excluding a note is taken back.
    #[gpui::test]
    async fn an_exclusion_that_cannot_be_saved_is_not_held(cx: &mut TestAppContext) {
        let scratch = tempfile::tempdir().expect("scratch");
        let root = scratch.path().canonicalize().expect("real path");
        let (data, vault) = (root.join("data"), root.join("vault"));
        for folder in [&data, &vault] {
            std::fs::create_dir_all(folder).expect("folder");
        }
        std::fs::write(vault.join("Segredo.md"), "segredo\n").expect("note");
        let (library, mut cx) = library_of(cx, &data, &vault).await;
        select(&library, &mut cx, "Segredo");

        let lock = VaultLock::acquire(&vault).expect("another holder's lock");
        library.update(&mut cx, |library, cx| library.toggle_excluded(cx));
        settle(&mut cx, 5, |_| false);
        assert!(!library.read_with(&cx, |library, _| library.is_excluded("Segredo.md")));
        assert!(
            library
                .read_with(&cx, |library, _| library.excluded())
                .is_empty()
        );
        drop(lock);
        assert!(!PathList::agent_exclude(&vault).contains("Segredo.md"));
    }

    /// Aplicar's deletion moves a note to the Trash with the raw primitive, keeping no record of
    /// its exclusion, and the Trash keeps no record of its folder. A note restored from the Lixo
    /// to the vault's top must come back excluded, whatever its history, and a snapshot must
    /// leave it out.
    #[gpui::test]
    async fn a_note_aplicar_trashed_comes_back_from_the_lixo_excluded(cx: &mut TestAppContext) {
        let scratch = tempfile::tempdir().expect("scratch");
        let root = scratch.path().canonicalize().expect("real path");
        let (data, vault, runs) = (root.join("data"), root.join("vault"), root.join("runs"));
        for folder in [&data, &vault, &runs] {
            std::fs::create_dir_all(folder).expect("folder");
        }
        std::fs::create_dir(vault.join("Pasta")).expect("folder");
        let note = vault.join("Pasta/Segredo.md");
        std::fs::write(&note, "segredo\n").expect("note");
        std::fs::write(vault.join("Fica.md"), "fica\n").expect("note");
        let mut list = PathList::agent_exclude_checked(&vault).expect("list");
        list.set("Pasta/Segredo.md", true);
        list.save(&vault).expect("save");
        let trash = vault.join("Trash");
        std::fs::create_dir(&trash).expect("trash");
        let binding = safe_save::FileBinding::destination(&note).expect("binding");
        safe_save::trash_bound_into(&note, &binding, &trash).expect("Aplicar's deletion");

        let (library, mut cx) = library_of(cx, &data, &vault).await;
        let notices = |cx: &mut VisualTestContext| {
            library.read_with(cx, |library, cx| {
                let workspace = library.workspace.upgrade().expect("workspace");
                workspace.read(cx).notification_ids().len()
            })
        };
        let before = notices(&mut cx);
        library.update(&mut cx, |library, cx| library.toggle_trash(cx));
        library.update_in(&mut cx, |library, window, cx| {
            library.open_row(0, window, cx)
        });
        let back = vault.join("Segredo.md");
        assert!(settle(&mut cx, 500, |_| back.exists()), "restored");
        settle(&mut cx, 20, |_| false);
        assert_eq!(
            notices(&mut cx),
            before + 1,
            "the window says the note stays out of agents"
        );
        assert!(
            PathList::agent_exclude_checked(&vault)
                .expect("list")
                .contains("Segredo.md"),
            "the note came back from the Lixo within agents' reach"
        );

        let listed = library.read_with(&cx, |library, _| library.excluded());
        let exclude = ExcludeSet::new(
            PathList::agent_exclude_checked(&vault)
                .expect("list")
                .paths()
                .map(str::to_owned)
                .chain(listed)
                .map(|path| RelPath::new(&path).expect("relative")),
        );
        let (run, _) = RunWorkspace::from_vault(&runs, "b6", &vault, &Scope::Vault, &exclude)
            .expect("snapshot");
        assert!(!run.snapshot_dir().join("Segredo.md").exists());
        assert!(run.snapshot_dir().join("Fica.md").exists());
    }
}
