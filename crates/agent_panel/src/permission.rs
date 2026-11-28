//! The permission prompt: the oldest request waiting in [`AgentRun::asking`], with its tool
//! call's title and kind, answered "Permitir uma vez" or "Negar". There is no "always": every
//! request the policy leaves to the user is asked again.

use acp_thread::PermissionRequestId;
use gpui::{Entity, Subscription};
use ui::prelude::*;

use crate::store::AgentRun;
use crate::thread_view::kind_label;

/// What the prompt shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prompt {
    pub id: PermissionRequestId,
    pub title: SharedString,
    pub kind: &'static str,
}

pub struct PermissionView {
    run: Entity<AgentRun>,
    _observe: Subscription,
}

impl PermissionView {
    pub fn new(run: Entity<AgentRun>, cx: &mut Context<Self>) -> Self {
        let observe = cx.observe(&run, |_, _, cx| cx.notify());
        Self {
            run,
            _observe: observe,
        }
    }

    /// The oldest waiting request, if any.
    pub fn prompt(&self, cx: &App) -> Option<Prompt> {
        let run = self.run.read(cx);
        let id = *run.asking().first()?;
        let thread = run.thread().read(cx);
        let call = thread
            .permission_request(id)
            .and_then(|request| request.legacy_tool_call_id())
            .and_then(|call| thread.tool_call(call))
            .map(|(_, call)| call);
        Some(Prompt {
            id,
            title: call
                .map(|call| call.label.read(cx).source().clone())
                .unwrap_or_else(|| "Ferramenta".into()),
            kind: call.map_or("Outro", |call| kind_label(call.kind())),
        })
    }

    /// "Permitir uma vez".
    pub fn allow(&mut self, cx: &mut Context<Self>) {
        self.answer(true, cx);
    }

    /// "Negar".
    pub fn deny(&mut self, cx: &mut Context<Self>) {
        self.answer(false, cx);
    }

    fn answer(&mut self, allow: bool, cx: &mut Context<Self>) {
        if let Some(prompt) = self.prompt(cx) {
            self.answer_request(prompt.id, allow, cx);
        }
    }

    /// Answers the request a button was drawn for; one already answered is left alone.
    fn answer_request(&mut self, id: PermissionRequestId, allow: bool, cx: &mut Context<Self>) {
        self.run.update(cx, |run, cx| run.answer(id, allow, cx));
        cx.notify();
    }
}

impl Render for PermissionView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(prompt) = self.prompt(cx) else {
            return div().into_any_element();
        };
        let colors = cx.theme().colors();
        let id = prompt.id;
        v_flex()
            .m_2()
            .p_2()
            .gap_2()
            .rounded_sm()
            .border_1()
            .border_color(cx.theme().status().warning_border)
            .bg(colors.editor_background)
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Icon::new(IconName::Warning)
                            .size(IconSize::Small)
                            .color(Color::Warning),
                    )
                    .child(Label::new(prompt.title).truncate().flex_1())
                    .child(
                        Label::new(prompt.kind)
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                    ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .justify_end()
                    .child(
                        Button::new("negar", "Negar")
                            .style(ButtonStyle::Outlined)
                            .tab_index(0isize)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.answer_request(id, false, cx)
                            })),
                    )
                    .child(
                        Button::new("permitir-uma-vez", "Permitir uma vez")
                            .style(ButtonStyle::Filled)
                            .tab_index(0isize)
                            .on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.answer_request(id, true, cx)
                                }),
                            ),
                    ),
            )
            .into_any_element()
    }
}
