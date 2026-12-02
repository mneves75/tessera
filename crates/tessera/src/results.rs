//! The search results panel (SRCH-FINDER-1, M3 ticket 8): Notepad++'s `Finder`, a bottom dock
//! panel with a read-only editor over the text `npp_core::search::finder` writes. Each search's
//! block goes in front of the earlier ones (`beginNewFilesSearch`, `FindReplaceDlg.cpp:6106-6124`).
//! Enter opens the hit under the caret (`FinderProc`, `:5038-5056`); Search > Next and Previous
//! Search Result walk the caret's search (`gotoNextFoundResult`, `:903-1085`).

use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use editor::{Editor, MultiBufferOffset, SelectionEffects, actions::Newline, scroll::Autoscroll};
use gpui::{
    Action as _, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    Subscription, WeakEntity, Window, actions, prelude::*, px,
};
use language::{Buffer, Point, language_settings::SoftWrap};
use npp_core::search::finder::{
    Block, Cursor, FileResult, FileSource, HitLines, Summary, finder_block_with,
};
use npp_core::search::settings::Finder;
use npp_core::search::{Direction, Error, Options};
use ui::{ContextMenu, IconName, IconPosition, prelude::*, v_flex};

use crate::preferences::Preferences;

/// `FinderConfig` as `config.xml` holds it now (`Parameters.cpp:6505-6512`).
pub(crate) fn finder_config(cx: &App) -> Finder {
    match cx.try_global::<Preferences>() {
        Some(preferences) => Finder::read(&preferences.config),
        None => Finder::read(&Default::default()),
    }
}

/// A toggle of the panel's menu writes `FinderConfig` (`wrapLongLinesToggle`, `purgeToggle`,
/// `FindReplaceDlg.cpp:6005-6027`), for the exit write.
fn write_finder_config(change: impl FnOnce(&mut Finder), cx: &mut App) {
    if !cx.has_global::<Preferences>() {
        return;
    }
    let config = &mut cx.global_mut::<Preferences>().config;
    let mut finder = Finder::read(config);
    change(&mut finder);
    finder.write(config);
}

fn soft_wrap(wrapped: bool) -> SoftWrap {
    if wrapped {
        SoftWrap::EditorWidth
    } else {
        SoftWrap::None
    }
}
use workspace::{
    Workspace,
    dock::{DockPosition, Panel, PanelEvent},
    item::Item as _,
};

actions!(
    search_results,
    [
        /// Shows or hides the search results panel.
        ToggleSearchResults
    ]
);

pub(crate) fn register(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    // Once per workspace: a dock refuses two panels with one activation priority.
    if workspace.panel::<ResultsPanel>(cx).is_some() {
        return;
    }
    let weak = cx.entity().downgrade();
    let panel = cx.new(|cx| ResultsPanel::new(weak, window, cx));
    workspace.add_panel(panel, window, cx);
    workspace.register_action(|workspace, _: &ToggleSearchResults, window, cx| {
        workspace.toggle_panel_focus::<ResultsPanel>(window, cx);
    });
    workspace.register_action_renderer(|div, workspace, _, cx| {
        let has_results = workspace
            .panel::<ResultsPanel>(cx)
            .is_some_and(|panel| panel.read(cx).has_results());
        div.when(has_results, |div| {
            div.on_action(cx.listener(
                |workspace, action: &crate::menus::NppOnResults, window, cx| {
                    crate::menus::run(workspace, action.id, window, cx);
                },
            ))
        })
    });
}

/// Whether the command `name` acts on the results panel's search, and so waits for one: Next
/// and Previous Search Result do nothing before the `Finder` exists (`NppCommands.cpp:1671-1690`).
pub(crate) fn needs_results(name: &str) -> bool {
    matches!(
        name,
        "IDM_SEARCH_GOTONEXTFOUND" | "IDM_SEARCH_GOTOPREVFOUND"
    )
}

/// The document a panel line opens: its buffer while it lives, else its path.
#[derive(Clone)]
pub(crate) struct Document {
    buffer: Option<WeakEntity<Buffer>>,
    path: Option<Arc<PathBuf>>,
}

impl Document {
    /// A file that is not open.
    pub(crate) fn at(path: PathBuf) -> Self {
        Document {
            buffer: None,
            path: Some(Arc::new(path)),
        }
    }

    fn at_shared(path: Arc<PathBuf>) -> Self {
        Document {
            buffer: None,
            path: Some(path),
        }
    }
}

/// The document `editor` shows.
pub(crate) fn document_of(editor: &Entity<Editor>, cx: &App) -> Document {
    name_of(editor, cx).1
}

/// The text retained for a searched document: either the full view (for in-memory open editors
/// or synthetic diagnostics) or only the hit-bearing lines (`find_in_files`).
pub(crate) enum FoundText {
    View(String),
    Lines(HitLines),
}

/// One searched document, for the block's text.
pub(crate) struct Searched {
    pub(crate) name: String,
    pub(crate) text: FoundText,
    pub(crate) hits: Vec<Range<usize>>,
    pub(crate) document: Document,
}

type DiagnosticTarget = (Arc<PathBuf>, u32, Option<u32>);

pub(crate) struct ResultsPanel {
    workspace: WeakEntity<Workspace>,
    editor: Entity<Editor>,
    block: Option<Block>,
    /// The document each line of `block` opens, line for line.
    documents: Vec<Option<Document>>,
    /// Exact `(path, line, column)` override for CLI diagnostic / `find --gui` lines (`MAC-CLI-2`).
    diagnostic_targets: Vec<Option<DiagnosticTarget>>,
    position: DockPosition,
    /// "Word wrap long lines" and "Purge for every search", from `FinderConfig` when the panel
    /// was made (`FindReplaceDlg.cpp:3919-3925`) and toggled by its menu.
    pub(crate) wrapped: bool,
    pub(crate) purge: bool,
    _subscriptions: Vec<Subscription>,
}

