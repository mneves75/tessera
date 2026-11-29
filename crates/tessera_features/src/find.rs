//! Shared Find, Replace, Marks and Find in Files panel (plan R5 / U15, KTD10): powered by
//! `npp_core::search` and `npp_regex` (Boost regex) across both macOS and Linux.

use std::{
    ops::Range,
    path::{Path, PathBuf},
};

use editor::{Editor, scroll::Autoscroll};
use gpui::{
    Action, App, Context, Entity, EventEmitter, FocusHandle, Focusable, Task, WeakEntity, Window,
    actions, px,
};
use language::Point;
use npp_core::search::{Direction, Mode, Options, Searcher};
use theme::ActiveTheme as _;
use ui::{Button, ButtonStyle, Color, IconName, Label, LabelSize, h_flex, prelude::*, v_flex};
use workspace::{
    OpenOptions, Workspace,
    dock::{DockPosition, Panel, PanelEvent},
};

actions!(tessera_features, [ToggleFind]);

const MAX_FILE_READ: u64 = 16 * 1024 * 1024;
const MAX_VAULT_HITS: usize = 500;

/// One match inside a file returned by [`find_in_folder`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileHit {
    pub path: PathBuf,
    pub rel_path: String,
    /// Zero-based line index.
    pub line: usize,
    pub preview: String,
}

/// Finds every match of `query` in `text` using Notepad++/Tessera's search engine (including
/// Boost regex when `options.mode == Mode::Regex`).
pub fn find_all_in_text(
    text: &str,
    query: &str,
    options: &Options,
) -> Result<Vec<Range<usize>>, String> {
    if query.is_empty() {
        return Ok(Vec::new());
    }
    let mut searcher = Searcher::new(text);
    searcher
        .find_all(query, options, 0..text.len())
        .map_err(|e| format!("Expressão inválida: {e:?}"))
}

/// Replaces every match of `query` with `replacement` in `text`, returning `(new_text, count)`.
pub fn replace_all_in_text(
    text: &str,
    query: &str,
    replacement: &str,
    options: &Options,
) -> Result<(String, usize), String> {
    if query.is_empty() {
        return Ok((text.to_owned(), 0));
    }
    let mut searcher = Searcher::new(text);
    let outcome = searcher
        .replace_all(query, replacement, options, 0..text.len())
        .map_err(|e| format!("Expressão inválida: {e:?}"))?;
    let replaced = searcher.text().to_owned();
    Ok((replaced, outcome.count))
}

/// Searches all Markdown/text files inside `root`, skipping hidden directories, `Trash/`, and
/// symbolic links, reading each file safely with `safe_save::read_bound_at_most`.
pub fn find_in_folder(root: &Path, query: &str, options: &Options) -> Result<Vec<FileHit>, String> {
    if query.is_empty() {
        return Ok(Vec::new());
    }
    let real_root = root.canonicalize().map_err(|e| e.to_string())?;
    let mut hits = Vec::new();
    let mut stack = vec![real_root.clone()];
    while let Some(dir) = stack.pop() {
        if hits.len() >= MAX_VAULT_HITS {
            break;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut children: Vec<_> = entries.filter_map(Result::ok).collect();
        children.sort_by_key(|e| e.file_name());
        for entry in children {
            if hits.len() >= MAX_VAULT_HITS {
                break;
            }
            let path = entry.path();
            let Ok(meta) = path.symlink_metadata() else {
                continue;
            };
            if meta.is_symlink() {
                continue;
            }
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if name_str.starts_with('.') {
                continue;
            }
            if meta.is_dir() {
                if dir == real_root && name_str == "Trash" {
                    continue;
                }
                stack.push(path);
                continue;
            }
            if !meta.is_file() {
                continue;
            }
            let is_note = matches!(
                path.extension().and_then(|e| e.to_str()),
                Some("md" | "markdown" | "txt")
            );
            if !is_note {
                continue;
            }
            let Ok((bytes, _)) = safe_save::read_bound_at_most(&path, MAX_FILE_READ) else {
                continue;
            };
            let Ok(text) = String::from_utf8(bytes) else {
                continue;
            };
            let ranges = find_all_in_text(&text, query, options)?;
            if ranges.is_empty() {
                continue;
            }
            let rel_path = path
                .strip_prefix(&real_root)
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|_| name_str.into_owned());
            let mut last_line = None;
            for range in ranges {
                if hits.len() >= MAX_VAULT_HITS {
                    break;
                }
                let line = byte_offset_to_line(&text, range.start);
                if last_line == Some(line) {
                    continue;
                }
                last_line = Some(line);
                let preview = text
                    .lines()
                    .nth(line)
                    .unwrap_or_default()
                    .trim()
                    .chars()
                    .take(120)
                    .collect();
                hits.push(FileHit {
                    path: path.clone(),
                    rel_path: rel_path.clone(),
                    line,
                    preview,
                });
            }
        }
    }
    Ok(hits)
}

