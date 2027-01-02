//! Find on the active document (SRCH-FIND-1): the Notepad++ view of its buffer, the text with each
//! break's real bytes (M3 plan, "Coordinates"), searched by `npp_core::search`.
//!
//! Each buffer keeps one search document while its text and format stay as they were: Notepad++'s
//! regex wrapper is stateful (an empty match does not repeat where the last search ended,
//! `BoostRegExSearch.cxx:296-330`), so a fresh one per search would never move Find Next past `^`.
//! An edit or a format change rebuilds it, as Scintilla's watcher resets that state on an edit.

use std::collections::HashMap;
use std::ops::Range;

use std::sync::Arc;

use editor::display_map::{
    BlockContext, BlockPlacement, BlockProperties, BlockStyle, CustomBlockId,
};
use editor::{Editor, EditorEvent, MultiBufferOffset, SelectionEffects, scroll::Autoscroll};
use gpui::{
    App, BorrowAppContext, Entity, EntityId, Global, InteractiveElement as _, IntoElement as _,
    ParentElement as _, Styled as _, Subscription, WeakEntity, Window, div,
};
use language::Buffer;
use npp_core::doc::{self, Format, View};
use npp_core::search::{Direction, Error, Options, Searcher, Status, word_at};
use ui::{Label, LabelCommon as _, LabelSize};

/// A buffer's view and search document, valid while the buffer is at `based_on` in `format`.
pub(crate) struct Engine {
    buffer: WeakEntity<Buffer>,
    based_on: text::BufferSnapshot,
    format: Format,
    pub(crate) view: View,
    pub(crate) searcher: Searcher,
}

#[derive(Default)]
struct Engines(HashMap<EntityId, Engine>);

impl Global for Engines {}

/// The editor's selections in view offsets: every range in the order it was made, as Scintilla
/// keeps them (`Selection::RangesCopy`), and which of them is the main one, where searches start.
#[derive(Clone)]
pub(crate) struct Selections {
    pub(crate) ranges: Vec<Range<usize>>,
    pub(crate) main: usize,
}

impl Selections {
    /// One range, which is the main one: what a match selects.
    pub(crate) fn one(range: Range<usize>) -> Self {
        Selections {
            ranges: vec![range],
            main: 0,
        }
    }

    pub(crate) fn main(&self) -> Range<usize> {
        self.ranges[self.main].clone()
    }

    /// [`Query::Selected`]'s text, the main range expanded to the word at its caret when empty;
    /// "" when there is none or it is over `limit` characters. Whether it expanded to a word.
    pub(crate) fn take_text(&mut self, engine: &Engine, limit: usize) -> (String, bool) {
        self.take_text_expanding(engine, limit, true)
    }

    /// [`Self::take_text`], expanding an empty range to its word only when `expand`
    /// (`getSelectedTextToWChar(expand)`, `ScintillaEditView.cpp:2861-2872`).
    fn take_text_expanding(
        &mut self,
        engine: &Engine,
        limit: usize,
        expand: bool,
    ) -> (String, bool) {
        let main = self.main();
        let mut expanded = false;
        if main.is_empty() {
            if !expand {
                return (String::new(), false);
            }
            let word = word_at(engine.view.text(), main.start);
            if word.is_empty() {
                return (String::new(), false);
            }
            self.ranges[self.main] = word;
            expanded = true;
        }
        let text = self.text(engine);
        if text.chars().count() > limit {
            return (String::new(), expanded);
        }
        (text, expanded)
    }

    /// `SCI_GETSELTEXT` (`Editor::CopySelectionRange`, `Editor.cxx:4493-4514`): one range's text,
    /// or with several each range followed by the document's EOL.
    pub(crate) fn text(&self, engine: &Engine) -> String {
        let view = engine.view.text();
        if let [range] = self.ranges.as_slice() {
            return view[range.clone()].to_owned();
        }
        let eol = match engine.format.eol {
            Some(doc::Eol::Windows) => "\r\n",
            Some(doc::Eol::Mac) => "\r",
            Some(doc::Eol::Unix) | None => "\n",
        };
        let mut text = String::new();
        for range in &self.ranges {
            text.push_str(&view[range.clone()]);
            text.push_str(eol);
        }
        text
    }
}