impl ResultsPanel {
    fn new(workspace: WeakEntity<Workspace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let config = finder_config(cx);
        let panel = cx.entity().downgrade();
        let editor = cx.new(|cx| {
            let mut editor = Editor::multi_line(window, cx);
            editor.set_read_only(true);
            editor.set_soft_wrap_mode(soft_wrap(config.wrapped_lines), cx);
            // The Finder's menu ends with its two configuration items (`:6366-6383`).
            let menu = panel.clone();
            editor.set_custom_context_menu(move |_, _, window, cx| {
                let panel = menu.upgrade()?;
                let (wrapped, purge) = {
                    let panel = panel.read(cx);
                    (panel.wrapped, panel.purge)
                };
                let (wrap, purged) = (panel.clone(), panel);
                Some(ContextMenu::build(window, cx, move |menu, _, _| {
                    menu.toggleable_entry(
                        "Word wrap long lines",
                        wrapped,
                        IconPosition::Start,
                        None,
                        move |window, cx| {
                            wrap.update(cx, |panel, cx| panel.toggle_wrap(window, cx))
                        },
                    )
                    .toggleable_entry(
                        "Purge for every search",
                        purge,
                        IconPosition::Start,
                        None,
                        move |_, cx| purged.update(cx, |panel, cx| panel.toggle_purge(cx)),
                    )
                }))
            });
            editor
        });
        // Enter in the read-only editor is `Newline`, which it ignores; the panel opens the hit.
        let enter = editor.update(cx, |editor, _| {
            editor.register_action(move |_: &Newline, window, cx| {
                if let Some(panel) = panel.upgrade() {
                    panel.update(cx, |panel, cx| panel.enter(window, cx));
                }
            })
        });
        ResultsPanel {
            workspace,
            editor,
            block: None,
            documents: Vec::new(),
            diagnostic_targets: Vec::new(),
            position: DockPosition::Bottom,
            wrapped: config.wrapped_lines,
            purge: config.purge_before_every_search,
            _subscriptions: vec![enter],
        }
    }

    /// Word wrap long lines (`wrapLongLinesToggle`, `:6001-6014`).
    pub(crate) fn toggle_wrap(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.wrapped = !self.wrapped;
        let wrapped = self.wrapped;
        self.editor.update(cx, |editor, cx| {
            editor.set_soft_wrap_mode(soft_wrap(wrapped), cx)
        });
        write_finder_config(|finder| finder.wrapped_lines = wrapped, cx);
        cx.notify();
    }

    /// Purge for every search (`purgeToggle`, `:6016-6027`).
    pub(crate) fn toggle_purge(&mut self, cx: &mut Context<Self>) {
        self.purge = !self.purge;
        let purge = self.purge;
        write_finder_config(|finder| finder.purge_before_every_search = purge, cx);
        cx.notify();
    }

    #[cfg(test)]
    pub(crate) fn soft_wraps(&self, cx: &App) -> bool {
        !matches!(
            self.editor.read(cx).soft_wrap_mode(cx),
            editor::SoftWrap::None
        )
    }

    #[cfg(test)]
    pub(crate) fn text(&self, cx: &App) -> String {
        self.editor.read(cx).text(cx)
    }

    pub(crate) fn has_results(&self) -> bool {
        self.block.is_some()
    }

    pub(crate) fn is_focused(&self, window: &Window, cx: &App) -> bool {
        self.editor.focus_handle(cx).contains_focused(window, cx)
    }

