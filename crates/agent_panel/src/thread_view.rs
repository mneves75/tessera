//! The thread as the panel shows it: user messages, the assistant's text as its chunks
//! arrive, thoughts (collapsed until opened), tool calls with their kind and status, and the
//! agent's plan. Rows mirror the thread's entries one to one, so a chunk rebuilds only the
//! entry it landed in.

use std::collections::BTreeSet;
use std::ops::Range;

use acp_thread::{
    AcpThread, AcpThreadEvent, AgentThreadEntry, AssistantMessageChunk, ToolCallStatus,
};
use agent_client_protocol::v2::schema as acp;
use gpui::{Entity, ListAlignment, ListState, Subscription, list, px};
use ui::{Tooltip, prelude::*};

/// One thread entry, as text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    User(SharedString),
    Assistant(Vec<Segment>),
    Tool {
        title: SharedString,
        kind: &'static str,
        status: ToolCallStatus,
    },
    /// An entry the panel does not show (session messages, elicitations, compaction).
    Hidden,
}

/// A run of the assistant's message: what it said, or what it thought.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Segment {
    Text(SharedString),
    Thought(SharedString),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanStep {
    pub text: SharedString,
    pub status: &'static str,
}

pub struct ThreadView {
    thread: Entity<AcpThread>,
    rows: Vec<Row>,
    plan: Vec<PlanStep>,
    /// Thoughts the user opened, as (entry, segment).
    open_thoughts: BTreeSet<(usize, usize)>,
    list: ListState,
    _subscriptions: [Subscription; 2],
}

