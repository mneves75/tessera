//! Shared Outline / Function List panel (plan U6 / U15 / U16, R5): shows Markdown headings as a
//! live Table of Contents (as the Markdown parser reads them, so never from code) with search filter, A-Z
//! sort toggle, and click-to-jump to the heading line in the active editor.

use editor::{Editor, EditorEvent, scroll::Autoscroll};
use gpui::{
    Action, App, Context, Entity, EventEmitter, FocusHandle, Focusable, Subscription, WeakEntity,
    Window, actions, px,
};
use language::Point;
use pulldown_cmark::{Event, Options as MdOptions, Parser, Tag, TagEnd};
use theme::ActiveTheme as _;
use ui::{Button, ButtonStyle, Color, IconName, Label, LabelSize, h_flex, prelude::*, v_flex};
use workspace::{
    Workspace,
    dock::{DockPosition, Panel, PanelEvent},
};

actions!(tessera_features, [ToggleOutline]);

/// One heading or symbol entry in the outline.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutlineEntry {
    pub level: u8,
    pub title: String,
    /// Zero-based line index in the document.
    pub line: usize,
}

/// Extracts the Markdown headings of `text` from the parser's heading events, with the options
/// Agents Notes' preview parses with, so code blocks (fenced or indented) never yield entries.
pub fn extract_markdown_headings(text: &str) -> Vec<OutlineEntry> {
    let options = MdOptions::ENABLE_TABLES
        | MdOptions::ENABLE_FOOTNOTES
        | MdOptions::ENABLE_STRIKETHROUGH
        | MdOptions::ENABLE_TASKLISTS
        | MdOptions::ENABLE_MATH
        | MdOptions::ENABLE_WIKILINKS
        | MdOptions::ENABLE_GFM;
    let mut entries = Vec::new();
    let mut heading: Option<(u8, String, usize)> = None;
    // Heading offsets only grow, so the line count advances through the text once.
    let (mut counted_to, mut line) = (0, 0);
    for (event, range) in Parser::new_ext(text, options).into_offset_iter() {
        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                let start = range.start.max(counted_to);
                line += text.as_bytes()[counted_to..start]
                    .iter()
                    .filter(|&&b| b == b'\n')
                    .count();
                counted_to = start;
                heading = Some((level as u8, String::new(), line));
            }
            Event::End(TagEnd::Heading(_)) => {
                if let Some((level, title, line)) = heading.take() {
                    let title = title.trim().to_owned();
                    if !title.is_empty() {
                        entries.push(OutlineEntry { level, title, line });
                    }
                }
            }
            Event::Text(part) | Event::Code(part) | Event::InlineMath(part) => {
                if let Some((_, title, _)) = heading.as_mut() {
                    title.push_str(&part);
                }
            }
            Event::SoftBreak | Event::HardBreak => {
                if let Some((_, title, _)) = heading.as_mut() {
                    title.push(' ');
                }
            }
            _ => {}
        }
    }
    entries
}

pub fn register(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    let weak = cx.entity().downgrade();
    let panel = cx.new(|cx| OutlinePanel::new(weak, window, cx));
    workspace.add_panel(panel, window, cx);
    workspace.register_action(|workspace, _: &ToggleOutline, window, cx| {
        workspace.toggle_panel_focus::<OutlinePanel>(window, cx);
    });
}

pub struct OutlinePanel {
    workspace: WeakEntity<Workspace>,
    focus: FocusHandle,
    position: DockPosition,
    search: Entity<Editor>,
    entries: Vec<OutlineEntry>,
    sorted: bool,
    editor_sub: Option<Subscription>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<PanelEvent> for OutlinePanel {}

impl Focusable for OutlinePanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl OutlinePanel {
    pub fn new(
        workspace: WeakEntity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| {
            let mut editor = Editor::single_line(window, cx);
            editor.set_placeholder_text("Filtrar sumário", window, cx);
            editor
        });
        let mut subs = vec![cx.subscribe(&search, |_, _, event: &EditorEvent, cx| {
            if matches!(event, EditorEvent::BufferEdited) {
                cx.notify();
            }
        })];
        if let Some(ws) = workspace.upgrade() {
            subs.push(cx.subscribe(&ws, |this, _, event, cx| {
                if matches!(event, workspace::Event::ActiveItemChanged) {
                    this.refresh(cx);
                }
            }));
        }
        let panel = Self {
            workspace,
            focus: cx.focus_handle(),
            position: DockPosition::Right,
            search,
            entries: Vec::new(),
            sorted: false,
            editor_sub: None,
            _subscriptions: subs,
        };
        // Built inside the workspace's own `observe_new` update, which `refresh` reads.
        cx.spawn(async move |this, cx| {
            let _ = this.update(cx, |this, cx| this.refresh(cx));
        })
        .detach();
        panel
    }

