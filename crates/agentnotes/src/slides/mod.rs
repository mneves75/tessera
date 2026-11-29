//! Slide presenter modal and `---` deck splitter (plan U17).
//!
//! Splits a Markdown note on horizontal rule `---` lines (ignoring `---` inside fenced code
//! blocks), extracts leading `# heading` titles and speaker notes (`Note:` lines or
//! `<!-- notes: ... -->` comments), and presents them in a keyboard-navigable GPUI modal with
//! PDF deck export.

use std::path::PathBuf;

use editor::Editor;
use gpui::{
    App, Context, DismissEvent, EventEmitter, FocusHandle, Focusable, FontWeight, SharedString,
    WeakEntity, Window, actions, px,
};
use theme::ActiveTheme as _;
use ui::{
    Button, ButtonStyle, Color, Disableable as _, Label, LabelSize, TintColor, Toggleable as _,
    h_flex, prelude::*, v_flex,
};
use workspace::{ModalView, Workspace};

actions!(
    agentnotes,
    [ProximoSlide, SlideAnterior, AlternarNotasApresentador]
);

/// One slide extracted from a Markdown note.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Slide {
    pub title: Option<String>,
    pub body: String,
    pub notes: Option<String>,
}

/// Splits `markdown` into slides on standalone `---` lines outside fenced code blocks.
///
/// - Ignores `---` inside ```` ``` ```` or `~~~` fenced code blocks.
/// - Extracts speaker notes from `<!-- notes: ... -->` comments and from `Note:` lines (to end of slide).
/// - Extracts a leading `# heading` line as [`Slide::title`].
pub fn split_slides(markdown: &str) -> Vec<Slide> {
    let mut raw_chunks: Vec<Vec<&str>> = Vec::new();
    let mut current: Vec<&str> = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    // Inside a multi-line `<!-- notes:` comment, `---` and fences belong to the notes.
    let mut in_notes = false;

    for line in markdown.lines() {
        let trimmed_end = line.trim_end_matches('\r');
        if in_notes {
            in_notes = !trimmed_end.contains("-->");
            current.push(trimmed_end);
            continue;
        }
        if fence.is_none()
            && let Some(rest) = strip_notes_comment_start(trimmed_end)
        {
            in_notes = !rest.contains("-->");
            current.push(trimmed_end);
            continue;
        }
        update_fence_state(trimmed_end, &mut fence);
        if fence.is_none() && trimmed_end.trim() == "---" {
            raw_chunks.push(std::mem::take(&mut current));
        } else {
            current.push(trimmed_end);
        }
    }
    raw_chunks.push(current);

    let mut slides = Vec::new();
    for chunk in raw_chunks {
        if let Some(slide) = parse_slide_chunk(&chunk) {
            slides.push(slide);
        }
    }
    slides
}

fn update_fence_state(line: &str, fence: &mut Option<(char, usize)>) {
    let trimmed = line.trim_start();
    let leading_spaces = line.len().saturating_sub(trimmed.len());
    if leading_spaces > 3 {
        return;
    }
    let Some(first) = trimmed.chars().next() else {
        return;
    };
    if first != '`' && first != '~' {
        return;
    }
    let count = trimmed.chars().take_while(|&c| c == first).count();
    if count < 3 {
        return;
    }
    let rest = &trimmed[count..];
    match *fence {
        None => {
            if first == '`' && rest.contains('`') {
                return;
            }
            *fence = Some((first, count));
        }
        Some((open_ch, open_len)) => {
            if first == open_ch && count >= open_len && rest.trim().is_empty() {
                *fence = None;
            }
        }
    }
}

