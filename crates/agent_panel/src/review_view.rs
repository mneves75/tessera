//! The changeset review: each changed file with its kind and flags, its diff on a click, and
//! Aplicar (disabled until every flagged file has been opened) and Descartar; after Aplicar,
//! Desfazer. The view owns the [`Review`] and, after Aplicar, its [`Undo`]; the panel owns the
//! run workspace, does what the buttons ask through [`ReviewEvent`], and hands back the
//! outcome.

use std::ops::Range;

use gpui::{EventEmitter, ListSizingBehavior, uniform_list};
use imara_diff::{Algorithm, BasicLineDiffPrinter, Diff, InternedInput, UnifiedDiffConfig};
use run_workspace::{ApplyReport, ChangeKind, RelPath, Undo};
use ui::{Chip, prelude::*};

use crate::review::{Flag, Review};

/// What the panel is asked to do with the review's changeset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewEvent {
    Aplicar,
    Descartar,
    Desfazer,
}

/// What Aplicar did, as the review shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Applied {
    pub applied: usize,
    /// Each file the vault kept, with where the agent's version went (`None` for a deletion).
    pub conflicts: Vec<(RelPath, Option<RelPath>)>,
    pub failed: Vec<RelPath>,
}

impl Applied {
    pub fn of(report: &ApplyReport) -> Self {
        Self {
            applied: report.applied.len(),
            conflicts: report
                .conflicts
                .iter()
                .map(|conflict| (conflict.path.clone(), conflict.agent_copy.clone()))
                .collect(),
            failed: report.failed.iter().map(|(path, _)| path.clone()).collect(),
        }
    }

    /// The report, one line each: the count, then every conflict and failure by name.
    pub fn lines(&self) -> Vec<SharedString> {
        let mut lines = vec![SharedString::from(format!("Aplicados: {}", self.applied))];
        for (path, copy) in &self.conflicts {
            lines.push(match copy {
                Some(copy) => format!(
                    "Conflito em {}: a versão do agente está em {}",
                    path.as_str(),
                    copy.as_str()
                )
                .into(),
                None => {
                    format!("Conflito em {}: o arquivo ficou como estava", path.as_str()).into()
                }
            });
        }
        for path in &self.failed {
            lines.push(format!("Falhou: {}", path.as_str()).into());
        }
        lines
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Applied(Applied),
    Error(SharedString),
    /// Desfazer put the vault back as it was before Aplicar.
    Undone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    Hunk,
    Context,
    Added,
    Removed,
}

pub struct ReviewView {
    review: Review,
    /// The file whose diff is shown, by index, with its lines.
    opened: Option<(usize, Vec<(LineKind, SharedString)>)>,
    outcome: Option<Outcome>,
    /// After Aplicar: its undo, with the vault paths it wrote, until Desfazer succeeds.
    undo: Option<(Undo, Vec<RelPath>)>,
    /// What went wrong after Aplicar wrote the vault: its bookkeeping, or a Desfazer.
    alert: Option<SharedString>,
}

impl EventEmitter<ReviewEvent> for ReviewView {}

impl ReviewView {
    pub fn new(review: Review) -> Self {
        Self {
            review,
            opened: None,
            outcome: None,
            undo: None,
            alert: None,
        }
    }

    pub fn review(&self) -> &Review {
        &self.review
    }

    pub fn can_apply(&self) -> bool {
        self.outcome.is_none() && self.review.can_apply()
    }

    pub fn outcome(&self) -> Option<&Outcome> {
        self.outcome.as_ref()
    }

    pub fn set_outcome(&mut self, outcome: Outcome, cx: &mut Context<Self>) {
        self.outcome = Some(outcome);
        cx.notify();
    }

    /// Keeps Aplicar's undo, with the vault paths it wrote, for Desfazer.
    pub fn keep_undo(&mut self, undo: Undo, written: Vec<RelPath>, cx: &mut Context<Self>) {
        self.undo = Some((undo, written));
        cx.notify();
    }

    /// The undo for Desfazer, which leaves the view until it is kept again.
    pub fn take_undo(&mut self) -> Option<(Undo, Vec<RelPath>)> {
        self.undo.take()
    }

    pub fn alert(&self) -> Option<&SharedString> {
        self.alert.as_ref()
    }

