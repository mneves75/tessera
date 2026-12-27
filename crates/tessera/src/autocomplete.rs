//! Edit > Auto-Completion (EDIT-AC-1, M4 ticket 10; chapter `docs/spec/03-editing.md`): the
//! keyword list and the function call tip from Notepad++'s `autoCompletion/<language>.xml`, as
//! `AutoCompletion` and `FunctionCallTip` show them. What the list holds and what the tip says
//! are `npp_core::api`'s; this puts them in Zed's completion menu and in a block below the
//! caret's row (ADR 0017).

mod indentation;

use std::{cell::RefCell, collections::HashMap, rc::Rc, sync::Arc};

use editor::{
    CompletionProvider, Editor, EditorEvent, MultiBufferOffset, ToOffset as _,
    actions::ShowCompletions,
    display_map::{BlockPlacement, BlockProperties, BlockStyle, CustomBlockId},
};
use gpui::{
    App, Context, EntityId, Focusable as _, Global, HighlightStyle, IntoElement as _,
    ParentElement as _, Styled as _, StyledText, Task, WeakEntity, Window, div,
};
use language::{Buffer, CodeLabel};
use npp_core::{
    api::{self, Api, CallTip, Source, WordSettings},
    auto_insert,
    formats::langs::LangType,
};
use project::{Completion, CompletionDisplayOptions, CompletionResponse, CompletionSource};
use text::ToOffset as _;
use theme::ActiveTheme as _;

/// The 34 files of Notepad++'s `autoCompletion` folder (`PowerEditor/installer/APIs` at
/// v8.9.9), unchanged, by file stem.
const FILES: [(&str, &[u8]); 34] = [
    (
        "BaanC",
        include_bytes!("../../npp_core/tests/fixtures/autoCompletion/BaanC.xml"),
    ),
    (
        "actionscript",
        include_bytes!("../../npp_core/tests/fixtures/autoCompletion/actionscript.xml"),
    ),
    (
        "autoit",
        include_bytes!("../../npp_core/tests/fixtures/autoCompletion/autoit.xml"),
    ),
    (
        "batch",
        include_bytes!("../../npp_core/tests/fixtures/autoCompletion/batch.xml"),
    ),
    (
        "c",
        include_bytes!("../../npp_core/tests/fixtures/autoCompletion/c.xml"),
    ),
    (
        "cmake",
        include_bytes!("../../npp_core/tests/fixtures/autoCompletion/cmake.xml"),
    ),
    (
        "cobol",
        include_bytes!("../../npp_core/tests/fixtures/autoCompletion/cobol.xml"),
    ),
    (
        "coffee",
        include_bytes!("../../npp_core/tests/fixtures/autoCompletion/coffee.xml"),
    ),
    (
        "cpp",
        include_bytes!("../../npp_core/tests/fixtures/autoCompletion/cpp.xml"),
    ),
    (
        "cs",
        include_bytes!("../../npp_core/tests/fixtures/autoCompletion/cs.xml"),
    ),
    (
        "css",
        include_bytes!("../../npp_core/tests/fixtures/autoCompletion/css.xml"),
    ),
    (
        "d",
        include_bytes!("../../npp_core/tests/fixtures/autoCompletion/d.xml"),
    ),
    (
        "gdscript",
        include_bytes!("../../npp_core/tests/fixtures/autoCompletion/gdscript.xml"),
    ),
    (
        "go",
        include_bytes!("../../npp_core/tests/fixtures/autoCompletion/go.xml"),
    ),
    (
        "html",
        include_bytes!("../../npp_core/tests/fixtures/autoCompletion/html.xml"),
    ),
    (
        "java",
        include_bytes!("../../npp_core/tests/fixtures/autoCompletion/java.xml"),
    ),
    (
        "javascript",
        include_bytes!("../../npp_core/tests/fixtures/autoCompletion/javascript.xml"),
    ),
    (
        "lisp",
        include_bytes!("../../npp_core/tests/fixtures/autoCompletion/lisp.xml"),
    ),
    (
        "lua",
        include_bytes!("../../npp_core/tests/fixtures/autoCompletion/lua.xml"),
    ),
    (
        "nsis",
        include_bytes!("../../npp_core/tests/fixtures/autoCompletion/nsis.xml"),
    ),
    (
        "perl",
        include_bytes!("../../npp_core/tests/fixtures/autoCompletion/perl.xml"),
    ),
    (
        "php",
        include_bytes!("../../npp_core/tests/fixtures/autoCompletion/php.xml"),
    ),
    (
        "powershell",
        include_bytes!("../../npp_core/tests/fixtures/autoCompletion/powershell.xml"),
    ),
    (
        "python",
        include_bytes!("../../npp_core/tests/fixtures/autoCompletion/python.xml"),
    ),
    (
        "raku",
        include_bytes!("../../npp_core/tests/fixtures/autoCompletion/raku.xml"),
    ),
    (
        "rc",
        include_bytes!("../../npp_core/tests/fixtures/autoCompletion/rc.xml"),
    ),
    (
        "rust",
        include_bytes!("../../npp_core/tests/fixtures/autoCompletion/rust.xml"),
    ),
    (
        "sas",
        include_bytes!("../../npp_core/tests/fixtures/autoCompletion/sas.xml"),
    ),
    (
        "sql",
        include_bytes!("../../npp_core/tests/fixtures/autoCompletion/sql.xml"),
    ),
    (
        "tex",
        include_bytes!("../../npp_core/tests/fixtures/autoCompletion/tex.xml"),
    ),
    (
        "typescript",
        include_bytes!("../../npp_core/tests/fixtures/autoCompletion/typescript.xml"),
    ),
    (
        "vb",
        include_bytes!("../../npp_core/tests/fixtures/autoCompletion/vb.xml"),
    ),
    (
        "vhdl",
        include_bytes!("../../npp_core/tests/fixtures/autoCompletion/vhdl.xml"),
    ),
    (
        "xml",
        include_bytes!("../../npp_core/tests/fixtures/autoCompletion/xml.xml"),
    ),
];

