use std::{
    ops::{Deref, Range},
    sync::Arc,
};

use crate::{LineLayout, Pixels, px};

/// The paragraph direction passed to the native text shaper.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextDirection {
    /// A paragraph with a left-to-right base direction.
    LeftToRight,
    /// A paragraph with a right-to-left base direction.
    RightToLeft,
}

/// A range of display text that occupies a fixed width as one bidirectional unit.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FixedAdvance {
    /// A nonempty range on UTF-8 boundaries in the caller's display text.
    pub bytes: Range<usize>,
    /// The reserved width in pixels. Must be finite and nonnegative.
    pub width: Pixels,
}

/// Which logical side contributes the caret at an insertion offset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaretEdge {
    /// The edge before the following character.
    Leading,
    /// The edge after the preceding character.
    Trailing,
}

/// A native caret position in visual order, with its logical UTF-8 insertion offset.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VisualCaret {
    /// Logical byte offset in the shaped text.
    pub index: usize,
    /// Horizontal offset from the line origin.
    pub x: Pixels,
    /// The logical edge at this position.
    pub edge: CaretEdge,
}

#[derive(Debug)]
struct VisualSpan {
    bytes: Range<usize>,
    x: Range<Pixels>,
}

/// Shaped glyphs and caret geometry for one display row in an explicit paragraph direction.
/// Shape each wrapped row independently. Indices refer to the caller's display text, including
/// the original byte ranges of any fixed advances.
#[derive(Debug)]
pub struct DirectionalLineLayout {
    line: Arc<LineLayout>,
    carets: Box<[VisualCaret]>,
    logical: Box<[VisualCaret]>,
    spans: Box<[VisualSpan]>,
}

impl DirectionalLineLayout {
    /// Construct a layout from native caret edges ordered from left to right.
    pub fn new(line: LineLayout, mut carets: Vec<VisualCaret>) -> Self {
        if carets.is_empty() {
            carets.push(VisualCaret {
                index: 0,
                x: px(0.),
                edge: CaretEdge::Leading,
            });
        }

        let mut spans = carets
            .windows(2)
            .filter_map(|pair| {
                let (left, right) = (pair[0], pair[1]);
                let is_cluster = match (left.edge, right.edge) {
                    (CaretEdge::Leading, CaretEdge::Trailing) => left.index < right.index,
                    (CaretEdge::Trailing, CaretEdge::Leading) => right.index < left.index,
                    _ => false,
                };
                (is_cluster && left.x < right.x).then(|| VisualSpan {
                    bytes: left.index.min(right.index)..left.index.max(right.index),
                    x: left.x..right.x,
                })
            })
            .collect::<Vec<_>>();
        spans.sort_unstable_by_key(|span| span.bytes.start);

        let mut logical = carets.clone();
        logical.sort_unstable_by_key(|caret| (caret.index, caret.edge == CaretEdge::Trailing));

        Self {
            line: Arc::new(line),
            carets: carets.into_boxed_slice(),
            logical: logical.into_boxed_slice(),
            spans: spans.into_boxed_slice(),
        }
    }

    /// The exact glyphs and metrics used to compute the visual edges.
    pub fn line(&self) -> &Arc<LineLayout> {
        &self.line
    }

    /// Caret edges ordered from left to right. Two edges may occupy one visual position.
    pub fn carets(&self) -> &[VisualCaret] {
        &self.carets
    }

    /// The nearest native caret, retaining the edge at a direction boundary.
    pub fn caret_for_x(&self, x: Pixels) -> VisualCaret {
        let right = self.carets.partition_point(|caret| caret.x < x);
        match (
            right.checked_sub(1).and_then(|i| self.carets.get(i)),
            self.carets.get(right),
        ) {
            (Some(left), Some(right)) if x - left.x < right.x - x => *left,
            (_, Some(right)) => *right,
            (Some(left), None) => *left,
            (None, None) => unreachable!("a directional line has a caret"),
        }
    }

    /// The x coordinate of a logical offset. A boundary without the specified edge uses the
    /// available edge. An offset inside a cluster uses the requested side of the cluster.
    pub fn x_for_index(&self, index: usize, edge: CaretEdge) -> Pixels {
        let first = self.logical.partition_point(|caret| caret.index < index);
        if let Some(caret) = self.logical.get(first).filter(|caret| caret.index == index) {
            return self.logical[first..]
                .iter()
                .take_while(|caret| caret.index == index)
                .find(|caret| caret.edge == edge)
                .unwrap_or(caret)
                .x;
        }
        let nearest = match edge {
            CaretEdge::Leading => first.saturating_sub(1),
            CaretEdge::Trailing => first.min(self.logical.len() - 1),
        };
        self.x_for_index(self.logical[nearest].index, edge)
    }

    /// The logical character beneath x, or none beyond the line's right edge.
    pub fn index_for_x(&self, x: Pixels) -> Option<usize> {
        let right = self.carets.partition_point(|caret| caret.x <= x);
        let next = self.carets.get(right)?;
        Some(
            right
                .checked_sub(1)
                .map_or(next.index, |left| next.index.min(self.carets[left].index)),
        )
    }

    /// The nearest different visual caret position when moving horizontally.
    pub fn adjacent_caret(
        &self,
        index: usize,
        edge: CaretEdge,
        right: bool,
    ) -> Option<VisualCaret> {
        let x = self.x_for_index(index, edge);
        let position = if right {
            self.carets.partition_point(|caret| caret.x <= x)
        } else {
            self.carets
                .partition_point(|caret| caret.x < x)
                .checked_sub(1)?
        };
        self.carets.get(position).copied()
    }

    /// Width of each native caret cluster at its logical UTF-8 start, in source order.
    pub fn logical_advances(&self) -> impl Iterator<Item = (usize, Pixels)> + '_ {
        self.spans
            .iter()
            .map(|span| (span.bytes.start, span.x.end - span.x.start))
    }

    /// Choose the visual edge of the same logical offset nearest the requested x.
    pub fn edge_nearest_x(&self, index: usize, x: Pixels) -> CaretEdge {
        let leading = self.x_for_index(index, CaretEdge::Leading);
        let trailing = self.x_for_index(index, CaretEdge::Trailing);
        if (x - trailing).abs() < (x - leading).abs() {
            CaretEdge::Trailing
        } else {
            CaretEdge::Leading
        }
    }

    /// Visual intervals occupied by a logical byte range, ordered and merged along the x axis.
    pub fn visual_ranges(&self, range: Range<usize>) -> Vec<Range<Pixels>> {
        if range.is_empty() {
            return Vec::new();
        }
        let start = self
            .spans
            .partition_point(|span| span.bytes.end <= range.start);
        let end = self
            .spans
            .partition_point(|span| span.bytes.start < range.end);
        let mut ranges = self
            .spans
            .get(start..end)
            .unwrap_or_default()
            .iter()
            .map(|span| span.x.clone())
            .collect::<Vec<_>>();
        ranges.sort_unstable_by(|a, b| f32::from(a.start).total_cmp(&f32::from(b.start)));
        let mut merged = Vec::<Range<Pixels>>::new();
        for range in ranges {
            if let Some(last) = merged.last_mut()
                && range.start <= last.end
            {
                last.end = last.end.max(range.end);
            } else {
                merged.push(range);
            }
        }
        merged
    }
}

impl Deref for DirectionalLineLayout {
    type Target = LineLayout;

    fn deref(&self) -> &Self::Target {
        &self.line
    }
}