    pub fn set_alert(&mut self, alert: Option<SharedString>, cx: &mut Context<Self>) {
        self.alert = alert;
        cx.notify();
    }

    /// Desfazer is offered after Aplicar wrote anything, until it succeeds, its bookkeeping
    /// included.
    pub fn can_undo(&self) -> bool {
        matches!(self.outcome, Some(Outcome::Applied(_)))
            && self.undo.as_ref().is_some_and(|(undo, _)| !undo.is_empty())
    }

    /// The path whose diff is shown.
    pub fn opened(&self) -> Option<&RelPath> {
        let (ix, _) = self.opened.as_ref()?;
        self.review.files().get(*ix).map(|(change, _)| &change.path)
    }

    pub fn diff(&self) -> &[(LineKind, SharedString)] {
        self.opened.as_ref().map_or(&[], |(_, lines)| lines)
    }

    /// Shows `path`'s diff and counts it as opened for the gate.
    pub fn open(&mut self, path: &RelPath, cx: &mut Context<Self>) {
        let Some(ix) = self
            .review
            .files()
            .iter()
            .position(|(change, _)| change.path == *path)
        else {
            return;
        };
        self.open_ix(ix, cx);
    }

    fn open_ix(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some((change, _)) = self.review.files().get(ix) else {
            return;
        };
        let lines = diff_lines(change.old.as_deref(), change.new.as_deref());
        let path = change.path.clone();
        self.review.open(&path);
        self.opened = Some((ix, lines));
        cx.notify();
    }

    /// Aplicar, once the gate allows it.
    pub fn apply(&mut self, cx: &mut Context<Self>) {
        if self.can_apply() {
            cx.emit(ReviewEvent::Aplicar);
        }
    }

    /// Desfazer, while it is offered.
    pub fn undo(&mut self, cx: &mut Context<Self>) {
        if self.can_undo() {
            cx.emit(ReviewEvent::Desfazer);
        }
    }

    pub fn discard(&mut self, cx: &mut Context<Self>) {
        if self.outcome.is_none() {
            cx.emit(ReviewEvent::Descartar);
        }
    }