/// The parsed files, each parsed when its language first asks.
#[derive(Default)]
struct Apis(HashMap<&'static str, Option<Arc<Api>>>);

impl Global for Apis {}

/// `getApiFileName` (`AutoCompletion.cpp:1236-1260`): a UDL's own name, JavaScript's embedded
/// name, else the language's name. Windows matches the file name in any case.
fn api_name(lang: LangType, udl: &str) -> &str {
    match lang {
        LangType::User => udl,
        LangType::Javascript => LangType::JsEmbedded.lang_name(),
        _ => lang.lang_name(),
    }
}

/// The `autoCompletion` file of `lang`, or `None`: Notepad++ then has no function completion
/// (`_funcCompletionActive`, `AutoCompletion.cpp:1119-1139`). Only the shipped files are known;
/// the user has no `autoCompletion` folder of their own yet.
pub(crate) fn api_for(lang: LangType, udl: &str, cx: &mut App) -> Option<Arc<Api>> {
    let name = api_name(lang, udl);
    let (stem, bytes) = FILES
        .iter()
        .find(|(stem, _)| stem.eq_ignore_ascii_case(name))?;
    let apis = cx.default_global::<Apis>();
    apis.0
        .entry(stem)
        .or_insert_with(|| api::parse(bytes).map(Arc::new))
        .clone()
}

/// A buffer's document language and its `autoCompletion` file.
fn buffer_api(buffer: EntityId, cx: &mut App) -> (Option<LangType>, Option<Arc<Api>>) {
    let Some((lang, udl)) = crate::highlight::document_language(buffer, cx) else {
        return (None, None);
    };
    (Some(lang), api_for(lang, &udl, cx))
}

/// A visible call tip: the block showing it and `_startPos`, where it opened, as an anchor so
/// an edit before it (from another pane on the buffer too) moves it along.
struct Shown {
    block: CustomBlockId,
    start: text::Anchor,
}

/// One editor's `AutoCompletion` and `FunctionCallTip` state.
#[derive(Default)]
struct State {
    /// The list asked for by the next query; typing asks for `autocFuncAndWord`.
    source: Option<Source>,
    /// The file the loaded function came from: another one clears it (`setLanguageXML`,
    /// `FunctionCallTip.cpp:76-88`).
    api: Option<Arc<Api>>,
    /// The document language the file was taken for: another one clears it too, even with the
    /// same file (`AutoCompletion::setLanguage`, `AutoCompletion.cpp:1101-1104`).
    lang: Option<LangType>,
    loaded: Option<CallTip>,
    shown: Option<Shown>,
    editor: Option<WeakEntity<Editor>>,
    /// The openings auto-insert closed (`InsertedMatchedChars`); Notepad++ keeps one per view.
    inserted: auto_insert::Inserted,
}

/// Every full editor's state, by editor.
#[derive(Default)]
struct States(HashMap<EntityId, Rc<RefCell<State>>>);

impl Global for States {}

fn state(editor: EntityId, cx: &mut App) -> Rc<RefCell<State>> {
    cx.default_global::<States>()
        .0
        .entry(editor)
        .or_default()
        .clone()
}

/// Every full editor over one buffer completes from its language's file and shows call tips;
/// a key that Scintilla's call tip does not survive closes it (`ScintillaBase.cxx:186-201`).
pub fn init(cx: &mut App) {
    cx.observe_new(|editor: &mut Editor, window, cx: &mut Context<Editor>| {
        if !editor.mode().is_full() || editor.buffer().read(cx).as_singleton().is_none() {
            return;
        }
        editor.set_completion_provider(Some(Rc::new(Provider)));
        crate::edit_keys::guard(editor, cx.entity().downgrade());
        let newline_editor = cx.entity().downgrade();
        editor
            .register_action(move |_: &editor::actions::Newline, window, cx| {
                if let Some(editor) = newline_editor.upgrade()
                    && editor.update(cx, |editor, cx| indentation::newline(editor, window, cx))
                {
                    return;
                }
                cx.propagate();
            })
            .detach();
        if let Some(window) = window {
            // SCN_CHARADDED indents before auto-insert and completion (NppNotification.cpp:202-221).
            cx.subscribe_in(&cx.entity(), window, |editor, _, event, window, cx| {
                if let EditorEvent::InputHandled { text, .. } = event
                    && let Some(ch) = text.chars().last()
                {
                    if text.len() == 1 && matches!(ch, '{' | '}') {
                        indentation::brace(editor, ch, window, cx);
                    }
                    auto_insert(editor, ch, window, cx);
                }
            })
            .detach();
        }
        let weak = cx.entity().downgrade();
        let list = weak.clone();
        editor
            .register_action(move |_: &editor::actions::ConfirmCompletion, window, cx| {
                list_key(&list, true, window, cx)
            })
            .detach();
        let list = weak.clone();
        editor
            .register_action(move |_: &editor::actions::ComposeCompletion, window, cx| {
                list_key(&list, false, window, cx)
            })
            .detach();
        state(cx.entity_id(), cx).borrow_mut().editor = Some(weak);
        cx.subscribe_self(|editor, event: &EditorEvent, cx| match event {
            EditorEvent::InputHandled { text, .. } => {
                if let Some(ch) = text.chars().last() {
                    char_added(editor, ch, cx);
                }
            }
            EditorEvent::SelectionsChanged { .. } => caret_moved(editor, cx),
            _ => {}
        })
        .detach();
        // A right button down closes the tip (`RightButtonDownWithModifiers`,
        // `ScintillaBase.cxx:596-599`). Inside the selection, Zed changes no selection for it
        // (`mouse_context_menu.rs:193-199`), but it always opens the context menu.
        cx.observe_self(|editor, cx| {
            if editor.has_mouse_context_menu() {
                close(editor, cx);
            }
        })
        .detach();
        let id = cx.entity_id();
        cx.on_release(move |_, cx| {
            if cx.has_global::<States>() {
                cx.global_mut::<States>().0.remove(&id);
            }
        })
        .detach();
    })
    .detach();
    crate::highlight::on_language_change(cx, language_changed);
    cx.observe_keystrokes(|event, window, cx| {
        // Escape is Scintilla's SCI_CANCEL; Zed reports no action when the editor had nothing
        // of its own to cancel.
        let escape = event.keystroke.key == "escape";
        let Some(action) = event.action.as_ref().filter(|_| !escape) else {
            if !escape {
                // A typed character, which `char_added` handles, or an unbound key.
                return;
            }
            close_focused(window, cx);
            return;
        };
        // Our own commands, and the keys Scintilla keeps the tip through (`:186-201`); a
        // backspace to the tip's start closes it, which `caret_moved` sees.
        if action.as_any().is::<crate::menus::NppCommand>()
            || matches!(
                action.name(),
                "editor::MoveLeft"
                    | "editor::MoveRight"
                    | "editor::SelectLeft"
                    | "editor::SelectRight"
                    | "editor::Backspace"
            )
        {
            return;
        }
        close_focused(window, cx);
    })
    .detach();
}

/// `setLanguageXML` (`FunctionCallTip.cpp:77-87`, from `AutoCompletion.cpp:1180-1186` also for a
/// language with no file): each editor whose document's language or file is no longer the one
/// its function was loaded for closes its tip and forgets the function. `setLanguage` returns
/// early only for the same `LangType` (`:1101-1104`), so a change to another language that
/// takes the same file (SQL to a UDL named `sql`) closes it too.
fn language_changed(cx: &mut App) {
    let editors: Vec<gpui::Entity<Editor>> = cx
        .try_global::<States>()
        .map(|states| {
            states
                .0
                .values()
                .filter_map(|state| {
                    let state = state.borrow();
                    state.api.as_ref()?;
                    state.editor.as_ref()?.upgrade()
                })
                .collect()
        })
        .unwrap_or_default();
    for editor in editors {
        editor.update(cx, |editor, cx| {
            let Some(buffer) = singleton(editor, cx) else {
                return;
            };
            let (lang, api) = buffer_api(buffer.entity_id(), cx);
            let state = state(cx.entity_id(), cx);
            let same = state.borrow().lang == lang
                && matches!(
                    (&state.borrow().api, &api),
                    (Some(old), Some(new)) if Arc::ptr_eq(old, new)
                );
            if !same {
                close(editor, cx);
                let mut state = state.borrow_mut();
                state.api = None;
                state.lang = None;
                state.loaded = None;
            }
        });
    }
}

/// Closes the call tip of the focused editor of `window`, if it shows one.
fn close_focused(window: &mut Window, cx: &mut App) {
    let shown: Vec<gpui::Entity<Editor>> = cx
        .try_global::<States>()
        .map(|states| {
            states
                .0
                .values()
                .filter_map(|state| {
                    let state = state.borrow();
                    state.shown.as_ref()?;
                    state.editor.as_ref()?.upgrade()
                })
                .collect()
        })
        .unwrap_or_default();
    for editor in shown {
        if editor.focus_handle(cx).is_focused(window) {
            editor.update(cx, close);
        }
    }
}

/// The caret's byte offset in the editor's one buffer.
fn caret(editor: &Editor, cx: &App) -> usize {
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    editor
        .selections
        .newest_anchor()
        .head()
        .to_offset(&snapshot)
        .0
}

fn singleton(editor: &Editor, cx: &App) -> Option<gpui::Entity<Buffer>> {
    editor.buffer().read(cx).as_singleton()
}

/// Macro playbacks running; auto-insert waits for them, as `SCN_CHARADDED` skips it while
/// recording or playing back (`NppNotification.cpp:206`). A playback holds its token, so one
/// whose task is dropped ends with it.
#[derive(Default)]
struct Playing(Vec<std::rc::Weak<()>>);

impl Global for Playing {}

/// Held while a macro plays back: auto-insert is off until it drops.
pub(crate) struct PlayingMacro(#[allow(dead_code)] Rc<()>);

impl PlayingMacro {
    pub(crate) fn start(cx: &mut App) -> Self {
        let token = Rc::new(());
        let playing = &mut cx.default_global::<Playing>().0;
        playing.retain(|weak| weak.strong_count() > 0);
        playing.push(Rc::downgrade(&token));
        PlayingMacro(token)
    }
}

fn macro_playing(cx: &App) -> bool {
    cx.try_global::<Playing>()
        .is_some_and(|playing| playing.0.iter().any(|weak| weak.strong_count() > 0))
}

/// `MatchedPairConf` from `config.xml`'s `auto-insert` (`Parameters.cpp:6802-6820`, EDIT-PAIR-1).
pub(crate) fn matched_pairs(cx: &App) -> auto_insert::Pairs {
    let Some(config) = cx
        .try_global::<crate::preferences::Preferences>()
        .map(|preferences| &preferences.config)
    else {
        return auto_insert::Pairs::default();
    };
    let on = |attr| config.value("auto-insert", Some(attr)) == Some("yes");
    auto_insert::Pairs {
        parentheses: on("parentheses"),
        brackets: on("brackets"),
        curly_brackets: on("curlyBrackets"),
        quotes: on("quotes"),
        double_quotes: on("doubleQuotes"),
        html_xml_tag: on("htmlXmlTag"),
        user: config.matched_pairs.clone(),
    }
}

/// A Zed buffer as `insertMatchedChars` reads it.
struct Snapshot<'a>(&'a text::BufferSnapshot);

impl auto_insert::Doc for Snapshot<'_> {
    fn doc_len(&self) -> usize {
        self.0.len()
    }
    fn byte_at(&self, pos: usize) -> u8 {
        if pos >= self.0.len() {
            return 0;
        }
        self.0
            .bytes_in_range(pos..pos + 1)
            .next()
            .and_then(|chunk| chunk.first().copied())
            .unwrap_or(0)
    }
    fn line_of(&self, pos: usize) -> usize {
        self.0.offset_to_point(pos.min(self.0.len())).row as usize
    }
    fn line_end(&self, line: usize) -> usize {
        let row = u32::try_from(line)
            .unwrap_or(u32::MAX)
            .min(self.0.max_point().row);
        self.0
            .point_to_offset(text::Point::new(row, self.0.line_len(row)))
    }
}

