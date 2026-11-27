//! The library panel (plan U12): the vault's notes, pinned first and then the most recently
//! changed, filtered as you type, and opened with a click. The index is `notes_core`'s, built off
//! the main thread and kept current from the worktree's change events.

use std::{ops::Range, path::PathBuf};

use editor::{Editor, EditorEvent};
use gpui::{
    Action, App, Context, Entity, EventEmitter, FocusHandle, Focusable, Pixels, SharedString,
    Subscription, Task, UniformListScrollHandle, WeakEntity, Window, px, uniform_list,
};
use notes_core::{Index, PathList, Vault, VaultError};
use project::Project;
use theme::ActiveTheme as _;
use ui::{Button, Icon, IconName, IconSize, Label, ListItem, prelude::*};
use workspace::{
    OpenOptions, Workspace,
    dock::{DockPosition, Panel, PanelEvent},
};

use crate::app::{AbrirPasta, AlternarBiblioteca};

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
    _subscriptions: Vec<Subscription>,
}

struct Notes {
    vault: Vault,
    index: Index,
    pins: PathList,
}

struct Row {
    path: String,
    title: SharedString,
    pinned: bool,
}

impl Library {
    pub fn new(workspace: &Workspace, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            let mut editor = Editor::single_line(window, cx);
            editor.set_placeholder_text("Buscar", window, cx);
            editor
        });
        let project = workspace.project().clone();
        let subscriptions = vec![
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
            _subscriptions: subscriptions,
        };
        library.load(cx);
        library
    }

    pub fn vault(&self) -> Option<&std::path::Path> {
        self.vault.as_deref()
    }

    /// The titles listed now, in order.
    pub fn titles(&self) -> Vec<&str> {
        self.rows.iter().map(|row| row.title.as_ref()).collect()
    }

    /// Whether the index is built (or failed), so the list is final.
    pub fn is_loaded(&self) -> bool {
        self.loading.is_none()
    }

    pub fn set_query(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.search
            .update(cx, |editor, cx| editor.set_text(query, window, cx));
    }

    /// Opens the note listed at `ix` in the window's active pane.
    pub fn open_row(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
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

    fn load(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.vault.clone() else {
            return;
        };
        self.stale = false;
        let building = cx.background_spawn(async move {
            let vault = Vault::open(&root)?;
            let index = Index::build(&vault)?;
            let pins = PathList::pins(&root);
            Ok::<_, VaultError>(Notes { vault, index, pins })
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

    /// Takes in what changed on disk, from Agent Notes or any other program.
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
                        .child(Label::new(row.title.clone()).truncate())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_row(ix, window, cx);
                        })),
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
        panel
            .child(Label::new(name).truncate())
            .child(
                div()
                    .px_2()
                    .py_1()
                    .border_1()
                    .border_color(colors.border)
                    .rounded_sm()
                    .child(self.search.clone()),
            )
            .child(list)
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
