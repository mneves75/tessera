use super::{
    Highlights, LexerStyleSnapshot,
    dimensions::RowDelta,
    fold_map::{Chunk, FoldRows},
    invisibles::{is_invisible, is_standalone_grapheme, replacement},
    tab_map::{self, TabEdit, TabPoint, TabSnapshot},
};

use collections::HashMap;
use futures_lite::future::yield_now;
use gpui::{
    App, AppContext as _, Context, Entity, FixedAdvance, Font, FontId, FontRun, IndentAdjustment,
    LineFragment, LineWrapper, Pixels, Task, TextDirection, TextSystem, px,
};
use language::{LanguageAwareStyling, Point, language_settings::SoftWrapIndent};
use multi_buffer::RowInfo;
use std::{
    cmp,
    collections::VecDeque,
    mem,
    num::NonZeroU32,
    ops::Range,
    sync::{Arc, LazyLock},
    time::Duration,
};
use sum_tree::{Bias, Cursor, Dimensions, SumTree};
use text::Patch;

pub use super::tab_map::TextSummary;
pub type WrapEdit = text::Edit<WrapRow>;
pub type WrapPatch = text::Patch<WrapRow>;

#[derive(Copy, Clone, Debug, Default, Eq, Ord, PartialOrd, PartialEq)]
pub struct WrapRow(pub u32);

const WRAP_YIELD_ROW_INTERVAL: usize = 100;
const MAX_SHAPED_ROW_BYTES: usize = 16 * 1024;
const MAX_SCALAR_WIDTHS: usize = 4096;

impl_for_row_types! {
    WrapRow => RowDelta
}

/// Handles soft wrapping of text.
///
/// See the [`display_map` module documentation](crate::display_map) for more information.
pub struct WrapMap {
    snapshot: WrapSnapshot,
    pending_edits: VecDeque<(TabSnapshot, Vec<TabEdit>)>,
    interpolated_edits: WrapPatch,
    edits_since_sync: WrapPatch,
    wrap_width: Option<Pixels>,
    soft_wrap_indent: SoftWrapIndent,
    background_task: Option<Task<()>>,
    font_with_size: (Font, Pixels),
    lexer_metrics: Option<Arc<LexerStyleSnapshot>>,
    text_direction: Option<TextDirection>,
}

#[derive(Clone)]
pub struct WrapSnapshot {
    pub(super) tab_snapshot: TabSnapshot,
    pub(super) lexer_metrics: Option<Arc<LexerStyleSnapshot>>,
    transforms: SumTree<Transform>,
    tab_advances: Option<MeasuredTabs>,
    interpolated: bool,
}

impl std::ops::Deref for WrapSnapshot {
    type Target = TabSnapshot;

    fn deref(&self) -> &Self::Target {
        &self.tab_snapshot
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct Transform {
    summary: TransformSummary,
    display_text: Option<&'static str>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct TransformSummary {
    input: TextSummary,
    output: TextSummary,
}

impl TransformSummary {
    fn has_wraps(&self) -> bool {
        self.input.lines != self.output.lines
    }
}

#[derive(Copy, Clone, Debug, Default, Eq, Ord, PartialOrd, PartialEq)]
pub struct WrapPoint(pub Point);

#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
struct TabRowCount(u32);

impl sum_tree::ContextLessSummary for TabRowCount {
    fn zero() -> Self {
        Self(0)
    }

    fn add_summary(&mut self, summary: &Self) {
        self.0 += summary.0;
    }
}

#[derive(Clone)]
struct MeasuredTabs {
    rows: SumTree<MeasuredTabRow>,
    font_size: Pixels,
}

#[derive(Clone, Default)]
struct MeasuredTabRow(Option<Arc<[(u32, Pixels)]>>);

impl sum_tree::Item for MeasuredTabRow {
    type Summary = TabRowCount;

    fn summary(&self, (): ()) -> Self::Summary {
        TabRowCount(1)
    }
}

struct RowEdit {
    old_rows: Range<u32>,
    new_rows: Range<u32>,
}

fn edited_rows(tab_edits: &[TabEdit]) -> Vec<RowEdit> {
    let mut edits = tab_edits.iter().peekable();
    let mut rows = Vec::with_capacity(tab_edits.len());
    while let Some(edit) = edits.next() {
        let mut row = RowEdit {
            old_rows: edit.old.start.row()..edit.old.end.row() + 1,
            new_rows: edit.new.start.row()..edit.new.end.row() + 1,
        };
        while let Some(next) = edits.next_if(|next| next.old.start.row() <= row.old_rows.end) {
            row.old_rows.end = row.old_rows.end.max(next.old.end.row() + 1);
            row.new_rows.end = row.new_rows.end.max(next.new.end.row() + 1);
        }
        rows.push(row);
    }
    rows
}

type ScalarWidthKey = (FontId, Pixels, char);

#[derive(Default)]
struct ScalarWidthCache {
    widths: HashMap<ScalarWidthKey, Pixels>,
    last_overflow: Option<(ScalarWidthKey, Pixels)>,
}

struct LineFragmentBuilder {
    text_system: Arc<TextSystem>,
    font: Font,
    font_id: FontId,
    font_size: Pixels,
    space_width: Option<Pixels>,
    cached_scalar_widths: ScalarWidthCache,
    cached_replacement_widths: HashMap<(&'static str, FontId, Pixels), Pixels>,
    lexer_metrics: Option<Arc<LexerStyleSnapshot>>,
    fragment_fonts: Vec<(FontId, Pixels)>,
    text_direction: Option<TextDirection>,
}

impl LineFragmentBuilder {
    fn new(
        text_system: Arc<TextSystem>,
        font: &Font,
        font_size: Pixels,
        lexer_metrics: Option<Arc<LexerStyleSnapshot>>,
        text_direction: Option<TextDirection>,
    ) -> Self {
        let font_id = text_system.resolve_font(font);
        Self {
            text_system,
            font: font.clone(),
            font_id,
            font_size,
            space_width: None,
            cached_scalar_widths: ScalarWidthCache::default(),
            cached_replacement_widths: HashMap::default(),
            lexer_metrics,
            fragment_fonts: Vec::new(),
            text_direction,
        }
    }

    fn retains_advances(&self) -> bool {
        self.lexer_metrics.is_some() || self.text_direction.is_some()
    }

    fn push_chunk<'a>(
        &mut self,
        fragments: &mut Vec<LineFragment<'a>>,
        chunk: &Chunk<'a>,
        text: &'a str,
        element_width: Option<Pixels>,
    ) {
        let base = (self.font_id, self.font_size);
        let metrics = if self.lexer_metrics.is_some() {
            let mut font = self.font.clone();
            let mut size = self.font_size;
            if let Some(style) = chunk.highlight_style {
                font.weight = style.font_weight.unwrap_or(font.weight);
                font.style = style.font_style.unwrap_or(font.style);
            }
            if let Some(metrics) = &chunk.font {
                if let Some(family) = &metrics.family {
                    font.family = family.clone();
                }
                size = (size + metrics.size_delta).max(px(1.));
            }
            let font_id = if font == self.font {
                self.font_id
            } else {
                self.text_system.resolve_font(&font)
            };
            (font_id, size)
        } else {
            base
        };
        let start = fragments.len();
        if chunk.is_tab && !chunk.is_inlay && chunk.renderer.is_none() && self.retains_advances() {
            fragments.push(LineFragment::Tab {
                width: Pixels::ZERO,
                len_utf8: text.len(),
            });
        } else if let Some(width) = element_width {
            fragments.push(LineFragment::element(width, text.len()));
        } else {
            self.push_fragments(fragments, text, metrics);
        }
        if self.retains_advances() {
            self.fragment_fonts
                .extend(std::iter::repeat_n(metrics, fragments.len() - start));
        }
    }

    fn push_fragments<'a>(
        &mut self,
        fragments: &mut Vec<gpui::LineFragment<'a>>,
        text: &'a str,
        font: (FontId, Pixels),
    ) {
        let mut prefix_start = 0;
        for (offset, ch) in text.char_indices() {
            if !is_invisible(ch) {
                continue;
            }
            let ch_end = offset + ch.len_utf8();
            if !super::invisibles::is_drawn_alone(text, offset, ch)
                && !is_standalone_grapheme(text, offset, ch_end)
            {
                continue;
            }
            let Some(width) = self.replacement_width(ch, font) else {
                continue;
            };
            if prefix_start < offset {
                fragments.push(gpui::LineFragment::text(&text[prefix_start..offset]));
            }
            fragments.push(gpui::LineFragment::element(width, ch_end - offset));
            prefix_start = ch_end;
        }
        if prefix_start < text.len() || text.is_empty() {
            fragments.push(gpui::LineFragment::text(&text[prefix_start..]));
        }
    }

    fn replacement_width(&mut self, ch: char, (font_id, size): (FontId, Pixels)) -> Option<Pixels> {
        let replacement_text = replacement(ch)?;
        let width = *self
            .cached_replacement_widths
            .entry((replacement_text, font_id, size))
            .or_insert_with(|| {
                if self.lexer_metrics.is_none() {
                    replacement_text
                        .chars()
                        .map(|c| self.text_system.layout_width(font_id, size, c))
                        .sum()
                } else {
                    let run = FontRun {
                        font_id,
                        len: replacement_text.len(),
                    };
                    self.text_system
                        .measure_line_with_sizes(replacement_text, size, &[run], &[])
                        .width
                }
            });
        Some(width)
    }

    fn measure_line(
        &mut self,
        line: &str,
        fragments: &mut [LineFragment],
        tab_size: NonZeroU32,
        advances: &mut Vec<Pixels>,
    ) -> MeasuredTabRow {
        advances.clear();
        let needs_directional_metrics = self.text_direction.is_some() && !line.is_ascii();
        if !needs_directional_metrics
            && !self.fragment_fonts.iter().zip(&*fragments).any(
                |(&font, fragment)| match fragment {
                    LineFragment::Text { text } => {
                        !text.is_empty() && font != (self.font_id, self.font_size)
                    }
                    LineFragment::Tab { .. } => true,
                    LineFragment::Element { .. } => false,
                },
            )
        {
            return MeasuredTabRow::default();
        }

        let space = *self.space_width.get_or_insert_with(|| {
            self.text_system
                .layout_width(self.font_id, self.font_size, ' ')
        });
        let grid = space * tab_size.get() as f32;
        if line.len() > MAX_SHAPED_ROW_BYTES {
            return self.measure_long_row_tabs(fragments, grid);
        }
        advances.resize(line.len(), Pixels::ZERO);
        let mut x = Pixels::ZERO;
        let mut start = 0;
        let mut end = 0;
        let mut runs = Vec::<FontRun>::new();
        let mut sizes = Vec::new();
        let mut tabs = Vec::new();
        let mut fixed_advances = Vec::new();
        for (fragment, &(font_id, size)) in fragments.iter_mut().zip(&self.fragment_fonts) {
            let (width, len, is_tab) = match fragment {
                LineFragment::Text { text } => {
                    let len = text.trim_end_matches('\n').len();
                    if len == 0 {
                        continue;
                    }
                    push_measured_run(&mut runs, &mut sizes, font_id, size, len);
                    end += len;
                    continue;
                }
                LineFragment::Element { width, len_utf8 } => (width, *len_utf8, false),
                LineFragment::Tab { width, len_utf8 } => (width, *len_utf8, true),
            };

            x += self.measure_text(&line[start..end], &runs, &sizes, &mut advances[start..end]);
            if is_tab {
                *width = tab_advance(x, grid);
                tabs.push((end as u32, *width));
            }
            x += *width;
            if needs_directional_metrics && len > 0 {
                fixed_advances.push(FixedAdvance {
                    bytes: end..end + len,
                    width: *width,
                });
            }
            runs.clear();
            sizes.clear();
            end += len;
            start = end;
        }
        self.measure_text(&line[start..end], &runs, &sizes, &mut advances[start..end]);
        if !fixed_advances.is_empty() {
            runs.clear();
            sizes.clear();
            for (fragment, &(font, size)) in fragments.iter().zip(&self.fragment_fonts) {
                let len = match fragment {
                    LineFragment::Text { text } => text.trim_end_matches('\n').len(),
                    LineFragment::Element { len_utf8, .. } | LineFragment::Tab { len_utf8, .. } => {
                        *len_utf8
                    }
                };
                if len > 0 {
                    push_measured_run(&mut runs, &mut sizes, font, size, len);
                }
            }
            self.measure_directional_advances(line, &runs, &sizes, &fixed_advances, advances);
        }
        MeasuredTabRow((!tabs.is_empty()).then(|| tabs.into()))
    }

    fn measure_long_row_tabs(
        &mut self,
        fragments: &mut [LineFragment],
        grid: Pixels,
    ) -> MeasuredTabRow {
        let Some(last_tab) = fragments
            .iter()
            .rposition(|fragment| matches!(fragment, LineFragment::Tab { .. }))
        else {
            return MeasuredTabRow::default();
        };
        let mut tabs = Vec::new();
        let mut x = Pixels::ZERO;
        let mut column = 0;
        for (fragment, &font) in fragments[..=last_tab].iter_mut().zip(&self.fragment_fonts) {
            match fragment {
                LineFragment::Text { text } => {
                    x += text
                        .chars()
                        .map(|ch| {
                            scalar_width(
                                &self.text_system,
                                &mut self.cached_scalar_widths,
                                font,
                                ch,
                            )
                        })
                        .sum::<Pixels>();
                    column += text.len();
                }
                LineFragment::Element { width, len_utf8 } => {
                    x += *width;
                    column += *len_utf8;
                }
                LineFragment::Tab { width, len_utf8 } => {
                    *width = tab_advance(x, grid);
                    tabs.push((column as u32, *width));
                    x += *width;
                    column += *len_utf8;
                }
            }
        }
        MeasuredTabRow(Some(tabs.into()))
    }

    fn scalar_advances<'a>(
        &'a mut self,
        fragments: &'a [LineFragment],
    ) -> impl FnMut(usize, char) -> Option<Pixels> + 'a {
        let mut font = (self.font_id, self.font_size);
        let mut end = 0;
        let mut fragments = fragments.iter().zip(&self.fragment_fonts);
        let text_system = &self.text_system;
        let cache = &mut self.cached_scalar_widths;
        move |offset, ch| {
            while offset >= end {
                let (fragment, &next_font) = fragments.next()?;
                end += match fragment {
                    LineFragment::Text { text } => text.len(),
                    LineFragment::Element { len_utf8, .. } | LineFragment::Tab { len_utf8, .. } => {
                        *len_utf8
                    }
                };
                font = next_font;
            }
            Some(scalar_width(text_system, cache, font, ch))
        }
    }

    fn measure_text(
        &self,
        text: &str,
        runs: &[FontRun],
        sizes: &[Pixels],
        advances: &mut [Pixels],
    ) -> Pixels {
        if text.is_empty() {
            return Pixels::ZERO;
        }
        if let Some(width) = self.measure_directional_advances(text, runs, sizes, &[], advances) {
            return width;
        }
        let layout = self
            .text_system
            .measure_line_with_sizes(text, self.font_size, runs, sizes);
        let mut previous = (0, Pixels::ZERO);
        let mut glyphs = layout.runs.iter().flat_map(|run| &run.glyphs).peekable();
        // The same cluster advances as the shaped line are usable when the native
        // positions increase in logical order. Do not reorder bidirectional glyphs.
        let usable = glyphs.peek().is_some()
            && glyphs.all(|glyph| {
                let (index, x) = (glyph.index, glyph.position.x);
                if index == previous.0 {
                    return true;
                }
                if index < previous.0
                    || index >= text.len()
                    || !text.is_char_boundary(index)
                    || x < previous.1
                    || !f32::from(x).is_finite()
                {
                    return false;
                }
                advances[previous.0] = x - previous.1;
                previous = (index, x);
                true
            });
        let valid_width = f32::from(layout.width).is_finite() && layout.width >= Pixels::ZERO;
        if usable && valid_width && layout.width >= previous.1 {
            advances[previous.0] = layout.width - previous.1;
            return layout.width;
        }

        let mut offset = 0;
        let mut width = Pixels::ZERO;
        for (run, &size) in runs.iter().zip(sizes) {
            let end = offset + run.len;
            for (index, c) in text[offset..end].char_indices() {
                let advance = self.text_system.layout_width(run.font_id, size, c);
                advances[offset + index] = advance;
                width += advance;
            }
            offset = end;
        }
        // Tab stops need the native segment total even when its glyph order
        // cannot provide logical per-character wrapping advances.
        if valid_width { layout.width } else { width }
    }

    fn measure_directional_advances(
        &self,
        text: &str,
        runs: &[FontRun],
        sizes: &[Pixels],
        fixed_advances: &[FixedAdvance],
        advances: &mut [Pixels],
    ) -> Option<Pixels> {
        let direction = self.text_direction?;
        if text.is_ascii() {
            return None;
        }
        let layout = self.text_system.measure_directional_line(
            text,
            self.font_size,
            runs,
            sizes,
            fixed_advances,
            direction,
        )?;
        let width = layout
            .logical_advances()
            .map(|(_, width)| width)
            .sum::<Pixels>();
        if !f32::from(width).is_finite() || (layout.width - width).abs() > px(0.25) {
            return None;
        }
        advances.fill(Pixels::ZERO);
        for (index, width) in layout.logical_advances() {
            advances[index] += width;
        }
        Some(layout.width)
    }
}