/// `allowAutoCompletion` (VIEW-LARGE-1, `NppNotification.cpp:213`): a large document gets
/// neither auto-insert nor `AutoCompletion::update` while typing, until config.xml allows it.
fn allowed(buffer: EntityId, cx: &App) -> bool {
    crate::documents::large_file::allows(
        buffer,
        crate::documents::Documents::allow_auto_completion,
        cx,
    )
}

/// `insertMatchedChars` after a typed character (`NppNotification.cpp:212-218`): with a pair on,
/// one caret, no macro recording or playing, and [`allowed`].
fn auto_insert(editor: &mut Editor, ch: char, window: &mut Window, cx: &mut Context<Editor>) {
    let pairs = matched_pairs(cx);
    if !pairs.any()
        || crate::commands::recording(cx)
        || macro_playing(cx)
        || editor.selections.count() > 1
    {
        return;
    }
    let Some(buffer) = singleton(editor, cx) else {
        return;
    };
    if !allowed(buffer.entity_id(), cx) {
        return;
    }
    let tag = match crate::highlight::document_language(buffer.entity_id(), cx) {
        Some((LangType::Html, _)) => Some(auto_insert::TagLang::Html),
        Some((LangType::Xml, _)) => Some(auto_insert::TagLang::Xml),
        _ => None,
    };
    let at = caret(editor, cx);
    let snapshot = buffer.read(cx).snapshot();
    let state = state(cx.entity_id(), cx);
    let edit = auto_insert::char_added(
        &mut state.borrow_mut().inserted,
        ch,
        at,
        &Snapshot(&snapshot),
        &pairs,
        tag,
    );
    let (edit, caret_at) = match edit {
        None => return,
        Some(auto_insert::Edit::Insert { at, text }) => ((at..at, text), at),
        Some(auto_insert::Edit::StepOver { at }) => ((at..at + 1, String::new()), at),
    };
    buffer.update(cx, |buffer, cx| buffer.edit([edit], None, cx));
    editor.change_selections(Default::default(), window, cx, |selections| {
        selections.select_ranges([MultiBufferOffset(caret_at)..MultiBufferOffset(caret_at)])
    });
}

