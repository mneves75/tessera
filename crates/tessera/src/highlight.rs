//! Notepad++'s colours on Zed's editor (ADR 0017; chapter `docs/spec/02-formats/stylers.md`,
//! STYLE-PAINT-1..4). Each buffer's text is mirrored in a Lexilla document set up as
//! `ScintillaEditView::defineDocType` sets up its view ([`npp_core::lexer_setup`]). Each editor
//! showing the buffer paints the style runs of its visible rows, plus a margin, as one
//! `HighlightKey::ConsoleAnsiHighlight` per style byte. The language is the document's, in the
//! per-buffer registry ([`crate::documents::Documents::language`]).

use std::{
    collections::HashMap,
    ops::{Range, RangeInclusive},
    path::PathBuf,
    rc::Rc,
    sync::Arc,
};

use editor::{
    DisplayPoint, Editor, EditorEvent, HighlightKey, MultiBufferOffset, ToPoint as _,
    display_map::{DisplayRow, DisplaySnapshot},
};
use gpui::{
    App, AppContext as _, BorrowAppContext as _, Context, Entity, EntityId, FontStyle, FontWeight,
    Global, HighlightStyle, IntoElement, Render, Subscription, TaskExt as _, TextStyleRefinement,
    UnderlineStyle, WeakEntity, Window, px,
};
use language::{Buffer, BufferEvent, LanguageRegistry};
use npp_core::{
    formats::{
        langs::{LangType, Langs, LangsFile, lang_from_path, lang_on_rename, lang_on_save},
        stylers::Stylers,
    },
    lang_menu,
    lexer_setup::{self, Call, Params},
    udl::{self, UserLang},
    view_style::{Highlight, STYLE_DEFAULT, ViewStyles},
};
use project::buffer_store::{BufferStore, BufferStoreEvent};
use text::{Bias, BufferSnapshot, Point};
use ui::{Label, LabelCommon as _, LabelSize};
use workspace::{StatusItemView, Workspace, item::ItemHandle};

use crate::documents::Documents;

/// The files Notepad++ ships (`PowerEditor/src/langs.model.xml`, `stylers.model.xml`,
/// `installer/themes/DarkModeDefault.xml` at v8.9.9), unchanged; user copies are ticket 5's.
const LANGS: &[u8] = include_bytes!("../../npp_core/tests/fixtures/npp/langs.model.xml");
pub(crate) const STYLERS: &[u8] =
    include_bytes!("../../npp_core/tests/fixtures/npp/stylers.model.xml");
pub(crate) const DARK: &[u8] =
    include_bytes!("../../npp_core/tests/fixtures/npp/themes/DarkModeDefault.xml");

/// Rows painted while an editor has not been laid out, so its height is not known yet
/// (`ScrollManager::visible_line_count` is set by the first layout, which emits no event).
const UNLAID_ROWS: u32 = 100;

/// The shipped `langs.xml` and the light and dark styles.
#[derive(Clone)]
pub struct Defaults {
    pub langs: Langs,
    pub light: Stylers,
    pub dark: Stylers,
    /// The user-defined languages, in load order (UDL-LOC-1).
    pub udls: Vec<UserLang>,
    /// `config.xml`'s values `defineDocType` reads: the `globalOverride` flags, which `setStyle`
    /// applies (STYLE-OVR-1), and the SQL backslash option (LEX-SQL-1).
    pub params: Params,
}

impl Defaults {
    pub fn shipped() -> Defaults {
        Defaults {
            langs: LangsFile::parse(LANGS)
                .expect("shipped langs.xml parses")
                .langs,
            light: crate::themes::factory_styles(false).stylers.clone(),
            dark: crate::themes::factory_styles(true).stylers.clone(),
            udls: crate::udls::shipped(),
            params: Params::default(),
        }
    }
}

/// One buffer's text in a Lexilla document set up for one language, and the 256 styles its view
/// holds (STYLE-PAINT-1).
pub struct Lexed {
    document: lexilla::Document,
    view: ViewStyles,
    keeps: [bool; 256],
    paint_group: [u8; 256],
}

impl Lexed {
    /// `defineDocType(lang)` (`ScintillaEditView.cpp:1750-2187`) on a document holding `text`:
    /// the lexer, its keyword lists, properties and substyles. The style calls make the view.
    pub fn new(
        lang: LangType,
        text: &[u8],
        langs: &Langs,
        stylers: &Stylers,
        user: Option<&UserLang>,
        params: Params,
    ) -> Result<Lexed, lexilla::Error> {
        let calls = lexer_setup::define_doc_type(lang, langs, stylers, user, params);
        let view = ViewStyles::from_calls(&calls);
        let mut document = None;
        for call in &calls {
            if let Call::Lexer(name) = call {
                document = Some(lexilla::Document::new(name, text)?);
                continue;
            }
            // Every lexer call comes after `setLexerFromLangID` (`:2331-2339`).
            let Some(document) = document.as_mut() else {
                continue;
            };
            match call {
                Call::Keywords {
                    set,
                    words: Some(words),
                } => {
                    document.set_keywords(*set, words)?;
                }
                // A null list would reach `WordList::Set` as `strlen(nullptr)` (WordList.cxx:113);
                // no shipped language sends one (no golden holds `SETKEYWORDS <n> null`).
                Call::Keywords { words: None, .. } => {}
                Call::Property { key, value } => {
                    document.set_property(key, value)?;
                }
                Call::SubStyles { base, identifiers } => {
                    let count = u8::try_from(identifiers.len()).unwrap_or(u8::MAX);
                    if let Some(first) = document.allocate_substyles(*base, count)? {
                        for (i, words) in identifiers.iter().enumerate() {
                            let style = first.wrapping_add(u8::try_from(i).unwrap_or(u8::MAX));
                            document.set_identifiers(style, words)?;
                        }
                    }
                }
                // The view's, or the document's word characters, which no lexer reads.
                Call::Style(_)
                | Call::ClearAll
                | Call::Lexer(_)
                | Call::EolFilled(_)
                | Call::Visible { .. }
                | Call::WordChars(_) => {}
            }
        }
        // A setup that sets no lexer (NFO, `:1888-1922`) keeps every byte at style 0, as
        // Lexilla's `null` lexer does.
        let document = match document {
            Some(document) => document,
            None => lexilla::Document::new("null", text)?,
        };
        let (keeps, paint_group) = style_tables(&view);
        Ok(Lexed {
            document,
            view,
            keeps,
            paint_group,
        })
    }

    #[cfg(test)]
    pub fn text(&self) -> &[u8] {
        self.document.text()
    }

    /// Replaces `range` of the mirrored text, as the buffer did.
    pub fn edit(&mut self, range: Range<usize>, insertion: &[u8]) -> Result<(), lexilla::Error> {
        self.document.edit(range, insertion)
    }

    /// The runs of `range` that paint differently from Default Style (STYLE-PAINT-2), styled
    /// first as far as the range's end: the whole lex the tests compare paints with.
    pub fn runs(&mut self, range: Range<usize>) -> Result<Vec<(Range<usize>, u8)>, lexilla::Error> {
        self.document.style_to(range.end)?;
        self.styled_runs(range)
    }

    /// Styles towards `end`, at most [`STYLE_BUDGET`] bytes past what is styled, as Scintilla's
    /// `StyleAreaBounded` does (`Editor.cxx:5428-5440`). Returns whether `end` was reached.
    pub fn style_bounded(&mut self, end: usize) -> Result<bool, lexilla::Error> {
        let goal = end.min(self.document.end_styled() + STYLE_BUDGET);
        self.document.style_to(goal)?;
        // A lexer may leave the styled end short of the goal it was given (a partial last line);
        // asked for `end` itself, it has done what it will.
        Ok(goal == end || self.document.end_styled() >= end)
    }

    /// [`Lexed::runs`] without styling: past the styled end each cell keeps the style it last
    /// had, shifted by the edits since, as Scintilla's cells do until they are styled again.
    /// Adjacent kept runs with identical paint merge before becoming [`Run`] objects.
    fn styled_runs(&self, range: Range<usize>) -> Result<Vec<(Range<usize>, u8)>, lexilla::Error> {
        let styles = self.document.styles(range.clone())?;
        let mut runs: Vec<(Range<usize>, u8)> = Vec::new();
        let mut i = 0;
        while i < styles.len() {
            let style = styles[i];
            let start = i;
            i += 1;
            while i < styles.len() && styles[i] == style {
                i += 1;
            }
            if !self.keeps[usize::from(style)] {
                continue;
            }
            let span_start = range.start + start;
            let span_end = range.start + i;
            match runs.last_mut() {
                Some((prev, prev_style))
                    if prev.end == span_start && self.same_paint(*prev_style, style) =>
                {
                    prev.end = span_end;
                }
                _ => runs.push((span_start..span_end, style)),
            }
        }
        Ok(runs)
    }

    fn same_paint(&self, a: u8, b: u8) -> bool {
        self.paint_group[usize::from(a)] == self.paint_group[usize::from(b)]
    }

    /// How far the document is styled.
    pub fn end_styled(&self) -> usize {
        self.document.end_styled()
    }

    /// What style `id` paints (STYLE-VIEW-7).
    pub fn highlight(&self, id: u8) -> Highlight {
        self.view.highlight(id)
    }
}

fn style_tables(view: &ViewStyles) -> ([bool; 256], [u8; 256]) {
    let default = view.highlight(STYLE_DEFAULT);
    let default_font = view.style(STYLE_DEFAULT);
    let mut keeps = [false; 256];
    let mut paint_group = [0u8; 256];
    let mut representatives: Vec<u8> = Vec::with_capacity(32);
    for raw in 0..=u8::MAX {
        let idx = usize::from(raw);
        let font = view.style(raw);
        keeps[idx] = default.underline
            || view.highlight(raw) != default
            || font.font != default_font.font
            || font.size != default_font.size;
        if let Some(group) = representatives.iter().position(|&rep| {
            let r_font = view.style(rep);
            view.highlight(raw) == view.highlight(rep)
                && font.font == r_font.font
                && font.size == r_font.size
        }) {
            paint_group[idx] = group as u8;
        } else {
            paint_group[idx] = representatives.len() as u8;
            representatives.push(raw);
        }
    }
    (keeps, paint_group)
}

#[cfg(test)]
thread_local! {
    static MIXED_WORK: std::cell::Cell<MixedWork> = const { std::cell::Cell::new(MixedWork {
        styles_read: 0,
        rebuilt: 0,
        copied: 0,
        anchored: 0,
    }) };
}

/// What the mixed-font refreshes since the last reset did: style bytes read from the lexer and
/// compared, bytes whose runs were built again, runs copied rather than moved, and runs anchored
/// for the display's wrap metrics.
#[cfg(test)]
#[derive(Clone, Copy, Debug, Default)]
struct MixedWork {
    styles_read: usize,
    rebuilt: usize,
    copied: usize,
    anchored: usize,
}

#[cfg(test)]
fn count_mixed(change: impl FnOnce(&mut MixedWork)) {
    MIXED_WORK.with(|work| {
        let mut now = work.get();
        change(&mut now);
        work.set(now);
    });
}

/// The most bytes one paint styles beyond what is styled (STYLE-PAINT-3): about Scintilla's 20 ms
/// allowance (`Editor.cxx:5400`) at the measured 50 MB/s of an optimised build. Counted in whole
/// lines, as Scintilla counts it: a longer line is styled whole (`Document.cxx:601-612`).
const STYLE_BUDGET: usize = 1 << 20;

#[derive(Clone)]
struct Run {
    range: Range<usize>,
    style: u8,
    highlight: HighlightStyle,
    bold: bool,
    face: Option<String>,
    size_delta: gpui::Pixels,
}

struct PaintRuns {
    visible: Option<Vec<Run>>,
    metrics: Option<MetricsUpdate>,
    complete: bool,
}

enum MetricsUpdate {
    Clear,
    Replace(Arc<Vec<Run>>),
}

/// Default Style typography context used when building syntax highlight overlays.
#[derive(Clone, Copy, Debug)]
struct StyleContext {
    default_foreground: Option<[u8; 3]>,
    default_bold: bool,
    default_face_weight: FontWeight,
    default_italic: bool,
    default_face_italic: bool,
    face_weight: Option<FontWeight>,
    face_italic: Option<bool>,
}

fn overlay_weight(
    bold: bool,
    default_bold: bool,
    default_face_weight: FontWeight,
    face_weight: Option<FontWeight>,
) -> Option<FontWeight> {
    if bold {
        Some(FontWeight::BOLD)
    } else if let Some(weight) = face_weight {
        Some(weight)
    } else if default_bold {
        Some(default_face_weight)
    } else {
        None
    }
}

fn overlay_style(
    italic: bool,
    default_italic: bool,
    default_face_italic: bool,
    face_italic: Option<bool>,
) -> Option<FontStyle> {
    let style = |it| {
        if it {
            FontStyle::Italic
        } else {
            FontStyle::Normal
        }
    };
    if italic {
        Some(FontStyle::Italic)
    } else if let Some(it) = face_italic {
        Some(style(it))
    } else if default_italic {
        Some(style(default_face_italic))
    } else {
        None
    }
}

/// A style's overlay in Zed's terms.
fn highlight_style(highlight: Highlight, ctx: StyleContext) -> HighlightStyle {
    let colour = |[r, g, b]: [u8; 3]| -> gpui::Hsla {
        gpui::rgb(u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b)).into()
    };
    HighlightStyle {
        color: (Some(highlight.fg) != ctx.default_foreground).then(|| colour(highlight.fg)),
        background_color: highlight.bg.map(colour),
        font_weight: overlay_weight(
            highlight.bold,
            ctx.default_bold,
            ctx.default_face_weight,
            ctx.face_weight,
        ),
        font_style: overlay_style(
            highlight.italic,
            ctx.default_italic,
            ctx.default_face_italic,
            ctx.face_italic,
        ),
        underline: highlight.underline.then_some(UnderlineStyle {
            thickness: px(1.),
            color: None,
            wavy: false,
        }),
        ..Default::default()
    }
}

/// A document's language and, for `LangType::User`, its UDL name.
type DocLang = (LangType, String);

/// A document's [`DocLang`]; None when the buffer is no document.
fn doc_lang(documents: &Documents, id: EntityId) -> Option<DocLang> {
    Some((documents.language(id)?, documents.user_name(id)?))
}

/// The document language of `buffer` and, for `LangType::User`, its UDL name; `None` for a
/// buffer that is no document.
pub(crate) fn document_language(buffer: EntityId, cx: &App) -> Option<(LangType, String)> {
    doc_lang(&cx.try_global::<Highlighter>()?.documents, buffer)
}

/// The comment symbols of `buffer`'s document language (EDIT-CMT-1): langs.xml's `commentLine`,
/// `commentStart` and `commentEnd` for a built-in language (`Buffer::getCommentLineSymbol`, the
/// first `<Language>` of that id), or the `00`, `03` and `04` words of a UDL's Comments list
/// (`Notepad_plus.cpp:5553-5567`). None for a buffer that is no document or names a UDL that is
/// not loaded, where Notepad++ returns.
pub(crate) fn comment_symbols(
    buffer: EntityId,
    cx: &App,
) -> Option<(String, String, String, npp_core::comment::Quirk)> {
    use npp_core::comment::{Quirk, extract_symbol};
    let highlighter = cx.try_global::<Highlighter>()?;
    let (lang, name) = doc_lang(&highlighter.documents, buffer)?;
    if lang == LangType::User {
        let list = &udl::find(&highlighter.defaults.udls, &name)?.lists[0];
        return Some((
            extract_symbol(b'0', b'0', list),
            extract_symbol(b'0', b'3', list),
            extract_symbol(b'0', b'4', list),
            Quirk::None,
        ));
    }
    let quirk = match lang {
        LangType::Baanc => Quirk::BaanC,
        LangType::Fortran77 => Quirk::Fortran77,
        _ => Quirk::None,
    };
    Some(
        match highlighter
            .defaults
            .langs
            .languages
            .iter()
            .find(|language| language.lang == lang)
        {
            Some(language) => (
                language.comment_line.clone(),
                language.comment_start.clone(),
                language.comment_end.clone(),
                quirk,
            ),
            None => (String::new(), String::new(), String::new(), quirk),
        },
    )
}

/// A mixed-font document's whole-document runs, the style bytes they were built from and the
/// text those bytes style: runs are a function of the style bytes alone, so the next refresh
/// rebuilds only the bytes whose style changed. The runs are shared with the overlay they
/// publish, never copied.
struct MixedCache {
    default_face_weight: FontWeight,
    default_face_italic: bool,
    styles: Vec<u8>,
    text: BufferSnapshot,
    runs: Arc<Vec<Run>>,
}

/// A buffer's mirror: the language and styles it was set up with, and the text it last took.
struct Mirror {
    lang: DocLang,
    dark: bool,
    lexed: Lexed,
    synced: BufferSnapshot,
    mixed: Option<MixedCache>,
}

struct Highlighter {
    documents: Arc<Documents>,
    defaults: Arc<Defaults>,
    /// The system appearance is dark: STYLE-APPEAR-1's choice of styles.
    dark: bool,
    default_font: crate::themes::AppliedDefaultFont,
    mirrors: HashMap<EntityId, Mirror>,
    /// The editors showing each buffer, which a language change repaints.
    editors: HashMap<EntityId, Vec<WeakEntity<Editor>>>,
    /// What each editor last painted, so a notify that changes none of it paints nothing.
    painted: HashMap<EntityId, Painted>,
    /// Each document's path as its language last saw it, so a new file handle with the same
    /// path (a timestamp change) decides nothing again (`Buffer.cpp:283-288`).
    paths: HashMap<EntityId, PathBuf>,
    /// Each editor's next paint, while its window is not styled yet (`Editor::IdleStyle`,
    /// `Editor.cxx:5442-5450`); dropping it cancels it.
    idle: HashMap<EntityId, gpui::Task<()>>,
    /// Notified on every language change, for the status item and the menu check.
    changes: Entity<Changes>,
    /// Zed's grammars, looked up for the mapped built-in of each document's language.
    languages: Arc<LanguageRegistry>,
}

/// What [`Highlighter::changes`] notifies about: no data, the registry holds it.
struct Changes;

/// The inputs of an editor's last paint.
struct Painted {
    range: Range<usize>,
    lang: Option<DocLang>,
    dark: bool,
    text: BufferSnapshot,
    /// The window was styled to its end; until then the same inputs paint again.
    complete: bool,
    /// A later turn will paint again, so the same inputs wait for it rather than style twice in
    /// one turn.
    pending: bool,
}

impl Global for Highlighter {}