fn parse_slide_chunk(lines: &[&str]) -> Option<Slide> {
    let mut body_lines: Vec<String> = Vec::new();
    let mut note_blocks: Vec<String> = Vec::new();
    let mut fence: Option<(char, usize)> = None;

    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let was_in_fence = fence.is_some();
        update_fence_state(line, &mut fence);
        let in_fence = was_in_fence || fence.is_some();

        if !in_fence {
            // Check for `<!-- notes: ... -->` comment (single-line or multi-line).
            if let Some(rest) = strip_notes_comment_start(line) {
                if let Some(end_idx) = rest.find("-->") {
                    let inside = rest[..end_idx].trim();
                    if !inside.is_empty() {
                        note_blocks.push(inside.to_owned());
                    }
                    let after = rest[end_idx + 3..].trim();
                    if !after.is_empty() {
                        body_lines.push(after.to_owned());
                    }
                    i += 1;
                    continue;
                } else {
                    let mut collected = String::from(rest.trim());
                    i += 1;
                    while i < lines.len() {
                        let next_line = lines[i];
                        if let Some(end_idx) = next_line.find("-->") {
                            let part = next_line[..end_idx].trim();
                            if !part.is_empty() {
                                if !collected.is_empty() {
                                    collected.push('\n');
                                }
                                collected.push_str(part);
                            }
                            let after = next_line[end_idx + 3..].trim();
                            if !after.is_empty() {
                                body_lines.push(after.to_owned());
                            }
                            i += 1;
                            break;
                        } else {
                            if !collected.is_empty() {
                                collected.push('\n');
                            }
                            collected.push_str(next_line.trim_end());
                            i += 1;
                        }
                    }
                    if !collected.trim().is_empty() {
                        note_blocks.push(collected.trim().to_owned());
                    }
                    continue;
                }
            }

            // Check for `Note:` (or `Notes:`) line, consuming the remainder of the slide as notes.
            if let Some(first_note) = strip_note_line_prefix(line) {
                let mut collected = String::from(first_note.trim());
                for later in &lines[i + 1..] {
                    if !collected.is_empty() {
                        collected.push('\n');
                    }
                    collected.push_str(later.trim_end());
                }
                let trimmed = collected.trim();
                if !trimmed.is_empty() {
                    note_blocks.push(trimmed.to_owned());
                }
                break;
            }
        }

        body_lines.push(line.to_owned());
        i += 1;
    }

    // Trim leading and trailing blank lines from body.
    while body_lines.first().is_some_and(|l| l.trim().is_empty()) {
        body_lines.remove(0);
    }
    while body_lines.last().is_some_and(|l| l.trim().is_empty()) {
        body_lines.pop();
    }

    let notes = if note_blocks.is_empty() {
        None
    } else {
        Some(note_blocks.join("\n\n"))
    };

    if body_lines.is_empty() && notes.is_none() {
        return None;
    }

    let mut title = None;
    if let Some(first) = body_lines.first()
        && let Some(heading) = first.trim_start().strip_prefix("# ")
    {
        let clean = heading.trim();
        if !clean.is_empty() {
            title = Some(clean.to_owned());
        }
        body_lines.remove(0);
        while body_lines.first().is_some_and(|l| l.trim().is_empty()) {
            body_lines.remove(0);
        }
    }

    Some(Slide {
        title,
        body: body_lines.join("\n"),
        notes,
    })
}

fn strip_notes_comment_start(line: &str) -> Option<&str> {
    let trimmed = line.trim_start();
    let after_open = trimmed.strip_prefix("<!--")?.trim_start();
    let prefix = after_open.get(..5)?;
    if !prefix.eq_ignore_ascii_case("notes") {
        return None;
    }
    let rest = after_open[5..].trim_start();
    rest.strip_prefix(':')
}

fn strip_note_line_prefix(line: &str) -> Option<&str> {
    let trimmed = line.trim_start();
    let lower: String = trimmed.chars().take(6).collect();
    if lower.eq_ignore_ascii_case("notes:") {
        Some(&trimmed[6..])
    } else if lower
        .get(..5)
        .is_some_and(|p| p.eq_ignore_ascii_case("note:"))
    {
        Some(&trimmed[5..])
    } else {
        None
    }
}

/// GPUI modal presenter view for a Markdown slide deck (plan U17).
pub struct SlidesView {
    workspace: WeakEntity<Workspace>,
    note_title: String,
    note_path: Option<PathBuf>,
    slides: Vec<Slide>,
    current: usize,
    show_notes: bool,
    error: Option<String>,
    focus: FocusHandle,
}

impl EventEmitter<DismissEvent> for SlidesView {}

impl Focusable for SlidesView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ModalView for SlidesView {}

