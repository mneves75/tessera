//! Shared Find, Replace, Marks and Find in Files panel (plan R5 / U15, KTD10): powered by
//! `npp_core::search` and `npp_regex` (Boost regex) across both macOS and Linux.

use std::{
    ops::Range,
    path::{Path, PathBuf},
};

use editor::{Editor, EditorEvent, HighlightKey, MultiBufferOffset, scroll::Autoscroll};
use gpui::{
    Action, App, Context, Entity, EventEmitter, FocusHandle, Focusable, Subscription, Task,
    WeakEntity, Window, actions, px,
};
use language::Point;
use npp_core::search::{Direction, Mode, Operation, Options, Searcher};

use crate::text_tools::ReadOnly;
use theme::ActiveTheme as _;
use ui::{Button, ButtonStyle, Color, IconName, Label, LabelSize, h_flex, prelude::*, v_flex};
use workspace::{
    OpenOptions, Workspace,
    dock::{DockPosition, Panel, PanelEvent},
};

actions!(tessera_features, [ToggleFind]);

const MAX_FILE_READ: u64 = 16 * 1024 * 1024;
const MAX_VAULT_HITS: usize = 500;
/// Mark All's editor highlight: a `HighlightsTreeView` slot no linked Zed crate writes, above
/// the ones Tessera's own search features use (0 to 10, 99, and 100 plus a pattern index).
const MARK_ALL_KEY: HighlightKey = HighlightKey::HighlightsTreeView(0x1_0000);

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