/// Every full editor over one buffer is painted from that buffer's document language, after each
/// edit and scroll, in the styles of the system appearance. Call it once the themes are loaded.
pub fn init(
    documents: Arc<Documents>,
    languages: Arc<LanguageRegistry>,
    defaults: Defaults,
    cx: &mut App,
) {
    empty_syntax(cx);
    let changes = cx.new(|_| Changes);
    cx.set_global(Highlighter {
        documents,
        defaults: Arc::new(defaults),
        dark: crate::themes::is_dark(cx),
        default_font: crate::themes::AppliedDefaultFont::default(),
        mirrors: HashMap::new(),
        editors: HashMap::new(),
        painted: HashMap::new(),
        paths: HashMap::new(),
        idle: HashMap::new(),
        changes,
        languages,
    });
    let (defaults, dark) = {
        let highlighter = cx.global::<Highlighter>();
        (highlighter.defaults.clone(), highlighter.dark)
    };
    let default_font = crate::themes::apply(&defaults, dark, cx);
    cx.global_mut::<Highlighter>().default_font = default_font;
    // Zed's workspace reloads the theme when the system appearance changes
    // (`workspace.rs:2060-2066`).
    cx.observe_global::<theme::GlobalTheme>(|cx| {
        let dark = crate::themes::is_dark(cx);
        if cx.global::<Highlighter>().dark == dark {
            return;
        }
        cx.global_mut::<Highlighter>().dark = dark;
        // The buffer font is the appearance's Default Style's (STYLE-FONT-1).
        let defaults = cx.global::<Highlighter>().defaults.clone();
        let default_font = crate::themes::apply(&defaults, dark, cx);
        let highlighter = cx.global_mut::<Highlighter>();
        highlighter.default_font = default_font;
        let buffers: Vec<EntityId> = highlighter.editors.keys().copied().collect();
        for buffer in buffers {
            repaint(buffer, cx);
        }
        crate::commands::representations::restyle(cx);
    })
    .detach();
    // After `documents::init`'s subscription, so the buffer is a document by then.
    cx.observe_new(|_: &mut BufferStore, _, cx: &mut Context<BufferStore>| {
        cx.subscribe_self(|_, event: &BufferStoreEvent, cx| {
            if let BufferStoreEvent::BufferAdded(buffer) = event {
                language_at_open(buffer, cx);
                cx.subscribe(buffer, |_, buffer, event: &BufferEvent, cx| match event {
                    BufferEvent::FileHandleChanged => renamed(&buffer, cx),
                    BufferEvent::Saved => saved(&buffer, cx),
                    BufferEvent::LanguageChanged(_) => zed_grammar(&buffer, cx),
                    _ => {}
                })
                .detach();
                let id = buffer.entity_id();
                cx.observe_release(buffer, move |_, _, cx| {
                    if cx.has_global::<Highlighter>() {
                        cx.global_mut::<Highlighter>().paths.remove(&id);
                    }
                })
                .detach();
            }
        })
        .detach();
    })
    .detach();
    cx.observe_new(|editor: &mut Editor, _, cx: &mut Context<Editor>| {
        if !editor.mode().is_full() {
            return;
        }
        let Some(buffer) = editor.buffer().read(cx).as_singleton() else {
            return;
        };
        let id = buffer.entity_id();
        let weak = cx.entity().downgrade();
        let highlighter = cx.global_mut::<Highlighter>();
        let editors = highlighter.editors.entry(id).or_default();
        editors.retain(|editor| editor.upgrade().is_some());
        editors.push(weak);
        let app: &mut App = cx;
        app.observe_release(&buffer, move |_, cx| {
            if cx.has_global::<Highlighter>() {
                let highlighter = cx.global_mut::<Highlighter>();
                highlighter.mirrors.remove(&id);
                highlighter.editors.remove(&id);
            }
        })
        .detach();
        cx.subscribe_self(|editor, event: &EditorEvent, cx| match event {
            EditorEvent::BufferEdited => {
                // The lag probe's known per-edit delay, which proves its numbers move.
                #[cfg(feature = "perf-probe")]
                crate::perf_probe::inject_delay();
                refresh(editor, cx)
            }
            EditorEvent::ScrollPositionChanged { .. } => refresh(editor, cx),
            _ => {}
        })
        .detach();
        // A fold, a resize or a new wrap width changes the rows shown with no event: the editor
        // only notifies (`fold.rs:589-601`), and an unmoved scroll anchor emits nothing
        // (`scroll.rs:401-410`). Painting notifies too; the guard in `refresh` ends that loop.
        cx.observe_self(refresh).detach();
        let editor_id = cx.entity_id();
        cx.on_release(move |_, cx| {
            if cx.has_global::<Highlighter>() {
                let highlighter = cx.global_mut::<Highlighter>();
                highlighter.painted.remove(&editor_id);
                highlighter.idle.remove(&editor_id);
            }
        })
        .detach();
        refresh(editor, cx);
    })
    .detach();
}

/// `editor` has painted its window to the end with no later paint waiting, so the lag probe
/// starts from a quiet editor.
#[cfg(feature = "perf-probe")]
pub(crate) fn settled(editor: EntityId, cx: &App) -> bool {
    cx.try_global::<Highlighter>().is_some_and(|highlighter| {
        highlighter
            .painted
            .get(&editor)
            .is_some_and(|last| last.complete && !last.pending)
            && !highlighter.idle.contains_key(&editor)
    })
}

/// The loaded user-defined languages' names, in load order (LANG-MENU-2).
/// The user-defined languages' names and the Language menu's item to check for `buffer`'s
/// document (LANG-MENU-2, LANG-MENU-3), for the menu bar; none before highlighting is set up.
pub(crate) fn language_menu(buffer: Option<EntityId>, cx: &App) -> (Vec<String>, Option<u32>) {
    let Some(highlighter) = cx.try_global::<Highlighter>() else {
        return (Vec::new(), None);
    };
    let udls = udl_names(cx);
    let names: Vec<&str> = udls.iter().map(String::as_str).collect();
    let checked = buffer
        .and_then(|buffer| doc_lang(&highlighter.documents, buffer))
        .and_then(|(lang, name)| lang_menu::checked(lang, &name, &names));
    (udls, checked)
}

pub fn udl_names(cx: &App) -> Vec<String> {
    cx.global::<Highlighter>()
        .defaults
        .udls
        .iter()
        .map(|udl| udl.name.clone())
        .collect()
}

/// The Zed language name used for settings (ADR 0017), or Plain Text when unmapped.
pub(crate) fn zed_language(lang: LangType) -> &'static str {
    match lang {
        LangType::Bash => "Shell Script",
        LangType::C => "C",
        LangType::Cpp => "C++",
        LangType::Css => "CSS",
        LangType::Diff => "Diff",
        LangType::Golang => "Go",
        LangType::Javascript => "JavaScript",
        LangType::Json => "JSON",
        LangType::Python => "Python",
        LangType::Rust => "Rust",
        LangType::Typescript => "TypeScript",
        LangType::Yaml => "YAML",
        _ => "Plain Text",
    }
}

/// The languages of `langs.xml` the highlighter loaded; the shipped ones before it is set up.
pub(crate) fn langs(cx: &App) -> Langs {
    cx.try_global::<Highlighter>().map_or_else(
        || Defaults::shipped().langs,
        |highlighter| highlighter.defaults.langs.clone(),
    )
}

pub(crate) fn language_tabs(
    lang: LangType,
    cx: &App,
) -> Option<npp_core::formats::langs::TabSettings> {
    cx.try_global::<Highlighter>()?
        .defaults
        .langs
        .languages
        .iter()
        .find(|language| language.lang == lang)?
        .tab
}

/// A Language-menu pick on `buffer` (LANG-MENU-1): the document's language, repainted, marked as
/// picked, and Zed's language name mapped from it.
pub fn pick(buffer: gpui::Entity<Buffer>, lang: LangType, cx: &mut App) {
    if !set_language(&buffer, lang, "", cx) {
        return;
    }
    // LANG-USER-1: a menu pick is kept through renames (`NppCommands.cpp:4010-4015`).
    cx.global::<Highlighter>()
        .documents
        .set_picked(buffer.entity_id(), true);
}

/// Puts Zed's grammar back to the built-in mapped from the document's language (ADR 0017): Zed
/// detects again on a new path or registry change (`lsp_store.rs:5138`, `:5506-5572`) and says
/// so with `LanguageChanged`, which this answers; setting the same grammar emits nothing more.
fn zed_grammar(buffer: &gpui::Entity<Buffer>, cx: &mut App) {
    let id = buffer.entity_id();
    let highlighter = cx.global::<Highlighter>();
    let Some(lang) = highlighter.documents.language(id) else {
        return;
    };
    let want = zed_language(lang);
    if buffer
        .read(cx)
        .language()
        .is_some_and(|language| language.name().as_ref() == want)
    {
        return;
    }
    let lookup = highlighter.languages.language_for_name(want);
    let buffer = buffer.downgrade();
    cx.spawn(async move |cx| {
        let language = lookup.await?;
        cx.update(|cx| {
            let Some(buffer) = buffer.upgrade() else {
                return;
            };
            // The document's language may have changed while the grammar loaded.
            let current = cx.global::<Highlighter>().documents.language(id);
            if current.map(zed_language) == Some(want) {
                buffer.update(cx, |buffer, cx| buffer.set_language(Some(language), cx));
            }
        });
        anyhow::Ok(())
    })
    .detach_and_log_err(cx);
}

/// Calls `f` after every document language change, once its effects have flushed.
pub(crate) fn on_language_change(cx: &mut App, mut f: impl FnMut(&mut App) + 'static) {
    let Some(highlighter) = cx.try_global::<Highlighter>() else {
        return;
    };
    let changes = highlighter.changes.clone();
    cx.observe(&changes, move |_, cx| f(cx)).detach();
}

/// Sets `buffer`'s document language and repaints every editor showing it. False when the buffer
/// is no document.
pub fn set_language(
    buffer: &gpui::Entity<Buffer>,
    lang: LangType,
    user_name: &str,
    cx: &mut App,
) -> bool {
    let id = buffer.entity_id();
    let Some(highlighter) = cx.try_global::<Highlighter>() else {
        return false;
    };
    if !highlighter.documents.set_language(id, lang, user_name) {
        return false;
    }
    repaint(id, cx);
    zed_grammar(buffer, cx);
    let changes = cx.global::<Highlighter>().changes.clone();
    changes.update(cx, |_, cx| cx.notify());
    true
}

/// The UDL dialog changed the user-defined languages (UDL-DLG-4): documents in a renamed or
/// removed one take its new name (`renamed`, empty when removed), and every editor is painted
/// again from `udls`, so open documents of an edited language are re-highlighted
/// (`setPropertyByCheck`, `UserDefineDialog.cpp:114-122`, `styleChange`).
pub(crate) fn set_udls(udls: Vec<UserLang>, renamed: Option<(&str, &str)>, cx: &mut App) {
    let Some(highlighter) = cx.try_global::<Highlighter>() else {
        return;
    };
    if let Some((from, to)) = renamed {
        highlighter.documents.rename_user_lang(from, to);
    }
    let current = &highlighter.defaults;
    let defaults = Defaults {
        langs: current.langs.clone(),
        light: current.light.clone(),
        dark: current.dark.clone(),
        udls,
        params: current.params,
    };
    set_styles(defaults, cx);
    let changes = cx.global::<Highlighter>().changes.clone();
    changes.update(cx, |_, cx| cx.notify());
}

/// The language a file opens with, from its path (LANG-EXT-1..3, LANG-NAME-1; `Buffer.cpp:311-344`
/// through `setFileName`). A path that gives plain text keeps the language the registry took from
/// the raw first block (LANG-HEAD-1, `Buffer.cpp:1067-1068`). A reload adds no buffer, so it keeps
/// the language (`Buffer.cpp:1097`).
fn language_at_open(buffer: &gpui::Entity<Buffer>, cx: &mut App) {
    let Some(path) = buffer
        .read(cx)
        .file()
        .and_then(|file| file.as_local())
        .map(|file| file.abs_path(cx))
    else {
        return;
    };
    cx.global_mut::<Highlighter>()
        .paths
        .insert(buffer.entity_id(), path.clone());
    let highlighter = cx.global::<Highlighter>();
    let stylers = if highlighter.dark {
        &highlighter.defaults.dark
    } else {
        &highlighter.defaults.light
    };
    if let Some(name) = user_lang_for(&path, highlighter) {
        highlighter
            .documents
            .set_language(buffer.entity_id(), LangType::User, &name);
    } else {
        let lang = lang_from_path(
            &path.to_string_lossy(),
            &highlighter.defaults.langs,
            Some(stylers),
        );
        if lang != LangType::Text {
            highlighter
                .documents
                .set_language(buffer.entity_id(), lang, "");
        }
    }
    // Zed decides its grammar from the path and first physical line only, and when that finds
    // nothing it emits `LanguageDetected`, not `LanguageChanged` (`lsp_store.rs:5700`), so a
    // language from the content is mapped here.
    zed_grammar(buffer, cx);
}

/// The UDL a path's extension or file name claims (UDL-EXT-1, `Buffer.cpp:316-322`), by name:
/// LANG-EXT-1's first step, before langs.xml's extensions.
fn user_lang_for(path: &std::path::Path, highlighter: &Highlighter) -> Option<String> {
    let file_name = path.file_name()?.to_string_lossy();
    let udls = &highlighter.defaults.udls;
    match udl::detect(&file_name, udls, highlighter.dark, |_| None::<()>) {
        udl::Detected::User(index) => Some(udls[index].name.clone()),
        _ => None,
    }
}

/// The language after a new name, a Save As's or a rename's (`Buffer::setFileName`,
/// `Buffer.cpp:347-357`): decided again from the path unless picked from the menu (LANG-USER-1).
fn renamed(buffer: &gpui::Entity<Buffer>, cx: &mut App) {
    let Some(path) = buffer
        .read(cx)
        .file()
        .and_then(|file| file.as_local())
        .map(|file| file.abs_path(cx))
    else {
        return;
    };
    let id = buffer.entity_id();
    if cx.global::<Highlighter>().paths.get(&id) == Some(&path) {
        return;
    }
    cx.global_mut::<Highlighter>()
        .paths
        .insert(id, path.clone());
    let highlighter = cx.global::<Highlighter>();
    let (Some(current), Some(picked)) = (
        highlighter.documents.language(id),
        highlighter.documents.picked(id),
    ) else {
        return;
    };
    let stylers = if highlighter.dark {
        &highlighter.defaults.dark
    } else {
        &highlighter.defaults.light
    };
    // UDL-EXT-1: a user-defined language claiming the extension comes first.
    if !picked && let Some(name) = user_lang_for(&path, highlighter) {
        set_language(buffer, LangType::User, &name, cx);
        return;
    }
    let lang = lang_on_rename(
        current,
        picked,
        &path.to_string_lossy(),
        &highlighter.defaults.langs,
        Some(stylers),
    );
    if lang != current || (!picked && current == LangType::User) {
        set_language(buffer, lang, "", cx);
    }
}

/// The language after a save (`Buffer.cpp:1712-1724`): Normal Text is refined from the whole
/// document, picked or not (LANG-HEAD-1 on save).
fn saved(buffer: &gpui::Entity<Buffer>, cx: &mut App) {
    let id = buffer.entity_id();
    // Only Normal Text is refined, so only then is the text read.
    if cx.global::<Highlighter>().documents.language(id) != Some(LangType::Text) {
        return;
    }
    let current = LangType::Text;
    let snapshot = buffer.read(cx).text_snapshot();
    let lang = lang_on_save(
        current,
        snapshot.bytes_in_range(0..snapshot.len()).flatten(),
    );
    if lang != current {
        set_language(buffer, lang, "", cx);
    }
}

/// Paints with new styles: Zed's theme and buffer font follow them (`themes::apply`), and every
/// editor is set up and painted again. Dropping the mirrors and the paint records is what lets
/// the repaint through the guard `refresh` keeps against unchanged inputs.
/// The styles painted now, and whether they are the dark appearance's (STYLE-APPEAR-1).
pub fn current(cx: &App) -> (Arc<Defaults>, bool) {
    let highlighter = cx.global::<Highlighter>();
    (highlighter.defaults.clone(), highlighter.dark)
}

/// The painted styles' first widget style named `name` (STYLE-GLOBAL-1), for the colours the
/// app paints itself (smart highlighting, brace and tag matching).
pub(crate) fn widget(name: &str, cx: &App) -> Option<npp_core::formats::stylers::Style> {
    let highlighter = cx.try_global::<Highlighter>()?;
    let stylers = if highlighter.dark {
        &highlighter.defaults.dark
    } else {
        &highlighter.defaults.light
    };
    stylers.widget(name).cloned()
}

/// Brace matching reads a mirror's bytes and the style of each (EDIT-BRACE-1).
impl npp_core::brace::Styled for Lexed {
    fn len(&self) -> usize {
        self.document.len()
    }
    fn byte(&self, at: usize) -> u8 {
        self.document.byte(at).unwrap_or(0)
    }
    fn style(&self, at: usize) -> u8 {
        self.document
            .styles(at..at + 1)
            .ok()
            .and_then(|styles| styles.first().copied())
            .unwrap_or(0)
    }
    fn end_styled(&self) -> usize {
        Lexed::end_styled(self)
    }
    fn bytes(&self, range: Range<usize>) -> Vec<u8> {
        let length = range.len();
        self.document
            .bytes(range)
            .unwrap_or_else(|_| vec![0; length])
    }
}

/// Runs `f` on `buffer`'s mirror and Zed's overlays of the styles `ids` there, while the mirror
/// holds the buffer's current text; None otherwise.
pub(crate) fn with_mirror<R, const N: usize>(
    buffer: &gpui::Entity<Buffer>,
    ids: [u8; N],
    cx: &App,
    f: impl FnOnce(&Lexed, [HighlightStyle; N]) -> R,
) -> Option<R> {
    let highlighter = cx.try_global::<Highlighter>()?;
    let mirror = highlighter.mirrors.get(&buffer.entity_id())?;
    if mirror.synced.version() != &buffer.read(cx).version() {
        return None;
    }
    let default = mirror.lexed.view.style(STYLE_DEFAULT);
    let ctx = StyleContext {
        default_foreground: None,
        default_bold: default.bold,
        default_face_weight: highlighter.default_font.face_weight,
        default_italic: default.italic,
        default_face_italic: highlighter.default_font.face_italic,
        face_weight: None,
        face_italic: None,
    };
    let styles = ids.map(|id| highlight_style(mirror.lexed.highlight(id), ctx));
    Some(f(&mirror.lexed, styles))
}

/// The resolved Default Style face weight (before applying Default Style's `bold` bit).
pub(crate) fn default_face_weight(cx: &App) -> FontWeight {
    cx.try_global::<Highlighter>()
        .map_or(FontWeight::NORMAL, |highlighter| {
            highlighter.default_font.face_weight
        })
}

/// The lexer style of each byte of `range` of `buffer`, styled first that far (Split Lines'
/// breaks, EDIT-SPLIT-1); None while the buffer has no current mirror.
pub(crate) fn styles(
    buffer: &gpui::Entity<Buffer>,
    range: Range<usize>,
    cx: &mut App,
) -> Option<Vec<u8>> {
    let version = buffer.read(cx).version();
    if !cx.has_global::<Highlighter>() {
        return None;
    }
    let mirror = cx
        .global_mut::<Highlighter>()
        .mirrors
        .get_mut(&buffer.entity_id())?;
    if mirror.synced.version() != &version || range.end > mirror.lexed.document.len() {
        return None;
    }
    mirror.lexed.document.style_to(range.end).ok()?;
    mirror.lexed.document.styles(range).ok()
}

/// Python's indent notification runs before painting has caught up to the new line.
pub(crate) fn indent_style(buffer: &gpui::Entity<Buffer>, at: usize, cx: &mut App) -> Option<u8> {
    let id = buffer.entity_id();
    let lang = document_language(id, cx)?;
    let snapshot = buffer.read(cx).text_snapshot();
    let lexed = cx
        .global_mut::<Highlighter>()
        .sync_mirror(id, &lang, snapshot)
        .ok()?;
    lexed.document.style_to(at + 1).ok()?;
    lexed.document.styles(at..at + 1).ok()?.first().copied()
}