/// Runs `search` on the view of `editor`'s document with its selections in view offsets,
/// then selects the view ranges it returns, the main one newest, unfolded and centered as
/// `displaySectionCentered` shows a match (`FindReplaceDlg.cpp:257-296`). None, with nothing done, for an editor that shows no single
/// document, a document Tessera could not decode, or one with no view (a lone CR in its text).
pub(crate) fn with_view<R>(
    editor: &Entity<Editor>,
    window: &mut Window,
    cx: &mut App,
    search: impl FnOnce(&mut Engine, Selections) -> (Option<Selections>, R),
) -> Option<R> {
    let (buffer, mut selections) = selections_of(editor, cx)?;
    let (Some(format), _) = crate::documents::global(cx)?.format_of(&buffer, cx)? else {
        return None;
    };
    cx.default_global::<Engines>();
    let (select, result) = cx.update_global(|engines: &mut Engines, cx| {
        let engine = engines.engine(&buffer, format, cx)?;
        for range in &mut selections.ranges {
            *range = engine.view.to_view(range.start)..engine.view.to_view(range.end);
        }
        let (select, result) = search(engine, selections);
        let select = select.map(|mut selections| {
            for range in &mut selections.ranges {
                *range = engine.view.to_lf(range.start)..engine.view.to_lf(range.end);
            }
            selections
        });
        Some((select, result))
    })?;
    if let Some(selections) = select {
        select_lf(editor, selections, window, cx);
    }
    Some(result)
}

/// The document `editor` shows and its selections in LF offsets, oldest first.
fn selections_of(editor: &Entity<Editor>, cx: &mut App) -> Option<(Entity<Buffer>, Selections)> {
    editor.update(cx, |editor, cx| {
        let buffer = editor.buffer().read(cx).as_singleton()?;
        let display = editor.display_snapshot(cx);
        let newest = editor.selections.newest_anchor().id;
        let mut all = editor.selections.all::<MultiBufferOffset>(&display);
        all.sort_by_key(|selection| selection.id);
        let main = all.iter().position(|selection| selection.id == newest)?;
        let ranges: Vec<Range<usize>> = all
            .iter()
            .map(|selection| selection.start.0..selection.end.0)
            .collect();
        Some((buffer, Selections { ranges, main }))
    })
}

/// Selects LF ranges, the main one newest, unfolded and centered.
fn select_lf(
    editor: &Entity<Editor>,
    Selections { mut ranges, main }: Selections,
    window: &mut Window,
    cx: &mut App,
) {
    // Zed's newest selection, the last one made, is Notepad++'s main one.
    let main = ranges.remove(main);
    ranges.push(main);
    editor.update(cx, |editor, cx| {
        let effects = SelectionEffects::scroll(Autoscroll::center()).unfold();
        editor.change_selections(effects, window, cx, |selections| {
            selections.select_ranges(
                ranges
                    .into_iter()
                    .map(|range| MultiBufferOffset(range.start)..MultiBufferOffset(range.end)),
            )
        });
    });
}

/// What Replace All did, for the dialog's status line.
pub(crate) enum Replaced {
    /// The occurrences replaced, and the failure that stopped it after them, if one did.
    Done(usize, Option<Error>),
    /// The document is read-only: nothing was searched.
    ReadOnly,
    Failed(Error),
}

