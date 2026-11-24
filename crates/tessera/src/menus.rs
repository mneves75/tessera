//! The menu bar: Notepad++'s main menu (generated from `Notepad_plus.rc`, see `npp_core::menu`)
//! under the macOS application menu. A command Tessera does not perform yet stays visible and
//! disabled (docs/specs/rust-zed/spec.md, R5).

use crate::documents::EncodingCommand;
use editor::{Editor, actions as editor_actions};
use gpui::{
    Action, App, Menu, MenuItem, OsAction, PromptLevel, SharedString, SystemMenuType, TaskExt as _,
    Window, actions,
};
use npp_core::doc::{Eol, UniMode};
use npp_core::formats::langs::LangType;
use npp_core::formats::native_lang::{self, NativeLang};
use npp_core::lang_menu::{self, Pick};
use npp_core::menu::{CommandId, MAIN_MENU, MenuEntry, WINDOW_MRU_MAX, window_menu_label};
use npp_core::menu_state;
use workspace::notifications::{DetachAndPromptErr as _, NotifyTaskExt as _};
use workspace::{NewFile, Save, SaveAs, SaveIntent, Workspace, pane};

actions!(
    tessera,
    [
        /// Shows the version and licence.
        About,
        /// Links `tessera` to the command-line tool where the user picks (MAC-CLI-1).
        InstallCommandLineTool,
        /// Hides Tessera.
        Hide,
        /// Hides every other application.
        HideOthers,
        /// Shows every application.
        ShowAll,
        /// Quits Tessera, asking about unsaved documents first.
        Quit,
        /// Opens or focuses the AI panel.
        ToggleAiPanel,
        /// Saves every unsaved document and names the first one that cannot be saved.
        SaveAllDocuments,
    ]
);

/// A Notepad++ command that Tessera performs itself (no Zed action matches it).
#[derive(Clone, Debug, PartialEq, gpui::Action)]
#[action(namespace = tessera, no_json, no_register)]
pub struct NppCommand {
    pub id: CommandId,
}

/// A Notepad++ command that needs search results (Next and Previous Search Result): its own
/// action type, which the workspace handles only while the results panel holds a search
/// (`crate::results::register`), so its menu item is disabled before the first search.
#[derive(Clone, Debug, PartialEq, gpui::Action)]
#[action(namespace = tessera, no_json, no_register)]
pub struct NppOnResults {
    pub id: CommandId,
}

/// A Window menu document, by its position in the active pane: Notepad++'s
/// `IDM_WINDOW_MRU_FIRST` + `pos` (NppCommands.cpp:4408-4411).
#[derive(Clone, Debug, PartialEq, gpui::Action)]
#[action(namespace = tessera, no_json, no_register)]
pub struct NppWindowDocument {
    pub pos: usize,
}

/// A recent file of the File menu, by its position, newest first (`IDM_FILEMENU_LASTONE` + 1 +
/// its slot, `NppCommands.cpp:4302-4310`).
#[derive(Clone, Debug, PartialEq, gpui::Action)]
#[action(namespace = tessera, no_json, no_register)]
pub struct NppRecentFile {
    pub pos: usize,
}

/// What the menu bar shows that changes while Tessera runs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MenuState {
    /// The active pane's documents as the Window menu labels them.
    pub documents: Vec<String>,
    /// The active document's position.
    pub active: Option<usize>,
    /// Begin/End Select started in the active editor, and whether in column mode.
    pub begin_select: Option<bool>,
    /// The View Current File in commands whose browser is not installed, shown disabled.
    pub missing_browsers: Vec<&'static str>,
    /// Always on Top is set for the active window.
    pub always_on_top: bool,
    /// A macro is being recorded.
    pub recording: bool,
    /// The current macro has steps.
    pub has_macro: bool,
    /// View › Show Symbol's checks: Show Space and Tab, Show End of Line, Show All Characters,
    /// Show Non-Printing Characters, Show Control Characters & Unicode EOL, Show Wrap Symbol.
    pub symbols: [bool; 6],
    /// Both views are shown: the sync items need them (`checkSyncState`, Notepad_plus.cpp:2864-2866).
    pub two_views: bool,
    /// Synchronize Across Views, Vertical and Horizontal Scrolling's checks (VIEW-SYNC-1).
    pub sync: [bool; 3],
    /// Change history is off until the next session (`stopActionUntilNextSession`,
    /// `NppBigSwitch.cpp:3625`): its three Search items are greyed.
    pub change_history_stopped: bool,
    /// The active document is monitored (VIEW-MON-1, Notepad_plus.cpp:2810).
    pub monitoring: bool,
    /// The Language menu's item for the active document, checked (LANG-MENU-3).
    pub language: Option<u32>,
    /// The user-defined languages' names in load order, listed before "User-Defined", the
    /// Language menu's last item (LANG-MENU-2, `Notepad_plus.cpp:668-675`).
    pub udls: Vec<String>,
    /// The menus' language, `nativeLang.xml`'s (L10N-MENU-1); a switch rebuilds the menu bar.
    pub localization: &'static str,
    /// The running or stopped plugins' submenus (PLUG-MENU-1).
    pub plugins: Vec<crate::plugins::PluginMenu>,
    /// `shortcuts.xml`'s macros and Run commands, each `(folder, name)`, listed in the Macro and
    /// Run menus (`DynamicMenu`, `Notepad_plus.cpp:551-570`).
    pub macros: Vec<(String, String)>,
    pub run_commands: Vec<(String, String)>,
    /// The current recording was saved (`_recordingSaved`).
    pub macro_saved: bool,
    /// The recent files' labels, newest first, and whether they go in a submenu (FILE-RECENT-1).
    pub recent: Vec<String>,
    pub recent_in_submenu: bool,
    /// The Language menu's compact form and excluded languages (`langsExcluded`).
    pub language_shape: lang_menu::Shape,
    /// The active document's part (CMD-STATE-1, `npp_core::menu_state`): what greys the file,
    /// edit and EOL items and checks Read-Only, Word wrap and the encoding. `None` without an
    /// active document, which greys nothing.
    pub document: Option<menu_state::Document>,
    /// The panels and the Define your language dialog shown, by command (CMD-CHECK-1).
    pub panels: Vec<&'static str>,
    /// View › Show Symbol › Show Indent Guide (`indentGuideLine`, `Notepad_plus.cpp:5375`).
    pub indent_guide: bool,
}

impl MenuState {
    /// An item the state greys out: the macro items by the recording (`checkMacroState`,
    /// `Notepad_plus.cpp:2838-2846`), the sync items with one view (`checkSyncState`,
    /// `:2864-2866`), Change History's once it is off for the session
    /// (`NppBigSwitch.cpp:3655-3657`), and the document's (`npp_core::menu_state::greys`, CMD-STATE-1).
    pub(crate) fn greys(&self, name: &str) -> bool {
        match name {
            "IDM_MACRO_STARTRECORDINGMACRO" => self.recording,
            "IDM_MACRO_STOPRECORDINGMACRO" => !self.recording,
            "IDM_MACRO_PLAYBACKRECORDEDMACRO" => self.recording || !self.has_macro,
            // `Notepad_plus.cpp:2843-2845`.
            "IDM_MACRO_SAVECURRENTMACRO" => !self.has_macro || self.recording || self.macro_saved,
            "IDM_MACRO_RUNMULTIMACRODLG" => {
                !((self.has_macro && !self.recording) || !self.macros.is_empty())
            }
            "IDM_VIEW_ZOOM_SYNC" | "IDM_VIEW_SYNSCROLLV" | "IDM_VIEW_SYNSCROLLH" => !self.two_views,
            name if menu_state::CHANGE_HISTORY_ITEMS.contains(&name) => self.change_history_stopped,
            _ => self
                .document
                .as_ref()
                .is_some_and(|document| menu_state::greys(name, document)),
        }
    }

    /// Whether the item `id` carries its check mark, which the toolbar shows as a pressed button
    /// (`_toolBar.setCheck` beside each `checkMenuItem`; CMD-CHECK-1).
    pub(crate) fn checks(&self, id: CommandId) -> bool {
        let started = |column| self.begin_select == Some(column);
        match id.name {
            "IDM_EDIT_BEGINENDSELECT" => started(false),
            "IDM_EDIT_BEGINENDSELECT_COLUMNMODE" => started(true),
            "IDM_VIEW_ALWAYSONTOP" => self.always_on_top,
            "IDM_VIEW_TAB_SPACE" => self.symbols[0],
            "IDM_VIEW_EOL" => self.symbols[1],
            "IDM_VIEW_ALL_CHARACTERS" => self.symbols[2],
            "IDM_VIEW_NPC" => self.symbols[3],
            "IDM_VIEW_NPC_CCUNIEOL" => self.symbols[4],
            "IDM_VIEW_WRAP_SYMBOL" => self.symbols[5],
            "IDM_VIEW_INDENT_GUIDE" => self.indent_guide,
            "IDM_VIEW_ZOOM_SYNC" => self.sync[0],
            "IDM_VIEW_SYNSCROLLV" => self.sync[1],
            "IDM_VIEW_SYNSCROLLH" => self.sync[2],
            "IDM_VIEW_MONITORING" => self.monitoring,
            name if self.panels.contains(&name) => true,
            name => match self
                .document
                .as_ref()
                .and_then(|document| menu_state::checks(name, id.value, document))
            {
                Some(checked) => checked,
                None => self.language == Some(id.value),
            },
        }
    }
}

/// The menu state of a workspace window.
pub fn menu_state(workspace: &Workspace, cx: &App) -> MenuState {
    let pane = workspace.active_pane().read(cx);
    let documents: Vec<String> = pane
        .items()
        .take(WINDOW_MRU_MAX)
        .enumerate()
        .map(|(pos, item)| {
            window_menu_label(
                pos,
                &item.tab_content_text(0, cx),
                item_has_unsaved_edits(item.as_ref(), cx),
            )
        })
        .collect();
    let active = (!documents.is_empty()).then(|| pane.active_item_index());
    let begin_select = workspace
        .active_item_as::<Editor>(cx)
        .and_then(|editor| crate::commands::begin_select_mode(editor.entity_id(), cx));
    MenuState {
        documents,
        active,
        begin_select,
        missing_browsers: Vec::new(),
        always_on_top: false,
        recording: false,
        has_macro: false,
        symbols: [false, false, false, false, true, false],
        two_views: workspace.panes().len() >= 2,
        sync: [false; 3],
        change_history_stopped: false,
        monitoring: workspace
            .active_item_as::<Editor>(cx)
            .and_then(|editor| editor.read(cx).buffer().read(cx).as_singleton())
            .is_some_and(|buffer| crate::commands::monitored(buffer.entity_id(), cx)),
        language: None,
        udls: Vec::new(),
        localization: "",
        plugins: Vec::new(),
        macros: Vec::new(),
        run_commands: Vec::new(),
        macro_saved: false,
        recent: Vec::new(),
        recent_in_submenu: false,
        language_shape: language_shape(cx),
        document: document(workspace, cx),
        panels: shown_panels(workspace, cx),
        indent_guide: crate::preferences::view_field("indentGuideLine", cx) == "show",
    }
}

/// The active document's part of the state (CMD-STATE-1), read as `checkDocState`,
/// `checkUndoState` and `checkClipboard` read it (`Notepad_plus.cpp:2710-2836`).
fn document(workspace: &Workspace, cx: &App) -> Option<menu_state::Document> {
    let editor = workspace.active_item_as::<Editor>(cx)?;
    let buffer = editor.read(cx).buffer().read(cx).as_singleton();
    let file = buffer
        .as_ref()
        .and_then(|buffer| buffer.read(cx).file().cloned());
    let documents = crate::documents::global(cx);
    let format = buffer.as_ref().map(|buffer| {
        let (mode, eol, _) = crate::commands::document_format(buffer, cx);
        let page = documents
            .as_ref()
            .and_then(|documents| documents.format_of(buffer, cx))
            .and_then(|(format, _)| format?.code_page);
        (mode, eol, page)
    });
    let read_only = read_only(&editor, cx);
    Some(menu_state::Document {
        dirty: workspace
            .active_item(cx)
            .is_some_and(|item| item_has_unsaved_edits(item.as_ref(), cx)),
        any_dirty: workspace.panes().iter().any(|pane| {
            pane.read(cx)
                .items()
                .any(|item| item_has_unsaved_edits(item.as_ref(), cx))
        }),
        untitled: file.is_none(),
        exists: file
            .as_ref()
            .is_some_and(|file| matches!(file.disk_state(), language::DiskState::Present { .. })),
        inaccessible: buffer.as_ref().is_some_and(|buffer| {
            documents
                .as_ref()
                .is_some_and(|documents| documents.placeholder(buffer.entity_id()).is_some())
        }),
        monitored: buffer
            .as_ref()
            .is_some_and(|buffer| crate::commands::monitored(buffer.entity_id(), cx)),
        read_only,
        saving_forbidden: crate::command_line::saving_forbidden(cx),
        eol: format.map(|(_, eol, _)| eol),
        encoding: format.and_then(|(mode, _, page)| {
            let set = page.and_then(|page| {
                (menu_state::IDM_FORMAT_ENCODE..=menu_state::IDM_FORMAT_ENCODE_END).find(|&value| {
                    crate::documents::character_set(value)
                        .is_some_and(|set| set.number() == page.number())
                })
            });
            menu_state::encoding_item(mode, set)
        }),
        editor: editor_part(&editor, !read_only && pasteboard_has_text(cx), cx),
    })
}

/// Edit › Read-Only, as the tab menu reads it (VIEW-TABCM-1): Zed keeps one read-only flag.
fn read_only(editor: &gpui::Entity<Editor>, cx: &App) -> bool {
    let editor = editor.read(cx);
    editor.read_only(cx)
        || editor
            .buffer()
            .read(cx)
            .as_singleton()
            .is_some_and(|buffer| buffer.read(cx).capability() != language::Capability::ReadWrite)
}

/// The part of the state the caret, the selection and the edits change (`SCN_UPDATEUI`), with
/// Paste's `can_paste`, which [`watch_selections`] carries over rather than asks the pasteboard
/// on every caret move, unless the pasteboard's change count moved.
fn editor_part(editor: &gpui::Entity<Editor>, can_paste: bool, cx: &App) -> menu_state::Editor {
    let read = editor.read(cx);
    let buffer = read.buffer().read(cx).as_singleton();
    let history = |redo: bool| {
        buffer.as_ref().is_some_and(|buffer| {
            let buffer = buffer.read(cx);
            if redo {
                buffer.peek_redo_stack().is_some()
            } else {
                buffer.peek_undo_stack().is_some()
            }
        })
    };
    let brace_allowed = buffer.as_ref().is_none_or(|buffer| {
        crate::documents::large_file::allows(
            buffer.entity_id(),
            crate::documents::Documents::allow_brace_match,
            cx,
        )
    });
    menu_state::Editor {
        selection: !nothing_selected(read, cx),
        line_copy_cut: line_copy_cut(cx),
        can_paste,
        can_undo: history(false),
        can_redo: history(true),
        wrapped: !matches!(read.soft_wrap_mode(cx), editor::SoftWrap::None),
        brace_matched: brace_allowed && crate::matching::matched(editor.entity_id(), cx),
    }
}

/// Whether the pasteboard holds text (`IsClipboardFormatAvailable(CF_UNICODETEXT)`), asked of
/// its types, never its contents.
#[cfg(not(test))]
fn pasteboard_has_text(_: &App) -> bool {
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    objc2::rc::autoreleasepool(|_| {
        // SAFETY: `+[NSPasteboard generalPasteboard]` takes no argument and returns the shared
        // pasteboard; `stringWithUTF8String:` copies a NUL-terminated UTF-8 string;
        // `arrayWithObject:` takes a non-nil object; `availableTypeFromArray:` takes an NSArray
        // of type strings and returns one of them or nil. The autoreleased objects live in the pool.
        unsafe {
            let pasteboard: *mut AnyObject = msg_send![class!(NSPasteboard), generalPasteboard];
            if pasteboard.is_null() {
                return false;
            }
            let kind: *mut AnyObject = msg_send![class!(NSString), stringWithUTF8String: c"public.utf8-plain-text".as_ptr()];
            if kind.is_null() {
                return false;
            }
            let kinds: *mut AnyObject = msg_send![class!(NSArray), arrayWithObject: kind];
            let found: *mut AnyObject = msg_send![pasteboard, availableTypeFromArray: kinds];
            !found.is_null()
        }
    })
}

