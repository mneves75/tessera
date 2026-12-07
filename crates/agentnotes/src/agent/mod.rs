//! The agent dock (plan U13): pick an agent, what of the vault it sees (Nota, Pasta or Cofre,
//! less the notes excluded from agents) and whether it may edit; then the run, in
//! `agent_panel`'s view, on a snapshot under the data folder and inside the sandbox.
//! Nothing reaches the vault until the user applies the review.

pub mod setup;

use std::cell::RefCell;
use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use agent_panel::panel::{AgentPanelEvent, AgentPanelView, PanelHost, Starter, Unsaved};
use agent_panel::policy::Mode;
use agent_panel::sandbox::{AgentId, HomeLock, SandboxError, SandboxSpec};
use agent_panel::store::{AgentRun, RunError, START_DEADLINE, sandboxed_command};
use anyhow::anyhow;
use editor::Editor;
use gpui::{
    Action, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, Pixels,
    SharedString, Subscription, Task, WeakEntity, Window, px,
};
use notes_core::PathList;
use project::{LocalProjectFlags, Project};
use run_workspace::{ExcludeSet, RelPath, RunWorkspace, Scope, ScopeCount};
use ui::{Button, ButtonStyle, Label, prelude::*};
use workspace::{
    AppState, Workspace,
    dock::{DockPosition, Panel, PanelEvent},
};

use crate::app::AlternarAgente;
use crate::library::Library;
use setup::Backend;

/// What of the vault the run sees, as the user picked it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    Nota,
    Pasta,
    Cofre,
}

pub struct AgentDock {
    focus: FocusHandle,
    position: DockPosition,
    workspace: WeakEntity<Workspace>,
    library: Option<WeakEntity<Library>>,
    agent: AgentId,
    reach: Reach,
    mode: Mode,
    /// The scope's count, or why the exclusion list could not be read.
    count: Option<Result<ScopeCount, SharedString>>,
    counting: Option<Task<()>>,
    notice: Option<SharedString>,
    busy: Option<Task<()>>,
    run: Option<Run>,
    _subscriptions: Vec<Subscription>,
}

struct Run {
    view: Entity<AgentPanelView>,
    title: SharedString,
    _applied: Subscription,
}

impl AgentDock {
    pub fn new(workspace: &Workspace, cx: &mut Context<Self>) -> Self {
        let mut dock = Self {
            focus: cx.focus_handle(),
            position: DockPosition::Right,
            workspace: workspace.weak_handle(),
            library: None,
            agent: AgentId::Claude,
            reach: Reach::Cofre,
            mode: Mode::Perguntar,
            count: None,
            counting: None,
            notice: None,
            busy: None,
            run: None,
            _subscriptions: Vec::new(),
        };
        dock.watch_library(workspace, cx);
        // Built inside the workspace's own update, which `recount` reads: count once it ends.
        cx.spawn(async move |this, cx| this.update(cx, |this, cx| this.recount(cx)).ok())
            .detach();
        dock
    }

    /// The count follows the library: its selection and its excluded notes.
    fn watch_library(&mut self, workspace: &Workspace, cx: &mut Context<Self>) {
        if let Some(library) = workspace.panel::<Library>(cx) {
            self.library = Some(library.downgrade());
            self._subscriptions
                .push(cx.observe(&library, |this, _, cx| this.recount(cx)));
        }
    }

    #[cfg(test)]
    pub fn run_view(&self) -> Option<&Entity<AgentPanelView>> {
        self.run.as_ref().map(|run| &run.view)
    }

    #[cfg(test)]
    pub fn count(&self) -> Option<ScopeCount> {
        self.count
            .as_ref()
            .and_then(|count| count.as_ref().ok().copied())
    }

    /// The library's excluded notes as it holds them, saved or not.
    fn listed(&self, cx: &App) -> Vec<String> {
        self.library(cx)
            .map(|library| library.read(cx).excluded())
            .unwrap_or_default()
    }

    pub fn set_agent(&mut self, agent: AgentId, cx: &mut Context<Self>) {
        self.agent = agent;
        self.notice = None;
        self.refuse_withheld(agent, cx);
        cx.notify();
    }