/// Replace All (`IDREPLACEALL`, `FindReplaceDlg.cpp:2542-2604`) on `editor`'s document: a
/// read-only one is refused first; the replacements, edits of the Notepad++ view, go to the
/// buffer as one undoable edit (`Documents::apply_view_edits`). With In selection, the selection
/// becomes the replaced range (`:3445-3451`). The search document is dropped after, whatever
/// happened: it holds the replaced text even when the buffer did not take it. None for an
/// editor or document `with_view` cannot search.
pub(crate) fn replace_all(
    editor: &Entity<Editor>,
    query: &str,
    replacement: &str,
    options: &Options,
    window: &mut Window,
    cx: &mut App,
) -> Option<Replaced> {
    let (buffer, mut selections) = selections_of(editor, cx)?;
    let documents = crate::documents::global(cx)?;
    let (format, read_only) = documents.format_of(&buffer, cx)?;
    if read_only {
        return Some(Replaced::ReadOnly);
    }
    let format = format?;
    cx.default_global::<Engines>();
    let (based_on, replaced) = cx.update_global(|engines: &mut Engines, cx| {
        let engine = engines.engine(&buffer, format.clone(), cx)?;
        let main = selections.main();
        let main = engine.view.to_view(main.start)..engine.view.to_view(main.end);
        let replaced = engine
            .searcher
            .replace_all(query, replacement, options, main)
            .map(|replaced| {
                let edits: Vec<(Range<usize>, &str)> = replaced
                    .edits
                    .iter()
                    .map(|(range, text)| (range.clone(), text.as_str()))
                    .collect();
                (engine.view.apply(&edits), replaced)
            });
        let based_on = engine.based_on.clone();
        engines.0.remove(&buffer.entity_id());
        Some((based_on, replaced))
    })?;
    let (applied, replaced) = match replaced {
        Ok(replaced) => replaced,
        Err(error) => return Some(Replaced::Failed(error)),
    };
    if replaced.count == 0 {
        return Some(Replaced::Done(0, replaced.stopped));
    }
    let applied = match applied {
        Ok(applied) => applied,
        Err(error) => {
            log::error!("Replace All: the view edits do not apply: {error:?}");
            return Some(Replaced::Done(0, None));
        }
    };
    match documents.apply_view_edits(&buffer, &based_on, &format, &applied, cx) {
        Ok(()) => {}
        Err(
            crate::documents::Refusal::ReadOnly(..) | crate::documents::Refusal::ReadOnlyFile(_),
        ) => {
            return Some(Replaced::ReadOnly);
        }
        Err(refusal) => {
            log::error!("Replace All: the buffer refused the edits: {refusal:?}");
            return Some(Replaced::Done(0, None));
        }
    }
    if let Some(range) = replaced.selection {
        with_view(editor, window, cx, |engine, _| {
            selections =
                Selections::one(engine.view.to_lf(range.start)..engine.view.to_lf(range.end));
            (None, ())
        });
        select_lf(editor, selections, window, cx);
    }
    Some(Replaced::Done(replaced.count, replaced.stopped))
}

/// What Replace did, for the dialog's status line.
pub(crate) enum ReplacedOne {
    Done(npp_core::search::Replace),
    /// The document is read-only: nothing was searched.
    ReadOnly,
    Failed(Error),
}

/// Replace (`processReplace`, `FindReplaceDlg.cpp:3185-3317`) on `editor`'s document from its
/// main selection, `stop` being `replaceStopsWithoutFindingNext`. An empty query does nothing
/// and a read-only document is refused (`:3189-3198`). A replacement goes to the buffer as one
/// undoable edit (`Documents::apply_view_edits`), and the search document is rebased on the
/// edited buffer: its state after the second search is what the next Find Next continues
/// (`BoostRegExSearch.cxx:144-163`). None for an empty query, an editor or document
/// `with_view` cannot search, or edits the buffer refused (logged).
pub(crate) fn replace(
    editor: &Entity<Editor>,
    query: &str,
    replacement: &str,
    options: &Options,
    stop: bool,
    window: &mut Window,
    cx: &mut App,
) -> Option<ReplacedOne> {
    use npp_core::search::{Next, Replace};
    if query.split('\0').next().unwrap_or_default().is_empty() {
        return None;
    }
    let (buffer, selections) = selections_of(editor, cx)?;
    let documents = crate::documents::global(cx)?;
    let (format, read_only) = documents.format_of(&buffer, cx)?;
    if read_only {
        return Some(ReplacedOne::ReadOnly);
    }
    let format = format?;
    // `SCI_CALLTIPCANCEL` before each search (`:3009`).
    cancel_call_tip(cx);
    cx.default_global::<Engines>();
    let (based_on, done, applied) = cx.update_global(|engines: &mut Engines, cx| {
        let engine = engines.engine(&buffer, format.clone(), cx)?;
        let main = selections.main();
        let main = engine.view.to_view(main.start)..engine.view.to_view(main.end);
        let done = engine
            .searcher
            .replace(query, replacement, options, main, stop);
        let applied = match &done {
            Ok(Some(Replace::Replaced { edit, .. })) => {
                Some(engine.view.apply(&[(edit.0.clone(), edit.1.as_str())]))
            }
            _ => None,
        };
        Some((engine.based_on.clone(), done, applied))
    })?;
    let done = match done {
        Ok(Some(done)) => done,
        Ok(None) => return None,
        Err(error) => return Some(ReplacedOne::Failed(error)),
    };
    if let Some(applied) = applied {
        let drop_engine = |cx: &mut App| {
            cx.update_global(|engines: &mut Engines, _| engines.0.remove(&buffer.entity_id()));
        };
        let applied = match applied {
            Ok(applied) => applied,
            Err(error) => {
                log::error!("Replace: the view edit does not apply: {error:?}");
                drop_engine(cx);
                return None;
            }
        };
        match documents.apply_view_edits(&buffer, &based_on, &format, &applied, cx) {
            Ok(()) => {}
            Err(
                crate::documents::Refusal::ReadOnly(..)
                | crate::documents::Refusal::ReadOnlyFile(_),
            ) => {
                drop_engine(cx);
                return Some(ReplacedOne::ReadOnly);
            }
            Err(refusal) => {
                log::error!("Replace: the buffer refused the edit: {refusal:?}");
                drop_engine(cx);
                return None;
            }
        }
        let format = documents
            .format_of(&buffer, cx)
            .and_then(|(format, _)| format);
        cx.update_global(|engines: &mut Engines, cx| engines.rebase(&buffer, format, cx));
    }
    // The calltip tests the raw match (`FindReplaceDlg.cpp:3152-3166`), not its selection.
    let (select, empty) = match &done {
        Replace::NotFound => (None, false),
        Replace::Selected(found) => (Some(found.selection.clone()), found.target.is_empty()),
        Replace::Replaced { caret, next, .. } => match next {
            Next::Found(found) => (Some(found.selection.clone()), found.target.is_empty()),
            Next::Stopped | Next::NotFound | Next::Failed(_) => (Some(*caret..*caret), false),
        },
    };
    if let Some(range) = select {
        with_view(editor, window, cx, |_, _| {
            (Some(Selections::one(range)), ())
        });
        if empty {
            show_call_tip(editor, cx);
        }
    }
    Some(ReplacedOne::Done(done))
}