/// `AutoCompletion::update(ch)` (`AutoCompletion.cpp:1047-1062`) for its call tip, with
/// "Function parameters hint on input" on, Notepad++'s default (`Parameters.h:828`): the start
/// or separator character, or any character while the tip shows, updates it.
fn char_added(editor: &mut Editor, ch: char, cx: &mut Context<Editor>) {
    let Some(buffer) = singleton(editor, cx) else {
        return;
    };
    if !allowed(buffer.entity_id(), cx) {
        return;
    }
    let (_, Some(api)) = buffer_api(buffer.entity_id(), cx) else {
        return;
    };
    let state = state(cx.entity_id(), cx);
    let byte = u8::try_from(u32::from(ch)).ok();
    // `funcParams` off: only a tip already shown follows typing (`AutoCompletion.cpp:1056`).
    let wanted = state.borrow().shown.is_some()
        || (crate::preferences::auto_completion(cx).func_params
            && (byte == Some(api.start_func) || byte == Some(api.param_separator)));
    if wanted {
        update_tip(editor, cx);
    }
}

/// Enter (or Tab) on the list (`SCN_AUTOCSELECTION`, `NppNotification.cpp:630-646`): with
/// `insertSelectedItemUseENTER` (`_TAB`) off, the key closes the list and does its own work, a
/// new line (a tab); a list opened with typing completion off (`autoCAction` 0) takes both keys.
/// Zed's own confirm runs otherwise, as this listener comes before it and propagates.
fn list_key(editor: &WeakEntity<Editor>, enter: bool, window: &mut Window, cx: &mut App) {
    let preferences = crate::preferences::auto_completion(cx);
    let inserts = if enter {
        preferences.enter_inserts
    } else {
        preferences.tab_inserts
    };
    if inserts || preferences.typing.is_none() {
        cx.propagate();
        return;
    }
    let Some(editor) = editor.upgrade() else {
        return;
    };
    editor.update(cx, |editor, cx| {
        editor.dismiss_menus_and_popups(false, window, cx);
        if enter {
            if !indentation::newline(editor, window, cx) {
                editor.newline(&editor::actions::Newline, window, cx);
            }
        } else {
            editor.tab(&editor::actions::Tab, window, cx);
        }
    });
}