/// GPUI's test platform keeps its own clipboard.
#[cfg(test)]
fn pasteboard_has_text(cx: &App) -> bool {
    cx.read_from_clipboard()
        .is_some_and(|item| item.text().is_some())
}

/// The pasteboard's `changeCount`, which any application's copy raises: macOS sends no
/// `WM_CLIPBOARDUPDATE`, so the caret path compares it, an integer read, before it asks the types
/// again.
#[cfg(not(test))]
fn pasteboard_change_count(_: &App) -> isize {
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    // SAFETY: `+[NSPasteboard generalPasteboard]` takes no argument and returns the shared
    // pasteboard or nil; `changeCount` takes none and returns an NSInteger.
    unsafe {
        let pasteboard: *mut AnyObject = msg_send![class!(NSPasteboard), generalPasteboard];
        if pasteboard.is_null() {
            return 0;
        }
        msg_send![pasteboard, changeCount]
    }
}

/// GPUI's test clipboard keeps no change count; its text stands in for one.
#[cfg(test)]
fn pasteboard_change_count(cx: &App) -> isize {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    cx.read_from_clipboard()
        .and_then(|item| item.text())
        .hash(&mut hasher);
    hasher.finish() as isize
}

/// The panels shown in `workspace`'s window and the Define your language dialog, by command
/// (`checkMenuItem` on each panel's command, `NppCommands.cpp:1102-1300`, `NppBigSwitch.cpp:477`,
/// `Notepad_plus.cpp:871`).
fn shown_panels(workspace: &Workspace, cx: &App) -> Vec<&'static str> {
    use crate::panels::{self, is_shown};
    let panels = [
        (
            "IDM_VIEW_FUNC_LIST",
            is_shown::<panels::function_list::FunctionListPanel>(workspace, cx),
        ),
        (
            "IDM_VIEW_DOCLIST",
            is_shown::<panels::document_list::DocumentListPanel>(workspace, cx),
        ),
        (
            "IDM_EDIT_CLIPBOARDHISTORY_PANEL",
            is_shown::<panels::clipboard_history::ClipboardHistoryPanel>(workspace, cx),
        ),
        (
            "IDM_EDIT_CHAR_PANEL",
            is_shown::<panels::char_panel::CharacterPanel>(workspace, cx),
        ),
        (
            "IDM_VIEW_PROJECT_PANEL_1",
            is_shown::<panels::project::ProjectPanel<1>>(workspace, cx),
        ),
        (
            "IDM_VIEW_PROJECT_PANEL_2",
            is_shown::<panels::project::ProjectPanel<2>>(workspace, cx),
        ),
        (
            "IDM_VIEW_PROJECT_PANEL_3",
            is_shown::<panels::project::ProjectPanel<3>>(workspace, cx),
        ),
        (
            "IDM_VIEW_FILEBROWSER",
            is_shown::<panels::folder_workspace::FolderPanel>(workspace, cx),
        ),
        ("IDM_VIEW_DOC_MAP", panels::document_map::is_shown(cx)),
        (
            "IDM_LANG_USER_DLG",
            workspace
                .active_modal::<crate::udl_dialog::UdlDialog>(cx)
                .is_some(),
        ),
    ];
    panels
        .into_iter()
        .filter_map(|(name, shown)| shown.then_some(name))
        .collect()
}

/// Every selection of `editor` is empty, as `edit_keys`'s Cut and Copy guard reads it.
fn nothing_selected(editor: &Editor, cx: &App) -> bool {
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let selections = &editor.selections;
    !selections.line_mode()
        && selections
            .disjoint_anchors()
            .iter()
            .chain(selections.pending_anchor())
            .all(|selection| selection.start.cmp(&selection.end, &snapshot).is_eq())
}

/// `ScintillaPrimaryView lineCopyCutWithoutSelection` (EDIT-LINECOPY-1), on by default.
fn line_copy_cut(cx: &App) -> bool {
    crate::preferences::view_field("lineCopyCutWithoutSelection", cx) != "no"
}

/// The state the menu bar was last built from, with how many times the state was gathered and
/// the bar built, which the tests count.
pub(crate) struct ShownMenus {
    state: MenuState,
    /// The pasteboard's change count when Paste's state was last read.
    pasteboard: isize,
    gathered: usize,
    built: usize,
}

impl gpui::Global for ShownMenus {}

/// The state the menu bar was last built from.
pub(crate) fn shown(cx: &App) -> Option<&MenuState> {
    cx.try_global::<ShownMenus>().map(|shown| &shown.state)
}

/// Rebuilds the menu bar from the active window once the current update is over, when what it
/// shows changed. GPUI fixes check marks and labels at `set_menus`
/// (`Z/gpui_macos/src/platform.rs:346`), so every change of tabs, titles, dirty flags or Begin/End
/// Select comes through here.
pub fn refresh(cx: &mut App) {
    cx.defer(|cx| {
        let pasteboard = pasteboard_change_count(cx);
        let active = cx.active_window();
        let state = active
            .and_then(|window| window.downcast::<workspace::MultiWorkspace>())
            .and_then(|window| window.read(cx).ok())
            .map(|multi| {
                let workspace = multi.workspace().read(cx);
                let buffer = workspace
                    .active_item_as::<Editor>(cx)
                    .and_then(|editor| editor.read(cx).buffer().read(cx).as_singleton())
                    .map(|buffer| buffer.entity_id());
                (menu_state(workspace, cx), buffer)
            })
            .map(|(mut state, buffer)| {
                state.missing_browsers = crate::commands::missing_browsers();
                state.always_on_top = active
                    .is_some_and(|window| crate::commands::always_on_top(window.window_id(), cx));
                state.sync = active.map_or([false; 3], |window| {
                    crate::commands::sync_checks(window.window_id(), cx)
                });
                state.recording = crate::commands::recording(cx);
                state.change_history_stopped = crate::commands::change_history_stopped(cx);
                state.has_macro = crate::commands::has_macro(cx);
                state.symbols = [
                    crate::commands::space_and_tab_shown(cx),
                    crate::commands::end_of_line_shown(cx),
                    crate::commands::all_characters_shown(cx),
                    crate::commands::npc_shown(),
                    crate::commands::cc_uni_eol_shown(),
                    crate::commands::wrap_symbol_shown(),
                ];
                (state.udls, state.language) = crate::highlight::language_menu(buffer, cx);
                state
            })
            .unwrap_or_default();
        let localization = cx.try_global::<crate::localization::Localization>();
        let mut state = state;
        state.localization = localization.map_or("", |l| l.language());
        state.plugins = crate::plugins::menus(cx);
        let saved = crate::user_shortcuts::shortcuts(cx);
        state.macros = saved
            .macros
            .iter()
            .map(|m| (m.folder.clone(), m.name.clone()))
            .collect();
        state.run_commands = saved
            .user_commands
            .iter()
            .map(|c| (c.folder.clone(), c.name.clone()))
            .collect();
        state.macro_saved = crate::commands::macro_saved(cx);
        (state.recent, state.recent_in_submenu) = crate::recent::menu(cx);
        let (gathered, built) = cx
            .try_global::<ShownMenus>()
            .map_or((0, 0), |shown| (shown.gathered, shown.built));
        if cx
            .try_global::<ShownMenus>()
            .is_some_and(|shown| shown.state == state)
        {
            let shown = cx.global_mut::<ShownMenus>();
            shown.gathered += 1;
            shown.pasteboard = pasteboard;
            return;
        }
        let lang = localization.and_then(|l| l.translation());
        cx.set_menus(app_menus(&state, lang));
        cx.set_global(ShownMenus {
            state,
            pasteboard,
            gathered: gathered + 1,
            built: built + 1,
        });
    });
}

/// The Language menu's shape from `config.xml`'s `langsExcluded` (`Parameters.cpp:6575-6712`).
pub(crate) fn language_shape(cx: &App) -> lang_menu::Shape {
    let Some(config) = cx
        .try_global::<crate::preferences::Preferences>()
        .map(|preferences| &preferences.config)
    else {
        return lang_menu::Shape::default();
    };
    let mut groups = [0u8; 13];
    for (index, group) in groups.iter_mut().enumerate() {
        *group = config
            .value("langsExcluded", Some(&format!("gr{index}")))
            .and_then(|value| value.parse().ok())
            .unwrap_or(0);
    }
    let compact = config.value("langsExcluded", Some("langMenuCompact")) != Some("no");
    lang_menu::Shape::new(groups, compact)
}

/// The Language menu as `shape` has it: without the excluded languages' items, and, compact,
/// without the letter submenus left empty (`Notepad_plus.cpp:637-660`).
fn shape_language_menu(items: Vec<MenuItem>, shape: &lang_menu::Shape) -> Vec<MenuItem> {
    items
        .into_iter()
        .filter_map(|item| match item {
            MenuItem::Action { ref action, .. }
                if action
                    .as_any()
                    .downcast_ref::<NppCommand>()
                    .is_some_and(|command| shape.excludes(command.id.value)) =>
            {
                None
            }
            MenuItem::Submenu(mut menu) => {
                let had_items = !menu.items.is_empty();
                menu.items = shape_language_menu(menu.items, shape);
                (!(shape.compact && had_items && menu.items.is_empty()))
                    .then_some(MenuItem::Submenu(menu))
            }
            other => Some(other),
        })
        .collect()
}

/// Rebuilds the menus whenever a workspace's tabs, panes, docks or active document change, or its
/// window becomes active (buffer activation, `Notepad_plus::activateBuffer`'s `checkDocState`,
/// `Notepad_plus.cpp:7043`).
pub fn watch(workspace: &mut Workspace, window: &mut Window, cx: &mut gpui::Context<Workspace>) {
    for pane in workspace.panes().to_vec() {
        cx.observe(&pane, |_, _, cx| refresh(cx)).detach();
    }
    for dock in workspace.all_docks().map(|dock| dock.clone()) {
        cx.observe(&dock, |_, _, cx| refresh(cx)).detach();
    }
    cx.subscribe(&cx.entity(), |_, _, event: &workspace::Event, cx| {
        if let workspace::Event::PaneAdded(pane) = event {
            cx.observe(pane, |_, _, cx| refresh(cx)).detach();
        }
        refresh(cx);
    })
    .detach();
    cx.observe_window_activation(window, |_, _, cx| refresh(cx))
        .detach();
}

/// Follows each full editor as Notepad++ follows its views: a caret move, a selection or an edit
/// (`SCN_UPDATEUI`, `checkClipboard` and `checkUndoState`, `NppBigSwitch.cpp:2470-2474`) rebuilds
/// the menu bar only when the active editor's part of the state changed, read alone, never the
/// whole state (review 6); a save, the dirty flag, the read-only flag and the file
/// (`checkDocState`, `NppIO.cpp:1898`, `Notepad_plus.cpp:6944`) rebuild it whole. Define your
/// language's dialog, closing, unchecks its item (`NppBigSwitch.cpp:477`).
pub fn watch_selections(cx: &mut App) {
    cx.observe_new(
        |editor: &mut Editor, window, cx: &mut gpui::Context<Editor>| {
            if !editor.mode().is_full() || window.is_none() {
                return;
            }
            cx.subscribe(
                &cx.entity(),
                |_, editor, event: &editor::EditorEvent, cx| {
                    use editor::EditorEvent as E;
                    match event {
                        E::SelectionsChanged { .. }
                        | E::BufferEdited
                        | E::Edited { .. }
                        | E::TransactionUndone { .. } => editor_changed(editor, cx),
                        E::DirtyChanged
                        | E::Saved
                        | E::CapabilityChanged
                        | E::TitleChanged
                        | E::FileHandleChanged => refresh(cx),
                        _ => {}
                    }
                },
            )
            .detach();
        },
    )
    .detach();
    cx.observe_new(
        |_: &mut crate::udl_dialog::UdlDialog,
         _,
         cx: &mut gpui::Context<crate::udl_dialog::UdlDialog>| {
            cx.subscribe_self(|_, _: &gpui::DismissEvent, cx| refresh(cx))
                .detach();
        },
    )
    .detach();
}

/// [`watch_selections`]' caret path: once the event's effects are done, `editor`, when it is the
/// front window's active editor, is read alone and compared with the shown state. The brace scan
/// calls it too when its match changes (`matching::matched`), as it may finish after this read.
pub(crate) fn editor_changed(editor: gpui::Entity<Editor>, cx: &mut App) {
    cx.defer(move |cx| {
        let Some(document) = shown(cx).and_then(|state| state.document) else {
            return refresh(cx);
        };
        let active = cx
            .active_window()
            .and_then(|window| window.downcast::<workspace::MultiWorkspace>())
            .and_then(|window| window.read(cx).ok())
            .and_then(|multi| multi.workspace().read(cx).active_item_as::<Editor>(cx));
        if active.as_ref() != Some(&editor) {
            return;
        }
        // `checkClipboard` asks for the clipboard's text on every `SCN_UPDATEUI`
        // (`Notepad_plus.cpp:2732`): the types again only after a copy, here or elsewhere.
        let pasteboard = pasteboard_change_count(cx);
        let can_paste = if cx.global::<ShownMenus>().pasteboard == pasteboard {
            document.editor.can_paste
        } else {
            cx.global_mut::<ShownMenus>().pasteboard = pasteboard;
            !document.read_only && pasteboard_has_text(cx)
        };
        let part = editor_part(&editor, can_paste, cx);
        if part != document.editor {
            refresh(cx);
        }
    });
}

/// A Notepad++ command Tessera does not perform yet. Nothing handles it, and that is what shows its
/// item disabled: GPUI's `validateMenuItem:` enables an item while its action type has a handler,
/// whatever the item's `disabled` flag says.
#[derive(Clone, Debug, PartialEq, gpui::Action)]
#[action(namespace = tessera, no_json, no_register)]
pub struct NppMissing {
    pub id: CommandId,
}