impl Engines {
    /// Keeps `buffer`'s engine, whose searcher already has an edit the buffer then took, as the
    /// engine of the buffer now: its snapshot, `format` and view, when that view's text is the
    /// searcher's. Otherwise, or without a format, the engine goes and the next search rebuilds.
    fn rebase(&mut self, buffer: &Entity<Buffer>, format: Option<Format>, cx: &App) {
        let id = buffer.entity_id();
        let Some(mut engine) = self.0.remove(&id) else {
            return;
        };
        let Some(format) = format else {
            return;
        };
        let snapshot = buffer.read(cx).text_snapshot();
        let Ok(view) = doc::view(&snapshot.text(), &format) else {
            return;
        };
        if view.text() != engine.searcher.text() {
            log::error!("Replace: the search document and the buffer differ; rebuilt");
            return;
        }
        engine.based_on = snapshot;
        engine.format = format;
        engine.view = view;
        self.0.insert(id, engine);
    }

    /// `buffer`'s engine, rebuilt when its text or format changed. Engines of dropped buffers go.
    fn engine(&mut self, buffer: &Entity<Buffer>, format: Format, cx: &App) -> Option<&mut Engine> {
        self.0.retain(|_, engine| engine.buffer.upgrade().is_some());
        let snapshot = buffer.read(cx).text_snapshot();
        let id = buffer.entity_id();
        let current = self.0.get(&id).is_some_and(|engine| {
            engine.based_on.version() == snapshot.version() && engine.format == format
        });
        if !current {
            let view = doc::view(&snapshot.text(), &format).ok()?;
            let searcher = Searcher::new(view.text());
            self.0.insert(
                id,
                Engine {
                    buffer: buffer.downgrade(),
                    based_on: snapshot,
                    format,
                    view,
                    searcher,
                },
            );
        }
        self.0.get_mut(&id)
    }
}

/// The text a Find Next searches for.
pub(crate) enum Query {
    Text(String),
    /// The selected text as `getSelectedTextToWChar` takes it (`ScintillaEditView.cpp:2862-2872`,
    /// `expand = true`): every selection joined as `SCI_GETSELTEXT` joins them; with an empty
    /// main selection the word at its caret, which becomes the main selection
    /// (`SCI_SETSELECTIONSTART` sets the main range only, `Editor.cxx:6900-6909`). Over `limit`
    /// characters it is not searched for (`fillFindWhatThreshold`, `FindReplaceDlg.cpp:5707`).
    Selected {
        limit: usize,
    },
}

/// What a Find Next did, for the Find dialog's status line (SRCH-STAT-1).
pub(crate) enum Outcome {
    Found(Status),
    NotFound,
    Failed(Error),
}

