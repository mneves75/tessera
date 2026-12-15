//! `AgentPanelView`: the agent panel a host embeds in a dock panel. It shows one run's whole
//! life: Idle, Starting ("Iniciando…", Cancelar), Failed (the [`RunError`]'s own message,
//! Tentar de novo) and Running (thread, permission prompt, changeset review, composer).
//!
//! # The host's side
//!
//! The host builds the view with a [`PanelHost`]:
//! - `start`, a [`Starter`]: called on every start and every Tentar de novo. It returns
//!   [`AgentRun::start`]'s task, or `Task::ready(Err(..))` when the command cannot be built
//!   (a missing agent from [`crate::store::sandboxed_command`], say). The view holds the
//!   task while Starting, so Cancelar drops it, and dropping it kills the agent.
//! - `workspace`, the [`RunWorkspace`] whose snapshot the starter's runs work on. The view
//!   owns it: after every turn it reads a fresh changeset, Aplicar applies the reviewed one,
//!   Desfazer undoes that apply, Descartar puts the snapshot back.
//! - `vault`, the folder Aplicar writes into.
//! - `unsaved`, asked at Aplicar for the vault files with unsaved edits; those become
//!   conflicts instead of being overwritten.
//!
//! The view starts Idle; [`AgentPanelView::start`] (or its Iniciar button) starts the run.
//! After Aplicar, and after Desfazer, it emits [`AgentPanelEvent::Applied`] with every vault
//! path it wrote, so the host can reload them. Call [`init`] once, after the host's keymap is loaded, for
//! enter (Enviar), shift-enter (a new line) and tab between the panel's controls.

use std::collections::BTreeSet;
use std::path::PathBuf;

use gpui::{Entity, EventEmitter, FocusHandle, Focusable, KeyBinding, Subscription, Task, actions};
use run_workspace::{Changeset, RelPath, RunWorkspace};
use ui::prelude::*;

use crate::composer::Composer;
use crate::permission::PermissionView;
use crate::review::Review;
use crate::review_view::{Applied, Outcome, ReviewEvent, ReviewView};
use crate::store::{AgentRun, RunError, RunEvent};
use crate::thread_view::ThreadView;

actions!(agent_panel, [Enviar, FocoSeguinte, FocoAnterior]);

/// Starts one run of the host's agent; see the module docs.
pub type Starter = Box<dyn Fn(&mut App) -> Task<Result<Entity<AgentRun>, RunError>>>;

/// The vault files with unsaved edits, asked at Aplicar.
pub type Unsaved = Box<dyn Fn(&App) -> BTreeSet<RelPath>>;

pub struct PanelHost {
    pub start: Starter,
    pub workspace: RunWorkspace,
    pub vault: PathBuf,
    pub unsaved: Unsaved,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentPanelEvent {
    /// Aplicar wrote these vault paths: applied files and agents' copies beside conflicts.
    /// Desfazer sends the same paths again once it has put them back.
    Applied(Vec<RelPath>),
}

/// The panel's state, as tests and the host read it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Starting,
    Failed,
    Running,
}

pub struct Running {
    pub run: Entity<AgentRun>,
    pub thread: Entity<ThreadView>,
    pub permission: Entity<PermissionView>,
    pub composer: Entity<Composer>,
    /// `None` while the last turn changed nothing.
    pub review: Option<Entity<ReviewView>>,
    _subscriptions: Vec<Subscription>,
}

enum State {
    Idle,
    /// Dropping the task drops the start, which kills the agent.
    Starting {
        _start: Task<()>,
    },
    Failed(SharedString),
    Running(Running),
}

pub struct AgentPanelView {
    host: PanelHost,
    state: State,
    focus: FocusHandle,
}

impl EventEmitter<AgentPanelEvent> for AgentPanelView {}

/// The panel's key bindings. Bound after the host's keymap so enter sends from the composer.
pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("enter", Enviar, Some("Composer > Editor")),
        KeyBinding::new(
            "shift-enter",
            editor::actions::Newline,
            Some("Composer > Editor"),
        ),
        KeyBinding::new("tab", FocoSeguinte, Some("AgentPanel")),
        KeyBinding::new("shift-tab", FocoAnterior, Some("AgentPanel")),
        KeyBinding::new("tab", FocoSeguinte, Some("Composer > Editor")),
        KeyBinding::new("shift-tab", FocoAnterior, Some("Composer > Editor")),
    ]);
}