/// Labels that name the running application; the product name never contains "Notepad++".
pub(crate) fn label(entry_label: &'static str) -> &'static str {
    match entry_label {
        "About Notepad++" => "About Tessera",
        "Update Notepad++" => "Update Tessera",
        "Read-Only in Notepad++" => "Read-Only in Tessera",
        "IE" => "Browser",
        other => other,
    }
}

/// Where the sub view opens (`ScintillaViewsSplitter`, `Parameters.cpp:6353-6367`, used at
/// `Notepad_plus.cpp:500-504`): beside the main view for `vertical` (the splitter), below it for
/// `horizontal`.
pub(crate) fn split_direction(cx: &gpui::App) -> workspace::SplitDirection {
    let horizontal = cx
        .try_global::<crate::preferences::Preferences>()
        .and_then(|preferences| preferences.config.value("ScintillaViewsSplitter", None))
        == Some("horizontal");
    if horizontal {
        workspace::SplitDirection::Down
    } else {
        workspace::SplitDirection::Right
    }
}

/// The Zed action that performs a Notepad++ command as Notepad++ does, when there is one.
pub(crate) fn zed_action(name: &str) -> Option<(Box<dyn Action>, Option<OsAction>)> {
    let plain = |action: Box<dyn Action>| Some((action, None));
    match name {
        "IDM_FILE_NEW" => plain(Box::new(NewFile)),
        "IDM_FILE_SAVE" => plain(Box::new(Save { save_intent: None })),
        "IDM_FILE_SAVEAS" => plain(Box::new(SaveAs)),
        "IDM_FILE_SAVEALL" => plain(Box::new(SaveAllDocuments)),
        "IDM_FILE_EXIT" => plain(Box::new(Quit)),
        "IDM_EDIT_UNDO" => Some((Box::new(editor_actions::Undo), Some(OsAction::Undo))),
        "IDM_EDIT_REDO" => Some((Box::new(editor_actions::Redo), Some(OsAction::Redo))),
        "IDM_EDIT_CUT" => Some((Box::new(editor_actions::Cut), Some(OsAction::Cut))),
        "IDM_EDIT_COPY" => Some((Box::new(editor_actions::Copy), Some(OsAction::Copy))),
        "IDM_EDIT_PASTE" => Some((Box::new(editor_actions::Paste), Some(OsAction::Paste))),
        "IDM_EDIT_DELETE" => plain(Box::new(editor_actions::Delete)),
        "IDM_EDIT_SELECTALL" => Some((
            Box::new(editor_actions::SelectAll),
            Some(OsAction::SelectAll),
        )),
        "IDM_SEARCH_GOTOLINE" => plain(Box::new(editor_actions::ToggleGoToLine)),
        "IDM_VIEW_WRAP" => plain(Box::new(editor_actions::ToggleSoftWrap)),
        "IDM_VIEW_ZOOMIN" => plain(Box::new(zed_actions::IncreaseBufferFontSize {
            persist: false,
        })),
        "IDM_VIEW_ZOOMOUT" => plain(Box::new(zed_actions::DecreaseBufferFontSize {
            persist: false,
        })),
        "IDM_VIEW_ZOOMRESTORE" => plain(Box::new(zed_actions::ResetBufferFontSize {
            persist: false,
        })),
        "IDM_ABOUT" => plain(Box::new(About)),
        // The command wave's ZED rows (docs/specs/command-wave/map.md): each cites its
        // NppCommands.cpp line there, with what still differs.
        "IDM_FILE_OPEN_FOLDER" => plain(Box::new(zed_actions::editor::RevealInFileManager)),
        "IDM_FILE_CLOSEALL_BUT_CURRENT" => plain(Box::new(workspace::CloseInactiveTabsAndPanes {
            save_intent: None,
        })),
        "IDM_FILE_CLOSEALL_TOLEFT" => {
            plain(Box::new(pane::CloseItemsToTheLeft { close_pinned: true }))
        }
        "IDM_FILE_CLOSEALL_TORIGHT" => {
            plain(Box::new(pane::CloseItemsToTheRight { close_pinned: true }))
        }
        "IDM_FILE_CLOSEALL_UNCHANGED" => {
            plain(Box::new(pane::CloseCleanItems { close_pinned: true }))
        }
        "IDM_EDIT_FULLPATHTOCLIP" => plain(Box::new(zed_actions::workspace::CopyPath)),
        "IDM_EDIT_FILENAMETOCLIP" => plain(Box::new(editor_actions::CopyFileName)),
        "IDM_EDIT_AUTOCOMPLETE_CURRENTFILE" => plain(Box::new(editor_actions::ShowWordCompletions)),
        "IDM_EDIT_OPENSELECTEDFILETOEDIT" => plain(Box::new(editor_actions::OpenSelectedFilename)),
        "IDM_EDIT_MULTISELECTUNDO" => plain(Box::new(editor_actions::UndoSelection)),
        "IDM_EDIT_TOGGLEREADONLY" => plain(Box::new(workspace::ToggleReadOnlyFile)),
        "IDM_SEARCH_TOGGLE_BOOKMARK" => plain(Box::new(editor_actions::ToggleBookmark)),
        "IDM_SEARCH_NEXT_BOOKMARK" => plain(Box::new(editor_actions::GoToNextBookmark)),
        "IDM_SEARCH_PREV_BOOKMARK" => plain(Box::new(editor_actions::GoToPreviousBookmark)),
        "IDM_VIEW_TAB1" | "IDM_VIEW_TAB_START" => plain(Box::new(pane::ActivateItem(0))),
        "IDM_VIEW_TAB2" => plain(Box::new(pane::ActivateItem(1))),
        "IDM_VIEW_TAB3" => plain(Box::new(pane::ActivateItem(2))),
        "IDM_VIEW_TAB4" => plain(Box::new(pane::ActivateItem(3))),
        "IDM_VIEW_TAB5" => plain(Box::new(pane::ActivateItem(4))),
        "IDM_VIEW_TAB6" => plain(Box::new(pane::ActivateItem(5))),
        "IDM_VIEW_TAB7" => plain(Box::new(pane::ActivateItem(6))),
        "IDM_VIEW_TAB8" => plain(Box::new(pane::ActivateItem(7))),
        "IDM_VIEW_TAB9" => plain(Box::new(pane::ActivateItem(8))),
        "IDM_VIEW_TAB_END" => plain(Box::new(pane::ActivateLastItem)),
        "IDM_VIEW_TAB_NEXT" => plain(Box::new(pane::ActivateNextItem { wrap_around: true })),
        "IDM_VIEW_TAB_PREV" => plain(Box::new(pane::ActivatePreviousItem { wrap_around: true })),
        "IDM_VIEW_TAB_MOVEFORWARD" => plain(Box::new(pane::SwapItemRight)),
        "IDM_VIEW_TAB_MOVEBACKWARD" => plain(Box::new(pane::SwapItemLeft)),
        "IDM_VIEW_SWITCHTO_OTHER_VIEW" => plain(Box::new(workspace::ActivateNextPane)),
        "IDM_VIEW_FOLDALL" => plain(Box::new(editor_actions::FoldAll)),
        "IDM_VIEW_UNFOLDALL" => plain(Box::new(editor_actions::UnfoldAll)),
        "IDM_VIEW_FOLD_1" => plain(Box::new(editor_actions::FoldAtLevel1)),
        "IDM_VIEW_FOLD_2" => plain(Box::new(editor_actions::FoldAtLevel2)),
        "IDM_VIEW_FOLD_3" => plain(Box::new(editor_actions::FoldAtLevel3)),
        "IDM_VIEW_FOLD_4" => plain(Box::new(editor_actions::FoldAtLevel4)),
        "IDM_VIEW_FOLD_5" => plain(Box::new(editor_actions::FoldAtLevel5)),
        "IDM_VIEW_FOLD_6" => plain(Box::new(editor_actions::FoldAtLevel6)),
        "IDM_VIEW_FOLD_7" => plain(Box::new(editor_actions::FoldAtLevel7)),
        "IDM_VIEW_FOLD_8" => plain(Box::new(editor_actions::FoldAtLevel8)),
        _ => None,
    }
}

pub(crate) fn zed_performs(name: &str) -> bool {
    zed_action(name).is_some()
}

/// The action the menu item of `name` carries, as `menu_items` builds it: `NppCommand` for
/// every performed command (CMD-FUNNEL-1).
#[cfg(test)]
pub(crate) fn menu_action(name: &str) -> Box<dyn Action> {
    let (_, _, id) = npp_core::menu::commands()
        .into_iter()
        .find(|(_, _, id)| id.name == name)
        .expect("a menu command");
    Box::new(NppCommand { id })
}

/// The line ending or encoding a Notepad++ format command sets.
#[derive(Debug, PartialEq)]
enum Conversion {
    /// Edit > EOL Conversion (`NppCommands.cpp:2974-2992`).
    Eol(Eol),
    /// The Encoding menu (ENC-MENU-1).
    Encoding(EncodingCommand),
}

fn conversion(name: &str, value: u32) -> Option<Conversion> {
    use EncodingCommand::{ConvertTo, EncodeIn};
    let encoding = |command| Some(Conversion::Encoding(command));
    match name {
        "IDM_FORMAT_TODOS" => Some(Conversion::Eol(Eol::Windows)),
        "IDM_FORMAT_TOUNIX" => Some(Conversion::Eol(Eol::Unix)),
        "IDM_FORMAT_TOMAC" => Some(Conversion::Eol(Eol::Mac)),
        // ENC-SYS-1 (CFG-DEV): ANSI is this Mac's Windows code page, read as a character set.
        "IDM_FORMAT_ANSI" => encoding(EncodingCommand::CharacterSet(
            crate::documents::ansi_code_page(),
        )),
        "IDM_FORMAT_CONV2_ANSI" => encoding(EncodingCommand::ConvertToAnsi(
            crate::documents::ansi_code_page(),
        )),
        "IDM_FORMAT_AS_UTF_8" => encoding(EncodeIn(UniMode::Utf8NoBom)),
        "IDM_FORMAT_UTF_8" => encoding(EncodeIn(UniMode::Utf8)),
        "IDM_FORMAT_UTF_16BE" => encoding(EncodeIn(UniMode::Utf16Be)),
        "IDM_FORMAT_UTF_16LE" => encoding(EncodeIn(UniMode::Utf16Le)),
        "IDM_FORMAT_CONV2_AS_UTF_8" => encoding(ConvertTo(UniMode::Utf8NoBom)),
        "IDM_FORMAT_CONV2_UTF_8" => encoding(ConvertTo(UniMode::Utf8)),
        "IDM_FORMAT_CONV2_UTF_16BE" => encoding(ConvertTo(UniMode::Utf16Be)),
        "IDM_FORMAT_CONV2_UTF_16LE" => encoding(ConvertTo(UniMode::Utf16Le)),
        _ => crate::documents::character_set(value)
            .and_then(|page| encoding(EncodingCommand::CharacterSet(page))),
    }
}

/// What a Notepad++ command does in Tessera today.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Coverage {
    /// A Zed action performs it.
    Zed,
    /// Tessera's own handler performs it.
    Tessera,
    /// Shown disabled.
    Missing,
}

pub fn coverage(id: CommandId) -> Coverage {
    if zed_action(id.name).is_some() {
        Coverage::Zed
    } else if performs_own(id) {
        Coverage::Tessera
    } else {
        Coverage::Missing
    }
}

/// What performing a command reaches (ADR 0021).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reach {
    /// Only the editor and its open documents: `tessera-cli run` performs it.
    Editor,
    /// The disk, the clipboard, a directory listing, another program or the network: `run`
    /// refuses it.
    Outside,
}

/// The Zed-performed commands whose action reaches past the editor: a save, the clipboard, a file
/// under the caret, Finder, and Exit, which writes the session, the snapshots and `config.xml`
/// with no one asked (final review 7).
const ZED_REACHES_OUT: &[&str] = &[
    "IDM_FILE_EXIT",
    "IDM_FILE_SAVE",
    "IDM_FILE_SAVEAS",
    "IDM_FILE_SAVEALL",
    "IDM_EDIT_CUT",
    "IDM_EDIT_COPY",
    "IDM_EDIT_PASTE",
    "IDM_EDIT_FULLPATHTOCLIP",
    "IDM_EDIT_FILENAMETOCLIP",
    "IDM_EDIT_OPENSELECTEDFILETOEDIT",
    "IDM_FILE_OPEN_FOLDER",
];

/// The Zed-performed commands whose action acts only on the editor and its open documents.
/// Closing is counted here: its only disk write is the user's own answer to the unsaved-work
/// question.
const ZED_STAYS_IN: &[&str] = &[
    "IDM_FILE_NEW",
    "IDM_EDIT_UNDO",
    "IDM_EDIT_REDO",
    "IDM_EDIT_DELETE",
    "IDM_EDIT_SELECTALL",
    "IDM_SEARCH_GOTOLINE",
    "IDM_VIEW_WRAP",
    "IDM_VIEW_ZOOMIN",
    "IDM_VIEW_ZOOMOUT",
    "IDM_VIEW_ZOOMRESTORE",
    "IDM_ABOUT",
    "IDM_FILE_CLOSEALL_BUT_CURRENT",
    "IDM_FILE_CLOSEALL_TOLEFT",
    "IDM_FILE_CLOSEALL_TORIGHT",
    "IDM_FILE_CLOSEALL_UNCHANGED",
    "IDM_EDIT_AUTOCOMPLETE_CURRENTFILE",
    "IDM_EDIT_MULTISELECTUNDO",
    "IDM_EDIT_TOGGLEREADONLY",
    "IDM_SEARCH_TOGGLE_BOOKMARK",
    "IDM_SEARCH_NEXT_BOOKMARK",
    "IDM_SEARCH_PREV_BOOKMARK",
    "IDM_VIEW_TAB1",
    "IDM_VIEW_TAB_START",
    "IDM_VIEW_TAB2",
    "IDM_VIEW_TAB3",
    "IDM_VIEW_TAB4",
    "IDM_VIEW_TAB5",
    "IDM_VIEW_TAB6",
    "IDM_VIEW_TAB7",
    "IDM_VIEW_TAB8",
    "IDM_VIEW_TAB9",
    "IDM_VIEW_TAB_END",
    "IDM_VIEW_TAB_NEXT",
    "IDM_VIEW_TAB_PREV",
    "IDM_VIEW_TAB_MOVEFORWARD",
    "IDM_VIEW_TAB_MOVEBACKWARD",
    "IDM_VIEW_SWITCHTO_OTHER_VIEW",
    "IDM_VIEW_FOLDALL",
    "IDM_VIEW_UNFOLDALL",
    "IDM_VIEW_FOLD_1",
    "IDM_VIEW_FOLD_2",
    "IDM_VIEW_FOLD_3",
    "IDM_VIEW_FOLD_4",
    "IDM_VIEW_FOLD_5",
    "IDM_VIEW_FOLD_6",
    "IDM_VIEW_FOLD_7",
    "IDM_VIEW_FOLD_8",
];

/// What performing `id` reaches (ADR 0021), read off what performs it: the Zed lists above, the
/// module handler's own lists (`commands::reach`), and each path of [`perform_own`]. `None` means
/// a performed command nobody classified, which a test forbids; `tessera-cli run` refuses it.
pub(crate) fn reach(id: CommandId) -> Option<Reach> {
    if zed_action(id.name).is_some() {
        return if ZED_REACHES_OUT.contains(&id.name) {
            Some(Reach::Outside)
        } else if ZED_STAYS_IN.contains(&id.name) {
            Some(Reach::Editor)
        } else {
            None
        };
    }
    if let Some(reach) = crate::commands::reach(id.name) {
        return Some(reach);
    }
    // A saved macro or Run command does what its steps or program do; the Mapper writes
    // shortcuts.xml.
    if SAVED.contains(&id.name) {
        return Some(Reach::Outside);
    }
    match id.name {
        "IDM_WINDOW_MRU_FIRST" => return Some(Reach::Editor),
        // File > Open's panel and the theme importer read files the user picks.
        "IDM_FILE_OPEN" | "IDM_SETTING_IMPORTSTYLETHEMES" => return Some(Reach::Outside),
        _ => {}
    }
    // Setting the document's language.
    if lang_menu::pick(id.value).is_some() {
        return Some(Reach::Editor);
    }
    match conversion(id.name, id.value)? {
        Conversion::Eol(_)
        | Conversion::Encoding(EncodingCommand::ConvertTo(_) | EncodingCommand::ConvertToAnsi(_)) => {
            Some(Reach::Editor)
        }
        // Reads the file again.
        Conversion::Encoding(EncodingCommand::EncodeIn(_) | EncodingCommand::CharacterSet(_)) => {
            Some(Reach::Outside)
        }
    }
}

/// A menu label: the localization file's, as a macOS label naming Tessera, else the
/// resource's (L10N-MENU-1).
fn text(english: &'static str, translated: Option<&str>) -> SharedString {
    match translated {
        Some(name) => rename_app(&native_lang::plain(name)).into(),
        None => label(english).into(),
    }
}

/// Text from Notepad++ (a translation, a message box) as Tessera shows it: the product name never
/// contains "Notepad++".
pub(crate) fn rename_app(text: &str) -> String {
    text.replace("Notepad++", "Tessera")
}