fn push_measured_run(
    runs: &mut Vec<FontRun>,
    sizes: &mut Vec<Pixels>,
    font_id: FontId,
    size: Pixels,
    len: usize,
) {
    if let Some(run) = runs.last_mut()
        && run.font_id == font_id
        && sizes.last() == Some(&size)
    {
        run.len += len;
    } else {
        runs.push(FontRun { len, font_id });
        sizes.push(size);
    }
}

fn scalar_width(
    text_system: &TextSystem,
    cache: &mut ScalarWidthCache,
    (font, size): (FontId, Pixels),
    ch: char,
) -> Pixels {
    let key = (font, size, ch);
    if let Some(&width) = cache.widths.get(&key) {
        return width;
    }
    if let Some((recent, width)) = cache.last_overflow
        && recent == key
    {
        return width;
    }
    let width = text_system.layout_width(font, size, ch);
    if cache.widths.len() < MAX_SCALAR_WIDTHS {
        cache.widths.insert(key, width);
    } else {
        cache.last_overflow = Some((key, width));
    }
    width
}

fn tab_advance(x: Pixels, grid: Pixels) -> Pixels {
    // Scintilla adds two pixels before choosing the next stop.
    if grid > Pixels::ZERO && f32::from(grid).is_finite() && f32::from(x).is_finite() {
        let current = f64::from(f32::from(x));
        let grid = f64::from(f32::from(grid));
        px((grid * (((current + 2.) / grid).floor() + 1.) - current) as f32)
    } else {
        Pixels::ZERO
    }
}

pub struct WrapChunks<'a> {
    input_chunks: tab_map::TabChunks<'a>,
    input_chunk: Chunk<'a>,
    output_position: WrapPoint,
    max_output_row: WrapRow,
    transforms: Cursor<'a, 'static, Transform, Dimensions<WrapPoint, TabPoint>>,
    snapshot: &'a WrapSnapshot,
}

#[derive(Clone)]
pub struct WrapRows<'a> {
    input_buffer_rows: FoldRows<'a>,
    input_buffer_row: RowInfo,
    output_row: WrapRow,
    soft_wrapped: bool,
    max_output_row: WrapRow,
    transforms: Cursor<'a, 'static, Transform, Dimensions<WrapPoint, TabPoint>>,
}

impl WrapRows<'_> {
    #[ztracing::instrument(skip_all)]
    pub(crate) fn seek(&mut self, start_row: WrapRow) {
        self.transforms
            .seek(&WrapPoint::new(start_row, 0), Bias::Left);
        let mut input_row = self.transforms.start().1.row();
        if self.transforms.item().is_some_and(|t| t.is_isomorphic()) {
            input_row += (start_row - self.transforms.start().0.row()).0;
        }
        self.soft_wrapped = self.transforms.item().is_some_and(|t| !t.is_isomorphic());
        self.input_buffer_rows.seek(input_row);
        self.input_buffer_row = self.input_buffer_rows.next().unwrap();
        self.output_row = start_row;
    }
}

impl WrapMap {
    #[ztracing::instrument(skip_all)]
    pub fn new(
        tab_snapshot: TabSnapshot,
        font: Font,
        font_size: Pixels,
        wrap_width: Option<Pixels>,
        cx: &mut App,
    ) -> (Entity<Self>, WrapSnapshot) {
        let handle = cx.new(|cx| {
            let mut this = Self {
                font_with_size: (font, font_size),
                wrap_width: None,
                soft_wrap_indent: SoftWrapIndent::default(),
                pending_edits: Default::default(),
                interpolated_edits: Default::default(),
                edits_since_sync: Default::default(),
                snapshot: WrapSnapshot::new(tab_snapshot),
                background_task: None,
                lexer_metrics: None,
                text_direction: None,
            };
            this.set_wrap_width(wrap_width, cx);
            mem::take(&mut this.edits_since_sync);
            this
        });
        let snapshot = handle.read(cx).snapshot.clone();
        (handle, snapshot)
    }

    pub fn is_rewrapping(&self) -> bool {
        self.background_task.is_some() || (self.measures_rows() && self.snapshot.interpolated)
    }

    fn measures_rows(&self) -> bool {
        self.wrap_width.is_some() || self.lexer_metrics.is_some() || self.text_direction.is_some()
    }

    #[ztracing::instrument(skip_all)]
    pub fn sync(
        &mut self,
        tab_snapshot: TabSnapshot,
        edits: Vec<TabEdit>,
        cx: &mut Context<Self>,
    ) -> (WrapSnapshot, WrapPatch) {
        if self.measures_rows() {
            self.pending_edits.push_back((tab_snapshot, edits));
            self.flush_edits(cx);
        } else {
            self.edits_since_sync = self
                .edits_since_sync
                .compose(self.snapshot.interpolate(tab_snapshot, &edits));
            self.snapshot.interpolated = false;
        }

        debug_assert!(
            self.background_task.is_some() || !self.measures_rows() || !self.snapshot.interpolated,
            "an interpolated snapshot must always have a background task rewrapping it, \
             otherwise is_rewrapping never settles and frozen scrollbar ranges leak"
        );
        (self.snapshot.clone(), mem::take(&mut self.edits_since_sync))
    }

    #[ztracing::instrument(skip_all)]
    pub fn set_font_with_size(
        &mut self,
        font: Font,
        font_size: Pixels,
        cx: &mut Context<Self>,
    ) -> bool {
        let font_with_size = (font, font_size);

        if font_with_size == self.font_with_size {
            false
        } else {
            self.font_with_size = font_with_size;
            self.rewrap(cx);
            true
        }
    }

    #[ztracing::instrument(skip_all)]
    pub fn set_wrap_width(&mut self, wrap_width: Option<Pixels>, cx: &mut Context<Self>) -> bool {
        if wrap_width == self.wrap_width {
            return false;
        }

        self.wrap_width = wrap_width;
        self.rewrap(cx);
        true
    }

    #[ztracing::instrument(skip_all)]
    pub fn set_soft_wrap_indent(&mut self, indent: SoftWrapIndent, cx: &mut Context<Self>) -> bool {
        if indent == self.soft_wrap_indent {
            return false;
        }

        self.soft_wrap_indent = indent;
        self.rewrap(cx);
        true
    }

    fn indent_adjustment(&self, tab_size: NonZeroU32) -> IndentAdjustment {
        indent_adjustment_for(self.soft_wrap_indent, tab_size)
    }

    pub(super) fn set_text_direction(
        &mut self,
        direction: Option<TextDirection>,
        cx: &mut Context<Self>,
    ) {
        if self.text_direction != direction {
            self.text_direction = direction;
            self.rewrap(cx);
        }
    }