    /// Whether `agent` is withheld here; the notice then says why.
    fn refuse_withheld(&mut self, agent: AgentId, cx: &mut Context<Self>) -> bool {
        let withheld = cx
            .try_global::<Backend>()
            .is_some_and(|backend| backend.is_withheld(agent));
        if withheld {
            self.notice = Some(setup::WITHHELD_REASON.into());
            cx.notify();
        }
        withheld
    }

    pub fn set_reach(&mut self, reach: Reach, cx: &mut Context<Self>) {
        self.reach = reach;
        self.recount(cx);
    }

    pub fn set_mode(&mut self, mode: Mode, cx: &mut Context<Self>) {
        self.mode = mode;
        cx.notify();
    }

    fn library(&self, cx: &App) -> Option<Entity<Library>> {
        if let Some(library) = self.library.as_ref().and_then(WeakEntity::upgrade) {
            return Some(library);
        }
        self.workspace.upgrade()?.read(cx).panel::<Library>(cx)
    }

    fn vault(&self, cx: &App) -> Option<PathBuf> {
        Some(self.library(cx)?.read(cx).vault()?.to_path_buf())
    }

    /// The scope `reach` names now, or why there is none.
    fn scope(&self, cx: &App) -> Result<Scope, SharedString> {
        if self.reach == Reach::Cofre {
            return Ok(Scope::Vault);
        }
        let selected = self
            .library(cx)
            .and_then(|library| library.read(cx).selected().map(str::to_owned))
            .ok_or_else(|| SharedString::from("Abra uma nota para escolher Nota ou Pasta."))?;
        let path = |p: &str| RelPath::new(p).map_err(|e| SharedString::from(e.to_string()));
        Ok(match self.reach {
            Reach::Nota => Scope::Note(path(&selected)?),
            _ => match selected.rsplit_once('/') {
                Some((folder, _)) => Scope::Folder(path(folder)?),
                None => Scope::Vault,
            },
        })
    }