    /// `beginNewFilesSearch` … `finishFilesSearch` (`:6106-6145`): the search's block in front
    /// of the panel's text, the caret at 0.
    pub(crate) fn add_search(
        &mut self,
        summary: &Summary,
        searched: &[Searched],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> usize {
        self.add_search_with_targets(summary, searched, None, window, cx)
    }

    fn add_search_with_targets(
        &mut self,
        summary: &Summary,
        searched: &[Searched],
        hit_targets: Option<&[DiagnosticTarget]>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> usize {
        let files: Vec<FileResult> = searched
            .iter()
            .map(|searched| FileResult {
                name: &searched.name,
                source: match &searched.text {
                    FoundText::View(view) => FileSource::View(view),
                    FoundText::Lines(lines) => FileSource::Lines(lines),
                },
                hits: &searched.hits,
            })
            .collect();
        // `showOnlyOneEntryPerFoundLine`, read at each found line (`:5894`).
        let mut block = finder_block_with(
            summary,
            &files,
            hit_targets.is_none() && finder_config(cx).one_entry_per_line,
        );
        // Purge for every search empties the panel first (`findAllIn`, `:3950-3953`).
        if self.purge {
            self.block = None;
            self.documents.clear();
            self.diagnostic_targets.clear();
        }
        let hits = searched.iter().map(|searched| searched.hits.len()).sum();
        // Each line opens the document of the title above it.
        let mut documents = Vec::with_capacity(block.lines.len());
        let mut targets = Vec::with_capacity(block.lines.len());
        let mut found = searched.iter().filter(|searched| !searched.hits.is_empty());
        let mut target_iter = hit_targets.into_iter().flatten().cloned();
        let mut current = None;
        for line in &block.lines {
            match line.kind {
                npp_core::search::finder::Kind::Search => {
                    current = None;
                    targets.push(None);
                }
                npp_core::search::finder::Kind::File => {
                    current = found.next().map(|searched| searched.document.clone());
                    targets.push(None);
                }
                npp_core::search::finder::Kind::Hit(_) => {
                    targets.push(target_iter.next());
                }
            }
            documents.push(current.clone());
        }
        if let Some(older) = self.block.take() {
            block.append(older);
            documents.append(&mut self.documents);
            targets.append(&mut self.diagnostic_targets);
        }
        let text = block.text.replace("\r\n", "\n");
        self.block = Some(block);
        self.documents = documents;
        self.diagnostic_targets = targets;
        self.editor.update(cx, |editor, cx| {
            editor.set_read_only(false);
            editor.set_text(text, window, cx);
            editor.set_read_only(true);
            editor.change_selections(
                SelectionEffects::scroll(Autoscroll::top()),
                window,
                cx,
                |s| s.select_ranges([MultiBufferOffset(0)..MultiBufferOffset(0)]),
            );
        });
        cx.notify();
        hits
    }

    /// The caret as Scintilla reports it to the Finder: line, byte column, a selection or not.
    fn cursor(&self, cx: &mut Context<Self>) -> Cursor {
        self.editor.update(cx, |editor, cx| {
            let display = editor.display_snapshot(cx);
            let selection = editor.selections.newest::<Point>(&display);
            Cursor {
                line: selection.head().row as usize,
                column: selection.head().column as usize,
                selection: selection.start != selection.end,
            }
        })
    }

    /// Enter (`FinderProc`'s `VK_RETURN`, `:5038-5056`): the hit under the caret is opened and
    /// its segment selected in the panel, which keeps the focus.
    fn enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cursor = self.cursor(cx);
        self.open_at(cursor, window, cx);
    }

    /// The hit at `cursor`, opened.
    fn open_at(&mut self, cursor: Cursor, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self
            .block
            .as_ref()
            .and_then(|block| block.hit_at(cursor.line, cursor.column))
        else {
            return;
        };
        self.open(cursor.line, index, window, cx);
    }

    /// Next and Previous Search Result (`IDM_SEARCH_GOTONEXTFOUND`, `GOTOPREVFOUND`).
    pub(crate) fn go(&mut self, direction: Direction, window: &mut Window, cx: &mut Context<Self>) {
        let cursor = self.cursor(cx);
        let Some((line, index)) = self
            .block
            .as_ref()
            .and_then(|block| block.next_result(cursor, direction))
        else {
            return;
        };
        self.open(line, index, window, cx);
    }

    /// `gotoFoundLine(n)`: opens the document of `line` with its hit `index` selected, and
    /// selects the hit's segment in the panel, cut at the line end.
    fn open(&mut self, line: usize, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(block) = &self.block else {
            return;
        };
        let (Some(marking), Some(Some(document))) =
            (block.lines.get(line), self.documents.get(line))
        else {
            return;
        };
        let (Some(hit), Some(&(first, second))) = (
            marking.hits.get(index).cloned(),
            marking.segments.get(index),
        ) else {
            return;
        };
        let line_len = block.line_len(line);
        let (first, second) = (first.min(line_len), second.min(line_len));
        let row = line as u32;
        self.editor.update(cx, |editor, cx| {
            editor.change_selections(
                SelectionEffects::scroll(Autoscroll::fit()),
                window,
                cx,
                |s| {
                    s.select_ranges([Point::new(row, first as u32)..Point::new(row, second as u32)])
                },
            );
        });
        if let Some(Some((path, target_line, target_col))) = self.diagnostic_targets.get(line) {
            open_diagnostic_hit(
                &self.workspace,
                path.as_ref().clone(),
                *target_line,
                *target_col,
                window,
                cx,
            );
        } else {
            open_hit(&self.workspace, document.clone(), hit, window, cx);
        }
    }
}

/// Opens or activates `path` through the normal bound loader and places the caret at `(line, column)`.
fn open_diagnostic_hit(
    workspace: &WeakEntity<Workspace>,
    path: PathBuf,
    line: u32,
    column: Option<u32>,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(workspace) = workspace.upgrade() else {
        return;
    };
    let open = workspace.update(cx, |workspace, cx| {
        workspace.items_of_type::<Editor>(cx).find(|editor| {
            editor
                .read(cx)
                .buffer()
                .read(cx)
                .as_singleton()
                .and_then(|b| b.read(cx).file()?.as_local().map(|f| f.abs_path(cx)))
                .as_deref()
                == Some(path.as_path())
        })
    });
    if let Some(editor) = open {
        workspace.update(cx, |workspace, cx| {
            workspace.activate_item(&editor, true, false, window, cx);
        });
        editor.update(cx, |editor, cx| {
            crate::cli_server::place_caret(editor, line, column, window, cx);
        });
        return;
    }
    let options = workspace::OpenOptions {
        focus: Some(false),
        ..Default::default()
    };
    let task = workspace.update(cx, |workspace, cx| {
        workspace.open_abs_path(path, options, window, cx)
    });
    window
        .spawn(cx, async move |cx| {
            let Ok(item) = task.await else {
                return;
            };
            cx.update(|window, cx| {
                if let Some(editor) = item.act_as::<Editor>(cx) {
                    editor.update(cx, |editor, cx| {
                        crate::cli_server::place_caret(editor, line, column, window, cx);
                    });
                }
            })
            .ok();
        })
        .detach();
}

/// Shows `document` in its pane, without focusing it, and selects `hit` of its view; a
/// document no longer open is opened from its path.
fn open_hit(
    workspace: &WeakEntity<Workspace>,
    document: Document,
    hit: Range<usize>,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(workspace) = workspace.upgrade() else {
        return;
    };
    let open = workspace.update(cx, |workspace, cx| {
        let buffer = document.buffer.as_ref().and_then(WeakEntity::upgrade);
        workspace.items_of_type::<Editor>(cx).find(|editor| {
            buffer.as_ref().is_some_and(|buffer| {
                editor.read(cx).buffer().read(cx).as_singleton().as_ref() == Some(buffer)
            })
        })
    });
    if let Some(editor) = open {
        workspace.update(cx, |workspace, cx| {
            workspace.activate_item(&editor, true, false, window, cx);
        });
        crate::find::select_view(&editor, hit, window, cx);
        return;
    }
    let Some(path) = document.path else {
        return;
    };
    let options = workspace::OpenOptions {
        focus: Some(false),
        ..Default::default()
    };
    let task = workspace.update(cx, |workspace, cx| {
        workspace.open_abs_path(path.as_ref().clone(), options, window, cx)
    });
    window
        .spawn(cx, async move |cx| {
            let Ok(item) = task.await else {
                return;
            };
            cx.update(|window, cx| {
                if let Some(editor) = item.act_as::<Editor>(cx) {
                    crate::find::select_view(&editor, hit, window, cx);
                }
            })
            .ok();
        })
        .detach();
}

/// The name a title shows: the full path, or the untitled document's name.
fn name_of(editor: &Entity<Editor>, cx: &App) -> (String, Document) {
    let buffer = editor.read(cx).buffer().read(cx).as_singleton();
    let path = buffer.as_ref().and_then(|buffer| {
        buffer
            .read(cx)
            .file()?
            .as_local()
            .map(|file| file.abs_path(cx))
    });
    let name = match &path {
        Some(path) => path.to_string_lossy().into_owned(),
        None => editor.read(cx).tab_content_text(0, cx).to_string(),
    };
    let document = Document {
        buffer: buffer.map(|buffer| buffer.downgrade()),
        path: path.map(Arc::new),
    };
    (name, document)
}

/// Where Find All searches (`findAllIn`'s `InWhat`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InWhat {
    /// `CURRENT_DOC` or, with In selection, `CURR_DOC_SELECTION` (`findInCurrentFile`,
    /// `Notepad_plus.cpp:2502-2550`).
    CurrentDocument,
    /// `ALL_OPEN_DOCS` (`findInOpenedFiles`, `Notepad_plus.cpp:2403-2499`): every open document
    /// once, whole, in tab order.
    OpenDocuments,
}