    fn render_diff_lines(
        &mut self,
        range: Range<usize>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        // A tint of the line's own colour: some themes' diff backgrounds are opaque and
        // would hide the text.
        let tint = |color: Color| Some(color.color(cx).opacity(0.12));
        let lines = self.diff();
        range
            .filter_map(|ix| lines.get(ix))
            .map(|(kind, text)| {
                let (color, bg) = match kind {
                    LineKind::Added => (Color::Created, tint(Color::Created)),
                    LineKind::Removed => (Color::Deleted, tint(Color::Deleted)),
                    LineKind::Hunk => (Color::Muted, None),
                    LineKind::Context => (Color::Default, None),
                };
                div()
                    .px_1()
                    .when_some(bg, |this, bg| this.bg(bg))
                    .child(
                        Label::new(text.clone())
                            .buffer_font(cx)
                            .size(LabelSize::Small)
                            .color(color)
                            .single_line(),
                    )
                    .into_any_element()
            })
            .collect()
    }
}

impl Render for ReviewView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors();
        let root = v_flex()
            .m_2()
            .p_2()
            .gap_2()
            .rounded_sm()
            .border_1()
            .border_color(colors.border)
            .child(
                Label::new("Revisão")
                    .size(LabelSize::Small)
                    .color(Color::Muted),
            );
        let alert = self
            .alert
            .clone()
            .map(|alert| Label::new(alert).color(Color::Error));
        match &self.outcome {
            Some(Outcome::Applied(applied)) => {
                return root
                    .children(applied.lines().into_iter().enumerate().map(|(ix, line)| {
                        Label::new(line).color(if ix == 0 {
                            Color::Default
                        } else {
                            Color::Warning
                        })
                    }))
                    .children(alert)
                    .when(self.can_undo(), |this| {
                        this.child(
                            h_flex().justify_end().child(
                                Button::new("desfazer", "Desfazer")
                                    .style(ButtonStyle::Outlined)
                                    .tab_index(0isize)
                                    .on_click(cx.listener(|this, _, _, cx| this.undo(cx))),
                            ),
                        )
                    })
                    .into_any_element();
            }
            Some(Outcome::Error(message)) => {
                return root
                    .child(Label::new(message.clone()).color(Color::Error))
                    .into_any_element();
            }
            Some(Outcome::Undone) => {
                return root
                    .child(Label::new("Desfeito: o cofre voltou a como estava."))
                    .into_any_element();
            }
            None => {}
        }
        let opened = self.opened.as_ref().map(|(ix, _)| *ix);
        let files = self
            .review
            .files()
            .iter()
            .enumerate()
            .map(|(ix, (change, flags))| {
                let kind = match change.kind {
                    ChangeKind::Added => "Adicionada",
                    ChangeKind::Modified => "Modificada",
                    ChangeKind::Deleted => "Removida",
                };
                h_flex()
                    .gap_2()
                    .child(
                        Button::new(("arquivo", ix), change.path.as_str().to_owned())
                            .toggle_state(opened == Some(ix))
                            .tab_index(0isize)
                            .on_click(cx.listener(move |this, _, _, cx| this.open_ix(ix, cx))),
                    )
                    .child(Label::new(kind).size(LabelSize::Small).color(Color::Muted))
                    .children(flags.iter().map(|flag| {
                        Chip::new(match flag {
                            Flag::Url => "Link",
                            Flag::Html => "HTML",
                        })
                        .label_color(Color::Warning)
                    }))
            });
        let diff_len = self.diff().len();
        root.children(files)
            .when(opened.is_some(), |this| {
                this.child(
                    div()
                        .rounded_sm()
                        .border_1()
                        .border_color(colors.border_variant)
                        .bg(colors.editor_background)
                        .child(
                            uniform_list(
                                "diff",
                                diff_len,
                                cx.processor(|this, range, _window, cx| {
                                    this.render_diff_lines(range, cx)
                                }),
                            )
                            .with_sizing_behavior(ListSizingBehavior::Infer)
                            .max_h(rems(20.)),
                        ),
                )
            })
            .child(
                h_flex()
                    .gap_2()
                    .justify_end()
                    .child(
                        Button::new("descartar", "Descartar")
                            .style(ButtonStyle::Outlined)
                            .tab_index(0isize)
                            .on_click(cx.listener(|this, _, _, cx| this.discard(cx))),
                    )
                    .child(
                        Button::new("aplicar", "Aplicar")
                            .style(ButtonStyle::Filled)
                            .disabled(!self.can_apply())
                            .tab_index(0isize)
                            .on_click(cx.listener(|this, _, _, cx| this.apply(cx))),
                    ),
            )
            .into_any_element()
    }
}

/// A unified diff of `old` against `new`, line by line. Bytes that are not UTF-8 are read
/// lossily.
fn diff_lines(old: Option<&[u8]>, new: Option<&[u8]>) -> Vec<(LineKind, SharedString)> {
    let old = String::from_utf8_lossy(old.unwrap_or_default());
    let new = String::from_utf8_lossy(new.unwrap_or_default());
    let input = InternedInput::new(old.as_ref(), new.as_ref());
    let mut diff = Diff::compute(Algorithm::Histogram, &input);
    diff.postprocess_lines(&input);
    let printer = BasicLineDiffPrinter(&input.interner);
    diff.unified_diff(&printer, UnifiedDiffConfig::default(), &input)
        .to_string()
        .lines()
        .map(|line| {
            let kind = if line.starts_with("@@") {
                LineKind::Hunk
            } else if line.starts_with('+') {
                LineKind::Added
            } else if line.starts_with('-') {
                LineKind::Removed
            } else {
                LineKind::Context
            };
            (kind, SharedString::from(line.to_owned()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diff_lines_mark_each_side() {
        let lines = diff_lines(Some(b"# A\n"), Some(b"# A\nmais\n"));
        let kinds: Vec<_> = lines.iter().map(|(kind, _)| *kind).collect();
        assert_eq!(kinds, [LineKind::Hunk, LineKind::Context, LineKind::Added]);
        assert_eq!(lines[2].1.as_ref(), "+mais");
    }

    #[test]
    fn an_added_file_is_all_added() {
        let lines = diff_lines(None, Some(b"um\ndois\n"));
        assert!(
            lines[1..].iter().all(|(kind, _)| *kind == LineKind::Added),
            "{lines:?}"
        );
    }
}