/// A caret that leaves the tip's row, or goes before where it opened, closes it: Scintilla's
/// call tip closes on every key but the arrows sideways and Backspace (`ScintillaBase.cxx:186-201`),
/// and Backspace to its start closes it too. Any mouse-down in the text closes it, wherever it
/// lands (`ButtonDownWithModifiers`, `CancelModes`, `:585-593`): Zed's click begins a pending
/// selection, which no key makes.
fn caret_moved(editor: &mut Editor, cx: &mut Context<Editor>) {
    let state = state(cx.entity_id(), cx);
    let Some(start) = state.borrow().shown.as_ref().map(|shown| shown.start) else {
        return;
    };
    if editor.selections.pending_anchor().is_some() {
        close(editor, cx);
        return;
    }
    let Some(buffer) = singleton(editor, cx) else {
        return;
    };
    let at = caret(editor, cx);
    let snapshot = buffer.read(cx).snapshot();
    let start = start.to_offset(&snapshot);
    let row = |offset: usize| snapshot.offset_to_point(offset.min(snapshot.len())).row;
    if at < start || row(at) != row(start) {
        close(editor, cx);
    }
}

/// `FunctionCallTip::updateCalltip` (`FunctionCallTip.cpp:90-106`) once its guard passed (the
/// caller's): the tip for the caret's line, shown, moved on or closed. Whether the caret is in a
/// call.
fn update_tip(editor: &mut Editor, cx: &mut Context<Editor>) -> bool {
    let state = state(cx.entity_id(), cx);
    let Some(buffer) = singleton(editor, cx) else {
        return false;
    };
    let (lang, api) = buffer_api(buffer.entity_id(), cx);
    let Some(api) = api else {
        close(editor, cx);
        return false;
    };
    {
        let mut state = state.borrow_mut();
        if state.lang != lang || !state.api.as_ref().is_some_and(|old| Arc::ptr_eq(old, &api)) {
            state.api = Some(api.clone());
            state.lang = lang;
            state.loaded = None;
        }
    }
    let at = caret(editor, cx);
    let snapshot = buffer.read(cx).snapshot();
    let point = snapshot.offset_to_point(at);
    let line_start = snapshot.point_to_offset(text::Point::new(point.row, 0));
    let line_end = line_start + snapshot.line_len(point.row) as usize;
    let line: String = snapshot.text_for_range(line_start..line_end).collect();
    let in_call = {
        let mut state = state.borrow_mut();
        api::update_call_tip(&api, &mut state.loaded, &line, at - line_start)
    };
    if !in_call {
        close(editor, cx);
        return false;
    }
    show(editor, at, cx);
    true
}