    pub(super) fn set_lexer_metrics(
        &mut self,
        metrics: Option<Arc<LexerStyleSnapshot>>,
        cx: &mut Context<Self>,
    ) {
        match (&self.lexer_metrics, &metrics) {
            (None, None) => return,
            (Some(current), Some(next)) if Arc::ptr_eq(current, next) => return,
            _ => {}
        }
        self.lexer_metrics = metrics;
        self.rewrap(cx);
    }

    pub(super) fn published_lexer_styles(&self) -> Option<&LexerStyleSnapshot> {
        self.snapshot.lexer_metrics.as_deref()
    }

    #[ztracing::instrument(skip_all)]
    fn rewrap(&mut self, cx: &mut Context<Self>) {
        self.background_task.take();
        self.interpolated_edits.clear();
        self.pending_edits.clear();

        if self.measures_rows() {
            let wrap_width = self.wrap_width;
            let mut new_snapshot = self.snapshot.clone();

            let text_system = cx.text_system();
            let (font, font_size) = self.font_with_size.clone();
            let mut fragment_builder = LineFragmentBuilder::new(
                text_system.clone(),
                &font,
                font_size,
                self.lexer_metrics.clone(),
                self.text_direction,
            );
            let mut line_wrapper = text_system.line_wrapper(font, font_size);
            let tab_snapshot = new_snapshot.tab_snapshot.clone();
            let total_rows = tab_snapshot.max_point().row() as usize + 1;
            let range = TabPoint::zero()..tab_snapshot.max_point();
            let tab_edits = [TabEdit {
                old: range.clone(),
                new: range,
            }];

            if total_rows < WRAP_YIELD_ROW_INTERVAL {
                let edits = gpui::block_on(new_snapshot.update(
                    tab_snapshot.clone(),
                    &tab_edits,
                    wrap_width,
                    self.indent_adjustment(tab_snapshot.tab_size),
                    &mut line_wrapper,
                    &mut fragment_builder,
                ));
                self.snapshot = new_snapshot;
                self.edits_since_sync = self.edits_since_sync.compose(&edits);
            } else {
                let indent_adjustment = self.indent_adjustment(tab_snapshot.tab_size);
                let task = cx.background_spawn(async move {
                    let edits = new_snapshot
                        .update(
                            tab_snapshot,
                            &tab_edits,
                            wrap_width,
                            indent_adjustment,
                            &mut line_wrapper,
                            &mut fragment_builder,
                        )
                        .await;
                    (new_snapshot, edits)
                });

                match cx
                    .foreground_executor()
                    .block_with_timeout(Duration::from_millis(5), task)
                {
                    Ok((snapshot, edits)) => {
                        self.snapshot = snapshot;
                        self.edits_since_sync = self.edits_since_sync.compose(&edits);
                    }
                    Err(wrap_task) => {
                        self.background_task = Some(cx.spawn(async move |this, cx| {
                            let (snapshot, edits) = wrap_task.await;
                            this.update(cx, |this, cx| {
                                this.snapshot = snapshot;
                                this.edits_since_sync = this
                                    .edits_since_sync
                                    .compose(mem::take(&mut this.interpolated_edits).invert())
                                    .compose(&edits);
                                this.background_task = None;
                                this.flush_edits(cx);
                                cx.notify();
                            })
                            .ok();
                        }));
                    }
                }
            }
        } else {
            self.snapshot.lexer_metrics = self.lexer_metrics.clone();
            self.snapshot.tab_advances = None;
            let old_rows = self.snapshot.transforms.summary().output.lines.row + 1;
            self.snapshot.transforms = SumTree::default();
            let summary = self.snapshot.tab_snapshot.text_summary();
            if !summary.lines.is_zero() {
                self.snapshot
                    .transforms
                    .push(Transform::isomorphic(summary), ());
            }
            let new_rows = self.snapshot.transforms.summary().output.lines.row + 1;
            self.snapshot.interpolated = false;
            self.edits_since_sync = self.edits_since_sync.compose(Patch::new(vec![WrapEdit {
                old: WrapRow(0)..WrapRow(old_rows),
                new: WrapRow(0)..WrapRow(new_rows),
            }]));
        }
    }

    #[ztracing::instrument(skip_all)]
    fn flush_edits(&mut self, cx: &mut Context<Self>) {
        if !self.snapshot.interpolated {
            let mut to_remove_len = 0;
            for (tab_snapshot, _) in &self.pending_edits {
                if tab_snapshot.version <= self.snapshot.tab_snapshot.version {
                    to_remove_len += 1;
                } else {
                    break;
                }
            }
            self.pending_edits.drain(..to_remove_len);
        }

        if self.pending_edits.is_empty() {
            return;
        }

        if self.measures_rows() && self.background_task.is_none() {
            let wrap_width = self.wrap_width;
            let pending_edits = self.pending_edits.clone();
            let mut snapshot = self.snapshot.clone();
            let text_system = cx.text_system().clone();
            let (font, font_size) = self.font_with_size.clone();
            let mut fragment_builder = LineFragmentBuilder::new(
                text_system.clone(),
                &font,
                font_size,
                self.lexer_metrics.clone(),
                self.text_direction,
            );
            let mut line_wrapper = text_system.line_wrapper(font, font_size);

            let update_passes = pending_edits.len();
            let total_new_rows = pending_edits
                .iter()
                .flat_map(|(_, tab_edits)| tab_edits.iter())
                .map(|edit| (edit.new.end.row().saturating_sub(edit.new.start.row()) + 1) as usize)
                .sum::<usize>();
            if update_passes + total_new_rows < WRAP_YIELD_ROW_INTERVAL {
                let mut wrap_edits = Patch::default();
                for (tab_snapshot, tab_edits) in pending_edits {
                    let indent_adjustment = self.indent_adjustment(tab_snapshot.tab_size);
                    let edits = gpui::block_on(snapshot.update(
                        tab_snapshot,
                        &tab_edits,
                        wrap_width,
                        indent_adjustment,
                        &mut line_wrapper,
                        &mut fragment_builder,
                    ));
                    wrap_edits = wrap_edits.compose(&edits);
                }
                self.snapshot = snapshot;
                self.edits_since_sync = self.edits_since_sync.compose(&wrap_edits);
            } else {
                let soft_wrap_indent = self.soft_wrap_indent;
                let update_task = cx.background_spawn(async move {
                    let mut edits = Patch::default();
                    for (tab_snapshot, tab_edits) in pending_edits {
                        let indent_adjustment =
                            indent_adjustment_for(soft_wrap_indent, tab_snapshot.tab_size);
                        let wrap_edits = snapshot
                            .update(
                                tab_snapshot,
                                &tab_edits,
                                wrap_width,
                                indent_adjustment,
                                &mut line_wrapper,
                                &mut fragment_builder,
                            )
                            .await;
                        edits = edits.compose(&wrap_edits);
                    }
                    (snapshot, edits)
                });

                match cx
                    .foreground_executor()
                    .block_with_timeout(Duration::from_millis(1), update_task)
                {
                    Ok((snapshot, output_edits)) => {
                        self.snapshot = snapshot;
                        self.edits_since_sync = self.edits_since_sync.compose(&output_edits);
                    }
                    Err(update_task) => {
                        self.background_task = Some(cx.spawn(async move |this, cx| {
                            let (snapshot, edits) = update_task.await;
                            this.update(cx, |this, cx| {
                                this.snapshot = snapshot;
                                this.edits_since_sync = this
                                    .edits_since_sync
                                    .compose(mem::take(&mut this.interpolated_edits).invert())
                                    .compose(&edits);
                                this.background_task = None;
                                this.flush_edits(cx);
                                cx.notify();
                            })
                            .ok();
                        }));
                    }
                }
            }
        }

        let was_interpolated = self.snapshot.interpolated;
        let mut to_remove_len = 0;
        for (tab_snapshot, edits) in &self.pending_edits {
            if tab_snapshot.version <= self.snapshot.tab_snapshot.version {
                to_remove_len += 1;
            } else {
                let interpolated_edits = self.snapshot.interpolate(tab_snapshot.clone(), edits);
                self.edits_since_sync = self.edits_since_sync.compose(&interpolated_edits);
                self.interpolated_edits = self.interpolated_edits.compose(&interpolated_edits);
            }
        }

        if !was_interpolated {
            self.pending_edits.drain(..to_remove_len);
        }
    }
}

impl WrapSnapshot {
    #[ztracing::instrument(skip_all)]
    fn new(tab_snapshot: TabSnapshot) -> Self {
        let mut transforms = SumTree::default();
        let extent = tab_snapshot.text_summary();
        if !extent.lines.is_zero() {
            transforms.push(Transform::isomorphic(extent), ());
        }
        Self {
            transforms,
            tab_snapshot,
            lexer_metrics: None,
            tab_advances: None,
            interpolated: true,
        }
    }

    pub(super) fn measured_font_size(&self) -> Option<Pixels> {
        self.tab_advances.as_ref().map(|tabs| tabs.font_size)
    }

    #[ztracing::instrument(skip_all)]
    fn interpolate(&mut self, new_tab_snapshot: TabSnapshot, tab_edits: &[TabEdit]) -> WrapPatch {
        let mut whole_row_edits = Vec::new();
        let tab_advances = self.tab_advances.as_ref().map(|old_tabs| {
            let mut cursor = old_tabs.rows.cursor::<TabRowCount>(());
            let mut tabs = SumTree::default();
            for edit in edited_rows(tab_edits) {
                // A change before a tab can move every later tab on that physical row.
                whole_row_edits.push(TabEdit {
                    old: TabPoint::new(edit.old_rows.start, 0)
                        ..TabPoint::new(edit.old_rows.end, 0).min(self.tab_snapshot.max_point()),
                    new: TabPoint::new(edit.new_rows.start, 0)
                        ..TabPoint::new(edit.new_rows.end, 0).min(new_tab_snapshot.max_point()),
                });
                tabs.append(
                    cursor.slice(&TabRowCount(edit.old_rows.start), Bias::Right),
                    (),
                );
                cursor.seek_forward(&TabRowCount(edit.old_rows.end), Bias::Right);
                tabs.extend(edit.new_rows.map(|_| MeasuredTabRow::default()), ());
            }
            tabs.append(cursor.suffix(), ());
            MeasuredTabs {
                rows: tabs,
                font_size: old_tabs.font_size,
            }
        });
        let tab_edits = if tab_advances.is_some() {
            whole_row_edits.as_slice()
        } else {
            tab_edits
        };
        let mut new_transforms;
        if tab_edits.is_empty() {
            new_transforms = self.transforms.clone();
        } else if !self.transforms.summary().has_wraps()
            && !new_tab_snapshot.text_summary().lines.is_zero()
        {
            // Fast path: without existing wraps, interpolation is a passthrough over the new tab snapshot.
            new_transforms = SumTree::default();
            new_transforms.push(Transform::isomorphic(new_tab_snapshot.text_summary()), ());
        } else {
            let mut old_cursor = self.transforms.cursor::<TabPoint>(());

            let mut tab_edits_iter = tab_edits.iter().peekable();
            new_transforms =
                old_cursor.slice(&tab_edits_iter.peek().unwrap().old.start, Bias::Right);

            while let Some(edit) = tab_edits_iter.next() {
                if edit.new.start > TabPoint::from(new_transforms.summary().input.lines) {
                    let summary = new_tab_snapshot.text_summary_for_range(
                        TabPoint::from(new_transforms.summary().input.lines)..edit.new.start,
                    );
                    new_transforms.push_or_extend(Transform::isomorphic(summary));
                }

                if !edit.new.is_empty() {
                    new_transforms.push_or_extend(Transform::isomorphic(
                        new_tab_snapshot.text_summary_for_range(edit.new.clone()),
                    ));
                }

                old_cursor.seek_forward(&edit.old.end, Bias::Right);
                if let Some(next_edit) = tab_edits_iter.peek() {
                    if next_edit.old.start > old_cursor.end() {
                        if old_cursor.end() > edit.old.end {
                            let summary = self
                                .tab_snapshot
                                .text_summary_for_range(edit.old.end..old_cursor.end());
                            new_transforms.push_or_extend(Transform::isomorphic(summary));
                        }

                        old_cursor.next();
                        new_transforms
                            .append(old_cursor.slice(&next_edit.old.start, Bias::Right), ());
                    }
                } else {
                    if old_cursor.end() > edit.old.end {
                        let summary = self
                            .tab_snapshot
                            .text_summary_for_range(edit.old.end..old_cursor.end());
                        new_transforms.push_or_extend(Transform::isomorphic(summary));
                    }
                    old_cursor.next();
                    new_transforms.append(old_cursor.suffix(), ());
                }
            }
        }

        let lexer_metrics = self.lexer_metrics.clone();
        let old_snapshot = mem::replace(
            self,
            WrapSnapshot {
                tab_snapshot: new_tab_snapshot,
                transforms: new_transforms,
                lexer_metrics,
                tab_advances,
                interpolated: true,
            },
        );
        self.check_invariants();
        old_snapshot.compute_edits(tab_edits, self)
    }

