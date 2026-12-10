//! MiaoYan-parity Markdown preview item and image zoom modal (plan U16).

use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};

use editor::{Bias, DisplayPoint, Editor, EditorEvent, display_map::DisplayRow};
use gpui::{
    AnyElement, App, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    FontStyle, FontWeight, HighlightStyle, InteractiveText, ObjectFit, ScrollEvent, ScrollHandle,
    SharedString, StrikethroughStyle, StyledImage as _, StyledText, Subscription, Task,
    UnderlineStyle, WeakEntity, Window, px,
};
use notes_core::{Index, Vault};
use ui::{Checkbox, prelude::*};
use workspace::{
    Item, ModalView, OpenOptions, SplitDirection, Workspace, WorkspaceId, item::ItemEvent,
};

use crate::preview::{
    math::MathRenderer,
    parse::{
        AlertKind, BacklinkEntry, Block, Inline, PreviewDoc, find_backlinks, load_vault_image,
        parse_markdown, rasterize_math_png, resolve_markdown_link_path, resolve_wikilink_path,
        toggle_task_at,
    },
};

const RASTER_SCALE: f32 = 2.0;

/// Shared MathJax QuickJS engine for every preview tab in the process.
pub fn shared_math_renderer() -> MathRenderer {
    static RENDERER: OnceLock<MathRenderer> = OnceLock::new();
    RENDERER.get_or_init(MathRenderer::start).clone()
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct MathCacheKey {
    tex: String,
    display: bool,
    rgb: [u8; 3],
}

enum MathState {
    Pending(u64),
    Ready {
        image: Arc<gpui::Image>,
        width_px: f32,
        height_px: f32,
    },
    Failed,
}

enum ImageState {
    Pending,
    Ready(Arc<gpui::Image>),
    Unavailable,
}

/// Explicit index reload state (`docs/formal/preview-sync/`).
enum IndexSync {
    Idle,
    Loading { generation: u64, _task: Task<()> },
}

/// Explicit preview link resolution state (`docs/formal/preview-sync/`).
enum NavSync {
    Idle,
    Resolving { generation: u64, _task: Task<()> },
}

#[derive(Clone)]
enum InlineTarget {
    Url(String),
    WikiLink(String),
    Footnote,
}

struct TextSegment {
    text: String,
    highlights: Vec<(Range<usize>, HighlightStyle)>,
    clicks: Vec<(Range<usize>, InlineTarget)>,
}

/// Modal overlay displaying a local vault image at zoomed scale, dismissed by Esc or "Fechar".
pub struct ImageZoomModal {
    image: Arc<gpui::Image>,
    alt: String,
    focus: FocusHandle,
}

impl EventEmitter<DismissEvent> for ImageZoomModal {}

impl Focusable for ImageZoomModal {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ModalView for ImageZoomModal {}

impl ImageZoomModal {
    pub fn new(image: Arc<gpui::Image>, alt: String, cx: &mut Context<Self>) -> Self {
        Self {
            image,
            alt,
            focus: cx.focus_handle(),
        }
    }
}

impl Render for ImageZoomModal {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors();
        let title = if self.alt.trim().is_empty() {
            "Imagem".to_owned()
        } else {
            self.alt.clone()
        };
        v_flex()
            .id("imagem-ampliada-modal")
            .track_focus(&self.focus)
            .on_action(cx.listener(|_, _: &menu::Cancel, _, cx| cx.emit(DismissEvent)))
            .w(px(760.0))
            .max_w(px(920.0))
            .p_4()
            .gap_3()
            .bg(colors.elevated_surface_background)
            .border_1()
            .border_color(colors.border)
            .rounded_md()
            .child(
                h_flex()
                    .justify_between()
                    .gap_2()
                    .child(Label::new(title).size(LabelSize::Large).truncate())
                    .child(
                        Button::new("fechar-imagem", "Fechar")
                            .style(ButtonStyle::Subtle)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .justify_center()
                    .items_center()
                    .p_2()
                    .bg(colors.editor_background)
                    .border_1()
                    .border_color(colors.border_variant)
                    .rounded_sm()
                    .child(
                        gpui::img(self.image.clone())
                            .max_w(px(860.0))
                            .max_h(px(600.0))
                            .object_fit(ObjectFit::Contain),
                    ),
            )
    }
}

/// What a rendered task checkbox was drawn from: its marker's offset and state, and the buffer
/// revision they were read in.
#[derive(Clone)]
pub struct TaskClick {
    byte_offset: usize,
    checked: bool,
    shown: Option<Arc<text::BufferSnapshot>>,
}

/// Live Markdown preview bound to an open `Editor` tab, implementing `workspace::Item` so it
/// opens in a split pane alongside the editor.
pub struct NotePreviewView {
    workspace: WeakEntity<Workspace>,
    editor: WeakEntity<Editor>,
    vault: Option<PathBuf>,
    note_path: Option<PathBuf>,
    note_rel_path: Option<String>,
    math: MathRenderer,
    doc: PreviewDoc,
    /// Buffer revision `doc` was parsed from, captured by each checkbox drawn from it.
    doc_snapshot: Option<Arc<text::BufferSnapshot>>,
    toc_open: bool,
    index: Option<Arc<Index>>,
    backlinks: Vec<BacklinkEntry>,
    next_index_gen: u64,
    index_sync: IndexSync,
    next_nav_gen: u64,
    nav_sync: NavSync,
    math_batch_id: u64,
    math_cache: HashMap<MathCacheKey, MathState>,
    image_cache: HashMap<String, ImageState>,
    scroll: ScrollHandle,
    block_lines: Vec<usize>,
    footnotes_block_index: Option<usize>,
    last_synced_block: Option<usize>,
    suppress_editor_scroll_sync: bool,
    preview_scroll_sync_scheduled: bool,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ItemEvent> for NotePreviewView {}

impl Focusable for NotePreviewView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Item for NotePreviewView {
    type Event = ItemEvent;

    fn to_item_events(event: &Self::Event, f: &mut dyn FnMut(ItemEvent)) {
        f(*event);
    }

    fn tab_content_text(&self, _detail: usize, _cx: &App) -> SharedString {
        let title = self
            .note_path
            .as_deref()
            .and_then(|p| p.file_stem())
            .map(|s| s.to_string_lossy().into_owned());
        match title {
            Some(name) if !name.is_empty() => format!("Prévia · {name}").into(),
            _ => "Prévia".into(),
        }
    }

    fn telemetry_event_text(&self) -> Option<&'static str> {
        None
    }

    fn can_split(&self) -> bool {
        true
    }

    fn clone_on_split(
        &self,
        _workspace_id: Option<WorkspaceId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<Option<Entity<Self>>> {
        let entity = cx.new(|cx| {
            Self::new_with_math(
                self.workspace.clone(),
                self.editor.clone(),
                self.vault.clone(),
                self.note_path.clone(),
                self.math.clone(),
                window,
                cx,
            )
        });
        Task::ready(Some(entity))
    }
}

impl NotePreviewView {
    pub fn new(
        workspace: WeakEntity<Workspace>,
        editor: WeakEntity<Editor>,
        vault: Option<PathBuf>,
        note_path: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::new_with_math(
            workspace,
            editor,
            vault,
            note_path,
            shared_math_renderer(),
            window,
            cx,
        )
    }

    pub fn new_with_math(
        workspace: WeakEntity<Workspace>,
        editor: WeakEntity<Editor>,
        vault: Option<PathBuf>,
        note_path: Option<PathBuf>,
        math: MathRenderer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (doc, doc_snapshot) = editor
            .upgrade()
            .map(|ed| parse_editor(&ed, cx))
            .unwrap_or_else(|| (parse_markdown(""), None));
        let note_rel_path = compute_rel_path(vault.as_deref(), note_path.as_deref());

        let mut subscriptions = Vec::new();
        if let Some(editor_entity) = editor.upgrade() {
            let sub = cx.subscribe_in(
                &editor_entity,
                window,
                |this, editor_entity, event: &EditorEvent, window, cx| match event {
                    EditorEvent::BufferEdited => {
                        (this.doc, this.doc_snapshot) = parse_editor(editor_entity, cx);
                        cx.notify();
                    }
                    EditorEvent::Saved => {
                        this.reload_index(cx);
                    }
                    EditorEvent::ScrollPositionChanged { local: true, .. } => {
                        if this.suppress_editor_scroll_sync {
                            this.suppress_editor_scroll_sync = false;
                            return;
                        }
                        let line = editor_entity.update(cx, |ed, cx| {
                            let pos = ed.scroll_position(cx);
                            let display_row = DisplayRow(pos.y.max(0.0) as u32);
                            let snapshot = ed.display_snapshot(cx);
                            let point = snapshot.display_point_to_point(
                                DisplayPoint::new(display_row, 0),
                                Bias::Left,
                            );
                            point.row as usize
                        });
                        this.sync_from_editor_line(line);
                        let _ = window;
                        cx.notify();
                    }
                    _ => {}
                },
            );
            subscriptions.push(sub);
        }

        let focus = cx.focus_handle();
        subscriptions.push(cx.on_focus_in(&focus, window, |this, _, cx| {
            this.reload_index(cx);
        }));

        let mut view = Self {
            workspace,
            editor,
            vault,
            note_path,
            note_rel_path,
            math,
            doc,
            doc_snapshot,
            toc_open: false,
            index: None,
            backlinks: Vec::new(),
            next_index_gen: 0,
            index_sync: IndexSync::Idle,
            next_nav_gen: 0,
            nav_sync: NavSync::Idle,
            math_batch_id: 0,
            math_cache: HashMap::new(),
            image_cache: HashMap::new(),
            scroll: ScrollHandle::new(),
            block_lines: Vec::new(),
            footnotes_block_index: None,
            last_synced_block: None,
            suppress_editor_scroll_sync: false,
            preview_scroll_sync_scheduled: false,
            focus,
            _subscriptions: subscriptions,
        };
        view.reload_index(cx);
        view
    }

    /// Opens a split preview pane to the right of the active pane for `editor`.
    pub fn open_for_editor(
        workspace: &mut Workspace,
        editor: Entity<Editor>,
        vault: Option<PathBuf>,
        note_path: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> Entity<Self> {
        let weak_ws = cx.entity().downgrade();
        let weak_ed = editor.downgrade();
        let view = cx.new(|cx| Self::new(weak_ws, weak_ed, vault, note_path, window, cx));
        workspace.split_item(SplitDirection::Right, Box::new(view.clone()), window, cx);
        view
    }

    pub fn toggle_toc(&mut self, cx: &mut Context<Self>) {
        self.toc_open = !self.toc_open;
        cx.notify();
    }

    pub fn is_for_editor(&self, editor_id: gpui::EntityId) -> bool {
        self.editor.entity_id() == editor_id
    }

    pub fn bound_editor(&self) -> Option<Entity<Editor>> {
        self.editor.upgrade()
    }

    #[cfg(test)]
    pub fn synced_block_index(&self) -> Option<usize> {
        self.last_synced_block
    }

    /// What a checkbox drawn now for the task whose `[` sits at `byte_offset` captures.
    pub fn task_click(&self, byte_offset: usize, checked: bool) -> TaskClick {
        TaskClick {
            byte_offset,
            checked,
            shown: self.doc_snapshot.clone(),
        }
    }

    /// Flips the checkbox `click` was drawn for. A click drawn from another buffer or an older
    /// revision only refreshes the preview; a read-only editor is left alone.
    pub fn toggle_task(&mut self, click: &TaskClick, cx: &mut Context<Self>) {
        let (byte_offset, checked) = (click.byte_offset, click.checked);
        let Some(editor) = self.editor.upgrade() else {
            return;
        };
        if editor.read(cx).read_only(cx) {
            return;
        }
        let Some(buffer) = editor.read(cx).buffer().read(cx).as_singleton() else {
            return;
        };
        let drawn_from_current = click.shown.as_ref().is_some_and(|shown| {
            let current = buffer.read(cx);
            shown.remote_id() == current.remote_id() && *shown.version() == current.version()
        });
        if !drawn_from_current {
            (self.doc, self.doc_snapshot) = parse_editor(&editor, cx);
            cx.notify();
            return;
        }
        let text = buffer.read(cx).text();
        let Some(updated) = toggle_task_at(&text, byte_offset, checked) else {
            return;
        };
        // The marker keeps its three bytes, so only `[ ]`/`[x]` itself is replaced.
        let marker = byte_offset..byte_offset + 3;
        let replacement = updated[marker.clone()].to_string();
        buffer.update(cx, |buffer, cx| {
            buffer.edit([(marker, replacement)], None, cx);
        });
        (self.doc, self.doc_snapshot) = parse_editor(&editor, cx);
        cx.notify();
    }

    /// Updates the preview scroll target to match `editor_line` (0-indexed buffer line).
    pub fn sync_from_editor_line(&mut self, editor_line: usize) {
        if self.block_lines.is_empty() {
            let block_ix = self
                .doc
                .blocks
                .iter()
                .enumerate()
                .take_while(|(_, b)| b.line() <= editor_line)
                .map(|(ix, _)| ix)
                .last()
                .unwrap_or(0);
            if !self.doc.blocks.is_empty() {
                self.last_synced_block = Some(block_ix);
                self.scroll.scroll_to_top_of_item(block_ix);
            }
            return;
        }
        let block_ix = self
            .block_lines
            .iter()
            .enumerate()
            .take_while(|(_, line)| **line <= editor_line)
            .map(|(ix, _)| ix)
            .last()
            .unwrap_or(0);
        self.last_synced_block = Some(block_ix);
        self.scroll.scroll_to_top_of_item(block_ix);
    }

    /// Jumps the bound `Editor` cursor and top scroll row to `line` (0-indexed) and syncs the
    /// preview to that line.
    pub fn jump_editor_to_line(
        &mut self,
        line: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sync_from_editor_line(line);
        let Some(editor) = self.editor.upgrade() else {
            return;
        };
        self.suppress_editor_scroll_sync = true;
        let point = language::Point::new(line as u32, 0);
        editor.update(cx, |editor, cx| {
            if editor.buffer().read(cx).as_singleton().is_some() {
                editor.go_to_singleton_buffer_point(point, window, cx);
            }
            let snapshot = editor.display_snapshot(cx);
            let display_point = snapshot.point_to_display_point(point, Bias::Left);
            editor.set_scroll_top_row(display_point.row(), window, cx);
        });
        cx.defer_in(window, |this, _, _| {
            this.suppress_editor_scroll_sync = false;
        });
        cx.notify();
    }

    /// Opens `ImageZoomModal` inside the parent `Workspace` for a local vault image `src`.
    pub fn open_image_zoom(
        &mut self,
        src: &str,
        alt: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let image = match self.image_cache.get(src) {
            Some(ImageState::Ready(img)) => img.clone(),
            _ => {
                let Some(vault) = self.vault.as_deref() else {
                    return;
                };
                let note_dir = self.note_dir().unwrap_or_else(|| vault.to_path_buf());
                let Some((format, bytes)) = load_vault_image(vault, &note_dir, src) else {
                    return;
                };
                let img = Arc::new(gpui::Image::from_bytes(format, bytes));
                self.image_cache
                    .insert(src.to_owned(), ImageState::Ready(img.clone()));
                img
            }
        };
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let alt = alt.to_owned();
        workspace.update(cx, |workspace, cx| {
            workspace.toggle_modal(window, cx, |_, cx| ImageZoomModal::new(image, alt, cx));
        });
    }

    fn note_dir(&self) -> Option<PathBuf> {
        self.note_path
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_path_buf)
            .or_else(|| self.vault.clone())
    }

    fn reload_index(&mut self, cx: &mut Context<Self>) {
        let Some(vault_root) = self.vault.clone() else {
            return;
        };
        self.next_index_gen = self.next_index_gen.wrapping_add(1);
        let generation = self.next_index_gen;
        let rel_path = self.note_rel_path.clone();
        let task = cx.background_executor().spawn(async move {
            let vault = Vault::open(&vault_root).ok()?;
            let index = Index::build(&vault).ok()?;
            let backlinks = rel_path
                .as_deref()
                .map(|rel| find_backlinks(&index, rel))
                .unwrap_or_default();
            Some((Arc::new(index), backlinks))
        });
        let ui_task = cx.spawn(async move |this, cx| {
            let built = task.await;
            let _ = this.update(cx, |this, cx| {
                if !matches!(this.index_sync, IndexSync::Loading { generation: g, .. } if g == generation) {
                    return;
                }
                this.index_sync = IndexSync::Idle;
                if let Some((index, backlinks)) = built {
                    this.index = Some(index);
                    this.backlinks = backlinks;
                    cx.notify();
                }
            });
        });
        self.index_sync = IndexSync::Loading {
            generation,
            _task: ui_task,
        };
    }

    fn schedule_preview_to_editor_sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.preview_scroll_sync_scheduled {
            return;
        }
        self.preview_scroll_sync_scheduled = true;
        cx.defer_in(window, |this, window, cx| {
            this.preview_scroll_sync_scheduled = false;
            let top_ix = this.scroll.top_item();
            let Some(&line) = this.block_lines.get(top_ix) else {
                return;
            };
            let Some(editor) = this.editor.upgrade() else {
                return;
            };
            this.suppress_editor_scroll_sync = true;
            let point = language::Point::new(line as u32, 0);
            editor.update(cx, |editor, cx| {
                let snapshot = editor.display_snapshot(cx);
                let display_point = snapshot.point_to_display_point(point, Bias::Left);
                editor.set_scroll_top_row(display_point.row(), window, cx);
            });
            cx.defer_in(window, |this, _, _| {
                this.suppress_editor_scroll_sync = false;
            });
        });
    }

    fn handle_inline_click(
        &mut self,
        target: &InlineTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match target {
            InlineTarget::Url(url) => {
                if url.starts_with("http://") || url.starts_with("https://") {
                    cx.open_url(url);
                } else {
                    self.open_markdown_link(url, window, cx);
                }
            }
            InlineTarget::WikiLink(target) => {
                self.open_vault_target(target, window, cx);
            }
            InlineTarget::Footnote => {
                if let Some(ix) = self.footnotes_block_index {
                    self.scroll.scroll_to_top_of_item(ix);
                }
            }
        }
    }

    fn open_vault_target(&mut self, target: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(vault_root) = self.vault.clone() else {
            self.open_resolved(None, target, window, cx);
            return;
        };
        let cached_index = self.index.clone();
        let target_owned = target.to_owned();
        let task = cx.background_executor().spawn(async move {
            if let Some(index) = cached_index.as_deref()
                && let Some(path) = resolve_wikilink_path(index, &vault_root, &target_owned)
            {
                return (Some(path), false);
            }
            let Some(vault) = Vault::open(&vault_root).ok() else {
                return (None, false);
            };
            let Some(fresh) = Index::build(&vault).ok() else {
                return (None, false);
            };
            (
                resolve_wikilink_path(&fresh, &vault_root, &target_owned),
                true,
            )
        });
        let target_for_ui = target.to_owned();
        self.next_nav_gen = self.next_nav_gen.wrapping_add(1);
        let generation = self.next_nav_gen;
        let ui_task = cx.spawn_in(window, async move |this, cx| {
            let (resolved, scanned_fresh) = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if !matches!(this.nav_sync, NavSync::Resolving { generation: g, .. } if g == generation) {
                    return;
                }
                this.nav_sync = NavSync::Idle;
                // Keep `reload_index` as the single writer of `self.index` / `self.backlinks`.
                if scanned_fresh && matches!(this.index_sync, IndexSync::Idle) {
                    this.reload_index(cx);
                }
                this.open_resolved(resolved, &target_for_ui, window, cx);
                cx.notify();
            });
        });
        self.nav_sync = NavSync::Resolving {
            generation,
            _task: ui_task,
        };
    }

    fn open_markdown_link(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(vault_root) = self.vault.clone() else {
            self.open_resolved(None, url, window, cx);
            return;
        };
        let note_dir = self.note_dir();
        let cached_index = self.index.clone();
        let url_owned = url.to_owned();
        let task = cx.background_executor().spawn(async move {
            let base = note_dir.as_deref().unwrap_or(&vault_root);
            if let Some(index) = cached_index.as_deref()
                && let Some(path) = resolve_markdown_link_path(index, &vault_root, base, &url_owned)
            {
                return (Some(path), false);
            }
            let Some(vault) = Vault::open(&vault_root).ok() else {
                return (None, false);
            };
            let Some(fresh) = Index::build(&vault).ok() else {
                return (None, false);
            };
            (
                resolve_markdown_link_path(&fresh, &vault_root, base, &url_owned),
                true,
            )
        });
        let url_for_ui = url.to_owned();
        self.next_nav_gen = self.next_nav_gen.wrapping_add(1);
        let generation = self.next_nav_gen;
        let ui_task = cx.spawn_in(window, async move |this, cx| {
            let (resolved, scanned_fresh) = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if !matches!(this.nav_sync, NavSync::Resolving { generation: g, .. } if g == generation) {
                    return;
                }
                this.nav_sync = NavSync::Idle;
                // Keep `reload_index` as the single writer of `self.index` / `self.backlinks`.
                if scanned_fresh && matches!(this.index_sync, IndexSync::Idle) {
                    this.reload_index(cx);
                }
                this.open_resolved(resolved, &url_for_ui, window, cx);
                cx.notify();
            });
        });
        self.nav_sync = NavSync::Resolving {
            generation,
            _task: ui_task,
        };
    }

    fn open_resolved(
        &mut self,
        resolved: Option<PathBuf>,
        target: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        match resolved {
            Some(abs_path) => {
                workspace.update(cx, |workspace, cx| {
                    workspace
                        .open_abs_path(abs_path, OpenOptions::default(), window, cx)
                        .detach_and_log_err(cx);
                });
            }
            None => {
                let missing = target.to_owned();
                workspace.update(cx, |workspace, cx| {
                    crate::app::show_notice(
                        workspace,
                        format!("Nota não encontrada: {missing}"),
                        cx,
                    );
                });
            }
        }
    }

    fn schedule_missing_assets(&mut self, fg_rgb: [u8; 3], em_px: f32, cx: &mut Context<Self>) {
        let mut active_math: HashSet<(String, bool)> = HashSet::new();
        let mut active_order: Vec<(String, bool)> = Vec::new();
        let mut image_jobs: Vec<String> = Vec::new();

        for block in &self.doc.blocks {
            match block {
                Block::DisplayMath { tex, .. } => {
                    record_active_math(tex, true, &mut active_math, &mut active_order);
                }
                Block::Paragraph { runs, .. } => {
                    collect_inline_math(runs, &mut active_math, &mut active_order);
                }
                Block::List { items, .. } => {
                    for item in items {
                        collect_inline_math(&item.runs, &mut active_math, &mut active_order);
                    }
                }
                Block::Image { src, .. } if !self.image_cache.contains_key(src) => {
                    self.image_cache.insert(src.clone(), ImageState::Pending);
                    image_jobs.push(src.clone());
                }
                _ => {}
            }
        }

        // Prune stale formulas from prior edits or themes so `math_cache` holds only formulas
        // present in the current document at the active theme color, without cutting off valid
        // formulas in math-heavy notes.
        self.math_cache
            .retain(|k, _| k.rgb == fg_rgb && active_math.contains(&(k.tex.clone(), k.display)));

        let mut math_jobs: Vec<(String, bool)> = Vec::new();
        let mut batch_id = 0u64;
        if !active_order.is_empty() {
            let any_missing = active_order.iter().any(|(tex, display)| {
                !self.math_cache.contains_key(&MathCacheKey {
                    tex: tex.clone(),
                    display: *display,
                    rgb: fg_rgb,
                })
            });
            if any_missing {
                self.math_batch_id = self.math_batch_id.wrapping_add(1);
                batch_id = self.math_batch_id;
            }
            for (tex, display) in active_order {
                let key = MathCacheKey {
                    tex: tex.clone(),
                    display,
                    rgb: fg_rgb,
                };
                if let std::collections::hash_map::Entry::Vacant(slot) = self.math_cache.entry(key)
                {
                    slot.insert(MathState::Pending(batch_id));
                    math_jobs.push((tex, display));
                }
            }
        }

        if !math_jobs.is_empty() {
            let math = self.math.clone();
            let raster_em = em_px * RASTER_SCALE;
            let task = cx.background_executor().spawn(async move {
                math_jobs
                    .into_iter()
                    .map(|(tex, display)| {
                        let rendered = math.render(&tex, display).ok().and_then(|r| {
                            rasterize_math_png(&r, fg_rgb, raster_em).map(|(png, w, h)| {
                                (
                                    Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, png)),
                                    w as f32 / RASTER_SCALE,
                                    h as f32 / RASTER_SCALE,
                                )
                            })
                        });
                        (
                            MathCacheKey {
                                tex,
                                display,
                                rgb: fg_rgb,
                            },
                            rendered,
                        )
                    })
                    .collect::<Vec<_>>()
            });
            cx.spawn(async move |this, cx| {
                let results = task.await;
                let _ = this.update(cx, |this, cx| {
                    for (key, outcome) in results {
                        if !matches!(
                            this.math_cache.get(&key),
                            Some(MathState::Pending(id)) if *id == batch_id
                        ) {
                            continue;
                        }
                        let state = match outcome {
                            Some((image, width_px, height_px)) => MathState::Ready {
                                image,
                                width_px,
                                height_px,
                            },
                            None => MathState::Failed,
                        };
                        this.math_cache.insert(key, state);
                    }
                    cx.notify();
                });
            })
            .detach();
        }

        if !image_jobs.is_empty() {
            let vault = self.vault.clone();
            let note_dir = self.note_dir();
            let task = cx.background_executor().spawn(async move {
                image_jobs
                    .into_iter()
                    .map(|src| {
                        let loaded = match (vault.as_deref(), note_dir.as_deref()) {
                            (Some(v), Some(d)) => load_vault_image(v, d, &src)
                                .map(|(fmt, bytes)| Arc::new(gpui::Image::from_bytes(fmt, bytes))),
                            _ => None,
                        };
                        (src, loaded)
                    })
                    .collect::<Vec<_>>()
            });
            cx.spawn(async move |this, cx| {
                let results = task.await;
                let _ = this.update(cx, |this, cx| {
                    for (src, img) in results {
                        this.image_cache.insert(
                            src,
                            match img {
                                Some(image) => ImageState::Ready(image),
                                None => ImageState::Unavailable,
                            },
                        );
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }

    fn render_inline_runs(
        &self,
        id_prefix: (&'static str, usize),
        runs: &[Inline],
        fg_rgb: [u8; 3],
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let colors = cx.theme().colors();
        let text_style = window.text_style();
        let has_math = runs.iter().any(|r| matches!(r, Inline::InlineMath(_)));

        if !has_math {
            let segment = build_text_segment(
                runs,
                colors.text,
                colors.text_accent,
                colors.surface_background,
            );
            return self
                .render_text_segment(id_prefix, 0, segment, &text_style, cx)
                .into_any_element();
        }

        let mut row = h_flex().flex_wrap().items_center().gap_1().w_full();
        let mut pending: Vec<Inline> = Vec::new();
        let mut seg_ix = 0usize;
        for run in runs {
            if let Inline::InlineMath(tex) = run {
                if !pending.is_empty() {
                    let segment = build_text_segment(
                        &pending,
                        colors.text,
                        colors.text_accent,
                        colors.surface_background,
                    );
                    row = row.child(self.render_text_segment(
                        id_prefix,
                        seg_ix,
                        segment,
                        &text_style,
                        cx,
                    ));
                    pending.clear();
                    seg_ix += 1;
                }
                let key = MathCacheKey {
                    tex: tex.clone(),
                    display: false,
                    rgb: fg_rgb,
                };
                match self.math_cache.get(&key) {
                    Some(MathState::Ready {
                        image,
                        width_px,
                        height_px,
                    }) => {
                        row = row.child(
                            gpui::img(image.clone())
                                .w(px(*width_px))
                                .h(px(*height_px))
                                .object_fit(ObjectFit::Contain),
                        );
                    }
                    _ => {
                        row = row.child(
                            div()
                                .px_1()
                                .rounded_sm()
                                .bg(colors.surface_background)
                                .child(
                                    Label::new(format!("${tex}$"))
                                        .size(LabelSize::Small)
                                        .buffer_font(cx),
                                ),
                        );
                    }
                }
            } else {
                pending.push(run.clone());
            }
        }
        if !pending.is_empty() {
            let segment = build_text_segment(
                &pending,
                colors.text,
                colors.text_accent,
                colors.surface_background,
            );
            row = row.child(self.render_text_segment(id_prefix, seg_ix, segment, &text_style, cx));
        }
        row.into_any_element()
    }

    fn render_text_segment(
        &self,
        id_prefix: (&'static str, usize),
        seg_ix: usize,
        segment: TextSegment,
        text_style: &gpui::TextStyle,
        cx: &Context<Self>,
    ) -> AnyElement {
        let styled =
            StyledText::new(segment.text).with_default_highlights(text_style, segment.highlights);
        if segment.clicks.is_empty() {
            return styled.into_any_element();
        }
        let ranges: Vec<Range<usize>> = segment.clicks.iter().map(|(r, _)| r.clone()).collect();
        let targets: Vec<InlineTarget> = segment.clicks.into_iter().map(|(_, t)| t).collect();
        let weak = cx.entity().downgrade();
        let element_id = SharedString::from(format!("{}-{}-{}", id_prefix.0, id_prefix.1, seg_ix));
        InteractiveText::new(element_id, styled)
            .on_click(ranges, move |ix, window, cx| {
                if let Some(target) = targets.get(ix).cloned() {
                    let _ = weak.update(cx, |this, cx| {
                        this.handle_inline_click(&target, window, cx);
                    });
                }
            })
            .into_any_element()
    }
}

impl Render for NotePreviewView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let fg_rgb = {
            let fg_rgba = cx.theme().colors().text.to_rgb();
            [
                (fg_rgba.r * 255.0).round() as u8,
                (fg_rgba.g * 255.0).round() as u8,
                (fg_rgba.b * 255.0).round() as u8,
            ]
        };
        let em_px = f32::from(window.rem_size()).max(12.0);
        self.schedule_missing_assets(fg_rgb, em_px, cx);

        let colors = cx.theme().colors();
        let editor_bg = colors.editor_background;
        let surface_bg = colors.surface_background;
        let border = colors.border;
        let border_variant = colors.border_variant;

        let toc_count = self.doc.toc.len();
        let toc_label = if toc_count == 0 {
            "Sumário".to_owned()
        } else {
            format!("Sumário ({toc_count})")
        };

        let header = h_flex()
            .w_full()
            .justify_between()
            .gap_2()
            .px_4()
            .py_2()
            .border_b_1()
            .border_color(border)
            .bg(surface_bg)
            .child(
                h_flex().gap_2().child(
                    Button::new("alternar-sumario", toc_label)
                        .style(ButtonStyle::Subtle)
                        .start_icon(Icon::new(if self.toc_open {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        }))
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_toc(cx))),
                ),
            )
            .child(
                Button::new("voltar-editor", "Voltar ao editor")
                    .style(ButtonStyle::Subtle)
                    .on_click(cx.listener(|this, _, window, cx| {
                        if let Some(editor) = this.editor.upgrade() {
                            let handle = editor.focus_handle(cx);
                            window.focus(&handle, cx);
                        }
                    })),
            );

        let toc_drawer = self.toc_open.then(|| {
            let mut list = v_flex()
                .w_full()
                .gap_1()
                .px_4()
                .py_2()
                .border_b_1()
                .border_color(border_variant)
                .bg(surface_bg);
            if self.doc.toc.is_empty() {
                list = list.child(
                    Label::new("Nenhum título nesta nota.")
                        .size(LabelSize::Small)
                        .color(Color::Muted),
                );
            } else {
                for (ix, entry) in self.doc.toc.iter().enumerate() {
                    let indent = px((entry.level.saturating_sub(1) as f32) * 12.0);
                    let target_line = entry.line;
                    list = list.child(
                        h_flex().pl(indent).child(
                            Button::new(("toc-item", ix), entry.title.clone())
                                .style(ButtonStyle::Subtle)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.jump_editor_to_line(target_line, window, cx);
                                })),
                        ),
                    );
                }
            }
            list
        });

        let mut content = v_flex().w_full().gap_3().px_6().py_5();
        let mut block_lines = Vec::new();
        let mut task_counter = 0usize;
        let mut list_item_counter = 0usize;

        for (block_ix, block) in self.doc.blocks.iter().enumerate() {
            block_lines.push(block.line());
            let el: AnyElement = match block {
                Block::Heading { level, text, line } => {
                    let size = match level {
                        1 => LabelSize::Large,
                        2 | 3 => LabelSize::Default,
                        _ => LabelSize::Small,
                    };
                    let target_line = *line;
                    div()
                        .id(("preview-h", block_ix))
                        .pt_2()
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.jump_editor_to_line(target_line, window, cx);
                        }))
                        .child(Label::new(text.clone()).size(size).weight(FontWeight::BOLD))
                        .into_any_element()
                }
                Block::Paragraph { runs, .. } => {
                    self.render_inline_runs(("preview-p", block_ix), runs, fg_rgb, window, cx)
                }
                Block::CodeBlock { lang, code, .. } => v_flex()
                    .w_full()
                    .p_3()
                    .gap_1()
                    .rounded_sm()
                    .border_1()
                    .border_color(border_variant)
                    .bg(surface_bg)
                    .when_some(lang.clone(), |box_el, lang| {
                        box_el.child(Label::new(lang).size(LabelSize::XSmall).color(Color::Muted))
                    })
                    .child(
                        Label::new(code.clone())
                            .size(LabelSize::Small)
                            .buffer_font(cx),
                    )
                    .into_any_element(),
                Block::DisplayMath { tex, .. } => {
                    let key = MathCacheKey {
                        tex: tex.clone(),
                        display: true,
                        rgb: fg_rgb,
                    };
                    let inner: AnyElement = match self.math_cache.get(&key) {
                        Some(MathState::Ready {
                            image,
                            width_px,
                            height_px,
                        }) => gpui::img(image.clone())
                            .w(px(*width_px))
                            .h(px(*height_px))
                            .object_fit(ObjectFit::Contain)
                            .into_any_element(),
                        _ => Label::new(format!("$${tex}$$"))
                            .size(LabelSize::Small)
                            .buffer_font(cx)
                            .color(Color::Muted)
                            .into_any_element(),
                    };
                    div()
                        .w_full()
                        .flex()
                        .justify_center()
                        .py_2()
                        .child(inner)
                        .into_any_element()
                }
                Block::Alert { kind, body, .. } => {
                    let status = cx.theme().status();
                    let (icon, icon_color, alert_bg, alert_border) = match kind {
                        AlertKind::Note => (
                            IconName::Info,
                            Color::Accent,
                            status.info_background.opacity(0.18),
                            status.info_border,
                        ),
                        AlertKind::Tip => (
                            IconName::Sparkle,
                            Color::Success,
                            status.success_background.opacity(0.18),
                            status.success_border,
                        ),
                        AlertKind::Important => (
                            IconName::Info,
                            Color::Accent,
                            colors.text_accent.opacity(0.12),
                            border,
                        ),
                        AlertKind::Warning => (
                            IconName::Warning,
                            Color::Warning,
                            status.warning_background.opacity(0.20),
                            status.warning_border,
                        ),
                        AlertKind::Caution => (
                            IconName::XCircle,
                            Color::Error,
                            status.error_background.opacity(0.18),
                            status.error_border,
                        ),
                    };
                    v_flex()
                        .w_full()
                        .p_3()
                        .gap_1()
                        .rounded_sm()
                        .border_1()
                        .border_color(alert_border)
                        .bg(alert_bg)
                        .child(
                            h_flex()
                                .gap_2()
                                .child(Icon::new(icon).size(IconSize::Small).color(icon_color))
                                .child(
                                    Label::new(kind.title())
                                        .size(LabelSize::Small)
                                        .weight(FontWeight::SEMIBOLD),
                                ),
                        )
                        .when(!body.is_empty(), |box_el| {
                            box_el.child(Label::new(body.clone()))
                        })
                        .into_any_element()
                }
                Block::Quote { text, .. } => div()
                    .w_full()
                    .pl_3()
                    .py_1()
                    .border_l_1()
                    .border_color(border)
                    .child(Label::new(text.clone()).color(Color::Muted))
                    .into_any_element(),
                Block::List { items, ordered, .. } => {
                    let mut list_box = v_flex().w_full().gap_1().pl_2();
                    for (item_ix, item) in items.iter().enumerate() {
                        let global_item_ix = list_item_counter;
                        list_item_counter += 1;
                        let inline_el = self.render_inline_runs(
                            ("preview-li", global_item_ix),
                            &item.runs,
                            fg_rgb,
                            window,
                            cx,
                        );
                        let row = if let Some(task) = &item.task {
                            let current_task_ix = task_counter;
                            task_counter += 1;
                            let click = self.task_click(task.byte_offset, task.checked);
                            let state = if task.checked {
                                ToggleState::Selected
                            } else {
                                ToggleState::Unselected
                            };
                            h_flex()
                                .w_full()
                                .items_start()
                                .gap_2()
                                .child(
                                    Checkbox::new(("preview-task", current_task_ix), state)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.toggle_task(&click, cx);
                                        })),
                                )
                                .child(div().flex_1().min_w_0().child(inline_el))
                        } else {
                            let bullet = if *ordered {
                                format!("{}.", item_ix + 1)
                            } else {
                                "•".to_owned()
                            };
                            h_flex()
                                .w_full()
                                .items_start()
                                .gap_2()
                                .child(Label::new(bullet).color(Color::Muted))
                                .child(div().flex_1().min_w_0().child(inline_el))
                        };
                        list_box = list_box.child(row);
                    }
                    list_box.into_any_element()
                }
                Block::Table { headers, rows, .. } => {
                    let mut table_el = v_flex()
                        .w_full()
                        .border_1()
                        .border_color(border)
                        .rounded_sm()
                        .overflow_hidden();
                    if !headers.is_empty() {
                        let mut head_row = h_flex()
                            .w_full()
                            .bg(surface_bg)
                            .border_b_1()
                            .border_color(border);
                        for cell in headers {
                            head_row = head_row.child(
                                div().flex_1().min_w_0().px_2().py_1().child(
                                    Label::new(cell.clone())
                                        .size(LabelSize::Small)
                                        .weight(FontWeight::SEMIBOLD),
                                ),
                            );
                        }
                        table_el = table_el.child(head_row);
                    }
                    for (r_ix, row) in rows.iter().enumerate() {
                        let mut body_row = h_flex().w_full();
                        if r_ix + 1 < rows.len() {
                            body_row = body_row.border_b_1().border_color(border_variant);
                        }
                        for cell in row {
                            body_row = body_row.child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .px_2()
                                    .py_1()
                                    .child(Label::new(cell.clone()).size(LabelSize::Small)),
                            );
                        }
                        table_el = table_el.child(body_row);
                    }
                    table_el.into_any_element()
                }
                Block::Image { alt, src, .. } => match self.image_cache.get(src) {
                    Some(ImageState::Ready(image)) => {
                        let src_click = src.clone();
                        let alt_click = alt.clone();
                        div()
                            .id(("preview-img", block_ix))
                            .w_full()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_image_zoom(&src_click, &alt_click, window, cx);
                            }))
                            .child(
                                gpui::img(image.clone())
                                    .max_w_full()
                                    .max_h(px(360.0))
                                    .object_fit(ObjectFit::Contain),
                            )
                            .into_any_element()
                    }
                    _ => h_flex()
                        .w_full()
                        .p_2()
                        .gap_2()
                        .rounded_sm()
                        .border_1()
                        .border_color(border_variant)
                        .bg(surface_bg)
                        .child(
                            Label::new(format!("Imagem indisponível: {src}"))
                                .size(LabelSize::Small)
                                .color(Color::Muted),
                        )
                        .into_any_element(),
                },
                Block::Rule { .. } => div().w_full().h(px(1.0)).bg(border).into_any_element(),
            };
            content = content.child(el);
        }

        let mut footnotes_block_index = None;
        if !self.doc.footnotes.is_empty() {
            footnotes_block_index = Some(block_lines.len());
            let last_line = self.doc.blocks.last().map_or(0, Block::line);
            block_lines.push(last_line);
            let mut fn_box = v_flex()
                .w_full()
                .pt_3()
                .gap_1()
                .border_t_1()
                .border_color(border)
                .child(
                    Label::new("Notas de rodapé")
                        .size(LabelSize::Small)
                        .weight(FontWeight::SEMIBOLD)
                        .color(Color::Muted),
                );
            for (label, text) in &self.doc.footnotes {
                fn_box =
                    fn_box.child(Label::new(format!("[^{label}] {text}")).size(LabelSize::Small));
            }
            content = content.child(fn_box);
        }

        if !self.backlinks.is_empty() {
            let last_line = self.doc.blocks.last().map_or(0, Block::line);
            block_lines.push(last_line);
            let mut backlinks_box = v_flex()
                .w_full()
                .pt_3()
                .gap_1()
                .border_t_1()
                .border_color(border)
                .child(
                    Label::new("Links de retorno")
                        .size(LabelSize::Small)
                        .weight(FontWeight::SEMIBOLD)
                        .color(Color::Muted),
                );
            for (ix, entry) in self.backlinks.iter().enumerate() {
                let target_path = entry.path.clone();
                backlinks_box = backlinks_box.child(
                    Button::new(("backlink-item", ix), entry.title.clone())
                        .style(ButtonStyle::Subtle)
                        .start_icon(Icon::new(IconName::Link))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_vault_target(&target_path, window, cx);
                        })),
                );
            }
            content = content.child(backlinks_box);
        }

        self.block_lines = block_lines;
        self.footnotes_block_index = footnotes_block_index;

        v_flex()
            .id("nota-previa-raiz")
            .track_focus(&self.focus)
            .size_full()
            .bg(editor_bg)
            .child(header)
            .children(toc_drawer)
            .child(
                div()
                    .id("preview-scroll")
                    .flex_1()
                    .w_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .on_scroll(cx.listener(|this, _: &ScrollEvent, window, cx| {
                        this.schedule_preview_to_editor_sync(window, cx);
                    }))
                    .child(content),
            )
    }
}