/// `processFindNext` (`FindReplaceDlg.cpp:2972-3179`) on `editor`'s document from its main
/// selection: the match is selected; when none is found every range stays (`:3141-3142`). None,
/// with nothing searched, for an empty query (`:2983`) or a document `with_view` cannot search.
/// Returns the text searched for, with what happened.
pub(crate) fn find_next(
    editor: &Entity<Editor>,
    query: Query,
    options: &Options,
    window: &mut Window,
    cx: &mut App,
) -> Option<(String, Outcome)> {
    let mut empty = false;
    let result = with_view(editor, window, cx, |engine, mut selections| {
        let (text, expanded) = match query {
            Query::Text(text) => (text, false),
            Query::Selected { limit } => selections.take_text(engine, limit),
        };
        let kept = expanded.then_some(selections.clone());
        if text.is_empty() {
            return (kept, None);
        }
        let outcome = match engine.searcher.find_next(&text, options, selections.main()) {
            Ok(Some(found)) => {
                empty = found.target.is_empty();
                return (
                    Some(Selections::one(found.selection)),
                    Some((text, Outcome::Found(found.status))),
                );
            }
            Ok(None) => Outcome::NotFound,
            Err(error) => Outcome::Failed(error),
        };
        (kept, Some((text, outcome)))
    })
    .flatten();
    if result.is_some() {
        // `SCI_CALLTIPCANCEL` before each search (`FindReplaceDlg.cpp:3009`).
        cancel_call_tip(cx);
    }
    // The raw match, not its selection: a match on the LF of a CR LF has a length though its
    // selection may collapse (`FindReplaceDlg.cpp:3152-3166`).
    if let Some((_, Outcome::Found(_))) = &result
        && empty
    {
        show_call_tip(editor, cx);
    }
    result
}

/// The calltip a zero-length match shows, while it does.
struct CallTip {
    editor: WeakEntity<Editor>,
    block: CustomBlockId,
    _subscription: Subscription,
}

#[derive(Default)]
struct CallTips(Option<CallTip>);

impl Global for CallTips {}

/// "^ zero length match" under a zero-length match, at the caret (`FindReplaceDlg.cpp:3161-3166`,
/// `SCI_CALLTIPSHOW` at the match). Scintilla draws a call tip over the text; Tessera puts it
/// in a one-line block under the line, at the match's column (an exception). It goes with
/// the next search, Close, an edit or the caret moving off the match (Scintilla cancels it on
/// key commands and clicks, `ScintillaBase.cxx:185-201`, `:587`).
fn show_call_tip(editor: &Entity<Editor>, cx: &mut App) {
    let head = editor.update(cx, |editor, _| editor.selections.newest_anchor().head());
    let block = editor.update(cx, |editor, cx| {
        let render = Arc::new(|cx: &mut BlockContext| {
            div()
                .debug_selector(|| "zero-length-calltip".to_owned())
                .pl(cx.anchor_x)
                .child(Label::new("^ zero length match").size(LabelSize::Small))
                .into_any_element()
        });
        editor.insert_blocks(
            [BlockProperties {
                placement: BlockPlacement::Below(head),
                height: Some(1),
                style: BlockStyle::Flex,
                render,
                priority: 0,
            }],
            None,
            cx,
        )[0]
    });
    // The version shown at: Replace's own edit reaches the editor as `BufferEdited` only after
    // the tip is shown, and must not cancel it.
    let version = |editor: &Entity<Editor>, cx: &App| {
        let buffer = editor.read(cx).buffer().read(cx).as_singleton()?;
        Some(buffer.read(cx).version())
    };
    let shown_at = version(editor, cx);
    let subscription = cx.subscribe(editor, move |editor, event: &EditorEvent, cx| {
        let moved = match event {
            EditorEvent::BufferEdited => version(&editor, cx) != shown_at,
            EditorEvent::SelectionsChanged { .. } => {
                let newest = editor.read(cx).selections.newest_anchor();
                newest.start != newest.end || newest.head() != head
            }
            _ => false,
        };
        if moved {
            cx.defer(cancel_call_tip);
        }
    });
    cx.set_global(CallTips(Some(CallTip {
        editor: editor.downgrade(),
        block,
        _subscription: subscription,
    })));
}

/// `SCI_CALLTIPCANCEL`: removes the zero-length calltip, if one is shown.
pub(crate) fn cancel_call_tip(cx: &mut App) {
    if !cx.has_global::<CallTips>() {
        return;
    }
    let Some(tip) = cx.global_mut::<CallTips>().0.take() else {
        return;
    };
    if let Some(editor) = tip.editor.upgrade() {
        editor.update(cx, |editor, cx| {
            editor.remove_blocks([tip.block].into_iter().collect(), None, cx)
        });
    }
}