    #[ztracing::instrument(skip_all)]
    async fn update(
        &mut self,
        new_tab_snapshot: TabSnapshot,
        tab_edits: &[TabEdit],
        wrap_width: Option<Pixels>,
        indent_adjustment: IndentAdjustment,
        line_wrapper: &mut LineWrapper,
        fragment_builder: &mut LineFragmentBuilder,
    ) -> WrapPatch {
        let row_edits = edited_rows(tab_edits);
        let mut new_transforms;
        let lexer_metrics = fragment_builder.lexer_metrics.clone();
        let mut tab_advances = fragment_builder.retains_advances().then(SumTree::default);
        let mut old_tab_rows = self
            .tab_advances
            .as_ref()
            .map(|tabs| tabs.rows.cursor::<TabRowCount>(()));
        if row_edits.is_empty() {
            new_transforms = self.transforms.clone();
        } else {
            let mut row_edits = row_edits.into_iter().peekable();
            let mut old_cursor = self.transforms.cursor::<TabPoint>(());

            new_transforms = old_cursor.slice(
                &TabPoint::new(row_edits.peek().unwrap().old_rows.start, 0),
                Bias::Right,
            );

            while let Some(edit) = row_edits.next() {
                if let Some((new, old)) = tab_advances.as_mut().zip(old_tab_rows.as_mut()) {
                    new.append(
                        old.slice(&TabRowCount(edit.old_rows.start), Bias::Right),
                        (),
                    );
                    old.seek_forward(&TabRowCount(edit.old_rows.end), Bias::Right);
                }
                if edit.new_rows.start > new_transforms.summary().input.lines.row {
                    let summary = new_tab_snapshot.text_summary_for_range(
                        TabPoint(new_transforms.summary().input.lines)
                            ..TabPoint::new(edit.new_rows.start, 0),
                    );
                    new_transforms.push_or_extend(Transform::isomorphic(summary));
                }

                let mut line = String::new();
                let mut line_fragments = Vec::new();
                let mut advances = Vec::new();
                let mut remaining = None;
                let highlights = lexer_metrics
                    .as_ref()
                    .map_or_else(Highlights::default, |lexer| Highlights {
                        text_highlights: Some(&lexer.highlights),
                        text_highlight_fonts: Some(&lexer.fonts),
                        ..Highlights::default()
                    });
                let end = if fragment_builder.retains_advances() {
                    TabPoint::new(edit.new_rows.end, 0).min(new_tab_snapshot.max_point())
                } else {
                    new_tab_snapshot.max_point()
                };
                let mut chunks = new_tab_snapshot.chunks(
                    TabPoint::new(edit.new_rows.start, 0)..end,
                    LanguageAwareStyling {
                        tree_sitter: false,
                        diagnostics: false,
                    },
                    highlights,
                );
                let mut edit_transforms = Vec::<Transform>::new();
                for (i, _) in (edit.new_rows.start..edit.new_rows.end).enumerate() {
                    while let Some(chunk) = remaining.take().or_else(|| chunks.next()) {
                        if let Some(ix) = chunk.text.find('\n') {
                            let (prefix, suffix) = chunk.text.split_at(ix + 1);
                            fragment_builder.push_chunk(&mut line_fragments, &chunk, prefix, None);
                            line.push_str(prefix);
                            remaining = Some(Chunk {
                                text: suffix,
                                ..chunk
                            });
                            break;
                        } else {
                            let width = chunk.renderer.as_ref().and_then(|r| r.measured_width);
                            fragment_builder.push_chunk(
                                &mut line_fragments,
                                &chunk,
                                chunk.text,
                                width,
                            );
                            line.push_str(chunk.text);
                        }
                    }

                    let content = line.strip_suffix('\n').unwrap_or(line.as_str());
                    let tabs = fragment_builder.measure_line(
                        content,
                        &mut line_fragments,
                        new_tab_snapshot.tab_size,
                        &mut advances,
                    );
                    if let Some(rows) = &mut tab_advances {
                        rows.push(tabs, ());
                    }
                    let mut prev_boundary_ix = 0;
                    if let Some(wrap_width) = wrap_width {
                        let mut scalar_width = fragment_builder.scalar_advances(&line_fragments);
                        let advance = |offset, ch| {
                            if content.len() > MAX_SHAPED_ROW_BYTES {
                                scalar_width(offset, ch)
                            } else {
                                advances.get(offset).copied()
                            }
                        };
                        for boundary in line_wrapper.wrap_line_with_advances(
                            &line_fragments,
                            wrap_width,
                            indent_adjustment,
                            advance,
                        ) {
                            let wrapped = &line[prev_boundary_ix..boundary.ix];
                            push_isomorphic(&mut edit_transforms, TextSummary::from(wrapped));
                            edit_transforms.push(Transform::wrap(boundary.next_indent));
                            prev_boundary_ix = boundary.ix;
                        }
                    }

                    if prev_boundary_ix < line.len() {
                        push_isomorphic(
                            &mut edit_transforms,
                            TextSummary::from(&line[prev_boundary_ix..]),
                        );
                    }

                    line.clear();
                    line_fragments.clear();
                    fragment_builder.fragment_fonts.clear();
                    if i % WRAP_YIELD_ROW_INTERVAL == WRAP_YIELD_ROW_INTERVAL - 1 {
                        yield_now().await;
                    }
                }

                let mut edit_transforms = edit_transforms.into_iter();
                if let Some(transform) = edit_transforms.next() {
                    new_transforms.push_or_extend(transform);
                }
                new_transforms.extend(edit_transforms, ());

                old_cursor.seek_forward(&TabPoint::new(edit.old_rows.end, 0), Bias::Right);
                if let Some(next_edit) = row_edits.peek() {
                    if next_edit.old_rows.start > old_cursor.end().row() {
                        if old_cursor.end() > TabPoint::new(edit.old_rows.end, 0) {
                            let summary = self.tab_snapshot.text_summary_for_range(
                                TabPoint::new(edit.old_rows.end, 0)..old_cursor.end(),
                            );
                            new_transforms.push_or_extend(Transform::isomorphic(summary));
                        }
                        old_cursor.next();
                        new_transforms.append(
                            old_cursor
                                .slice(&TabPoint::new(next_edit.old_rows.start, 0), Bias::Right),
                            (),
                        );
                    }
                    yield_now().await;
                } else {
                    if old_cursor.end() > TabPoint::new(edit.old_rows.end, 0) {
                        let summary = self.tab_snapshot.text_summary_for_range(
                            TabPoint::new(edit.old_rows.end, 0)..old_cursor.end(),
                        );
                        new_transforms.push_or_extend(Transform::isomorphic(summary));
                    }
                    old_cursor.next();
                    new_transforms.append(old_cursor.suffix(), ());
                }
            }
        }

        if let Some((new, mut old)) = tab_advances.as_mut().zip(old_tab_rows) {
            new.append(old.suffix(), ());
        }
        let old_snapshot = mem::replace(
            self,
            WrapSnapshot {
                tab_snapshot: new_tab_snapshot,
                transforms: new_transforms,
                lexer_metrics,
                tab_advances: tab_advances.map(|rows| MeasuredTabs {
                    rows,
                    font_size: fragment_builder.font_size,
                }),
                interpolated: false,
            },
        );
        self.check_invariants();
        old_snapshot.compute_edits(tab_edits, self)
    }

    #[ztracing::instrument(skip_all)]
    fn compute_edits(&self, tab_edits: &[TabEdit], new_snapshot: &WrapSnapshot) -> WrapPatch {
        let mut wrap_edits = Vec::with_capacity(tab_edits.len());
        let mut old_cursor = self.transforms.cursor::<TransformSummary>(());
        let mut new_cursor = new_snapshot.transforms.cursor::<TransformSummary>(());
        for mut tab_edit in tab_edits.iter().cloned() {
            tab_edit.old.start.0.column = 0;
            tab_edit.old.end.0 += Point::new(1, 0);
            tab_edit.new.start.0.column = 0;
            tab_edit.new.end.0 += Point::new(1, 0);

            old_cursor.seek(&tab_edit.old.start, Bias::Right);
            let mut old_start = old_cursor.start().output.lines;
            old_start += tab_edit.old.start.0 - old_cursor.start().input.lines;

            old_cursor.seek_forward(&tab_edit.old.end, Bias::Right);
            let mut old_end = old_cursor.start().output.lines;
            old_end += tab_edit.old.end.0 - old_cursor.start().input.lines;

            new_cursor.seek(&tab_edit.new.start, Bias::Right);
            let mut new_start = new_cursor.start().output.lines;
            new_start += tab_edit.new.start.0 - new_cursor.start().input.lines;

            new_cursor.seek_forward(&tab_edit.new.end, Bias::Right);
            let mut new_end = new_cursor.start().output.lines;
            new_end += tab_edit.new.end.0 - new_cursor.start().input.lines;

            wrap_edits.push(WrapEdit {
                old: WrapRow(old_start.row)..WrapRow(old_end.row),
                new: WrapRow(new_start.row)..WrapRow(new_end.row),
            });
        }

        wrap_edits = consolidate_wrap_edits(wrap_edits);
        Patch::new(wrap_edits)
    }