    pub fn entries(&self) -> &[OutlineEntry] {
        &self.entries
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let editor = self
            .workspace
            .upgrade()
            .and_then(|ws| ws.read(cx).active_item_as::<Editor>(cx));
        let Some(editor) = editor else {
            self.entries.clear();
            self.editor_sub = None;
            cx.notify();
            return;
        };
        let text = editor.read(cx).text(cx);
        self.entries = extract_markdown_headings(&text);
        self.editor_sub = Some(cx.subscribe(&editor, |this, ed, event: &EditorEvent, cx| {
            if matches!(event, EditorEvent::BufferEdited) {
                let text = ed.read(cx).text(cx);
                this.entries = extract_markdown_headings(&text);
                cx.notify();
            }
        }));
        cx.notify();
    }

    pub fn jump_to_line(&self, line: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self
            .workspace
            .upgrade()
            .and_then(|ws| ws.read(cx).active_item_as::<Editor>(cx))
        else {
            return;
        };
        editor.update(cx, |editor, cx| {
            let point = Point::new(line as u32, 0);
            editor.change_selections(Default::default(), window, cx, |s| {
                s.select_ranges([point..point]);
            });
            editor.request_autoscroll(Autoscroll::center(), cx);
            window.focus(&editor.focus_handle(cx), cx);
        });
    }

    fn visible_entries(&self, cx: &App) -> Vec<OutlineEntry> {
        let query = self.search.read(cx).text(cx).trim().to_lowercase();
        let mut out: Vec<OutlineEntry> = self
            .entries
            .iter()
            .filter(|e| query.is_empty() || e.title.to_lowercase().contains(&query))
            .cloned()
            .collect();
        if self.sorted {
            out.sort_by(|a, b| {
                a.title
                    .to_lowercase()
                    .cmp(&b.title.to_lowercase())
                    .then_with(|| a.line.cmp(&b.line))
            });
        }
        out
    }
}

impl Render for OutlinePanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors();
        let shown = self.visible_entries(cx);
        let sort_label = if self.sorted { "Posição" } else { "A–Z" };

        let body = if shown.is_empty() {
            Label::new("Nenhum título encontrado.")
                .color(Color::Muted)
                .into_any_element()
        } else {
            let mut list = v_flex()
                .id("outline-list")
                .gap_1()
                .flex_1()
                .overflow_y_scroll();
            for (ix, entry) in shown.into_iter().enumerate() {
                let indent = px(((entry.level.saturating_sub(1)) as f32) * 12.0);
                let line = entry.line;
                list = list.child(
                    h_flex().id(("outline-row", ix)).pl(indent).child(
                        Button::new(("outline-btn", ix), entry.title)
                            .style(ButtonStyle::Subtle)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.jump_to_line(line, window, cx);
                            })),
                    ),
                );
            }
            list.into_any_element()
        };

        v_flex()
            .id("outline-panel")
            .track_focus(&self.focus)
            .size_full()
            .p_3()
            .gap_2()
            .bg(colors.panel_background)
            .child(
                h_flex()
                    .justify_between()
                    .child(Label::new("Sumário").size(LabelSize::Large))
                    .child(
                        Button::new("ordenar-sumario", sort_label)
                            .style(ButtonStyle::Subtle)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sorted = !this.sorted;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .px_2()
                    .py_1()
                    .border_1()
                    .border_color(colors.border)
                    .rounded_sm()
                    .child(self.search.clone()),
            )
            .child(body)
    }
}

impl Panel for OutlinePanel {
    fn persistent_name() -> &'static str {
        "Sumário"
    }

    fn panel_key() -> &'static str {
        "outline_shared"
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
        px(240.0)
    }

    fn icon(&self, _window: &Window, _cx: &App) -> Option<IconName> {
        Some(IconName::ListTree)
    }

    fn icon_tooltip(&self, _window: &Window, _cx: &App) -> Option<&'static str> {
        Some("Sumário")
    }

    fn toggle_action(&self) -> Box<dyn Action> {
        Box::new(ToggleOutline)
    }

    fn activation_priority(&self) -> u32 {
        3
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_headings_and_skips_fenced_code_blocks() {
        let md = "\
# Título
texto
```md
# Não é título
```
## Seção A ##
~~~
## Também não
~~~
### Subseção
";
        let got = extract_markdown_headings(md);
        assert_eq!(
            got,
            vec![
                OutlineEntry {
                    level: 1,
                    title: "Título".into(),
                    line: 0,
                },
                OutlineEntry {
                    level: 2,
                    title: "Seção A".into(),
                    line: 5,
                },
                OutlineEntry {
                    level: 3,
                    title: "Subseção".into(),
                    line: 9,
                },
            ]
        );
    }

    /// A `#` line inside a four-space-indented code block is code, not a heading.
    #[test]
    fn an_indented_code_block_yields_no_heading() {
        let md = "# Título\n\nparágrafo\n\n    # comentário de shell\n    echo oi\n\n## Fim\n";
        let got = extract_markdown_headings(md);
        assert_eq!(
            got,
            vec![
                OutlineEntry {
                    level: 1,
                    title: "Título".into(),
                    line: 0,
                },
                OutlineEntry {
                    level: 2,
                    title: "Fim".into(),
                    line: 7,
                },
            ]
        );
    }
}