/// `showCalltip` (`FunctionCallTip.cpp:385-451`): the tip text in a block under the row where it
/// opened (`_startPos`, kept while it shows), its current parameter highlighted. A function with
/// no overloads shows nothing new (`:387-391`).
fn show(editor: &mut Editor, at: usize, cx: &mut Context<Editor>) {
    let state = state(cx.entity_id(), cx);
    let Some(shown) = state.borrow_mut().loaded.as_mut().and_then(CallTip::show) else {
        return;
    };
    let Some(buffer) = singleton(editor, cx) else {
        return;
    };
    let buffer = buffer.read(cx).snapshot();
    let old = state.borrow_mut().shown.take();
    let start = old
        .as_ref()
        .map_or_else(|| buffer.anchor_before(at), |old| old.start);
    if let Some(old) = old {
        editor.remove_blocks([old.block].into_iter().collect(), None, cx);
    }
    let (text, highlight) = display_text(&shown);
    let rows = u32::try_from(text.lines().count().max(1)).unwrap_or(u32::MAX);
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let anchor = snapshot.anchor_before(MultiBufferOffset(start.to_offset(&buffer)));
    let block = editor.insert_blocks(
        [BlockProperties {
            placement: BlockPlacement::Below(anchor),
            height: Some(rows),
            style: BlockStyle::Sticky,
            render: Arc::new(move |cx| {
                let colors = cx.app.theme().colors().clone();
                let mut styled = StyledText::new(text.clone());
                if let Some(range) = highlight.clone() {
                    styled = styled.with_highlights([(
                        range,
                        HighlightStyle {
                            color: Some(gpui::rgb(0x000080).into()),
                            ..Default::default()
                        },
                    )]);
                }
                div()
                    .ml(cx.anchor_x)
                    .px_1()
                    .bg(colors.elevated_surface_background)
                    .border_1()
                    .border_color(colors.border)
                    .text_color(colors.text)
                    .child(styled)
                    .into_any_element()
            }),
            priority: 0,
        }],
        None,
        cx,
    );
    state.borrow_mut().shown = block.first().map(|&block| Shown { block, start });
}

/// The tip's text as drawn, with Scintilla's arrows for `\x01` and `\x02`
/// (`CallTip.cxx`, `DrawChunk`), and its highlight moved to match.
fn display_text(shown: &api::Shown) -> (String, Option<std::ops::Range<usize>>) {
    let draw = |text: &str| {
        text.replace('\u{1}', "\u{25b2}")
            .replace('\u{2}', "\u{25bc}")
    };
    let at = |byte: usize| draw(&shown.text[..byte]).len();
    let highlight = shown
        .highlight
        .as_ref()
        .map(|range| at(range.start)..at(range.end));
    (draw(&shown.text), highlight)
}