/// Lexilla syntax style runs across `range` of `buffer`, for Copy as Styled HTML/RTF (`MAC-TEXT-2`).
pub(crate) fn style_runs(
    buffer: &gpui::Entity<Buffer>,
    offset: usize,
    slice: &str,
    cx: &mut App,
) -> Vec<npp_core::text_tools::StyleRun> {
    let Some(bytes) = styles(buffer, offset..offset + slice.len(), cx) else {
        return Vec::new();
    };
    let view = cx
        .try_global::<Highlighter>()
        .and_then(|h| h.mirrors.get(&buffer.entity_id()))
        .map(|m| &m.lexed.view);
    let Some(view) = view else {
        return Vec::new();
    };
    let mut runs = Vec::new();
    let mut start = 0usize;
    let limit = bytes.len().min(slice.len());
    while start < limit {
        let style_id = bytes[start];
        let mut end = start + 1;
        while end < limit && bytes[end] == style_id {
            end += 1;
        }
        end = slice.ceil_char_boundary(end).min(limit);
        let hl = view.style(style_id);
        let [r, g, b] = hl.fg;
        let fg_rgb = u32::from_be_bytes([0, r, g, b]);
        runs.push(npp_core::text_tools::StyleRun {
            range: start..end,
            fg_rgb,
            bold: hl.bold,
            italic: hl.italic,
        });
        start = end;
    }
    runs
}

/// The appearance's Default Style colours as `0xRRGGBB` (`getCurrentDefaultFgColor` and
/// `getCurrentDefaultBgColor`, set from the global Default Style, `Notepad_plus.cpp:483-489`);
/// black on white where a colour is unset, as Notepad++'s start (`Parameters.h:1935-1936`).
pub(crate) fn default_colours(cx: &App) -> (u32, u32) {
    let style = cx.try_global::<Highlighter>().and_then(|highlighter| {
        let stylers = if highlighter.dark {
            &highlighter.defaults.dark
        } else {
            &highlighter.defaults.light
        };
        stylers.widget("Default Style").cloned()
    });
    let rgb = |colour: Option<npp_core::formats::stylers::Colour>, unset: u32| {
        colour
            .and_then(|colour| colour.rgb())
            .map_or(unset, |[r, g, b]| u32::from_be_bytes([0, r, g, b]))
    };
    (
        rgb(style.as_ref().map(|style| style.fg), 0x00_0000),
        rgb(style.as_ref().map(|style| style.bg), 0xFF_FFFF),
    )
}

/// STYLE-APPEAR-1: the dark or light styles, as `themes::is_dark` says now; `set_styles` paints.
pub(crate) fn set_dark(cx: &mut App) {
    let dark = crate::themes::is_dark(cx);
    if cx.has_global::<Highlighter>() {
        cx.global_mut::<Highlighter>().dark = dark;
    }
}

/// The text layer `selectedTextForegroundSingleColor` paints the selections with. Tessera has no
/// syntax tree view, so its key is free.
const SELECTION_TEXT: editor::HighlightKey = editor::HighlightKey::SyntaxTreeView(0);

/// EDIT-SEL-4: with `selectedTextForegroundSingleColor` (`Parameters.cpp:7282`,
/// `ScintillaEditView.cpp:3213-3218`), selected text, every selection's, is drawn in *Selected
/// text colour*'s `fgColor` (black where the styles set none) instead of its style's colour.
pub(crate) fn refresh_selection_text(editor: &Entity<Editor>, cx: &mut App) {
    let colour = (crate::preferences::view_field("selectedTextForegroundSingleColor", cx) == "yes")
        .then(|| {
            widget("Selected text colour", cx)
                .and_then(|style| style.fg.rgb())
                .unwrap_or([0, 0, 0])
        });
    editor.update(cx, |editor, cx| {
        let Some([r, g, b]) = colour else {
            editor.clear_highlights(SELECTION_TEXT, cx);
            return;
        };
        let display = editor.display_snapshot(cx);
        let ranges = editor
            .selections
            .all_anchors(&display)
            .iter()
            .map(|selection| selection.start..selection.end)
            .collect();
        let style = HighlightStyle {
            color: Some(gpui::rgb(u32::from_be_bytes([0, r, g, b])).into()),
            ..Default::default()
        };
        editor.highlight_text(SELECTION_TEXT, ranges, style, cx);
    });
}

/// STYLE-OVR-1 and LEX-SQL-1: `config.xml`'s `globalOverride` flags and SQL backslash option,
/// every view restyled when they change.
pub(crate) fn set_lexer_params(params: Params, cx: &mut App) {
    let Some(highlighter) = cx.try_global::<Highlighter>() else {
        return;
    };
    if highlighter.defaults.params == params {
        return;
    }
    let mut defaults = Defaults::clone(&highlighter.defaults);
    defaults.params = params;
    set_styles(defaults, cx);
}

pub fn set_styles(defaults: Defaults, cx: &mut App) {
    let dark = cx.global::<Highlighter>().dark;
    let default_font = crate::themes::apply(&defaults, dark, cx);
    let highlighter = cx.global_mut::<Highlighter>();
    highlighter.default_font = default_font;
    highlighter.defaults = Arc::new(defaults);
    highlighter.mirrors.clear();
    highlighter.painted.clear();
    highlighter.idle.clear();
    let buffers: Vec<EntityId> = highlighter.editors.keys().copied().collect();
    for buffer in buffers {
        repaint(buffer, cx);
    }
    crate::commands::representations::restyle(cx);
}

/// Adds the language item to a workspace's status bar.
pub fn add_status_item(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let item = cx.new(|cx| LanguageStatus::new(window, cx));
    workspace.status_bar().update(cx, |status_bar, cx| {
        status_bar.add_right_item(item, window, cx);
    });
}

/// The status bar's language item (LANG-MENU-4), which also keeps the Language menu's check on
/// the active document's language (LANG-MENU-3). GPUI's menu items are checked when the menus
/// are set (`gpui_macos/src/platform.rs:427`), so a change sets them again, from the active
/// window only, as Zed does after a keymap change (`zed/src/zed.rs:2326`).
pub struct LanguageStatus {
    buffer: Option<gpui::Entity<Buffer>>,
    _observe: [Subscription; 2],
}

impl LanguageStatus {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let changes = cx.global::<Highlighter>().changes.clone();
        Self {
            buffer: None,
            _observe: [
                cx.observe_in(&changes, window, |status, _, window, cx| {
                    status.changed(window, cx)
                }),
                cx.observe_window_activation(window, Self::changed),
            ],
        }
    }

    fn language(&self, cx: &App) -> Option<DocLang> {
        let buffer = self.buffer.as_ref()?;
        doc_lang(&cx.global::<Highlighter>().documents, buffer.entity_id())
    }

    /// The text shown: `status_text` of the active document's language, empty with none.
    pub fn label(&self, cx: &App) -> String {
        self.language(cx)
            .map(|(lang, name)| lang_menu::status_text(lang, &name))
            .unwrap_or_default()
    }

    fn changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.is_window_active() {
            crate::menus::refresh(cx);
        }
        cx.notify();
    }
}

impl Render for LanguageStatus {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        Label::new(self.label(cx)).size(LabelSize::Small)
    }
}

impl StatusItemView for LanguageStatus {
    fn set_active_pane_item(
        &mut self,
        active_pane_item: Option<&dyn ItemHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.buffer = active_pane_item
            .and_then(|item| item.act_as::<Editor>(cx))
            .and_then(|editor| editor.read(cx).buffer().read(cx).as_singleton());
        self.changed(window, cx);
    }

    fn hide_setting(&self, _: &App) -> Option<workspace::HideStatusItem> {
        // Notepad++'s status bar always shows the language.
        None
    }
}

/// Repaints every editor showing buffer `id`.
fn repaint(id: EntityId, cx: &mut App) {
    let editors: Vec<_> = cx
        .global::<Highlighter>()
        .editors
        .get(&id)
        .into_iter()
        .flatten()
        .filter_map(WeakEntity::upgrade)
        .collect();
    for editor in editors {
        editor.update(cx, refresh);
    }
}

/// ADR 0017: Zed's grammars keep brackets, indentation and outline, and Lexilla alone colours, so
/// every theme's syntax table is emptied and the active theme reloaded with it. Building themes
/// from `stylers.xml`'s global styles is M4 ticket 5's.
fn empty_syntax(cx: &mut App) {
    let registry = theme::ThemeRegistry::global(cx);
    let themes: Vec<theme::Theme> = registry
        .list_names()
        .iter()
        .filter_map(|name| registry.get(name).ok())
        .map(|theme| {
            let mut theme = theme.as_ref().clone();
            theme.styles.syntax = Arc::new(theme::SyntaxTheme::new([]));
            theme
        })
        .collect();
    registry.insert_themes(themes);
    theme_settings::reload_theme(cx);
}

/// The byte range of `editor`'s visible rows and one screen above and below (STYLE-PAINT-3).
fn painted_range(editor: &mut Editor, cx: &mut Context<Editor>) -> Range<usize> {
    let rows = editor
        .visible_row_count()
        .map_or(UNLAID_ROWS, |rows| rows + 1);
    let display = editor.display_snapshot(cx);
    let last_row = display.max_point().row().0;
    let top = editor.scroll_position(cx).y.max(0.) as u32;
    let first = top.saturating_sub(rows).min(last_row);
    let end = top.saturating_add(2 * rows);
    let buffer = display.buffer_snapshot();
    // Whole points: a row can begin inside a soft-wrapped line (`display_map.rs:1805`).
    let offset = |row: u32| {
        let point =
            display.display_point_to_point(DisplayPoint::new(DisplayRow(row), 0), Bias::Left);
        buffer.point_to_offset(point).0
    };
    let start = offset(first);
    let end = if end > last_row {
        buffer.len().0
    } else {
        offset(end)
    };
    start..end.max(start)
}

/// The buffer rows on display rows `top..=top + span` of `display`, as runs of consecutive rows:
/// the rows of the text each display row shows between its fold placeholders, or the row it
/// starts on when it shows none, so the rows a fold hides add nothing (Scintilla paints only
/// visible lines, `scintilla/src/EditView.cxx:2567-2571`).
pub(crate) fn shown_rows(
    display: &DisplaySnapshot,
    top: u32,
    span: u32,
) -> Vec<RangeInclusive<u32>> {
    fn add(runs: &mut Vec<RangeInclusive<u32>>, row: u32) {
        match runs.last_mut() {
            Some(run) if row <= run.end().saturating_add(1) => {
                *run = *run.start()..=row.max(*run.end());
            }
            _ => runs.push(row..=row),
        }
    }
    let last = display.max_point().row().0;
    let top = top.min(last);
    let bottom = top.saturating_add(span).min(last);
    let mut runs: Vec<RangeInclusive<u32>> = Vec::new();
    for row in top..=bottom {
        let row = DisplayRow(row);
        let start = DisplayPoint::new(row, 0).to_point(display);
        let end = DisplayPoint::new(row, display.line_len(row)).to_point(display);
        if start.row == end.row {
            add(&mut runs, start.row);
            continue;
        }
        let segments = visible_segments(display, start..end);
        if segments.is_empty() {
            add(&mut runs, start.row);
        }
        for segment in segments {
            for buffer_row in segment.start.row..=segment.end.row {
                add(&mut runs, buffer_row);
            }
        }
    }
    runs
}

/// The text of `range`, in `display`'s buffer points, that no fold hides: `range` less every
/// fold over it, empty pieces dropped.
pub(crate) fn visible_segments(
    display: &DisplaySnapshot,
    range: Range<Point>,
) -> Vec<Range<Point>> {
    let buffer = display.buffer_snapshot();
    let mut segments = Vec::new();
    let mut at = range.start;
    for fold in display.folds_in_range(range.clone()) {
        let (start, end) = (
            fold.range.start.to_point(buffer),
            fold.range.end.to_point(buffer),
        );
        if start > at {
            segments.push(at..start.min(range.end));
        }
        at = at.max(end);
        if at >= range.end {
            break;
        }
    }
    if at < range.end {
        segments.push(at..range.end);
    }
    segments
}

/// [`shown_rows`] for `editor`'s screen: its top display row through its last, partly shown one,
/// at most `cap` rows after the top; [`UNLAID_ROWS`] rows before the first layout.
pub(crate) fn rows_on_screen(
    editor: &mut Editor,
    cap: u32,
    cx: &mut Context<Editor>,
) -> Vec<RangeInclusive<u32>> {
    let top = editor.scroll_position(cx).y.max(0.);
    let rows = editor
        .visible_line_count()
        .unwrap_or(f64::from(UNLAID_ROWS));
    let display = editor.display_snapshot(cx);
    let span = ((top + rows).ceil() - top.floor()) as u32;
    shown_rows(&display, top.floor() as u32, span.min(cap))
}

/// Runs `paint` for `editor` whenever its layout may have changed the rows it shows without an
/// edit or a scroll: a fold or a new wrap width, where the editor only notifies
/// (`fold.rs:589-601`), and a window resize, whose row count the next layout sets with no event
/// (`element.rs:9097`, `scroll.rs:628-639`). Next-frame callbacks run before that frame's draw,
/// so a resize waits two. `paint` must return at once when the rows it painted are still shown.
pub(crate) fn repaint_on_layout(
    window: &mut Window,
    cx: &mut Context<Editor>,
    paint: impl Fn(&Entity<Editor>, &mut Window, &mut App) + 'static,
) {
    let paint = Rc::new(paint);
    let handle = window.window_handle();
    let notified = paint.clone();
    cx.observe_self(move |_, cx| {
        let editor = cx.entity();
        let paint = notified.clone();
        cx.defer(move |cx| {
            handle
                .update(cx, |_, window, cx| paint(&editor, window, cx))
                .ok();
        });
    })
    .detach();
    let editor = cx.entity().downgrade();
    cx.observe_window_bounds(window, move |_, window, _| {
        let (editor, paint) = (editor.clone(), paint.clone());
        window.on_next_frame(move |window, _| {
            window.on_next_frame(move |window, cx| {
                if let Some(editor) = editor.upgrade() {
                    paint(&editor, window, cx);
                }
            });
        });
    })
    .detach();
}

/// Repaints `editor` from its buffer's mirror, set up again when the language or appearance
/// changed and brought up to the buffer's text otherwise.
fn refresh(editor: &mut Editor, cx: &mut Context<Editor>) {
    let Some(buffer) = editor.buffer().read(cx).as_singleton() else {
        return;
    };
    let id = buffer.entity_id();
    let snapshot = buffer.read(cx).text_snapshot();
    let range = painted_range(editor, cx);
    let editor_id = cx.entity_id();
    let runs = cx.update_global::<Highlighter, _>(|highlighter, _| {
        // Large-file mode paints no styles (`SC_DOCUMENTOPTION_STYLES_NONE`, `Buffer.cpp:997`).
        let lang =
            doc_lang(&highlighter.documents, id).filter(|_| !highlighter.documents.is_large(id));
        let previous = highlighter.painted.get(&editor_id);
        let same_metrics = |last: &Painted| {
            last.lang == lang
                && last.dark == highlighter.dark
                && last.text.version() == snapshot.version()
        };
        let unchanged = previous.is_some_and(|last| {
            last.range == range && same_metrics(last) && (last.complete || last.pending)
        });
        if unchanged {
            return Err(());
        }
        let need_metrics = !previous.is_some_and(|last| same_metrics(last) && last.complete);
        highlighter.painted.insert(
            editor_id,
            Painted {
                range: range.clone(),
                lang: lang.clone(),
                dark: highlighter.dark,
                text: snapshot.clone(),
                complete: true,
                pending: false,
            },
        );
        highlighter.idle.remove(&editor_id);
        let Some(lang) = lang else {
            return Ok(None);
        };
        Ok(
            match highlighter.runs(id, &lang, snapshot, range, need_metrics) {
                Ok(runs) => {
                    if let Some(last) = highlighter.painted.get_mut(&editor_id) {
                        last.complete = runs.complete;
                        last.pending = !runs.complete;
                    }
                    Some(runs)
                }
                Err(error) => {
                    log::error!("colouring {}: {error:?}", lang.0.lang_name());
                    highlighter.mirrors.remove(&id);
                    None
                }
            },
        )
    });
    let Ok(runs) = runs else {
        return;
    };
    let PaintRuns {
        visible,
        metrics,
        complete,
    } = runs.unwrap_or_else(|| PaintRuns {
        metrics: Some(MetricsUpdate::Clear),
        visible: Some(Vec::new()),
        complete: true,
    });
    if !complete {
        // Styles the next stretch on a later turn, after any input queued meanwhile.
        let next = cx.spawn(async move |editor, cx| {
            editor
                .update(cx, |editor, cx| {
                    let highlighter = cx.global_mut::<Highlighter>();
                    if let Some(last) = highlighter.painted.get_mut(&editor_id) {
                        last.pending = false;
                    }
                    refresh(editor, cx)
                })
                .ok();
        });
        cx.global_mut::<Highlighter>().idle.insert(editor_id, next);
    }
    if visible.is_none() && metrics.is_none() {
        return;
    }
    editor.set_text_style_refinement(TextStyleRefinement {
        font_style: Some(cx.global::<Highlighter>().default_font.style),
        ..Default::default()
    });
    cx.notify();
    let multi = editor.buffer().read(cx).snapshot(cx);
    if let Some(metrics) = metrics {
        let styles = match metrics {
            MetricsUpdate::Clear => None,
            // Zed's display takes the whole set of styled ranges at once
            // (`DisplayMap::set_lexer_wrap_styles`), so every run is anchored again.
            MetricsUpdate::Replace(runs) => {
                #[cfg(test)]
                count_mixed(|work| work.anchored += runs.len());
                Some(editor::display_map::LexerStyles {
                    ranges: anchored_styles(&runs, &multi, cx).into_values().collect(),
                    configured_fonts: mixed_lexer_fonts(id, cx),
                })
            }
        };
        editor.set_lexer_wrap_styles(styles, cx);
    }
    let Some(visible) = visible else { return };
    let keys = anchored_styles(&visible, &multi, cx);
    editor.clear_highlights_with(
        &mut |key| {
            matches!(key, HighlightKey::ConsoleAnsiHighlight(style)
                if u8::try_from(*style).is_ok_and(|style| !keys.contains_key(&style)))
        },
        cx,
    );
    for editor::display_map::LexerWrapStyle {
        key,
        highlight,
        ranges,
        font,
    } in keys.into_values()
    {
        if font.family.is_some() || font.size_delta != gpui::Pixels::ZERO {
            editor.highlight_text_with_font(key, ranges, highlight, font, cx);
        } else {
            editor.highlight_text_key(key, ranges, highlight, false, cx);
        }
    }
}

