//! Brace matching (03-editing, EDIT-BRACE-1): after each selection change or edit, the brace
//! beside the caret and its match paint in *Brace highlight style* (34), an unmatched one in
//! *Bad brace colour* (35) (`Notepad_plus::braceMatch`, `Notepad_plus.cpp:3218-3250`, from
//! `NppNotification.cpp:469`), by `npp_core::brace`. Zed's own bracket highlight is off
//! ([`NoMatchingBracketHighlight`]). Search › Go to Matching Brace and Select All Between
//! Matching Braces take the same brace (`NppCommands.cpp:1943-1962`).
//!
//! Tag matching (EDIT-TAG-1) runs right after, as `NppNotification.cpp:471-475` does: with
//! `TagsMatchHighLight` on, in XML, HTML, PHP, ASP and JSP, the tag at the caret and its match
//! paint in *Tags match highlighting* (indicator 27) and, with `TagAttrHighLight`, its attributes
//! in *Tags attribute* (26), by `npp_core::xml_tags`.

use std::collections::HashMap;
use std::ops::Range;

use editor::{Editor, EditorEvent, HighlightKey, MultiBufferOffset, NoMatchingBracketHighlight};
use editor::{SelectionEffects, scroll::Autoscroll};
use gpui::{App, Context, Entity, EntityId, Global, HighlightStyle, Hsla, Window};
use language::Buffer;
use npp_core::brace::{self, Styled};
use npp_core::search::marks::LAYERS;
use npp_core::xml_tags;
use workspace::Workspace;

use crate::preferences::Preferences;

/// The background layers tag matching paints: after the edge's (`edge::KEY`).
pub(crate) const TAG_KEY: HighlightKey = HighlightKey::HighlightsTreeView(LAYERS + 3);
pub(crate) const ATTR_KEY: HighlightKey = HighlightKey::HighlightsTreeView(LAYERS + 4);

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
    /// Inside a character it is one of its trail bytes, `0x80..=0xBF`, never a brace: the rope
    /// reads only at character boundaries.
    fn byte(&self, at: usize) -> u8 {
        let rope = self.0.as_rope();
        if !rope.is_char_boundary(at) {
            return 0x80;
        }
        // The whole character, whose first byte is the one at `at`.
        let end = rope.clip_offset(at + 1, text::Bias::Right);
        self.0
            .bytes_in_range(at..end)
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
    /// Whole characters are read, and the parts outside `range` dropped.
    fn bytes(&self, range: Range<usize>) -> Vec<u8> {
        let rope = self.0.as_rope();
        let start = rope.clip_offset(range.start, text::Bias::Left);
        let end = rope.clip_offset(range.end, text::Bias::Right);
        let mut bytes = Vec::with_capacity(end - start);
        for chunk in self.0.bytes_in_range(start..end) {
            bytes.extend_from_slice(chunk);
        }
        bytes.truncate(range.end - start);
        bytes.drain(..range.start - start);
        bytes
    }
}

/// Each full editor's last `braceMatch` result: whether the caret was beside a brace with a match,
/// which enables Go to Matching Brace and Select All In-between (`Notepad_plus.cpp:3246-3248`,
/// CMD-STATE-1). A document whose `allowBraceMach` is off leaves it as it was, as `braceMatch`
/// returns before `enableCommand`.
#[derive(Default)]
struct Matched(HashMap<EntityId, bool>);

impl Global for Matched {}

/// Whether the menu bar enables the brace items for `editor` (CMD-STATE-1): enabled, as the
/// resource file has them, until [`refresh`] has scanned it.
pub(crate) fn matched(editor: EntityId, cx: &App) -> bool {
    cx.try_global::<Matched>()
        .and_then(|matched| matched.0.get(&editor).copied())
        .unwrap_or(true)
}