/// What a Find All did, for the dialog.
pub(crate) struct FindAll {
    pub(crate) hits: usize,
    pub(crate) error: Option<Error>,
}

/// Find All in the workspace of `window` (`findAllIn`, `FindReplaceDlg.cpp:3853-4005`): the
/// block goes to the panel, which is shown, and focused when something was found. None when
/// there is nothing to search.
pub(crate) fn find_all(
    workspace: &Entity<Workspace>,
    in_what: InWhat,
    query: &str,
    options: &Options,
    grouping: &str,
    window: &mut Window,
    cx: &mut App,
) -> Option<FindAll> {
    let editors: Vec<Entity<Editor>> = match in_what {
        InWhat::CurrentDocument => vec![workspace.read(cx).active_item_as::<Editor>(cx)?],
        InWhat::OpenDocuments => {
            let mut seen = Vec::new();
            workspace
                .read(cx)
                .items_of_type::<Editor>(cx)
                .filter(|editor| {
                    let Some(buffer) = editor.read(cx).buffer().read(cx).as_singleton() else {
                        return false;
                    };
                    let id = buffer.entity_id();
                    let new = !seen.contains(&id);
                    seen.push(id);
                    new
                })
                .collect()
        }
    };
    let options = match in_what {
        InWhat::CurrentDocument => options.clone(),
        InWhat::OpenDocuments => Options {
            in_selection: false,
            ..options.clone()
        },
    };
    let mut searched = Vec::new();
    let mut error = None;
    let mut selection = false;
    for editor in &editors {
        let Some(found) = crate::find::find_all(editor, query, &options, window, cx) else {
            continue;
        };
        selection |= found.selection;
        let (name, document) = name_of(editor, cx);
        match found.hits {
            Ok(hits) => searched.push(Searched {
                name,
                text: FoundText::View(found.view),
                hits,
                document,
            }),
            Err(failure) => {
                error = Some(failure);
                break;
            }
        }
    }
    let summary = Summary {
        query,
        options: &options,
        selection,
        line_filter: false,
        searched: editors.len(),
        grouping,
    };
    workspace.read(cx).panel::<ResultsPanel>(cx)?;
    Some(show(workspace, &summary, &searched, error, window, cx))
}

/// Puts a search's block in the panel (`finishFilesSearch`), then shows the panel, focused
/// when something was found (`findAllIn`, `:3990-4002`).
pub(crate) fn show(
    workspace: &Entity<Workspace>,
    summary: &Summary,
    searched: &[Searched],
    error: Option<Error>,
    window: &mut Window,
    cx: &mut App,
) -> FindAll {
    let Some(panel) = workspace.read(cx).panel::<ResultsPanel>(cx) else {
        return FindAll { hits: 0, error };
    };
    let hits = panel.update(cx, |panel, cx| {
        panel.add_search(summary, searched, window, cx)
    });
    workspace.update(cx, |workspace, cx| {
        if hits > 0 {
            workspace.focus_panel::<ResultsPanel>(window, cx);
        } else {
            workspace.open_panel::<ResultsPanel>(window, cx);
        }
    });
    FindAll { hits, error }
}

/// Populates the Search Results panel from CLI diagnostics (`tessera results`, `MAC-CLI-2`) or
/// `tessera find --gui`, rendering diagnostic snippets directly without reading files on the UI
/// thread and navigating to exact `(path, line, column)` when a hit is activated.
pub(crate) fn show_diagnostics(
    workspace: &Entity<Workspace>,
    title: &str,
    hits: &[npp_core::inspect::DiagnosticHit],
    cwd: Option<&std::path::Path>,
    window: &mut Window,
    cx: &mut App,
) -> usize {
    use std::collections::BTreeMap;
    const MAX_PATH_BYTES: usize = 4096;
    const MAX_DIAGNOSTIC_TEXT_BYTES: usize = 4 << 20;
    const MAX_MESSAGE_CHARS: usize = 512;

    let safe_cwd = cwd.filter(|base| base.as_os_str().len() <= MAX_PATH_BYTES);
    let capped_hits = &hits[..hits.len().min(npp_core::inspect::MAX_DIAGNOSTIC_HITS)];
    let mut grouped: BTreeMap<PathBuf, Vec<&npp_core::inspect::DiagnosticHit>> = BTreeMap::new();
    let mut total_path_bytes = 0usize;
    for hit in capped_hits {
        if hit.file.len() > MAX_PATH_BYTES {
            continue;
        }
        let raw = PathBuf::from(&hit.file);
        let resolved = if raw.is_relative()
            && let Some(base) = safe_cwd
        {
            base.join(&raw)
        } else {
            raw
        };
        if resolved.as_os_str().len() > MAX_PATH_BYTES {
            continue;
        }
        if !grouped.contains_key(&resolved) {
            total_path_bytes = total_path_bytes.saturating_add(resolved.as_os_str().len());
            if total_path_bytes > MAX_DIAGNOSTIC_TEXT_BYTES {
                break;
            }
        }
        grouped.entry(resolved).or_default().push(hit);
    }
    let mut searched = Vec::with_capacity(grouped.len());
    let mut targets = Vec::with_capacity(capped_hits.len());
    let mut total_synthetic_bytes = 0usize;
    for (path, file_hits) in grouped {
        if total_synthetic_bytes >= MAX_DIAGNOSTIC_TEXT_BYTES {
            break;
        }
        let shared_path = Arc::new(path);
        let mut synthetic = String::new();
        let mut ranges = Vec::with_capacity(file_hits.len());
        for hit in &file_hits {
            let loc = match hit.column {
                Some(col) => format!("L{}:{col}: ", hit.line),
                None => format!("L{}: ", hit.line),
            };
            let msg: String = hit.message.chars().take(MAX_MESSAGE_CHARS).collect();
            let row_bytes = loc.len() + msg.len() + 1;
            if total_synthetic_bytes.saturating_add(row_bytes) > MAX_DIAGNOSTIC_TEXT_BYTES {
                break;
            }
            let start = synthetic.len();
            synthetic.push_str(&loc);
            synthetic.push_str(&msg);
            let end = synthetic.len();
            synthetic.push('\n');
            total_synthetic_bytes += row_bytes;
            ranges.push(start..end);
            targets.push((shared_path.clone(), hit.line, hit.column));
        }
        if ranges.is_empty() {
            continue;
        }
        searched.push(Searched {
            name: shared_path.to_string_lossy().into_owned(),
            text: FoundText::View(synthetic),
            hits: ranges,
            document: Document::at_shared(shared_path),
        });
    }
    let capped_title: String = title.chars().take(512).collect();
    let options = Options::default();
    let summary = Summary {
        query: &capped_title,
        options: &options,
        selection: false,
        line_filter: false,
        searched: searched.len(),
        grouping: ",",
    };
    let Some(panel) = workspace.read(cx).panel::<ResultsPanel>(cx) else {
        return 0;
    };
    let count = panel.update(cx, |panel, cx| {
        panel.add_search_with_targets(&summary, &searched, Some(&targets), window, cx)
    });
    workspace.update(cx, |workspace, cx| {
        if count > 0 {
            workspace.focus_panel::<ResultsPanel>(window, cx);
        } else {
            workspace.open_panel::<ResultsPanel>(window, cx);
        }
    });
    count
}

