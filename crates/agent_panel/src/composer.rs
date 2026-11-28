//! The composer: a multi-line message field, Enviar (enter; shift-enter breaks the line), and
//! Cancelar while a turn runs. The run's mode sits beside the buttons.

use acp_thread::ThreadStatus;
use editor::Editor;
use gpui::{Entity, Focusable, Subscription, Task};
use ui::{Chip, prelude::*};

use crate::panel::Enviar;
use crate::policy::Mode;
use crate::store::AgentRun;

pub struct Composer {
    run: Entity<AgentRun>,
    editor: Entity<Editor>,
    /// The turn sent from here, until the agent ends it.
    turn: Option<Task<()>>,
    error: Option<SharedString>,
    _observe: Subscription,
}

impl Composer {
    pub fn new(run: Entity<AgentRun>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let editor = cx.new(|cx| {
            let mut editor = Editor::auto_height(2, 8, window, cx);
            editor.set_placeholder_text("Mensagem", window, cx);
            editor
        });
        let thread = run.read(cx).thread().clone();
        let observe = cx.observe(&thread, |_, _, cx| cx.notify());
        Self {
            run,
            editor,
            turn: None,
            error: None,
            _observe: observe,
        }
    }

    pub fn editor(&self) -> &Entity<Editor> {
        &self.editor
    }

    pub fn mode(&self, cx: &App) -> Mode {
        self.run.read(cx).mode()
    }

    pub fn error(&self) -> Option<&SharedString> {
        self.error.as_ref()
    }

    /// A turn is running: one sent from here, or one the thread reports.
    pub fn is_running(&self, cx: &App) -> bool {
        self.turn.is_some()
            || self.run.read(cx).thread().read(cx).status() == ThreadStatus::Generating
    }

    /// Enviar: sends the field's text as the next turn, unless one is running or the field
    /// is blank. A send that fails puts the text back.
    pub fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_running(cx) {
            return;
        }
        let text = self.editor.read(cx).text(cx);
        if text.trim().is_empty() {
            return;
        }
        self.editor
            .update(cx, |editor, cx| editor.clear(window, cx));
        self.error = None;
        let send = self.run.update(cx, |run, cx| run.send(&text, cx));
        self.turn = Some(cx.spawn_in(window, async move |this, cx| {
            let result = send.await;
            this.update_in(cx, |this, window, cx| {
                this.turn = None;
                if let Err(error) = result {
                    log::warn!("agent_panel: the turn failed: {error:#}");
                    this.error = Some("A mensagem não foi enviada.".into());
                    if this.editor.read(cx).text(cx).is_empty() {
                        this.editor
                            .update(cx, |editor, cx| editor.set_text(text, window, cx));
                    }
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Cancelar: `session/cancel`; the thread refuses every waiting request.
    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        if !self.is_running(cx) {
            return;
        }
        self.run
            .update(cx, |run, cx| run.cancel(cx))
            .detach_and_log_err(cx);
        cx.notify();
    }
}

impl Focusable for Composer {
    fn focus_handle(&self, cx: &App) -> gpui::FocusHandle {
        self.editor.focus_handle(cx)
    }
}

impl Render for Composer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors();
        let focus = self.editor.focus_handle(cx).tab_index(0).tab_stop(true);
        let focused = focus.contains_focused(window, cx);
        let running = self.is_running(cx);
        let mode = match self.mode(cx) {
            Mode::Perguntar => "Perguntar",
            Mode::Editar => "Editar",
        };
        let action = if running {
            Button::new("cancelar-turno", "Cancelar")
                .style(ButtonStyle::Outlined)
                .tab_index(0isize)
                .on_click(cx.listener(|this, _, _, cx| this.cancel(cx)))
        } else {
            Button::new("enviar", "Enviar")
                .style(ButtonStyle::Filled)
                .tab_index(0isize)
                .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)))
        };
        v_flex()
            .key_context("Composer")
            .on_action(cx.listener(|this, _: &Enviar, window, cx| this.send(window, cx)))
            .gap_2()
            .p_2()
            .border_t_1()
            .border_color(colors.border)
            .child(
                div()
                    .track_focus(&focus)
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .border_1()
                    .border_color(if focused {
                        colors.border_focused
                    } else {
                        colors.border
                    })
                    .bg(colors.editor_background)
                    .child(self.editor.clone()),
            )
            .when_some(self.error.clone(), |this, error| {
                this.child(Label::new(error).color(Color::Error))
            })
            .child(
                h_flex()
                    .justify_between()
                    .child(Chip::new(mode))
                    .child(action),
            )
    }
}