impl AgentPanelView {
    pub fn new(host: PanelHost, cx: &mut Context<Self>) -> Self {
        Self {
            host,
            state: State::Idle,
            focus: cx.focus_handle(),
        }
    }

    pub fn phase(&self) -> Phase {
        match self.state {
            State::Idle => Phase::Idle,
            State::Starting { .. } => Phase::Starting,
            State::Failed(_) => Phase::Failed,
            State::Running(_) => Phase::Running,
        }
    }

    /// The failure's message, while Failed.
    pub fn error(&self) -> Option<&SharedString> {
        match &self.state {
            State::Failed(message) => Some(message),
            _ => None,
        }
    }

    pub fn running(&self) -> Option<&Running> {
        match &self.state {
            State::Running(running) => Some(running),
            _ => None,
        }
    }

    pub fn workspace(&self) -> &RunWorkspace {
        &self.host.workspace
    }

    /// Starts a run from Idle or Failed (Tentar de novo).
    pub fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.state, State::Starting { .. } | State::Running(_)) {
            return;
        }
        let start = (self.host.start)(cx);
        let task = cx.spawn_in(window, async move |this, cx| {
            let result = start.await;
            this.update_in(cx, |this, window, cx| {
                this.state = match result {
                    Ok(run) => State::Running(this.running_state(run, window, cx)),
                    Err(error) => State::Failed(error.to_string().into()),
                };
                cx.notify();
            })
            .ok();
        });
        self.state = State::Starting { _start: task };
        cx.notify();
    }

    /// Cancelar while Starting: drops the start, which kills the agent.
    pub fn cancel_start(&mut self, cx: &mut Context<Self>) {
        if matches!(self.state, State::Starting { .. }) {
            self.state = State::Idle;
            cx.notify();
        }
    }

    fn running_state(
        &mut self,
        run: Entity<AgentRun>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Running {
        let thread_entity = run.read(cx).thread().clone();
        let thread = cx.new(|cx| ThreadView::new(thread_entity, cx));
        let permission = cx.new(|cx| PermissionView::new(run.clone(), cx));
        let composer = cx.new(|cx| Composer::new(run.clone(), window, cx));
        let events = cx.subscribe(&run, |this, _, event, cx| {
            if *event == RunEvent::TurnEnded {
                this.rebuild_review(cx);
            }
        });
        Running {
            run,
            thread,
            permission,
            composer,
            review: None,
            _subscriptions: vec![events],
        }
    }

    /// After a turn: a new review from a fresh changeset. What the user opened before does
    /// not carry over, since the turn may have rewritten an opened file.
    fn rebuild_review(&mut self, cx: &mut Context<Self>) {
        let changeset = self.host.workspace.changeset();
        let State::Running(running) = &mut self.state else {
            return;
        };
        running.review = match changeset {
            Ok(changeset) if changeset.is_empty() => None,
            Ok(changeset) => Some(review_entity(Review::new(changeset), cx)),
            Err(error) => {
                log::warn!("agent_panel: reading the changeset failed: {error}");
                let view = review_entity(Review::new(Changeset::default()), cx);
                view.update(cx, |view, cx| {
                    view.set_outcome(
                        Outcome::Error("Não foi possível ler as mudanças do agente.".into()),
                        cx,
                    )
                });
                Some(view)
            }
        };
        cx.notify();
    }

    fn on_review(
        &mut self,
        review: Entity<ReviewView>,
        event: &ReviewEvent,
        cx: &mut Context<Self>,
    ) {
        match event {
            ReviewEvent::Aplicar => self.apply(review, cx),
            ReviewEvent::Descartar => self.discard(review, cx),
            ReviewEvent::Desfazer => self.undo(review, cx),
        }
    }

    /// Aplicar: exactly the changeset the review was built from, never a fresh one.
    fn apply(&mut self, review: Entity<ReviewView>, cx: &mut Context<Self>) {
        if !review.read(cx).can_apply() {
            return;
        }
        let changeset = review.read(cx).review().changeset();
        let unsaved = (self.host.unsaved)(cx);
        // A snapshot must not read Trash/ between a move and the trash-context record Aplicar
        // writes after it, nor between Desfazer's moves and its own bookkeeping.
        let lock = match notes_core::VaultLock::try_acquire(&self.host.vault) {
            Ok(lock) => lock,
            Err(error) => {
                log::warn!("agent_panel: Aplicar without the vault lock: {error}");
                // Keep the review intact: a busy vault must not consume the retry.
                review.update(cx, |review, cx| {
                    review.set_alert(
                        Some("O cofre está ocupado por um snapshot; tente de novo.".into()),
                        cx,
                    )
                });
                return;
            }
        };
        let result = self
            .host
            .workspace
            .apply(&changeset, &self.host.vault, &unsaved);
        drop(lock);
        let (report, alert) = match result {
            Ok(report) => (report, None),
            // The vault was written: its undo must not be lost with the error.
            Err(run_workspace::Error::Bookkeeping { source, report }) => {
                log::warn!("agent_panel: Aplicar could not record what it wrote: {source}");
                (
                    *report,
                    Some(SharedString::from(
                        "As mudanças foram aplicadas, mas a conversa não conseguiu registrá-las.",
                    )),
                )
            }
            Err(error) => {
                let message = match error {
                    run_workspace::Error::StaleChangeset(path) => format!(
                        "{} mudou desde a revisão; nada foi aplicado.",
                        path.as_str()
                    )
                    .into(),
                    error => {
                        log::warn!("agent_panel: Aplicar failed: {error}");
                        "Não foi possível aplicar as mudanças.".into()
                    }
                };
                review.update(cx, |review, cx| {
                    review.set_outcome(Outcome::Error(message), cx)
                });
                return;
            }
        };
        for (path, error) in &report.failed {
            log::warn!("agent_panel: applying {} failed: {error}", path.as_str());
        }
        let alert = match (alert, unconfirmed_alert("Gravado", &report.unconfirmed)) {
            (Some(alert), Some(unconfirmed)) => Some(format!("{alert} {unconfirmed}").into()),
            (alert, unconfirmed) => alert.or(unconfirmed.map(SharedString::from)),
        };
        let written: Vec<RelPath> = report
            .applied
            .iter()
            .cloned()
            .chain(report.conflicts.iter().filter_map(|c| c.agent_copy.clone()))
            .collect();
        cx.emit(AgentPanelEvent::Applied(written.clone()));
        let applied = Applied::of(&report);
        review.update(cx, |review, cx| {
            review.set_outcome(Outcome::Applied(applied), cx);
            review.set_alert(alert, cx);
            review.keep_undo(report.undo, written, cx);
        });
    }

    /// Desfazer: Aplicar's undo, refused whole when the vault changed since. What it could not
    /// put back stays for another try.
    fn undo(&mut self, review: Entity<ReviewView>, cx: &mut Context<Self>) {
        if !review.read(cx).can_undo() {
            return;
        }
        let lock = match notes_core::VaultLock::try_acquire(&self.host.vault) {
            Ok(lock) => lock,
            Err(error) => {
                log::warn!("agent_panel: Desfazer without the vault lock: {error}");
                // Keep the review intact: a busy vault must not consume the retry.
                review.update(cx, |review, cx| {
                    review.set_alert(
                        Some("O cofre está ocupado por um snapshot; tente de novo.".into()),
                        cx,
                    )
                });
                return;
            }
        };
        let Some((mut undo, written)) = review.update(cx, |review, _| review.take_undo()) else {
            return;
        };
        let result = self.host.workspace.undo(&mut undo);
        drop(lock);
        match result {
            Ok(unconfirmed) => {
                cx.emit(AgentPanelEvent::Applied(written));
                let alert = unconfirmed_alert("Desfeito", &unconfirmed).map(SharedString::from);
                review.update(cx, |review, cx| {
                    review.set_alert(alert, cx);
                    review.set_outcome(Outcome::Undone, cx);
                });
            }
            Err(error) => {
                let alert = match &error {
                    run_workspace::Error::UndoRefused(paths) => format!(
                        "Desfazer recusado: {} mudou desde o Aplicar ou saiu da Lixeira; nada foi desfeito.",
                        paths
                            .iter()
                            .map(RelPath::as_str)
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                    run_workspace::Error::NotRestored { path, .. } => format!(
                        "{} não pôde voltar da Lixeira; Desfazer parou ali.",
                        path.strip_prefix(&self.host.vault)
                            .unwrap_or(path)
                            .display()
                    ),
                    error => {
                        log::warn!("agent_panel: Desfazer failed: {error}");
                        "Não foi possível desfazer.".to_owned()
                    }
                };
                // Only a refusal leaves the vault as it was; a Desfazer that stopped partway
                // put some files back.
                if !matches!(error, run_workspace::Error::UndoRefused(_)) {
                    cx.emit(AgentPanelEvent::Applied(written.clone()));
                }
                review.update(cx, |review, cx| {
                    review.set_alert(Some(alert.into()), cx);
                    review.keep_undo(undo, written, cx);
                });
            }
        }
    }

    fn discard(&mut self, review: Entity<ReviewView>, cx: &mut Context<Self>) {
        match self.host.workspace.discard() {
            Ok(()) => {
                if let State::Running(running) = &mut self.state {
                    running.review = None;
                }
                cx.notify();
            }
            Err(error) => {
                log::warn!("agent_panel: Descartar failed: {error}");
                review.update(cx, |review, cx| {
                    review.set_outcome(
                        Outcome::Error("Não foi possível descartar as mudanças.".into()),
                        cx,
                    )
                });
            }
        }
    }
}

fn review_entity(review: Review, cx: &mut Context<AgentPanelView>) -> Entity<ReviewView> {
    let view = cx.new(|_| ReviewView::new(review));
    cx.subscribe(&view, |this, view, event, cx| {
        this.on_review(view, event, cx)
    })
    .detach();
    view
}

impl Focusable for AgentPanelView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match &self.state {
            State::Running(running) => running.composer.focus_handle(cx),
            _ => self.focus.clone(),
        }
    }
}

