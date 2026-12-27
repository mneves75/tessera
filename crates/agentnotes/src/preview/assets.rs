//! Preview assets live for as long as their source appears in the parsed note.
//! Repainting the same revision must not rescan the document or restart a worker.

use std::{collections::HashMap, sync::Arc};

use super::parse::{Block, Inline, PreviewDoc};

#[derive(Clone, Copy, PartialEq)]
pub(super) struct RasterStyle {
    pub rgb: [u8; 3],
    pub em_px: f32,
}

#[derive(Default)]
enum Scan {
    #[default]
    Initial,
    Edited(RasterStyle),
    Current(RasterStyle),
}

pub(super) enum Asset<T> {
    Pending(u64),
    Ready(T),
    Unavailable,
}

type Slots<T> = HashMap<String, Asset<T>>;
type Formula = (Arc<gpui::Image>, f32, f32);

#[derive(Default)]
pub(super) struct Assets {
    scan: Scan,
    pub batch: u64,
    pub images: Slots<Arc<gpui::Image>>,
    pub inline: Slots<Formula>,
    pub display: Slots<Formula>,
}

#[derive(Default)]
pub(super) struct Jobs {
    pub images: Vec<String>,
    pub math: Vec<(String, bool)>,
}

impl Assets {
    pub fn invalidate(&mut self) {
        if let Scan::Current(style) = self.scan {
            self.scan = Scan::Edited(style);
        }
    }

    pub fn plan(&mut self, doc: &PreviewDoc, style: RasterStyle) -> Jobs {
        match self.scan {
            Scan::Current(old) if old == style => return Jobs::default(),
            Scan::Edited(old) if old == style => {}
            _ => {
                self.inline.clear();
                self.display.clear();
            }
        }
        self.scan = Scan::Current(style);
        self.batch = self.batch.wrapping_add(1);
        let batch = self.batch;
        let mut jobs = Jobs::default();
        let mut images = std::mem::take(&mut self.images);
        let mut inline = std::mem::take(&mut self.inline);
        let mut display = std::mem::take(&mut self.display);
        for block in &doc.blocks {
            let mut add_inline = |runs: &[Inline]| {
                for run in runs {
                    if let Inline::InlineMath(tex) = run
                        && needs_job(&mut inline, &mut self.inline, tex, batch)
                    {
                        jobs.math.push((tex.clone(), false));
                    }
                }
            };
            match block {
                Block::Paragraph { runs, .. } => add_inline(runs),
                Block::List { items, .. } => {
                    for item in items {
                        add_inline(&item.runs);
                    }
                }
                Block::DisplayMath { tex, .. }
                    if needs_job(&mut display, &mut self.display, tex, batch) =>
                {
                    jobs.math.push((tex.clone(), true));
                }
                Block::Image { src, .. }
                    if needs_job(&mut images, &mut self.images, src, batch) =>
                {
                    jobs.images.push(src.clone());
                }
                _ => {}
            }
        }
        jobs
    }
}

// Move each live entry once, preserving its pending batch or result. Dropping the
// remainder evicts disappeared sources without truncating a large active document.
fn needs_job<T>(old: &mut Slots<T>, live: &mut Slots<T>, key: &str, batch: u64) -> bool {
    if live.contains_key(key) {
        return false;
    }
    if let Some((key, asset)) = old.remove_entry(key) {
        live.insert(key, asset);
        return false;
    }
    live.insert(key.to_owned(), Asset::Pending(batch));
    true
}

pub(super) fn complete<T>(slots: &mut Slots<T>, key: &str, batch: u64, result: Option<T>) -> bool {
    let Some(slot) = slots.get_mut(key) else {
        return false;
    };
    if !matches!(slot, Asset::Pending(owner) if *owner == batch) {
        return false;
    }
    *slot = result.map_or(Asset::Unavailable, Asset::Ready);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const STYLE: RasterStyle = RasterStyle {
        rgb: [20, 21, 22],
        em_px: 14.0,
    };

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(32))]

        // 79a8946f, d27077e3, 22935659. The renderer's LRU is smaller than a live note.
        #[test]
        fn edits_retain_all_live_formulas_and_only_schedule_missing_ones(
            count in 257..400usize, offset in 0..512usize, change_ink in any::<bool>()
        ) {
            let note = |first: usize| {
                let runs = (first..first+count).chain(first..first+count)
                    .map(|i| Inline::InlineMath(i.to_string())).collect();
                PreviewDoc {
                    blocks: vec![Block::Paragraph { runs, line: 0 },
                                 Block::DisplayMath { tex: first.to_string(), line: 1 }],
                    ..Default::default()
                }
            };
            let mut cache = Assets::default();
            prop_assert_eq!(cache.plan(&note(0), STYLE).math.len(), count + 1);
            let batch = cache.batch;
            cache.invalidate();
            cache.invalidate();
            let style = if change_ink { RasterStyle { rgb: [1; 3], ..STYLE } } else { STYLE };
            let next = note(offset);
            let jobs = cache.plan(&next, style);
            let missing = if change_ink { count } else { offset.min(count) };
            prop_assert_eq!(jobs.math.len(), missing + usize::from(change_ink || offset != 0));
            prop_assert_eq!(cache.inline.len(), count);
            prop_assert_eq!(cache.display.len(), 1);
            for i in offset..offset + count {
                let kept = !change_ink && i < count;
                let key = i.to_string();
                prop_assert!(cache.inline.contains_key(&key));
                prop_assert_eq!(complete(&mut cache.inline, &key, batch, None), kept);
                prop_assert_eq!(complete(&mut cache.inline, &key, cache.batch, None), !kept);
            }
            prop_assert!(cache.plan(&next, style).math.is_empty());
        }

        // f1b85e15, 1bff89b5. A result delivered after removal and reinsertion is obsolete.
        #[test]
        fn only_the_current_pending_image_accepts_a_completion(
            name in "[a-z]{1,12}\\.png",
            cycles in 1..8usize,
            updates in 0..6usize,
        ) {
            let doc = PreviewDoc {
                blocks: vec![Block::Image { src: name.clone(), alt: String::new(), line: 0 }],
                ..Default::default()
            };
            let mut cache = Assets::default();
            let jobs = cache.plan(&doc, STYLE);
            prop_assert_eq!(jobs.images, vec![name.clone()]);
            let mut retired = Vec::new();
            for _ in 0..cycles {
                retired.push(cache.batch);
                cache.invalidate();
                cache.plan(&PreviewDoc::default(), STYLE);
                prop_assert!(cache.images.is_empty());
                cache.invalidate();
                prop_assert_eq!(cache.plan(&doc, STYLE).images, vec![name.clone()]);
            }
            let owner = cache.batch;
            for i in 0..updates {
                cache.invalidate();
                let style = RasterStyle { em_px: 17.0 + i as f32, ..STYLE };
                prop_assert!(cache.plan(&doc, style).images.is_empty());
            }
            for previous in retired {
                prop_assert!(!complete(&mut cache.images, &name, previous, None));
            }
            prop_assert!(complete(&mut cache.images, &name, owner, None));
            prop_assert!(!complete(&mut cache.images, &name, owner, None));
        }
    }
}