fn byte_offset_to_line(text: &str, offset: usize) -> usize {
    let clamped = offset.min(text.len());
    text.as_bytes()[..clamped]
        .iter()
        .filter(|&&b| b == b'\n')
        .count()
}

fn byte_offset_to_point(text: &str, offset: usize) -> Point {
    let clamped = offset.min(text.len());
    let before = &text[..clamped];
    let row = before.bytes().filter(|&b| b == b'\n').count() as u32;
    let col = before
        .rsplit_once('\n')
        .map_or(before.len(), |(_, tail)| tail.len()) as u32;
    Point::new(row, col)
}

/// Registers the shared Find & Find in Files dock panel on `workspace`.
pub fn register(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    let weak = cx.entity().downgrade();
    let panel = cx.new(|cx| FindPanel::new(weak, window, cx));
    workspace.add_panel(panel, window, cx);
    workspace.register_action(|workspace, _: &ToggleFind, window, cx| {
        workspace.toggle_panel_focus::<FindPanel>(window, cx);
    });
}

pub struct FindPanel {
    workspace: WeakEntity<Workspace>,
    focus: FocusHandle,
    position: DockPosition,
    query: Entity<Editor>,
    replacement: Entity<Editor>,
    mode: Mode,
    match_case: bool,
    marks: Vec<Range<usize>>,
    file_hits: Vec<FileHit>,
    status: Option<String>,
    searching: Option<Task<()>>,
}

impl EventEmitter<PanelEvent> for FindPanel {}

impl Focusable for FindPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl FindPanel {
    pub fn new(
        workspace: WeakEntity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let query = cx.new(|cx| {
            let mut e = Editor::single_line(window, cx);
            e.set_placeholder_text("Localizar (texto ou regex Boost)", window, cx);
            e
        });
        let replacement = cx.new(|cx| {
            let mut e = Editor::single_line(window, cx);
            e.set_placeholder_text("Substituir por", window, cx);
            e
        });
        Self {
            workspace,
            focus: cx.focus_handle(),
            position: DockPosition::Bottom,
            query,
            replacement,
            mode: Mode::Normal,
            match_case: false,
            marks: Vec::new(),
            file_hits: Vec::new(),
            status: None,
            searching: None,
        }
    }

    fn options(&self, direction: Direction) -> Options {
        Options {
            mode: self.mode,
            match_case: self.match_case,
            wrap: true,
            direction,
            ..Options::default()
        }
    }

    pub fn set_query(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.query
            .update(cx, |e, cx| e.set_text(text.to_owned(), window, cx));
    }

    pub fn set_mode(&mut self, mode: Mode, cx: &mut Context<Self>) {
        self.mode = mode;
        cx.notify();
    }

    pub fn marks(&self) -> &[Range<usize>] {
        &self.marks
    }

    pub fn file_hits(&self) -> &[FileHit] {
        &self.file_hits
    }

    pub fn find_next(&mut self, direction: Direction, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.query.read(cx).text(cx);
        let Some(editor) = self
            .workspace
            .upgrade()
            .and_then(|ws| ws.read(cx).active_item_as::<Editor>(cx))
        else {
            self.status = Some("Abra uma nota para localizar.".to_owned());
            cx.notify();
            return;
        };
        let text = editor.read(cx).text(cx);
        let opts = self.options(direction);
        match find_all_in_text(&text, &query, &opts) {
            Ok(hits) if hits.is_empty() => {
                self.status = Some("Nenhuma ocorrência encontrada.".to_owned());
            }
            Ok(hits) => {
                let caret_offset = editor.update(cx, |ed, cx| {
                    let snap = ed.snapshot(window, cx);
                    ed.selections
                        .newest::<editor::MultiBufferOffset>(&snap)
                        .end
                        .0
                });
                let picked = match direction {
                    Direction::Down => hits
                        .iter()
                        .find(|r| r.start >= caret_offset)
                        .or_else(|| hits.first())
                        .cloned(),
                    Direction::Up => hits
                        .iter()
                        .rev()
                        .find(|r| r.end <= caret_offset)
                        .or_else(|| hits.last())
                        .cloned(),
                };
                if let Some(range) = picked {
                    let start = byte_offset_to_point(&text, range.start);
                    let end = byte_offset_to_point(&text, range.end);
                    editor.update(cx, |editor, cx| {
                        editor.change_selections(Default::default(), window, cx, |s| {
                            s.select_ranges([start..end]);
                        });
                        editor.request_autoscroll(Autoscroll::center(), cx);
                    });
                }
                self.status = Some(format!("{} ocorrência(s).", hits.len()));
            }
            Err(err) => self.status = Some(err),
        }
        cx.notify();
    }