/// The items of `entries`, the menu at position `at` (`MenuPosition`), as `state` shows it, with
/// the labels of `lang` (L10N-MENU-1).
fn menu_items(
    entries: &'static [MenuEntry],
    state: &MenuState,
    lang: Option<&NativeLang>,
    at: &[i32],
) -> Vec<MenuItem> {
    let mut items = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        match entry {
            MenuEntry::Separator => items.push(MenuItem::separator()),
            MenuEntry::Popup(name, entries) => {
                let mut path = at.to_vec();
                path.push(index as i32);
                let position = |i: usize| path.get(i).copied().unwrap_or(-1);
                let translated = native_lang::sub_menu_id(position(0), position(1), position(2))
                    .and_then(|id| lang?.sub_entry(id));
                items.push(MenuItem::submenu(
                    Menu::new(text(name, translated))
                        .items(menu_items(entries, state, lang, &path)),
                ))
            }
            // The same test the coverage table counts with, so the two cannot disagree.
            // A browser Launch Services cannot find is greyed out the same way: AppKit validates
            // by handler (`Z/gpui_macos/src/platform.rs:1536-1559`), not by `disabled`.
            // A greyed item keeps its check mark, as Read-Only does while monitored
            // (`Notepad_plus.cpp:2776-2785`).
            MenuEntry::Item(name, id)
                if coverage(*id) == Coverage::Missing
                    || state.missing_browsers.contains(&id.name)
                    || state.greys(id.name) =>
            {
                items.push(MenuItem::Action {
                    name: text(name, lang.and_then(|lang| lang.command(id.value))),
                    action: Box::new(NppMissing { id: *id }),
                    os_action: None,
                    checked: state.checks(*id),
                    disabled: true,
                })
            }
            // Every performed command goes through the funnel (CMD-FUNNEL-1); a Zed-performed
            // one keeps its OS action, so Cut, Copy and Paste still reach native text fields.
            // The open documents take the place of the "Recent Window" item
            // (WindowsDlg.cpp:1339-1416), each choosing its tab by position.
            MenuEntry::Item(_, id) if id.name == "IDM_WINDOW_MRU_FIRST" => {
                for (pos, name) in state.documents.iter().enumerate() {
                    items.push(MenuItem::Action {
                        name: name.clone().into(),
                        action: Box::new(NppWindowDocument { pos }),
                        os_action: None,
                        checked: state.active == Some(pos),
                        disabled: false,
                    });
                }
            }
            MenuEntry::Item(name, id) if crate::results::needs_results(id.name) => {
                let name = text(name, lang.and_then(|lang| lang.command(id.value)));
                items.push(item(name, Box::new(NppOnResults { id: *id }), None))
            }
            MenuEntry::Item(name, id) => {
                let started = |column| state.begin_select == Some(column);
                let disabled = match id.name {
                    "IDM_EDIT_BEGINENDSELECT" => started(true),
                    "IDM_EDIT_BEGINENDSELECT_COLUMNMODE" => started(false),
                    _ => false,
                };
                items.push(MenuItem::Action {
                    name: text(name, lang.and_then(|lang| lang.command(id.value))),
                    action: Box::new(NppCommand { id: *id }),
                    os_action: zed_action(id.name).and_then(|(_, os_action)| os_action),
                    checked: state.checks(*id),
                    disabled,
                });
            }
        }
    }
    items
}

fn item(
    name: impl Into<SharedString>,
    action: Box<dyn Action>,
    os_action: Option<OsAction>,
) -> MenuItem {
    MenuItem::Action {
        name: name.into(),
        action,
        os_action,
        checked: false,
        disabled: false,
    }
}

/// The menu bar, as `state` shows it, relabelled by `lang` (L10N-MENU-1, `changeMenuLang`,
/// `localization.cpp:378-468`).
pub fn app_menus(state: &MenuState, lang: Option<&NativeLang>) -> Vec<Menu> {
    let mut menus = vec![Menu::new("Tessera").items([
        item("About Tessera", Box::new(About), None),
        MenuItem::separator(),
        item(
            "Command Palette…",
            Box::new(crate::tessera_tools::OpenCommandPalette),
            None,
        ),
        item(
            "Open File by Name…",
            Box::new(crate::tessera_tools::OpenFileByName),
            None,
        ),
        MenuItem::separator(),
        item(
            "Install Command Line Tool…",
            Box::new(InstallCommandLineTool),
            None,
        ),
        MenuItem::separator(),
        MenuItem::os_submenu("Services", SystemMenuType::Services),
        MenuItem::separator(),
        item("Hide Tessera", Box::new(Hide), None),
        item("Hide Others", Box::new(HideOthers), None),
        item("Show All", Box::new(ShowAll), None),
        MenuItem::separator(),
        item("Quit Tessera", Box::new(Quit), None),
    ])];
    for (x, entry) in MAIN_MENU.iter().enumerate() {
        if let MenuEntry::Popup(name, items) = entry {
            let x = x as i32;
            let source = if *name == "Language" && !state.language_shape.compact {
                npp_core::menu::FLAT_LANGUAGE_MENU
            } else {
                items
            };
            let mut items = menu_items(source, state, lang, &[x]);
            if *name == "Language" {
                items = shape_language_menu(items, &state.language_shape);
                let at = items.len().saturating_sub(1);
                items.splice(
                    at..at,
                    state.udls.iter().enumerate().map(|(index, name)| {
                        let value = lang_menu::IDM_LANG_USER + 1 + index as u32;
                        MenuItem::Action {
                            name: name.clone().into(),
                            action: Box::new(NppCommand {
                                id: CommandId {
                                    name: "IDM_LANG_USER",
                                    value,
                                },
                            }),
                            os_action: None,
                            checked: state.language == Some(value),
                            disabled: false,
                        }
                    }),
                );
            }
            // The saved macros and Run commands after the menu's own items, between separators,
            // then the Shortcut Mapper on their tab (`Notepad_plus.cpp:551-570`).
            let saved = match *name {
                "Macro" => Some((
                    &state.macros,
                    npp_core::shortcuts::macro_command as fn(usize) -> CommandId,
                    MAPPER_MACRO,
                    "Modify Shortcut/Delete Macro...",
                )),
                "Run" => Some((
                    &state.run_commands,
                    npp_core::shortcuts::user_command as fn(usize) -> CommandId,
                    MAPPER_RUN,
                    "Modify Shortcut/Delete Command...",
                )),
                _ => None,
            };
            if let Some((list, command, mapper, label)) = saved
                && !list.is_empty()
            {
                items.push(MenuItem::separator());
                items.extend(saved_items(list, command));
                items.push(MenuItem::separator());
                items.push(item(label, Box::new(NppCommand { id: mapper }), None));
            }
            if *name == "File" {
                let at = items.len().saturating_sub(1);
                items.splice(at..at, recent_items(state, lang));
                let at = items.len().saturating_sub(1);
                items.insert(
                    at,
                    item(
                        "Rescued Documents…",
                        Box::new(crate::rescue::RescuedDocuments),
                        None,
                    ),
                );
            }
            if *name == "Plugins" {
                items = plugins_menu(items, state);
                items.push(MenuItem::separator());
                items.push(MenuItem::submenu(Menu::new("AI").items([item(
                    "Ask pi…",
                    Box::new(ToggleAiPanel),
                    None,
                )])));
            }
            if *name == "Tools" {
                items.push(MenuItem::separator());
                items.push(tessera_tools_submenu());
            }
            if *name == "Search" {
                items.push(MenuItem::separator());
                items.push(MenuItem::Action {
                    name: "Use Selection for Find".into(),
                    action: Box::new(crate::find_window::UseSelectionForFind),
                    os_action: None,
                    checked: false,
                    disabled: state.document.is_none(),
                });
            }
            let translated = native_lang::sub_menu_id(x, -1, -1).and_then(|id| lang?.entry(id));
            menus.push(Menu::new(text(name, translated)).items(items));
        }
    }
    menus
}

fn tessera_tools_submenu() -> MenuItem {
    use crate::tessera_tools::*;
    MenuItem::submenu(Menu::new("Tessera").items([
        item("Command Palette…", Box::new(OpenCommandPalette), None),
        item("Open File by Name…", Box::new(OpenFileByName), None),
        item("Open Counterpart", Box::new(OpenCounterpart), None),
        MenuItem::separator(),
        item("Pattern Playground…", Box::new(OpenPatternPlayground), None),
        item(
            "Extract Matches to New Document",
            Box::new(ExtractMatches),
            None,
        ),
        item(
            "Process Lines Containing…",
            Box::new(ProcessLinesContainingAction),
            None,
        ),
        item("Find & Select All", Box::new(FindAndSelectAll), None),
        item("Highlight Patterns…", Box::new(OpenHighlightPatterns), None),
        MenuItem::separator(),
        item("Compare Active Views", Box::new(CompareActiveViews), None),
        item(
            "Compare Against Disk File",
            Box::new(CompareAgainstDisk),
            None,
        ),
        MenuItem::separator(),
        item(
            "Apply Unix Text Filter…",
            Box::new(ApplyUnixTextFilter),
            None,
        ),
        item("Paste Using Filter…", Box::new(PasteUsingFilter), None),
        MenuItem::separator(),
        MenuItem::submenu(Menu::new("Text & Unicode").items([
            item("Zap Gremlins…", Box::new(ZapGremlinsAction), None),
            MenuItem::separator(),
            item(
                "Precompose Unicode (NFC)",
                Box::new(PrecomposeUnicode),
                None,
            ),
            item("Decompose Unicode (NFD)", Box::new(DecomposeUnicode), None),
            item("Strip Diacriticals", Box::new(StripDiacriticals), None),
            item("Convert to ASCII", Box::new(ConvertToAscii), None),
            item(
                "Normalize Spaces (NBSP → space)",
                Box::new(NormalizeSpaces),
                None,
            ),
            item("Educate Quotes", Box::new(EducateQuotes), None),
            item("Straighten Quotes", Box::new(StraightenQuotes), None),
            MenuItem::separator(),
            item("Regex-Keyed Sort Lines…", Box::new(RegexSortLines), None),
            item(
                "Regex-Keyed Deduplicate Lines…",
                Box::new(RegexDedupLines),
                None,
            ),
            item("CSV / TSV Columns…", Box::new(CsvColumnsAction), None),
            item("Canonize…", Box::new(CanonizeAction), None),
            item(
                "Prefix / Suffix Lines…",
                Box::new(PrefixSuffixLinesAction),
                None,
            ),
            item("Hard Wrap…", Box::new(HardWrapAction), None),
        ])),
        MenuItem::submenu(Menu::new("Clipboard & Export").items([
            item("Copy & Append", Box::new(CopyAndAppend), None),
            item("Cut & Append", Box::new(CutAndAppend), None),
            item(
                "Paste & Match Indentation",
                Box::new(PasteMatchIndentation),
                None,
            ),
            MenuItem::separator(),
            item("Copy as Styled HTML", Box::new(CopyAsStyledHtml), None),
            item("Copy as Styled RTF", Box::new(CopyAsStyledRtf), None),
        ])),
        MenuItem::separator(),
        item("Hex Dump Front Document", Box::new(HexDumpDocument), None),
        item("Toggle Spell Check", Box::new(ToggleSpellCheck), None),
        item(
            "Find Next Misspelled Word",
            Box::new(FindNextMisspelledWord),
            None,
        ),
    ]))
}

/// The Plugins menu as `PluginsManager::initMenu` builds it (`PluginsManager.cpp:622-640`): each
/// plugin's submenu first, then a separator when there is one, Plugins Admin and a separator,
/// before the menu's own items. With no plugin, Plugins Admin and its separator land after the
/// first item, where Notepad++'s fixed positions put them. A stopped plugin's items stay,
/// disabled.
fn plugins_menu(own: Vec<MenuItem>, state: &MenuState) -> Vec<MenuItem> {
    use crate::plugins::{PluginCommand, PluginItemOff, PluginsAdmin};
    use plugin_rpc::FuncItem;
    let mut items: Vec<MenuItem> = state
        .plugins
        .iter()
        .map(|plugin| {
            let entries = plugin
                .items
                .iter()
                .enumerate()
                .map(|(index, item)| match item {
                    FuncItem::Separator => MenuItem::separator(),
                    FuncItem::Command { name, checked, .. } => MenuItem::Action {
                        name: name.clone().into(),
                        action: if plugin.live {
                            Box::new(PluginCommand {
                                folder: plugin.folder.clone(),
                                index,
                            })
                        } else {
                            Box::new(PluginItemOff)
                        },
                        os_action: None,
                        checked: *checked,
                        disabled: !plugin.live,
                    },
                });
            MenuItem::submenu(Menu::new(plugin.name.clone()).items(entries.collect::<Vec<_>>()))
        })
        .collect();
    let admin = item("Plugins Admin...", Box::new(PluginsAdmin), None);
    if items.is_empty() {
        let mut own = own.into_iter();
        items.extend(own.next());
        items.push(admin);
        items.push(MenuItem::separator());
        items.extend(own);
    } else {
        items.push(MenuItem::separator());
        items.push(admin);
        items.push(MenuItem::separator());
        items.extend(own);
    }
    items
}

/// `IDM_SETTING_SHORTCUT_MAPPER_MACRO` and `_RUN` (`menuCmdID.h:617-618`): the Shortcut Mapper
/// on the Macros or Run commands tab.
pub(crate) const MAPPER_MACRO: CommandId = CommandId {
    name: "IDM_SETTING_SHORTCUT_MAPPER_MACRO",
    value: 48016,
};
pub(crate) const MAPPER_RUN: CommandId = CommandId {
    name: "IDM_SETTING_SHORTCUT_MAPPER_RUN",
    value: 48017,
};

/// `DynamicMenu::createMenu` (`Parameters.cpp:976-1040`): each item by name, consecutive items of
/// one folder in a submenu named for it.
fn saved_items(list: &[(String, String)], command: fn(usize) -> CommandId) -> Vec<MenuItem> {
    let action = |index: usize, name: &str| {
        item(
            npp_core::shortcut_mapper::plain(name),
            Box::new(NppCommand { id: command(index) }),
            None,
        )
    };
    let mut items = Vec::new();
    let mut index = 0;
    while index < list.len() {
        let folder = &list[index].0;
        if folder.is_empty() {
            items.push(action(index, &list[index].1));
            index += 1;
            continue;
        }
        let mut sub = Vec::new();
        while index < list.len() && &list[index].0 == folder {
            sub.push(action(index, &list[index].1));
            index += 1;
        }
        items.push(MenuItem::submenu(Menu::new(folder.clone()).items(sub)));
    }
    items
}

/// The recent files and their three commands, put before Exit as `LastRecentFileList::updateMenu`
/// puts them at `IDM_FILEMENU_EXISTCMDPOSITION` (`lastRecentFileList.cpp:84-157`): nothing while
/// the list is empty; else the files, a separator, Restore Recent Closed File, Open All Recent
/// Files, Empty Recent Files List and a separator; in submenu mode a "Recent Files" submenu of
/// the three commands, a separator and the files, then a separator (FILE-RECENT-1).
fn recent_items(state: &MenuState, lang: Option<&NativeLang>) -> Vec<MenuItem> {
    if state.recent.is_empty() {
        return Vec::new();
    }
    let commands = crate::recent::COMMANDS.map(|(english, id)| {
        item(
            text(english, lang.and_then(|lang| lang.command(id.value))),
            Box::new(NppCommand { id }),
            None,
        )
    });
    let files = state
        .recent
        .iter()
        .enumerate()
        .map(|(pos, label)| item(label.clone(), Box::new(NppRecentFile { pos }), None));
    if state.recent_in_submenu {
        let mut sub: Vec<MenuItem> = commands.into_iter().collect();
        sub.push(MenuItem::separator());
        sub.extend(files);
        let title = text(
            "Recent Files",
            lang.and_then(|lang| lang.sub_entry("file-recentFiles")),
        );
        vec![
            MenuItem::submenu(Menu::new(title).items(sub)),
            MenuItem::separator(),
        ]
    } else {
        let mut items: Vec<MenuItem> = files.collect();
        items.push(MenuItem::separator());
        items.extend(commands);
        items.push(MenuItem::separator());
        items
    }
}