    #[ztracing::instrument(skip_all)]
    pub(crate) fn chunks<'a>(
        &'a self,
        rows: Range<WrapRow>,
        language_aware: LanguageAwareStyling,
        highlights: Highlights<'a>,
    ) -> WrapChunks<'a> {
        let output_start = WrapPoint::new(rows.start, 0);
        let output_end = WrapPoint::new(rows.end, 0);
        let mut transforms = self
            .transforms
            .cursor::<Dimensions<WrapPoint, TabPoint>>(());
        transforms.seek(&output_start, Bias::Right);
        let mut input_start = TabPoint(transforms.start().1.0);
        if transforms.item().is_some_and(|t| t.is_isomorphic()) {
            input_start.0 += output_start.0 - transforms.start().0.0;
        }
        let input_end = self.to_tab_point(output_end);
        let max_point = self.tab_snapshot.max_point();
        let input_start = input_start.min(max_point);
        let input_end = input_end.min(max_point);
        WrapChunks {
            input_chunks: self.tab_snapshot.chunks(
                input_start..input_end,
                language_aware,
                highlights,
            ),
            input_chunk: Default::default(),
            output_position: output_start,
            max_output_row: rows.end,
            transforms,
            snapshot: self,
        }
    }

    #[ztracing::instrument(skip_all)]
    pub fn max_point(&self) -> WrapPoint {
        WrapPoint(self.transforms.summary().output.lines)
    }

    #[ztracing::instrument(skip_all)]
    pub fn line_len(&self, row: WrapRow) -> u32 {
        let (start, _, item) = self.transforms.find::<Dimensions<WrapPoint, TabPoint>, _>(
            (),
            &WrapPoint::new(row + WrapRow(1), 0),
            Bias::Left,
        );
        if item.is_some_and(|transform| transform.is_isomorphic()) {
            let overshoot = row - start.0.row();
            let tab_row = start.1.row() + overshoot.0;
            let tab_line_len = self.tab_snapshot.line_len(tab_row);
            if overshoot.0 == 0 {
                start.0.column() + (tab_line_len - start.1.column())
            } else {
                tab_line_len
            }
        } else {
            start.0.column()
        }
    }

    #[ztracing::instrument(skip_all, fields(rows))]
    pub fn text_summary_for_range(&self, rows: Range<WrapRow>) -> TextSummary {
        let mut summary = TextSummary::default();

        let start = WrapPoint::new(rows.start, 0);
        let end = WrapPoint::new(rows.end, 0);

        let mut cursor = self
            .transforms
            .cursor::<Dimensions<WrapPoint, TabPoint>>(());
        cursor.seek(&start, Bias::Right);
        if let Some(transform) = cursor.item() {
            let start_in_transform = start.0 - cursor.start().0.0;
            let end_in_transform = cmp::min(end, cursor.end().0).0 - cursor.start().0.0;
            if transform.is_isomorphic() {
                let tab_start = TabPoint(cursor.start().1.0 + start_in_transform);
                let tab_end = TabPoint(cursor.start().1.0 + end_in_transform);
                summary += &self.tab_snapshot.text_summary_for_range(tab_start..tab_end);
            } else {
                debug_assert_eq!(start_in_transform.row, end_in_transform.row);
                let indent_len = end_in_transform.column - start_in_transform.column;
                summary += &TextSummary {
                    lines: Point::new(0, indent_len),
                    first_line_chars: indent_len,
                    last_line_chars: indent_len,
                    longest_row: 0,
                    longest_row_chars: indent_len,
                };
            }

            cursor.next();
        }

        if rows.end > cursor.start().0.row() {
            summary += &cursor
                .summary::<_, TransformSummary>(&WrapPoint::new(rows.end, 0), Bias::Right)
                .output;

            if let Some(transform) = cursor.item() {
                let end_in_transform = end.0 - cursor.start().0.0;
                if transform.is_isomorphic() {
                    let char_start = cursor.start().1;
                    let char_end = TabPoint(char_start.0 + end_in_transform);
                    summary += &self
                        .tab_snapshot
                        .text_summary_for_range(char_start..char_end);
                } else {
                    debug_assert_eq!(end_in_transform, Point::new(1, 0));
                    summary += &TextSummary {
                        lines: Point::new(1, 0),
                        first_line_chars: 0,
                        last_line_chars: 0,
                        longest_row: 0,
                        longest_row_chars: 0,
                    };
                }
            }
        }

        summary
    }

    #[ztracing::instrument(skip_all)]
    pub fn soft_wrap_indent(&self, row: WrapRow) -> Option<u32> {
        let (.., item) = self.transforms.find::<WrapPoint, _>(
            (),
            &WrapPoint::new(row + WrapRow(1), 0),
            Bias::Left,
        );
        item.and_then(|transform| {
            if transform.is_isomorphic() {
                None
            } else {
                Some(transform.summary.output.lines.column)
            }
        })
    }

    #[ztracing::instrument(skip_all)]
    pub fn longest_row(&self) -> u32 {
        self.transforms.summary().output.longest_row
    }

    #[ztracing::instrument(skip_all)]
    pub fn row_infos(&self, start_row: WrapRow) -> WrapRows<'_> {
        let mut transforms = self
            .transforms
            .cursor::<Dimensions<WrapPoint, TabPoint>>(());
        transforms.seek(&WrapPoint::new(start_row, 0), Bias::Left);
        let mut input_row = transforms.start().1.row();
        if transforms.item().is_some_and(|t| t.is_isomorphic()) {
            input_row += (start_row - transforms.start().0.row()).0;
        }
        let soft_wrapped = transforms.item().is_some_and(|t| !t.is_isomorphic());
        let mut input_buffer_rows = self.tab_snapshot.rows(input_row);
        let input_buffer_row = input_buffer_rows.next().unwrap();
        WrapRows {
            transforms,
            input_buffer_row,
            input_buffer_rows,
            output_row: start_row,
            soft_wrapped,
            max_output_row: self.max_point().row(),
        }
    }

    #[ztracing::instrument(skip_all)]
    pub fn to_tab_point(&self, point: WrapPoint) -> TabPoint {
        let (start, _, item) =
            self.transforms
                .find::<Dimensions<WrapPoint, TabPoint>, _>((), &point, Bias::Right);
        let mut tab_point = start.1.0;
        if item.is_some_and(|t| t.is_isomorphic()) {
            tab_point += point.0 - start.0.0;
        }
        TabPoint(tab_point)
    }

    #[ztracing::instrument(skip_all)]
    pub fn to_point(&self, point: WrapPoint, bias: Bias) -> Point {
        self.tab_snapshot
            .tab_point_to_point(self.to_tab_point(point), bias)
    }

    #[ztracing::instrument(skip_all)]
    pub fn make_wrap_point(&self, point: Point, bias: Bias) -> WrapPoint {
        self.tab_point_to_wrap_point(self.tab_snapshot.point_to_tab_point(point, bias))
    }

    #[ztracing::instrument(skip_all)]
    pub fn tab_point_to_wrap_point(&self, point: TabPoint) -> WrapPoint {
        let (start, ..) =
            self.transforms
                .find::<Dimensions<TabPoint, WrapPoint>, _>((), &point, Bias::Right);
        WrapPoint(start.1.0 + (point.0 - start.0.0))
    }

    #[ztracing::instrument(skip_all)]
    pub fn wrap_point_cursor(&self) -> WrapPointCursor<'_> {
        WrapPointCursor {
            cursor: self
                .transforms
                .cursor::<Dimensions<TabPoint, WrapPoint>>(()),
        }
    }

    #[ztracing::instrument(skip_all)]
    pub fn clip_point(&self, mut point: WrapPoint, bias: Bias) -> WrapPoint {
        if bias == Bias::Left {
            let (start, _, item) = self
                .transforms
                .find::<WrapPoint, _>((), &point, Bias::Right);
            if item.is_some_and(|t| !t.is_isomorphic()) {
                point = start;
                *point.column_mut() -= 1;
            }
        }

        self.tab_point_to_wrap_point(self.tab_snapshot.clip_point(self.to_tab_point(point), bias))
    }

    /// Try to find a TabRow start that is also a WrapRow start
    /// Every TabRow start is a WrapRow start
    #[ztracing::instrument(skip_all, fields(point=?point))]
    pub fn prev_row_boundary(&self, point: WrapPoint) -> WrapRow {
        if self.transforms.is_empty() {
            return WrapRow(0);
        }

        let point = WrapPoint::new(point.row(), 0);

        let mut cursor = self
            .transforms
            .cursor::<Dimensions<WrapPoint, TabPoint>>(());

        cursor.seek(&point, Bias::Right);
        if cursor.item().is_none() {
            cursor.prev();
        }

        //                          real newline     fake          fake
        // text:      helloworldasldlfjasd\njdlasfalsk\naskdjfasdkfj\n
        // dimensions v       v           v            v            v
        // transforms |-------|-----NW----|-----W------|-----W------|
        // cursor    ^        ^^^^^^^^^^^^^                          ^
        //                               (^)           ^^^^^^^^^^^^^^
        // point:                                            ^
        // point(col_zero):                           (^)

        while let Some(transform) = cursor.item() {
            if transform.is_isomorphic() {
                // this transform only has real linefeeds
                let tab_summary = &transform.summary.input;
                // is the wrap just before the end of the transform a tab row?
                // thats only if this transform has at least one newline
                //
                // "this wrap row is a tab row" <=> self.to_tab_point(WrapPoint::new(wrap_row, 0)).column() == 0

                // Note on comparison:
                // We have code that relies on this to be row > 1
                // It should work with row >= 1 but it does not :(
                //
                // That means that if every line is wrapped we walk back all the
                // way to the start. Which invalidates the entire state triggering
                // a full re-render.
                if tab_summary.lines.row > 1 {
                    let wrap_point_at_end = cursor.end().0.row();
                    return cmp::min(wrap_point_at_end - RowDelta(1), point.row());
                } else if cursor.start().1.column() == 0 {
                    return cmp::min(cursor.end().0.row(), point.row());
                }
            }

            cursor.prev();
        }

        WrapRow(0)
    }

    #[ztracing::instrument(skip_all)]
    pub fn next_row_boundary(&self, mut point: WrapPoint) -> Option<WrapRow> {
        point.0 += Point::new(1, 0);

        let mut cursor = self
            .transforms
            .cursor::<Dimensions<WrapPoint, TabPoint>>(());
        cursor.seek(&point, Bias::Right);
        while let Some(transform) = cursor.item() {
            if transform.is_isomorphic() && cursor.start().1.column() == 0 {
                return Some(cmp::max(cursor.start().0.row(), point.row()));
            } else {
                cursor.next();
            }
        }

        None
    }

    #[cfg(test)]
    pub fn text(&self) -> String {
        self.text_chunks(WrapRow(0)).collect()
    }

    #[cfg(test)]
    pub fn text_chunks(&self, wrap_row: WrapRow) -> impl Iterator<Item = &str> {
        self.chunks(
            wrap_row..self.max_point().row() + WrapRow(1),
            LanguageAwareStyling {
                tree_sitter: false,
                diagnostics: false,
            },
            Highlights::default(),
        )
        .map(|h| h.text)
    }

    #[ztracing::instrument(skip_all)]
    fn check_invariants(&self) {
        #[cfg(test)]
        {
            assert_eq!(
                TabPoint::from(self.transforms.summary().input.lines),
                self.tab_snapshot.max_point()
            );

            if let Some(tabs) = &self.tab_advances {
                assert_eq!(
                    tabs.rows.summary().0,
                    self.tab_snapshot.max_point().row() + 1
                );
            }

            {
                let mut transforms = self.transforms.cursor::<()>(()).peekable();
                while let Some(transform) = transforms.next() {
                    if let Some(next_transform) = transforms.peek() {
                        assert!(transform.is_isomorphic() != next_transform.is_isomorphic());
                    }
                }
            }

            let text = language::Rope::from(self.text().as_str());
            let mut input_buffer_rows = self.tab_snapshot.rows(0);
            let mut expected_buffer_rows = Vec::new();
            let mut prev_tab_row = 0;
            for display_row in 0..=self.max_point().row().0 {
                let display_row = WrapRow(display_row);
                let tab_point = self.to_tab_point(WrapPoint::new(display_row, 0));
                if tab_point.row() == prev_tab_row && display_row != WrapRow(0) {
                    expected_buffer_rows.push(None);
                } else {
                    expected_buffer_rows.push(input_buffer_rows.next().unwrap().buffer_row);
                }

                prev_tab_row = tab_point.row();
                assert_eq!(self.line_len(display_row), text.line_len(display_row.0));
            }

            for start_display_row in 0..expected_buffer_rows.len() {
                assert_eq!(
                    self.row_infos(WrapRow(start_display_row as u32))
                        .map(|row_info| row_info.buffer_row)
                        .collect::<Vec<_>>(),
                    &expected_buffer_rows[start_display_row..],
                    "invalid buffer_rows({}..)",
                    start_display_row
                );
            }
        }
    }
}

pub struct WrapPointCursor<'transforms> {
    cursor: Cursor<'transforms, 'static, Transform, Dimensions<TabPoint, WrapPoint>>,
}

impl WrapPointCursor<'_> {
    /// Resets the cursor to the start so it can seek backward again.
    pub fn reset(&mut self) {
        self.cursor.reset();
    }

    #[ztracing::instrument(skip_all)]
    pub fn map(&mut self, point: TabPoint) -> WrapPoint {
        let cursor = &mut self.cursor;
        if cursor.did_seek() && point >= cursor.start().0 {
            cursor.seek_forward(&point, Bias::Right);
        } else {
            cursor.seek(&point, Bias::Right);
        }
        WrapPoint(cursor.start().1.0 + (point.0 - cursor.start().0.0))
    }
}