fn anchored_styles(
    runs: &[Run],
    multi: &editor::MultiBufferSnapshot,
    cx: &mut App,
) -> HashMap<u8, editor::display_map::LexerWrapStyle> {
    let mut keys = HashMap::new();
    for &Run {
        ref range,
        style,
        mut highlight,
        bold,
        ref face,
        size_delta,
    } in runs
    {
        // Lexers style bytes; a run boundary inside a character moves out to its edges.
        let start = multi.clip_offset(MultiBufferOffset(range.start), Bias::Left);
        let end = multi.clip_offset(MultiBufferOffset(range.end), Bias::Right);
        if start >= end {
            continue;
        }
        keys.entry(style)
            .or_insert_with(|| {
                let family = face.as_deref().map(|face| {
                    let resolved = crate::themes::resolve_font(
                        Some(face),
                        &crate::themes::installed_families(cx),
                    );
                    if !bold {
                        highlight.font_weight =
                            Some(FontWeight(f32::from(resolved.weight.unwrap_or(400))));
                    }
                    if resolved.italic == Some(true) {
                        highlight.font_style = Some(FontStyle::Italic);
                    }
                    resolved.family.into()
                });
                editor::display_map::LexerWrapStyle {
                    key: HighlightKey::ConsoleAnsiHighlight(usize::from(style)),
                    highlight,
                    ranges: Vec::new(),
                    font: editor::display_map::HighlightFont { family, size_delta },
                }
            })
            .ranges
            .push(multi.anchor_after(start)..multi.anchor_before(end));
    }
    keys
}

/// Non-buffer widget styles (`STYLE_LINENUMBER` 33 through `STYLE_FOLDDISPLAYTEXT` 39) are
/// excluded from document-wide mixed-font metrics so gutter/calltip sizes never inflate rows.
fn is_buffer_style(style: u8) -> bool {
    !(33..=39).contains(&style)
}

fn has_mixed_fonts(view: &ViewStyles) -> bool {
    let default = view.style(STYLE_DEFAULT);
    (0..=u8::MAX)
        .filter(|&style| is_buffer_style(style))
        .any(|style| {
            let style = view.style(style);
            style.size != default.size || style.font != default.font
        })
}

fn mixed_lexer_fonts(
    id: EntityId,
    cx: &mut App,
) -> Vec<(editor::display_map::HighlightFont, HighlightStyle)> {
    let highlighter = cx.global::<Highlighter>();
    let default_face_weight = highlighter.default_font.face_weight;
    let default_face_italic = highlighter.default_font.face_italic;
    let Some(mirror) = highlighter.mirrors.get(&id) else {
        return Vec::new();
    };
    let view = &mirror.lexed.view;
    if !has_mixed_fonts(view) {
        return Vec::new();
    }
    let default = view.style(STYLE_DEFAULT);
    let default_bold = default.bold;
    let default_italic = default.italic;
    let base_size = crate::themes::font_pixels(default.size);
    let variants: std::collections::BTreeSet<_> = (0..=u8::MAX)
        .filter(|&style| is_buffer_style(style))
        .map(|id| {
            let style = view.style(id);
            let family = (style.font != default.font)
                .then(|| style.font.clone())
                .flatten();
            (family, style.size, style.bold, style.italic)
        })
        .collect();
    let installed = crate::themes::installed_families(cx);
    variants
        .into_iter()
        .map(|(face, points, bold, italic)| {
            let resolved = face
                .as_deref()
                .map(|name| crate::themes::resolve_font(Some(name), &installed));
            let face_weight = resolved
                .as_ref()
                .map(|font| FontWeight(f32::from(font.weight.unwrap_or(400))));
            let face_italic = resolved.as_ref().map(|font| font.italic.unwrap_or(false));
            let family = resolved.map(|font| font.family.into());
            (
                editor::display_map::HighlightFont {
                    family,
                    size_delta: crate::themes::font_pixels(points) - base_size,
                },
                HighlightStyle {
                    font_weight: overlay_weight(
                        bold,
                        default_bold,
                        default_face_weight,
                        face_weight,
                    ),
                    font_style: overlay_style(
                        italic,
                        default_italic,
                        default_face_italic,
                        face_italic,
                    ),
                    ..Default::default()
                },
            )
        })
        .collect()
}

impl Highlighter {
    fn sync_mirror(
        &mut self,
        id: EntityId,
        lang: &DocLang,
        snapshot: BufferSnapshot,
    ) -> Result<&mut Lexed, lexilla::Error> {
        let dark = self.dark;
        let current = self
            .mirrors
            .get(&id)
            .is_some_and(|mirror| mirror.lang == *lang && mirror.dark == dark);
        if current {
            let mirror = self.mirrors.get_mut(&id).expect("checked");
            // Edits come in order; each one's new start is where it lies in the mirror once the
            // edits before it are applied.
            for edit in snapshot.edits_since::<usize>(mirror.synced.version()) {
                let text: String = snapshot.text_for_range(edit.new.clone()).collect();
                let old_len = edit.old.end - edit.old.start;
                mirror
                    .lexed
                    .edit(edit.new.start..edit.new.start + old_len, text.as_bytes())?;
            }
            mirror.synced = snapshot;
        } else {
            let stylers = if dark {
                &self.defaults.dark
            } else {
                &self.defaults.light
            };
            // `setUserLexer`'s UDL (`ScintillaEditView.cpp:1880-1886`): the buffer's by name.
            let user = (lang.0 == LangType::User)
                .then(|| udl::find(&self.defaults.udls, &lang.1))
                .flatten();
            let lexed = Lexed::new(
                lang.0,
                snapshot.text().as_bytes(),
                &self.defaults.langs,
                stylers,
                user,
                self.defaults.params,
            )?;
            self.mirrors.insert(
                id,
                Mirror {
                    lang: lang.clone(),
                    dark,
                    lexed,
                    synced: snapshot,
                    mixed: None,
                },
            );
        }
        Ok(&mut self.mirrors.get_mut(&id).expect("set above").lexed)
    }

    /// The viewport's paint runs, and the complete geometry overlay if wrapping needs one.
    fn runs(
        &mut self,
        id: EntityId,
        lang: &DocLang,
        snapshot: BufferSnapshot,
        range: Range<usize>,
        need_metrics: bool,
    ) -> Result<PaintRuns, lexilla::Error> {
        self.sync_mirror(id, lang, snapshot)?;
        let default_face_weight = self.default_font.face_weight;
        let default_face_italic = self.default_font.face_italic;
        let mirror = self.mirrors.get_mut(&id).expect("set above");
        let len = mirror.lexed.document.len();
        let end = range.end.min(len);
        let mixed = has_mixed_fonts(&mirror.lexed.view);
        let complete = mirror.lexed.style_bounded(if mixed { len } else { end })?;
        let (visible, metrics) = if mixed {
            // Keep the previous overlay until layout can publish its replacement with wrap geometry.
            let metrics = if need_metrics && complete {
                let updated = match mirror.mixed.as_mut() {
                    Some(cache)
                        if cache.default_face_weight == default_face_weight
                            && cache.default_face_italic == default_face_italic =>
                    {
                        mirror.lexed.update_mixed_runs(cache, &mirror.synced)?;
                        Arc::clone(&cache.runs)
                    }
                    _ => {
                        #[cfg(test)]
                        count_mixed(|work| {
                            work.styles_read += len;
                            work.rebuilt += len;
                        });
                        let runs = Arc::new(mirror.lexed.paint_runs(
                            0..len,
                            default_face_weight,
                            default_face_italic,
                        )?);
                        mirror.mixed = Some(MixedCache {
                            default_face_weight,
                            default_face_italic,
                            styles: mirror.lexed.document.styles(0..len)?,
                            text: mirror.synced.clone(),
                            runs: Arc::clone(&runs),
                        });
                        runs
                    }
                };
                Some(MetricsUpdate::Replace(updated))
            } else {
                None
            };
            (None, metrics)
        } else {
            mirror.mixed = None;
            let visible = mirror.lexed.paint_runs(
                range.start.min(end)..end,
                default_face_weight,
                default_face_italic,
            )?;
            (Some(visible), need_metrics.then_some(MetricsUpdate::Clear))
        };
        Ok(PaintRuns {
            visible,
            metrics,
            complete,
        })
    }
}

/// The stretches whose style bytes differ between `old` and `new`, as old and new ranges,
/// ascending and apart. `edits` took the text `old` styles to the text `new` styles: the bytes
/// an edit replaced count as changed, and the bytes between edits are compared where they moved.
/// Equal 256-byte blocks are skipped whole; a stretch ends at its last differing byte.
fn changed_styles(
    old: &[u8],
    new: &[u8],
    edits: impl IntoIterator<Item = text::Edit<usize>>,
) -> Vec<(Range<usize>, Range<usize>)> {
    const BLOCK: usize = 256;
    fn add(changed: &mut Vec<(Range<usize>, Range<usize>)>, old: Range<usize>, new: Range<usize>) {
        match changed.last_mut() {
            Some((last_old, last_new)) if last_old.end == old.start => {
                last_old.end = old.end;
                last_new.end = new.end;
            }
            _ if old.is_empty() && new.is_empty() => {}
            _ => changed.push((old, new)),
        }
    }
    // The bytes `old[from..to]` moved to `new[at..]` unedited; their style may still differ.
    let compare = |changed: &mut Vec<_>, from: usize, to: usize, at: usize| {
        let (a, b) = (&old[from..to], &new[at..at + to - from]);
        let mut i = 0;
        while i < a.len() {
            let mut end = (i + BLOCK).min(a.len());
            if a[i..end] == b[i..end] {
                i = end;
                continue;
            }
            let differs = |(x, y): (&u8, &u8)| x != y;
            let start = i + a[i..end]
                .iter()
                .zip(&b[i..end])
                .position(differs)
                .expect("differ");
            while end < a.len() {
                let next = (end + BLOCK).min(a.len());
                if a[end..next] == b[end..next] {
                    break;
                }
                end = next;
            }
            let last = a[..end]
                .iter()
                .zip(&b[..end])
                .rposition(differs)
                .expect("differ");
            add(
                changed,
                from + start..from + last + 1,
                at + start..at + last + 1,
            );
            i = end;
        }
    };
    let mut changed = Vec::new();
    let (mut from, mut at) = (0, 0);
    for edit in edits {
        let (unedited, moved) = (edit.old.start - from, edit.new.start - at);
        if unedited != moved || edit.old.end > old.len() || edit.new.end > new.len() {
            return vec![(0..old.len(), 0..new.len())];
        }
        compare(&mut changed, from, edit.old.start, at);
        add(&mut changed, edit.old.clone(), edit.new.clone());
        (from, at) = (edit.old.end, edit.new.end);
    }
    if old.len() - from != new.len() - at {
        return vec![(0..old.len(), 0..new.len())];
    }
    compare(&mut changed, from, old.len(), at);
    changed
}

impl Lexed {
    /// Brings `cache` to the current styles and `text` (STYLE-PAINT-3). Runs depend only on
    /// the style bytes, so the runs over bytes whose style did not change are kept, moved with
    /// the text, and only the changed stretches ([`changed_styles`]) are built again; two
    /// distant edits rebuild two stretches, not the bytes between. The result equals a fresh
    /// whole-document [`Lexed::paint_runs`]: pieces rejoin wherever that pass would merge them.
    ///
    /// Lexilla reports no restyled range, so every refresh still reads and compares the whole
    /// document's style bytes.
    fn update_mixed_runs(
        &self,
        cache: &mut MixedCache,
        text: &BufferSnapshot,
    ) -> Result<(), lexilla::Error> {
        let styles = self.document.styles(0..self.document.len())?;
        #[cfg(test)]
        count_mixed(|work| work.styles_read += styles.len());
        let changed = changed_styles(
            &cache.styles,
            &styles,
            text.edits_since::<usize>(cache.text.version()),
        );
        cache.text = text.clone();
        if changed.is_empty() {
            cache.styles = styles;
            return Ok(());
        }
        let runs = Arc::try_unwrap(std::mem::take(&mut cache.runs)).unwrap_or_else(|shared| {
            #[cfg(test)]
            count_mixed(|work| work.copied += shared.len());
            (*shared).clone()
        });
        let mut out: Vec<Run> = Vec::with_capacity(runs.len());
        let push = |out: &mut Vec<Run>, run: Run| match out.last_mut() {
            Some(last)
                if last.range.end == run.range.start && self.same_paint(last.style, run.style) =>
            {
                last.range.end = run.range.end;
            }
            _ => out.push(run),
        };
        // Moves the old runs' parts over `old` to `new_start`. A part cut from the start of its
        // run starts its own group, which takes its first byte's style.
        let keep = |out: &mut Vec<Run>,
                    runs: &mut std::iter::Peekable<std::vec::IntoIter<Run>>,
                    old: Range<usize>,
                    new_start: usize| {
            while let Some(run) = runs.peek() {
                if run.range.end <= old.start {
                    runs.next();
                    continue;
                }
                let (start, end) = (run.range.start.max(old.start), run.range.end.min(old.end));
                if start >= end {
                    break;
                }
                let whole = run.range.end <= old.end;
                let mut part = if whole {
                    runs.next().expect("peeked")
                } else {
                    #[cfg(test)]
                    count_mixed(|work| work.copied += 1);
                    run.clone()
                };
                let shift = |at: usize| at - old.start + new_start;
                if start != part.range.start {
                    part.style = styles[shift(start)];
                }
                part.range = shift(start)..shift(end);
                push(out, part);
                if !whole {
                    break;
                }
            }
        };
        let mut runs = runs.into_iter().peekable();
        let (mut old_from, mut new_from) = (0, 0);
        for (old, new) in changed {
            keep(&mut out, &mut runs, old_from..old.start, new_from);
            #[cfg(test)]
            count_mixed(|work| work.rebuilt += new.len());
            if !new.is_empty() {
                for run in self.paint_runs(
                    new.clone(),
                    cache.default_face_weight,
                    cache.default_face_italic,
                )? {
                    push(&mut out, run);
                }
            }
            (old_from, new_from) = (old.end, new.end);
        }
        keep(&mut out, &mut runs, old_from..cache.styles.len(), new_from);
        cache.styles = styles;
        cache.runs = Arc::new(out);
        Ok(())
    }