pub(crate) fn init(cx: &mut App) {
    cx.set_global(NoMatchingBracketHighlight);
    cx.observe_new(|editor: &mut Editor, _, cx: &mut Context<Editor>| {
        if !editor.mode().is_full() || editor.buffer().read(cx).as_singleton().is_none() {
            return;
        }
        let id = cx.entity_id();
        cx.on_release(move |_, cx| {
            if cx.has_global::<Matched>() {
                cx.global_mut::<Matched>().0.remove(&id);
            }
        })
        .detach();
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
type Found = (usize, Option<usize>, Option<usize>, [HighlightStyle; 2]);

#[cfg(test)]
thread_local! {
    /// How many times [`find`] scanned a document, for the tests.
    pub(crate) static SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The newest caret's buffer offset.
fn caret(editor: &Entity<Editor>, cx: &mut App) -> usize {
    editor.update(cx, |editor, cx| {
        let display = editor.display_snapshot(cx);
        editor
            .selections
            .newest::<MultiBufferOffset>(&display)
            .head()
            .0
    })
}

/// What [`Found`] holds, at the newest caret.
fn find(editor: &Entity<Editor>, cx: &mut App) -> Option<Found> {
    let buffer: Entity<Buffer> = editor.read(cx).buffer().read(cx).as_singleton()?;
    #[cfg(test)]
    SCANS.with(|scans| scans.set(scans.get() + 1));
    let caret = caret(editor, cx);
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
/// nothing without one. A document whose `allowBraceMach` is off (VIEW-LARGE-1) is not scanned
/// at all: `braceMatch` returns first (`Notepad_plus.cpp:3221-3223`). Tag matching is not gated
/// (`NppNotification.cpp:469-475`).
pub(crate) fn refresh(editor: &Entity<Editor>, cx: &mut App) {
    crate::highlight::refresh_selection_text(editor, cx);
    let Some(buffer) = editor.read(cx).buffer().read(cx).as_singleton() else {
        return;
    };
    refresh_tags(editor, caret(editor, cx), cx);
    let allowed = crate::documents::large_file::allows(
        buffer.entity_id(),
        crate::documents::Documents::allow_brace_match,
        cx,
    );
    let found = allowed.then(|| find(editor, cx)).flatten();
    if allowed {
        let now = matches!(found, Some((_, Some(_), Some(_), _)));
        let id = editor.entity_id();
        let was = cx.default_global::<Matched>().0.insert(id, now);
        if was.unwrap_or(true) != now {
            crate::menus::editor_changed(editor.clone(), cx);
        }
    }
    let one = |at: usize| at..at + 1;
    let (ranges, style): (Vec<Range<usize>>, _) = match found {
        Some((_, Some(at), Some(opposite), [light, _])) => (vec![one(at), one(opposite)], light),
        Some((_, Some(at), None, [_, bad])) => (vec![one(at)], bad),
        _ => (Vec::new(), HighlightStyle::default()),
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

/// *Tags match highlighting* and *Tags attribute*'s `bgColor`, drawn as round boxes with alpha
/// 100 of 255 (`ScintillaEditView.cpp:446-458`); `8000FF` and yellow where the styles set none
/// (`:1780-1788`).
pub(crate) fn tag_colours(cx: &App) -> [Hsla; 2] {
    [
        ("Tags match highlighting", [0x80, 0x00, 0xFF]),
        ("Tags attribute", [0xFF, 0xFF, 0x00]),
    ]
    .map(|(name, default)| {
        let [r, g, b] = crate::highlight::widget(name, cx)
            .and_then(|style| style.bg.rgb())
            .unwrap_or(default);
        gpui::rgba(u32::from_be_bytes([r, g, b, 100])).into()
    })
}

/// `tagMatch(doHiliteAttr)`: what `npp_core::xml_tags` lights at `caret`, nothing with
/// `TagsMatchHighLight` off, in another language, or while the styles lag the text.
fn tags_at(editor: &Entity<Editor>, caret: usize, cx: &App) -> xml_tags::Lit {
    let lit = || {
        let config = &cx.try_global::<Preferences>()?.config;
        if config.value("TagsMatchHighLight", None) != Some("yes") {
            return None;
        }
        let attributes =
            config.value("TagsMatchHighLight", Some("TagAttrHighLight")) == Some("yes");
        let buffer = editor.read(cx).buffer().read(cx).as_singleton()?;
        let (lang, _) = crate::highlight::document_language(buffer.entity_id(), cx)?;
        let name = buffer
            .read(cx)
            .file()
            .map(|file| file.file_name(cx).to_owned())
            .unwrap_or_default();
        let match_case = xml_tags::matches_case(lang, &name)?;
        crate::highlight::with_mirror(&buffer, [], cx, |lexed, []| {
            xml_tags::tag_match(lexed, caret, lang, match_case, attributes)
        })
    };
    lit().unwrap_or_default()
}

fn refresh_tags(editor: &Entity<Editor>, caret: usize, cx: &mut App) {
    let lit = tags_at(editor, caret, cx);
    let [tag, attribute] = tag_colours(cx);
    editor.update(cx, |editor, cx| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        for (key, ranges, colour) in [
            (TAG_KEY, &lit.tags, tag),
            (ATTR_KEY, &lit.attributes, attribute),
        ] {
            if ranges.is_empty() {
                editor.clear_background_highlights(key, cx);
                continue;
            }
            let anchors: Vec<_> = ranges
                .iter()
                .map(|range| {
                    snapshot.anchor_after(MultiBufferOffset(range.start))
                        ..snapshot.anchor_before(MultiBufferOffset(range.end))
                })
                .collect();
            editor.highlight_background(key, &anchors, move |_, _| colour, cx);
        }
    });
}

/// Every open editor again, after `config.xml` changed: turning tag matching off clears it
/// (`NPPM_INTERNAL_CLEARINDICATORTAGMATCH`, `preferenceDlg.cpp:5198-5214`).
pub(crate) fn refresh_all(cx: &mut App) {
    for editor in crate::edge::editors(cx) {
        refresh(&editor, cx);
    }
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