/// `getSelectedTextToWChar` with `expand` (`ScintillaEditView.cpp:2862-2872`): the selected text,
/// a caret's word selected first, at most `limit` characters ("" past that or with nothing).
pub(crate) fn selected_text(
    editor: &Entity<Editor>,
    limit: usize,
    expand: bool,
    window: &mut Window,
    cx: &mut App,
) -> Option<String> {
    with_view(editor, window, cx, |engine, mut selections| {
        let (text, expanded) = selections.take_text_expanding(engine, limit, expand);
        (expanded.then_some(selections), text)
    })
}

/// The selection's size as the Find dialog's activation reads it (SRCH-INSEL-1): the main
/// range's characters in the view (`SCI_COUNTCHARACTERS`, a CR LF counting two) and whether
/// there are several ranges.
pub(crate) fn selection_size(
    editor: &Entity<Editor>,
    window: &mut Window,
    cx: &mut App,
) -> Option<(usize, bool)> {
    with_view(editor, window, cx, |engine, selections| {
        let characters = engine.view.text()[selections.main()].chars().count();
        (None, (characters, selections.ranges.len() > 1))
    })
}

/// Count (`processAll(ProcessCountAll)`) of `query` from the main selection.
pub(crate) fn count(
    editor: &Entity<Editor>,
    query: &str,
    options: &Options,
    window: &mut Window,
    cx: &mut App,
) -> Option<Result<npp_core::search::Count, Error>> {
    with_view(editor, window, cx, |engine, selections| {
        let count = engine.searcher.count(query, options, selections.main());
        (None, count)
    })
}

/// What Find All found in one document: its hit-bearing lines, and the hits in it.
pub(crate) struct FoundAll {
    pub(crate) lines: npp_core::search::finder::HitLines,
    /// The search ran on a selection that is not the whole document (`isEntire` false).
    pub(crate) selection: bool,
    pub(crate) hits: Result<Vec<Range<usize>>, Error>,
}

/// Find All (`processAll(ProcessFindAll)`) on `editor`'s document: with In selection over the
/// main selection unless it covers the whole document (`findInCurrentFile`,
/// `Notepad_plus.cpp:2502-2531`), else the whole document.
pub(crate) fn find_all(
    editor: &Entity<Editor>,
    query: &str,
    options: &Options,
    window: &mut Window,
    cx: &mut App,
) -> Option<FoundAll> {
    with_view(editor, window, cx, |engine, selections| {
        let main = selections.main();
        let len = engine.view.text().len();
        let selection = options.in_selection && (main.start > 0 || main.end < len);
        let options = Options {
            in_selection: selection,
            ..options.clone()
        };
        let hits = engine.searcher.find_all(query, &options, main);
        let lines = match &hits {
            Ok(found) => npp_core::search::finder::HitLines::extract(engine.view.text(), found),
            Err(_) => npp_core::search::finder::HitLines {
                total_lines: 0,
                lines: Vec::new(),
            },
        };
        (
            None,
            FoundAll {
                lines,
                selection,
                hits,
            },
        )
    })
}

/// Selects `range` of `editor`'s view, centered (`displaySectionCentered`), each end clamped to
/// the view and moved back to a character start: the document may have changed since.
pub(crate) fn select_view(
    editor: &Entity<Editor>,
    range: Range<usize>,
    window: &mut Window,
    cx: &mut App,
) {
    with_view(editor, window, cx, |engine, _| {
        let view = engine.view.text();
        let clamp = |at: usize| view.floor_char_boundary(at.min(view.len()));
        let (start, end) = (clamp(range.start), clamp(range.end));
        (Some(Selections::one(start..end.max(start))), ())
    });
}

/// Find (Volatile) Next and Previous (`NppCommands.cpp:1691-1712`): the selected text searched
/// for as Normal text, ignoring case and whole word, wrapping, in `direction`. Nothing happens
/// with no word at the caret.
pub(crate) fn volatile(
    editor: &Entity<Editor>,
    direction: Direction,
    window: &mut Window,
    cx: &mut App,
) -> Option<(String, Outcome)> {
    let options = Options {
        wrap: true,
        direction,
        ..Options::default()
    };
    let query = Query::Selected { limit: usize::MAX };
    find_next(editor, query, &options, window, cx)
}

#[cfg(test)]
pub(crate) mod tests {
    use editor::{Editor, MultiBufferOffset};
    use gpui::{Entity, TestAppContext};
    use npp_core::menu::CommandId;
    use workspace::{MultiWorkspace, Workspace};

    use crate::menus::NppCommand;