impl ThreadView {
    pub fn new(thread: Entity<AcpThread>, cx: &mut Context<Self>) -> Self {
        let events = cx.subscribe(&thread, |this, _, event, cx| match event {
            AcpThreadEvent::NewEntry => this.sync_tail(cx),
            AcpThreadEvent::EntryUpdated(ix) => this.rebuild(*ix..*ix + 1, cx),
            AcpThreadEvent::EntriesRemoved(range) => this.remove(range.clone(), cx),
            _ => {}
        });
        // The plan and the tool statuses change with a plain notify.
        let observe = cx.observe(&thread, |this, _, cx| {
            this.plan = plan_of(this.thread.read(cx));
            cx.notify();
        });
        let mut this = Self {
            list: ListState::new(0, ListAlignment::Bottom, px(1024.)),
            thread,
            rows: Vec::new(),
            plan: Vec::new(),
            open_thoughts: BTreeSet::new(),
            _subscriptions: [events, observe],
        };
        this.sync_tail(cx);
        this.plan = plan_of(this.thread.read(cx));
        this
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn plan(&self) -> &[PlanStep] {
        &self.plan
    }

    /// Every user message and the assistant's text, thoughts left out, one row per line.
    pub fn text(&self) -> String {
        let mut text = String::new();
        for row in &self.rows {
            match row {
                Row::User(message) => text.push_str(message),
                Row::Assistant(segments) => {
                    for segment in segments {
                        if let Segment::Text(said) = segment {
                            text.push_str(said);
                        }
                    }
                }
                Row::Tool { title, .. } => text.push_str(title),
                Row::Hidden => continue,
            }
            text.push('\n');
        }
        text
    }

    pub fn is_thought_open(&self, entry: usize, segment: usize) -> bool {
        self.open_thoughts.contains(&(entry, segment))
    }

    pub fn toggle_thought(&mut self, entry: usize, segment: usize, cx: &mut Context<Self>) {
        if !self.open_thoughts.remove(&(entry, segment)) {
            self.open_thoughts.insert((entry, segment));
        }
        self.list.splice(entry..entry + 1, 1);
        cx.notify();
    }

    /// Rows for entries the thread added since the last sync.
    fn sync_tail(&mut self, cx: &mut Context<Self>) {
        let entries = self.thread.read(cx).entries();
        let start = self.rows.len().min(entries.len());
        self.rows.truncate(start);
        self.rows
            .extend(entries[start..].iter().map(|entry| row_of(entry, cx)));
        let old = self.list.item_count();
        self.list
            .splice(start.min(old)..old, self.rows.len() - start);
        cx.notify();
    }

    fn rebuild(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        let entries = self.thread.read(cx).entries();
        if range.end > self.rows.len() || range.end > entries.len() {
            return self.sync_tail(cx);
        }
        for ix in range.clone() {
            self.rows[ix] = row_of(&entries[ix], cx);
        }
        self.list.splice(range.clone(), range.len());
        cx.notify();
    }

    fn remove(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        let range = range.start.min(self.rows.len())..range.end.min(self.rows.len());
        self.rows.drain(range.clone());
        self.list.splice(range.clone(), 0);
        let removed = range.len();
        self.open_thoughts = std::mem::take(&mut self.open_thoughts)
            .into_iter()
            .filter(|(entry, _)| !range.contains(entry))
            .map(|(entry, segment)| {
                let entry = if entry >= range.end {
                    entry - removed
                } else {
                    entry
                };
                (entry, segment)
            })
            .collect();
        cx.notify();
    }

    fn render_row(&mut self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors();
        let Some(row) = self.rows.get(ix) else {
            return div().into_any_element();
        };
        let body = match row {
            Row::User(message) => div()
                .p_2()
                .rounded_sm()
                .border_1()
                .border_color(colors.border)
                .bg(colors.editor_background)
                .child(Label::new(message.clone()))
                .into_any_element(),
            Row::Assistant(segments) => v_flex()
                .gap_1()
                .children(
                    segments
                        .iter()
                        .enumerate()
                        .map(|(segment, part)| match part {
                            Segment::Text(said) => Label::new(said.clone()).into_any_element(),
                            Segment::Thought(thought) => {
                                let open = self.open_thoughts.contains(&(ix, segment));
                                v_flex()
                                    .child(
                                        Button::new(
                                            SharedString::from(format!(
                                                "pensamento-{ix}-{segment}"
                                            )),
                                            "Raciocínio",
                                        )
                                        .start_icon(
                                            Icon::new(if open {
                                                IconName::ChevronDown
                                            } else {
                                                IconName::ChevronRight
                                            })
                                            .size(IconSize::Small),
                                        )
                                        .color(Color::Muted)
                                        .toggle_state(open)
                                        .tab_index(0isize)
                                        .on_click(
                                            cx.listener(move |this, _, _, cx| {
                                                this.toggle_thought(ix, segment, cx);
                                            }),
                                        ),
                                    )
                                    .when(open, |this| {
                                        this.child(
                                            div()
                                                .pl_2()
                                                .border_l_1()
                                                .border_color(colors.border_variant)
                                                .child(
                                                    Label::new(thought.clone()).color(Color::Muted),
                                                ),
                                        )
                                    })
                                    .into_any_element()
                            }
                        }),
                )
                .into_any_element(),
            Row::Tool {
                title,
                kind,
                status,
            } => h_flex()
                .id(("ferramenta", ix))
                .gap_2()
                .px_2()
                .py_1()
                .rounded_sm()
                .border_1()
                .border_color(colors.border_variant)
                // The title names the action; the kind it repeats is a tooltip, so a narrow panel
                // gives the title the room. A waiting call's prompt still shows the kind.
                .tooltip(Tooltip::text(*kind))
                .child(Label::new(title.clone()).truncate().flex_1())
                .child(
                    Label::new(status_label(*status))
                        .size(LabelSize::Small)
                        .color(status_color(*status)),
                )
                .into_any_element(),
            Row::Hidden => return div().into_any_element(),
        };
        div().px_2().py_1().child(body).into_any_element()
    }
}

impl Render for ThreadView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors();
        v_flex()
            .size_full()
            .when(!self.plan.is_empty(), |this| {
                this.child(
                    v_flex()
                        .m_2()
                        .p_2()
                        .gap_1()
                        .rounded_sm()
                        .border_1()
                        .border_color(colors.border_variant)
                        .child(
                            Label::new("Plano")
                                .size(LabelSize::Small)
                                .color(Color::Muted),
                        )
                        .children(self.plan.iter().map(|step| {
                            h_flex()
                                .gap_2()
                                .child(Label::new(step.text.clone()).flex_1())
                                .child(
                                    Label::new(step.status)
                                        .size(LabelSize::Small)
                                        .color(Color::Muted),
                                )
                        })),
                )
            })
            .child(
                list(
                    self.list.clone(),
                    cx.processor(|this, ix, _window, cx| this.render_row(ix, cx)),
                )
                .flex_1()
                .size_full(),
            )
    }
}