    pub fn mark_all(&mut self, cx: &mut Context<Self>) {
        let query = self.query.read(cx).text(cx);
        let Some(editor) = self
            .workspace
            .upgrade()
            .and_then(|ws| ws.read(cx).active_item_as::<Editor>(cx))
        else {
            self.status = Some("Abra uma nota para marcar.".to_owned());
            cx.notify();
            return;
        };
        let text = editor.read(cx).text(cx);
        match find_all_in_text(&text, &query, &self.options(Direction::Down)) {
            Ok(hits) => {
                let count = hits.len();
                self.marks = hits;
                self.status = Some(format!("{count} marca(s) na nota."));
            }
            Err(err) => self.status = Some(err),
        }
        cx.notify();
    }

    pub fn replace_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.query.read(cx).text(cx);
        let replacement = self.replacement.read(cx).text(cx);
        let Some(editor) = self
            .workspace
            .upgrade()
            .and_then(|ws| ws.read(cx).active_item_as::<Editor>(cx))
        else {
            self.status = Some("Abra uma nota para substituir.".to_owned());
            cx.notify();
            return;
        };
        let text = editor.read(cx).text(cx);
        match replace_all_in_text(&text, &query, &replacement, &self.options(Direction::Down)) {
            Ok((next, count)) => {
                if count > 0 {
                    editor.update(cx, |ed, cx| ed.set_text(next, window, cx));
                }
                self.status = Some(format!("{count} substituição(ões)."));
            }
            Err(err) => self.status = Some(err),
        }
        cx.notify();
    }

    pub fn find_in_vault(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.query.read(cx).text(cx);
        let root = self.workspace.upgrade().and_then(|ws| {
            ws.read(cx)
                .project()
                .read(cx)
                .visible_worktrees(cx)
                .next()
                .map(|wt| wt.read(cx).abs_path().to_path_buf())
        });
        let Some(root) = root else {
            self.status = Some("Abra um cofre para buscar em arquivos.".to_owned());
            cx.notify();
            return;
        };
        let opts = self.options(Direction::Down);
        let task = cx
            .background_executor()
            .spawn(async move { find_in_folder(&root, &query, &opts) });
        self.status = Some("Buscando no cofre…".to_owned());
        self.searching = Some(cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(hits) => {
                        this.status = Some(format!("{} resultado(s) no cofre.", hits.len()));
                        this.file_hits = hits;
                    }
                    Err(err) => this.status = Some(err),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn open_hit(&self, hit: &FileHit, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ws) = self.workspace.upgrade() else {
            return;
        };
        let path = hit.path.clone();
        let line = hit.line;
        let opening = ws.update(cx, |ws, cx| {
            ws.open_abs_path(path, OpenOptions::default(), window, cx)
        });
        cx.spawn_in(window, async move |_, cx| {
            if let Ok(item) = opening.await
                && let Some(editor) = cx.update(|_, cx| item.act_as::<Editor>(cx)).ok().flatten()
            {
                let _ = editor.update_in(cx, |editor, window, cx| {
                    let point = Point::new(line as u32, 0);
                    editor.change_selections(Default::default(), window, cx, |s| {
                        s.select_ranges([point..point]);
                    });
                    editor.request_autoscroll(Autoscroll::center(), cx);
                });
            }
        })
        .detach();
    }
}