impl EventEmitter<PanelEvent> for ResultsPanel {}

impl Focusable for ResultsPanel {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.editor.focus_handle(cx)
    }
}

impl Render for ResultsPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .key_context("SearchResults")
            .size_full()
            .bg(cx.theme().colors().editor_background)
            // A double-click opens the hit under the click (`SCN_DOUBLECLICK`,
            // `FindReplaceDlg.cpp:583-612`, the caret set at the clicked position, `:592-597`):
            // the caret the first click put there, read before the second press makes the
            // editor select a word and move its caret to the word's end.
            .capture_any_mouse_down(cx.listener(
                |panel, event: &gpui::MouseDownEvent, window, cx| {
                    if event.button == gpui::MouseButton::Left && event.click_count == 2 {
                        let cursor = panel.cursor(cx);
                        cx.defer_in(window, move |panel, window, cx| {
                            panel.open_at(cursor, window, cx)
                        });
                    }
                },
            ))
            .child(self.editor.clone())
    }
}

impl Panel for ResultsPanel {
    fn persistent_name() -> &'static str {
        "SearchResults"
    }

    fn panel_key() -> &'static str {
        "SearchResults"
    }

    fn position(&self, _window: &Window, _cx: &App) -> DockPosition {
        self.position
    }

    fn position_is_valid(&self, _position: DockPosition) -> bool {
        true
    }

    fn set_position(
        &mut self,
        position: DockPosition,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.position = position;
        cx.notify();
    }

    fn default_size(&self, _window: &Window, _cx: &App) -> gpui::Pixels {
        px(220.)
    }

    fn icon(&self, _window: &Window, _cx: &App) -> Option<IconName> {
        Some(IconName::MagnifyingGlass)
    }

    fn icon_tooltip(&self, _window: &Window, _cx: &App) -> Option<&'static str> {
        Some("Search results")
    }

    fn toggle_action(&self) -> Box<dyn gpui::Action> {
        ToggleSearchResults.boxed_clone()
    }

    fn activation_priority(&self) -> u32 {
        9
    }
}

#[cfg(test)]
mod tests {
    use editor::{Editor, actions::Newline};
    use gpui::{AppContext as _, Entity, Focusable as _, TestAppContext, WindowHandle};
    use language::Point;
    use workspace::{MultiWorkspace, Workspace};

    use super::ResultsPanel;
    use crate::find::tests::{command, open, select, selection, send};
    use crate::find_window::tests::{config_value, in_find_window, set_config, state, type_query};
    use crate::find_window::{FindAllCurrent, FindAllOpened};

    /// `FinderConfig` (`Parameters.cpp:6505-6512`): a panel starts wrapped and purging as
    /// `config.xml` says; its menu's toggles write the file's copy back; purging keeps only the
    /// newest search; `showOnlyOneEntryPerFoundLine="no"` gives each hit its own entry.
    #[gpui::test]
    async fn finder_config_applies_and_is_written(cx: &mut TestAppContext) {
        let (window, workspace, _editor, _folder) = find_all_of(b"x ab ab\n", "ab", cx).await;
        let results = panel(&workspace, cx);
        assert!(!results.read_with(cx, |panel, cx| panel.soft_wraps(cx)));
        assert_eq!(panel_text(&results, cx).matches("Line 1:").count(), 1);

        set_config(
            r#"<NotepadPlus><GUIConfigs><GUIConfig name="FinderConfig" wrappedLines="yes"
            purgeBeforeEverySearch="yes" showOnlyOneEntryPerFoundLine="no" />
            </GUIConfigs></NotepadPlus>"#,
            cx,
        );
        let fresh = window
            .update(cx, |_, window, cx| {
                let weak = workspace.downgrade();
                cx.new(|cx| ResultsPanel::new(weak, window, cx))
            })
            .expect("window");
        fresh.read_with(cx, |panel, cx| {
            assert!(panel.wrapped && panel.purge && panel.soft_wraps(cx));
        });

        send(window, command("IDM_SEARCH_FIND"), cx);
        type_query("ab", cx);
        in_find_window(FindAllCurrent, cx);
        assert_eq!(
            panel_text(&results, cx).matches("Line 1:").count(),
            3,
            "the old entry and two new ones, one per hit"
        );
        window
            .update(cx, |_, window, cx| {
                results.update(cx, |panel, cx| {
                    panel.toggle_wrap(window, cx);
                    panel.toggle_purge(cx);
                })
            })
            .expect("window");
        assert!(results.read_with(cx, |panel, cx| panel.soft_wraps(cx)));
        send(window, command("IDM_SEARCH_FIND"), cx);
        type_query("ab", cx);
        in_find_window(FindAllCurrent, cx);
        assert_eq!(
            panel_text(&results, cx).matches("Search \"ab\"").count(),
            1,
            "purged before the search"
        );
        window
            .update(cx, |_, window, cx| {
                results.update(cx, |panel, cx| {
                    panel.toggle_wrap(window, cx);
                    panel.toggle_purge(cx);
                })
            })
            .expect("window");
        assert_eq!(config_value("FinderConfig", "wrappedLines", cx), "no");
        assert_eq!(
            config_value("FinderConfig", "purgeBeforeEverySearch", cx),
            "no"
        );
    }