impl WrapChunks<'_> {
    #[ztracing::instrument(skip_all)]
    pub(crate) fn seek(&mut self, rows: Range<WrapRow>) {
        let output_start = WrapPoint::new(rows.start, 0);
        let output_end = WrapPoint::new(rows.end, 0);
        self.transforms.seek(&output_start, Bias::Right);
        let mut input_start = TabPoint(self.transforms.start().1.0);
        if self.transforms.item().is_some_and(|t| t.is_isomorphic()) {
            input_start.0 += output_start.0 - self.transforms.start().0.0;
        }
        let input_end = self.snapshot.to_tab_point(output_end);
        let max_point = self.snapshot.tab_snapshot.max_point();
        let input_start = input_start.min(max_point);
        let input_end = input_end.min(max_point);
        self.input_chunks.seek(input_start..input_end);
        self.input_chunk = Chunk::default();
        self.output_position = output_start;
        self.max_output_row = rows.end;
    }
}

impl<'a> Iterator for WrapChunks<'a> {
    type Item = Chunk<'a>;

    #[ztracing::instrument(skip_all)]
    fn next(&mut self) -> Option<Self::Item> {
        if self.output_position.row() >= self.max_output_row {
            return None;
        }

        let transform = self.transforms.item()?;
        if let Some(display_text) = transform.display_text {
            let mut start_ix = 0;
            let mut end_ix = display_text.len();
            let mut summary = transform.summary.output.lines;

            if self.output_position > self.transforms.start().0 {
                // Exclude newline starting prior to the desired row.
                start_ix = 1;
                summary.row = 0;
            } else if self.output_position.row() + WrapRow(1) >= self.max_output_row {
                // Exclude soft indentation ending after the desired row.
                end_ix = 1;
                summary.column = 0;
            }

            self.output_position.0 += summary;
            self.transforms.next();
            return Some(Chunk {
                text: &display_text[start_ix..end_ix],
                ..Default::default()
            });
        }

        if self.input_chunk.text.is_empty() {
            self.input_chunk = self.input_chunks.next()?;
        }

        let pixel_tab_width = if self.input_chunk.is_tab {
            let offset = self.output_position.0 - self.transforms.start().0.0;
            let point = TabPoint(self.transforms.start().1.0 + offset);
            self.snapshot.tab_advances.as_ref().and_then(|measurement| {
                let (_, _, row) = measurement.rows.find::<TabRowCount, _>(
                    (),
                    &TabRowCount(point.row()),
                    Bias::Right,
                );
                let tabs = row?.0.as_ref()?;
                let index = tabs
                    .binary_search_by_key(&point.column(), |entry| entry.0)
                    .ok()?;
                Some(tabs[index].1)
            })
        } else {
            None
        };
        let mut input_len = 0;
        let transform_end = self.transforms.end().0;
        for c in self.input_chunk.text.chars() {
            let char_len = c.len_utf8();
            input_len += char_len;
            if c == '\n' {
                *self.output_position.row_mut() += 1;
                *self.output_position.column_mut() = 0;
            } else {
                *self.output_position.column_mut() += char_len as u32;
            }

            if self.output_position >= transform_end {
                self.transforms.next();
                break;
            }
        }

        let (prefix, suffix) = self.input_chunk.text.split_at(input_len);

        let mask = 1u128.unbounded_shl(input_len as u32).wrapping_sub(1);
        let chars = self.input_chunk.chars & mask;
        let tabs = self.input_chunk.tabs & mask;
        let newlines = self.input_chunk.newlines & mask;
        self.input_chunk.tabs = self.input_chunk.tabs.unbounded_shr(input_len as u32);
        self.input_chunk.chars = self.input_chunk.chars.unbounded_shr(input_len as u32);
        self.input_chunk.newlines = self.input_chunk.newlines.unbounded_shr(input_len as u32);

        self.input_chunk.text = suffix;
        Some(Chunk {
            text: prefix,
            chars,
            tabs,
            newlines,
            pixel_tab_width,
            ..self.input_chunk.clone()
        })
    }
}

impl Iterator for WrapRows<'_> {
    type Item = RowInfo;

    #[ztracing::instrument(skip_all)]
    fn next(&mut self) -> Option<Self::Item> {
        if self.output_row > self.max_output_row {
            return None;
        }

        let buffer_row = self.input_buffer_row;
        let soft_wrapped = self.soft_wrapped;
        let diff_status = self.input_buffer_row.diff_status;

        self.output_row += WrapRow(1);
        self.transforms
            .seek_forward(&WrapPoint::new(self.output_row, 0), Bias::Left);
        if self.transforms.item().is_some_and(|t| t.is_isomorphic()) {
            self.input_buffer_row = self.input_buffer_rows.next().unwrap();
            self.soft_wrapped = false;
        } else {
            self.soft_wrapped = true;
        }

        Some(if soft_wrapped {
            RowInfo {
                buffer_id: None,
                buffer_row: None,
                multibuffer_row: None,
                diff_status,
                expand_info: None,
                wrapped_buffer_row: buffer_row.buffer_row,
            }
        } else {
            buffer_row
        })
    }
}

fn indent_adjustment_for(indent: SoftWrapIndent, tab_size: NonZeroU32) -> IndentAdjustment {
    match indent {
        SoftWrapIndent::None => IndentAdjustment::NoIndent,
        SoftWrapIndent::Same => IndentAdjustment::SameIndent,
        SoftWrapIndent::ExtraOne => IndentAdjustment::ExtraColumns(tab_size.get()),
        SoftWrapIndent::ExtraTwo => IndentAdjustment::ExtraColumns(tab_size.get() * 2),
    }
}

impl Transform {
    #[ztracing::instrument(skip_all)]
    fn isomorphic(summary: TextSummary) -> Self {
        #[cfg(test)]
        assert!(!summary.lines.is_zero());

        Self {
            summary: TransformSummary {
                input: summary.clone(),
                output: summary,
            },
            display_text: None,
        }
    }

    #[ztracing::instrument(skip_all)]
    fn wrap(indent: u32) -> Self {
        static WRAP_TEXT: LazyLock<String> = LazyLock::new(|| {
            let mut wrap_text = String::new();
            wrap_text.push('\n');
            wrap_text.extend((0..LineWrapper::MAX_INDENT as usize).map(|_| ' '));
            wrap_text
        });

        Self {
            summary: TransformSummary {
                input: TextSummary::default(),
                output: TextSummary {
                    lines: Point::new(1, indent),
                    first_line_chars: 0,
                    last_line_chars: indent,
                    longest_row: 1,
                    longest_row_chars: indent,
                },
            },
            display_text: Some(&WRAP_TEXT[..1 + indent as usize]),
        }
    }

    fn is_isomorphic(&self) -> bool {
        self.display_text.is_none()
    }
}

impl sum_tree::Item for Transform {
    type Summary = TransformSummary;

    fn summary(&self, _cx: ()) -> Self::Summary {
        self.summary.clone()
    }
}

fn push_isomorphic(transforms: &mut Vec<Transform>, summary: TextSummary) {
    if let Some(last_transform) = transforms.last_mut()
        && last_transform.is_isomorphic()
    {
        last_transform.summary.input += &summary;
        last_transform.summary.output += &summary;
        return;
    }
    transforms.push(Transform::isomorphic(summary));
}

trait SumTreeExt {
    fn push_or_extend(&mut self, transform: Transform);
}

impl SumTreeExt for SumTree<Transform> {
    #[ztracing::instrument(skip_all)]
    fn push_or_extend(&mut self, transform: Transform) {
        let mut transform = Some(transform);
        self.update_last(
            |last_transform| {
                if last_transform.is_isomorphic() && transform.as_ref().unwrap().is_isomorphic() {
                    let transform = transform.take().unwrap();
                    last_transform.summary.input += &transform.summary.input;
                    last_transform.summary.output += &transform.summary.output;
                }
            },
            (),
        );

        if let Some(transform) = transform {
            self.push(transform, ());
        }
    }
}

impl WrapPoint {
    pub fn new(row: WrapRow, column: u32) -> Self {
        Self(Point::new(row.0, column))
    }

    pub fn row(self) -> WrapRow {
        WrapRow(self.0.row)
    }

    pub fn row_mut(&mut self) -> &mut u32 {
        &mut self.0.row
    }

    pub fn column(self) -> u32 {
        self.0.column
    }

    pub fn column_mut(&mut self) -> &mut u32 {
        &mut self.0.column
    }
}

impl sum_tree::ContextLessSummary for TransformSummary {
    fn zero() -> Self {
        Default::default()
    }

    fn add_summary(&mut self, other: &Self) {
        self.input += &other.input;
        self.output += &other.output;
    }
}

impl<'a> sum_tree::Dimension<'a, TransformSummary> for TabPoint {
    fn zero(_cx: ()) -> Self {
        Default::default()
    }

    fn add_summary(&mut self, summary: &'a TransformSummary, _: ()) {
        self.0 += summary.input.lines;
    }
}

impl sum_tree::SeekTarget<'_, TransformSummary, TransformSummary> for TabPoint {
    #[ztracing::instrument(skip_all)]
    fn cmp(&self, cursor_location: &TransformSummary, _: ()) -> std::cmp::Ordering {
        Ord::cmp(&self.0, &cursor_location.input.lines)
    }
}

impl<'a> sum_tree::Dimension<'a, TransformSummary> for WrapPoint {
    fn zero(_cx: ()) -> Self {
        Default::default()
    }

    fn add_summary(&mut self, summary: &'a TransformSummary, _: ()) {
        self.0 += summary.output.lines;
    }
}