/// Replaces every match of `query` with `replacement` in `text`, returning `(new_text, count, stopped)`.
pub fn replace_all_in_text(
    text: &str,
    query: &str,
    replacement: &str,
    options: &Options,
) -> Result<(String, usize, bool), String> {
    if query.is_empty() {
        return Ok((text.to_owned(), 0, false));
    }
    let mut searcher = Searcher::new(text);
    let outcome = searcher
        .replace_all(query, replacement, options, 0..text.len())
        .map_err(|e| format!("Expressão inválida: {e:?}"))?;
    let replaced = searcher.text().to_owned();
    Ok((replaced, outcome.count, outcome.stopped.is_some()))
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
            let rel_path = path
                .strip_prefix(&real_root)
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|_| name_str.into_owned());
            let room = MAX_VAULT_HITS - hits.len();
            for (line, preview) in matching_lines(&text, query, options, room)? {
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

/// The first `limit` lines of `text` holding a match of `query`, as (zero-based line, trimmed
/// preview). Each search starts past the line of the previous match, so a line costs one search
/// however many matches it holds, and the line count walks the text once.
fn matching_lines(
    text: &str,
    query: &str,
    options: &Options,
    limit: usize,
) -> Result<Vec<(usize, String)>, String> {
    let mut found = Vec::new();
    let mut searcher = Searcher::new(text);
    let bytes = text.as_bytes();
    let (mut from, mut line_start, mut line) = (0, 0, 0);
    while found.len() < limit && from <= text.len() {
        let Some(hit) = searcher
            .find(
                query,
                from as isize,
                text.len() as isize,
                options,
                Operation::All,
            )
            .map_err(|e| format!("Expressão inválida: {e:?}"))?
        else {
            break;
        };
        // Lines before the match's: a match never starts before the search start.
        let start = hit.start.max(line_start);
        while let Some(nl) = bytes[line_start..start].iter().position(|&b| b == b'\n') {
            line_start += nl + 1;
            line += 1;
        }
        let line_end = bytes[line_start..]
            .iter()
            .position(|&b| b == b'\n')
            .map_or(text.len(), |nl| line_start + nl);
        let preview = text[line_start..line_end]
            .trim()
            .chars()
            .take(120)
            .collect();
        found.push((line, preview));
        if line_end == text.len() {
            break;
        }
        from = hit.end.max(line_end + 1);
        line_start = line_end + 1;
        line += 1;
    }
    Ok(found)
}

/// The match Find Next (`Down`, from the selection's end) or Find Previous (`Up`, from its start)
/// moves to, wrapping around; the selected match itself only when it is the only one, so a
/// zero-width match never holds the caret.
fn pick_match<'a>(
    hits: &'a [Range<usize>],
    selection: &Range<usize>,
    direction: Direction,
) -> Option<&'a Range<usize>> {
    let other = |r: &&Range<usize>| *r != selection;
    match direction {
        Direction::Down => hits
            .iter()
            .filter(other)
            .find(|r| r.start >= selection.end)
            .or_else(|| hits.iter().find(other))
            .or(hits.first()),
        Direction::Up => hits
            .iter()
            .rev()
            .filter(other)
            .find(|r| r.end <= selection.start)
            .or_else(|| hits.iter().rev().find(other))
            .or(hits.last()),
    }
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
    /// The editor `marks` are painted in, watched with the workspace so an edit, or another
    /// item becoming the active one, clears them.
    marked: Option<(WeakEntity<Editor>, Vec<Subscription>)>,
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
            marked: None,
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

    fn active_editor(&self, cx: &App) -> Option<Entity<Editor>> {
        self.workspace
            .upgrade()
            .and_then(|ws| ws.read(cx).active_item_as::<Editor>(cx))
    }

    pub fn find_next(&mut self, direction: Direction, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.active_editor(cx) else {
            self.status = Some("Abra uma nota para localizar.".to_owned());
            cx.notify();
            return;
        };
        self.find_next_in(&editor, direction, window, cx);
    }

    fn find_next_in(
        &mut self,
        editor: &Entity<Editor>,
        direction: Direction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let query = self.query.read(cx).text(cx);
        let text = editor.read(cx).text(cx);
        let opts = self.options(direction);
        match find_all_in_text(&text, &query, &opts) {
            Ok(hits) if hits.is_empty() => {
                self.status = Some("Nenhuma ocorrência encontrada.".to_owned());
            }
            Ok(hits) => {
                let selection = editor.update(cx, |ed, cx| {
                    let s = ed
                        .selections
                        .newest::<MultiBufferOffset>(&ed.display_snapshot(cx));
                    s.start.0..s.end.0
                });
                if let Some(range) = pick_match(&hits, &selection, direction).cloned() {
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
        let Some(editor) = self.active_editor(cx) else {
            self.status = Some("Abra uma nota para marcar.".to_owned());
            cx.notify();
            return;
        };
        self.mark_all_in(&editor, cx);
    }

    fn mark_all_in(&mut self, editor: &Entity<Editor>, cx: &mut Context<Self>) {
        let query = self.query.read(cx).text(cx);
        let text = editor.read(cx).text(cx);
        match find_all_in_text(&text, &query, &self.options(Direction::Down)) {
            Ok(hits) => {
                self.clear_marks(cx);
                editor.update(cx, |editor, cx| {
                    let snapshot = editor.buffer().read(cx).snapshot(cx);
                    let ranges: Vec<_> = hits
                        .iter()
                        .map(|r| {
                            snapshot.anchor_after(MultiBufferOffset(r.start))
                                ..snapshot.anchor_before(MultiBufferOffset(r.end))
                        })
                        .collect();
                    editor.highlight_background(
                        MARK_ALL_KEY,
                        &ranges,
                        |_, theme| theme.colors().search_match_background,
                        cx,
                    );
                });
                let mut watches = vec![cx.subscribe(editor, |this, _, event: &EditorEvent, cx| {
                    if matches!(event, EditorEvent::BufferEdited) {
                        this.clear_marks(cx);
                        cx.notify();
                    }
                })];
                if let Some(workspace) = self.workspace.upgrade() {
                    watches.push(cx.subscribe(&workspace, |this, _, event, cx| {
                        if !matches!(event, workspace::Event::ActiveItemChanged) {
                            return;
                        }
                        let active = this.active_editor(cx).map(|editor| editor.entity_id());
                        let marked = this.marked.as_ref().map(|(editor, _)| editor.entity_id());
                        if active != marked {
                            this.clear_marks(cx);
                            this.status = None;
                            cx.notify();
                        }
                    }));
                }
                self.marked = Some((editor.downgrade(), watches));
                self.status = Some(format!("{} marca(s) na nota.", hits.len()));
                self.marks = hits;
            }
            Err(err) => self.status = Some(err),
        }
        cx.notify();
    }

    /// Drops the marks and their paint in the editor they were made in.
    fn clear_marks(&mut self, cx: &mut Context<Self>) {
        self.marks.clear();
        if let Some((editor, _watches)) = self.marked.take()
            && let Some(editor) = editor.upgrade()
        {
            editor.update(cx, |editor, cx| {
                editor.clear_background_highlights(MARK_ALL_KEY, cx);
            });
        }
    }

    pub fn replace_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.active_editor(cx) else {
            self.status = Some("Abra uma nota para substituir.".to_owned());
            cx.notify();
            return;
        };
        self.replace_all_in(&editor, window, cx);
    }

    fn replace_all_in(
        &mut self,
        editor: &Entity<Editor>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let query = self.query.read(cx).text(cx);
        let replacement = self.replacement.read(cx).text(cx);
        if editor.read(cx).read_only(cx) {
            self.status = Some(ReadOnly.to_string());
            cx.notify();
            return;
        }
        let text = editor.read(cx).text(cx);
        let options = self.options(Direction::Down);
        match Searcher::new(&text).replace_all(&query, &replacement, &options, 0..text.len()) {
            Ok(outcome) => {
                if !outcome.edits.is_empty() {
                    let edits = outcome.edits.into_iter().map(|(range, with)| {
                        (
                            MultiBufferOffset(range.start)..MultiBufferOffset(range.end),
                            with,
                        )
                    });
                    editor.update(cx, |ed, cx| {
                        ed.transact(window, cx, |ed, _, cx| ed.edit(edits, cx));
                    });
                }
                self.status = Some(if outcome.stopped.is_some() {
                    format!(
                        "{} substituição(ões) (interrompido no limite).",
                        outcome.count
                    )
                } else {
                    format!("{} substituição(ões).", outcome.count)
                });
            }
            Err(err) => self.status = Some(format!("Expressão inválida: {err:?}")),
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
#[allow(
    clippy::single_range_in_vec_init,
    reason = "a one-range slice selects exactly that range"
)]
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

        let (replaced, count, stopped) =
            replace_all_in_text("a1 b2", r"([a-z])(\d)", "$2$1", &opts).expect("replace");
        assert_eq!(count, 2);
        assert!(!stopped);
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

    use crate::test_support::{editor_with, newest, select};
    use editor::{MultiBufferOffset, ToOffset as _};
    use gpui::{TestAppContext, VisualTestContext};

    fn panel(query: &str, mode: Mode, cx: &mut VisualTestContext) -> Entity<FindPanel> {
        let panel = cx.update(|window, cx| {
            cx.new(|cx| FindPanel::new(WeakEntity::new_invalid(), window, cx))
        });
        panel.update_in(cx, |panel, window, cx| {
            panel.set_query(query, window, cx);
            panel.set_mode(mode, cx);
        });
        panel
    }

    fn step(
        panel: &Entity<FindPanel>,
        editor: &Entity<Editor>,
        direction: Direction,
        cx: &mut VisualTestContext,
    ) -> Range<usize> {
        panel.update_in(cx, |panel, window, cx| {
            panel.find_next_in(editor, direction, window, cx)
        });
        newest(editor, cx)
    }

    /// The offsets Mark All painted in `editor` (read by taking them and putting them back).
    fn marked(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> Vec<Range<usize>> {
        editor.update(cx, |editor, cx| {
            let Some((colour, ranges)) = editor.clear_background_highlights(MARK_ALL_KEY, cx)
            else {
                return Vec::new();
            };
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            let offsets = ranges
                .iter()
                .map(|r| {
                    let (start, end): (MultiBufferOffset, MultiBufferOffset) =
                        (r.start.to_offset(&snapshot), r.end.to_offset(&snapshot));
                    start.0..end.0
                })
                .collect();
            editor.highlight_background(MARK_ALL_KEY, &ranges, move |i, t| colour(i, t), cx);
            offsets
        })
    }

    /// Previous goes to the match before the selected one, never the selected one again.
    #[gpui::test]
    fn find_previous_and_next_move_off_the_current_match(cx: &mut TestAppContext) {
        let (editor, cx) = editor_with("uma dois uma tres uma", cx);
        let panel = panel("uma", Mode::Normal, cx);
        select(&editor, &[9..12], cx);
        assert_eq!(step(&panel, &editor, Direction::Up, cx), 0..3);
        assert_eq!(step(&panel, &editor, Direction::Down, cx), 9..12);
        assert_eq!(step(&panel, &editor, Direction::Down, cx), 18..21);
        assert_eq!(step(&panel, &editor, Direction::Down, cx), 0..3);
        assert_eq!(step(&panel, &editor, Direction::Up, cx), 18..21);
    }

    /// A zero-width match is stepped past in both directions.
    #[gpui::test]
    fn find_steps_past_a_zero_width_match(cx: &mut TestAppContext) {
        let (editor, cx) = editor_with("a\nb\nc", cx);
        let panel = panel("^", Mode::Regex, cx);
        select(&editor, &[2..2], cx);
        assert_eq!(step(&panel, &editor, Direction::Down, cx), 4..4);
        assert_eq!(step(&panel, &editor, Direction::Down, cx), 0..0);
        assert_eq!(step(&panel, &editor, Direction::Up, cx), 4..4);
        assert_eq!(step(&panel, &editor, Direction::Up, cx), 2..2);
    }

    /// Mark All paints each match in the note; editing the note clears the marks and paint.
    #[gpui::test]
    fn mark_all_paints_the_note_until_it_changes(cx: &mut TestAppContext) {
        let (editor, cx) = editor_with("a b a", cx);
        let panel = panel("a", Mode::Normal, cx);
        panel.update(cx, |panel, cx| panel.mark_all_in(&editor, cx));
        assert_eq!(panel.read_with(cx, |p, _| p.marks().to_vec()), [0..1, 4..5]);
        assert_eq!(marked(&editor, cx), [0..1, 4..5]);

        // Marking again replaces the paint rather than adding to it.
        panel.update_in(cx, |panel, window, cx| panel.set_query("b", window, cx));
        panel.update(cx, |panel, cx| panel.mark_all_in(&editor, cx));
        assert_eq!(marked(&editor, cx), [2..3]);

        editor.update(cx, |editor, cx| {
            editor.edit([(MultiBufferOffset(0)..MultiBufferOffset(0), "x ")], cx);
        });
        cx.run_until_parked();
        assert!(panel.read_with(cx, |p, _| p.marks().is_empty()));
        assert!(marked(&editor, cx).is_empty());
    }

    /// Mark All's marks and count belong to the note they were made in: once another note is
    /// the active one, they are gone, paint included.
    #[gpui::test]
    async fn mark_all_clears_when_another_note_becomes_active(cx: &mut TestAppContext) {
        // A workspace reads Zed's folders, which Tessera's `paths` keeps under a data folder.
        static DATA: std::sync::Once = std::sync::Once::new();
        DATA.call_once(|| {
            let folder = tempfile::tempdir().expect("data folder").keep();
            paths::set_custom_data_dir(&folder.to_string_lossy());
        });
        cx.update(|cx| {
            let store = settings::SettingsStore::test(cx);
            cx.set_global(store);
            cx.set_global(db::AppDatabase::test_new());
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            editor::init(cx);
        });
        let project = project::Project::test(fs::FakeFs::new(cx.executor()), [], cx).await;
        let (workspace, cx) =
            cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));
        let [first, second] = ["a b a", "a"].map(|text| {
            let editor = cx.update(|window, cx| {
                cx.new(|cx| {
                    let mut editor = Editor::multi_line(window, cx);
                    editor.set_text(text, window, cx);
                    editor
                })
            });
            workspace.update_in(cx, |workspace, window, cx| {
                workspace.add_item_to_active_pane(Box::new(editor.clone()), None, true, window, cx);
            });
            editor
        });
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.activate_item(&first, true, true, window, cx);
        });
        let panel =
            cx.update(|window, cx| cx.new(|cx| FindPanel::new(workspace.downgrade(), window, cx)));
        panel.update_in(cx, |panel, window, cx| panel.set_query("a", window, cx));
        panel.update(cx, |panel, cx| panel.mark_all(cx));
        assert_eq!(panel.read_with(cx, |p, _| p.marks().to_vec()), [0..1, 4..5]);
        assert_eq!(marked(&first, cx), [0..1, 4..5]);

        workspace.update_in(cx, |workspace, window, cx| {
            workspace.activate_item(&second, true, true, window, cx);
        });
        cx.run_until_parked();
        assert!(
            panel.read_with(cx, |p, _| p.marks().is_empty()),
            "the marks went with the note"
        );
        assert!(marked(&first, cx).is_empty(), "and so did their paint");
        assert_eq!(panel.read_with(cx, |p, _| p.status.clone()), None);
    }

    /// Replace All rewrites a writable note in one undo step and refuses a read-only one.
    #[gpui::test]
    fn replace_all_edits_through_the_read_only_guard(cx: &mut TestAppContext) {
        let (editor, cx) = editor_with("a a", cx);
        let panel = panel("a", Mode::Normal, cx);
        panel.update_in(cx, |panel, window, cx| {
            panel
                .replacement
                .update(cx, |e, cx| e.set_text("b", window, cx));
        });

        editor.update(cx, |editor, _| editor.set_read_only(true));
        panel.update_in(cx, |panel, window, cx| {
            panel.replace_all_in(&editor, window, cx)
        });
        assert_eq!(editor.update(cx, |e, cx| e.text(cx)), "a a");
        assert_eq!(
            panel.read_with(cx, |p, _| p.status.clone()).as_deref(),
            Some("A nota é somente leitura: nada foi alterado.")
        );

        editor.update(cx, |editor, _| editor.set_read_only(false));
        panel.update_in(cx, |panel, window, cx| {
            panel.replace_all_in(&editor, window, cx)
        });
        assert_eq!(editor.update(cx, |e, cx| e.text(cx)), "b b");
        editor.update_in(cx, |editor, window, cx| {
            editor.undo(&editor::actions::Undo, window, cx);
        });
        assert_eq!(editor.update(cx, |e, cx| e.text(cx)), "a a");
    }

    /// Dense matches on one long line finish in linear time: one hit per line, found once.
    #[test]
    fn find_in_folder_is_linear_on_one_dense_line() {
        let dir = tempfile::tempdir().expect("dir");
        let mut text = "a".repeat(4 * 1024 * 1024);
        text.push_str("\nsegunda a\n\nquarta a a\n");
        std::fs::write(dir.path().join("Densa.md"), &text).expect("note");
        let root = dir.path().to_path_buf();
        let (send, recv) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let opts = Options::default();
            let _ = send.send(find_in_folder(&root, "a", &opts));
        });
        let found = recv
            .recv_timeout(std::time::Duration::from_secs(30))
            .expect("Find in Vault finishes within 30 s")
            .expect("search");
        assert_eq!(
            found
                .iter()
                .map(|h| (h.line, h.preview.as_str()))
                .collect::<Vec<_>>(),
            [
                (0, "a".repeat(120).as_str()),
                (1, "segunda a"),
                (3, "quarta a a"),
            ]
        );
    }

    /// A zero-width pattern lists each line once.
    #[test]
    fn find_in_folder_lists_each_line_of_a_zero_width_pattern() {
        let dir = tempfile::tempdir().expect("dir");
        std::fs::write(dir.path().join("Nota.md"), "um\ndois\ntrês").expect("note");
        let opts = Options {
            mode: Mode::Regex,
            ..Options::default()
        };
        let found = find_in_folder(dir.path(), "^", &opts).expect("folder");
        assert_eq!(
            found
                .iter()
                .map(|h| (h.line, h.preview.as_str()))
                .collect::<Vec<_>>(),
            [(0, "um"), (1, "dois"), (2, "três")]
        );
    }
}