fn record_active_math(
    tex: &str,
    display: bool,
    active_math: &mut HashSet<(String, bool)>,
    active_order: &mut Vec<(String, bool)>,
) {
    let key = (tex.to_owned(), display);
    if active_math.insert(key.clone()) {
        active_order.push(key);
    }
}

fn collect_inline_math(
    runs: &[Inline],
    active_math: &mut HashSet<(String, bool)>,
    active_order: &mut Vec<(String, bool)>,
) {
    for run in runs {
        if let Inline::InlineMath(tex) = run {
            record_active_math(tex, false, active_math, active_order);
        }
    }
}

fn compute_rel_path(vault: Option<&Path>, note_path: Option<&Path>) -> Option<String> {
    let vault = vault?;
    let note = note_path?;
    if let Ok(rel) = note.strip_prefix(vault) {
        return Some(rel.to_string_lossy().replace('\\', "/"));
    }
    let vault_real = vault.canonicalize().ok()?;
    let note_real = note.canonicalize().ok()?;
    note_real
        .strip_prefix(&vault_real)
        .ok()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
}

fn build_text_segment(
    runs: &[Inline],
    text_color: gpui::Hsla,
    accent_color: gpui::Hsla,
    code_bg: gpui::Hsla,
) -> TextSegment {
    let mut text = String::new();
    let mut highlights = Vec::new();
    let mut clicks = Vec::new();

    for run in runs {
        let start = text.len();
        match run {
            Inline::Text(s) => {
                text.push_str(s);
            }
            Inline::Strong(s) => {
                text.push_str(s);
                highlights.push((
                    start..text.len(),
                    HighlightStyle {
                        font_weight: Some(FontWeight::BOLD),
                        ..Default::default()
                    },
                ));
            }
            Inline::Emphasis(s) => {
                text.push_str(s);
                highlights.push((
                    start..text.len(),
                    HighlightStyle {
                        font_style: Some(FontStyle::Italic),
                        ..Default::default()
                    },
                ));
            }
            Inline::Strike(s) => {
                text.push_str(s);
                highlights.push((
                    start..text.len(),
                    HighlightStyle {
                        strikethrough: Some(StrikethroughStyle {
                            thickness: px(1.0),
                            color: Some(text_color),
                        }),
                        ..Default::default()
                    },
                ));
            }
            Inline::Code(s) => {
                text.push_str(s);
                highlights.push((
                    start..text.len(),
                    HighlightStyle {
                        background_color: Some(code_bg),
                        color: Some(text_color),
                        ..Default::default()
                    },
                ));
            }
            Inline::InlineMath(tex) => {
                text.push('$');
                text.push_str(tex);
                text.push('$');
            }
            Inline::Link { text: label, url } => {
                let shown = if label.is_empty() { url } else { label };
                text.push_str(shown);
                let range = start..text.len();
                highlights.push((
                    range.clone(),
                    HighlightStyle {
                        color: Some(accent_color),
                        underline: Some(UnderlineStyle {
                            thickness: px(1.0),
                            color: Some(accent_color),
                            wavy: false,
                        }),
                        ..Default::default()
                    },
                ));
                clicks.push((range, InlineTarget::Url(url.clone())));
            }
            Inline::WikiLink { target, alias } => {
                let shown = alias.as_deref().unwrap_or(target.as_str());
                text.push_str(shown);
                let range = start..text.len();
                highlights.push((
                    range.clone(),
                    HighlightStyle {
                        color: Some(accent_color),
                        underline: Some(UnderlineStyle {
                            thickness: px(1.0),
                            color: Some(accent_color),
                            wavy: false,
                        }),
                        ..Default::default()
                    },
                ));
                clicks.push((range, InlineTarget::WikiLink(target.clone())));
            }
            Inline::FootnoteRef(label) => {
                text.push_str(&format!("[^{label}]"));
                let range = start..text.len();
                highlights.push((
                    range.clone(),
                    HighlightStyle {
                        color: Some(accent_color),
                        font_weight: Some(FontWeight::MEDIUM),
                        ..Default::default()
                    },
                ));
                clicks.push((range, InlineTarget::Footnote));
            }
        }
    }

    TextSegment {
        text,
        highlights,
        clicks,
    }
}