/// The funnel with no workspace window to reach (File › New or Open with every window closed):
/// a Zed-performed command goes to Zed's own global handlers.
pub fn perform_without_a_window(action: &NppCommand, cx: &mut App) {
    if let Some((action, _)) = zed_action(action.id.name) {
        cx.dispatch_action(&*action);
    }
}

/// Tessera's handlers for the Notepad++ commands, through the funnel (CMD-FUNNEL-1).
pub fn register(workspace: &mut Workspace) {
    workspace.register_action(|workspace, action: &NppCommand, window, cx| {
        run(workspace, action.id, window, cx);
    });
    workspace.register_action(save_all);
    crate::rescue::register(workspace);
    workspace.register_action(crate::find_window::use_selection_for_find);
    workspace.register_action(|_, action: &crate::plugins::PluginCommand, window, cx| {
        crate::plugins::run_item(action, window, cx).detach();
    });
    workspace.register_action(|workspace, _: &crate::plugins::PluginsAdmin, window, cx| {
        crate::plugins::open_admin(workspace, window, cx);
    });
    workspace.register_action(|workspace, action: &NppWindowDocument, window, cx| {
        activate_document(workspace, action.pos, window, cx);
    });
    workspace.register_action(|_, action: &NppRecentFile, window, cx| {
        crate::recent::open_at(action.pos, window, cx);
    });
    crate::documents::register(workspace);
    workspace.register_action(|_, _: &zed_actions::IncreaseBufferFontSize, _, cx| {
        theme_settings::increase_buffer_font_size(cx);
    });
    workspace.register_action(|_, _: &zed_actions::DecreaseBufferFontSize, _, cx| {
        theme_settings::decrease_buffer_font_size(cx);
    });
    workspace.register_action(|_, _: &zed_actions::ResetBufferFontSize, _, cx| {
        theme_settings::reset_buffer_font_size(cx);
    });
}

/// Save All, as Notepad++'s: every unsaved document is saved in turn, and each one that cannot be
/// (the K1 refusal of a replaced file, a full disk, a read-only document) is named in one prompt,
/// as a single Save names it. Zed's own Save All only logs the failure, and offers Save As for a
/// read-only document (`pane.rs:2474-2493`).
pub(crate) fn save_all(
    workspace: &mut Workspace,
    _: &SaveAllDocuments,
    window: &mut Window,
    cx: &mut gpui::Context<Workspace>,
) {
    saving_all(workspace, window, cx).detach();
}

/// Notepad++'s `isDirty`: the buffer has edits since its save (ADR 0015 decision 1); Zed's own
/// `is_dirty` is false when the buffer is read-only or cleared+deleted.
fn item_has_unsaved_edits(item: &dyn workspace::item::ItemHandle, cx: &App) -> bool {
    item.act_as::<Editor>(cx)
        .and_then(|editor| editor.read(cx).buffer().read(cx).as_singleton())
        .map_or_else(
            || item.is_dirty(cx),
            |buffer| buffer.read(cx).has_unsaved_edits(),
        )
}

/// [`save_all`]'s work: done once every document is tried and the refusals' prompt is answered.
pub(crate) fn saving_all(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut gpui::Context<Workspace>,
) -> crate::commands::Done {
    let project = workspace.project().clone();
    let unsaved: Vec<_> = workspace
        .panes()
        .iter()
        .flat_map(|pane| {
            let pane_entity = pane.clone();
            pane.read(cx)
                .items()
                .filter(|item| item_has_unsaved_edits(item.as_ref(), cx))
                .map(move |item| (pane_entity.clone(), item.boxed_clone()))
                .collect::<Vec<_>>()
        })
        .collect();
    // `fileSaveAll` (`NppIO.cpp:1960-1970`): one unsaved tab, the active one, saves without a
    // question; more ask first while `SaveAllConfirm` is on (`fileSaveAllConfirm`, `:1907-1934`).
    let active_alone = unsaved.len() == 1
        && workspace
            .active_item(cx)
            .is_some_and(|active| active.item_id() == unsaved[0].1.item_id());
    let confirm = !unsaved.is_empty()
        && !active_alone
        && cx
            .try_global::<crate::preferences::Preferences>()
            .is_none_or(|preferences| {
                preferences.config.value("SaveAllConfirm", None) != Some("no")
            });
    let saved = window.spawn(cx, async move |cx| {
        if confirm {
            // `IDD_DOSAVEALLBOX` (`Notepad_plus.rc:1460-1470`, `AboutDlg.cpp:983`).
            let answer = cx
                .update(|window, cx| {
                    window.prompt(
                        PromptLevel::Info,
                        "Are you sure you want to save all modified documents?",
                        Some(
                            "Choose \"Always yes\" if you don't want to see this dialog again.\nYou can re-activate this dialog in Preferences later.",
                        ),
                        &["Yes", "Always yes", "No"],
                        cx,
                    )
                })?
                .await;
            match answer {
                Ok(0) => {}
                // `IDRETRY` turns the question off (`NppIO.cpp:1920-1925`).
                Ok(1) => cx.update(|_, cx| {
                    if cx.has_global::<crate::preferences::Preferences>() {
                        cx.global_mut::<crate::preferences::Preferences>().change(
                            "SaveAllConfirm",
                            None,
                            "no",
                        );
                    }
                })?,
                _ => return anyhow::Ok(()),
            }
        }
        // Every document is tried, as Notepad++ saves every tab in turn (NppIO.cpp:1972-1988);
        // a refusal never stops the documents after it.
        let mut refused = Vec::new();
        for (pane, item) in unsaved {
            // `fileSave` refuses a read-only document and Save All goes on (`NppIO.cpp:1777-1787`).
            let read_only = cx.update(|_, cx| {
                item.act_as::<Editor>(cx)
                    .and_then(|editor| crate::documents::read_only_refusal(&editor, cx))
            })?;
            if let Some(refusal) = read_only {
                // A document shown in two panes is named once.
                if !refused.contains(&refusal) {
                    refused.push(refusal);
                }
                continue;
            }
            // A document shown in two panes is saved once.
            if cx.update(|_, cx| item_has_unsaved_edits(item.as_ref(), cx))?
                && let Err(error) = crate::documents::save_document_with_intent(
                    project.clone(),
                    pane,
                    item,
                    SaveIntent::SaveAll,
                    cx,
                )
                .await
            {
                refused.push(format!("{error:#}"));
            }
        }
        if refused.is_empty() {
            anyhow::Ok(())
        } else {
            Err(anyhow::anyhow!(refused.join("\n\n")))
        }
    });
    let prompted = saved.prompt_err("Failed to save", window, cx, |_, _, _| None);
    cx.spawn(async move |_, _| {
        prompted.await;
        Ok(())
    })
}

/// `Notepad_plus::activateDoc` (Notepad_plus.cpp:4424-4439): the active pane's tab at `pos`, when
/// there is one.
fn activate_document(
    workspace: &mut Workspace,
    pos: usize,
    window: &mut Window,
    cx: &mut gpui::Context<Workspace>,
) {
    workspace.active_pane().update(cx, |pane, cx| {
        if pos < pane.items_len() {
            pane.activate_item(pos, true, true, window, cx);
        }
    });
}

/// The funnel (CMD-FUNNEL-1): performs `id`, and records it while a macro is being recorded.
pub(crate) fn run(
    workspace: &mut Workspace,
    id: CommandId,
    window: &mut Window,
    cx: &mut gpui::Context<Workspace>,
) {
    let record = crate::commands::before_command(id, workspace, window, cx);
    // A Zed-performed command goes to the focused element, as its own key would send it, so
    // Paste in the search bar pastes there.
    if let Some((action, _)) = zed_action(id.name) {
        window.dispatch_action(action, cx);
    } else {
        perform_own(workspace, id, window, cx).detach_and_notify_err(
            workspace.weak_handle(),
            window,
            cx,
        );
    }
    if record {
        crate::commands::after_command(id, cx);
    }
    // A command can change what the menu bar shows (Copy fills the pasteboard, a panel opens):
    // once the action dispatched above is done.
    cx.defer(refresh);
}

/// Commands outside the menu table: `shortcuts.xml`'s macros and Run commands, and the Mapper
/// items under them.
const SAVED: &[&str] = &[
    "ID_MACRO",
    "ID_USER_CMD",
    "IDM_SETTING_SHORTCUT_MAPPER_MACRO",
    "IDM_SETTING_SHORTCUT_MAPPER_RUN",
];

/// Whether Tessera's own code performs `name` (no Zed action does).
pub(crate) fn performs_own(id: CommandId) -> bool {
    SAVED.contains(&id.name)
        || crate::commands::handles(id.name)
        || matches!(
            id.name,
            "IDM_WINDOW_MRU_FIRST" | "IDM_FILE_OPEN" | "IDM_SETTING_IMPORTSTYLETHEMES"
        )
        || lang_menu::pick(id.value).is_some()
        || conversion(id.name, id.value).is_some()
}

/// Performs a command Tessera's own code performs ([`performs_own`]); the task resolves when its
/// effect is done (`commands::Done`).
pub(crate) fn perform_own(
    workspace: &mut Workspace,
    id: CommandId,
    window: &mut Window,
    cx: &mut gpui::Context<Workspace>,
) -> crate::commands::Done {
    if let Some(done) = crate::commands::run(id.name, workspace, window, cx) {
        return done;
    }
    match id.name {
        "ID_MACRO" => {
            let index = (id.value - npp_core::shortcuts::ID_MACRO) as usize;
            return crate::commands::play_saved_macro(index, window, cx);
        }
        "ID_USER_CMD" => {
            let index = (id.value - npp_core::shortcuts::ID_USER_CMD) as usize;
            return crate::commands::run_saved_command(index, window, cx);
        }
        "IDM_SETTING_SHORTCUT_MAPPER_MACRO" | "IDM_SETTING_SHORTCUT_MAPPER_RUN" => {
            let tab = if id == MAPPER_MACRO {
                npp_core::keys::Tab::Macros
            } else {
                npp_core::keys::Tab::RunCommands
            };
            crate::shortcut_mapper::ShortcutMapper::show(tab, None, workspace, window, cx);
            return crate::commands::done();
        }
        _ => {}
    }
    if id.name == "IDM_WINDOW_MRU_FIRST" {
        activate_document(workspace, 0, window, cx);
        return crate::commands::done();
    }
    if id.name == "IDM_FILE_OPEN" {
        open_files(window, cx);
        return crate::commands::done();
    }
    if id.name == "IDM_SETTING_IMPORTSTYLETHEMES" {
        crate::themes::import_command(window, cx);
        return crate::commands::done();
    }
    let Some(editor) = workspace.active_item_as::<Editor>(cx) else {
        return crate::commands::done();
    };
    let Some(buffer) = editor.read(cx).buffer().read(cx).as_singleton() else {
        return crate::commands::done();
    };
    match lang_menu::pick(id.value) {
        Some(Pick::Lang(lang)) => {
            crate::highlight::pick(buffer, lang, cx);
            return crate::commands::done();
        }
        // LANG-MENU-2: a UDL item sets the language and name, not "picked"
        // (`NppCommands.cpp:4312-4320`).
        Some(Pick::User(index)) => {
            if let Some(name) = crate::highlight::udl_names(cx).get(index) {
                crate::highlight::set_language(&buffer, LangType::User, name, cx);
            }
            return crate::commands::done();
        }
        None => {}
    }
    let Some(conversion) = conversion(id.name, id.value) else {
        return crate::commands::done();
    };
    match conversion {
        // An unsaved edit, as in Notepad++.
        Conversion::Eol(eol) => crate::documents::convert_eol(&buffer, eol, cx),
        Conversion::Encoding(command) => {
            crate::documents::run_encoding(workspace, buffer, command, window, cx)
        }
    }
    crate::commands::done()
}

/// File > Open: the chosen files open as tabs in this window, as in Notepad++. The native
/// panel, files only, starts where `openSaveDir` says and remembers its folder (FILE-DIR-1).
fn open_files(window: &mut Window, cx: &mut gpui::Context<Workspace>) {
    let selected = crate::commands::file::open_document_panel(cx);
    cx.spawn_in(window, async move |workspace, cx| {
        let Some(selected) = selected.await.ok().and_then(Result::ok).flatten() else {
            return anyhow::Ok(());
        };
        workspace
            .update_in(cx, |workspace, window, cx| {
                crate::documents::open_file_paths(
                    workspace,
                    selected.paths,
                    selected.code_page,
                    window,
                    cx,
                )
            })?
            .await;
        anyhow::Ok(())
    })
    .detach_and_log_err(cx);
}