fn row_of(entry: &AgentThreadEntry, cx: &App) -> Row {
    match entry {
        AgentThreadEntry::UserMessage(message) => {
            Row::User(text_of(message.content.source_blocks()).into())
        }
        AgentThreadEntry::AssistantMessage(message) => {
            let mut segments: Vec<Segment> = Vec::new();
            for chunk in &message.chunks {
                let (thought, block) = match chunk {
                    AssistantMessageChunk::Message { block, .. } => (false, block),
                    AssistantMessageChunk::Thought { block, .. } => (true, block),
                };
                let text = text_of(block.source_blocks());
                if text.is_empty() {
                    continue;
                }
                // Chunks of one kind in a row read as one run.
                match (segments.last_mut(), thought) {
                    (Some(Segment::Text(said)), false) => *said = format!("{said}{text}").into(),
                    (Some(Segment::Thought(said)), true) => *said = format!("{said}{text}").into(),
                    (_, false) => segments.push(Segment::Text(text.into())),
                    (_, true) => segments.push(Segment::Thought(text.into())),
                }
            }
            Row::Assistant(segments)
        }
        AgentThreadEntry::ToolCall(call) => Row::Tool {
            title: call.label.read(cx).source().clone(),
            kind: kind_label(call.kind()),
            status: call.status(),
        },
        AgentThreadEntry::SessionMessage(_)
        | AgentThreadEntry::Elicitation(_)
        | AgentThreadEntry::ContextCompaction(_) => Row::Hidden,
    }
}

/// The text a message carries, with a resource shown by its name.
fn text_of(blocks: &[acp::ContentBlock]) -> String {
    let mut text = String::new();
    for block in blocks {
        match block {
            acp::ContentBlock::Text(content) => text.push_str(&content.text),
            acp::ContentBlock::ResourceLink(link) => text.push_str(&link.name),
            _ => {}
        }
    }
    text
}

fn plan_of(thread: &AcpThread) -> Vec<PlanStep> {
    let Some(plan) = thread.plan() else {
        return Vec::new();
    };
    plan.entries()
        .iter()
        .map(|entry| PlanStep {
            text: entry.source.content.clone().into(),
            status: match entry.source.status {
                acp::PlanEntryStatus::Pending => "Pendente",
                acp::PlanEntryStatus::InProgress => "Em andamento",
                acp::PlanEntryStatus::Completed => "Concluída",
                acp::PlanEntryStatus::Cancelled => "Cancelada",
                _ => "Outro",
            },
        })
        .collect()
}

/// A tool call's kind in the panel's words.
pub(crate) fn kind_label(kind: &acp::ToolKind) -> &'static str {
    match kind {
        acp::ToolKind::Read => "Leitura",
        acp::ToolKind::Edit => "Edição",
        acp::ToolKind::Delete => "Exclusão",
        acp::ToolKind::Move => "Mover",
        acp::ToolKind::Search => "Busca",
        acp::ToolKind::Execute => "Comando",
        acp::ToolKind::Think => "Raciocínio",
        acp::ToolKind::Fetch => "Acesso à rede",
        acp::ToolKind::SwitchMode => "Troca de modo",
        _ => "Outro",
    }
}

pub fn status_label(status: ToolCallStatus) -> &'static str {
    match status {
        ToolCallStatus::Pending => "Pendente",
        ToolCallStatus::WaitingForConfirmation => "Aguardando permissão",
        ToolCallStatus::InProgress => "Em execução",
        ToolCallStatus::Paused => "Pausada",
        ToolCallStatus::Completed => "Concluída",
        ToolCallStatus::Failed => "Falhou",
        ToolCallStatus::Rejected => "Recusada",
        ToolCallStatus::Canceled => "Cancelada",
    }
}

fn status_color(status: ToolCallStatus) -> Color {
    match status {
        ToolCallStatus::Failed => Color::Error,
        ToolCallStatus::Rejected | ToolCallStatus::Canceled => Color::Warning,
        ToolCallStatus::Completed => Color::Success,
        _ => Color::Muted,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_of_joins_text_and_names_resources() {
        let blocks = [
            acp::ContentBlock::Text(acp::TextContent::new("veja ")),
            acp::ContentBlock::ResourceLink(acp::ResourceLink::new("a.md", "file:///a.md")),
        ];
        assert_eq!(text_of(&blocks), "veja a.md");
    }
}
