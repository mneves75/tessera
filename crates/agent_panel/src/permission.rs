//! The permission prompt: the oldest request waiting in [`AgentRun::asking`], with its tool
//! call's title and kind, answered "Permitir uma vez" or "Negar". The title is the agent's
//! own words, so the prompt also shows what the decision is about: every path the call
//! names and the call's raw input, whole. There is no "always": every
//! request the policy leaves to the user is asked again.

use std::path::PathBuf;

use acp_thread::PermissionRequestId;
use gpui::{Entity, ScrollHandle, Subscription, point};
use ui::prelude::*;

use crate::policy;
use crate::store::AgentRun;
use crate::thread_view::kind_label;

/// What the prompt shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prompt {
    pub id: PermissionRequestId,
    pub title: SharedString,
    pub kind: &'static str,
    /// Up to [`MAX_LOCATIONS`] paths the call names, as the agent sent them, each with
    /// whether it resolves outside the snapshot; paths outside come first.
    pub locations: Vec<(SharedString, bool)>,
    /// How many more paths the call names past those shown.
    pub more_locations: usize,
    /// How many of those hidden paths resolve outside the snapshot.
    pub more_outside: usize,
    /// What the call would run, whatever kind it declares (a title or kind can say
    /// anything): the bare `command` string when that is the whole input, else the whole
    /// input as JSON, so no argument hides beside the command; all of it, never cut. `None`
    /// when the agent sent no input, which the prompt says.
    pub input: Option<Input>,
    /// Every location (path and line) and the raw input of the call, as the agent sent them: "Permitir uma vez"
    /// answers only while the call is all of this still, the parts not shown included.
    call: Option<Call>,
}

/// Every location (path and line) and the raw input of a call.
type Call = (Vec<(PathBuf, Option<u32>)>, Option<serde_json::Value>);

/// A tool call's input as the prompt shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Input {
    /// See [`command_text`]: on one wrapped run, every line break and invisible character
    /// shown, so padding cannot push a part out of view.
    pub text: SharedString,
    /// Lines and characters of the input as the agent sent it.
    pub lines: usize,
    pub chars: usize,
}

impl Input {
    pub(crate) fn new(input: &serde_json::Value) -> Self {
        let (raw, bare) = input_text(input);
        Self {
            text: escaped(&raw, bare).into(),
            lines: raw.split('\n').count(),
            chars: raw.chars().count(),
        }
    }

    /// "N linhas, M caracteres", shown above the input.
    pub fn size_line(&self) -> String {
        let plural =
            |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
        format!(
            "{}, {}",
            plural(self.lines, "linha", "linhas"),
            plural(self.chars, "caractere", "caracteres")
        )
    }
}

/// The most paths a prompt lists.
pub const MAX_LOCATIONS: usize = 8;

/// Characters that render as nothing, as blank space other than a plain space, or reorder
/// what follows: shown as `\u{..}`, so a command cannot hide a part of itself.
fn is_hidden_char(c: char) -> bool {
    c.is_control()
        || (c.is_whitespace() && c != ' ')
        || matches!(c,
            '\u{00AD}' | '\u{034F}' | '\u{061C}' | '\u{115F}' | '\u{1160}' | '\u{17B4}'
            | '\u{17B5}' | '\u{180E}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}' | '\u{3164}' | '\u{FE00}'..='\u{FE0F}' | '\u{FEFF}'
            | '\u{FFA0}' | '\u{E0000}'..='\u{E007F}')
}

/// The bare `command` string when that is the whole input, else the input as JSON; `true`
/// for the bare command.
fn input_text(input: &serde_json::Value) -> (String, bool) {
    match input
        .as_object()
        .map(|object| (object.len(), object.get("command")))
    {
        Some((1, Some(serde_json::Value::String(command)))) => (command.clone(), true),
        _ => (input.to_string(), false),
    }
}

/// `text` on one run that wraps, each mark standing for one character of the input: a line
/// break as `⏎`, a tab as `\t`, a carriage return as `\r`, and a typed `⏎` or any other
/// hidden character as `\u{..}`. A bare command's backslash is `\\`, so a typed `\t` is not
/// a tab; JSON already escapes its backslashes, quotes and line breaks.
fn escaped(text: &str, bare: bool) -> String {
    let mut shown = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' if bare => shown.push_str("\\\\"),
            '\n' => shown.push('⏎'),
            '\t' => shown.push_str("\\t"),
            '\r' => shown.push_str("\\r"),
            c if c == '⏎' || is_hidden_char(c) => {
                shown.push_str(&format!("\\u{{{:04X}}}", c as u32))
            }
            c => shown.push(c),
        }
    }
    shown
}

/// The input as the prompt shows it, whole: see [`escaped`].
#[cfg(test)]
pub(crate) fn command_text(input: &serde_json::Value) -> String {
    let (raw, bare) = input_text(input);
    escaped(&raw, bare)
}

/// The paths a prompt lists, outside ones first so a long list cannot push them out of
/// view, then how many are hidden and how many of those are outside.
pub(crate) fn shown_locations(
    mut locations: Vec<(SharedString, bool)>,
) -> (Vec<(SharedString, bool)>, usize, usize) {
    locations.sort_by_key(|(_, outside)| !outside);
    let hidden = locations.split_off(locations.len().min(MAX_LOCATIONS));
    let outside = hidden.iter().filter(|(_, outside)| *outside).count();
    (locations, hidden.len(), outside)
}

pub struct PermissionView {
    run: Entity<AgentRun>,
    /// The input area's scroll.
    scroll: ScrollHandle,
    /// The prompt as last drawn. "Permitir uma vez" answers only for what is drawn.
    drawn: Option<Prompt>,
    _observe: [Subscription; 2],
}