/// Quits through VIEW-QUIT-1's sequence (`crate::lifecycle::quit`): in snapshot mode it asks
/// nothing, otherwise it asks about every unsaved document. If a document the user chose to save
/// cannot be saved, the app stays open and the refusal is named, as Save names it.
pub fn quit(_: &Quit, cx: &mut App) {
    let refused = cx
        .try_global::<crate::fs::RefusedSave>()
        .cloned()
        .unwrap_or_default();
    refused.take();
    cx.spawn(async move |cx| {
        // The app quits in the turn of quit's last check (VIEW-QUIT-1: no late edit is lost).
        let quitting = cx.update(|cx| crate::lifecycle::quit_then(|cx| cx.quit(), cx));
        if !quitting.await
            && let Some(message) = refused.take()
        {
            let front = cx.update(|cx| {
                cx.windows()
                    .into_iter()
                    .find_map(|window| window.downcast::<workspace::MultiWorkspace>())
            });
            if let Some(front) = front {
                let answer = front.update(cx, |_, window, cx| {
                    window.prompt(
                        PromptLevel::Critical,
                        "Failed to save",
                        Some(&message),
                        &["OK"],
                        cx,
                    )
                })?;
                answer.await.ok();
            }
        }
        anyhow::Ok(())
    })
    .detach_and_log_err(cx);
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::Focusable as _;

    /// The Zed lists hold only Zed-performed commands, each once, and none in `ZED_STAYS_IN`
    /// dispatches an action that saves, quits (the session and snapshots), touches the clipboard,
    /// opens a file under the caret or reveals one in Finder (ADR 0021).
    #[test]
    fn zed_reach_lists_match_the_actions() {
        use editor_actions::{Copy, CopyFileName, Cut, OpenSelectedFilename, Paste};
        use zed_actions::{editor::RevealInFileManager, workspace::CopyPath};
        let outside = [
            Quit::name_for_type(),
            Save::name_for_type(),
            SaveAs::name_for_type(),
            SaveAllDocuments::name_for_type(),
            Cut::name_for_type(),
            Copy::name_for_type(),
            Paste::name_for_type(),
            CopyPath::name_for_type(),
            CopyFileName::name_for_type(),
            OpenSelectedFilename::name_for_type(),
            RevealInFileManager::name_for_type(),
        ];
        let mut seen = std::collections::HashSet::new();
        for name in ZED_STAYS_IN.iter().chain(ZED_REACHES_OUT) {
            assert!(seen.insert(*name), "{name} is listed twice");
            let (action, _) = zed_action(name).unwrap_or_else(|| panic!("{name} is Zed's"));
            assert_eq!(
                outside.contains(&action.name()),
                ZED_REACHES_OUT.contains(name),
                "{name}"
            );
        }
    }

    /// The menu bar's items carry `NppMissing` exactly for the commands the coverage table counts as
    /// missing, `NppOnResults` for the two that need search results, and `NppCommand` for every
    /// other one, Zed-performed ones included (CMD-FUNNEL-1).
    #[test]
    fn missing_commands_carry_an_action_nothing_handles() {
        fn walk(items: &[MenuItem], names: &mut Vec<&'static str>) {
            for item in items {
                match item {
                    MenuItem::Action { action, .. } => names.push(action.name()),
                    MenuItem::Submenu(menu) => walk(&menu.items, names),
                    _ => {}
                }
            }
        }
        let mut names = Vec::new();
        for menu in app_menus(&MenuState::default(), None) {
            walk(&menu.items, &mut names);
        }
        let count = |kind| {
            npp_core::menu::commands()
                .iter()
                .filter(|(_, _, id)| coverage(*id) == kind)
                .count()
        };
        let named = |name| names.iter().filter(|n| **n == name).count();
        // The state greys seven performed commands out while not recording, with no macro and
        // one view: Stop Recording, Playback, Save Current Recorded Macro, Run a Macro Multiple
        // Times and the three sync items (`checkSyncState`, `Notepad_plus.cpp:2864-2866`).
        assert_eq!(named("tessera::NppMissing"), count(Coverage::Missing) + 7);
        // Window's "Recent Window" item becomes the open documents, none in an empty state.
        assert_eq!(
            named("tessera::NppCommand") + named("tessera::NppOnResults"),
            count(Coverage::Tessera) + count(Coverage::Zed) - 1 - 7
        );
        assert_eq!(
            named("tessera::NppOnResults"),
            2,
            "Next and Previous Search Result"
        );
    }

    /// docs/spec/command-coverage.md is this table; `TESSERA_UPDATE_COVERAGE=1` rewrites it.
    /// Why a command is still missing: its class in the command-wave map, the M5 ticket that
    /// takes it, or the reason the M5 plan records for leaving it (plan, Findings 1).
    fn missing_reason(name: &str) -> Option<String> {
        let map = include_str!("../../../docs/specs/command-wave/map.md");
        let row = map
            .lines()
            .find(|line| line.contains(&format!("| `{name}` |")))?;
        let cells: Vec<&str> = row.split(" | ").collect();
        match cells.get(3)?.trim() {
            "WINDOWS" => {
                let how = cells.get(4)?.trim();
                Some(format!(
                    "Windows: {}",
                    how.strip_prefix("disable with reason: ").unwrap_or(how)
                ))
            }
            class => Some(class.strip_prefix("MILESTONE ")?.to_string()),
        }
    }

    /// Every command shown disabled says why (plan, Objective: no "missing" row without a reason).
    #[test]
    fn every_missing_row_has_a_reason() {
        let unexplained: Vec<_> = npp_core::menu::commands()
            .into_iter()
            .filter(|(_, _, id)| coverage(*id) == Coverage::Missing)
            .map(|(_, _, id)| id.name)
            .filter(|name| missing_reason(name).is_none())
            .collect();
        assert!(unexplained.is_empty(), "no reason for {unexplained:?}");
    }

    #[test]
    fn coverage_doc_is_current() {
        let commands = npp_core::menu::commands();
        let count = |kind| {
            commands
                .iter()
                .filter(|(_, _, id)| coverage(*id) == kind)
                .count()
        };
        let (zed, tessera) = (count(Coverage::Zed), count(Coverage::Tessera));
        let mut doc = format!(
            "# Command coverage\n\n\
             Generated by `cargo test -p tessera coverage_doc_is_current` (`TESSERA_UPDATE_COVERAGE=1` \
             rewrites it) from Notepad++ v8.9.9's main menu (`npp_core::menu`) and Tessera's command \
             map (`crates/tessera/src/menus.rs`). Do not edit.\n\n\
             Performed: {} of {} commands ({zed} by a Zed action, {tessera} by Tessera). The others \
             are shown disabled, each with the milestone or ticket that takes it, or why it is \
             left. The editor's context menu is built from contextMenu.xml and goes through the \
             funnel, so macro recording captures its commands (EDIT-CTX-1, MACRO-REC-1).\n\n\
             | Menu | Command | Id | Value | Status |\n|---|---|---|---|---|\n",
            zed + tessera,
            commands.len(),
        );
        for (path, name, id) in &commands {
            let status = match coverage(*id) {
                Coverage::Zed => "Zed",
                Coverage::Tessera => "Tessera",
                Coverage::Missing => match id.name {
                    "IDM_FORMAT_ANSI" | "IDM_FORMAT_CONV2_ANSI" => "disabled: ENC-SYS-1",
                    name => &format!("missing: {}", missing_reason(name).unwrap_or_default()),
                },
            };
            let menu = path
                .iter()
                .map(|segment| label(segment))
                .collect::<Vec<_>>();
            doc.push_str(&format!(
                "| {} | {} | `{}` | {} | {status} |\n",
                menu.join(" › ").replace('|', "\\|"),
                label(name).replace('|', "\\|"),
                id.name,
                id.value,
            ));
        }
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../docs/spec/command-coverage.md"
        );
        if std::env::var_os("TESSERA_UPDATE_COVERAGE").is_some() {
            std::fs::write(path, &doc).expect("write the coverage table");
        }
        let current = std::fs::read_to_string(path).unwrap_or_default();
        assert!(
            current == doc,
            "docs/spec/command-coverage.md is stale; run TESSERA_UPDATE_COVERAGE=1 cargo test -p tessera coverage_doc_is_current"
        );
    }

    #[test]
    fn labels_never_name_the_app_notepad_plus_plus() {
        assert_eq!(label("About Notepad++"), "About Tessera");
        assert_eq!(label("Read-Only in Notepad++"), "Read-Only in Tessera");
    }

    /// The `(checked, greyed)` of the menu item that sends `name`, as the menu bar built from
    /// `state` shows it.
    fn item_state(state: &MenuState, name: &str) -> Option<(bool, bool)> {
        fn find(items: &[MenuItem], name: &str) -> Option<(bool, bool)> {
            items.iter().find_map(|item| match item {
                MenuItem::Submenu(menu) => find(&menu.items, name),
                MenuItem::Action {
                    action, checked, ..
                } => {
                    let any = action.as_any();
                    if let Some(missing) = any.downcast_ref::<NppMissing>() {
                        (missing.id.name == name).then_some((*checked, true))
                    } else {
                        let command = any.downcast_ref::<NppCommand>()?;
                        (command.id.name == name).then_some((*checked, false))
                    }
                }
                _ => None,
            })
        }
        app_menus(state, None)
            .iter()
            .find_map(|menu| find(&menu.items, name))
    }

    fn shown_state(cx: &mut gpui::VisualTestContext) -> MenuState {
        cx.run_until_parked();
        cx.update(|_, cx| shown(cx).cloned()).expect("the menu bar")
    }

    fn greyed_in(state: &MenuState, name: &str) -> bool {
        item_state(state, name).expect(name).1
    }

    fn checked_in(state: &MenuState, name: &str) -> bool {
        item_state(state, name).expect(name).0
    }

    /// CMD-STATE-1: the document greys the menu bar as `checkDocState`, `checkUndoState` and
    /// `checkClipboard` do (`Notepad_plus.cpp:2710-2836`): a clean file on disk greys Save, Save
    /// All, Undo, Redo, Paste with an empty pasteboard, Delete and the case items with no
    /// selection, and its own EOL; an edit enables Save, Save All and Undo; text on the
    /// pasteboard enables Paste; an untitled document greys Reload, Monitoring and the file's
    /// items.
    #[gpui::test]
    async fn the_document_greys_the_menu_bar(cx: &mut gpui::TestAppContext) {
        use editor::MultiBufferOffset;
        let (window, workspace) =
            crate::commands::file::tests::window_with_files(cx, &[("a.txt", "ab\n")]).await;
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        let state = shown_state(cx);
        for name in [
            "IDM_FILE_SAVE",
            "IDM_FILE_SAVEALL",
            "IDM_EDIT_UNDO",
            "IDM_EDIT_REDO",
            "IDM_EDIT_PASTE",
            "IDM_EDIT_DELETE",
            "IDM_EDIT_UPPERCASE",
            "IDM_FORMAT_TOUNIX",
        ] {
            assert!(greyed_in(&state, name), "{name} greyed");
        }
        for name in [
            "IDM_FILE_RELOAD",
            "IDM_FILE_DELETE",
            "IDM_VIEW_MONITORING",
            "IDM_FORMAT_TODOS",
            "IDM_FILE_SAVEAS",
        ] {
            assert!(!greyed_in(&state, name), "{name} enabled");
        }

        let editor = workspace
            .read_with(cx, |workspace, cx| workspace.active_item_as::<Editor>(cx))
            .expect("an editor");
        editor.update_in(cx, |editor, window, cx| {
            window.focus(&editor.focus_handle(cx), cx);
            editor.change_selections(Default::default(), window, cx, |s| {
                s.select_ranges([MultiBufferOffset(0)..MultiBufferOffset(1)])
            });
            editor.insert("x", window, cx);
        });
        let state = shown_state(cx);
        for name in ["IDM_FILE_SAVE", "IDM_FILE_SAVEALL", "IDM_EDIT_UNDO"] {
            assert!(!greyed_in(&state, name), "{name} enabled after an edit");
        }
        assert!(greyed_in(&state, "IDM_EDIT_REDO"));

        cx.update(|_, cx| {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string("p".into()));
            refresh(cx);
        });
        assert!(
            !greyed_in(&shown_state(cx), "IDM_EDIT_PASTE"),
            "text to paste"
        );

        window
            .update(cx, |_, window, cx| {
                workspace.update(cx, |workspace, cx| {
                    Editor::new_file(workspace, &NewFile, window, cx)
                })
            })
            .expect("window");
        let state = shown_state(cx);
        for name in [
            "IDM_FILE_RELOAD",
            "IDM_VIEW_MONITORING",
            "IDM_EDIT_TOGGLESYSTEMREADONLY",
            "IDM_FILE_OPEN_FOLDER",
        ] {
            assert!(greyed_in(&state, name), "{name} greyed when untitled");
        }
        assert!(!greyed_in(&state, "IDM_FILE_SAVEALL"), "a.txt is unsaved");
    }

    /// CMD-STATE-1, the cost (review 6): a caret move that changes nothing the menu bar shows
    /// neither gathers the whole state nor rebuilds the bar; a selection, which enables Delete,
    /// rebuilds it once.
    #[gpui::test]
    async fn a_caret_move_rebuilds_nothing(cx: &mut gpui::TestAppContext) {
        use editor::MultiBufferOffset;
        let (window, workspace) =
            crate::commands::file::tests::window_with_files(cx, &[("a.txt", "abc def\n")]).await;
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        let editor = workspace
            .read_with(cx, |workspace, cx| workspace.active_item_as::<Editor>(cx))
            .expect("an editor");
        let select = |range: std::ops::Range<usize>, cx: &mut gpui::VisualTestContext| {
            editor.update_in(cx, |editor, window, cx| {
                window.focus(&editor.focus_handle(cx), cx);
                editor.change_selections(Default::default(), window, cx, |s| {
                    s.select_ranges([MultiBufferOffset(range.start)..MultiBufferOffset(range.end)])
                });
            });
            cx.run_until_parked();
        };
        let counts = |cx: &mut gpui::VisualTestContext| {
            cx.update(|_, cx| {
                let shown = cx.global::<ShownMenus>();
                (shown.gathered, shown.built)
            })
        };
        select(1..1, cx);
        let before = counts(cx);
        select(2..2, cx);
        select(5..5, cx);
        assert_eq!(counts(cx), before, "caret moves");
        select(0..3, cx);
        let (gathered, built) = counts(cx);
        assert_eq!(built, before.1 + 1, "a selection rebuilds the bar");
        assert!(gathered > before.0);
        assert!(!greyed_in(&shown_state(cx), "IDM_EDIT_DELETE"));
    }

    /// CMD-STATE-1: Go to Matching Brace and Select All In-between are enabled only with the
    /// caret beside a brace that has a match (`braceMatch`, `Notepad_plus.cpp:3246-3248`), the
    /// brace before the caret first (`findMatchingBracePos`, `:3199-3213`).
    #[gpui::test]
    async fn the_brace_items_follow_the_caret(cx: &mut gpui::TestAppContext) {
        use editor::MultiBufferOffset;
        let (window, workspace) =
            crate::commands::file::tests::window_with_files(cx, &[("a.txt", "(a) b [c\n")]).await;
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        let editor = workspace
            .read_with(cx, |workspace, cx| workspace.active_item_as::<Editor>(cx))
            .expect("an editor");
        let greyed_at = |at: usize, cx: &mut gpui::VisualTestContext| {
            editor.update_in(cx, |editor, window, cx| {
                window.focus(&editor.focus_handle(cx), cx);
                editor.change_selections(Default::default(), window, cx, |s| {
                    s.select_ranges([MultiBufferOffset(at)..MultiBufferOffset(at)])
                });
            });
            let state = shown_state(cx);
            let go = greyed_in(&state, "IDM_SEARCH_GOTOMATCHINGBRACE");
            assert_eq!(go, greyed_in(&state, "IDM_SEARCH_SELECTMATCHINGBRACES"));
            go
        };
        assert!(greyed_at(4, cx), "off a brace");
        assert!(!greyed_at(3, cx), "after the closing brace");
        assert!(greyed_at(5, cx), "off a brace again");
        assert!(!greyed_at(0, cx), "before the opening brace");
        assert!(greyed_at(7, cx), "an unmatched brace");
    }

    #[gpui::test]
    async fn save_all_saves_cleared_and_deleted_buffer_with_unsaved_edits(
        cx: &mut gpui::TestAppContext,
    ) {
        let app_state = crate::tests::real_app_state(cx);
        let folder = tempfile::tempdir().expect("tempdir");
        let dir = folder.path().canonicalize().expect("canonical");
        let path = dir.join("gone.txt");
        std::fs::write(&path, "hello").expect("write");
        cx.update(|cx| crate::open_in_new_window(vec![], app_state, cx))
            .await
            .expect("window");
        let window = cx
            .update(|cx| cx.windows()[0].downcast::<workspace::MultiWorkspace>())
            .expect("workspace window");
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("workspace");
        let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
        let (worktree, _) = project
            .update(cx, |project, cx| {
                project.find_or_create_worktree(&dir, true, cx)
            })
            .await
            .expect("directory worktree");
        let opened = window
            .update(cx, |_, window, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.open_abs_path(path.clone(), Default::default(), window, cx)
                })
            })
            .expect("window");
        let item = opened.await.expect("open gone.txt");
        let editor = item.downcast::<Editor>().expect("editor");
        let buffer = editor
            .read_with(cx, |editor, cx| editor.buffer().read(cx).as_singleton())
            .expect("singleton");
        for _ in 0..400 {
            cx.run_until_parked();
            if cx.update(|cx| {
                crate::documents::global(cx)
                    .is_some_and(|documents| documents.format_of(&buffer, cx).is_some())
            }) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        // Delete the file on disk and acknowledge Keep, then clear the buffer:
        // Zed's `is_dirty()` is false for a cleared+deleted buffer, while `has_unsaved_edits()` is true.
        std::fs::remove_file(&path).expect("remove");
        cx.update(crate::documents::external_change::check_all);
        for _ in 0..400 {
            cx.run_until_parked();
            if cx.has_pending_prompt() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(cx.has_pending_prompt(), "Keep prompt for deleted file");
        cx.simulate_prompt_answer("Yes");
        for _ in 0..400 {
            cx.run_until_parked();
            let absent = cx.update(|cx| {
                crate::documents::global(cx).is_some_and(|documents| {
                    matches!(
                        documents.binding_of(buffer.entity_id()),
                        Some(safe_save::FileBinding::Absent { .. })
                    )
                })
            });
            if absent {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        editor.update_in(cx, |editor, window, cx| {
            editor.clear(window, cx);
        });
        // Refresh the directory worktree so Zed observes `DiskState::Deleted` deterministically.
        let _refresh = worktree.update(cx, |worktree, cx| {
            let file_path = buffer
                .read(cx)
                .file()
                .map(|file| file.path().clone())
                .expect("buffer file");
            worktree
                .as_local_mut()
                .map(|local| local.refresh_entries_for_paths(vec![file_path]))
        });
        for _ in 0..400 {
            cx.run_until_parked();
            if buffer.read_with(cx, |buffer, _| {
                !buffer.is_dirty() && buffer.has_unsaved_edits()
            }) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let (is_dirty, has_edits, is_empty, disk_state) = buffer.read_with(cx, |buffer, _| {
            (
                buffer.is_dirty(),
                buffer.has_unsaved_edits(),
                buffer.is_empty(),
                buffer.file().map(|f| f.disk_state()),
            )
        });
        assert!(
            !is_dirty,
            "Zed reports cleared+deleted buffer as not dirty (is_empty={is_empty}, disk_state={disk_state:?})"
        );
        assert!(has_edits, "has_unsaved_edits() remains true");
        let done = workspace.update_in(cx, |workspace, window, cx| {
            super::saving_all(workspace, window, cx)
        });
        done.await.expect("saving_all");
        assert!(
            !cx.has_pending_prompt(),
            "Save All succeeded without error prompt"
        );
        assert!(path.exists(), "cleared+deleted buffer was re-saved");
        assert_eq!(std::fs::read_to_string(&path).expect("read"), "");
    }

    /// CMD-STATE-1: a copy made in another application while Tessera is in front enables Paste
    /// at the next caret move, as `checkClipboard` on `SCN_UPDATEUI` does
    /// (`Notepad_plus.cpp:2732`, `NppBigSwitch.cpp:2470-2474`); a caret move with the pasteboard
    /// unchanged still rebuilds nothing.
    #[gpui::test]
    async fn a_copy_elsewhere_enables_paste_at_the_next_caret_move(cx: &mut gpui::TestAppContext) {
        use editor::MultiBufferOffset;
        let (window, workspace) =
            crate::commands::file::tests::window_with_files(cx, &[("a.txt", "abc\n")]).await;
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        let editor = workspace
            .read_with(cx, |workspace, cx| workspace.active_item_as::<Editor>(cx))
            .expect("an editor");
        let caret = |at: usize, cx: &mut gpui::VisualTestContext| {
            editor.update_in(cx, |editor, window, cx| {
                window.focus(&editor.focus_handle(cx), cx);
                editor.change_selections(Default::default(), window, cx, |s| {
                    s.select_ranges([MultiBufferOffset(at)..MultiBufferOffset(at)])
                });
            });
            shown_state(cx)
        };
        assert!(
            greyed_in(&caret(1, cx), "IDM_EDIT_PASTE"),
            "nothing to paste"
        );
        let built = cx.update(|_, cx| cx.global::<ShownMenus>().built);
        caret(2, cx);
        assert_eq!(
            cx.update(|_, cx| cx.global::<ShownMenus>().built),
            built,
            "an unchanged pasteboard"
        );
        cx.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string("p".into())));
        assert!(
            !greyed_in(&caret(3, cx), "IDM_EDIT_PASTE"),
            "text copied elsewhere"
        );
    }

    /// CMD-STATE-1: `isChangeHistoryEnabled="0"` greys Change History's three items, and turning
    /// it back on leaves them greyed until the next session (`stopActionUntilNextSession`,
    /// `NppBigSwitch.cpp:3625-3658`).
    #[gpui::test]
    async fn change_history_off_greys_its_items_for_the_session(cx: &mut gpui::TestAppContext) {
        let (window, _) =
            crate::commands::file::tests::window_with_files(cx, &[("a.txt", "ab\n")]).await;
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        let set = |value: &str, cx: &mut gpui::VisualTestContext| {
            cx.update(|_, cx| {
                cx.global_mut::<crate::preferences::Preferences>().change(
                    "ScintillaPrimaryView",
                    Some("isChangeHistoryEnabled"),
                    value,
                );
                crate::preferences::apply(cx);
            });
            shown_state(cx)
        };
        let state = set("2", cx);
        for name in menu_state::CHANGE_HISTORY_ITEMS {
            assert!(!greyed_in(&state, name), "{name} with the indicator on");
        }
        let state = set("0", cx);
        for name in menu_state::CHANGE_HISTORY_ITEMS {
            assert!(greyed_in(&state, name), "{name} with both off");
        }
        let state = set("3", cx);
        for name in menu_state::CHANGE_HISTORY_ITEMS {
            assert!(greyed_in(&state, name), "{name} until the next session");
        }
    }

    /// CMD-CHECK-1: the check marks Notepad++ sets with `checkMenuItem` follow Tessera's state:
    /// the encoding's radio item (`checkUnicodeMenuItems`, `Notepad_plus.cpp:5406-5457`), Word
    /// wrap (`NppCommands.cpp:2734-2735`), Show Indent Guide (`:2713-2714`), Read-Only
    /// (`Notepad_plus.cpp:2784-2785`), the panels (`NppCommands.cpp:1280-1300`) and Define your
    /// language (`:2052-2053`).
    #[gpui::test]
    async fn check_marks_follow_the_state(cx: &mut gpui::TestAppContext) {
        let (window, workspace) =
            crate::commands::file::tests::window_with_files(cx, &[("a.txt", "ab\n")]).await;
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        let state = shown_state(cx);
        assert!(checked_in(&state, "IDM_FORMAT_AS_UTF_8"));
        assert!(!checked_in(&state, "IDM_FORMAT_UTF_8"));
        assert!(!checked_in(&state, "IDM_FORMAT_WIN_1252"));
        let names = [
            "IDM_VIEW_WRAP",
            "IDM_VIEW_INDENT_GUIDE",
            "IDM_EDIT_TOGGLEREADONLY",
            "IDM_VIEW_FUNC_LIST",
            "IDM_VIEW_DOCLIST",
            "IDM_LANG_USER_DLG",
        ];
        let before: Vec<bool> = names.iter().map(|name| checked_in(&state, name)).collect();
        for name in names {
            let id = crate::panels::command(name);
            window
                .update(cx, |_, window, cx| {
                    workspace.update(cx, |workspace, cx| run(workspace, id, window, cx))
                })
                .expect("window");
            cx.run_until_parked();
        }
        let state = shown_state(cx);
        for (name, was) in names.iter().zip(before) {
            assert_eq!(checked_in(&state, name), !was, "{name} flips");
        }
        let dialog = workspace
            .read_with(cx, |workspace, cx| {
                workspace.active_modal::<crate::udl_dialog::UdlDialog>(cx)
            })
            .expect("the dialog");
        dialog.update(cx, |_, cx| cx.emit(gpui::DismissEvent));
        assert!(
            !checked_in(&shown_state(cx), "IDM_LANG_USER_DLG"),
            "closing the dialog unchecks it"
        );
    }

    /// A workspace window set up as `main` sets Tessera up, holding one untitled editor.
    async fn window_with_an_editor(
        cx: &mut gpui::TestAppContext,
    ) -> (
        gpui::WindowHandle<workspace::MultiWorkspace>,
        gpui::Entity<Workspace>,
        gpui::Entity<Editor>,
    ) {
        let app_state = crate::tests::real_app_state(cx);
        let project = project::Project::test(app_state.fs.clone(), [], cx).await;
        let window =
            cx.add_window(|window, cx| workspace::MultiWorkspace::test_new(project, window, cx));
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("window");
        window
            .update(cx, |_, window, cx| {
                workspace.update(cx, |workspace, cx| {
                    Editor::new_file(workspace, &NewFile, window, cx)
                })
            })
            .expect("window");
        cx.run_until_parked();
        let editor = workspace
            .read_with(cx, |workspace, cx| workspace.active_item_as::<Editor>(cx))
            .expect("an untitled editor");
        (window, workspace, editor)
    }

    /// Every command a Zed action performs has a handler in a workspace window with an
    /// editor focused, so its menu item is enabled and does something. Only checked, never sent:
    /// Reveal in Finder would open Finder.
    #[gpui::test]
    async fn every_zed_mapped_command_is_handled_in_a_workspace_window(
        cx: &mut gpui::TestAppContext,
    ) {
        // Handled outside the workspace by `main` (`cx.on_action`, Go to Line), and checked by
        // the tests of those paths.
        const OUTSIDE_THE_WORKSPACE: &[&str] =
            &["IDM_FILE_EXIT", "IDM_ABOUT", "IDM_SEARCH_GOTOLINE"];
        let (window, _, editor) = window_with_an_editor(cx).await;
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        editor.update_in(cx, |editor, window, cx| {
            window.focus(&editor.focus_handle(cx), cx)
        });
        cx.run_until_parked();
        let commands = npp_core::menu::commands();
        let missing = commands
            .iter()
            .find(|(_, _, id)| coverage(*id) == Coverage::Missing)
            .expect("a missing command")
            .2;
        cx.update(|window, cx| {
            assert!(
                !window.is_action_available(&NppMissing { id: missing }, cx),
                "a missing command has no handler"
            );
            let unhandled: Vec<_> = commands
                .iter()
                .map(|(_, _, id)| id.name)
                .filter(|name| !OUTSIDE_THE_WORKSPACE.contains(name))
                .filter_map(|name| zed_action(name).map(|(action, _)| (name, action)))
                .filter(|(_, action)| !window.is_action_available(&**action, cx))
                .map(|(name, _)| name)
                .collect();
            assert!(unhandled.is_empty(), "no handler for {unhandled:?}");
        });
    }

    /// A Zed-performed command sent as `NppCommand`, as its menu item and key send it, reaches the
    /// focused editor (CMD-FUNNEL-1).
    #[gpui::test]
    async fn zed_commands_go_through_the_funnel(cx: &mut gpui::TestAppContext) {
        let (window, _, editor) = window_with_an_editor(cx).await;
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        editor.update_in(cx, |editor, window, cx| {
            editor.set_text("abc", window, cx);
            window.focus(&editor.focus_handle(cx), cx)
        });
        cx.run_until_parked();
        let id = npp_core::menu::commands()
            .into_iter()
            .map(|(_, _, id)| id)
            .find(|id| id.name == "IDM_EDIT_SELECTALL")
            .expect("Select All");
        assert_eq!(coverage(id), Coverage::Zed);
        cx.update(|window, cx| window.dispatch_action(Box::new(NppCommand { id }), cx));
        cx.run_until_parked();
        let selected = editor.update(cx, |editor, cx| {
            let snapshot = editor.display_snapshot(cx);
            editor
                .selections
                .newest::<editor::MultiBufferOffset>(&snapshot)
                .range()
        });
        assert_eq!(selected.start.0..selected.end.0, 0..3);
    }

    /// The Window menu lists the active pane's documents, the active one checked and a dirty one
    /// starred, and choosing one activates its tab (WindowsDlg.cpp:1339-1416, Notepad_plus.cpp:4424).
    #[gpui::test]
    async fn window_menu_lists_open_tabs(cx: &mut gpui::TestAppContext) {
        let (window, workspace, first) = window_with_an_editor(cx).await;
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        first.update_in(cx, |editor, window, cx| editor.set_text("one", window, cx));
        workspace.update_in(cx, |workspace, window, cx| {
            Editor::new_file(workspace, &NewFile, window, cx)
        });
        cx.run_until_parked();
        let state = workspace.read_with(cx, menu_state);
        assert_eq!(state.documents.len(), 2);
        assert!(state.documents[0].starts_with("1: ") && state.documents[0].ends_with('*'));
        assert!(state.documents[1].starts_with("2: ") && !state.documents[1].ends_with('*'));
        assert_eq!(state.active, Some(1));
        let menus = app_menus(&state, None);
        let window_menu = menus
            .iter()
            .find(|menu| menu.name.as_ref() == "Window")
            .expect("a Window menu");
        let shown: Vec<(String, bool)> = window_menu
            .items
            .iter()
            .filter_map(|item| match item {
                MenuItem::Action {
                    name,
                    action,
                    checked,
                    ..
                } if action.name() == "tessera::NppWindowDocument" => {
                    Some((name.to_string(), *checked))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            shown,
            [
                (state.documents[0].clone(), false),
                (state.documents[1].clone(), true)
            ]
        );
        cx.update(|window, cx| window.dispatch_action(Box::new(NppWindowDocument { pos: 0 }), cx));
        cx.run_until_parked();
        let active = workspace.read_with(cx, |workspace, cx| {
            workspace.active_pane().read(cx).active_item_index()
        });
        assert_eq!(active, 0);
    }

    /// Begin/End Select (ScintillaEditView.cpp:3025-3039): the first press stores the caret, the
    /// second selects to it; in column mode as a rectangle Sort Lines reads back, across a tab. While
    /// started, its item is checked and the sibling disabled (NppCommands.cpp:929-932).
    /// EDIT-LINECOPY-1: with `lineCopyCutWithoutSelection` off, Cut and Copy are greyed while
    /// nothing is selected and the menu bar follows the selection (`checkClipboard`,
    /// `Notepad_plus.cpp:2710-2731`); on, they stay enabled.
    #[gpui::test]
    async fn cut_and_copy_grey_without_a_selection_when_config_says(cx: &mut gpui::TestAppContext) {
        use editor::MultiBufferOffset;
        use gpui::BorrowAppContext as _;
        let (window, workspace, editor) = window_with_an_editor(cx).await;
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        let select = |range: std::ops::Range<usize>, cx: &mut gpui::VisualTestContext| {
            editor.update_in(cx, |editor, window, cx| {
                window.focus(&editor.focus_handle(cx), cx);
                editor.change_selections(Default::default(), window, cx, |s| {
                    s.select_ranges([MultiBufferOffset(range.start)..MultiBufferOffset(range.end)])
                });
            });
            cx.run_until_parked();
        };
        let greyed = |cx: &mut gpui::VisualTestContext| {
            let state = workspace.read_with(cx, menu_state);
            let edit = app_menus(&state, None)
                .into_iter()
                .find(|menu| menu.name.as_ref() == "Edit")
                .expect("an Edit menu");
            let disabled = |wanted: &str| {
                edit.items.iter().find_map(|item| match item {
                    MenuItem::Action { name, disabled, .. }
                        if name.as_ref().starts_with(wanted) =>
                    {
                        Some(*disabled)
                    }
                    _ => None,
                })
            };
            (disabled("Cut"), disabled("Copy"))
        };
        editor.update_in(cx, |editor, window, cx| {
            editor.set_text("ab\ncd\n", window, cx)
        });
        select(1..1, cx);
        assert_eq!(greyed(cx), (Some(false), Some(false)), "on by default");
        cx.update(|_, cx| {
            cx.update_global::<crate::preferences::Preferences, _>(|preferences, _| {
                assert!(preferences.change(
                    "ScintillaPrimaryView",
                    Some("lineCopyCutWithoutSelection"),
                    "no"
                ));
            })
        });
        select(1..1, cx);
        assert_eq!(
            greyed(cx),
            (Some(true), Some(true)),
            "off, nothing selected"
        );
        assert_eq!(
            cx.update(|_, cx| shown(cx)
                .and_then(|shown| shown.document)
                .map(|d| menu_state::greys("IDM_EDIT_CUT", &d))),
            Some(true)
        );
        select(0..2, cx);
        assert_eq!(greyed(cx), (Some(false), Some(false)), "off, a selection");
        assert_eq!(
            cx.update(|_, cx| shown(cx)
                .and_then(|shown| shown.document)
                .map(|d| menu_state::greys("IDM_EDIT_CUT", &d))),
            Some(false),
            "the menu bar follows the selection"
        );
    }

    #[gpui::test]
    async fn begin_end_select_selects_a_stream_or_a_rectangle(cx: &mut gpui::TestAppContext) {
        use editor::MultiBufferOffset;
        let (window, workspace, editor) = window_with_an_editor(cx).await;
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        let command = |name: &str| {
            npp_core::menu::commands()
                .into_iter()
                .map(|(_, _, id)| id)
                .find(|id| id.name == name)
                .expect("in the menu")
        };
        let caret = |at: usize, cx: &mut gpui::VisualTestContext| {
            editor.update_in(cx, |editor, window, cx| {
                window.focus(&editor.focus_handle(cx), cx);
                editor.change_selections(Default::default(), window, cx, |s| {
                    s.select_ranges([MultiBufferOffset(at)..MultiBufferOffset(at)])
                });
            });
        };
        let send = |name: &str, cx: &mut gpui::VisualTestContext| {
            let id = command(name);
            cx.update(|window, cx| window.dispatch_action(Box::new(NppCommand { id }), cx));
            cx.run_until_parked();
        };
        let selections = |cx: &mut gpui::VisualTestContext| {
            editor.update(cx, |editor, cx| {
                let snapshot = editor.display_snapshot(cx);
                editor
                    .selections
                    .all::<MultiBufferOffset>(&snapshot)
                    .into_iter()
                    .map(|s| (s.start.0, s.end.0))
                    .collect::<Vec<_>>()
            })
        };
        editor.update_in(cx, |editor, window, cx| {
            editor.set_text("\tb\n    a", window, cx)
        });
        caret(0, cx);
        send("IDM_EDIT_BEGINENDSELECT", cx);
        let state = workspace.read_with(cx, menu_state);
        assert_eq!(state.begin_select, Some(false));
        let edit_menu = app_menus(&state, None)
            .into_iter()
            .find(|menu| menu.name.as_ref() == "Edit")
            .expect("an Edit menu");
        let flags = |name: &str| {
            edit_menu.items.iter().find_map(|item| match item {
                MenuItem::Action {
                    name: label,
                    checked,
                    disabled,
                    ..
                } if label.as_ref() == name => Some((*checked, *disabled)),
                _ => None,
            })
        };
        assert_eq!(flags("Begin/End Select"), Some((true, false)));
        assert_eq!(
            flags("Begin/End Select in Column Mode"),
            Some((false, true))
        );
        caret(4, cx);
        send("IDM_EDIT_BEGINENDSELECT", cx);
        assert_eq!(selections(cx), [(0, 4)]);
        let state = workspace.read_with(cx, menu_state);
        assert_eq!(state.begin_select, None);
        // Column mode, from after the tab (display column 4) to after "a" (column 5).
        caret(1, cx);
        send("IDM_EDIT_BEGINENDSELECT_COLUMNMODE", cx);
        caret(8, cx);
        send("IDM_EDIT_BEGINENDSELECT_COLUMNMODE", cx);
        assert_eq!(selections(cx), [(1, 2), (7, 8)]);
        // While one variant is started the other is disabled, but GPUI still sends a disabled
        // item's action (gpui_macos platform.rs:1536-1559), so the handler refuses it.
        caret(0, cx);
        send("IDM_EDIT_BEGINENDSELECT_COLUMNMODE", cx);
        caret(4, cx);
        send("IDM_EDIT_BEGINENDSELECT", cx);
        assert_eq!(
            selections(cx),
            [(4, 4)],
            "the disabled variant selected nothing"
        );
        let state = workspace.read_with(cx, menu_state);
        assert_eq!(
            state.begin_select,
            Some(true),
            "and left the column start alone"
        );
        send("IDM_EDIT_BEGINENDSELECT_COLUMNMODE", cx);
        assert_eq!(selections(cx), [(0, 1), (3, 4)]);
        caret(1, cx);
        send("IDM_EDIT_BEGINENDSELECT_COLUMNMODE", cx);
        caret(8, cx);
        send("IDM_EDIT_BEGINENDSELECT_COLUMNMODE", cx);
        send("IDM_EDIT_SORTLINES_LEXICOGRAPHIC_ASCENDING", cx);
        assert_eq!(editor.read_with(cx, |e, cx| e.text(cx)), "    a\n\tb");
    }

    /// With the base layer's popup contexts, Enter in an open completion menu accepts the
    /// completion instead of inserting a newline (Z/assets/keymaps/default-macos.json:902-907).
    #[gpui::test]
    async fn enter_accepts_a_completion(cx: &mut gpui::TestAppContext) {
        cx.update(crate::keymap::load);
        let (window, _, editor) = window_with_an_editor(cx).await;
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        editor.update_in(cx, |editor, window, cx| {
            editor.set_text("alphabet al", window, cx);
            window.focus(&editor.focus_handle(cx), cx);
            editor.move_to_end(&editor_actions::MoveToEnd, window, cx);
        });
        cx.run_until_parked();
        cx.dispatch_action(editor_actions::ShowWordCompletions);
        cx.run_until_parked();
        assert!(
            editor.read_with(cx, |editor, _| editor.has_visible_completions_menu()),
            "the completion menu is open"
        );
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        assert_eq!(
            editor.read_with(cx, |editor, cx| editor.text(cx)),
            "alphabet alphabet"
        );
    }

    /// FILE-DIR-1: File > Open's panel is the one `openSaveDir` governs: with `value` 1, the
    /// folder it returns in becomes `lastUsedDirPath` (`CustomFileDialog.cpp:875-881`), and the
    /// chosen file opens.
    #[gpui::test]
    async fn file_open_remembers_its_folder(cx: &mut gpui::TestAppContext) {
        let (window, workspace, _) = window_with_an_editor(cx).await;
        let folder = tempfile::tempdir().expect("folder");
        let root = folder.path().canonicalize().expect("canonical");
        let chosen = root.join("chosen.txt");
        std::fs::write(&chosen, "x\n").expect("seed");
        cx.update(|cx| {
            cx.global_mut::<crate::preferences::Preferences>().change(
                "openSaveDir",
                Some("value"),
                "1",
            );
        });
        let id = npp_core::menu::commands()
            .into_iter()
            .map(|(_, _, id)| id)
            .find(|id| id.name == "IDM_FILE_OPEN")
            .expect("File > Open");
        window
            .update(cx, |_, window, cx| {
                workspace.update(cx, |workspace, cx| run(workspace, id, window, cx))
            })
            .expect("window");
        cx.run_until_parked();
        assert!(cx.did_prompt_for_paths(), "the open panel");
        let picked = chosen.clone();
        cx.simulate_path_prompt_response(move |_| Some(vec![picked]));
        cx.run_until_parked();
        let kept = cx.update(|cx| {
            cx.global::<crate::preferences::Preferences>()
                .config
                .value("openSaveDir", Some("lastUsedDirPath"))
                .map(str::to_owned)
        });
        assert_eq!(kept, Some(root.to_string_lossy().into_owned()));
    }

    /// A browser that is not installed has its View Current File in item greyed out. AppKit
    /// greys an item whose action no handler takes (`Z/gpui_macos/src/platform.rs:1536-1559`
    /// ignores `disabled`), so the item carries the unhandled `NppMissing`.
    #[test]
    fn a_missing_browser_is_greyed_out() {
        let state = MenuState {
            missing_browsers: vec!["IDM_VIEW_IN_CHROME"],
            ..Default::default()
        };
        let mut actions = Vec::new();
        fn walk(items: &[MenuItem], actions: &mut Vec<(String, &'static str)>) {
            for item in items {
                match item {
                    MenuItem::Action { name, action, .. } => {
                        actions.push((name.to_string(), action.name()))
                    }
                    MenuItem::Submenu(menu) => walk(&menu.items, actions),
                    _ => {}
                }
            }
        }
        for menu in app_menus(&state, None) {
            walk(&menu.items, &mut actions);
        }
        let action = |name: &str| actions.iter().find(|(n, _)| n == name).map(|(_, a)| *a);
        assert_eq!(action("Chrome"), Some("tessera::NppMissing"));
        assert_eq!(action("Firefox"), Some("tessera::NppCommand"));
    }

    /// Start Recording is greyed while recording and Stop Recording while not, and Playback while
    /// recording or with no macro (`Notepad_plus.cpp:2838-2846`), through the unhandled action as
    /// a missing command is.
    #[test]
    fn start_and_stop_recording_grey_each_other_out() {
        fn actions(state: &MenuState) -> Vec<(String, &'static str)> {
            fn walk(items: &[MenuItem], out: &mut Vec<(String, &'static str)>) {
                for item in items {
                    match item {
                        MenuItem::Action { name, action, .. } => {
                            out.push((name.to_string(), action.name()))
                        }
                        MenuItem::Submenu(menu) => walk(&menu.items, out),
                        _ => {}
                    }
                }
            }
            let mut out = Vec::new();
            for menu in app_menus(state, None) {
                walk(&menu.items, &mut out);
            }
            out
        }
        let action = |state: &MenuState, name: &str| {
            actions(state)
                .into_iter()
                .find(|(n, _)| n == name)
                .map(|(_, a)| a)
        };
        let idle = MenuState::default();
        let recording = MenuState {
            recording: true,
            ..Default::default()
        };
        assert_eq!(
            action(&idle, "Start Recording"),
            Some("tessera::NppCommand")
        );
        assert_eq!(action(&idle, "Stop Recording"), Some("tessera::NppMissing"));
        assert_eq!(
            action(&recording, "Start Recording"),
            Some("tessera::NppMissing")
        );
        assert_eq!(
            action(&recording, "Stop Recording"),
            Some("tessera::NppCommand")
        );
        // Playback needs a macro and no recording (Notepad_plus.cpp:2842).
        let recorded = MenuState {
            has_macro: true,
            ..Default::default()
        };
        assert_eq!(action(&idle, "Playback"), Some("tessera::NppMissing"));
        assert_eq!(action(&recorded, "Playback"), Some("tessera::NppCommand"));
        let both = MenuState {
            has_macro: true,
            recording: true,
            ..Default::default()
        };
        assert_eq!(action(&both, "Playback"), Some("tessera::NppMissing"));
    }

    /// The saved macros and Run commands follow each menu's own items between separators,
    /// consecutive items of one folder in a submenu, then the Shortcut Mapper item
    /// (`Notepad_plus.cpp:551-570`, `Parameters.cpp:976-1040`); Save Current Recorded Macro and
    /// Run a Macro Multiple Times grey as Notepad++ greys them (`Notepad_plus.cpp:2843-2845`).
    #[test]
    fn saved_macros_and_commands_are_listed_and_greyed() {
        fn tail(state: &MenuState, menu: &str) -> Vec<String> {
            let menu = app_menus(state, None)
                .into_iter()
                .find(|m| m.name.as_ref() == menu)
                .expect("the menu");
            let names: Vec<String> = menu
                .items
                .iter()
                .map(|item| match item {
                    MenuItem::Action { name, .. } => name.to_string(),
                    MenuItem::Submenu(sub) => format!(
                        "{} > {}",
                        sub.name,
                        sub.items
                            .iter()
                            .filter_map(|i| match i {
                                MenuItem::Action { name, .. } => Some(name.to_string()),
                                _ => None,
                            })
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                    MenuItem::Separator => "-".to_string(),
                    _ => "?".to_string(),
                })
                .collect();
            names[names.len() - 5..].to_vec()
        }
        fn action(state: &MenuState, name: &str) -> Option<&'static str> {
            fn walk(items: &[MenuItem], name: &str) -> Option<&'static str> {
                items.iter().find_map(|item| match item {
                    MenuItem::Action {
                        name: n, action, ..
                    } if n.as_ref() == name => Some(action.name()),
                    MenuItem::Submenu(menu) => walk(&menu.items, name),
                    _ => None,
                })
            }
            app_menus(state, None)
                .iter()
                .find_map(|menu| walk(&menu.items, name))
        }
        let state = MenuState {
            macros: vec![
                (String::new(), "Trim".into()),
                ("Tools".into(), "A".into()),
                ("Tools".into(), "B".into()),
            ],
            run_commands: vec![(String::new(), "Make".into())],
            ..Default::default()
        };
        assert_eq!(
            tail(&state, "Macro"),
            [
                "-",
                "Trim",
                "Tools > A, B",
                "-",
                "Modify Shortcut/Delete Macro..."
            ]
        );
        assert_eq!(
            tail(&state, "Run")[2..],
            ["Make", "-", "Modify Shortcut/Delete Command..."]
        );
        assert_eq!(action(&state, "Trim"), Some("tessera::NppCommand"));
        let save = "Save Current Recorded Macro...";
        let multi = "Run a Macro Multiple Times...";
        let idle = MenuState::default();
        assert_eq!(action(&idle, save), Some("tessera::NppMissing"));
        assert_eq!(action(&idle, multi), Some("tessera::NppMissing"));
        let recorded = MenuState {
            has_macro: true,
            ..Default::default()
        };
        assert_eq!(action(&recorded, save), Some("tessera::NppCommand"));
        assert_eq!(action(&recorded, multi), Some("tessera::NppCommand"));
        let saved = MenuState {
            has_macro: true,
            macro_saved: true,
            ..Default::default()
        };
        assert_eq!(action(&saved, save), Some("tessera::NppMissing"));
        // Saved macros alone enable Run Multiple, even while recording.
        let only_saved = MenuState {
            recording: true,
            ..state.clone()
        };
        assert_eq!(action(&only_saved, multi), Some("tessera::NppCommand"));
        assert_eq!(action(&only_saved, save), Some("tessera::NppMissing"));
    }

    /// Column Mode... shows Notepad++'s tip (NppCommands.cpp:1917).
    #[gpui::test]
    async fn column_mode_shows_its_tip(cx: &mut gpui::TestAppContext) {
        let (window, _, _) = window_with_an_editor(cx).await;
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        let id = npp_core::menu::commands()
            .into_iter()
            .map(|(_, _, id)| id)
            .find(|id| id.name == "IDM_EDIT_COLUMNMODETIP")
            .expect("in the menu");
        cx.update(|window, cx| window.dispatch_action(Box::new(NppCommand { id }), cx));
        cx.run_until_parked();
        assert!(cx.has_pending_prompt(), "the tip is shown");
    }

    /// Edit > EOL Conversion offers all three of Notepad++'s, Macintosh (CR) included (ENC-EOL-1).
    #[test]
    fn eol_conversions_cover_windows_unix_and_mac() {
        assert_eq!(
            conversion("IDM_FORMAT_TODOS", 0),
            Some(Conversion::Eol(Eol::Windows))
        );
        assert_eq!(
            conversion("IDM_FORMAT_TOUNIX", 0),
            Some(Conversion::Eol(Eol::Unix))
        );
        assert_eq!(
            conversion("IDM_FORMAT_TOMAC", 0),
            Some(Conversion::Eol(Eol::Mac))
        );
    }

    /// `langsExcluded` takes the excluded languages out of the Language menu; compact, a letter
    /// submenu left empty goes too; `langMenuCompact="no"` lists the languages flat
    /// (`Notepad_plus.cpp:279-281`, `:637-660`).
    #[test]
    fn language_menu_follows_langs_excluded() {
        use npp_core::formats::langs::LangType;
        let language = |shape: lang_menu::Shape| {
            let state = MenuState {
                language_shape: shape,
                ..MenuState::default()
            };
            app_menus(&state, None)
                .into_iter()
                .find(|menu| menu.name.as_ref() == "Language")
                .expect("a Language menu")
                .items
        };
        let names = |items: &[MenuItem]| -> Vec<String> {
            items
                .iter()
                .filter_map(|item| match item {
                    MenuItem::Submenu(menu) => Some(format!("[{}]", menu.name)),
                    MenuItem::Action { name, .. } => Some(name.to_string()),
                    _ => None,
                })
                .collect()
        };
        let mut groups = [0u8; 13];
        for lang in [LangType::Objc, LangType::Oscript, LangType::Php] {
            let bit = LangType::ALL
                .iter()
                .position(|l| *l == lang)
                .expect("a LangType");
            groups[bit / 8] |= 1 << (bit % 8);
        }
        let compact = names(&language(lang_menu::Shape::new(groups, true)));
        assert!(compact.contains(&"[N]".to_owned()) && !compact.contains(&"[O]".to_owned()));
        let p = language(lang_menu::Shape::new(groups, true))
            .into_iter()
            .find_map(|item| match item {
                MenuItem::Submenu(menu) if menu.name.as_ref() == "P" => Some(names(&menu.items)),
                _ => None,
            })
            .expect("a P submenu");
        assert!(
            p.contains(&"Perl".to_owned()) && !p.contains(&"PHP".to_owned()),
            "{p:?}"
        );
        let flat = names(&language(lang_menu::Shape::new(groups, false)));
        assert!(flat.contains(&"Perl".to_owned()), "{flat:?}");
        assert!(
            !flat
                .iter()
                .any(|n| n == "PHP" || n == "Objective-C" || n == "[P]")
        );
        assert!(flat.contains(&"Define your language...".to_owned()));
        let default = names(&language(lang_menu::Shape::default()));
        assert!(default.contains(&"[O]".to_owned()));
    }
}