/// `FunctionCallTip::close` (`FunctionCallTip.cpp:127-135`): the tip goes and the overload goes
/// back to the first.
fn close(editor: &mut Editor, cx: &mut Context<Editor>) {
    let state = state(cx.entity_id(), cx);
    let Some(shown) = state.borrow_mut().shown.take() else {
        return;
    };
    if let Some(loaded) = state.borrow_mut().loaded.as_mut() {
        loaded.overload = 0;
    }
    editor.remove_blocks([shown.block].into_iter().collect(), None, cx);
}

/// `IDM_EDIT_AUTOCOMPLETE` (`NppCommands.cpp:3874-3876`): `showApiComplete`, every keyword while
/// the word before the caret is shorter than the longest (`AutoCompletion.cpp:459-462`).
pub(crate) fn function_completion(
    editor: &mut Editor,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    let Some(buffer) = singleton(editor, cx) else {
        return;
    };
    let (_, api) = buffer_api(buffer.entity_id(), cx);
    let text = buffer.read(cx).text();
    let settings = WordSettings {
        ignore_numbers: crate::preferences::auto_completion(cx).ignore_numbers,
        normal_text: false,
    };
    let list = api::completions(
        api.as_deref(),
        &text,
        caret(editor, cx),
        Source::Api,
        settings,
    );
    if list.iter().all(|entry| entry.word.is_empty()) {
        return;
    }
    // A list that opens closes the call tip (`ScintillaBase::AutoCompleteStart`,
    // `ScintillaBase.cxx:268-269`).
    close(editor, cx);
    state(cx.entity_id(), cx).borrow_mut().source = Some(Source::Api);
    editor.show_completions(&ShowCompletions, window, cx);
}

/// `IDM_EDIT_FUNCCALLTIP` (`NppCommands.cpp:3886-3888`): `showFunctionComplete`
/// (`AutoCompletion.cpp:683-693`), the tip whatever character was typed last.
pub(crate) fn function_parameters_hint(editor: &mut Editor, cx: &mut Context<Editor>) {
    update_tip(editor, cx);
}

/// `IDM_EDIT_FUNCCALLTIP_PREVIOUS` and `_NEXT` (`NppCommands.cpp:3890-3896`, `callTipClick`,
/// `AutoCompletion.cpp:1086-1099`): the other overload, only while the tip shows
/// (`FunctionCallTip.cpp:108-125`).
pub(crate) fn other_overload(editor: &mut Editor, next: bool, cx: &mut Context<Editor>) {
    let state = state(cx.entity_id(), cx);
    if state.borrow().shown.is_none() {
        return;
    }
    if let Some(loaded) = state.borrow_mut().loaded.as_mut() {
        if next {
            loaded.next_overload();
        } else {
            loaded.prev_overload();
        }
    }
    // The tip shows, so it stays where it opened.
    let at = caret(editor, cx);
    show(editor, at, cx);
}

/// The completion list of `AutoCompletion::showAutoComplete` (`AutoCompletion.cpp:308-457`).
struct Provider;