impl SlidesView {
    /// Opens the slide presenter for the currently active note editor in `workspace`.
    pub fn open_for_active(
        workspace: &mut Workspace,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let Some(editor) = workspace.active_item_as::<Editor>(cx) else {
            crate::app::show_notice(
                workspace,
                "Abra uma nota para apresentar os slides.".to_owned(),
                cx,
            );
            return;
        };

        let text = editor.read(cx).text(cx);
        let slides = split_slides(&text);
        if slides.is_empty() {
            crate::app::show_notice(
                workspace,
                "A nota está vazia — adicione conteúdo para apresentar.".to_owned(),
                cx,
            );
            return;
        }

        let note_path = editor
            .read(cx)
            .buffer()
            .read(cx)
            .as_singleton()
            .and_then(|buf| buf.read(cx).file().and_then(|f| f.as_local()))
            .map(|local| local.abs_path(cx));

        let note_title = note_path
            .as_ref()
            .and_then(|p| p.file_stem())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Apresentação".to_owned());

        let weak = cx.entity().downgrade();
        workspace.toggle_modal(window, cx, |window, cx| {
            Self::new(weak, note_title, note_path, slides, window, cx)
        });
    }

    pub fn new(
        workspace: WeakEntity<Workspace>,
        note_title: String,
        note_path: Option<PathBuf>,
        slides: Vec<Slide>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            workspace,
            note_title,
            note_path,
            slides,
            current: 0,
            show_notes: false,
            error: None,
            focus: cx.focus_handle(),
        }
    }

    /// Advances to the next slide, stopping at the last slide.
    pub fn next_slide(&mut self, cx: &mut Context<Self>) {
        if self.current + 1 < self.slides.len() {
            self.current += 1;
            cx.notify();
        }
    }

    /// Moves to the previous slide, stopping at index 0.
    pub fn prev_slide(&mut self, cx: &mut Context<Self>) {
        if self.current > 0 {
            self.current -= 1;
            cx.notify();
        }
    }

    /// Toggles speaker notes visibility.
    pub fn toggle_notes(&mut self, cx: &mut Context<Self>) {
        self.show_notes = !self.show_notes;
        cx.notify();
    }

    /// Zero-based index of the currently visible slide.
    #[cfg(test)]
    pub fn current_index(&self) -> usize {
        self.current
    }

    /// Total number of slides in the deck.
    #[cfg(test)]
    pub fn slide_count(&self) -> usize {
        self.slides.len()
    }

    /// Whether speaker notes are currently shown.
    #[cfg(test)]
    pub fn show_notes(&self) -> bool {
        self.show_notes
    }

    /// Currently visible slide, if any.
    #[cfg(test)]
    pub fn current_slide(&self) -> Option<&Slide> {
        self.slides.get(self.current)
    }

    /// Prompts for a destination path and exports the slide deck as a 16:9 PDF.
    pub fn export_pdf(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let start_dir = self
            .note_path
            .as_ref()
            .and_then(|p| p.parent().map(PathBuf::from))
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/")));
        let suggested = format!("{}-slides.pdf", sanitize_stem(&self.note_title));
        let picked = cx.prompt_for_new_path(&start_dir, Some(&suggested));
        let slides = self.slides.clone();
        let title = self.note_title.clone();
        let workspace = self.workspace.clone();

        cx.spawn_in(window, async move |this, cx| {
            let dest = match picked.await {
                Ok(Ok(Some(path))) => path,
                Ok(Ok(None)) | Err(_) => return,
                Ok(Err(error)) => {
                    let _ = this.update(cx, |this, cx| {
                        this.error = Some(format!("Não foi possível abrir o seletor: {error:#}"));
                        cx.notify();
                    });
                    return;
                }
            };

            let save_path = dest.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let pdf = crate::export::pdf::export_slides_pdf(&slides, &title);
                    crate::export::save_export(&save_path, &pdf.bytes).map(|()| pdf.unsupported)
                })
                .await;

            match result {
                Ok(unsupported) => {
                    let _ = this.update(cx, |this, cx| {
                        this.error = None;
                        cx.notify();
                    });
                    let mut notice = format!("Slides exportados para {}.", dest.display());
                    if !unsupported.is_empty() {
                        let shown: String = unsupported.iter().collect();
                        notice.push_str(&format!(" Sem suporte no PDF, saiu como “?”: {shown}"));
                    }
                    let _ = workspace.update(cx, |ws, cx| {
                        crate::app::show_notice(ws, notice, cx);
                    });
                }
                Err(message) => {
                    let _ = this.update(cx, |this, cx| {
                        this.error = Some(message);
                        cx.notify();
                    });
                }
            }
        })
        .detach();
    }
}