    fn recount(&mut self, cx: &mut Context<Self>) {
        self.count = None;
        let (Some(vault), Ok(scope)) = (self.vault(cx), self.scope(cx)) else {
            self.counting = None;
            cx.notify();
            return;
        };
        let listed = self.listed(cx);
        let task = cx.background_spawn(async move {
            let exclude = match excluded(&vault, listed) {
                Ok(exclude) => exclude,
                Err(error) => return Some(Err(format!("{error:#}").into())),
            };
            run_workspace::count(&vault, &scope, &exclude).ok().map(Ok)
        });
        self.counting = Some(cx.spawn(async move |this, cx| {
            let count = task.await;
            this.update(cx, |this, cx| {
                this.count = count;
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Iniciar: snapshots the scope, then hands the run to `agent_panel`'s view.
    pub fn iniciar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.run.is_some() || self.busy.is_some() || self.refuse_withheld(self.agent, cx) {
            return;
        }
        let Some(backend) = cx.try_global::<Backend>() else {
            return;
        };
        let (Some(vault), Some(workspace)) = (self.vault(cx), self.workspace.upgrade()) else {
            self.notice = Some("Abra uma pasta de notas primeiro.".into());
            cx.notify();
            return;
        };
        let scope = match self.scope(cx) {
            Ok(scope) => scope,
            Err(notice) => {
                self.notice = Some(notice);
                cx.notify();
                return;
            }
        };
        let (agent, mode) = (self.agent, self.mode);
        let data = backend.data.clone();
        let listed = self.listed(cx);
        let id = format!("{}-{}", agent.config().name, uuid::Uuid::new_v4().simple());
        let snapshot = cx.background_spawn({
            let (data, id, vault, scope) = (data.clone(), id.clone(), vault.clone(), scope.clone());
            async move {
                let run = take_snapshot(&data, &id, &vault, &scope, listed)?;
                let tmp = data.join("run-tmp").join(&id);
                std::fs::create_dir_all(&tmp)?;
                let tmp = RunTmp(std::fs::canonicalize(&tmp)?);
                anyhow::Ok((run, tmp))
            }
        });
        let title: SharedString =
            format!("{} · {}", setup::name(agent), scope_label(&scope)).into();
        self.notice = None;
        self.busy = Some(cx.spawn_in(window, async move |this, cx| {
            let made = snapshot.await;
            this.update_in(cx, |this, window, cx| {
                this.busy = None;
                let (run_workspace, tmp) = match made {
                    Ok(made) => made,
                    Err(error) => {
                        this.notice =
                            Some(format!("A cópia para o agente falhou: {error:#}").into());
                        cx.notify();
                        return;
                    }
                };
                let Some(backend) = cx.try_global::<Backend>() else {
                    return;
                };
                let snapshot = run_workspace.snapshot_dir();
                let app_state = workspace.read(cx).app_state().clone();
                let host = PanelHost {
                    start: starter(backend, app_state, agent, mode, snapshot, tmp),
                    workspace: run_workspace,
                    vault: vault.clone(),
                    unsaved: unsaved(workspace.downgrade(), vault.clone()),
                };
                let view = cx.new(|cx| AgentPanelView::new(host, cx));
                let applied = cx.subscribe(&view, move |this, _, event, cx| {
                    let AgentPanelEvent::Applied(paths) = event;
                    this.reload(&vault, paths, cx);
                });
                view.update(cx, |view, cx| view.start(window, cx));
                this.run = Some(Run {
                    view,
                    title,
                    _applied: applied,
                });
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Nova conversa: drops the run (its agent, its snapshot's view and its home's lock).
    pub fn nova_conversa(&mut self, cx: &mut Context<Self>) {
        self.run = None;
        self.recount(cx);
    }

    /// Open notes Aplicar wrote, without unsaved edits, show the new text at once.
    fn reload(&mut self, vault: &Path, paths: &[RelPath], cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let written: HashSet<PathBuf> = paths.iter().map(|p| vault.join(p.as_str())).collect();
        let project = workspace.read(cx).project().clone();
        let mut buffers = Vec::new();
        for (path, buffer) in open_buffers(workspace.read(cx), cx) {
            if written.contains(&path) && !buffer.read(cx).is_dirty() {
                buffers.push(buffer);
            }
        }
        if !buffers.is_empty() {
            project
                .update(cx, |project, cx| {
                    project.reload_buffers(buffers.into_iter().collect(), false, cx)
                })
                .detach_and_log_err(cx);
        }
    }

    fn install(&mut self, agent: AgentId, cx: &mut Context<Self>) {
        if self.refuse_withheld(agent, cx) {
            return;
        }
        let Some(backend) = cx.try_global::<Backend>() else {
            return;
        };
        let Some(http) = backend.http.clone() else {
            self.notice = Some("A instalação está desligada.".into());
            cx.notify();
            return;
        };
        let (env, data) = (backend.login_env.clone(), backend.data.clone());
        self.notice = Some(format!("Instalando {}…", setup::name(agent)).into());
        let task = cx.background_spawn(setup::install_agent(http, env, data, agent));
        self.busy = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                this.busy = None;
                this.notice = Some(match result {
                    Ok(version) => format!("{} {version} instalado.", setup::name(agent)).into(),
                    Err(error) => format!("A instalação falhou: {error:#}").into(),
                });
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn sign_in(&mut self, agent: AgentId, cx: &mut Context<Self>) {
        if self.refuse_withheld(agent, cx) {
            return;
        }
        let Some(backend) = cx.try_global::<Backend>() else {
            return;
        };
        let command = match setup::sign_in_command(&backend.data, agent) {
            Ok(Some(command)) => command,
            Ok(None) => {
                self.notice = Some(
                    format!(
                        "{} entra pelo próprio agente, na conversa.",
                        setup::name(agent)
                    )
                    .into(),
                );
                cx.notify();
                return;
            }
            Err(error) => {
                self.notice = Some(format!("{error:#}").into());
                cx.notify();
                return;
            }
        };
        let (program, args) = command;
        let home = backend.agent_home(agent);
        let tmp = backend
            .data
            .join("run-tmp")
            .join(format!("login-{}", agent.config().name));
        let task = cx.background_spawn(setup::sign_in(
            program,
            args,
            home,
            backend.home.clone(),
            backend.login_env.clone(),
            tmp,
        ));
        self.notice = Some("Conclua o login no navegador.".into());
        self.busy = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                this.busy = None;
                this.notice = Some(match result {
                    Ok(()) => format!("{} conectado.", setup::name(agent)).into(),
                    Err(error) => format!("{error:#}").into(),
                });
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }
}

/// The notes kept from agents: the vault's saved list and the library's `listed` (an
/// exclusion whose save failed still counts). A list that cannot be read is an error, never
/// "nothing excluded".
fn excluded(vault: &Path, listed: Vec<String>) -> anyhow::Result<ExcludeSet> {
    let saved = PathList::agent_exclude_checked(vault)?;
    let paths = saved
        .paths()
        .map(str::to_owned)
        .chain(listed)
        .map(|path| RelPath::new(&path).map_err(|e| anyhow!("{path}: {e}")))
        .collect::<anyhow::Result<Vec<_>>>()?;
    Ok(ExcludeSet::new(paths))
}

/// The run `id`'s snapshot of `vault`'s `scope`, less the notes [`excluded`] names. The vault's
/// lock is held from reading the exclusions to the last copy, so an import or a list save cannot
/// put a note in the vault that the list read here does not yet cover.
fn take_snapshot(
    data: &Path,
    id: &str,
    vault: &Path,
    scope: &Scope,
    listed: Vec<String>,
) -> anyhow::Result<RunWorkspace> {
    let _lock = notes_core::VaultLock::acquire(vault)?;
    let exclude = excluded(vault, listed)?;
    #[cfg(test)]
    tests::after_exclusions();
    let (run, _report) = RunWorkspace::from_vault(data, id, vault, scope, &exclude)?;
    Ok(run)
}

fn scope_label(scope: &Scope) -> String {
    match scope {
        Scope::Vault => "Cofre".into(),
        Scope::Folder(folder) => format!("Pasta {}", folder.as_str()),
        Scope::Note(note) => format!("Nota {}", note.as_str()),
    }
}

/// The run's temp folder, removed with the run.
struct RunTmp(PathBuf);

impl Drop for RunTmp {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

/// Each start (and Tentar de novo) locks the agent's home, builds the sandboxed command and
/// starts the agent on a project over the snapshot alone.
fn starter(
    backend: &Backend,
    app_state: std::sync::Arc<AppState>,
    agent: AgentId,
    mode: Mode,
    snapshot: PathBuf,
    tmp: RunTmp,
) -> Starter {
    let launch = backend.launch.clone();
    let home = backend.agent_home(agent);
    let (user_home, login_env) = (backend.home.clone(), backend.login_env.clone());
    let lock: Rc<RefCell<Option<HomeLock>>> = Rc::default();
    Box::new(move |cx: &mut App| {
        // The previous attempt's lock goes first, or this one would find the home busy.
        lock.borrow_mut().take();
        let command = (|| {
            let held = home.prepare().map_err(|error| match error {
                SandboxError::Busy { .. } => RunError::Other(anyhow!(
                    "Outra conversa com {} está aberta.",
                    setup::name(agent)
                )),
                error => RunError::Sandbox(error),
            })?;
            let launch = launch(agent)?;
            let config_dir = std::fs::canonicalize(home.config_dir())
                .map_err(|error| RunError::Other(error.into()))?;
            let spec = SandboxSpec {
                home: user_home.clone(),
                snapshot: snapshot.clone(),
                snapshot_writable: mode == Mode::Editar,
                run_tmp: tmp.0.clone(),
                agent_dir: launch.agent_dir,
                node_dir: launch.node_dir,
                agent,
                config_dir,
                extra_read: Vec::new(),
            };
            let env = home.agent_env(login_env.clone(), &user_home, &tmp.0);
            let command = sandboxed_command(&spec, &env, &launch.program, &launch.args)?;
            *lock.borrow_mut() = Some(held);
            Ok::<_, RunError>(command)
        })();
        let command = match command {
            Ok(command) => command,
            Err(error) => return Task::ready(Err(error)),
        };
        // Its own file system, not the notes': the project only reads the snapshot.
        let fs = ::fs::RealFs::new(None, cx.background_executor().clone());
        let project = Project::local(
            app_state.client.clone(),
            node_runtime::NodeRuntime::unavailable(),
            app_state.user_store.clone(),
            app_state.languages.clone(),
            fs,
            None,
            LocalProjectFlags {
                init_worktree_trust: false,
                ..Default::default()
            },
            cx,
        );
        let snapshot = snapshot.clone();
        cx.spawn(async move |cx| {
            project
                .update(cx, |project, cx| {
                    project.find_or_create_worktree(&snapshot, true, cx)
                })
                .await
                .map_err(RunError::Other)?;
            let store =
                project.read_with(cx, |project, _| project.agent_server_store().downgrade());
            cx.update(|cx| {
                AgentRun::start(
                    project::AgentId::new(agent.config().name),
                    command,
                    project,
                    store,
                    snapshot,
                    mode,
                    None,
                    None,
                    START_DEADLINE,
                    cx,
                )
            })
            .await
        })
    })
}

/// The vault notes open with unsaved edits, which Aplicar must not overwrite.
fn unsaved(workspace: WeakEntity<Workspace>, vault: PathBuf) -> Unsaved {
    Box::new(move |cx: &App| {
        let Some(workspace) = workspace.upgrade() else {
            return BTreeSet::new();
        };
        open_buffers(workspace.read(cx), cx)
            .into_iter()
            .filter(|(_, buffer)| buffer.read(cx).is_dirty())
            .filter_map(|(path, _)| {
                let rel = path.strip_prefix(&vault).ok()?.to_str()?.to_owned();
                RelPath::new(&rel).ok()
            })
            .collect()
    })
}

/// The file behind every editor in the window.
fn open_buffers(workspace: &Workspace, cx: &App) -> Vec<(PathBuf, Entity<language::Buffer>)> {
    let mut found = Vec::new();
    for pane in workspace.panes() {
        for item in pane.read(cx).items() {
            let Some(editor) = item.downcast::<Editor>() else {
                continue;
            };
            let Some(buffer) = editor.read(cx).buffer().read(cx).as_singleton() else {
                continue;
            };
            let path = buffer
                .read(cx)
                .file()
                .and_then(|file| file.as_local())
                .map(|file| file.abs_path(cx));
            if let Some(path) = path {
                found.push((path, buffer));
            }
        }
    }
    found
}

impl AgentDock {
    fn render_setup(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let (installed, withheld) = cx
            .try_global::<Backend>()
            .map(|backend| {
                (
                    setup::AGENTS.map(|agent| backend.is_installed(agent)),
                    setup::AGENTS.map(|agent| backend.is_withheld(agent)),
                )
            })
            .unwrap_or_default();
        let busy = self.busy.is_some();
        let mut agents = v_flex().gap_1();
        for ((agent, installed), withheld) in setup::AGENTS.into_iter().zip(installed).zip(withheld)
        {
            let key = agent.config().name;
            let mut row = h_flex().gap_2().justify_between().child(
                Button::new(
                    SharedString::from(format!("agente-{key}")),
                    setup::name(agent),
                )
                .style(ButtonStyle::Subtle)
                .toggle_state(self.agent == agent)
                .on_click(cx.listener(move |this, _, _, cx| this.set_agent(agent, cx))),
            );
            row = if withheld {
                row.child(
                    Label::new("Desligado")
                        .size(LabelSize::Small)
                        .color(Color::Muted),
                )
            } else if installed {
                row.child(
                    Button::new(SharedString::from(format!("entrar-{key}")), "Entrar")
                        .style(ButtonStyle::Outlined)
                        .disabled(busy)
                        .on_click(cx.listener(move |this, _, _, cx| this.sign_in(agent, cx))),
                )
            } else {
                row.child(
                    Button::new(SharedString::from(format!("instalar-{key}")), "Instalar")
                        .style(ButtonStyle::Outlined)
                        .disabled(busy)
                        .on_click(cx.listener(move |this, _, _, cx| this.install(agent, cx))),
                )
            };
            agents = agents.child(row);
        }
        let choice = |id: &'static str, label: &'static str, on: bool| {
            Button::new(id, label)
                .style(ButtonStyle::Subtle)
                .toggle_state(on)
        };
        let reach = h_flex()
            .gap_1()
            .child(
                choice("nota", "Nota", self.reach == Reach::Nota)
                    .on_click(cx.listener(|this, _, _, cx| this.set_reach(Reach::Nota, cx))),
            )
            .child(
                choice("pasta", "Pasta", self.reach == Reach::Pasta)
                    .on_click(cx.listener(|this, _, _, cx| this.set_reach(Reach::Pasta, cx))),
            )
            .child(
                choice("cofre", "Cofre", self.reach == Reach::Cofre)
                    .on_click(cx.listener(|this, _, _, cx| this.set_reach(Reach::Cofre, cx))),
            );
        let count = match (&self.count, self.scope(cx)) {
            (_, Err(why)) => why,
            (Some(Err(why)), Ok(_)) => why.clone(),
            (Some(Ok(count)), Ok(_)) => format!(
                "{} {} ao agente · {} {}",
                count.notes,
                if count.notes == 1 {
                    "nota vai"
                } else {
                    "notas vão"
                },
                count.excluded,
                if count.excluded == 1 {
                    "excluída"
                } else {
                    "excluídas"
                }
            )
            .into(),
            (None, Ok(_)) => "Contando…".into(),
        };
        let mode = h_flex()
            .gap_1()
            .child(
                choice("perguntar", "Perguntar", self.mode == Mode::Perguntar)
                    .on_click(cx.listener(|this, _, _, cx| this.set_mode(Mode::Perguntar, cx))),
            )
            .child(
                choice("editar", "Editar", self.mode == Mode::Editar)
                    .on_click(cx.listener(|this, _, _, cx| this.set_mode(Mode::Editar, cx))),
            );
        let ready = installed[self.agent as usize]
            && !withheld[self.agent as usize]
            && self.scope(cx).is_ok()
            && !matches!(self.count, Some(Err(_)))
            && !busy;
        v_flex()
            .p_3()
            .gap_3()
            .child(
                Label::new("Agente")
                    .size(LabelSize::Small)
                    .color(Color::Muted),
            )
            .child(agents)
            .child(
                Label::new("Escopo")
                    .size(LabelSize::Small)
                    .color(Color::Muted),
            )
            .child(reach)
            .child(Label::new(count).size(LabelSize::Small))
            .child(
                Label::new("Modo")
                    .size(LabelSize::Small)
                    .color(Color::Muted),
            )
            .child(mode)
            .child(
                Button::new("iniciar-agente", "Iniciar")
                    .style(ButtonStyle::Filled)
                    .disabled(!ready)
                    .on_click(cx.listener(|this, _, window, cx| this.iniciar(window, cx))),
            )
            .children(self.notice.clone().map(|notice| {
                Label::new(notice)
                    .size(LabelSize::Small)
                    .color(Color::Muted)
            }))
    }
}

impl Render for AgentDock {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = v_flex()
            .id("agente-panel")
            .key_context("Agente")
            .track_focus(&self.focus)
            .size_full()
            .bg(cx.theme().colors().panel_background);
        match &self.run {
            None => root.child(self.render_setup(cx)).into_any_element(),
            Some(run) => root
                .child(
                    h_flex()
                        .p_2()
                        .gap_2()
                        .justify_between()
                        .child(Label::new(run.title.clone()).size(LabelSize::Small))
                        .child(
                            Button::new("nova-conversa", "Nova conversa")
                                .style(ButtonStyle::Subtle)
                                .on_click(cx.listener(|this, _, _, cx| this.nova_conversa(cx))),
                        ),
                )
                .child(div().flex_1().min_h_0().child(run.view.clone()))
                .into_any_element(),
        }
    }
}

impl Focusable for AgentDock {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EventEmitter<PanelEvent> for AgentDock {}

impl Panel for AgentDock {
    fn persistent_name() -> &'static str {
        "Agente"
    }

    fn panel_key() -> &'static str {
        "Agente"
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
        px(380.)
    }

    fn icon(&self, _window: &Window, _cx: &App) -> Option<IconName> {
        Some(IconName::Sparkle)
    }

    fn icon_tooltip(&self, _window: &Window, _cx: &App) -> Option<&'static str> {
        Some("Agente")
    }

    fn toggle_action(&self) -> Box<dyn Action> {
        Box::new(AlternarAgente)
    }

    fn activation_priority(&self) -> u32 {
        2
    }
}

#[cfg(test)]
mod tests;