/// Parses the editor's text, remembering the buffer revision when it edits a single buffer.
fn parse_editor(
    editor: &Entity<Editor>,
    cx: &App,
) -> (PreviewDoc, Option<Arc<text::BufferSnapshot>>) {
    let editor = editor.read(cx);
    match editor.buffer().read(cx).as_singleton() {
        Some(buffer) => {
            let snapshot = buffer.read(cx).text_snapshot();
            (parse_markdown(&snapshot.text()), Some(Arc::new(snapshot)))
        }
        None => (parse_markdown(&editor.text(cx)), None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::open_note_with;
    use gpui::TestAppContext;

    #[gpui::test]
    async fn preview_toggles_task_opens_zoom_modal_and_syncs_scroll(cx: &mut TestAppContext) {
        let initial = "\
# Cabeçalho 1

- [ ] primeira tarefa
- [x] segunda tarefa

![Foto](i/teste.png)

## Cabeçalho 2

Parágrafo final.
";
        let mut opened = open_note_with(cx, initial, &[("Segunda.md", "# Segunda\n")]).await;
        let vault = opened.note.parent().expect("vault").to_path_buf();
        std::fs::create_dir_all(vault.join("i")).expect("mkdir i");
        // Tiny valid 1x1 PNG generated via resvg or minimal valid PNG bytes.
        let png = {
            let pixmap = resvg::tiny_skia::Pixmap::new(2, 2).expect("pixmap");
            pixmap.encode_png().expect("encode png")
        };
        std::fs::write(vault.join("i/teste.png"), &png).expect("write png");

        let preview = opened.cx.update(|window, cx| {
            opened.workspace.update(cx, |workspace, cx| {
                NotePreviewView::open_for_editor(
                    workspace,
                    opened.editor.clone(),
                    Some(vault.clone()),
                    Some(opened.note.clone()),
                    window,
                    cx,
                )
            })
        });
        opened.cx.run_until_parked();

        // Toggling the first task writes back `[x]` into the bound editor buffer.
        let first = initial.find("[ ] primeira").expect("first task");
        opened.cx.update(|_, cx| {
            preview.update(cx, |view, cx| {
                view.toggle_task(&view.task_click(first, false), cx);
            });
        });
        opened.cx.run_until_parked();

        let editor_text = opened.editor.read_with(&opened.cx, |ed, cx| ed.text(cx));
        assert!(editor_text.contains("- [x] primeira tarefa"));
        assert!(editor_text.contains("- [x] segunda tarefa"));

        // Clicking an image opens `ImageZoomModal` on the workspace.
        opened.cx.update(|window, cx| {
            preview.update(cx, |view, cx| {
                view.open_image_zoom("i/teste.png", "Foto", window, cx);
            });
        });
        opened.cx.run_until_parked();

        let modal_open = opened.workspace.read_with(&opened.cx, |ws, cx| {
            ws.active_modal::<ImageZoomModal>(cx).is_some()
        });
        assert!(modal_open, "ImageZoomModal should be active");

        // Scroll sync: jumping from TOC/preview updates editor cursor row & scroll; syncing from
        // editor line updates the synced preview block index.
        opened.cx.update(|window, cx| {
            preview.update(cx, |view, cx| {
                view.jump_editor_to_line(7, window, cx);
            });
        });
        opened.cx.run_until_parked();

        let cursor_row = opened.editor.update(&mut opened.cx, |ed, cx| {
            let snapshot = ed.display_snapshot(cx);
            ed.selections
                .newest::<language::Point>(&snapshot)
                .head()
                .row
        });
        assert_eq!(cursor_row, 7);

        opened.cx.update(|_, cx| {
            preview.update(cx, |view, _| {
                view.sync_from_editor_line(7);
            });
        });
        let synced_ix = preview.read_with(&opened.cx, |view, _| view.synced_block_index());
        assert!(synced_ix.is_some());
    }

    /// A click on a checkbox drawn before an edit toggles nothing, even when the edit moves
    /// another task in the same state under the offset that checkbox was drawn for.
    #[gpui::test]
    async fn a_checkbox_drawn_before_an_edit_toggles_nothing(cx: &mut TestAppContext) {
        let initial = "- [ ] primeira tarefa\n";
        let mut opened = open_note_with(cx, initial, &[]).await;
        let vault = opened.note.parent().expect("vault").to_path_buf();
        let preview = opened.cx.update(|window, cx| {
            opened.workspace.update(cx, |workspace, cx| {
                NotePreviewView::open_for_editor(
                    workspace,
                    opened.editor.clone(),
                    Some(vault.clone()),
                    Some(opened.note.clone()),
                    window,
                    cx,
                )
            })
        });
        opened.cx.run_until_parked();

        let first = initial.find("[ ]").expect("the task");
        let click = preview.read_with(&opened.cx, |view, _| view.task_click(first, false));
        opened.editor.update(&mut opened.cx, |editor, cx| {
            let start = editor::MultiBufferOffset(0);
            editor.edit([(start..start, "- [ ] nova tarefa\n")], cx);
        });
        opened.cx.run_until_parked();
        opened.cx.update(|_, cx| {
            preview.update(cx, |view, cx| view.toggle_task(&click, cx));
        });
        opened.cx.run_until_parked();

        let editor_text = opened.editor.read_with(&opened.cx, |ed, cx| ed.text(cx));
        assert_eq!(
            editor_text, "- [ ] nova tarefa\n- [ ] primeira tarefa\n",
            "a stale click toggles nothing"
        );
    }
}