fn sanitize_stem(raw: &str) -> String {
    let cleaned: String = raw
        .trim()
        .chars()
        .map(|c| {
            if matches!(c, '/' | '\\' | ':' | '\0') {
                '-'
            } else {
                c
            }
        })
        .collect();
    if cleaned.is_empty() {
        "apresentacao".to_owned()
    } else {
        cleaned
    }
}

impl Render for SlidesView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors();
        let count = self.slides.len();
        let counter = if count == 0 {
            "0 / 0".to_owned()
        } else {
            format!("{} / {}", self.current + 1, count)
        };

        let slide_body = if let Some(slide) = self.slides.get(self.current) {
            let mut content = v_flex().gap_3();
            if let Some(title) = &slide.title {
                content = content.child(
                    div()
                        .text_lg()
                        .font_weight(FontWeight::BOLD)
                        .text_color(colors.text)
                        .pb_2()
                        .border_b_1()
                        .border_color(colors.border_variant)
                        .child(SharedString::from(title.clone())),
                );
            }
            content = content.child(render_slide_body(&slide.body, cx));
            content.into_any_element()
        } else {
            Label::new("Nenhum slide disponível.")
                .color(Color::Muted)
                .into_any_element()
        };

        let notes_panel = self.show_notes.then(|| {
            let notes_text = self
                .slides
                .get(self.current)
                .and_then(|s| s.notes.as_ref())
                .cloned();
            v_flex()
                .p_3()
                .gap_1()
                .bg(colors.panel_background)
                .border_1()
                .border_color(colors.border_variant)
                .rounded_sm()
                .child(
                    Label::new("Notas do apresentador")
                        .size(LabelSize::XSmall)
                        .color(Color::Muted),
                )
                .child(match notes_text {
                    Some(notes) => div()
                        .text_sm()
                        .text_color(colors.text)
                        .child(SharedString::from(notes))
                        .into_any_element(),
                    None => Label::new("Sem notas para este slide.")
                        .size(LabelSize::Small)
                        .color(Color::Muted)
                        .into_any_element(),
                })
        });

        let has_prev = self.current > 0;
        let has_next = self.current + 1 < count;

        v_flex()
            .id("slides-modal")
            .key_context("SlidesView")
            .track_focus(&self.focus)
            .on_action(cx.listener(|_, _: &menu::Cancel, _, cx| cx.emit(DismissEvent)))
            .on_action(cx.listener(|this, _: &ProximoSlide, _, cx| this.next_slide(cx)))
            .on_action(cx.listener(|this, _: &SlideAnterior, _, cx| this.prev_slide(cx)))
            .on_action(
                cx.listener(|this, _: &AlternarNotasApresentador, _, cx| this.toggle_notes(cx)),
            )
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.modifiers.modified() {
                    return;
                }
                match event.keystroke.key.as_str() {
                    "right" | "pagedown" | "space" => this.next_slide(cx),
                    "left" | "pageup" => this.prev_slide(cx),
                    "n" => this.toggle_notes(cx),
                    _ => {}
                }
            }))
            .w(px(760.0))
            .p_5()
            .gap_4()
            .bg(colors.elevated_surface_background)
            .border_1()
            .border_color(colors.border)
            .rounded_md()
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .child(
                        h_flex()
                            .gap_3()
                            .items_center()
                            .child(Label::new(self.note_title.clone()).size(LabelSize::Default))
                            .child(
                                Label::new(counter)
                                    .size(LabelSize::Small)
                                    .color(Color::Muted),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("exportar-slides-pdf", "Exportar PDF")
                                    .style(ButtonStyle::Outlined)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.export_pdf(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("fechar-slides", "Fechar")
                                    .style(ButtonStyle::Subtle)
                                    .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                            ),
                    ),
            )
            .child(
                v_flex()
                    .id("slide-conteudo")
                    .min_h(px(320.0))
                    .max_h(px(440.0))
                    .overflow_y_scroll()
                    .p_6()
                    .bg(colors.editor_background)
                    .border_1()
                    .border_color(colors.border_variant)
                    .rounded_sm()
                    .child(slide_body),
            )
            .children(notes_panel)
            .children(self.error.as_ref().map(|e| {
                Label::new(e.clone())
                    .size(LabelSize::Small)
                    .color(Color::Error)
            }))
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(
                        Button::new("alternar-notas-slide", "Notas")
                            .style(ButtonStyle::Subtle)
                            .toggle_state(self.show_notes)
                            .selected_style(ButtonStyle::Tinted(TintColor::Accent))
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_notes(cx))),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("slide-anterior", "Anterior")
                                    .style(ButtonStyle::Outlined)
                                    .disabled(!has_prev)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.prev_slide(cx);
                                    })),
                            )
                            .child(
                                Button::new("proximo-slide", "Próximo")
                                    .style(ButtonStyle::Filled)
                                    .disabled(!has_next)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.next_slide(cx);
                                    })),
                            ),
                    ),
            )
    }
}