    /// A workspace window showing one file with `bytes`, and its editor.
    pub(crate) async fn open(
        bytes: &[u8],
        cx: &mut TestAppContext,
    ) -> (
        gpui::WindowHandle<MultiWorkspace>,
        Entity<Workspace>,
        Entity<Editor>,
        tempfile::TempDir,
    ) {
        let app_state = crate::tests::real_app_state(cx);
        let folder = tempfile::tempdir().expect("temporary folder");
        let path = folder
            .path()
            .canonicalize()
            .expect("canonical")
            .join("a.txt");
        std::fs::write(&path, bytes).expect("write");
        cx.update(|cx| crate::open_in_new_window(vec![path], app_state, cx))
            .await
            .expect("window");
        let window = cx
            .update(|cx| cx.windows()[0].downcast::<MultiWorkspace>())
            .expect("a workspace window");
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("window");
        // Real file system threads load the file.
        let mut editor = None;
        for _ in 0..400 {
            cx.run_until_parked();
            editor = workspace.read_with(cx, |workspace, cx| {
                workspace
                    .items(cx)
                    .find_map(|item| item.act_as::<Editor>(cx))
            });
            if editor.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        (window, workspace, editor.expect("an editor"), folder)
    }

    pub(crate) fn command(name: &str) -> NppCommand {
        let id: CommandId = npp_core::menu::commands()
            .iter()
            .find(|(_, _, id)| id.name == name)
            .unwrap_or_else(|| panic!("{name} is a command"))
            .2;
        NppCommand { id }
    }

    pub(crate) fn select(
        window: gpui::WindowHandle<MultiWorkspace>,
        editor: &Entity<Editor>,
        range: std::ops::Range<usize>,
        cx: &mut TestAppContext,
    ) {
        window
            .update(cx, |_, window, cx| {
                editor.update(cx, |editor, cx| {
                    editor.change_selections(Default::default(), window, cx, |s| {
                        s.select_ranges([
                            MultiBufferOffset(range.start)..MultiBufferOffset(range.end)
                        ])
                    })
                })
            })
            .expect("window");
    }

    pub(crate) fn selection(
        editor: &Entity<Editor>,
        cx: &mut TestAppContext,
    ) -> std::ops::Range<usize> {
        editor.update(cx, |editor, cx| {
            let display = editor.display_snapshot(cx);
            let selection = editor.selections.newest::<MultiBufferOffset>(&display);
            selection.start.0..selection.end.0
        })
    }

    pub(crate) fn send(
        window: gpui::WindowHandle<MultiWorkspace>,
        action: NppCommand,
        cx: &mut TestAppContext,
    ) {
        window
            .update(cx, |_, window, cx| {
                window.dispatch_action(Box::new(action), cx)
            })
            .expect("window");
        cx.run_until_parked();
    }

    /// The match is found in the view, with each break's real bytes, and selected in the
    /// editor's LF text. In "foo\r\nx\nfoo\nfoo\r\n" (buffer "foo\nx\nfoo\nfoo\n"), "foo" with
    /// its CR LF matches the last line only: a search of the LF text would take the third.
    /// Several selections search for their texts joined, each followed by the document's EOL
    /// (`SCI_GETSELTEXT`), from the main (newest) one: "foo\nbar\n" from 7..10.
    #[gpui::test]
    async fn volatile_joins_every_selection(cx: &mut TestAppContext) {
        let (window, _, editor, _folder) = open(b"foo xx bar\nfoo\nbar\nbar\n", cx).await;
        window
            .update(cx, |_, window, cx| {
                editor.update(cx, |editor, cx| {
                    editor.change_selections(Default::default(), window, cx, |s| {
                        s.select_ranges([
                            MultiBufferOffset(0)..MultiBufferOffset(3),
                            MultiBufferOffset(7)..MultiBufferOffset(10),
                        ])
                    })
                })
            })
            .expect("window");
        send(window, command("IDM_SEARCH_VOLATILE_FINDNEXT"), cx);
        assert_eq!(selection(&editor, cx), 11..19);
    }

    /// A caret main selection expands to its word and the others stay; when the joined text is
    /// not found, every range stays selected, the expanded one included (`SCI_SETSELECTIONSTART`
    /// changes only the main range, `Editor.cxx:668`; a failed search returns before selecting,
    /// `FindReplaceDlg.cpp:3141-3142`). "foo\nbar\n" does not occur in "foo xx bar\n".
    #[gpui::test]
    async fn volatile_not_found_keeps_every_selection(cx: &mut TestAppContext) {
        let (window, _, editor, _folder) = open(b"foo xx bar\n", cx).await;
        window
            .update(cx, |_, window, cx| {
                editor.update(cx, |editor, cx| {
                    editor.change_selections(Default::default(), window, cx, |s| {
                        s.select_ranges([
                            MultiBufferOffset(0)..MultiBufferOffset(3),
                            MultiBufferOffset(8)..MultiBufferOffset(8),
                        ])
                    })
                })
            })
            .expect("window");
        send(window, command("IDM_SEARCH_VOLATILE_FINDNEXT"), cx);
        let all = editor.update(cx, |editor, cx| {
            let display = editor.display_snapshot(cx);
            editor
                .selections
                .all::<MultiBufferOffset>(&display)
                .iter()
                .map(|selection| selection.start.0..selection.end.0)
                .collect::<Vec<_>>()
        });
        assert_eq!(all, vec![0..3, 7..10]);
        assert_eq!(selection(&editor, cx), 7..10, "the word is the main one");
    }

    /// A caret with no word beside it does nothing (`NppCommands.cpp:1696`, the empty text
    /// returns): the selection is not set again, so the view does not scroll to the caret.
    #[gpui::test]
    async fn volatile_without_a_word_does_not_scroll(cx: &mut TestAppContext) {
        let text = "a\n".repeat(400);
        let (window, _, editor, _folder) = open(text.as_bytes(), cx).await;
        select(window, &editor, text.len()..text.len(), cx);
        let scroll =
            |cx: &mut TestAppContext| editor.update(cx, |editor, cx| editor.scroll_position(cx).y);
        window
            .update(cx, |_, window, cx| {
                editor.update(cx, |editor, cx| {
                    editor.set_scroll_position(gpui::point(0., 0.), window, cx);
                })
            })
            .expect("window");
        cx.run_until_parked();
        assert_eq!(scroll(cx), 0.);
        send(window, command("IDM_SEARCH_VOLATILE_FINDNEXT"), cx);
        assert_eq!(scroll(cx), 0., "the view stays where it was");
        assert_eq!(selection(&editor, cx), text.len()..text.len());
    }

    /// A match inside a fold is shown: the lines of both its ends are unfolded first
    /// (`displaySectionCentered`, `FindReplaceDlg.cpp:259-261`, `SCI_ENSUREVISIBLE`).
    #[gpui::test]
    async fn find_next_unfolds_the_match(cx: &mut TestAppContext) {
        let (window, _, editor, _folder) = open(b"foo\nx\ny foo z\nw\nfoo\n", cx).await;
        let folded = |editor: &Entity<Editor>, cx: &mut TestAppContext| {
            editor.update(cx, |editor, cx| {
                !editor.display_text(cx).contains("y foo z")
            })
        };
        window
            .update(cx, |_, window, cx| {
                editor.update(cx, |editor, cx| {
                    editor.fold_ranges(
                        vec![MultiBufferOffset(5)..MultiBufferOffset(15)],
                        false,
                        window,
                        cx,
                    )
                })
            })
            .expect("window");
        assert!(folded(&editor, cx), "line 2 starts folded");
        select(window, &editor, 0..3, cx);
        send(window, command("IDM_SEARCH_VOLATILE_FINDNEXT"), cx);
        assert_eq!(selection(&editor, cx), 8..11);
        assert!(!folded(&editor, cx), "the match's line is unfolded");
    }

    #[gpui::test]
    async fn find_next_selects_in_crlf_document(cx: &mut TestAppContext) {
        let (window, _, editor, _folder) = open(b"foo\r\nx\nfoo\nfoo\r\n", cx).await;
        select(window, &editor, 0..4, cx);
        send(window, command("IDM_SEARCH_VOLATILE_FINDNEXT"), cx);
        assert_eq!(selection(&editor, cx), 10..14);
        // A caret inside the second "foo" takes the word, then finds the next.
        select(window, &editor, 7..7, cx);
        send(window, command("IDM_SEARCH_VOLATILE_FINDNEXT"), cx);
        assert_eq!(selection(&editor, cx), 10..13);
        // Again: none below, so it wraps to the first (FSEndReached).
        send(window, command("IDM_SEARCH_VOLATILE_FINDNEXT"), cx);
        assert_eq!(selection(&editor, cx), 0..3);
        // Up from the first wraps to the last.
        send(window, command("IDM_SEARCH_VOLATILE_FINDPREV"), cx);
        assert_eq!(selection(&editor, cx), 10..13);
        // A caret with no word beside it does nothing.
        select(window, &editor, 14..14, cx);
        send(window, command("IDM_SEARCH_VOLATILE_FINDNEXT"), cx);
        assert_eq!(selection(&editor, cx), 14..14);
    }
}