fn consolidate_wrap_edits(edits: Vec<WrapEdit>) -> Vec<WrapEdit> {
    let _old_alloc_ptr = edits.as_ptr();
    let mut wrap_edits = edits.into_iter();

    if let Some(mut first_edit) = wrap_edits.next() {
        // This code relies on reusing allocations from the Vec<_> - at the time of writing .flatten() prevents them.
        #[allow(clippy::filter_map_identity)]
        let mut v: Vec<_> = wrap_edits
            .scan(&mut first_edit, |prev_edit, edit| {
                if prev_edit.old.end >= edit.old.start {
                    prev_edit.old.end = edit.old.end;
                    prev_edit.new.end = edit.new.end;
                    Some(None) // Skip this edit, it's merged
                } else {
                    let prev = std::mem::replace(*prev_edit, edit);
                    Some(Some(prev)) // Yield the previous edit
                }
            })
            .filter_map(|x| x)
            .collect();
        v.push(first_edit.clone());
        debug_assert_eq!(v.as_ptr(), _old_alloc_ptr, "Wrap edits were reallocated");
        v
    } else {
        vec![]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        MultiBuffer,
        display_map::{
            fold_map::{FoldMap, FoldSnapshot},
            inlay_map::InlayMap,
            tab_map::TabMap,
        },
        test::test_font,
    };
    use futures::stream::StreamExt;
    use gpui::{LineFragment, px, test::observe};
    use rand::prelude::*;
    use settings::SettingsStore;
    use std::{cmp, env, num::NonZeroU32};
    use text::Rope;
    use theme::LoadThemes;

    fn init_wrap_test(
        text: &str,
        tab_size: NonZeroU32,
        soft_wrapping: Option<Pixels>,
        cx: &mut gpui::TestAppContext,
    ) -> (Entity<WrapMap>, TabMap, FoldSnapshot) {
        let text_system = cx.read(|cx| cx.text_system().clone());
        let font = test_font();
        let _font_id = text_system.resolve_font(&font);
        let font_size = px(14.0);

        let buffer = cx.new(|cx| language::Buffer::local(text, cx));
        let buffer = cx.new(|cx| MultiBuffer::singleton(buffer, cx));
        let buffer_snapshot = buffer.read_with(cx, |buffer, cx| buffer.snapshot(cx));
        let (_inlay_map, inlay_snapshot) = InlayMap::new(buffer_snapshot);
        let (_fold_map, fold_snapshot) = FoldMap::new(inlay_snapshot);
        let (mut tab_map, _) = TabMap::new(fold_snapshot.clone(), tab_size);
        let tabs_snapshot = tab_map.set_max_expansion_column(32);
        let (wrap_map, _) =
            cx.update(|cx| WrapMap::new(tabs_snapshot, font, font_size, soft_wrapping, cx));
        (wrap_map, tab_map, fold_snapshot)
    }

    #[gpui::test]
    async fn test_soft_wrap_indent(cx: &mut gpui::TestAppContext) {
        init_test(cx);

        let text = "fn main() {\n    let some_variable = 1;\n    let some_variable = 2;\n}";
        let (wrap_map, _, _) =
            init_wrap_test(text, 4.try_into().unwrap(), Some(px(14.0) * 15.0), cx);

        // Test None
        wrap_map.update(cx, |map, cx| {
            map.set_soft_wrap_indent(language::language_settings::SoftWrapIndent::None, cx)
        });
        let wrap_snapshot = wrap_map.update(cx, |map, _cx| map.snapshot.clone());
        assert_eq!(
            wrap_snapshot.text(),
            "fn main() {\n    let some_variable = \n1;\n    let some_variable = \n2;\n}"
        );
        assert_eq!(wrap_snapshot.soft_wrap_indent(WrapRow(1)), Some(0));

        // Test Same
        wrap_map.update(cx, |map, cx| {
            map.set_soft_wrap_indent(language::language_settings::SoftWrapIndent::Same, cx)
        });
        let wrap_snapshot = wrap_map.update(cx, |map, _cx| map.snapshot.clone());
        assert_eq!(
            wrap_snapshot.text(),
            "fn main() {\n    let some_variable = \n    1;\n    let some_variable = \n    2;\n}"
        );

        // Test ExtraOne
        wrap_map.update(cx, |map, cx| {
            map.set_soft_wrap_indent(language::language_settings::SoftWrapIndent::ExtraOne, cx)
        });
        let wrap_snapshot = wrap_map.update(cx, |map, _cx| map.snapshot.clone());
        assert_eq!(
            wrap_snapshot.text(),
            "fn main() {\n    let some_variable = \n        1;\n    let some_variable = \n        2;\n}"
        );

        // Test ExtraTwo
        wrap_map.update(cx, |map, cx| {
            map.set_soft_wrap_indent(language::language_settings::SoftWrapIndent::ExtraTwo, cx)
        });
        let wrap_snapshot = wrap_map.update(cx, |map, _cx| map.snapshot.clone());
        assert_eq!(
            wrap_snapshot.text(),
            "fn main() {\n    let some_variable = \n            1;\n    let some_variable = \n            2;\n}"
        );
    }

    #[gpui::test]
    async fn test_soft_wrap_indent_updates_on_tab_size_change(cx: &mut gpui::TestAppContext) {
        init_test(cx);

        let text = "    let x = 1;\n";
        let (wrap_map, mut tab_map, fold_snapshot) =
            init_wrap_test(text, 4.try_into().unwrap(), Some(px(14.0) * 8.0), cx);

        wrap_map.update(cx, |map, cx| {
            map.set_soft_wrap_indent(language::language_settings::SoftWrapIndent::ExtraOne, cx)
        });
        let wrap_snapshot = wrap_map.update(cx, |map, _cx| map.snapshot.clone());
        assert_eq!(wrap_snapshot.text(), "    let x = \n        1;\n");

        // Change tab_size to 2
        let (tabs_snapshot, tab_edits) =
            tab_map.sync(fold_snapshot, Vec::new(), 2.try_into().unwrap());
        let (wrap_snapshot, _) =
            wrap_map.update(cx, |map, cx| map.sync(tabs_snapshot, tab_edits, cx));
        assert_eq!(wrap_snapshot.text(), "    let x = \n      1;\n");
    }

    #[gpui::test]
    async fn test_prev_row_boundary(cx: &mut gpui::TestAppContext) {
        init_test(cx);

        fn test_wrap_snapshot(
            text: &str,
            soft_wrap_every: usize, // font size multiple
            cx: &mut gpui::TestAppContext,
        ) -> WrapSnapshot {
            let text_system = cx.read(|cx| cx.text_system().clone());
            let tab_size = 4.try_into().unwrap();
            let font = test_font();
            let _font_id = text_system.resolve_font(&font);
            let font_size = px(14.0);
            // this is very much an estimate to try and get the wrapping to
            // occur at `soft_wrap_every` we check that it pans out for every test case
            let soft_wrapping = Some(font_size * soft_wrap_every * 0.6);

            let buffer = cx.new(|cx| language::Buffer::local(text, cx));
            let buffer = cx.new(|cx| MultiBuffer::singleton(buffer, cx));
            let buffer_snapshot = buffer.read_with(cx, |buffer, cx| buffer.snapshot(cx));
            let (_inlay_map, inlay_snapshot) = InlayMap::new(buffer_snapshot);
            let (_fold_map, fold_snapshot) = FoldMap::new(inlay_snapshot);
            let (mut tab_map, _) = TabMap::new(fold_snapshot, tab_size);
            let tabs_snapshot = tab_map.set_max_expansion_column(32);
            let (_wrap_map, wrap_snapshot) =
                cx.update(|cx| WrapMap::new(tabs_snapshot, font, font_size, soft_wrapping, cx));

            wrap_snapshot
        }

        // These two should pass but dont, see the comparison note in
        // prev_row_boundary about why.
        //
        // //                                      0123  4567  wrap_rows
        // let wrap_snapshot = test_wrap_snapshot("1234\n5678", 1, cx);
        // assert_eq!(wrap_snapshot.text(), "1\n2\n3\n4\n5\n6\n7\n8");
        // let row = wrap_snapshot.prev_row_boundary(wrap_snapshot.max_point());
        // assert_eq!(row.0, 3);

        // //                                      012  345  678  wrap_rows
        // let wrap_snapshot = test_wrap_snapshot("123\n456\n789", 1, cx);
        // assert_eq!(wrap_snapshot.text(), "1\n2\n3\n4\n5\n6\n7\n8\n9");
        // let row = wrap_snapshot.prev_row_boundary(wrap_snapshot.max_point());
        // assert_eq!(row.0, 5);

        //                                      012345678  wrap_rows
        let wrap_snapshot = test_wrap_snapshot("123456789", 1, cx);
        assert_eq!(wrap_snapshot.text(), "1\n2\n3\n4\n5\n6\n7\n8\n9");
        let row = wrap_snapshot.prev_row_boundary(wrap_snapshot.max_point());
        assert_eq!(row.0, 0);

        //                                      111  2222    44  wrap_rows
        let wrap_snapshot = test_wrap_snapshot("123\n4567\n\n89", 4, cx);
        assert_eq!(wrap_snapshot.text(), "123\n4567\n\n89");
        let row = wrap_snapshot.prev_row_boundary(wrap_snapshot.max_point());
        assert_eq!(row.0, 2);

        //                                      11  2223   wrap_rows
        let wrap_snapshot = test_wrap_snapshot("12\n3456\n\n", 3, cx);
        assert_eq!(wrap_snapshot.text(), "12\n345\n6\n\n");
        let row = wrap_snapshot.prev_row_boundary(wrap_snapshot.max_point());
        assert_eq!(row.0, 3);
    }

    #[gpui::test]
    async fn test_invisibles_become_width_measured_elements(cx: &mut gpui::TestAppContext) {
        init_test(cx);

        let text_system = cx.read(|cx| cx.text_system().clone());
        let font = test_font();
        let font_size = px(14.0);
        let mut fragment_builder =
            LineFragmentBuilder::new(text_system, &font, font_size, None, None);

        let mut fragments = Vec::new();
        fragment_builder.push_fragments(
            &mut fragments,
            "ab\u{7f}cd\u{80}\u{81}e",
            (fragment_builder.font_id, fragment_builder.font_size),
        );
        let shapes = fragments
            .iter()
            .map(|fragment| match fragment {
                LineFragment::Text { text } => (false, text.len()),
                LineFragment::Element { len_utf8, width } => {
                    assert!(
                        *width > px(0.),
                        "invisible characters must carry the measured width of their \
                         replacement glyph so the wrapper accounts for what the renderer \
                         actually draws"
                    );
                    (true, *len_utf8)
                }
            })
            .collect::<Vec<_>>();
        assert_eq!(
            shapes,
            vec![
                (false, 2),
                (true, 1),
                (false, 2),
                (true, 2),
                (true, 2),
                (false, 1),
            ],
            "invisible chars must become single-char elements with exact utf8 lengths, \
             keeping the wrapper's byte offsets aligned with the source text"
        );

        let mut plain_fragments = Vec::new();
        fragment_builder.push_fragments(
            &mut plain_fragments,
            "plain text",
            (fragment_builder.font_id, fragment_builder.font_size),
        );
        assert_eq!(
            plain_fragments.len(),
            1,
            "text without invisibles must stay one fragment"
        );
        assert_eq!(
            plain_fragments.first().map(|fragment| match fragment {
                LineFragment::Text { text } => text.len(),
                LineFragment::Element { len_utf8, .. } => *len_utf8,
            }),
            Some(10),
        );

        let mut preserved_fragments = Vec::new();
        fragment_builder.push_fragments(
            &mut preserved_fragments,
            "a\u{200d}b",
            (fragment_builder.font_id, fragment_builder.font_size),
        );
        assert_eq!(
            preserved_fragments.len(),
            1,
            "combining-class invisibles like ZWJ have no replacement and must stay \
             inside their text fragment"
        );
    }

    #[gpui::test]
    async fn test_invisibles_wrap_at_replacement_glyph_width(cx: &mut gpui::TestAppContext) {
        init_test(cx);

        let text_system = cx.read(|cx| cx.text_system().clone());
        let font = test_font();
        let font_id = text_system.resolve_font(&font);
        let font_size = px(14.0);
        let wrap_width = px(140.0);

        let text = "\u{7f}\u{80}\u{81}\u{82}\u{83}\u{84}".repeat(20);
        let buffer = cx.new(|cx| language::Buffer::local(text, cx));
        let buffer = cx.new(|cx| MultiBuffer::singleton(buffer, cx));
        let buffer_snapshot = buffer.read_with(cx, |buffer, cx| buffer.snapshot(cx));
        let (_inlay_map, inlay_snapshot) = InlayMap::new(buffer_snapshot);
        let (_fold_map, fold_snapshot) = FoldMap::new(inlay_snapshot);
        let (mut tab_map, _) = TabMap::new(fold_snapshot, 4.try_into().unwrap());
        let tabs_snapshot = tab_map.set_max_expansion_column(32);
        let (_wrap_map, wrap_snapshot) =
            cx.update(|cx| WrapMap::new(tabs_snapshot, font, font_size, Some(wrap_width), cx));

        let wrapped_text = wrap_snapshot.text();
        for row in wrapped_text.split('\n') {
            let rendered_width = row
                .chars()
                .map(|ch| {
                    let rendered_char = if is_invisible(ch) {
                        replacement(ch).unwrap_or(ch)
                    } else {
                        ch
                    };
                    text_system.layout_width(font_id, font_size, rendered_char)
                })
                .fold(px(0.), |width, char_width| width + char_width);
            assert!(
                rendered_width <= wrap_width,
                "a soft-wrapped row must fit the wrap width when drawn with the \
                 replacement glyphs the renderer substitutes for invisible characters, \
                 but this row renders at {rendered_width:?} against a wrap width of \
                 {wrap_width:?}: {row:?}"
            );
        }
    }

    #[gpui::test(iterations = 100)]
    async fn test_random_wraps(cx: &mut gpui::TestAppContext, mut rng: StdRng) {
        // todo this test is flaky
        init_test(cx);

        cx.background_executor.set_block_on_ticks(0..=50);
        let operations = env::var("OPERATIONS")
            .map(|i| i.parse().expect("invalid `OPERATIONS` variable"))
            .unwrap_or(10);

        let text_system = cx.read(|cx| cx.text_system().clone());
        let mut wrap_width = if rng.random_bool(0.1) {
            None
        } else {
            Some(px(rng.random_range(0.0..=1000.0)))
        };
        let tab_size = NonZeroU32::new(rng.random_range(1..=4)).unwrap();

        let font = test_font();
        let _font_id = text_system.resolve_font(&font);
        let font_size = px(14.0);

        log::info!("Tab size: {}", tab_size);
        log::info!("Wrap width: {:?}", wrap_width);

        let buffer = cx.update(|cx| {
            if rng.random() {
                MultiBuffer::build_random(&mut rng, cx)
            } else {
                let len = rng.random_range(0..10);
                let text = util::RandomCharIter::new(&mut rng)
                    .take(len)
                    .collect::<String>();
                MultiBuffer::build_simple(&text, cx)
            }
        });
        let mut buffer_snapshot = buffer.read_with(cx, |buffer, cx| buffer.snapshot(cx));
        log::info!("Buffer text: {:?}", buffer_snapshot.text());
        let (mut inlay_map, inlay_snapshot) = InlayMap::new(buffer_snapshot.clone());
        log::info!("InlayMap text: {:?}", inlay_snapshot.text());
        let (mut fold_map, fold_snapshot) = FoldMap::new(inlay_snapshot.clone());
        log::info!("FoldMap text: {:?}", fold_snapshot.text());
        let (mut tab_map, _) = TabMap::new(fold_snapshot.clone(), tab_size);
        let tabs_snapshot = tab_map.set_max_expansion_column(32);
        log::info!("TabMap text: {:?}", tabs_snapshot.text());

        let mut line_wrapper = text_system.line_wrapper(font.clone(), font_size);
        let mut indent_adjustment = IndentAdjustment::default();
        let expected_text = wrap_text(
            &tabs_snapshot,
            wrap_width,
            indent_adjustment,
            &mut line_wrapper,
        );

        let (wrap_map, _) =
            cx.update(|cx| WrapMap::new(tabs_snapshot.clone(), font, font_size, wrap_width, cx));
        let mut notifications = observe(&wrap_map, cx);

        if wrap_map.read_with(cx, |map, _| map.is_rewrapping()) {
            notifications.next().await.unwrap();
        }

        let (initial_snapshot, _) = wrap_map.update(cx, |map, cx| {
            assert!(!map.is_rewrapping());
            map.sync(tabs_snapshot.clone(), Vec::new(), cx)
        });

        let actual_text = initial_snapshot.text();
        assert_eq!(
            actual_text,
            expected_text,
            "unwrapped text is: {:?}",
            tabs_snapshot.text()
        );
        log::info!("Wrapped text: {:?}", actual_text);

        let mut next_inlay_id = 0;
        let mut edits = Vec::new();
        for _i in 0..operations {
            log::info!("{} ==============================================", _i);

            let mut buffer_edits = Vec::new();
            match rng.random_range(0..=100) {
                0..=19 => {
                    wrap_width = if rng.random_bool(0.2) {
                        None
                    } else {
                        Some(px(rng.random_range(0.0..=1000.0)))
                    };
                    let soft_wrap_indent = match rng.random_range(0..=3) {
                        0 => SoftWrapIndent::None,
                        1 => SoftWrapIndent::Same,
                        2 => SoftWrapIndent::ExtraOne,
                        _ => SoftWrapIndent::ExtraTwo,
                    };
                    indent_adjustment = indent_adjustment_for(soft_wrap_indent, tab_size);
                    log::info!(
                        "Setting wrap width to {:?}, indent to {:?}",
                        wrap_width,
                        soft_wrap_indent
                    );
                    wrap_map.update(cx, |map, cx| {
                        map.set_wrap_width(wrap_width, cx);
                        map.set_soft_wrap_indent(soft_wrap_indent, cx);
                    });
                }
                20..=39 => {
                    for (fold_snapshot, fold_edits) in fold_map.randomly_mutate(&mut rng) {
                        let (tabs_snapshot, tab_edits) =
                            tab_map.sync(fold_snapshot, fold_edits, tab_size);
                        let (mut snapshot, wrap_edits) =
                            wrap_map.update(cx, |map, cx| map.sync(tabs_snapshot, tab_edits, cx));
                        snapshot.check_invariants();
                        snapshot.verify_chunks(&mut rng);
                        edits.push((snapshot, wrap_edits));
                    }
                }
                40..=59 => {
                    let (inlay_snapshot, inlay_edits) =
                        inlay_map.randomly_mutate(&mut next_inlay_id, &mut rng);
                    let (fold_snapshot, fold_edits) = fold_map.read(inlay_snapshot, inlay_edits);
                    let (tabs_snapshot, tab_edits) =
                        tab_map.sync(fold_snapshot, fold_edits, tab_size);
                    let (mut snapshot, wrap_edits) =
                        wrap_map.update(cx, |map, cx| map.sync(tabs_snapshot, tab_edits, cx));
                    snapshot.check_invariants();
                    snapshot.verify_chunks(&mut rng);
                    edits.push((snapshot, wrap_edits));
                }
                _ => {
                    buffer.update(cx, |buffer, cx| {
                        let subscription = buffer.subscribe();
                        let edit_count = rng.random_range(1..=5);
                        buffer.randomly_mutate(&mut rng, edit_count, cx);
                        buffer_snapshot = buffer.snapshot(cx);
                        buffer_edits.extend(subscription.consume());
                    });
                }
            }

            log::info!("Buffer text: {:?}", buffer_snapshot.text());
            let (inlay_snapshot, inlay_edits) =
                inlay_map.sync(buffer_snapshot.clone(), buffer_edits);
            log::info!("InlayMap text: {:?}", inlay_snapshot.text());
            let (fold_snapshot, fold_edits) = fold_map.read(inlay_snapshot, inlay_edits);
            log::info!("FoldMap text: {:?}", fold_snapshot.text());
            let (tabs_snapshot, tab_edits) = tab_map.sync(fold_snapshot, fold_edits, tab_size);
            log::info!("TabMap text: {:?}", tabs_snapshot.text());

            let expected_text = wrap_text(
                &tabs_snapshot,
                wrap_width,
                indent_adjustment,
                &mut line_wrapper,
            );
            let (mut snapshot, wrap_edits) =
                wrap_map.update(cx, |map, cx| map.sync(tabs_snapshot.clone(), tab_edits, cx));
            snapshot.check_invariants();
            snapshot.verify_chunks(&mut rng);
            edits.push((snapshot, wrap_edits));

            if wrap_map.read_with(cx, |map, _| map.is_rewrapping()) && rng.random_bool(0.4) {
                log::info!("Waiting for wrapping to finish");
                while wrap_map.read_with(cx, |map, _| map.is_rewrapping()) {
                    notifications.next().await.unwrap();
                }
                wrap_map.read_with(cx, |map, _| assert!(map.pending_edits.is_empty()));
            }

            if !wrap_map.read_with(cx, |map, _| map.is_rewrapping()) {
                let (mut wrapped_snapshot, wrap_edits) = wrap_map.update(cx, |map, cx| {
                    map.sync(tabs_snapshot.clone(), Vec::new(), cx)
                });
                let actual_text = wrapped_snapshot.text();
                let actual_longest_row = wrapped_snapshot.longest_row();
                log::info!("Wrapping finished: {:?}", actual_text);
                wrapped_snapshot.check_invariants();
                wrapped_snapshot.verify_chunks(&mut rng);
                edits.push((wrapped_snapshot.clone(), wrap_edits));
                assert_eq!(
                    actual_text,
                    expected_text,
                    "unwrapped text is: {:?}",
                    tabs_snapshot.text()
                );

                let mut summary = TextSummary::default();
                for (ix, item) in wrapped_snapshot
                    .transforms
                    .items(())
                    .into_iter()
                    .enumerate()
                {
                    summary += &item.summary.output;
                    log::info!("{} summary: {:?}", ix, item.summary.output,);
                }

                if tab_size.get() == 1
                    || !wrapped_snapshot
                        .tab_snapshot
                        .fold_snapshot
                        .text()
                        .contains('\t')
                {
                    let mut expected_longest_rows = Vec::new();
                    let mut longest_line_len = -1;
                    for (row, line) in expected_text.split('\n').enumerate() {
                        let line_char_count = line.chars().count() as isize;
                        if line_char_count > longest_line_len {
                            expected_longest_rows.clear();
                            longest_line_len = line_char_count;
                        }
                        if line_char_count >= longest_line_len {
                            expected_longest_rows.push(row as u32);
                        }
                    }

                    assert!(
                        expected_longest_rows.contains(&actual_longest_row),
                        "incorrect longest row {}. expected {:?} with length {}",
                        actual_longest_row,
                        expected_longest_rows,
                        longest_line_len,
                    )
                }
            }
        }

        let mut initial_text = Rope::from(initial_snapshot.text().as_str());
        for (snapshot, patch) in edits {
            let snapshot_text = Rope::from(snapshot.text().as_str());
            for edit in &patch {
                let old_start = initial_text.point_to_offset(Point::new(edit.new.start.0, 0));
                let old_end = initial_text.point_to_offset(cmp::min(
                    Point::new(edit.new.start.0 + (edit.old.end - edit.old.start).0, 0),
                    initial_text.max_point(),
                ));
                let new_start = snapshot_text.point_to_offset(Point::new(edit.new.start.0, 0));
                let new_end = snapshot_text.point_to_offset(cmp::min(
                    Point::new(edit.new.end.0, 0),
                    snapshot_text.max_point(),
                ));
                let new_text = snapshot_text
                    .chunks_in_range(new_start..new_end)
                    .collect::<String>();

                initial_text.replace(old_start..old_end, &new_text);
            }
            assert_eq!(initial_text.to_string(), snapshot_text.to_string());
        }

        if wrap_map.read_with(cx, |map, _| map.is_rewrapping()) {
            log::info!("Waiting for wrapping to finish");
            while wrap_map.read_with(cx, |map, _| map.is_rewrapping()) {
                notifications.next().await.unwrap();
            }
        }
        wrap_map.read_with(cx, |map, _| assert!(map.pending_edits.is_empty()));
    }

    fn init_test(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let settings = SettingsStore::test(cx);
            cx.set_global(settings);
            theme_settings::init(LoadThemes::JustBase, cx);
        });
    }

    fn wrap_text(
        tab_snapshot: &TabSnapshot,
        wrap_width: Option<Pixels>,
        indent_adjustment: IndentAdjustment,
        line_wrapper: &mut LineWrapper,
    ) -> String {
        if let Some(wrap_width) = wrap_width {
            let mut wrapped_text = String::new();
            for (row, line) in tab_snapshot.text().split('\n').enumerate() {
                if row > 0 {
                    wrapped_text.push('\n');
                }

                let mut prev_ix = 0;
                for boundary in line_wrapper.wrap_line(
                    &[LineFragment::text(line)],
                    wrap_width,
                    indent_adjustment,
                ) {
                    wrapped_text.push_str(&line[prev_ix..boundary.ix]);
                    wrapped_text.push('\n');
                    wrapped_text.push_str(&" ".repeat(boundary.next_indent as usize));
                    prev_ix = boundary.ix;
                }
                wrapped_text.push_str(&line[prev_ix..]);
            }

            wrapped_text
        } else {
            tab_snapshot.text()
        }
    }

    impl WrapSnapshot {
        fn verify_chunks(&mut self, rng: &mut impl Rng) {
            for _ in 0..5 {
                let mut end_row = rng.random_range(0..=self.max_point().row().0);
                let start_row = rng.random_range(0..=end_row);
                end_row += 1;

                let mut expected_text = self.text_chunks(WrapRow(start_row)).collect::<String>();
                if expected_text.ends_with('\n') {
                    expected_text.push('\n');
                }
                let mut expected_text = expected_text
                    .lines()
                    .take((end_row - start_row) as usize)
                    .collect::<Vec<_>>()
                    .join("\n");
                if end_row <= self.max_point().row().0 {
                    expected_text.push('\n');
                }

                let actual_text = self
                    .chunks(
                        WrapRow(start_row)..WrapRow(end_row),
                        LanguageAwareStyling {
                            tree_sitter: true,
                            diagnostics: true,
                        },
                        Highlights::default(),
                    )
                    .map(|c| c.text)
                    .collect::<String>();
                assert_eq!(
                    expected_text,
                    actual_text,
                    "chunks != highlighted_chunks for rows {:?}",
                    start_row..end_row
                );
            }
        }
    }
}