impl PermissionView {
    pub fn new(run: Entity<AgentRun>, cx: &mut Context<Self>) -> Self {
        // The run holds which requests wait; the thread, what their calls are now.
        let thread = run.read(cx).thread().clone();
        let observe = [
            cx.observe(&run, |_, _, cx| cx.notify()),
            cx.observe(&thread, |_, _, cx| cx.notify()),
        ];
        Self {
            run,
            scroll: ScrollHandle::new(),
            drawn: None,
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
        let (locations, more_locations, more_outside) = shown_locations(
            call.map(|call| {
                call.locations
                    .iter()
                    .map(|l| {
                        let outside =
                            !policy::inside(run.snapshot(), std::slice::from_ref(&l.path));
                        (l.path.to_string_lossy().into_owned().into(), outside)
                    })
                    .collect()
            })
            .unwrap_or_default(),
        );
        Some(Prompt {
            id,
            title: call
                .map(|call| call.label.read(cx).source().clone())
                .unwrap_or_else(|| "Ferramenta".into()),
            kind: call.map_or("Outro", |call| kind_label(call.kind())),
            locations,
            more_locations,
            more_outside,
            input: call
                .and_then(|call| call.raw_input.as_ref())
                .filter(|input| !input.is_null())
                .map(Input::new),
            call: call.map(|call| {
                (
                    call.locations
                        .iter()
                        .map(|l| (l.path.clone(), l.line))
                        .collect(),
                    call.raw_input.clone(),
                )
            }),
        })
    }

    /// "Negar".
    pub fn deny(&mut self, cx: &mut Context<Self>) {
        if let Some(prompt) = self.prompt(cx) {
            self.answer_request(prompt.id, false, cx);
        }
    }

    /// "Permitir uma vez" from a button drawn with `seen`: only while that is what the
    /// prompt shows and has drawn; else the prompt is drawn again and still asks.
    fn allow_seen(&mut self, seen: &Prompt, cx: &mut Context<Self>) {
        if self.drawn.as_ref() == Some(seen) && self.prompt(cx).as_ref() == Some(seen) {
            self.answer_request(seen.id, true, cx);
        } else {
            cx.notify();
        }
    }

    /// Answers the request a button was drawn for; one already answered is left alone.
    fn answer_request(&mut self, id: PermissionRequestId, allow: bool, cx: &mut Context<Self>) {
        self.run.update(cx, |run, cx| run.answer(id, allow, cx));
        cx.notify();
    }
}

impl Render for PermissionView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(prompt) = self.prompt(cx) else {
            self.drawn = None;
            return div().into_any_element();
        };
        // A new request, or a change to what a waiting one shows (an agent can update a
        // call's input, title or paths), starts at the top and is drawn once more: the
        // scroll is measured when the area is laid out, and "Permitir uma vez" stays off
        // until the user has had a frame of what it would allow.
        let shown = self.drawn.as_ref() == Some(&prompt);
        if !shown {
            self.drawn = Some(prompt.clone());
            self.scroll.set_offset(point(px(0.), px(0.)));
            window.request_animation_frame();
        }
        let overflows = shown && self.scroll.max_offset().y > px(0.);
        let colors = cx.theme().colors();
        let id = prompt.id;
        let seen = prompt.clone();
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
            .child(match prompt.input {
                // Scrolls, so a long input is all there and the buttons stay in view.
                Some(input) => v_flex()
                    .gap_1()
                    .child(
                        Label::new(input.size_line())
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                    )
                    .child(
                        div()
                            .id("permission-input")
                            .max_h(rems(12.))
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .child(
                                Label::new(input.text)
                                    .size(LabelSize::Small)
                                    .buffer_font(cx),
                            ),
                    )
                    .when(overflows, |this| {
                        this.child(
                            div().debug_selector(|| "entrada-longa".into()).child(
                                Label::new("entrada longa — role para ver tudo")
                                    .size(LabelSize::Small)
                                    .color(Color::Warning),
                            ),
                        )
                    })
                    .into_any_element(),
                None => Label::new("O agente não enviou os dados de entrada desta ferramenta.")
                    .size(LabelSize::Small)
                    .color(Color::Warning)
                    .into_any_element(),
            })
            .children(prompt.locations.into_iter().map(|(path, outside)| {
                let label = if outside {
                    format!("{path} (fora da cópia)")
                } else {
                    path.to_string()
                };
                Label::new(label)
                    .size(LabelSize::Small)
                    .color(if outside {
                        Color::Warning
                    } else {
                        Color::Muted
                    })
                    .buffer_font(cx)
            }))
            .when(prompt.more_locations > 0, |this| {
                let (text, color) = if prompt.more_outside > 0 {
                    (
                        format!(
                            "e mais {} ({} fora da cópia)",
                            prompt.more_locations, prompt.more_outside
                        ),
                        Color::Warning,
                    )
                } else {
                    (format!("e mais {}", prompt.more_locations), Color::Muted)
                };
                this.child(Label::new(text).size(LabelSize::Small).color(color))
            })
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
                        div().debug_selector(|| "permitir-uma-vez".into()).child(
                            Button::new("permitir-uma-vez", "Permitir uma vez")
                                .style(ButtonStyle::Filled)
                                .tab_index(0isize)
                                .disabled(!shown)
                                .on_click(
                                    cx.listener(move |this, _, _, cx| this.allow_seen(&seen, cx)),
                                ),
                        ),
                    ),
            )
            .into_any_element()
    }
}