impl CompletionProvider for Provider {
    fn completions(
        &self,
        buffer: &gpui::Entity<Buffer>,
        buffer_position: text::Anchor,
        _: editor::CompletionContext,
        _: &mut Window,
        cx: &mut Context<Editor>,
    ) -> Task<anyhow::Result<Vec<CompletionResponse>>> {
        // Typing asks for what `autoCAction` names (`AutoCompletion.cpp:1074-1082`), keywords and
        // words by default (`autoc_both`, `Parameters.h:822`); the command asks for keywords alone.
        let preferences = crate::preferences::auto_completion(cx);
        let source = state(cx.entity_id(), cx)
            .borrow_mut()
            .source
            .take()
            .or(preferences.typing)
            .unwrap_or(Source::ApiAndWords);
        let (lang, api) = buffer_api(buffer.entity_id(), cx);
        let settings = WordSettings {
            ignore_numbers: preferences.ignore_numbers,
            normal_text: lang == Some(LangType::Text),
        };
        let snapshot = buffer.read(cx).snapshot();
        cx.background_executor().spawn(async move {
            // `snapshot.text()` writes the rope through `Display`, a chunk at a time into a
            // growing string; one allocation of the known length costs less per keystroke.
            let mut text = String::with_capacity(snapshot.len());
            text.extend(snapshot.as_rope().chunks());
            let caret = buffer_position.to_offset(&snapshot);
            let start = api::word_start(&text, caret);
            let range = snapshot.anchor_before(start)..snapshot.anchor_after(caret);
            let mut list = api::completions(api.as_deref(), &text, caret, source, settings);
            if source == Source::Api {
                // Scintilla selects the first item the word starts (`AutoComplete::Select`,
                // `AutoComplete.cxx:189-245`) and hides a list with none (`autoHide`); Zed
                // selects the first row, so the list starts there.
                let word = &text[start..caret];
                let ignore_case = api.as_ref().is_none_or(|api| api.ignore_case);
                let first = list.iter().position(|entry| {
                    let head = entry.word.as_bytes().get(..word.len());
                    head.is_some_and(|head| {
                        if ignore_case {
                            head.eq_ignore_ascii_case(word.as_bytes())
                        } else {
                            head == word.as_bytes()
                        }
                    })
                });
                list.drain(..first.unwrap_or(list.len()));
            }
            let completions = list
                .into_iter()
                // Scintilla's empty last item, after the space that ends the keyword list.
                .filter(|entry| !entry.word.is_empty())
                .map(|entry| Completion {
                    replace_range: range.clone(),
                    label: CodeLabel::plain(entry.word.clone(), None),
                    new_text: entry.word,
                    documentation: None,
                    source: CompletionSource::Custom,
                    icon_path: None,
                    icon_color: None,
                    match_start: None,
                    snippet_deduplication_key: None,
                    insert_text_mode: None,
                    confirm: None,
                    group: None,
                })
                .collect();
            Ok(vec![CompletionResponse {
                completions,
                display_options: CompletionDisplayOptions::default(),
                // Never reused: an open, complete list is kept while the caret only moves by
                // typing (`completions.rs:452-479`), and with Zed's filter off it would go stale.
                is_incomplete: true,
            }])
        })
    }

    /// `AutoCompletion::update` (`AutoCompletion.cpp:1047-1084`): a word character typed opens
    /// the list once the word before the caret is `triggerFromNbChar` bytes long (`:1072`,
    /// `_autocFromLen`), unless `autoCAction` is 0 or the call tip took it (`:1056-1062`).
    fn is_completion_trigger(
        &self,
        buffer: &gpui::Entity<Buffer>,
        position: language::Anchor,
        text: &str,
        _: bool,
        cx: &mut Context<Editor>,
    ) -> bool {
        let mut chars = text.chars();
        let (Some(ch), None) = (chars.next(), chars.next()) else {
            return false;
        };
        if !allowed(buffer.entity_id(), cx) {
            return false;
        }
        let (_, api) = buffer_api(buffer.entity_id(), cx);
        if let Some(api) = api {
            let state = state(cx.entity_id(), cx);
            let state = state.borrow();
            let byte = u8::try_from(u32::from(ch)).ok();
            let tip_wanted = state.shown.is_some()
                || byte == Some(api.start_func)
                || byte == Some(api.param_separator);
            if tip_wanted {
                let snapshot = buffer.read(cx).snapshot();
                let at = position.to_offset(&snapshot);
                let point = snapshot.offset_to_point(at);
                let line_start = snapshot.point_to_offset(text::Point::new(point.row, 0));
                let line: String = snapshot.text_for_range(line_start..at).collect();
                let same_api = state.api.as_ref().is_some_and(|old| Arc::ptr_eq(old, &api));
                let mut loaded = if same_api { state.loaded.clone() } else { None };
                if api::update_call_tip(&api, &mut loaded, &line, at - line_start) {
                    return false;
                }
            }
        }
        let preferences = crate::preferences::auto_completion(cx);
        if preferences.typing.is_none() || !api::is_word_char(ch) {
            return false;
        }
        let snapshot = buffer.read(cx).snapshot();
        let at = position.to_offset(&snapshot);
        let point = snapshot.offset_to_point(at);
        let line_start = snapshot.point_to_offset(text::Point::new(point.row, 0));
        // Only whether the word is long enough matters, so the start of a long line is not read.
        let from = snapshot.clip_offset(
            at.saturating_sub(preferences.from_len + 4).max(line_start),
            text::Bias::Left,
        );
        let line: String = snapshot.text_for_range(from..at).collect();
        line.len() - api::word_start(&line, line.len()) >= preferences.from_len
    }

    /// Notepad++'s order (`sortInsensitive`, `AutoCompletion.cpp:288-305`), never re-sorted.
    fn sort_completions(&self) -> bool {
        false
    }

    /// Notepad++'s list as it is: Zed's fuzzy filter would re-sort it by score. Each character
    /// typed asks again, as Notepad++ builds its list from the word typed.
    fn filter_completions(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests;