    fn panel(workspace: &Entity<Workspace>, cx: &mut TestAppContext) -> Entity<ResultsPanel> {
        workspace
            .read_with(cx, |workspace, cx| workspace.panel::<ResultsPanel>(cx))
            .expect("the results panel is registered")
    }

    fn panel_text(panel: &Entity<ResultsPanel>, cx: &mut TestAppContext) -> String {
        panel.update(cx, |panel, cx| panel.editor.read(cx).text(cx))
    }

    fn panel_selection(panel: &Entity<ResultsPanel>, cx: &mut TestAppContext) -> (Point, Point) {
        panel.update(cx, |panel, cx| {
            panel.editor.update(cx, |editor, cx| {
                let display = editor.display_snapshot(cx);
                let selection = editor.selections.newest::<Point>(&display);
                (selection.start, selection.end)
            })
        })
    }

    async fn find_all_of(
        bytes: &[u8],
        query: &str,
        cx: &mut TestAppContext,
    ) -> (
        WindowHandle<MultiWorkspace>,
        Entity<Workspace>,
        Entity<Editor>,
        tempfile::TempDir,
    ) {
        let (window, workspace, editor, folder) = open(bytes, cx).await;
        send(window, command("IDM_SEARCH_FIND"), cx);
        type_query(query, cx);
        in_find_window(FindAllCurrent, cx);
        (window, workspace, editor, folder)
    }

    /// Find All in Current Document writes `Finder`'s block (SRCH-FINDER-1) into the panel: the
    /// header with its counts, the full path's title, one entry per found line; with a hit the
    /// dialog hides and the panel has the focus. A second search goes in front of the first.
    #[gpui::test]
    async fn finder_text_matches_format(cx: &mut TestAppContext) {
        let (window, workspace, _editor, folder) =
            find_all_of(b"ab\r\nx ab ab\r\n", "ab", cx).await;
        let path = folder
            .path()
            .canonicalize()
            .expect("canonical")
            .join("a.txt");
        let panel = panel(&workspace, cx);
        let first = format!(
            "Search \"ab\" (3 hits in 1 file of 1 searched) [Normal]\n  {} (3 hits)\n\
             \tLine 1: ab\n\tLine 2: x ab ab\n",
            path.display()
        );
        assert_eq!(panel_text(&panel, cx), first);
        let state = state(cx);
        assert!(
            cx.read(|cx| state
                .read(cx)
                .window
                .is_none_or(|w| !cx.windows().contains(&w.into()))),
            "the dialog hides after a hit"
        );
        let focused = window
            .update(cx, |_, window, cx| panel.read(cx).is_focused(window, cx))
            .expect("window");
        assert!(focused, "the panel has the focus");
        send(window, command("IDM_SEARCH_FIND"), cx);
        type_query("zz", cx);
        in_find_window(FindAllCurrent, cx);
        assert_eq!(
            panel_text(&panel, cx),
            format!("Search \"zz\" (0 hits in 0 files of 1 searched) [Normal]\n{first}")
        );
    }