impl Render for AgentPanelView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors();
        let root = v_flex()
            .key_context("AgentPanel")
            .track_focus(&self.focus)
            .on_action(|_: &FocoSeguinte, window, cx| window.focus_next(cx))
            .on_action(|_: &FocoAnterior, window, cx| window.focus_prev(cx))
            .size_full()
            .font(theme::theme_settings(cx).ui_font(cx).clone())
            .bg(colors.panel_background);
        let centered = || {
            v_flex()
                .flex_1()
                .gap_2()
                .p_4()
                .items_center()
                .justify_center()
        };
        match &self.state {
            State::Idle => root.child(
                centered().child(
                    Button::new("iniciar", "Iniciar")
                        .style(ButtonStyle::Filled)
                        .tab_index(0isize)
                        .on_click(cx.listener(|this, _, window, cx| this.start(window, cx))),
                ),
            ),
            State::Starting { .. } => root.child(
                centered()
                    .child(Label::new("Iniciando…").color(Color::Muted))
                    .child(
                        Button::new("cancelar-inicio", "Cancelar")
                            .style(ButtonStyle::Outlined)
                            .tab_index(0isize)
                            .on_click(cx.listener(|this, _, _, cx| this.cancel_start(cx))),
                    ),
            ),
            State::Failed(message) => root.child(
                centered()
                    .child(Label::new(message.clone()).color(Color::Error))
                    .child(
                        Button::new("tentar-de-novo", "Tentar de novo")
                            .style(ButtonStyle::Filled)
                            .tab_index(0isize)
                            .on_click(cx.listener(|this, _, window, cx| this.start(window, cx))),
                    ),
            ),
            State::Running(running) => root
                .child(div().flex_1().min_h_0().child(running.thread.clone()))
                .child(running.permission.clone())
                .children(running.review.clone())
                .child(running.composer.clone()),
        }
    }
}

/// What the review says after `done` when the system could not confirm `paths` on disk: written,
/// but a crash could still lose them.
fn unconfirmed_alert(done: &str, paths: &[RelPath]) -> Option<String> {
    (!paths.is_empty()).then(|| {
        format!(
            "{done}, mas o disco não confirmou: {}.",
            paths
                .iter()
                .map(RelPath::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_alert_names_each_file_the_disk_did_not_confirm() {
        let paths = ["a.md", "pasta/b.md"].map(|path| RelPath::new(path).expect("path"));
        assert_eq!(unconfirmed_alert("Gravado", &[]), None);
        assert_eq!(
            unconfirmed_alert("Desfeito", &paths).as_deref(),
            Some("Desfeito, mas o disco não confirmou: a.md, pasta/b.md.")
        );
    }
}