impl Render for FindPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors();
        let mode_label = match self.mode {
            Mode::Normal => "Normal",
            Mode::Extended => "Estendido",
            Mode::Regex => "Regex (Boost)",
        };
        let case_label = if self.match_case {
            "Aa: sim"
        } else {
            "Aa: não"
        };

        let mut results = v_flex()
            .id("find-results-list")
            .gap_1()
            .flex_1()
            .overflow_y_scroll();
        for (ix, hit) in self.file_hits.iter().enumerate() {
            let hit_clone = hit.clone();
            let text = format!("{}:{} — {}", hit.rel_path, hit.line + 1, hit.preview);
            results = results.child(
                Button::new(("find-hit", ix), text)
                    .style(ButtonStyle::Subtle)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_hit(&hit_clone, window, cx);
                    })),
            );
        }

        v_flex()
            .id("find-panel")
            .track_focus(&self.focus)
            .size_full()
            .p_3()
            .gap_2()
            .bg(colors.panel_background)
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .px_2()
                            .py_1()
                            .border_1()
                            .border_color(colors.border)
                            .rounded_sm()
                            .child(self.query.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .px_2()
                            .py_1()
                            .border_1()
                            .border_color(colors.border)
                            .rounded_sm()
                            .child(self.replacement.clone()),
                    )
                    .child(Button::new("find-mode", mode_label).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.mode = match this.mode {
                                Mode::Normal => Mode::Extended,
                                Mode::Extended => Mode::Regex,
                                Mode::Regex => Mode::Normal,
                            };
                            cx.notify();
                        },
                    )))
                    .child(Button::new("find-case", case_label).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.match_case = !this.match_case;
                            cx.notify();
                        },
                    ))),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(Button::new("find-prev", "Anterior").on_click(
                        cx.listener(|this, _, window, cx| {
                            this.find_next(Direction::Up, window, cx)
                        }),
                    ))
                    .child(Button::new("find-next", "Próxima").on_click(cx.listener(
                        |this, _, window, cx| this.find_next(Direction::Down, window, cx),
                    )))
                    .child(
                        Button::new("find-replace-all", "Substituir tudo").on_click(
                            cx.listener(|this, _, window, cx| this.replace_all(window, cx)),
                        ),
                    )
                    .child(
                        Button::new("find-mark-all", "Marcar tudo")
                            .on_click(cx.listener(|this, _, _, cx| this.mark_all(cx))),
                    )
                    .child(Button::new("find-in-vault", "Buscar no cofre").on_click(
                        cx.listener(|this, _, window, cx| this.find_in_vault(window, cx)),
                    ))
                    .children(self.status.as_ref().map(|s| {
                        Label::new(s.clone())
                            .size(LabelSize::Small)
                            .color(Color::Muted)
                    })),
            )
            .child(results)
    }
}

impl Panel for FindPanel {
    fn persistent_name() -> &'static str {
        "Localizar"
    }

    fn panel_key() -> &'static str {
        "find_shared"
    }

    fn position(&self, _window: &Window, _cx: &App) -> DockPosition {
        self.position
    }

    fn position_is_valid(&self, position: DockPosition) -> bool {
        matches!(
            position,
            DockPosition::Bottom | DockPosition::Left | DockPosition::Right
        )
    }

    fn set_position(&mut self, position: DockPosition, _: &mut Window, cx: &mut Context<Self>) {
        self.position = position;
        cx.notify();
    }

    fn default_size(&self, _window: &Window, _cx: &App) -> Pixels {
        px(220.0)
    }

    fn icon(&self, _window: &Window, _cx: &App) -> Option<IconName> {
        Some(IconName::MagnifyingGlass)
    }

    fn icon_tooltip(&self, _window: &Window, _cx: &App) -> Option<&'static str> {
        Some("Localizar e substituir")
    }

    fn toggle_action(&self) -> Box<dyn Action> {
        Box::new(ToggleFind)
    }

    fn activation_priority(&self) -> u32 {
        2
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boost_regex_find_replace_and_find_in_folder_work() {
        let opts = Options {
            mode: Mode::Regex,
            match_case: true,
            ..Options::default()
        };
        let hits = find_all_in_text("alpha 123 beta 456", r"\d+", &opts).expect("regex");
        assert_eq!(hits, vec![6..9, 15..18]);

        let (replaced, count) =
            replace_all_in_text("a1 b2", r"([a-z])(\d)", "$2$1", &opts).expect("replace");
        assert_eq!(count, 2);
        assert_eq!(replaced, "1a 2b");

        let dir = tempfile::tempdir().expect("dir");
        std::fs::write(dir.path().join("Nota.md"), "linha 1\nBoost 99 aqui\n").expect("note");
        std::fs::create_dir(dir.path().join("Trash")).expect("trash");
        std::fs::write(dir.path().join("Trash/Velha.md"), "Boost 00\n").expect("trashed");
        let found = find_in_folder(dir.path(), r"Boost \d+", &opts).expect("folder");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].rel_path, "Nota.md");
        assert_eq!(found[0].line, 1);
    }
}
