//! Brace matching (03-editing, EDIT-BRACE-1): after each selection change or edit, the brace
//! beside the caret and its match paint in *Brace highlight style* (34), an unmatched one in
//! *Bad brace colour* (35) (`Notepad_plus::braceMatch`, `Notepad_plus.cpp:3218-3250`, from
//! `NppNotification.cpp:469`), by `npp_core::brace`. Zed's own bracket highlight is off
//! ([`NoMatchingBracketHighlight`]). Search › Go to Matching Brace and Select All Between
//! Matching Braces take the same brace (`NppCommands.cpp:1943-1962`).

use std::ops::Range;

use editor::{Editor, EditorEvent, HighlightKey, MultiBufferOffset, NoMatchingBracketHighlight};
use editor::{SelectionEffects, scroll::Autoscroll};
use gpui::{App, Context, Entity, HighlightStyle, Window};
use language::Buffer;
use npp_core::brace::{self, Styled};
use workspace::Workspace;

/// `STYLE_BRACELIGHT` and `STYLE_BRACEBAD` (`Scintilla.h`).
const BRACE_LIGHT: u8 = 34;
const BRACE_BAD: u8 = 35;

/// The `IDM_*` names this module performs that act only on the editor and its open documents
/// (ADR 0021; `tessera-cli run` performs them).
pub(crate) const STAYS_IN: &[&str] = &[
    "IDM_SEARCH_GOTOMATCHINGBRACE",
    "IDM_SEARCH_SELECTMATCHINGBRACES",
];

/// The commands here whose handler reaches past the editor (ADR 0021).
pub(crate) const REACHES_OUT: &[&str] = &[];

/// A document's bytes with no styles: every brace counts, as past Scintilla's end-styled mark.
/// For a document whose mirror lags its text.
struct Unstyled<'a>(&'a text::BufferSnapshot);

impl Styled for Unstyled<'_> {
    fn len(&self) -> usize {
        self.0.len()
    }
    fn byte(&self, at: usize) -> u8 {
        self.0
            .bytes_in_range(at..at + 1)
            .next()
            .and_then(|chunk| chunk.first().copied())
            .unwrap_or(0)
    }
    fn style(&self, _: usize) -> u8 {
        0
    }
    fn end_styled(&self) -> usize {
        0
    }
}

pub(crate) fn init(cx: &mut App) {
    cx.set_global(NoMatchingBracketHighlight);
    cx.observe_new(|editor: &mut Editor, _, cx: &mut Context<Editor>| {
        if !editor.mode().is_full() || editor.buffer().read(cx).as_singleton().is_none() {
            return;
        }
        cx.subscribe_self(|_, event: &EditorEvent, cx| {
            if matches!(
                event,
                EditorEvent::SelectionsChanged { .. } | EditorEvent::BufferEdited
            ) {
                let editor = cx.entity();
                cx.defer(move |cx| refresh(&editor, cx));
            }
        })
        .detach();
    })
    .detach();
}

/// The main caret, the brace beside it and its match, in buffer offsets, with the styles 34 and
/// 35 paint in.
fn find(
    editor: &Entity<Editor>,
    cx: &mut App,
) -> Option<(usize, Option<usize>, Option<usize>, [HighlightStyle; 2])> {
    let buffer: Entity<Buffer> = editor.read(cx).buffer().read(cx).as_singleton()?;
    let caret = editor.update(cx, |editor, cx| {
        let display = editor.display_snapshot(cx);
        editor
            .selections
            .newest::<MultiBufferOffset>(&display)
            .head()
            .0
    });
    let styled =
        crate::highlight::with_mirror(&buffer, [BRACE_LIGHT, BRACE_BAD], cx, |lexed, styles| {
            let (at, opposite) = brace::find(lexed, caret);
            (at, opposite, styles)
        });
    let (at, opposite, styles) = match styled {
        Some(found) => found,
        None => {
            let snapshot = buffer.read(cx).text_snapshot();
            let (at, opposite) = brace::find(&Unstyled(&snapshot), caret);
            (at, opposite, fallback_styles(cx))
        }
    };
    Some((caret, at, opposite, styles))
}

/// Styles 34 and 35 from the painted styles' widgets, for a document with no current mirror.
fn fallback_styles(cx: &App) -> [HighlightStyle; 2] {
    ["Brace highlight style", "Bad brace colour"].map(|name| {
        let style = crate::highlight::widget(name, cx);
        let colour = |rgb: Option<[u8; 3]>| {
            rgb.map(|[r, g, b]| gpui::rgb(u32::from_be_bytes([0, r, g, b])).into())
        };
        HighlightStyle {
            color: colour(style.as_ref().and_then(|s| s.fg.rgb())),
            background_color: colour(style.as_ref().and_then(|s| s.bg.rgb())),
            ..Default::default()
        }
    })
}

/// `braceMatch`: `SCI_BRACEHIGHLIGHT` on a matched pair, `SCI_BRACEBADLIGHT` on a lone brace,
/// nothing without one.
pub(crate) fn refresh(editor: &Entity<Editor>, cx: &mut App) {
    let Some((_, at, opposite, [light, bad])) = find(editor, cx) else {
        return;
    };
    let one = |at: usize| at..at + 1;
    let (ranges, style): (Vec<Range<usize>>, _) = match (at, opposite) {
        (Some(at), Some(opposite)) => (vec![one(at), one(opposite)], light),
        (Some(at), None) => (vec![one(at)], bad),
        _ => (Vec::new(), light),
    };
    editor.update(cx, |editor, cx| {
        editor.clear_highlights(HighlightKey::MatchingBracket, cx);
        if ranges.is_empty() {
            return;
        }
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let anchors = ranges
            .into_iter()
            .map(|range| {
                snapshot.anchor_after(MultiBufferOffset(range.start))
                    ..snapshot.anchor_before(MultiBufferOffset(range.end))
            })
            .collect();
        editor.highlight_text(HighlightKey::MatchingBracket, anchors, style, cx);
    });
}

pub(crate) fn run(
    name: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> crate::commands::Done {
    if let Some(editor) = workspace.active_item_as::<Editor>(cx) {
        perform(name, &editor, window, cx);
    }
    crate::commands::done()
}

/// `IDM_SEARCH_GOTOMATCHINGBRACE` moves the caret to the match (`SCI_GOTOPOS`);
/// `IDM_SEARCH_SELECTMATCHINGBRACES` selects from the first brace through the second
/// (`SCI_SETSEL`, caret after the later one). Nothing without a match.
fn perform(name: &str, editor: &Entity<Editor>, window: &mut Window, cx: &mut App) {
    let Some((_, Some(at), Some(opposite), _)) = find(editor, cx) else {
        return;
    };
    let range = if name == "IDM_SEARCH_GOTOMATCHINGBRACE" {
        opposite..opposite
    } else {
        at.min(opposite)..at.max(opposite) + 1
    };
    editor.update(cx, |editor, cx| {
        editor.change_selections(
            SelectionEffects::scroll(Autoscroll::fit()),
            window,
            cx,
            |selections| {
                selections
                    .select_ranges([MultiBufferOffset(range.start)..MultiBufferOffset(range.end)])
            },
        );
    });
}

#[cfg(test)]
mod tests;