    /// Find All in All Opened Documents searches each open document once, whole, and titles
    /// only the documents with a hit (`findInOpenedFiles`, `Notepad_plus.cpp:2403-2499`).
    #[gpui::test]
    async fn find_all_in_open_documents_counts_each_document(cx: &mut TestAppContext) {
        let (window, workspace, _editor, folder) = open(b"ab\n", cx).await;
        let folder_path = folder.path().canonicalize().expect("canonical");
        std::fs::write(folder_path.join("b.txt"), b"x\nab ab\n").expect("write");
        std::fs::write(folder_path.join("c.txt"), b"none\n").expect("write");
        for name in ["b.txt", "c.txt"] {
            let task = window
                .update(cx, |_, window, cx| {
                    workspace.update(cx, |workspace, cx| {
                        workspace.open_abs_path(
                            folder_path.join(name),
                            Default::default(),
                            window,
                            cx,
                        )
                    })
                })
                .expect("window");
            for _ in 0..400 {
                cx.run_until_parked();
                if task.is_ready() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            task.await.expect("opened");
        }
        send(window, command("IDM_SEARCH_FIND"), cx);
        type_query("ab", cx);
        in_find_window(FindAllOpened, cx);
        let text = panel_text(&panel(&workspace, cx), cx);
        assert!(
            text.starts_with("Search \"ab\" (3 hits in 2 files of 3 searched) [Normal]\n"),
            "{text}"
        );
        assert!(text.contains("b.txt (2 hits)\n\tLine 2: ab ab\n"), "{text}");
        assert!(!text.contains("c.txt"), "{text}");
    }

    /// Enter on a found line opens the hit under the caret in the document, selected in its LF
    /// text, and selects the hit's segment in the panel (`FinderProc`, `:5038-5056`).
    #[gpui::test]
    async fn enter_opens_hit(cx: &mut TestAppContext) {
        let (window, workspace, editor, _folder) =
            find_all_of(b"ab\r\nx ab ab\r\n", "ab", cx).await;
        select(window, &editor, 0..0, cx);
        let panel = panel(&workspace, cx);
        // "\tLine 2: x ab ab": the second "ab" is the segment 14..16; view 9..11, LF 8..10.
        window
            .update(cx, |_, window, cx| {
                panel.update(cx, |panel, cx| {
                    let field = panel.editor.clone();
                    window.focus(&field.focus_handle(cx), cx);
                    field.update(cx, |field, cx| {
                        field.change_selections(Default::default(), window, cx, |s| {
                            s.select_ranges([Point::new(3, 15)..Point::new(3, 15)])
                        })
                    });
                })
            })
            .expect("window");
        window
            .update(cx, |_, window, cx| {
                window.dispatch_action(Box::new(Newline), cx)
            })
            .expect("window");
        cx.run_until_parked();
        assert_eq!(selection(&editor, cx), 8..10);
        assert_eq!(
            panel_selection(&panel, cx),
            (Point::new(3, 14), Point::new(3, 16))
        );
        assert!(!text_changed(&panel, cx), "the panel stays read-only");
    }

    /// Reviewer test: with MaintainIndent="2", Enter in the read-only panel still opens the hit.
    #[gpui::test]
    async fn enter_opens_hit_in_advanced_indent(cx: &mut TestAppContext) {
        let (window, workspace, editor, _folder) =
            find_all_of(b"ab\r\nx ab ab\r\n", "ab", cx).await;
        cx.update(|cx| {
            assert!(cx.global_mut::<crate::preferences::Preferences>().change(
                "MaintainIndent",
                None,
                "2"
            ));
            crate::preferences::apply(cx);
        });
        select(window, &editor, 0..0, cx);
        let panel = panel(&workspace, cx);
        window
            .update(cx, |_, window, cx| {
                panel.update(cx, |panel, cx| {
                    let field = panel.editor.clone();
                    window.focus(&field.focus_handle(cx), cx);
                    field.update(cx, |field, cx| {
                        field.change_selections(Default::default(), window, cx, |s| {
                            s.select_ranges([Point::new(3, 15)..Point::new(3, 15)])
                        })
                    });
                })
            })
            .expect("window");
        window
            .update(cx, |_, window, cx| {
                window.dispatch_action(Box::new(Newline), cx)
            })
            .expect("window");
        cx.run_until_parked();
        assert_eq!(selection(&editor, cx), 8..10);
    }

    /// A double-click on a found line opens its hit (`Finder::notify`'s `SCN_DOUBLECLICK`,
    /// `FindReplaceDlg.cpp:583-612`, `gotoFoundLine`): past the line's end, the last hit, whose
    /// segment ends there.
    #[gpui::test]
    async fn double_click_opens_hit(cx: &mut TestAppContext) {
        use gpui::{Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, point, px};
        let (window, workspace, editor, _folder) =
            find_all_of(b"ab\r\nx ab ab\r\n", "ab", cx).await;
        select(window, &editor, 0..0, cx);
        let panel = panel(&workspace, cx);
        let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        let bounds = visual
            .read(|cx| panel.read(cx).editor.read(cx).last_bounds().copied())
            .expect("the panel is drawn");
        let caret = |visual: &mut gpui::VisualTestContext| {
            panel.update(visual, |panel, cx| {
                panel.editor.update(cx, |editor, cx| {
                    let display = editor.display_snapshot(cx);
                    editor.selections.newest::<Point>(&display).head()
                })
            })
        };
        // Find a point on "\tLine 2: x ab ab" (row 3), past its end, by clicking down the panel.
        let mut at = None;
        for dy in (0..400).step_by(3) {
            let position = bounds.origin + point(bounds.size.width / 2., px(dy as f32));
            visual.simulate_click(position, Modifiers::none());
            match caret(&mut visual).row {
                3 => {
                    at = Some(position);
                    break;
                }
                row if row > 3 => break,
                _ => {}
            }
        }
        let position = at.expect("a point on the found line");
        select(window, &editor, 0..0, cx);
        let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
        visual.simulate_event(MouseDownEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers::none(),
            click_count: 2,
            first_mouse: false,
        });
        visual.simulate_event(MouseUpEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers::none(),
            click_count: 2,
        });
        visual.run_until_parked();
        assert_eq!(selection(&editor, cx), 8..10, "the hit at the line's end");
        assert_eq!(
            panel_selection(&panel, cx),
            (Point::new(3, 14), Point::new(3, 16))
        );
    }

    /// A double-click opens the hit under the click, not the one at the end of the word the
    /// editor selects (`SCN_DOUBLECLICK` puts the caret at the clicked position first,
    /// `FindReplaceDlg.cpp:592-597`): on "foofooZ", the second "foo".
    #[gpui::test]
    async fn double_click_opens_the_hit_under_the_click(cx: &mut TestAppContext) {
        use gpui::{Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, point, px};
        let (window, workspace, editor, _folder) = find_all_of(b"foofooZ\n", "foo", cx).await;
        select(window, &editor, 0..0, cx);
        let panel = panel(&workspace, cx);
        let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        let bounds = visual
            .read(|cx| panel.read(cx).editor.read(cx).last_bounds().copied())
            .expect("the panel is drawn");
        let caret = |visual: &mut gpui::VisualTestContext| {
            panel.update(visual, |panel, cx| {
                panel.editor.update(cx, |editor, cx| {
                    let display = editor.display_snapshot(cx);
                    editor.selections.newest::<Point>(&display).head()
                })
            })
        };
        // A point on "\tLine 1: foofooZ" (row 2), found by clicking down the panel.
        let mut at = None;
        for dy in (0..300).step_by(3) {
            let position = bounds.origin + point(px(2.), px(dy as f32));
            visual.simulate_click(position, Modifiers::none());
            match caret(&mut visual).row {
                2 => {
                    at = Some(position);
                    break;
                }
                row if row > 2 => break,
                _ => {}
            }
        }
        let position = at.expect("a point on the found line");
        select(window, &editor, 0..0, cx);
        // The double-click's first click put the caret inside the second "foo" (columns 12..15);
        // the second press, where the editor then selects a word, opens the hit there.
        window
            .update(cx, |_, window, cx| {
                panel.update(cx, |panel, cx| {
                    panel.editor.update(cx, |field, cx| {
                        field.change_selections(Default::default(), window, cx, |s| {
                            s.select_ranges([Point::new(2, 13)..Point::new(2, 13)])
                        })
                    });
                })
            })
            .expect("window");
        let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
        visual.simulate_event(MouseDownEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers::none(),
            click_count: 2,
            first_mouse: false,
        });
        visual.simulate_event(MouseUpEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers::none(),
            click_count: 2,
        });
        visual.run_until_parked();
        assert_eq!(selection(&editor, cx), 3..6, "the second foo");
        assert_eq!(
            panel_selection(&panel, cx),
            (Point::new(2, 12), Point::new(2, 15))
        );
    }

    /// The menu item Search > `label`'s action.
    fn menu_action(label: &str) -> Box<dyn gpui::Action> {
        fn find(items: &[gpui::MenuItem], label: &str) -> Option<Box<dyn gpui::Action>> {
            items.iter().find_map(|item| match item {
                gpui::MenuItem::Action { name, action, .. } if name.as_ref() == label => {
                    Some(action.boxed_clone())
                }
                gpui::MenuItem::Submenu(menu) => find(&menu.items, label),
                _ => None,
            })
        }
        crate::menus::app_menus(&crate::menus::MenuState::default(), None)
            .iter()
            .find_map(|menu| find(&menu.items, label))
            .unwrap_or_else(|| panic!("{label} is a menu item"))
    }

    /// Next and Previous Search Result are disabled until a search has filled the panel
    /// (`Finder` not yet created: `NppCommands.cpp:1671-1690` does nothing).
    #[gpui::test]
    async fn search_result_commands_wait_for_a_search(cx: &mut TestAppContext) {
        let available = |window: WindowHandle<MultiWorkspace>, cx: &mut TestAppContext| {
            let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
            visual.update(|window, _| window.refresh());
            visual.run_until_parked();
            ["Next Search Result", "Previous Search Result"].map(|label| {
                let action = menu_action(label);
                visual.update(|window, cx| window.is_action_available(action.as_ref(), cx))
            })
        };
        // The same items while the floating Find window is key (`Notepad_plus.cpp:700-701`).
        let in_find = |cx: &mut TestAppContext| {
            let find = crate::find_window::tests::find_window(cx);
            let mut visual = gpui::VisualTestContext::from_window(find.into(), cx);
            visual.update(|window, _| window.refresh());
            visual.run_until_parked();
            ["Next Search Result", "Previous Search Result"].map(|label| {
                let action = menu_action(label);
                visual.update(|window, cx| window.is_action_available(action.as_ref(), cx))
            })
        };
        let (window, _, _, _folder) = open(b"ab\n", cx).await;
        assert_eq!(available(window, cx), [false, false], "before a search");
        send(window, command("IDM_SEARCH_FIND"), cx);
        assert_eq!(
            in_find(cx),
            [false, false],
            "the Find window, before a search"
        );
        type_query("ab", cx);
        in_find_window(FindAllCurrent, cx);
        assert_eq!(available(window, cx), [true, true], "after one");
        // Find All closed the Find window; it opens again.
        send(window, command("IDM_SEARCH_FIND"), cx);
        assert_eq!(in_find(cx), [true, true], "the Find window, after one");
    }

    fn text_changed(panel: &Entity<ResultsPanel>, cx: &mut TestAppContext) -> bool {
        panel_text(panel, cx).lines().nth(3) != Some("\tLine 2: x ab ab")
    }

    /// Search > Next and Previous Search Result open the hits one by one from the panel's
    /// caret, and Search Results Window toggles the focus between the panel and the document.
    #[gpui::test]
    async fn next_and_previous_search_result(cx: &mut TestAppContext) {
        let (window, workspace, editor, _folder) =
            find_all_of(b"ab\r\nx ab ab\r\n", "ab", cx).await;
        send(window, command("IDM_SEARCH_GOTONEXTFOUND"), cx);
        assert_eq!(selection(&editor, cx), 0..2);
        send(window, command("IDM_SEARCH_GOTONEXTFOUND"), cx);
        assert_eq!(selection(&editor, cx), 5..7);
        send(window, command("IDM_SEARCH_GOTONEXTFOUND"), cx);
        assert_eq!(selection(&editor, cx), 8..10);
        send(window, command("IDM_SEARCH_GOTONEXTFOUND"), cx);
        assert_eq!(selection(&editor, cx), 0..2, "wraps inside the search");
        send(window, command("IDM_SEARCH_GOTOPREVFOUND"), cx);
        assert_eq!(selection(&editor, cx), 8..10);
        let panel = panel(&workspace, cx);
        let focused = |cx: &mut TestAppContext| {
            window
                .update(cx, |_, window, cx| panel.read(cx).is_focused(window, cx))
                .expect("window")
        };
        assert!(focused(cx));
        send(window, command("IDM_FOCUS_ON_FOUND_RESULTS"), cx);
        assert!(!focused(cx), "back to the document");
        send(window, command("IDM_FOCUS_ON_FOUND_RESULTS"), cx);
        assert!(focused(cx));
    }

    /// Next and Previous Search Result go through the funnel (CMD-FUNNEL-1) from their keys, F4
    /// and Shift+F4, and a macro being recorded keeps no step for them, as in Notepad++: neither
    /// is in `Notepad_plus::command`'s list of recorded commands (`NppCommands.cpp:4417-4612`),
    /// and `gotoNextFoundResult` moves the selection with `SCI_SETSEL` (`FindReplaceDlg.cpp:
    /// 959`), which Scintilla does not record.
    #[gpui::test]
    async fn search_result_keys_run_through_the_funnel_unrecorded(cx: &mut TestAppContext) {
        let (window, _workspace, editor, _folder) =
            find_all_of(b"ab\r\nx ab ab\r\n", "ab", cx).await;
        cx.update(|cx| {
            crate::keymap::load(cx);
        });
        send(window, command("IDM_MACRO_STARTRECORDINGMACRO"), cx);
        cx.simulate_keystrokes(window.into(), "f4");
        cx.run_until_parked();
        assert_eq!(selection(&editor, cx), 0..2, "F4 is Next Search Result");
        cx.simulate_keystrokes(window.into(), "f4 shift-f4");
        cx.run_until_parked();
        assert_eq!(selection(&editor, cx), 0..2, "Shift+F4 is Previous");
        send(window, command("IDM_MACRO_STOPRECORDINGMACRO"), cx);
        assert!(
            cx.read(crate::commands::recorded_steps).is_empty(),
            "no step recorded"
        );
    }
}