fn render_slide_body(body: &str, cx: &App) -> AnyElement {
    let colors = cx.theme().colors();
    let mut blocks = v_flex().gap_2();
    let mut fence: Option<(char, usize)> = None;
    let mut code_lines: Vec<String> = Vec::new();

    for raw in body.lines() {
        let was_in_fence = fence.is_some();
        update_fence_state(raw, &mut fence);
        let now_in_fence = fence.is_some();

        if !was_in_fence && now_in_fence {
            code_lines.clear();
            continue;
        }
        if was_in_fence && !now_in_fence {
            let code = code_lines.join("\n");
            blocks = blocks.child(
                div()
                    .p_3()
                    .bg(colors.panel_background)
                    .border_1()
                    .border_color(colors.border_variant)
                    .rounded_sm()
                    .text_sm()
                    .text_color(colors.text)
                    .child(SharedString::from(code)),
            );
            code_lines.clear();
            continue;
        }
        if now_in_fence {
            code_lines.push(raw.to_owned());
            continue;
        }

        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(sub) = trimmed
            .strip_prefix("### ")
            .or_else(|| trimmed.strip_prefix("## "))
        {
            blocks = blocks.child(
                div()
                    .pt_1()
                    .text_base()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(colors.text)
                    .child(SharedString::from(sub.trim().to_owned())),
            );
        } else if let Some(quote) = trimmed.strip_prefix("> ") {
            blocks = blocks.child(
                h_flex()
                    .gap_2()
                    .child(div().w(px(3.0)).self_stretch().bg(colors.border))
                    .child(
                        div()
                            .flex_1()
                            .text_base()
                            .text_color(Color::Muted.color(cx))
                            .child(SharedString::from(quote.trim().to_owned())),
                    ),
            );
        } else if let Some(item) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
        {
            blocks = blocks.child(
                h_flex()
                    .gap_2()
                    .pl_2()
                    .child(Label::new("•").color(Color::Muted))
                    .child(
                        div()
                            .flex_1()
                            .text_base()
                            .text_color(colors.text)
                            .child(SharedString::from(item.trim().to_owned())),
                    ),
            );
        } else {
            blocks = blocks.child(
                div()
                    .text_base()
                    .text_color(colors.text)
                    .child(SharedString::from(trimmed.to_owned())),
            );
        }
    }

    blocks.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    #[test]
    fn split_slides_splits_on_rules_and_extracts_titles_and_notes() {
        let md = concat!(
            "# Abertura\n\n",
            "Primeiro tópico\n\n",
            "Note: Falar devagar nesta introdução.\n",
            "Segunda linha da nota.\n",
            "---\n",
            "## Sem H1\n\n",
            "Corpo com comentário\n",
            "<!-- notes: Lembrar do exemplo prático. -->\n",
            "---\n",
            "# Só Título\n",
        );

        let slides = split_slides(md);
        assert_eq!(slides.len(), 3);

        assert_eq!(slides[0].title.as_deref(), Some("Abertura"));
        assert_eq!(slides[0].body, "Primeiro tópico");
        assert_eq!(
            slides[0].notes.as_deref(),
            Some("Falar devagar nesta introdução.\nSegunda linha da nota.")
        );

        assert_eq!(slides[1].title, None);
        assert_eq!(slides[1].body, "## Sem H1\n\nCorpo com comentário");
        assert_eq!(
            slides[1].notes.as_deref(),
            Some("Lembrar do exemplo prático.")
        );

        assert_eq!(slides[2].title.as_deref(), Some("Só Título"));
        assert_eq!(slides[2].body, "");
        assert_eq!(slides[2].notes, None);
    }

    #[test]
    fn split_slides_ignores_rules_and_notes_inside_fenced_code_blocks() {
        let md = concat!(
            "# Código\n\n",
            "```markdown\n",
            "---\n",
            "Note: não é nota do apresentador\n",
            "<!-- notes: também não -->\n",
            "```\n\n",
            "~~~yaml\n",
            "---\n",
            "chave: valor\n",
            "~~~\n",
            "---\n",
            "# Fim\n",
        );

        let slides = split_slides(md);
        assert_eq!(slides.len(), 2);
        assert_eq!(slides[0].title.as_deref(), Some("Código"));
        assert_eq!(slides[0].notes, None);
        assert!(slides[0].body.contains("---"));
        assert!(slides[0].body.contains("Note: não é nota do apresentador"));
        assert_eq!(slides[1].title.as_deref(), Some("Fim"));
    }

    #[test]
    fn a_rule_inside_speaker_notes_keeps_them_off_the_slides() {
        let md = "# Um\n\nCorpo\n\n<!-- notes:\nsegredo um\n---\nsegredo dois\n-->\n\n---\n\n# Dois\n\nFim\n";
        let slides = split_slides(md);
        assert_eq!(slides.len(), 2, "{slides:?}");
        assert!(
            slides.iter().all(|s| !s.body.contains("segredo")),
            "{slides:?}"
        );
        assert_eq!(
            slides[0].notes.as_deref(),
            Some("segredo um\n---\nsegredo dois")
        );
        assert_eq!(slides[1].title.as_deref(), Some("Dois"));
    }

    #[test]
    fn split_slides_handles_empty_input() {
        assert!(split_slides("").is_empty());
        assert!(split_slides("   \n\n---\n  \n").is_empty());
    }

    #[gpui::test]
    async fn slides_view_navigates_and_toggles_notes(cx: &mut TestAppContext) {
        let md = concat!(
            "# Slide Um\n\nConteúdo 1\n\nNote: Nota 1\n",
            "---\n",
            "# Slide Dois\n\nConteúdo 2\n",
            "---\n",
            "# Slide Três\n\nConteúdo 3\n",
        );
        let mut opened = crate::app::tests::open_note_with(cx, md, &[]).await;

        opened.cx.update(|window, cx| {
            opened.workspace.update(cx, |ws, cx| {
                SlidesView::open_for_active(ws, window, cx);
            });
        });

        let modal = opened
            .workspace
            .read_with(&opened.cx, |ws, cx| ws.active_modal::<SlidesView>(cx))
            .expect("slides modal open");

        modal.read_with(&opened.cx, |view, _| {
            assert_eq!(view.slide_count(), 3);
            assert_eq!(view.current_index(), 0);
            assert!(!view.show_notes());
            assert_eq!(
                view.current_slide().and_then(|s| s.title.as_deref()),
                Some("Slide Um")
            );
        });

        // Navigation methods clamp at boundaries.
        modal.update(&mut opened.cx, |view, cx| {
            view.prev_slide(cx);
            assert_eq!(view.current_index(), 0);
            view.next_slide(cx);
            assert_eq!(view.current_index(), 1);
            view.toggle_notes(cx);
            assert!(view.show_notes());
        });

        // Keyboard actions drive navigation and notes toggling.
        opened.cx.dispatch_action(ProximoSlide);
        opened.cx.run_until_parked();
        modal.read_with(&opened.cx, |view, _| {
            assert_eq!(view.current_index(), 2);
            assert_eq!(
                view.current_slide().and_then(|s| s.title.as_deref()),
                Some("Slide Três")
            );
        });

        opened.cx.dispatch_action(SlideAnterior);
        opened.cx.dispatch_action(AlternarNotasApresentador);
        opened.cx.run_until_parked();
        modal.read_with(&opened.cx, |view, _| {
            assert_eq!(view.current_index(), 1);
            assert!(!view.show_notes());
        });
    }
}