    fn paint_runs(
        &self,
        range: Range<usize>,
        default_face_weight: FontWeight,
        default_face_italic: bool,
    ) -> Result<Vec<Run>, lexilla::Error> {
        let runs = self.styled_runs(range)?;
        let default = self.view.style(STYLE_DEFAULT);
        let default_size = crate::themes::font_pixels(default.size);
        let ctx = StyleContext {
            default_foreground: Some(default.fg),
            default_bold: default.bold,
            default_face_weight,
            default_italic: default.italic,
            default_face_italic,
            face_weight: None,
            face_italic: None,
        };
        Ok(runs
            .into_iter()
            .map(|(range, style)| {
                let view_style = self.view.style(style);
                let face = (view_style.font != default.font)
                    .then(|| view_style.font.clone())
                    .flatten();
                let highlight = self.highlight(style);
                Run {
                    range,
                    style,
                    highlight: highlight_style(highlight, ctx),
                    bold: highlight.bold,
                    face,
                    size_delta: crate::themes::font_pixels(view_style.size) - default_size,
                }
            })
            .collect())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::path::PathBuf;

    use editor::ToOffset as _;
    use gpui::{Entity, TestAppContext, WindowHandle};
    use workspace::{MultiWorkspace, Workspace};

    use super::*;

    /// A sample each language colours. Most take the first word of their first keyword list; these
    /// need a construct of their own.
    const SAMPLES: &[(&str, &str)] = &[
        ("bash", "# comment\necho $HOME\n"),
        ("diff", "--- a\n+++ b\n@@ -1 +1 @@\n-old\n+new\n"),
        ("errorlist", "file.c:12: error: x\n"),
        ("escseq", "\u{1b}[31mred\u{1b}[0m\n"),
        ("ini", "; comment\n[section]\nkey=value\n"),
        ("inno", "[Setup]\n; comment\nAppName=x\n"),
        ("ihex", ":0300300002337A1E\n:00000001FF\n"),
        ("kix", "; comment\n$x = 1\n"),
        ("latex", "\\section{x} % comment\n"),
        ("makefile", "# comment\nall: x\n"),
        ("props", "# comment\n[section]\nkey=value\n"),
        ("registry", "[HKEY_LOCAL_MACHINE\\Software]\n\"a\"=\"b\"\n"),
        ("srec", "S00F000068656C6C6F202020202000003C\nS9030000FC\n"),
        ("tehex", "%1561C0000000000000000000000000\n"),
        ("tex", "\\section{x} % comment\n"),
        ("txt2tags", "= Title =\n**bold**\n"),
        ("yaml", "# comment\nkey: value\n"),
    ];

    /// STYLE-PAINT-4: what an editor view lexes with `null`, and so never colours.
    const UNCOLOURED: [&str; 3] = ["normal", "nfo", "searchResult"];

    fn sample(language: &npp_core::formats::langs::Language) -> String {
        if let Some((_, sample)) = SAMPLES.iter().find(|(name, _)| *name == language.name) {
            return (*sample).to_string();
        }
        let word = language
            .keywords
            .iter()
            .find_map(|list| list.split_whitespace().next())
            .unwrap_or("");
        // Non-ASCII text after the word, so run edges meet multi-byte characters.
        format!("{word} é→x\n")
    }

    /// A temporary file named `name` holding `text`, in a canonical folder.
    pub(crate) fn file(name: &str, text: &str) -> (tempfile::TempDir, PathBuf) {
        let folder = tempfile::tempdir().expect("temporary folder");
        let path = folder.path().canonicalize().expect("canonical").join(name);
        std::fs::write(&path, text).expect("write");
        (folder, path)
    }

    pub(crate) async fn window_with(
        path: PathBuf,
        cx: &mut TestAppContext,
    ) -> (
        WindowHandle<MultiWorkspace>,
        Entity<Workspace>,
        Entity<Editor>,
    ) {
        let app_state = crate::tests::real_app_state(cx);
        cx.update(|cx| crate::open_in_new_window(vec![path], app_state, cx))
            .await
            .expect("window");
        let window = cx
            .update(|cx| cx.windows().last()?.downcast::<MultiWorkspace>())
            .expect("a workspace window");
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("window");
        let mut editor = None;
        for _ in 0..400 {
            cx.run_until_parked();
            editor =
                workspace.read_with(cx, |workspace, cx| workspace.active_item_as::<Editor>(cx));
            if editor.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        (window, workspace, editor.expect("an editor"))
    }

    pub(crate) fn documents(cx: &mut TestAppContext) -> Arc<Documents> {
        cx.update(|cx| cx.global::<Highlighter>().documents.clone())
    }

    pub(crate) fn buffer_of(editor: &Entity<Editor>, cx: &mut TestAppContext) -> Entity<Buffer> {
        editor
            .read_with(cx, |editor, cx| editor.buffer().read(cx).as_singleton())
            .expect("one buffer")
    }

    pub(crate) fn replace_text(buffer: &Entity<Buffer>, text: &str, cx: &mut TestAppContext) {
        buffer.update(cx, |buffer, cx| {
            let len = buffer.len();
            buffer.edit([(0..len, text)], None, cx)
        });
    }

    fn set(buffer: &Entity<Buffer>, lang: LangType, cx: &mut TestAppContext) {
        assert!(
            cx.update(|cx| set_language(buffer, lang, "", cx)),
            "a document"
        );
        cx.run_until_parked();
    }

    /// The editor's painted runs, as byte ranges with their style byte, in text order.
    pub(crate) fn painted(
        editor: &Entity<Editor>,
        cx: &mut TestAppContext,
    ) -> Vec<(Range<usize>, u8)> {
        editor.update(cx, |editor, cx| {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            let mut runs = Vec::new();
            for style in 0..=255u8 {
                let key = HighlightKey::ConsoleAnsiHighlight(usize::from(style));
                if let Some((_, ranges)) = editor.text_highlights(key, cx) {
                    for range in ranges {
                        let start = range.start.to_offset(&snapshot).0;
                        let end = range.end.to_offset(&snapshot).0;
                        runs.push((start..end, style));
                    }
                }
            }
            runs.sort_by_key(|(range, _)| range.start);
            runs
        })
    }

    /// What a fresh lex of all of `text` paints, cut to `range`: the oracle for an edited mirror.
    fn whole(lang: LangType, text: &str, range: Range<usize>) -> Vec<(Range<usize>, u8)> {
        let defaults = Defaults::shipped();
        let mut lexed = Lexed::new(
            lang,
            text.as_bytes(),
            &defaults.langs,
            &defaults.light,
            None,
            Params::default(),
        )
        .expect("a lexer");
        lexed
            .runs(0..text.len())
            .expect("runs")
            .into_iter()
            .map(|(run, style)| (run.start.max(range.start)..run.end.min(range.end), style))
            .filter(|(run, _)| run.start < run.end)
            .collect()
    }

    /// The line boundary at or after `at`: where a painted window ends.
    fn line_boundary(text: &str, at: usize) -> usize {
        if at == 0 || text[..at].ends_with('\n') {
            return at;
        }
        text[at..].find('\n').map_or(text.len(), |i| at + i + 1)
    }

    /// Every language of `langs.model.xml` colours its sample in an editor, except the three an
    /// editor lexes with `null`; switching language repaints from scratch, leaving none of the
    /// previous language's keys.
    #[gpui::test]
    async fn every_language_colours_its_sample(cx: &mut TestAppContext) {
        let (_folder, path) = file("sample.txt", "");
        let (_window, _workspace, editor) = window_with(path, cx).await;
        let buffer = buffer_of(&editor, cx);
        let defaults = Defaults::shipped();
        assert_eq!(defaults.langs.languages.len(), 96);
        let mut uncoloured = Vec::new();
        for language in &defaults.langs.languages {
            let text = sample(language);
            replace_text(&buffer, &text, cx);
            set(&buffer, language.lang, cx);
            let runs = painted(&editor, cx);
            assert_eq!(
                runs,
                whole(language.lang, &text, 0..text.len()),
                "{}: what the editor paints is the lexer's runs",
                language.name
            );
            if runs.is_empty() {
                uncoloured.push(language.name.as_str());
            }
        }
        assert_eq!(uncoloured, UNCOLOURED);
    }

    /// STYLE-PAINT-3: after edits the editor paints what a fresh lex of its text paints, the mirror
    /// holds the buffer's text, and a scroll paints the rows it reaches and drops the others.
    #[gpui::test]
    async fn colours_follow_edit_and_scroll(cx: &mut TestAppContext) {
        let line = "int main() { return 0; } // é\n";
        let (_folder, path) = file("big.txt", &line.repeat(5_000));
        let (window, _workspace, editor) = window_with(path, cx).await;
        let buffer = buffer_of(&editor, cx);
        set(&buffer, LangType::Cpp, cx);
        let first = painted(&editor, cx);
        assert!(!first.is_empty(), "the first screen is coloured");
        let painted_end = first.last().expect("a run").0.end;
        assert!(painted_end < line.len() * 1_000, "only a window is painted");

        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let pieces = ["/*", "*/", "\"", "x", "\n", "é", "{", "// c\n", ""];
        for _ in 0..60 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let text = buffer.read_with(cx, |buffer, _| buffer.text());
            let near = (seed as usize) % painted_end.min(text.len());
            let at = (0..=near)
                .rev()
                .find(|&i| text.is_char_boundary(i))
                .unwrap_or(0);
            let end = (at..=(at + (seed as usize >> 20) % 6).min(text.len()))
                .rev()
                .find(|&i| text.is_char_boundary(i))
                .unwrap_or(at);
            let piece = pieces[(seed as usize >> 8) % pieces.len()];
            buffer.update(cx, |buffer, cx| buffer.edit([(at..end, piece)], None, cx));
            cx.run_until_parked();
        }
        let text = buffer.read_with(cx, |buffer, _| buffer.text());
        let mirrored = cx.update(|cx| {
            let id = buffer.entity_id();
            String::from_utf8(
                cx.global::<Highlighter>().mirrors[&id]
                    .lexed
                    .text()
                    .to_vec(),
            )
            .expect("UTF-8")
        });
        assert_eq!(mirrored, text, "the mirror holds the buffer's text");
        let runs = painted(&editor, cx);
        let end = line_boundary(&text, runs.last().expect("a run").0.end);
        assert_eq!(
            runs,
            whole(LangType::Cpp, &text, 0..end),
            "an edited mirror paints what a fresh lex paints"
        );

        window
            .update(cx, |_, window, cx| {
                editor.update(cx, |editor, cx| {
                    editor.set_scroll_position(gpui::point(0., 4_000.), window, cx)
                })
            })
            .expect("window");
        cx.run_until_parked();
        let scrolled = painted(&editor, cx);
        let start = scrolled.first().expect("a run").0.start;
        let fourth_thousand = text.match_indices('\n').nth(2_500).expect("lines").0;
        assert!(
            start > fourth_thousand,
            "rows far above are dropped: {start}"
        );
        let end = line_boundary(&text, scrolled.last().expect("a run").0.end);
        let line_start = text[..start].rfind('\n').map_or(0, |i| i + 1);
        assert_eq!(
            scrolled,
            whole(LangType::Cpp, &text, line_start..end),
            "the rows reached are coloured as a whole lex colours them"
        );
    }

    /// What the first paint at the end of a 1,000,000-line C++ buffer costs: Scintilla, and the
    /// mirror, style everything before what they paint (`EnsureStyledTo`). Ignored: a measure,
    /// for an optimised build. Run:
    /// `cargo test --release -p tessera million_lines -- --ignored --nocapture`.
    #[test]
    #[ignore = "a measure for an optimised build"]
    fn million_lines_first_paint_at_the_end() {
        let line = "    int value = call(argument, 42); // a note on it\n";
        let text = line.repeat(1_000_000);
        let defaults = Defaults::shipped();
        let started = std::time::Instant::now();
        let mut lexed = Lexed::new(
            LangType::Cpp,
            text.as_bytes(),
            &defaults.langs,
            &defaults.light,
            None,
            Params::default(),
        )
        .expect("a lexer");
        let built = started.elapsed();
        let end = text.len();
        let runs = lexed.runs(end - 90 * line.len()..end).expect("runs");
        let lexed_all = started.elapsed();
        assert!(!runs.is_empty());
        let edit = std::time::Instant::now();
        lexed.edit(10..10, b"x").expect("edit");
        lexed.runs(0..90 * line.len()).expect("runs");
        let top_edit = edit.elapsed();
        // A second pane at the end: the edit above it restyles down to it.
        let far = std::time::Instant::now();
        let end = end + 1;
        lexed.runs(end - 90 * line.len()..end).expect("runs");
        eprintln!(
            "1,000,000 lines ({} MB): mirror built {built:?}, lexed to the end and painted 90 rows \
             {lexed_all:?}; an edit at the top and its first screen {top_edit:?}; then the pane \
             at the end {:?}",
            text.len() / 1_000_000,
            far.elapsed()
        );
        // What the app does instead (STYLE-PAINT-3): one bounded step per turn.
        lexed.edit(10..10, b"y").expect("edit");
        let step = std::time::Instant::now();
        let complete = lexed.style_bounded(end).expect("step");
        lexed.styled_runs(end - 90 * line.len()..end).expect("runs");
        eprintln!(
            "after another edit at the top, one bounded step towards the end and its paint {:?} \
             (window reached: {complete})",
            step.elapsed()
        );
    }

    /// LANG-EXT-1..3 and LANG-NAME-1 at open: an opened file's document takes the language its
    /// path names in the shipped `langs.xml`, and the editor showing it is coloured with it.
    #[gpui::test]
    async fn detection_follows_langs_xml(cx: &mut TestAppContext) {
        let (_folder, path) = file("main.cpp", "int main() { return 0; }\n");
        let (_window, workspace, editor) = window_with(path.clone(), cx).await;
        let buffer = buffer_of(&editor, cx);
        let documents = cx.update(|cx| cx.global::<Highlighter>().documents.clone());
        assert_eq!(documents.language(buffer.entity_id()), Some(LangType::Cpp));
        let text = "int main() { return 0; }\n";
        assert_eq!(
            painted(&editor, cx),
            whole(LangType::Cpp, text, 0..text.len())
        );
        assert!(
            !painted(&editor, cx).is_empty(),
            "the opened file is coloured"
        );

        let folder = path.parent().expect("a folder").to_path_buf();
        let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
        for (name, lang) in [
            ("script.PY", LangType::Python),
            ("Makefile", LangType::Makefile),
            ("CMakeLists.txt", LangType::Cmake),
            ("page.htm", LangType::Html),
            ("notes.unknown", LangType::Text),
            ("a.py b", LangType::Text),
        ] {
            let path = folder.join(name);
            std::fs::write(&path, "x\n").expect("write");
            let buffer = project
                .update(cx, |project, cx| project.open_local_buffer(&path, cx))
                .await
                .expect("opened");
            cx.run_until_parked();
            assert_eq!(documents.language(buffer.entity_id()), Some(lang), "{name}");
        }
    }

    pub(crate) fn menu(
        id: npp_core::menu::CommandId,
        window: WindowHandle<MultiWorkspace>,
        workspace: &Entity<Workspace>,
        cx: &mut TestAppContext,
    ) {
        window
            .update(cx, |_, window, cx| {
                workspace.update(cx, |workspace, cx| {
                    crate::menus::run(workspace, id, window, cx)
                })
            })
            .expect("window");
        cx.run_until_parked();
    }

    pub(crate) fn command(name: &str) -> npp_core::menu::CommandId {
        npp_core::menu::commands()
            .into_iter()
            .map(|(_, _, id)| id)
            .find(|id| id.name == name)
            .expect("a menu command")
    }

    /// LANG-MENU-1: every Language-menu item that names a language is performed and sets that
    /// language on the active document, "User-Defined" (`IDM_LANG_USER`) included. The UDL items
    /// are `udl_items_set_their_language`'s.
    #[gpui::test]
    async fn every_idm_lang_sets_language(cx: &mut TestAppContext) {
        let (_folder, path) = file("any.txt", "x\n");
        let (window, workspace, editor) = window_with(path, cx).await;
        let buffer = buffer_of(&editor, cx);
        let documents = cx.update(|cx| cx.global::<Highlighter>().documents.clone());
        let mut performed = 0;
        for (_, _, id) in npp_core::menu::commands() {
            if !id.name.starts_with("IDM_LANG_") {
                continue;
            }
            let lang = match npp_core::lang_menu::pick(id.value) {
                Some(npp_core::lang_menu::Pick::Lang(lang)) => lang,
                _ if crate::commands::reach(id.name).is_some() => continue,
                _ => {
                    assert_eq!(
                        crate::menus::coverage(id),
                        crate::menus::Coverage::Missing,
                        "{}: no built-in language, not performed yet",
                        id.name
                    );
                    continue;
                }
            };
            assert_ne!(
                crate::menus::coverage(id),
                crate::menus::Coverage::Missing,
                "{}",
                id.name
            );
            // Start from another language, so each command is seen to change it.
            let other = if lang == LangType::Text {
                LangType::Cpp
            } else {
                LangType::Text
            };
            set(&buffer, other, cx);
            menu(id, window, &workspace, cx);
            assert_eq!(
                documents.language(buffer.entity_id()),
                Some(lang),
                "{}",
                id.name
            );
            performed += 1;
        }
        assert_eq!(performed, 95);
    }

    /// A settings-like `Defaults` with `udls` as the user-defined languages, painted at once.
    fn with_udls(udls: Vec<npp_core::udl::UserLang>, cx: &mut TestAppContext) {
        let mut defaults = Defaults::shipped();
        defaults.udls = udls;
        cx.update(|cx| set_styles(defaults, cx));
        cx.run_until_parked();
    }

    fn udl(xml: &str) -> npp_core::udl::UserLang {
        npp_core::udl::read(xml.as_bytes(), 0)
            .expect("a UDL file")
            .langs
            .remove(0)
    }

    /// The system's mode, which the styles follow with `DarkMode`'s `enableWindowsMode` on.
    fn appearance(dark: bool, cx: &mut TestAppContext) {
        follow_system(cx);
        cx.update(|cx| {
            *theme::SystemAppearance::global_mut(cx) = theme::SystemAppearance(if dark {
                theme::Appearance::Dark
            } else {
                theme::Appearance::Light
            });
            theme_settings::reload_theme(cx);
        });
        cx.run_until_parked();
    }

    /// `config.xml`'s `DarkMode` `enableWindowsMode` on (STYLE-APPEAR-1).
    pub(crate) fn follow_system(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let preferences = cx.global_mut::<crate::preferences::Preferences>();
            preferences.change("DarkMode", Some("enableWindowsMode"), "yes");
            crate::preferences::apply(cx);
        });
        cx.run_until_parked();
    }

    /// UDL-LOC-1 and UDL-EXT-1: a `.md` file opens in the shipped Markdown UDL of the current
    /// appearance (`darkModeTheme`), and is painted with LexUser set up from it
    /// (`setUserLexer`); the status bar names it (LANG-MENU-4).
    #[gpui::test]
    async fn md_coloured_by_udl(cx: &mut TestAppContext) {
        let text = "# Title\n\n**bold** and *italic* `code`\n";
        for (dark, name) in [
            (false, "Markdown (preinstalled)"),
            (true, "Markdown (preinstalled dark mode)"),
        ] {
            let (_folder, path) = file("notes.md", text);
            let (_window, workspace, editor) = window_with(path, cx).await;
            appearance(dark, cx);
            let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
            let other = _folder
                .path()
                .canonicalize()
                .expect("canonical")
                .join("other.md");
            std::fs::write(&other, text).expect("write");
            let buffer = project
                .update(cx, |project, cx| project.open_local_buffer(&other, cx))
                .await
                .expect("opened");
            cx.run_until_parked();
            let documents = documents(cx);
            assert_eq!(documents.language(buffer.entity_id()), Some(LangType::User));
            assert_eq!(
                documents.user_name(buffer.entity_id()).as_deref(),
                Some(name)
            );
            if dark {
                continue;
            }
            let shown = buffer_of(&editor, cx);
            assert_eq!(
                documents.user_name(shown.entity_id()).as_deref(),
                Some(name)
            );
            let defaults = Defaults::shipped();
            let udl = npp_core::udl::find(&defaults.udls, name).expect("shipped");
            let mut lexed = Lexed::new(
                LangType::User,
                text.as_bytes(),
                &defaults.langs,
                &defaults.light,
                Some(udl),
                Params::default(),
            )
            .expect("LexUser");
            let runs = lexed.runs(0..text.len()).expect("runs");
            assert!(runs.len() > 2, "the UDL styles the sample: {runs:?}");
            assert_eq!(painted(&editor, cx), runs);
            let label = workspace.read_with(cx, |workspace, cx| {
                workspace
                    .status_bar()
                    .read(cx)
                    .item_of_type::<LanguageStatus>()
                    .map(|item| item.read(cx).label(cx))
            });
            assert_eq!(
                label.as_deref(),
                Some(lang_menu::status_text(LangType::User, name).as_str())
            );
        }
        appearance(false, cx);
    }

    /// UDL-EXT-1: a UDL claiming an extension wins over langs.xml's, by its name; a rename away
    /// from it decides the language from langs.xml again.
    #[gpui::test]
    async fn udl_extension_wins(cx: &mut TestAppContext) {
        let (folder, path) = file("seed.txt", "x\n");
        let (_window, workspace, _editor) = window_with(path, cx).await;
        with_udls(
            vec![udl(
                "<NotepadPlus><UserLang name=\"Mine\" ext=\"py\" udlVersion=\"2.1\">\
                 <Settings/><KeywordLists/><Styles/></UserLang></NotepadPlus>",
            )],
            cx,
        );
        let folder = folder.path().canonicalize().expect("canonical");
        let script = folder.join("script.py");
        std::fs::write(&script, "x = 1\n").expect("write");
        let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
        let buffer = project
            .update(cx, |project, cx| project.open_local_buffer(&script, cx))
            .await
            .expect("opened");
        cx.run_until_parked();
        let documents = documents(cx);
        let id = buffer.entity_id();
        assert_eq!(documents.language(id), Some(LangType::User));
        assert_eq!(documents.user_name(id).as_deref(), Some("Mine"));
        let renamed = folder.join("script.cpp");
        save_as(&project, &buffer, &renamed, cx).await;
        cx.run_until_parked();
        assert_eq!(documents.language(id), Some(LangType::Cpp));
        assert_eq!(documents.user_name(id).as_deref(), Some(""));
        with_udls(Defaults::shipped().udls, cx);
    }

    /// LANG-MENU-2, -3: the UDLs are listed before "User-Defined", in load order; one sets the
    /// language and the UDL's name, and is the checked item.
    #[gpui::test]
    async fn udl_items_set_their_language(cx: &mut TestAppContext) {
        let (_folder, path) = file("any.txt", "x\n");
        let (window, workspace, editor) = window_with(path, cx).await;
        let buffer = buffer_of(&editor, cx);
        let names = cx.update(|cx| udl_names(cx));
        assert_eq!(
            names,
            [
                "Markdown (preinstalled)",
                "Markdown (preinstalled dark mode)"
            ]
        );
        let state = crate::menus::MenuState {
            udls: names.clone(),
            ..Default::default()
        };
        let language = crate::menus::app_menus(&state, None)
            .into_iter()
            .find(|menu| menu.name.as_ref() == "Language")
            .expect("a Language menu");
        let labels: Vec<String> = language
            .items
            .iter()
            .rev()
            .take(3)
            .filter_map(|item| match item {
                gpui::MenuItem::Action { name, .. } => Some(name.to_string()),
                _ => None,
            })
            .collect();
        assert_eq!(
            labels,
            [
                "User-Defined",
                "Markdown (preinstalled dark mode)",
                "Markdown (preinstalled)"
            ]
        );
        let item = npp_core::menu::CommandId {
            name: "IDM_LANG_USER",
            value: lang_menu::IDM_LANG_USER + 2,
        };
        menu(item, window, &workspace, cx);
        let documents = documents(cx);
        assert_eq!(documents.language(buffer.entity_id()), Some(LangType::User));
        assert_eq!(
            documents.user_name(buffer.entity_id()).as_deref(),
            Some("Markdown (preinstalled dark mode)")
        );
        assert_eq!(documents.picked(buffer.entity_id()), Some(false));
        assert_eq!(
            lang_menu::checked(
                LangType::User,
                "Markdown (preinstalled dark mode)",
                &names.iter().map(String::as_str).collect::<Vec<_>>()
            ),
            Some(item.value)
        );
    }

    /// LANG-MENU-1, LANG-LOAD-1: a language picked from the menu stays through an edit, a save and
    /// a reload, and keeps colouring the document.
    #[gpui::test]
    async fn menu_pick_survives_save(cx: &mut TestAppContext) {
        let text = "SELECT a FROM t; -- note\n";
        let (_folder, path) = file("query.txt", text);
        let (window, workspace, editor) = window_with(path.clone(), cx).await;
        let buffer = buffer_of(&editor, cx);
        let documents = cx.update(|cx| cx.global::<Highlighter>().documents.clone());
        assert_eq!(documents.language(buffer.entity_id()), Some(LangType::Text));
        menu(command("IDM_LANG_SQL"), window, &workspace, cx);
        assert_eq!(documents.language(buffer.entity_id()), Some(LangType::Sql));
        assert_eq!(
            painted(&editor, cx),
            whole(LangType::Sql, text, 0..text.len())
        );
        buffer.update(cx, |buffer, cx| buffer.edit([(0..0, "-- top\n")], None, cx));
        let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
        project
            .update(cx, |project, cx| project.save_buffer(buffer.clone(), cx))
            .await
            .expect("saved");
        cx.run_until_parked();
        assert_eq!(
            documents.language(buffer.entity_id()),
            Some(LangType::Sql),
            "after save"
        );
        let saved = buffer.read_with(cx, |buffer, _| buffer.text());
        assert_eq!(std::fs::read_to_string(&path).expect("read"), saved);
        let reload = buffer.update(cx, |buffer, cx| buffer.reload(cx));
        cx.run_until_parked();
        drop(reload);
        assert_eq!(
            documents.language(buffer.entity_id()),
            Some(LangType::Sql),
            "after reload"
        );
        assert_eq!(
            painted(&editor, cx),
            whole(LangType::Sql, &saved, 0..saved.len())
        );
        assert!(!painted(&editor, cx).is_empty());
        // LANG-USER-1: the pick also survives a Save As to a name of another language.
        let folder = path.parent().expect("a folder").to_path_buf();
        save_as(&project, &buffer, &folder.join("query.cpp"), cx).await;
        assert_eq!(
            documents.language(buffer.entity_id()),
            Some(LangType::Sql),
            "after Save As"
        );
    }

    /// LANG-HEAD-1 at open: a file its path leaves plain text takes the language its raw first
    /// block names (`Buffer.cpp:2275-2279`, then `:1067-1068`), sniffed before decoding: a UTF-16
    /// file's `<?xml` is `3C 00 3F 00 ...` on disk, which no prefix matches upstream.
    #[gpui::test]
    async fn content_decides_a_plain_text_file(cx: &mut TestAppContext) {
        let (_folder, path) = file("first.txt", "x\n");
        let (_window, workspace, _editor) = window_with(path.clone(), cx).await;
        let documents = cx.update(|cx| cx.global::<Highlighter>().documents.clone());
        let folder = path.parent().expect("a folder").to_path_buf();
        let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
        let utf16: Vec<u8> = [0xFF, 0xFE]
            .into_iter()
            .chain(
                "<?xml version=\"1.0\"?>\n"
                    .encode_utf16()
                    .flat_map(u16::to_le_bytes),
            )
            .collect();
        let cases: [(&str, Vec<u8>, LangType); 6] = [
            (
                "data.txt",
                b"<?xml version=\"1.0\"?>\n<a/>\n".to_vec(),
                LangType::Xml,
            ),
            (
                "bom.txt",
                b"\xEF\xBB\xBF<?php echo 1;\n".to_vec(),
                LangType::Php,
            ),
            (
                "run",
                b"#!/usr/bin/env python3\nprint(1)\n".to_vec(),
                LangType::Python,
            ),
            ("wide.txt", utf16, LangType::Text),
            ("tool.py", b"<?php echo 1;\n".to_vec(), LangType::Python),
            ("plain.txt", b"just words\n".to_vec(), LangType::Text),
        ];
        for (name, bytes, lang) in cases {
            let path = folder.join(name);
            std::fs::write(&path, &bytes).expect("write");
            let buffer = project
                .update(cx, |project, cx| project.open_local_buffer(&path, cx))
                .await
                .expect("opened");
            cx.run_until_parked();
            assert_eq!(documents.language(buffer.entity_id()), Some(lang), "{name}");
        }
    }

    async fn save_as(
        project: &Entity<project::Project>,
        buffer: &Entity<Buffer>,
        path: &std::path::Path,
        cx: &mut TestAppContext,
    ) {
        // The panel returned the path: what is there now is approved (`Documents::approve`).
        if let Some(documents) = cx.update(|cx| crate::documents::global(cx)) {
            documents.approve(buffer.entity_id(), path);
        }
        let (worktree, relative) = project
            .update(cx, |project, cx| {
                project.find_or_create_worktree(path, true, cx)
            })
            .await
            .expect("a worktree for the path");
        let project_path = project::ProjectPath {
            worktree_id: worktree.read_with(cx, |worktree, _| worktree.id()),
            path: relative,
        };
        project
            .update(cx, |project, cx| {
                project.save_buffer_as(buffer.clone(), project_path, cx)
            })
            .await
            .expect("saved as");
        cx.run_until_parked();
    }

    /// LANG-USER-1 and `setFileName` (`Buffer.cpp:347-357`): a Save As decides the language
    /// again from the new name unless it was picked from the menu; a save refines Normal Text
    /// from the whole document (`:1712-1724`), picked or not.
    #[gpui::test]
    async fn save_as_redetects_unless_picked(cx: &mut TestAppContext) {
        let (_folder, path) = file("notes.txt", "SELECT 1;\n");
        let (window, workspace, editor) = window_with(path.clone(), cx).await;
        let buffer = buffer_of(&editor, cx);
        let documents = cx.update(|cx| cx.global::<Highlighter>().documents.clone());
        let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
        let folder = path.parent().expect("a folder").to_path_buf();
        save_as(&project, &buffer, &folder.join("script.py"), cx).await;
        assert_eq!(
            documents.language(buffer.entity_id()),
            Some(LangType::Python),
            "redetected"
        );
        menu(command("IDM_LANG_SQL"), window, &workspace, cx);
        save_as(&project, &buffer, &folder.join("query.rs"), cx).await;
        assert_eq!(
            documents.language(buffer.entity_id()),
            Some(LangType::Sql),
            "picked stays"
        );
        menu(command("IDM_LANG_TEXT"), window, &workspace, cx);
        buffer.update(cx, |buffer, cx| {
            let len = buffer.len();
            buffer.edit([(0..len, "<?php echo 1;\n")], None, cx)
        });
        project
            .update(cx, |project, cx| project.save_buffer(buffer.clone(), cx))
            .await
            .expect("saved");
        cx.run_until_parked();
        assert_eq!(
            documents.language(buffer.entity_id()),
            Some(LangType::Php),
            "save refines"
        );
    }

    /// ADR 0017: Zed's grammar follows Tessera's language. Zed detects again from a new path
    /// (`lsp_store.rs:5138`); Tessera puts its mapping back on `LanguageChanged`, so a SQL pick
    /// saved as `query.rs` keeps Plain Text, not Rust.
    #[gpui::test]
    async fn zed_grammar_follows_tessera_language(cx: &mut TestAppContext) {
        let (_folder, path) = file("notes.txt", "SELECT 1;\n");
        let (window, workspace, editor) = window_with(path.clone(), cx).await;
        let buffer = buffer_of(&editor, cx);
        let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
        project.read_with(cx, |project, _| {
            project.languages().add(language::rust_lang())
        });
        let zed = |cx: &mut TestAppContext| {
            buffer.read_with(cx, |buffer, _| {
                buffer.language().map(|l| l.name().to_string())
            })
        };
        menu(command("IDM_LANG_SQL"), window, &workspace, cx);
        let folder = path.parent().expect("a folder").to_path_buf();
        save_as(&project, &buffer, &folder.join("query.rs"), cx).await;
        assert_eq!(
            zed(cx).as_deref(),
            Some("Plain Text"),
            "SQL keeps Plain Text"
        );
        menu(command("IDM_LANG_RUST"), window, &workspace, cx);
        assert_eq!(zed(cx).as_deref(), Some("Rust"), "a Rust pick maps to Rust");
    }

    /// STYLE-PAINT-3, bounded as Scintilla's `SC_IDLESTYLING_ALL` (`ScintillaEditView.cpp:396`,
    /// `Editor.cxx:5428-5450`): a scroll to the end of a long file styles at most
    /// [`STYLE_BUDGET`] bytes before it returns; the rest is styled in later turns, and the
    /// window ends up painted as a whole lex paints it.
    #[gpui::test]
    async fn far_scroll_styles_in_bounded_steps(cx: &mut TestAppContext) {
        let line = "int main() { return 0; } /* a comment */ // note\n";
        let text = line.repeat(STYLE_BUDGET * 7 / 2 / line.len());
        let (_folder, path) = file("long.cpp", &text);
        let (window, _workspace, editor) = window_with(path, cx).await;
        let buffer = buffer_of(&editor, cx).entity_id();
        let styled = |cx: &mut TestAppContext| {
            cx.update(|cx| {
                cx.global::<Highlighter>().mirrors[&buffer]
                    .lexed
                    .end_styled()
            })
        };
        let rows = editor.update(cx, |editor, cx| {
            editor.display_snapshot(cx).max_point().row().0
        });
        let before = styled(cx);
        window
            .update(cx, |_, window, cx| {
                editor.update(cx, |editor, cx| {
                    editor.set_scroll_position(gpui::point(0., f64::from(rows - 30)), window, cx)
                })
            })
            .expect("window");
        let after = styled(cx);
        // The bound is in lines, as Scintilla's (`Document.cxx:601-612`): the styled end is the
        // start of the line holding `before + STYLE_BUDGET`, or of the next one.
        let line_end = (before + STYLE_BUDGET).div_ceil(line.len()) * line.len();
        assert!(after % line.len() == 0, "a line start: {after}");
        assert!(
            after <= line_end,
            "one turn styled {} bytes",
            after - before
        );
        cx.run_until_parked();
        let runs = painted(&editor, cx);
        let (start, end) = (runs[0].0.start, runs.last().expect("a run").0.end);
        assert!(
            end > text.len() - 10 * line.len(),
            "the end is painted: {end}"
        );
        assert_eq!(runs, whole(LangType::Cpp, &text, start..end));
    }

    /// `setFileName` with the same path only updates the timestamp (`Buffer.cpp:283-288`): a
    /// file touched outside Tessera keeps the language its content gave it.
    #[gpui::test]
    async fn touch_keeps_the_sniffed_language(cx: &mut TestAppContext) {
        let (_folder, path) = file("page.txt", "<?xml?><a/>\n");
        let (_window, _workspace, editor) = window_with(path.clone(), cx).await;
        let buffer = buffer_of(&editor, cx);
        let documents = cx.update(|cx| cx.global::<Highlighter>().documents.clone());
        assert_eq!(documents.language(buffer.entity_id()), Some(LangType::Xml));
        let handles = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let _count = cx.update(|cx| {
            let handles = handles.clone();
            cx.subscribe(&buffer, move |_, event: &language::BufferEvent, _| {
                if matches!(event, language::BufferEvent::FileHandleChanged) {
                    handles.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                }
            })
        });
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(120);
        std::fs::File::options()
            .write(true)
            .open(&path)
            .and_then(|file| file.set_modified(later))
            .expect("touch");
        for _ in 0..400 {
            cx.run_until_parked();
            if handles.load(std::sync::atomic::Ordering::SeqCst) > 0 {
                break;
            }
            cx.background_executor
                .timer(std::time::Duration::from_millis(5))
                .await;
        }
        assert!(
            handles.load(std::sync::atomic::Ordering::SeqCst) > 0,
            "Zed saw the touch"
        );
        assert_eq!(
            documents.language(buffer.entity_id()),
            Some(LangType::Xml),
            "still XML"
        );
    }

    /// ADR 0017 at open: a language Tessera takes from the content reaches Zed's grammar too.
    /// Zed reads only the first physical line and, finding nothing, emits `LanguageDetected`
    /// rather than `LanguageChanged` (`lsp_store.rs:5700`), so the open itself maps it.
    #[gpui::test]
    async fn sniffed_language_reaches_zed_at_open(cx: &mut TestAppContext) {
        let (_folder, first) = file("first.txt", "x\n");
        let (_window, workspace, _editor) = window_with(first.clone(), cx).await;
        let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
        let python = std::sync::Arc::new(language::Language::new(
            language::LanguageConfig {
                name: "Python".into(),
                matcher: std::sync::Arc::new(language::LanguageMatcher {
                    path_suffixes: vec!["py".into()],
                    ..Default::default()
                }),
                ..Default::default()
            },
            None,
        ));
        project.read_with(cx, |project, _| project.languages().add(python));
        let run = first.parent().expect("a folder").join("run");
        std::fs::write(&run, "\n#!/usr/bin/env python3\nif True:\n    pass\n").expect("write");
        let buffer = project
            .update(cx, |project, cx| project.open_local_buffer(&run, cx))
            .await
            .expect("opened");
        cx.run_until_parked();
        let documents = cx.update(|cx| cx.global::<Highlighter>().documents.clone());
        assert_eq!(
            documents.language(buffer.entity_id()),
            Some(LangType::Python)
        );
        assert_eq!(
            buffer.read_with(cx, |buffer, _| buffer
                .language()
                .map(|l| l.name().to_string())),
            Some("Python".to_string()),
            "Zed's grammar follows"
        );
    }

    /// STYLE-PAINT-3 on one line longer than the budget: styled whole in one turn, as Scintilla
    /// does. Its bound is a line start, and `LineFromPositionAfter` always moves at least one line
    /// on (`Document.cxx:601-612`); styling part of a line would lex it again from its start on
    /// each step (`EnsureStyledTo`, `:2656`).
    #[gpui::test]
    async fn long_line_is_styled_whole(cx: &mut TestAppContext) {
        let text = format!("{}\n", "int x; /* note */ ".repeat(STYLE_BUDGET * 3 / 18));
        let (_folder, path) = file("one-line.cpp", &text);
        let (_window, _workspace, editor) = window_with(path, cx).await;
        let buffer = buffer_of(&editor, cx).entity_id();
        let styled = cx.update(|cx| {
            cx.global::<Highlighter>().mirrors[&buffer]
                .lexed
                .end_styled()
        });
        assert!(text.len() > 2 * STYLE_BUDGET);
        assert_eq!(styled, text.len(), "the whole line, in the first paint");
        let runs = painted(&editor, cx);
        let end = runs.last().expect("a run").0.end;
        assert_eq!(runs, whole(LangType::Cpp, &text, 0..end));
    }

    /// STYLE-GLOBAL-4 and the plan's themes: new styles reach Zed's theme (Default Style's
    /// colours, the line-number margin, the caret line, the selection) and the buffer font
    /// (STYLE-FONT-1/2), and every editor is painted again with them, past the paint guard.
    #[gpui::test]
    async fn global_styles_reach_theme(cx: &mut TestAppContext) {
        use npp_core::formats::stylers::Colour;
        let text = "int main() { return 0; }\n";
        let (_folder, path) = file("styled.cpp", text);
        let (_window, _workspace, editor) = window_with(path, cx).await;
        let mut defaults = Defaults::shipped();
        let set = |defaults: &mut Defaults,
                   name: &str,
                   edit: &dyn Fn(&mut npp_core::formats::stylers::Style)| {
            let style = defaults
                .light
                .widgets
                .iter_mut()
                .find(|style| style.name == name)
                .expect("a widget");
            edit(style);
        };
        assert_eq!(
            defaults
                .light
                .widget("Default Style")
                .expect("default")
                .font_size,
            11
        );
        set(&mut defaults, "Default Style", &|s| {
            s.fg = Colour::from_attribute("000000");
            s.bg = Colour::from_attribute("123456");
            s.font_size = 15;
            s.font_style = 7;
        });
        set(&mut defaults, "Line number margin", &|s| {
            s.fg = Colour::from_attribute("654321")
        });
        set(&mut defaults, "Current line background colour", &|s| {
            s.bg = Colour::from_attribute("ABCDEF")
        });
        let cpp = defaults
            .light
            .lexers
            .iter_mut()
            .find(|lexer| lexer.name == "cpp")
            .expect("cpp");
        let word = cpp
            .styles
            .iter_mut()
            .find(|style| style.name == "INSTRUCTION WORD")
            .expect("instre1");
        word.fg = Colour::from_attribute("0000AB");
        word.font_style = 0;
        word.font_name = Some("Helvetica".to_owned());
        let number = cpp
            .styles
            .iter_mut()
            .find(|style| style.name == "NUMBER")
            .expect("the number style");
        number.fg = Colour::from_attribute("000000");
        number.bg = Colour::from_attribute("123456");
        number.font_style = -1;
        let initial_family = cx.update(|cx| {
            *theme::SystemAppearance::global_mut(cx) =
                theme::SystemAppearance(theme::Appearance::Light);
            theme_settings::reload_theme(cx);
            let font = <theme_settings::ThemeSettings as settings::Settings>::get_global(cx);
            let family = font.buffer_font.family.clone();
            let size = font.buffer_font_size_settings();
            let mut upstream_typography = Defaults::shipped();
            set(&mut upstream_typography, "Default Style", &|s| {
                s.font_name = Some("Courier New".to_owned());
            });
            set_styles(upstream_typography.clone(), cx);
            let font = <theme_settings::ThemeSettings as settings::Settings>::get_global(cx);
            let system_fonts = cx.text_system().all_font_names();
            let courier = if system_fonts.iter().any(|name| name == "Courier New") {
                "Courier New"
            } else {
                "Menlo"
            };
            assert_eq!(font.buffer_font.family.as_str(), courier);
            assert_eq!(font.buffer_font_size_settings(), size);
            set(&mut upstream_typography, "Default Style", &|s| {
                s.font_size = 10
            });
            set_styles(upstream_typography, cx);
            let font = <theme_settings::ThemeSettings as settings::Settings>::get_global(cx);
            assert_eq!(font.buffer_font_size_settings(), px(13.));
            set_styles(Defaults::shipped(), cx);
            crate::preferences::set_zoom_steps(2, cx);
            set_styles(defaults, cx);
            family
        });
        cx.run_until_parked();
        let hsla = |rgb: u32| -> gpui::Hsla { gpui::rgb(rgb).into() };
        cx.update(|cx| {
            let theme = theme::ActiveTheme::theme(cx);
            assert_eq!(theme.colors().editor_background, hsla(0x123456));
            assert_eq!(theme.colors().editor_line_number, hsla(0x654321));
            assert_eq!(theme.colors().editor_active_line_background, hsla(0xABCDEF));
            assert_eq!(
                theme.syntax().highlight_id("keyword"),
                None,
                "no syntax colours"
            );
            let font = <theme_settings::ThemeSettings as settings::Settings>::get_global(cx);
            assert_eq!(
                font.buffer_font.family, initial_family,
                "size and traits leave the stock Zed family in place"
            );
            assert_eq!(font.buffer_font_size_settings(), px(20.), "15 pt is 20 px");
            assert_eq!(
                font.buffer_font_size(cx),
                px(22.),
                "retain the two-pixel zoom"
            );
            assert_eq!(font.buffer_font.weight, FontWeight::BOLD);
        });
        assert!(
            painted(&editor, cx).contains(&(13..19, 5)),
            "return is an instruction word"
        );
        // The number paints as the space before it does, so the two share one merged run.
        let number_at = text.find('0').expect("the number");
        let number_key = painted(&editor, cx)
            .into_iter()
            .find(|(range, _)| range.contains(&number_at))
            .map(|(_, style)| usize::from(style))
            .expect("an inherited underline makes the run visible");
        let keyword_style = editor.update(cx, |editor, cx| {
            assert_eq!(editor.style(cx).text.font_style, FontStyle::Italic);
            let editor_style = editor.style(cx).clone();
            let display = editor.display_snapshot(cx);
            let face = display
                .highlighted_chunks(
                    DisplayRow(0)..DisplayRow(1),
                    language::LanguageAwareStyling {
                        tree_sitter: false,
                        diagnostics: false,
                    },
                    &editor_style,
                )
                .find(|chunk| chunk.text.starts_with("return"))
                .expect("the keyword's visible text")
                .font
                .and_then(|font| font.family);
            let installed = cx.text_system().all_font_names();
            let expected = if installed.iter().any(|name| name == "Helvetica") {
                "Helvetica"
            } else {
                "Menlo"
            };
            assert_eq!(face.as_deref(), Some(expected));
            let number = editor
                .text_highlights(HighlightKey::ConsoleAnsiHighlight(number_key), cx)
                .expect("the number's run is painted")
                .0;
            assert_eq!(number.color, None);
            assert!(number.underline.is_some());
            editor
                .text_highlights(HighlightKey::ConsoleAnsiHighlight(5), cx)
                .expect("the keyword is styled")
                .0
        });
        assert_eq!(
            keyword_style.color,
            Some(hsla(0x0000AB)),
            "the new keyword colour is painted"
        );
        assert_eq!(keyword_style.font_weight, Some(FontWeight::NORMAL));
        assert_eq!(keyword_style.font_style, Some(FontStyle::Normal));
        assert_eq!(keyword_style.underline, None);
    }

    #[test]
    fn rtl_document_direction_uses_native_row_geometry() {
        let dispatcher = gpui::TestDispatcher::new(0);
        let text_system = Arc::new(gpui_apple::AppleTextSystem::new());
        let mut cx = TestAppContext::build_with_text_system(
            dispatcher,
            Some("rtl_document_direction_uses_native_row_geometry"),
            text_system,
        );
        cx.foreground_executor()
            .clone()
            .block_test(check_rtl_document_direction(&mut cx));
    }

    async fn check_rtl_document_direction(cx: &mut TestAppContext) {
        use editor::display_map::ToDisplayPoint as _;
        use gpui::TextDirection;

        let text = "abc אבג\t42";
        let source = format!("\u{FEFF}{text}\n");
        let (_folder, path) = file("direction.txt", &source);
        let (window, workspace, editor) = window_with(path.clone(), cx).await;
        let action = |name| crate::menus::NppCommand {
            id: npp_core::menu::commands()
                .into_iter()
                .find(|(_, _, id)| id.name == name)
                .expect("a Notepad++ command")
                .2,
        };
        cx.dispatch_action(window.into(), action("IDM_VIEW_CLONE_TO_ANOTHER_VIEW"));
        cx.run_until_parked();
        cx.dispatch_action(window.into(), action("IDM_EDIT_RTL"));
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, cx| {
            let editors = workspace.items_of_type::<Editor>(cx).collect::<Vec<_>>();
            assert_eq!(editors.len(), 2, "both panes show the document");
            assert!(
                editors.iter().all(|editor| {
                    editor.read(cx).text_direction(cx) == Some(TextDirection::RightToLeft)
                }),
                "both clones use the same base direction"
            );
        });
        window
            .update(cx, |_, window, cx| {
                editor.update(cx, |editor, cx| {
                    let details = editor.text_layout_details(window, cx);
                    let map = editor.display_snapshot(cx);
                    let caret = |offset| {
                        let point = MultiBufferOffset(offset).to_display_point(&map);
                        (point, map.x_for_display_point(point, &details))
                    };
                    assert!(caret(1).1 < caret(2).1, "the Latin run stays left-to-right");
                    let (between, x) = caret("abc א".len());
                    assert!(x > caret("abc אב".len()).1, "the Hebrew run is reordered");
                    assert_eq!(
                        map.display_column_for_x(between.row(), x, &details),
                        between.column(),
                        "the caret hit resolves to its original display column"
                    );
                })
            })
            .expect("document window");
        cx.dispatch_action(window.into(), action("IDM_EDIT_LTR"));
        cx.run_until_parked();
        editor.read_with(cx, |editor, cx| {
            assert_eq!(editor.text_direction(cx), Some(TextDirection::LeftToRight));
            assert_eq!(editor.text(cx), format!("{text}\n"));
        });
        assert_eq!(
            std::fs::read(&path).expect("read fixture"),
            source.as_bytes()
        );
    }

    #[test]
    fn a_lexer_point_size_changes_its_caret_span() {
        let dispatcher = gpui::TestDispatcher::new(0);
        let text_system = Arc::new(gpui_apple::AppleTextSystem::new());
        let mut cx = TestAppContext::build_with_text_system(
            dispatcher,
            Some("a_lexer_point_size_changes_its_caret_span"),
            text_system,
        );
        cx.foreground_executor()
            .clone()
            .block_test(check_lexer_point_size_caret_span(&mut cx));
    }

    async fn check_lexer_point_size_caret_span(cx: &mut TestAppContext) {
        use editor::display_map::ToDisplayPoint as _;

        let latin = "return\tcafé;";
        let rtl = format!("return \"{}\"\tcafé;", "لا".repeat(16));
        let control = "return \u{1}\tcafé;";
        let source = format!("return café;\n{latin}\n    x\n{rtl}\n{control}\n");
        let tab_offsets = [latin, rtl.as_str(), control].map(|row| {
            source.find(row).expect("fixture row") + row.find('\t').expect("fixture tab")
        });
        let (_folder, path) = file("metrics.cpp", &source);
        let (window, _workspace, editor) = window_with(path, cx).await;
        cx.update(|cx| {
            cx.update_global::<settings::SettingsStore, _>(|store, cx| {
                store.update_user_settings(cx, |settings| {
                    settings.project.all_languages.defaults.tab_size =
                        Some(4.try_into().expect("four-space tab size"));
                });
            });
        });
        cx.run_until_parked();
        let widths = |cx: &mut TestAppContext| {
            window
                .update(cx, |_, window, cx| {
                    editor.update(cx, |editor, cx| {
                        let details = editor.text_layout_details(window, cx);
                        let row = editor
                            .display_snapshot(cx)
                            .layout_row(DisplayRow(0), &details);
                        let keyword = row.x_for_index("return".len());
                        (keyword, row.width - keyword)
                    })
                })
                .expect("editor window")
        };
        let (keyword, suffix) = widths(cx);
        let mut defaults = Defaults::shipped();
        for styles in [&mut defaults.light, &mut defaults.dark] {
            let word = styles
                .lexers
                .iter_mut()
                .find(|lexer| lexer.name == "cpp")
                .expect("C++ lexer")
                .styles
                .iter_mut()
                .find(|style| style.name == "INSTRUCTION WORD")
                .expect("C++ keyword style");
            word.font_size = 22;
        }
        cx.update(|cx| set_styles(defaults.clone(), cx));
        cx.run_until_parked();
        let (larger_keyword, same_suffix) = widths(cx);
        assert!(
            larger_keyword > keyword * 1.5,
            "the caret after the larger keyword should move from {keyword:?}, got {larger_keyword:?}"
        );
        assert!(
            (same_suffix - suffix).abs() < px(0.1),
            "the suffix keeps its size"
        );

        window
            .update(cx, |_, window, cx| {
                editor.update(cx, |editor, cx| {
                    let details = editor.text_layout_details(window, cx);
                    let map = editor.display_snapshot(cx);
                    let grid = map.layout_row(DisplayRow(2), &details).x_for_index(4);
                    for offset in tab_offsets {
                        let tab_start = MultiBufferOffset(offset).to_display_point(&map);
                        let tab_end = MultiBufferOffset(offset + 1).to_display_point(&map);
                        let left = map.x_for_display_point(tab_start, &details);
                        let right = map.x_for_display_point(tab_end, &details);
                        let next_stop = grid * (((left + px(2.)) / grid).floor() + 1.);
                        assert!(
                            (right - next_stop).abs() < px(0.1),
                            "the tab at offset {offset} ends at {next_stop:?}, got {right:?}"
                        );
                        assert_eq!(
                            map.display_column_for_x(
                                tab_start.row(),
                                left + (right - left) * 0.25,
                                &details
                            ),
                            tab_start.column()
                        );
                        assert_eq!(
                            map.display_column_for_x(
                                tab_start.row(),
                                left + (right - left) * 0.75,
                                &details
                            ),
                            tab_end.column()
                        );
                    }
                });
            })
            .expect("editor window");

        cx.update(|cx| {
            set_styles(Defaults::shipped(), cx);
            cx.update_global::<settings::SettingsStore, _>(|store, cx| {
                store.update_user_settings(cx, |settings| {
                    let defaults = &mut settings.project.all_languages.defaults;
                    defaults.preferred_line_length = Some(15);
                    defaults.soft_wrap = Some(language::language_settings::SoftWrap::Bounded);
                });
            });
        });
        cx.run_until_parked();
        let last_row = |cx: &mut TestAppContext| {
            editor.update(cx, |editor, cx| {
                editor.display_snapshot(cx).max_point().row()
            })
        };
        let original_row = last_row(cx);
        cx.update(|cx| set_styles(defaults, cx));
        cx.run_until_parked();
        assert!(
            last_row(cx) > original_row,
            "a wider keyword should add a wrap without a text edit"
        );
        cx.update(|cx| set_styles(Defaults::shipped(), cx));
        cx.run_until_parked();
        assert_eq!(
            last_row(cx),
            original_row,
            "resetting the size restores wrapping"
        );
    }

    /// The checked items of the menu bar, by label.
    fn checked_items(cx: &mut TestAppContext) -> Vec<String> {
        fn walk(items: &[gpui::OwnedMenuItem], out: &mut Vec<String>) {
            for item in items {
                match item {
                    gpui::OwnedMenuItem::Action {
                        name,
                        checked: true,
                        ..
                    } => out.push(name.clone()),
                    gpui::OwnedMenuItem::Submenu(menu) => walk(&menu.items, out),
                    _ => {}
                }
            }
        }
        // The Language menu's: the Window menu checks the active document too.
        let mut out = Vec::new();
        for menu in cx.update(|cx| cx.get_menus()).unwrap_or_default() {
            if menu.name.as_ref() == "Language" {
                walk(&menu.items, &mut out);
            }
        }
        out
    }

    /// LANG-MENU-3 and LANG-MENU-4: the status bar names the active document's language
    /// (`setLangStatus`, `Notepad_plus.cpp:3255`) and the Language menu checks its item
    /// (`checkLangsMenu`, `:2978-3009`); both follow a menu pick.
    #[gpui::test]
    async fn status_and_check_follow_the_language(cx: &mut TestAppContext) {
        let (_folder, path) = file("tool.py", "print(1)\n");
        let (window, workspace, _editor) = window_with(path, cx).await;
        let status = |cx: &mut TestAppContext| {
            workspace.read_with(cx, |workspace, cx| {
                workspace
                    .status_bar()
                    .read(cx)
                    .item_of_type::<LanguageStatus>()
                    .expect("Tessera's language item")
                    .read(cx)
                    .label(cx)
            })
        };
        assert_eq!(status(cx), lang_menu::status_text(LangType::Python, ""));
        assert_eq!(checked_items(cx), ["Python"]);
        menu(command("IDM_LANG_SQL"), window, &workspace, cx);
        assert_eq!(status(cx), lang_menu::status_text(LangType::Sql, ""));
        assert_eq!(checked_items(cx), ["SQL"]);
    }

    /// ADR 0017: Zed's grammars keep structure and add no colour, since no theme has a syntax
    /// table; Lexilla's runs are the only colours (this replaces the test that a Rust keyword
    /// takes the theme's colour).
    #[gpui::test]
    async fn grammars_add_no_colour(cx: &mut TestAppContext) {
        let (_folder, path) = file("main.rs", "fn main() {}\n");
        let (_window, _workspace, editor) = window_with(path, cx).await;
        cx.update(|cx| {
            use theme::ActiveTheme as _;
            let registry = theme::ThemeRegistry::global(cx);
            let names = registry.list_names();
            assert!(!names.is_empty());
            for name in names {
                let theme = registry.get(&name).expect("listed");
                assert_eq!(theme.syntax().highlight_id("keyword"), None, "{name}");
            }
            assert_eq!(
                cx.theme().syntax().highlight_id("keyword"),
                None,
                "the active theme"
            );
        });
        editor.update(cx, |editor, cx| {
            assert_eq!(
                editor.style(cx).syntax.highlight_id("keyword"),
                None,
                "the editor"
            );
        });
    }

    /// STYLE-APPEAR-1: following the system's mode (`enableWindowsMode`), the light appearance
    /// paints `stylers.model.xml`, the dark one `DarkModeDefault.xml`, and a change of
    /// appearance repaints every editor.
    #[gpui::test]
    async fn colours_follow_appearance(cx: &mut TestAppContext) {
        let text = "int x; // one\n";
        let (_folder, path) = file("look.txt", text);
        let (_window, _workspace, editor) = window_with(path, cx).await;
        let buffer = buffer_of(&editor, cx);
        follow_system(cx);
        let appear = |appearance: theme::Appearance, cx: &mut TestAppContext| {
            cx.update(|cx| {
                *theme::SystemAppearance::global_mut(cx) = theme::SystemAppearance(appearance);
                theme_settings::reload_theme(cx);
            });
            cx.run_until_parked();
        };
        let styles = |editor: &Entity<Editor>, cx: &mut TestAppContext| {
            editor.update(cx, |editor, cx| {
                (0..=255u8)
                    .filter_map(|style| {
                        let key = HighlightKey::ConsoleAnsiHighlight(usize::from(style));
                        Some((style, editor.text_highlights(key, cx)?.0))
                    })
                    .collect::<Vec<_>>()
            })
        };
        let expected = |stylers: &Stylers| {
            let defaults = Defaults::shipped();
            let mut lexed = Lexed::new(
                LangType::Cpp,
                text.as_bytes(),
                &defaults.langs,
                stylers,
                None,
                Params::default(),
            )
            .expect("lexer");
            let mut ids: Vec<u8> = lexed
                .runs(0..text.len())
                .expect("runs")
                .into_iter()
                .map(|(_, style)| style)
                .collect();
            ids.sort();
            ids.dedup();
            let default_style = lexed.view.style(STYLE_DEFAULT);
            let ctx = StyleContext {
                default_foreground: Some(default_style.fg),
                default_bold: default_style.bold,
                default_face_weight: FontWeight::NORMAL,
                default_italic: default_style.italic,
                default_face_italic: false,
                face_weight: None,
                face_italic: None,
            };
            ids.into_iter()
                .map(|style| (style, highlight_style(lexed.highlight(style), ctx)))
                .collect::<Vec<_>>()
        };
        let defaults = Defaults::shipped();
        appear(theme::Appearance::Light, cx);
        set(&buffer, LangType::Cpp, cx);
        assert_eq!(styles(&editor, cx), expected(&defaults.light), "light");
        appear(theme::Appearance::Dark, cx);
        assert_eq!(styles(&editor, cx), expected(&defaults.dark), "dark");
        appear(theme::Appearance::Light, cx);
        assert_eq!(
            styles(&editor, cx),
            expected(&defaults.light),
            "light again"
        );
    }

    /// STYLE-PAINT-3 with soft wrap: scrolled into the middle of one physical line that wraps over
    /// many screens, the rows shown are still painted.
    #[gpui::test]
    async fn wrapped_line_keeps_its_colours(cx: &mut TestAppContext) {
        let text = format!("{}\n", "int x; /* note */ ".repeat(20_000));
        let (_folder, path) = file("wide.cpp", &text);
        let (window, _workspace, editor) = window_with(path, cx).await;
        editor.update(cx, |editor, cx| {
            editor.set_soft_wrap_mode(language::language_settings::SoftWrap::EditorWidth, cx)
        });
        cx.run_until_parked();
        let rows = editor.update(cx, |editor, cx| {
            editor.display_snapshot(cx).max_point().row().0
        });
        assert!(rows > 1_000, "the line wraps over many rows: {rows}");
        window
            .update(cx, |_, window, cx| {
                editor.update(cx, |editor, cx| {
                    editor.set_scroll_position(gpui::point(0., f64::from(rows / 2)), window, cx)
                })
            })
            .expect("window");
        cx.run_until_parked();
        let runs = painted(&editor, cx);
        assert!(!runs.is_empty(), "the wrapped rows shown are coloured");
        let (start, end) = (runs[0].0.start, runs.last().expect("a run").0.end);
        assert!(
            start > text.len() / 4 && end < text.len() * 3 / 4,
            "{start}..{end}"
        );
        assert_eq!(runs, whole(LangType::Cpp, &text, start..end));
    }

    /// Ticket 05: a display row shows the buffer rows of the text between its fold placeholders,
    /// a middle row left visible by two folds included, and not a last row a fold hides through
    /// the end of the document.
    #[gpui::test]
    async fn shown_rows_are_the_rows_between_fold_placeholders(cx: &mut TestAppContext) {
        let text = (0..11)
            .map(|row| format!("row{row} text here"))
            .collect::<Vec<_>>();
        let text = text.join("\n");
        let (_folder, path) = file("rows.txt", &text);
        let (window, _workspace, editor) = window_with(path, cx).await;
        let last = text::Point::new(10, "row10 text here".len() as u32);
        let shown = window
            .update(cx, |_, window, cx| {
                editor.update(cx, |editor, cx| {
                    editor.fold_ranges(
                        vec![
                            text::Point::new(0, 2)..text::Point::new(3, 2),
                            text::Point::new(3, 5)..text::Point::new(6, 2),
                            text::Point::new(8, 4)..last,
                        ],
                        false,
                        window,
                        cx,
                    );
                    let display = editor.display_snapshot(cx);
                    assert_eq!(display.max_point().row().0, 2, "three display rows");
                    (shown_rows(&display, 0, 0), shown_rows(&display, 2, 0))
                })
            })
            .expect("window");
        assert_eq!(
            shown.0,
            vec![0..=0, 3..=3, 6..=6],
            "row 3 shows between two folds"
        );
        assert_eq!(shown.1, vec![8..=8], "row 10 is hidden through the end");
    }

    /// STYLE-PAINT-3 with folds: folding rows below the top brings later rows into view without a
    /// scroll, and they are painted.
    #[gpui::test]
    async fn folding_paints_the_rows_it_brings_up(cx: &mut TestAppContext) {
        let line = "int main() { return 0; } // note\n";
        let text = line.repeat(5_000);
        let (_folder, path) = file("folds.cpp", &text);
        let (window, _workspace, editor) = window_with(path, cx).await;
        assert!(painted(&editor, cx).last().expect("a run").0.end < 1_000 * line.len());
        window
            .update(cx, |_, window, cx| {
                editor.update(cx, |editor, cx| {
                    editor.fold_ranges(
                        vec![text::Point::new(5, 0)..text::Point::new(1_000, 0)],
                        false,
                        window,
                        cx,
                    )
                })
            })
            .expect("window");
        cx.run_until_parked();
        let runs = painted(&editor, cx);
        let below = 1_010 * line.len();
        assert!(
            runs.iter().any(|(range, _)| range.start > below),
            "rows after the fold are painted"
        );
    }

    /// Two panes over one buffer are both coloured, and an edit in one repaints the other.
    #[gpui::test]
    async fn split_panes_both_coloured(cx: &mut TestAppContext) {
        let (_folder, path) = file("split.txt", "int x; // one\n");
        let (window, workspace, editor) = window_with(path, cx).await;
        let buffer = buffer_of(&editor, cx);
        cx.dispatch_action(window.into(), workspace::pane::SplitRight::default());
        cx.run_until_parked();
        let split = workspace
            .read_with(cx, |workspace, cx| workspace.active_item_as::<Editor>(cx))
            .expect("an editor");
        assert_ne!(split, editor, "the split is a new editor");
        set(&buffer, LangType::Cpp, cx);
        let expected = whole(LangType::Cpp, "int x; // one\n", 0..14);
        assert!(!expected.is_empty());
        assert_eq!(painted(&editor, cx), expected);
        assert_eq!(painted(&split, cx), expected);
        window
            .update(cx, |_, window, cx| {
                split.update(cx, |editor, cx| editor.insert("/* c */ ", window, cx))
            })
            .expect("window");
        cx.run_until_parked();
        let text = buffer.read_with(cx, |buffer, _| buffer.text());
        let expected = whole(LangType::Cpp, &text, 0..text.len());
        assert_eq!(painted(&editor, cx), expected, "the other pane follows");
        assert_eq!(painted(&split, cx), expected);
    }

    /// STYLE-OVR-1: `config.xml`'s `globalOverride` `fg` lays the *Global override* widget's
    /// foreground (`FFFF80` in the shipped styles) over a C keyword's, once the preferences
    /// apply; turning it off gives the keyword its own back.
    #[gpui::test]
    async fn the_global_override_restyles_open_documents(cx: &mut TestAppContext) {
        let (_folder, path) = file("a.c", "int x;\n");
        let (_, _, editor) = window_with(path, cx).await;
        cx.run_until_parked();
        let buffer = buffer_of(&editor, cx);
        let keyword = |cx: &mut TestAppContext| {
            cx.update(|cx| {
                with_mirror(&buffer, [5], cx, |_, [style]| style.color).expect("a current mirror")
            })
        };
        let global: Option<gpui::Hsla> = Some(gpui::rgb(0xFFFF80).into());
        let own = keyword(cx);
        assert_ne!(own, global);
        let set = |raw: &str, cx: &mut TestAppContext| {
            cx.update(|cx| {
                let preferences = cx.global_mut::<crate::preferences::Preferences>();
                assert!(preferences.change("globalOverride", Some("fg"), raw));
                crate::preferences::apply(cx);
            });
            cx.run_until_parked();
        };
        set("yes", cx);
        assert_eq!(keyword(cx), global);
        set("no", cx);
        assert_eq!(keyword(cx), own);
    }

    /// LEX-SQL-1: with `MISC`'s `backSlashIsEscapeCharacterForSql` on (the default) `\'` stays
    /// inside an SQL string; off, it ends the string, and the open documents restyle at once
    /// (`setSqlLexer`, `ScintillaEditView.h:775-779`; `NPPM_INTERNAL_SQLBACKSLASHESCAPE`,
    /// `NppBigSwitch.cpp:4464-4500`).
    #[gpui::test]
    async fn the_sql_backslash_option_restyles_open_documents(cx: &mut TestAppContext) {
        use npp_core::brace::Styled as _;
        let (_folder, path) = file("a.sql", "select 'a\\'b' from t;\n");
        let (_, _, editor) = window_with(path, cx).await;
        cx.run_until_parked();
        let buffer = buffer_of(&editor, cx);
        // The `b` after the escaped quote.
        let style_of_b = |cx: &mut TestAppContext| {
            cx.update(|cx| {
                with_mirror(&buffer, [], cx, |lexed, []| lexed.style(11)).expect("a current mirror")
            })
        };
        let string = style_of_b(cx);
        let opening = cx.update(|cx| {
            with_mirror(&buffer, [], cx, |lexed, []| lexed.style(8)).expect("a current mirror")
        });
        assert_eq!(string, opening, "inside the string");
        cx.update(|cx| {
            let preferences = cx.global_mut::<crate::preferences::Preferences>();
            assert!(preferences.change("MISC", Some("backSlashIsEscapeCharacterForSql"), "no"));
            crate::preferences::apply(cx);
        });
        cx.run_until_parked();
        assert_ne!(style_of_b(cx), opening, "past the string's end");
    }

    /// Adjacent style runs with identical paint attributes merge into one `Run` before becoming
    /// `Run` objects.
    #[test]
    fn adjacent_same_paint_styles_merge_before_runs() {
        let mut defaults = Defaults::shipped();
        {
            let cpp = defaults
                .light
                .lexers
                .iter_mut()
                .find(|lexer| lexer.name == "cpp")
                .expect("C++ lexer");
            for name in ["NUMBER", "OPERATOR"] {
                let style = cpp
                    .styles
                    .iter_mut()
                    .find(|style| style.name == name)
                    .expect(name);
                style.fg = npp_core::formats::stylers::Colour::from_attribute("112233");
                style.bg = npp_core::formats::stylers::Colour::NOT_SET;
                style.colour_style = npp_core::formats::stylers::COLORSTYLE_ALL;
                style.font_style = 0;
                style.font_name = None;
                style.font_size = npp_core::formats::stylers::STYLE_NOT_USED;
            }
        }
        let mut lexed = Lexed::new(
            LangType::Cpp,
            b"1+2+3+",
            &defaults.langs,
            &defaults.light,
            None,
            Params::default(),
        )
        .expect("lexer");
        lexed.style_bounded(6).expect("styled");
        let runs = lexed
            .paint_runs(0..6, FontWeight::NORMAL, false)
            .expect("paint_runs");
        assert_eq!(
            runs.len(),
            1,
            "NUMBER and OPERATOR with identical paint merge into 1 run: {:?}",
            runs.iter().map(|r| (&r.range, r.style)).collect::<Vec<_>>()
        );
        assert_eq!(runs[0].range, 0..6);
    }

    /// STYLE-PAINT-3: after an edit the mixed-font refresh rebuilds only the bytes whose style
    /// changed, two distant edits rebuilding two stretches and not the rows between, copies no
    /// run, and its runs equal a fresh whole-document pass. The whole document's style bytes
    /// are still read and compared on each refresh: Lexilla reports no restyled range.
    #[gpui::test]
    async fn mixed_font_edit_rebuilds_only_edited_rows(cx: &mut TestAppContext) {
        let line = "int x = 123;\n";
        let (_folder, path) = file("mixed.cpp", &line.repeat(500));
        let (_window, _workspace, editor) = window_with(path, cx).await;
        let buffer = buffer_of(&editor, cx);
        let mut defaults = Defaults::shipped();
        {
            let word = defaults
                .light
                .lexers
                .iter_mut()
                .find(|lexer| lexer.name == "cpp")
                .expect("C++")
                .styles
                .iter_mut()
                .find(|style| style.name == "INSTRUCTION WORD")
                .expect("keyword");
            word.font_size = 20;
        }
        cx.update(|cx| set_styles(defaults, cx));
        cx.run_until_parked();

        // The cached runs, and a fresh whole-document pass over the same styles.
        let compare = |cx: &mut TestAppContext| {
            let id = buffer.entity_id();
            cx.update(|cx| {
                let highlighter = cx.global::<Highlighter>();
                let mirror = highlighter.mirrors.get(&id).expect("mirror");
                let cache = mirror.mixed.as_ref().expect("mixed-font cache");
                let len = mirror.lexed.text().len();
                assert_eq!(
                    cache.styles,
                    mirror.lexed.document.styles(0..len).expect("styles"),
                    "the cache is current"
                );
                let fresh = mirror
                    .lexed
                    .paint_runs(0..len, cache.default_face_weight, cache.default_face_italic)
                    .expect("runs");
                let key = |runs: &[Run]| {
                    runs.iter()
                        .map(|run| {
                            (
                                run.range.clone(),
                                run.style,
                                run.highlight,
                                run.bold,
                                run.face.clone(),
                                run.size_delta,
                            )
                        })
                        .collect::<Vec<_>>()
                };
                assert_eq!(
                    key(cache.runs.as_slice()),
                    key(&fresh),
                    "identical to a whole pass"
                );
            });
        };
        compare(cx);
        let row = |n: usize| line.len() * n;
        // A same-length edit that restyles a number as an identifier; a comment opener that
        // restyles every row after it; its removal; and two same-length edits 480 rows apart.
        for (edits, most) in [
            (vec![(row(250) + 8..row(250) + 11, "abc")], line.len()),
            (vec![(row(300)..row(300), "/*")], line.len() * 200 + 2),
            (vec![(row(300)..row(300) + 2, "")], line.len() * 200 + 2),
            (
                vec![
                    (row(10) + 8..row(10) + 11, "abc"),
                    (row(490) + 8..row(490) + 11, "abc"),
                ],
                line.len() * 2,
            ),
        ] {
            MIXED_WORK.with(|work| work.set(MixedWork::default()));
            buffer.update(cx, |buffer, cx| buffer.edit(edits.clone(), None, cx));
            cx.run_until_parked();
            let work = MIXED_WORK.with(|work| work.get());
            let len = buffer.read_with(cx, |buffer, _| buffer.len());
            assert!(
                work.rebuilt > 0 && work.rebuilt <= most,
                "only the restyled bytes are rebuilt, {edits:?}: {work:?}"
            );
            if edits[0].1 == "/*" {
                assert!(work.rebuilt > line.len() * 100, "{work:?}");
            }
            assert_eq!(work.copied, 0, "no run is copied: {work:?}");
            assert!(
                work.styles_read >= len,
                "each refresh reads every style byte: {work:?}"
            );
            let runs = cx.update(|cx| {
                let mirror = cx.global::<Highlighter>().mirrors.get(&buffer.entity_id());
                mirror
                    .and_then(|mirror| mirror.mixed.as_ref())
                    .map(|cache| cache.runs.len())
            });
            assert_eq!(
                Some(work.anchored),
                runs,
                "publication anchors every run again (Zed takes the whole set): {work:?}"
            );
            compare(cx);
        }
    }

    /// Ticket 05, nothing on screen changes: with the viewport at the top, the middle and the
    /// end of a 2,000-line C++ document, the rows on screen paint what whole-document passes
    /// paint there. Each byte has the lexer paint of its own style (STYLE-PAINT-2); every link,
    /// smart-highlight and Mark All occurrence of those rows is painted; the edge starts at
    /// `edge_start` (EDIT-EDGE-1); and the edited rows carry their change-history colour.
    #[gpui::test]
    async fn rows_on_screen_paint_what_whole_document_passes_paint(cx: &mut TestAppContext) {
        use editor::ToPoint as _;

        let mut text = String::new();
        for i in 0..2_000 {
            text.push_str(&match i % 4 {
                0 => format!("int val_{i} = {i}; // token https://example.com/{i} x\n"),
                1 => format!("    return \"token {i}\" + 0x{i:x};\n"),
                2 => format!("/* token */ for (int j = 0; j < {i}; j++) {{}}\n"),
                _ => "\tshort\n".to_owned(),
            });
        }
        let (_folder, path) = file("mixed.cpp", &text);
        let (window, _workspace, editor) = window_with(path, cx).await;
        let buffer = buffer_of(&editor, cx);
        cx.update(|cx| {
            let preferences = cx.global_mut::<crate::preferences::Preferences>();
            assert!(preferences.change("ScintillaPrimaryView", Some("edgeMultiColumnPos"), "12"));
            assert!(preferences.change("ScintillaPrimaryView", Some("isEdgeBgMode"), "yes"));
            crate::preferences::apply(cx);
        });
        cx.run_until_parked();
        let insert_at = |row: u32, cx: &mut TestAppContext| {
            window
                .update(cx, |_, window, cx| {
                    editor.update(cx, |editor, cx| {
                        let at = text::Point::new(row, 0);
                        editor.change_selections(Default::default(), window, cx, |s| {
                            s.select_ranges([at..at])
                        });
                        editor.insert(" ", window, cx);
                    })
                })
                .expect("window");
            cx.run_until_parked();
        };
        // Two saved rows and one modified row.
        insert_at(5, cx);
        insert_at(1005, cx);
        buffer.update(cx, |buffer, cx| {
            let version = buffer.version();
            buffer.did_save(version, None, cx);
        });
        insert_at(1990, cx);
        // `token` on the first row, selected for smart highlighting and marked in style 1.
        let column = text.find("token").expect("token") as u32;
        window
            .update(cx, |_, window, cx| {
                editor.update(cx, |editor, cx| {
                    let (start, end) =
                        (text::Point::new(0, column), text::Point::new(0, column + 5));
                    editor.change_selections(Default::default(), window, cx, |s| {
                        s.select_ranges([start..end])
                    });
                })
            })
            .expect("window");
        cx.run_until_parked();
        crate::find::tests::send(
            window,
            crate::find::tests::command("IDM_SEARCH_MARKALLEXT1"),
            cx,
        );

        let now = buffer.read_with(cx, |buffer, _| buffer.text());
        let lines: Vec<&str> = now.split('\n').collect();
        let line_starts: Vec<usize> = lines
            .iter()
            .scan(0, |at, line| {
                let start = *at;
                *at += line.len() + 1;
                Some(start)
            })
            .collect();
        let defaults = Defaults::shipped();
        let mut fresh = Lexed::new(
            LangType::Cpp,
            now.as_bytes(),
            &defaults.langs,
            &defaults.light,
            None,
            Params::default(),
        )
        .expect("a lexer");
        fresh.document.style_to(now.len()).expect("styled");
        let paint = |style: u8| {
            let view = fresh.view.style(style);
            (fresh.view.highlight(style), view.font.clone(), view.size)
        };
        let plain = paint(STYLE_DEFAULT);
        let keeps = |style: u8| plain.0.underline || paint(style) != plain;
        let point = |p: text::Point| (p.row, p.column);
        type Spans = Vec<Range<(u32, u32)>>;
        let on = |rows: &std::ops::RangeInclusive<u32>, spans: Spans| -> Spans {
            spans
                .into_iter()
                .filter(|span| rows.contains(&span.start.0))
                .collect()
        };
        let occurrences = |rows: &std::ops::RangeInclusive<u32>, needle: &str| -> Spans {
            rows.clone()
                .flat_map(|row| {
                    lines[row as usize]
                        .match_indices(needle)
                        .map(move |(at, found)| (row, at as u32)..(row, (at + found.len()) as u32))
                })
                .collect()
        };

        for top in [0., 1000., 1985.] {
            window
                .update(cx, |_, window, cx| {
                    editor.update(cx, |editor, cx| {
                        editor.set_scroll_position(gpui::point(0., top), window, cx);
                    })
                })
                .expect("window");
            cx.run_until_parked();
            let (rows, tab, backgrounds, links, margin) = window
                .update(cx, |_, window, cx| {
                    let tab = buffer.read(cx).snapshot().settings_at(0, cx).tab_size.get();
                    let colours = [
                        crate::smart_highlight::colour(cx),
                        crate::marks::colour(1),
                        crate::edge::colour(cx),
                    ];
                    // "Change History modified" and "saved" (stylers.model.xml:1994-1997).
                    let margin_colours: [gpui::Hsla; 2] =
                        [gpui::rgb(0xFF8000).into(), gpui::rgb(0x00A000).into()];
                    editor.update(cx, |editor, cx| {
                        let display = editor.display_snapshot(cx);
                        let scroll = editor.scroll_position(cx).y.max(0.);
                        let shown = editor.visible_line_count().expect("laid out");
                        let last = display.max_point().row().0;
                        let row_of = |row: f64| {
                            DisplayPoint::new(DisplayRow((row as u32).min(last)), 0)
                                .to_point(&display)
                                .row
                        };
                        // The rows wholly or partly on screen.
                        let rows = row_of(scroll.floor())..=row_of((scroll + shown).ceil() - 1.);
                        let mut backgrounds: [Spans; 3] = Default::default();
                        for (range, colour) in editor.all_text_background_highlights(window, cx) {
                            if let Some(i) = colours.iter().position(|c| *c == colour) {
                                backgrounds[i].push(
                                    point(range.start.to_point(&display))
                                        ..point(range.end.to_point(&display)),
                                );
                            }
                        }
                        let snapshot = editor.buffer().read(cx).snapshot(cx);
                        let links: Spans = editor
                            .text_highlights(crate::links::URL_KEY, cx)
                            .map(|(_, ranges)| {
                                ranges
                                    .iter()
                                    .map(|range| {
                                        point(range.start.to_point(&snapshot))
                                            ..point(range.end.to_point(&snapshot))
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        let everything = snapshot.anchor_before(MultiBufferOffset(0))
                            ..snapshot.anchor_after(snapshot.len());
                        let mut margin: Vec<(u32, usize)> = Vec::new();
                        for (range, colour) in
                            editor.gutter_highlights_in_range(everything, &display, cx)
                        {
                            if let Some(i) = margin_colours.iter().position(|c| *c == colour) {
                                let (start, end) = (
                                    range.start.to_point(&display).row,
                                    range.end.to_point(&display).row,
                                );
                                margin.extend((start..=end).map(|row| (row, i)));
                            }
                        }
                        (rows, tab, backgrounds, links, margin)
                    })
                })
                .expect("window");
            assert!(
                rows.end() - rows.start() > 10,
                "a screenful of rows at {top}"
            );
            let [smart, marked, edge] = backgrounds;

            // The lexer's paint of each byte on screen.
            let start = line_starts[*rows.start() as usize];
            let end = line_starts[*rows.end() as usize] + lines[*rows.end() as usize].len();
            let runs = painted(&editor, cx);
            let styles = fresh.document.styles(start..end).expect("styles");
            for (at, &style) in (start..end).zip(&styles) {
                let shown = runs
                    .iter()
                    .find(|(range, _)| range.contains(&at))
                    .map(|&(_, key)| paint(key));
                let expected = keeps(style).then(|| paint(style));
                assert_eq!(shown, expected, "byte {at} at {top}");
            }
            // Links, as Notepad++ finds them on whole visible lines.
            let expected_links: Spans = rows
                .clone()
                .flat_map(|row| {
                    npp_core::url::find(
                        lines[row as usize],
                        npp_core::formats::config::DEFAULT_URI_SCHEMES,
                    )
                    .into_iter()
                    .map(move |range| (row, range.start as u32)..(row, range.end as u32))
                })
                .collect();
            assert!(!expected_links.is_empty());
            assert_eq!(on(&rows, links), expected_links, "links at {top}");
            // Every occurrence of the smart-highlighted and the marked word.
            let tokens = occurrences(&rows, "token");
            assert_eq!(on(&rows, smart), tokens, "smart highlighting at {top}");
            assert_eq!(on(&rows, marked), tokens, "style 1 at {top}");
            // The edge, from its column to each line's end.
            let expected_edge: Spans = rows
                .clone()
                .filter_map(|row| {
                    let line = lines[row as usize];
                    let at = npp_core::view_style::edge_start(line, 12, tab as usize)?;
                    Some((row, at as u32)..(row, line.len() as u32))
                })
                .collect();
            assert!(
                expected_edge.len() < rows.clone().count(),
                "short lines have no edge"
            );
            assert_eq!(on(&rows, edge), expected_edge, "edge at {top}");
            // Change history: 0 modified, 1 saved.
            let mut margin: Vec<(u32, usize)> = margin
                .into_iter()
                .filter(|(row, _)| rows.contains(row))
                .collect();
            margin.sort_unstable();
            margin.dedup();
            let expected_margin: Vec<(u32, usize)> = [(5, 1), (1005, 1), (1990, 0)]
                .into_iter()
                .filter(|(row, _)| rows.contains(row))
                .collect();
            assert!(
                !expected_margin.is_empty(),
                "an edited row on screen at {top}"
            );
            assert_eq!(margin, expected_margin, "change history at {top}");
        }
    }
}
