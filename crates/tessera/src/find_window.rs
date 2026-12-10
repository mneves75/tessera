//! Tessera's Find window (SRCH-MAC-1): one floating window per app, acting on the active
//! document of the workspace window that last opened it. Its state, the dialog's options, the
//! Find what text and history and the status line, lives in [`FindDialog`] for the session, so
//! closing the window keeps it and Find Next keeps working (`NppCommands.cpp:1601-1634`).
//! It shows the Find, Replace and Mark tabs.

use std::any::TypeId;
use std::collections::HashMap;

use editor::{Editor, EditorEvent, actions::SelectNext};
use gpui::{
    Action, AnyWindowHandle, App, AppContext as _, Bounds, Context, Entity, FocusHandle, Focusable,
    Global, IntoElement, MenuItem, ParentElement as _, Render, Styled as _, Subscription,
    TitlebarOptions, Window, WindowBounds, WindowHandle, WindowKind, WindowOptions, actions, div,
    px, size,
};
use npp_core::search::dialog::{Check, Control, Dialog, Tab};
use npp_core::search::marks::{self, MarkOptions};
use npp_core::search::settings;
use npp_core::search::status::{self, Kind, Line};
use npp_core::search::{Direction, Mode};
use ui::{
    Button, Checkbox, Color, Label, LabelSize, ToggleState, Tooltip, h_flex, prelude::*, v_flex,
};
use util::ResultExt as _;
use workspace::{MoveItemToPaneInDirection, MultiWorkspace, Workspace, pane::ActivateItem};

use crate::find::{self, Outcome, Query, Replaced, ReplacedOne};
use crate::find_in_files::{Files, ReplacedIn, Scope};
use crate::menus::{NppCommand, NppMissing};
use crate::preferences::Preferences;
use crate::results::{FindAll, InWhat, ResultsPanel};

actions!(
    find_window,
    [
        /// Seeds Find what without showing the dialog (MAC-FIND-1).
        UseSelectionForFind,
        /// The default button: the dialog's direction, reversed with Shift (`IDOK`, `:2127-2137`).
        FindNext,
        /// Shift+Return: the default button with the direction reversed.
        FindNextReversed,
        /// Find Next inside the dialog: down (`IDC_FINDNEXT`, `:2123-2126`).
        FindDown,
        /// Find Previous inside the dialog: up (`IDC_FINDPREV`, `:2119-2122`).
        FindUp,
        /// Count (`IDCCOUNTALL`, `:2605-2645`).
        Count,
        /// Close (`IDCANCEL`, `:2086-2090`): hides the dialog, clearing its status line.
        Close,
        /// Down in Find what: the next, older history entry (SRCH-MAC-1).
        HistoryOlder,
        /// Up in Find what: the previous, newer history entry (SRCH-MAC-1).
        HistoryNewer,
        /// Replace (`IDREPLACE`, `:2326-2345`), on the Replace tab.
        Replace,
        /// Replace All (`IDREPLACEALL`, `:2542-2604`), on the Replace tab.
        ReplaceAll,
        /// Mark All (`IDCMARKALL`, `:2659-2712`), on the Mark tab.
        MarkAll,
        /// Clear all marks (`IDC_CLEAR_ALL`, `:2713-2722`), on the Mark tab.
        ClearMarks,
        /// Copy Marked Text (`IDC_COPY_MARKED_TEXT`, `:2724-2728`), on the Mark tab.
        CopyMarked,
        /// Find All in Current Document (`IDC_FINDALL_CURRENTFILE`, `:2372-2384`).
        FindAllCurrent,
        /// Find All in All Opened Documents (`IDC_FINDALL_OPENEDFILES`, `:2355-2370`), on the
        /// Find tab.
        FindAllOpened,
        /// Find All on the Find in Files tab (`IDD_FINDINFILES_FIND_BUTTON`, `:2386-2435`).
        FindInFiles,
        /// Replace in Files (`IDD_FINDINFILES_REPLACEINFILES`, `:2437-2476`).
        ReplaceInFiles,
        /// Replace All in All Opened Documents (`IDC_REPLACE_OPENEDFILES`, `:2517-2540`), on the
        /// Replace tab.
        ReplaceInOpened,
    ]
);

/// `FINDREPLACE_MAXLENGTH` (`NppConstants.h:295`): Find what holds at most this many UTF-16 units.
const MAX_LENGTH: usize = 16383;

/// `HighlightKey` slot past `marks::LAYERS`, `incremental`, `smart_highlight`, `edge`, and
/// `matching` (`LAYERS + 1..=4`) so Find dialog's "Highlight all matches" never collides.
const HIGHLIGHT_LAYER: usize = marks::LAYERS + 5;
const HIGHLIGHT_MATCHES: editor::HighlightKey =
    editor::HighlightKey::HighlightsTreeView(HIGHLIGHT_LAYER);
const HIGHLIGHT_COLOUR: u32 = 0xFFAA0064;

/// `<GUIConfig name="Searching">` as `config.xml` holds it now (SRCH-CFG-1): Notepad++ reads
/// `NppGUI` at each use, so a Preferences change applies to the next search.
fn searching(cx: &App) -> settings::Searching {
    match cx.try_global::<Preferences>() {
        Some(preferences) => settings::Searching::read(&preferences.config),
        None => settings::Searching::read(&Default::default()),
    }
}

/// What the Find in Files or Find in Projects tab searches.
enum Where {
    Folder(Scope),
    Projects(npp_core::search::filters::Filters),
}

/// Explicit Find in Files / Replace in Files session state (`docs/formal/find-session/`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum FilesSession {
    #[default]
    Idle,
    Searching {
        generation: u64,
    },
    ReplacingInFiles,
}

/// RAII guard resetting `FilesSession::ReplacingInFiles` on cancel or drop.
struct ReplaceSessionGuard {
    app: gpui::AsyncApp,
    state: Entity<FindDialog>,
    active: bool,
}

impl ReplaceSessionGuard {
    fn clear(&mut self) {
        if self.active {
            self.active = false;
            let state = self.state.clone();
            let _ = self.app.update(|cx| {
                state.update(cx, |state, _| {
                    if state.session == FilesSession::ReplacingInFiles {
                        state.session = FilesSession::Idle;
                    }
                });
            });
        }
    }
}

impl Drop for ReplaceSessionGuard {
    fn drop(&mut self) {
        self.clear();
    }
}

/// The dialog's state for the session.
pub(crate) struct FindDialog {
    pub(crate) dialog: Dialog,
    /// Find what, as the field shows it.
    pub(crate) text: String,
    /// Find what's history, newest first (SRCH-HIST-1).
    pub(crate) history: Vec<String>,
    /// Replace with, as the field shows it: kept when the window closes, which only hides
    /// Notepad++'s dialog (`:2087-2090`).
    pub(crate) replacement: String,
    /// Replace with's history, newest first (SRCH-HIST-1).
    pub(crate) replace_history: Vec<String>,
    /// The Find in Files tab's Filters and Directory, as the fields show them, and their
    /// histories, newest first (`addText2Combo`, `:2394`, `:2409`).
    pub(crate) filters: String,
    pub(crate) directory: String,
    pub(crate) filter_history: Vec<String>,
    pub(crate) directory_history: Vec<String>,
    /// "In all sub-folders" (`isFifRecuisive`, on by default) and "In hidden folders" (off).
    pub(crate) walk: npp_core::search::filters::Walk,
    /// `<FindHistory>`'s other attributes as the dialog holds them: the caps, the Find in
    /// Projects boxes, transparency, two-buttons mode (SRCH-CFG-1).
    pub(crate) saved: settings::FindHistory,
    /// `monospacedFontFindDlg` as read when the dialog was created: the fields take the
    /// buffer font (`FindReplaceDlg.cpp`'s `_hMonospaceFont`, read once, "Need to restart").
    monospaced: bool,
    /// `<GUIConfig name="FindWindowPosition">` as read, and as the window last stood: its frame
    /// (`_findWindowPos`) and less mode (`_findWindowLessMode`, `Parameters.cpp:6473-6504`).
    pub(crate) position: settings::WindowPosition,
    /// The window's frame when it last moved or resized, kept after it closes as Notepad++
    /// keeps the hidden dialog's.
    frame: Option<Bounds<gpui::Pixels>>,
    /// The status line, set only while the window is open (`setStatusbarMessage`, `:4433-4484`).
    pub(crate) status: Option<Line>,
    /// The workspace window the dialog acts on.
    owner: Option<AnyWindowHandle>,
    pub(crate) window: Option<WindowHandle<FindWindow>>,
    /// Active Find in Files / Replace in Files session state.
    pub(crate) session: FilesSession,
    next_search_gen: u64,
    /// Find/Replace tab "Highlight all matches" (`findDlgHighlightMatches` parity).
    pub(crate) highlight_matches: bool,
}

impl FindDialog {
    pub(crate) fn is_replacing_in_files(&self) -> bool {
        self.session == FilesSession::ReplacingInFiles
    }
}

struct Global_(Entity<FindDialog>);

impl Global for Global_ {}

/// The dialog's state, once it was opened this session (`isCreated`).
pub(crate) fn dialog(cx: &App) -> Option<Entity<FindDialog>> {
    cx.try_global::<Global_>().map(|global| global.0.clone())
}

/// `config.xml` as the preferences hold it; the defaults before they are loaded.
fn config(cx: &App) -> npp_core::formats::config::Config {
    cx.try_global::<Preferences>()
        .map(|preferences| preferences.config.clone())
        .unwrap_or_default()
}

/// The dialog as created: its boxes and its four combo boxes filled from `<FindHistory>`
/// (`fillFindHistory`, `:402-488`, `fillComboHistory`, `:490-508`).
fn dialog_or_create(cx: &mut App) -> Entity<FindDialog> {
    if let Some(dialog) = dialog(cx) {
        return dialog;
    }
    let config = config(cx);
    let saved = settings::FindHistory::read(&config);
    let lists = &config.find_lists;
    let (history, text) = settings::fill(&lists.finds);
    let (replace_history, replacement) = settings::fill(&lists.replaces);
    let (filter_history, filters) = settings::fill(&lists.filters);
    let (directory_history, directory) = settings::fill(&lists.paths);
    let state = cx.new(|_| FindDialog {
        dialog: Dialog::new(saved.history.clone(), saved.regex_backward),
        text,
        history,
        replacement,
        replace_history,
        filters,
        directory,
        filter_history,
        directory_history,
        walk: npp_core::search::filters::Walk {
            sub_folders: saved.fif_recursive,
            hidden_folders: saved.fif_hidden,
        },
        saved,
        monospaced: settings::Searching::read(&config).monospaced_font,
        position: settings::WindowPosition::read(&config),
        frame: None,
        status: None,
        owner: None,
        window: None,
        session: FilesSession::Idle,
        next_search_gen: 0,
        highlight_matches: false,
    });
    cx.set_global(Global_(state.clone()));
    state
}

/// Before the exit write (`NppBigSwitch.cpp:3019-3021`): the dialog's position
/// (`saveGUIParams`, `Notepad_plus.cpp:1005-1013`) and `saveFindHistory`
/// (`FindReplaceDlg.cpp:510-519`), which saves nothing unless the dialog was created this
/// session. The incremental bar's boxes are written as they change, so they are kept.
pub(crate) fn before_quit(cx: &mut App) {
    let Some(state) = dialog(cx) else {
        return;
    };
    if !cx.has_global::<Preferences>() {
        return;
    }
    let open = state.read(cx).window;
    let frame = open
        .and_then(|window| window.update(cx, |_, window, _| window.bounds()).ok())
        .or(state.read(cx).frame);
    let state = state.read(cx);
    let mut position = state.position;
    if let Some(frame) = frame {
        position.left = frame.origin.x.as_f32() as i32;
        position.top = frame.origin.y.as_f32() as i32;
        position.right = position.left + frame.size.width.as_f32() as i32;
        position.bottom = position.top + frame.size.height.as_f32() as i32;
    }
    let mut saved = state.saved.clone();
    saved.history = state.dialog.history.clone();
    saved.fif_recursive = state.walk.sub_folders;
    saved.fif_hidden = state.walk.hidden_folders;
    let caps = saved.caps;
    let lists = npp_core::formats::config::FindLists {
        paths: settings::save(
            &state.directory_history,
            &state.directory,
            caps.paths,
            false,
        ),
        filters: settings::save(&state.filter_history, &state.filters, caps.filters, true),
        finds: settings::save(&state.history, &state.text, caps.finds, false),
        replaces: settings::save(
            &state.replace_history,
            &state.replacement,
            caps.replaces,
            true,
        ),
    };
    let config = &mut cx.global_mut::<Preferences>().config;
    saved.incremental = settings::FindHistory::read(config).incremental;
    saved.write(config);
    config.find_lists = lists;
    position.write(config);
}

/// The incremental bar's Match case, Highlight all and Count boxes as `config.xml` holds them
/// (`FindReplaceDlg.cpp:6507-6509`), for `incremental.rs` to start from.
pub(crate) fn incremental(cx: &App) -> settings::Incremental {
    settings::FindHistory::read(&config(cx)).incremental
}

/// A click on one of the bar's boxes writes it to `<FindHistory>` at once (`:6566-6579`), so
/// the exit write keeps it whether or not the Find dialog was opened. Called by `incremental.rs`.
pub(crate) fn set_incremental(boxes: settings::Incremental, cx: &mut App) {
    if !cx.has_global::<Preferences>() {
        return;
    }
    let config = &mut cx.global_mut::<Preferences>().config;
    let mut saved = settings::FindHistory::read(config);
    saved.incremental = boxes;
    saved.write_incremental(config);
}

impl FindDialog {
    fn is_open(&self, cx: &App) -> bool {
        self.window
            .is_some_and(|window| cx.windows().contains(&window.into()))
    }
}

/// Find… and Replace… (`IDM_SEARCH_FIND`, `IDM_SEARCH_REPLACE`, `NppCommands.cpp:1556-1575`):
/// opens the dialog on `tab` (`doDialog`) for `owner`, the workspace window, and fills Find what
/// from `editor`'s selection (`setSearchTextWithSettings`, `:5718-5733`, SRCH-FILL-1).
pub(crate) fn open(editor: Option<Entity<Editor>>, tab: Tab, owner: &mut Window, cx: &mut App) {
    let searching = searching(cx);
    let fill = editor
        .as_ref()
        .filter(|_| searching.fill_with_selected)
        .and_then(|editor| selection_query(editor, &searching, owner, cx));
    let state = dialog_or_create(cx);
    let handle = owner.window_handle();
    let filter = editor
        .as_ref()
        .filter(|_| state.read(cx).saved.fif_filter_follows_doc)
        .map(|editor| settings::filter_following(document_extensions(editor, cx).as_deref()));
    let directory = searching
        .fill_dir_from_active_doc
        .then(|| {
            let folder = editor
                .as_ref()
                .and_then(|editor| document_folder(editor, cx));
            let preferences = cx.try_global::<Preferences>()?;
            settings::working_folder(&preferences.config, folder.as_deref())
        })
        .flatten();
    state.update(cx, |state, _| {
        state.dialog.tab = tab;
        state.owner = Some(handle);
        if let Some(text) = &fill {
            state.text = text.clone();
        }
        // `setFindReplaceFolderFilter(NULL, NULL)` (`NppCommands.cpp:1571`, `:1648`).
        if let Some(directory) = directory {
            state.directory = directory;
        }
        if let Some(filter) = filter {
            state.filters = filter;
        }
    });
    cx.defer(move |cx| show(&state, cx));
}

fn selection_query(
    editor: &Entity<Editor>,
    searching: &settings::Searching,
    window: &mut Window,
    cx: &mut App,
) -> Option<String> {
    find::selected_text(
        editor,
        searching.fill_threshold,
        searching.fill_select_caret,
        window,
        cx,
    )
    .filter(|text| !text.is_empty())
}

/// A Project panel's Find in Projects... (`IDM_PROJECT_FINDINPROJECTSWS`,
/// `ProjectPanel.cpp:1159-1163`, `NPPM_INTERNAL_FINDINPROJECTS`, `NppBigSwitch.cpp:548-559`): the
/// dialog on its Find in Projects tab with panel `panel` (1-3) alone checked
/// (`setProjectCheckmarks`, `:4933-4960`).
pub(crate) fn open_in_projects(
    panel: usize,
    editor: Option<Entity<Editor>>,
    owner: &mut Window,
    cx: &mut App,
) {
    open(editor, Tab::FindInProjects, owner, cx);
    if let Some(state) = dialog(cx) {
        state.update(cx, |state, cx| {
            state.saved.fif_projects = std::array::from_fn(|n| n + 1 == panel);
            cx.notify();
        });
    }
}

/// The folder of `editor`'s file when it exists (`setWorkingDir`'s `doesDirectoryExist`,
/// `Notepad_plus.cpp:7053`, `:7354`); None for an untitled document.
fn document_folder(editor: &Entity<Editor>, cx: &App) -> Option<String> {
    let buffer = editor.read(cx).buffer().read(cx).as_singleton()?;
    let path = buffer.read(cx).file()?.as_local()?.abs_path(cx);
    let folder = path.parent()?;
    folder
        .is_dir()
        .then(|| folder.to_string_lossy().into_owned())
}

/// The extensions of `editor`'s document language in `langs.xml` (`getLangExtFromLangType`,
/// `Parameters.h:1479-1486`: the first `<Language>` of that id). None for a user-defined
/// language, whose `ext` the highlighter does not hand out (an exception: the filter is `*.*`).
fn document_extensions(editor: &Entity<Editor>, cx: &App) -> Option<String> {
    let buffer = editor.read(cx).buffer().read(cx).as_singleton()?;
    let (lang, _) = crate::highlight::document_language(buffer.entity_id(), cx)?;
    if lang == npp_core::formats::langs::LangType::User {
        return None;
    }
    crate::highlight::langs(cx)
        .languages
        .into_iter()
        .find(|language| language.lang == lang)
        .map(|language| language.ext)
}

/// The window's height, shorter in less mode (`_lesssModeHeight`, `FindReplaceDlg.cpp:1463`).
fn window_height(less: bool) -> gpui::Pixels {
    px(if less { 150. } else { 300. })
}

/// Where the window opens (`FindReplaceDlg.cpp:379-391`): at its last frame this session, else
/// at `FindWindowPosition`'s left and top with its width when the saved height is not 0, kept
/// on a screen (`getViewablePositionRect`); otherwise centred. The height is the window's own.
fn opening_frame(state: &FindDialog, cx: &App) -> Bounds<gpui::Pixels> {
    let height = window_height(state.position.less_mode);
    let saved = match state.frame {
        Some(frame) => Some((
            frame.origin.x.as_f32() as i32,
            frame.origin.y.as_f32() as i32,
            frame.size.width.as_f32() as i32,
        )),
        None => state.position.origin_and_width(),
    };
    let Some((left, top, width)) = saved else {
        return Bounds::centered(None, size(px(560.), height), cx);
    };
    let screens: Vec<[i32; 4]> = cx
        .displays()
        .iter()
        .map(|display| {
            let area = display.visible_bounds();
            [area.left(), area.top(), area.right(), area.bottom()].map(|at| at.as_f32() as i32)
        })
        .collect();
    let bottom = top + height.as_f32() as i32;
    let [left, top, right, _] =
        settings::WindowPosition::viewable([left, top, left + width, bottom], &screens);
    Bounds::new(
        gpui::point(px(left as f32), px(top as f32)),
        size(px((right - left) as f32), height),
    )
}

/// Shows the window, opening it when it is not, with Find what's text selected and focused.
fn show(state: &Entity<FindDialog>, cx: &mut App) {
    if !state.read(cx).is_open(cx) {
        let options = WindowOptions {
            kind: WindowKind::Floating,
            titlebar: Some(TitlebarOptions {
                title: Some("Find".into()),
                ..Default::default()
            }),
            window_bounds: Some(WindowBounds::Windowed(opening_frame(state.read(cx), cx))),
            ..Default::default()
        };
        let state = state.clone();
        let window = cx
            .open_window(options, |window, cx| {
                cx.new(|cx| FindWindow::new(state.clone(), window, cx))
            })
            .log_err();
        state.update(cx, |state, _| {
            state.window = window;
            state.status = None;
        });
    }
    let Some(window) = state.read(cx).window else {
        return;
    };
    window
        .update(cx, |find, window, cx| {
            let text = find.state.read(cx).text.clone();
            find.find_what.update(cx, |field, cx| {
                if field.text(cx) != text {
                    field.set_text(text, window, cx);
                }
                field.select_all(&editor::actions::SelectAll, window, cx);
            });
            let (filters, directory) = {
                let state = find.state.read(cx);
                (state.filters.clone(), state.directory.clone())
            };
            for (field, text) in [
                (&find.filters_field, filters),
                (&find.directory_field, directory),
            ] {
                field.update(cx, |field, cx| {
                    if field.text(cx) != text {
                        field.set_text(text, window, cx);
                    }
                });
            }
            window.focus(&find.find_what.focus_handle(cx), cx);
            window.activate_window();
            find.activate(cx);
        })
        .log_err();
}

/// Find Next and Find Previous from the menu (`NppCommands.cpp:1601-1634`): nothing until the
/// dialog was opened this session; Find what with the dialog's options in `direction`, neither
/// clearing the status line nor adding to the history. Up with Regex is refused.
pub(crate) fn find_next_from_menu(
    editor: &Entity<Editor>,
    direction: Direction,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(state) = dialog(cx) else {
        return;
    };
    let (text, mut options, regex_backward) = {
        let state = state.read(cx);
        (
            state.text.clone(),
            state.dialog.options.clone(),
            state.dialog.regex_backward(),
        )
    };
    if direction == Direction::Up && options.mode == Mode::Regex && !regex_backward {
        regex_backward_refused(&state, window, cx);
        return;
    }
    share_find_what(&text, cx);
    options.direction = direction;
    let scope = state.read(cx).dialog.options.clone();
    let outcome = find::find_next(editor, Query::Text(text), &options, window, cx);
    report(&state, outcome, &scope, cx);
}

/// Select and Find Next and Previous (`NppCommands.cpp:1636-1670`): the dialog is created if it
/// was not, without being shown; the selected text (the word at a caret, at most
/// `fillFindWhatThreshold` characters) becomes Find what and is searched for as Normal text with
/// the dialog's other options, in `direction`.
pub(crate) fn set_and_find(
    editor: &Entity<Editor>,
    direction: Direction,
    window: &mut Window,
    cx: &mut App,
) {
    let state = dialog_or_create(cx);
    let handle = window.window_handle();
    let mut options = state.update(cx, |state, _| {
        state.owner.get_or_insert(handle);
        state.dialog.options.clone()
    });
    options.mode = Mode::Normal;
    options.direction = direction;
    let query = Query::Selected {
        limit: searching(cx).fill_threshold,
    };
    let scope = state.read(cx).dialog.options.clone();
    let outcome = find::find_next(editor, query, &options, window, cx);
    if let Some((text, _)) = &outcome {
        seed_find_what(&state, text.clone(), handle, cx);
    }
    report(&state, outcome, &scope, cx);
}

pub(crate) fn use_selection_for_find(
    workspace: &mut Workspace,
    _: &UseSelectionForFind,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let Some(editor) = workspace.active_item_as::<Editor>(cx) else {
        return;
    };
    let Some(text) = selection_query(&editor, &searching(cx), window, cx) else {
        return;
    };
    let state = dialog_or_create(cx);
    seed_find_what(&state, text, window.window_handle(), cx);
}

fn seed_find_what(state: &Entity<FindDialog>, text: String, owner: AnyWindowHandle, cx: &mut App) {
    share_find_what(&text, cx);
    state.update(cx, |state, _| {
        state.owner = Some(owner);
        state.text = text.clone();
    });
    if let Some(window) = state.read(cx).window {
        window
            .update(cx, |find, window, cx| {
                find.find_what
                    .update(cx, |field, cx| field.set_text(text, window, cx));
            })
            .log_err();
    }
}

fn share_find_what(text: &str, cx: &App) {
    cx.write_to_find_pasteboard(gpui::ClipboardItem::new_string(text.to_owned()));
}

/// Find (Volatile) Next and Previous: the status goes to the dialog's line, with the dialog's
/// scope (`setStatusMessageNotFound` reads `_options`, `:4514`).
pub(crate) fn volatile(
    editor: &Entity<Editor>,
    direction: Direction,
    window: &mut Window,
    cx: &mut App,
) {
    let outcome = find::volatile(editor, direction, window, cx);
    if let Some(state) = dialog(cx) {
        let scope = state.read(cx).dialog.options.clone();
        report(&state, outcome, &scope, cx);
    }
}

/// The status line a Find Next leaves (`processFindNext`, `:3091-3156`, and the callers'
/// wrap messages): wrapped, not found or an invalid regex; a plain match clears it. A not-found
/// line names the scope of `scope`, the options `_options` held during the search: the dialog's
/// own, with the direction its button switched to (`:2119-2137`, read at `:4514`).
fn report(
    state: &Entity<FindDialog>,
    outcome: Option<(String, Outcome)>,
    scope: &npp_core::search::Options,
    cx: &mut App,
) {
    let Some((text, outcome)) = outcome else {
        return;
    };
    let line = match outcome {
        Outcome::Found(found) => status::found(found),
        Outcome::NotFound => Some(status::not_found(&text, scope)),
        Outcome::Failed(npp_core::search::Error::InvalidRegex(message)) => {
            Some(status::invalid_regex(&message))
        }
        Outcome::Failed(error) => Some(status::invalid_regex(&error.to_string())),
    };
    set_status(state, line, cx);
}

/// `setStatusbarMessage` (`:4433-4484`): shown only while the dialog is; `FSNotFound` beeps.
fn set_status(state: &Entity<FindDialog>, line: Option<Line>, cx: &mut App) {
    if line
        .as_ref()
        .is_some_and(|line| line.kind == Kind::NotFound)
    {
        beep(cx);
    }
    state.update(cx, |state, cx| {
        if state.is_open(cx) {
            state.status = line;
            cx.notify();
        }
    });
}
/// `NSBeep`: `FSNotFound`'s `MessageBeep`, unless `<GUIConfig name="MISC" muteSounds="yes">`
/// (`FindReplaceDlg.cpp:4445-4446`). Tests count the beeps instead.
pub(crate) fn beep(cx: &App) {
    let muted = cx
        .try_global::<Preferences>()
        .and_then(|preferences| preferences.config.value("MISC", Some("muteSounds")))
        == Some("yes");
    if muted {
        return;
    }
    #[cfg(test)]
    tests::BEEPS.with(|beeps| beeps.set(beeps.get() + 1));
    #[cfg(not(test))]
    {
        #[link(name = "AppKit", kind = "framework")]
        unsafe extern "C" {
            fn NSBeep();
        }
        // SAFETY: NSBeep takes nothing and only plays the system alert sound.
        unsafe { NSBeep() }
    }
}

/// The user's digit group separator (`Locale.current`, SRCH-MAC-1): `std::locale("")` in an app
/// started from Finder reads no `LANG`.
pub(crate) fn grouping_separator() -> String {
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    // SAFETY: class methods of NSLocale and NSString that return autoreleased objects or a C
    // string they own; each is checked for null before use and copied at once.
    unsafe {
        let locale: *mut AnyObject = msg_send![class!(NSLocale), currentLocale];
        if locale.is_null() {
            return String::new();
        }
        let separator: *mut AnyObject = msg_send![locale, groupingSeparator];
        if separator.is_null() {
            return String::new();
        }
        let utf8: *const std::ffi::c_char = msg_send![separator, UTF8String];
        if utf8.is_null() {
            return String::new();
        }
        std::ffi::CStr::from_ptr(utf8)
            .to_string_lossy()
            .into_owned()
    }
}

/// `regexBackwardMsgBox` (`:4142-4170`): OK shows the dialog on its Find tab.
fn regex_backward_refused(state: &Entity<FindDialog>, window: &mut Window, cx: &mut App) {
    let (title, text) = crate::localization::message(
        cx,
        "FindRegexBackwardDisabled",
        "Regex backward search disabled",
        "By default, backward regex searching is disabled due to potentially unexpected results. \
         To perform a backward search, open the Find dialog and select either normal or extended \
         search mode instead of regular expression.\nPress the OK button to open the Find dialog \
         or set focus on it.\n\nIf you require the backward regex searching feature, consult the \
         user manual for instructions on enabling it.",
        0,
        None,
    );
    let answer = window.prompt(
        gpui::PromptLevel::Info,
        &title,
        Some(&text),
        &["OK", "Cancel"],
        cx,
    );
    let state = state.clone();
    cx.spawn(async move |cx| {
        if answer.await == Ok(0) {
            cx.update(|cx| show(&state, cx));
        }
    })
    .detach();
}

/// Runs `f` on the active editor of the dialog's workspace window.
fn on_owner(
    state: &Entity<FindDialog>,
    cx: &mut App,
    f: impl FnOnce(&Entity<Editor>, &mut Window, &mut App),
) {
    let Some(owner) = state
        .read(cx)
        .owner
        .and_then(|owner| owner.downcast::<MultiWorkspace>())
    else {
        return;
    };
    owner
        .update(cx, |multi, window, cx| {
            let workspace = multi.workspace().clone();
            if let Some(editor) = workspace.read(cx).active_item_as::<Editor>(cx) {
                f(&editor, window, cx);
            }
        })
        .log_err();
}

/// The Find window: a view of [`FindDialog`].
pub(crate) struct FindWindow {
    state: Entity<FindDialog>,
    find_what: Entity<Editor>,
    replace_with: Entity<Editor>,
    filters_field: Entity<Editor>,
    directory_field: Entity<Editor>,
    focus: FocusHandle,
    menu_actions: Vec<Box<dyn Action>>,
    /// The opacity last given to the window (SRCH-MAC-1 transparency).
    pub(crate) alpha: f64,
    /// Active Find in Files task; starting a new one cancels any previous in-flight search.
    find_in_files_task: Option<gpui::Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl FindWindow {
    fn new(state: Entity<FindDialog>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let monospaced = state.read(cx).monospaced;
        let find_what = cx.new(|cx| {
            let mut field = Editor::single_line(window, cx);
            // `setMonospaceFont` (`:1472-1482`): Courier New in Find what alone, which
            // Tessera draws as Menlo (`themes.rs`'s font mapping).
            if monospaced {
                field.set_text_style_refinement(gpui::TextStyleRefinement {
                    font_family: Some("Menlo".into()),
                    ..Default::default()
                });
            }
            field
        });
        let replacement = state.read(cx).replacement.clone();
        let (filters, directory) = {
            let state = state.read(cx);
            (state.filters.clone(), state.directory.clone())
        };
        let filters_field = cx.new(|cx| {
            let mut field = Editor::single_line(window, cx);
            field.set_text(filters, window, cx);
            field
        });
        let directory_field = cx.new(|cx| {
            let mut field = Editor::single_line(window, cx);
            field.set_text(directory, window, cx);
            field
        });
        let replace_with = cx.new(|cx| {
            let mut field = Editor::single_line(window, cx);
            field.set_text(replacement, window, cx);
            field
        });
        let subscriptions = vec![
            cx.observe(&state, |_, _, cx| cx.notify()),
            cx.subscribe(&find_what, |this, field, event: &EditorEvent, cx| {
                if matches!(event, EditorEvent::BufferEdited) {
                    let text = field.read(cx).text(cx);
                    this.state.update(cx, |state, _| state.text = text);
                    this.refresh_highlight_matches(cx);
                }
            }),
            cx.subscribe(&replace_with, |this, field, event: &EditorEvent, cx| {
                if matches!(event, EditorEvent::BufferEdited) {
                    let text = field.read(cx).text(cx);
                    this.state.update(cx, |state, _| state.replacement = text);
                }
            }),
            cx.subscribe(&filters_field, |this, field, event: &EditorEvent, cx| {
                if matches!(event, EditorEvent::BufferEdited) {
                    let text = field.read(cx).text(cx);
                    this.state.update(cx, |state, _| state.filters = text);
                }
            }),
            cx.subscribe(&directory_field, |this, field, event: &EditorEvent, cx| {
                if matches!(event, EditorEvent::BufferEdited) {
                    let text = field.read(cx).text(cx);
                    this.state.update(cx, |state, _| state.directory = text);
                }
            }),
            cx.observe_window_activation(window, |this, window, cx| {
                let active = window.is_window_active();
                if active {
                    this.activate(cx);
                }
                this.apply_alpha(active, window, cx);
            }),
            cx.observe_window_bounds(window, |this, window, cx| {
                let frame = window.bounds();
                this.state.update(cx, |state, _| state.frame = Some(frame));
            }),
        ];
        let (menu_actions, several) = menu_actions_by_type();
        if !several.is_empty() {
            log::error!("menu actions with several values are not forwarded: {several:?}");
        }
        FindWindow {
            state,
            find_what,
            replace_with,
            filters_field,
            directory_field,
            focus: cx.focus_handle(),
            menu_actions,
            alpha: 1.0,
            find_in_files_task: None,
            _subscriptions: subscriptions,
        }
    }

    /// Transparency (`FindReplaceDlg.cpp:1884-1895`, `:2826-2864`): on losing focus the window
    /// takes the slider's alpha and loses it on regaining focus; Always keeps it; none never
    /// changes it.
    fn apply_alpha(&mut self, active: bool, window: &mut Window, cx: &mut Context<Self>) {
        let alpha = self.state.read(cx).saved.alpha(active);
        self.alpha = alpha;
        set_alpha(window, alpha);
    }

    /// A change to the transparency controls, which write `<FindHistory>`'s copy.
    fn set_transparency(
        &mut self,
        change: impl FnOnce(&mut settings::FindHistory),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state.update(cx, |state, cx| {
            change(&mut state.saved);
            cx.notify();
        });
        self.apply_alpha(window.is_window_active(), window, cx);
    }

    /// The dialog became active (`WM_ACTIVATE`, `:1826-1905`, SRCH-INSEL-1): In selection follows
    /// the owner's selection.
    fn activate(&mut self, cx: &mut Context<Self>) {
        let state = self.state.clone();
        let mut selection = None;
        on_owner(&state, cx, |editor, window, cx| {
            selection = find::selection_size(editor, window, cx);
        });
        let (characters, multiple) = selection.unwrap_or((0, false));
        let threshold = searching(cx).in_selection_threshold;
        let shown = self.projects_shown(cx);
        state.update(cx, |state, cx| {
            state.dialog.activate(characters, multiple, threshold);
            // A hidden panel's box is cleared, in the history too (`:4908`, `:4917-4922`).
            for (checked, shown) in state.saved.fif_projects.iter_mut().zip(shown) {
                *checked &= shown;
            }
            cx.notify();
        });
    }

    fn read_query(&self, cx: &App) -> String {
        let text = field_text(&self.find_what, cx);
        share_find_what(&text, cx);
        text
    }

    /// Find what as typed, at most `FINDREPLACE_MAXLENGTH` units, added to the history
    /// (`getTextFromCombo` and `updateCombo`, `:2111-2113`), with the status line cleared.
    fn take_query(&mut self, cx: &mut Context<Self>) -> String {
        let text = self.read_query(cx);
        self.state.update(cx, |state, cx| {
            state.text = text.clone();
            status::add_to_history(&mut state.history, &text);
            state.status = None;
            cx.notify();
        });
        text
    }

    /// Replace (`IDREPLACE`, `:2326-2345`): the status line cleared, Replace with and then Find
    /// what join their histories (`updateCombos`), then `processReplace` on the owner's
    /// document, which refuses a read-only one.
    fn replace(&mut self, cx: &mut Context<Self>) {
        let state = self.state.clone();
        if state.read(cx).dialog.tab != Tab::Replace {
            return;
        }
        state.update(cx, |state, _| state.status = None);
        let text = self.read_query(cx);
        let replacement = field_text(&self.replace_with, cx);
        state.update(cx, |state, _| {
            status::add_to_history(&mut state.replace_history, &replacement);
            state.text = text.clone();
            status::add_to_history(&mut state.history, &text);
        });
        let options = state.read(cx).dialog.options.clone();
        let stops = searching(cx).replace_stops;
        let mut replaced = None;
        on_owner(&state, cx, |editor, window, cx| {
            replaced = find::replace(editor, &text, &replacement, &options, stops, window, cx);
        });
        let line = match replaced {
            None => return,
            Some(ReplacedOne::ReadOnly) => Some(status::replace_read_only()),
            Some(ReplacedOne::Failed(npp_core::search::Error::InvalidRegex(message))) => {
                Some(status::invalid_regex(&message))
            }
            Some(ReplacedOne::Failed(error)) => Some(status::invalid_regex(&error.to_string())),
            Some(ReplacedOne::Done(done)) => status::replace(&done, &options),
        };
        set_status(&state, line, cx);
    }

    /// Replace All (`:2542-2604`): the status line cleared, a read-only document refused before
    /// the fields are read; else Replace with and then Find what join their histories
    /// (`updateCombos`) and every match in the scope is replaced, as one Undo.
    fn replace_all(&mut self, cx: &mut Context<Self>) {
        let state = self.state.clone();
        if state.read(cx).dialog.tab != Tab::Replace {
            return;
        }
        state.update(cx, |state, _| state.status = None);
        let text = field_text(&self.find_what, cx);
        let replacement = field_text(&self.replace_with, cx);
        let options = state.read(cx).dialog.options.clone();
        let mut replaced = None;
        on_owner(&state, cx, |editor, window, cx| {
            replaced = find::replace_all(editor, &text, &replacement, &options, window, cx);
        });
        let Some(replaced) = replaced else {
            return;
        };
        if !matches!(replaced, Replaced::ReadOnly) {
            share_find_what(&text, cx);
            state.update(cx, |state, _| {
                status::add_to_history(&mut state.replace_history, &replacement);
                state.text = text.clone();
                status::add_to_history(&mut state.history, &text);
            });
        }
        let replaced_some = matches!(replaced, Replaced::Done(count, _) if count > 0);
        let line = match replaced {
            Replaced::ReadOnly => status::replace_read_only(),
            Replaced::Done(_, Some(npp_core::search::Error::InvalidRegex(message)))
            | Replaced::Failed(npp_core::search::Error::InvalidRegex(message)) => {
                status::invalid_regex(&message)
            }
            Replaced::Done(_, Some(error)) | Replaced::Failed(error) => {
                status::invalid_regex(&error.to_string())
            }
            Replaced::Done(count, None) => status::replace_all(count, &options),
        };
        if options.in_selection && replaced_some {
            // `processAll` leaves the replaced range selected; an empty one unchecks and
            // disables In selection (`:3449-3456`).
            let mut selection = None;
            on_owner(&state, cx, |editor, window, cx| {
                selection = find::selection_size(editor, window, cx);
            });
            if selection.is_some_and(|(characters, _)| characters == 0) {
                let threshold = searching(cx).in_selection_threshold;
                state.update(cx, |state, _| state.dialog.selection_emptied(threshold));
            }
        }
        set_status(&state, Some(line), cx);
    }

    /// Mark All (`IDCMARKALL`, `:2659-2712`): the status line cleared, Find what joins its
    /// history, every match in the scope fills indicator 31 (SRCH-ALL-1), and the line reports
    /// the count and scope.
    fn mark_all(&mut self, cx: &mut Context<Self>) {
        let state = self.state.clone();
        if state.read(cx).dialog.tab != Tab::Mark {
            return;
        }
        let text = self.take_query(cx);
        let (options, mark) = {
            let dialog = &state.read(cx).dialog;
            let mark = MarkOptions {
                purge: dialog.purge,
                bookmark_line: dialog.bookmark_line,
            };
            (dialog.options.clone(), mark)
        };
        let mut marked = None;
        on_owner(&state, cx, |editor, window, cx| {
            marked = crate::marks::mark_all(editor, &text, &options, mark, window, cx);
        });
        let line = match marked {
            None => return,
            Some(Ok(marks::MarkAll {
                stopped: Some(npp_core::search::Error::InvalidRegex(message)),
                ..
            }))
            | Some(Err(npp_core::search::Error::InvalidRegex(message))) => {
                status::invalid_regex(&message)
            }
            Some(Ok(marks::MarkAll {
                stopped: Some(error),
                ..
            }))
            | Some(Err(error)) => status::invalid_regex(&error.to_string()),
            Some(Ok(done)) => {
                let empty_found = state.update(cx, |state, _| {
                    state.dialog.regex_empty_found |= done.empty_found;
                    state.dialog.regex_empty_found
                });
                let (text, reason) = marks::mark_status(done.count, &options, empty_found);
                Line {
                    text,
                    kind: Kind::Message,
                    reason: reason.map(str::to_owned),
                }
            }
        };
        set_status(&state, Some(line), cx);
    }

    /// Clear all marks (`IDC_CLEAR_ALL`, `:2713-2722`): indicator 31, and with Bookmark line the
    /// bookmarks, in the selection with In selection or everywhere; the status line is cleared.
    fn clear_marks(&mut self, cx: &mut Context<Self>) {
        let state = self.state.clone();
        if state.read(cx).dialog.tab != Tab::Mark {
            return;
        }
        let (options, bookmark_line) = {
            let dialog = &state.read(cx).dialog;
            (dialog.options.clone(), dialog.bookmark_line)
        };
        on_owner(&state, cx, |editor, window, cx| {
            crate::marks::clear_marks(editor, &options, bookmark_line, window, cx);
        });
        state.update(cx, |state, cx| {
            state.status = None;
            cx.notify();
        });
    }

    /// Copy Marked Text (`IDC_COPY_MARKED_TEXT`, `:2724-2728`) sends `IDM_SEARCH_MARKEDTOCLIP`.
    fn copy_marked(&mut self, cx: &mut Context<Self>) {
        let state = self.state.clone();
        on_owner(&state, cx, |editor, window, cx| {
            crate::marks::copy(editor, Some(marks::FOUND), window, cx);
        });
    }

    /// Find All (`IDC_FINDALL_CURRENTFILE`, `IDC_FINDALL_OPENEDFILES`, `:2355-2384`): the status
    /// line cleared, Find what joins its history, and the owner's results panel gets the
    /// search. With a hit the dialog hides (`findDlgAlwaysVisible` off, `Notepad_plus.cpp:2481-2489`)
    /// and the panel takes the focus; an invalid regex is the status line's.
    fn find_all(&mut self, in_what: InWhat, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.state.clone();
        if in_what == InWhat::OpenDocuments && state.read(cx).dialog.tab != Tab::Find {
            return;
        }
        let text = self.take_query(cx);
        let options = state.read(cx).dialog.options.clone();
        let Some(owner) = state
            .read(cx)
            .owner
            .and_then(|owner| owner.downcast::<MultiWorkspace>())
        else {
            return;
        };
        let grouping = grouping_separator();
        let done = owner
            .update(cx, |multi, window, cx| {
                let workspace = multi.workspace().clone();
                let done = crate::results::find_all(
                    &workspace, in_what, &text, &options, &grouping, window, cx,
                );
                if done.as_ref().is_some_and(|done| done.hits > 0) {
                    window.activate_window();
                }
                done
            })
            .log_err()
            .flatten();
        match done {
            Some(FindAll {
                error: Some(error), ..
            }) => {
                let line = match error {
                    npp_core::search::Error::InvalidRegex(message) => {
                        status::invalid_regex(&message)
                    }
                    error => status::invalid_regex(&error.to_string()),
                };
                set_status(&state, Some(line), cx);
            }
            // `Notepad_plus.cpp:2394-2397`, `:2492-2495`.
            Some(FindAll { hits, .. }) if hits > 0 && !searching(cx).always_visible => {
                self.close(window, cx)
            }
            _ => {}
        }
    }

    /// Filters, on the Find in Files and Find in Projects tabs, cut at 511 units and parsed
    /// (`getAndValidatePatterns`, `:4368-4380`; an empty field becomes `*.*`).
    fn filters(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> npp_core::search::filters::Filters {
        let filters = field_text(&self.filters_field, cx);
        let units: Vec<u16> = filters.encode_utf16().take(511).collect();
        let filters = String::from_utf16_lossy(&units);
        // Filters join their combo box as typed, the trimmed Directory when it is not empty
        // (`addText2Combo`, `:2394`, `:2409`).
        self.state.update(cx, |state, _| {
            status::add_to_history(&mut state.filter_history, &filters)
        });
        let parsed = npp_core::search::filters::Filters::parse(&filters);
        if filters.trim().is_empty() {
            self.filters_field
                .update(cx, |field, cx| field.set_text("*.*", window, cx));
        }
        parsed
    }

    /// The Find in Files tab's scope: its Filters and the trimmed Directory. None, with the
    /// Directory field focused, when it is empty (`:2423-2427`).
    fn files_scope(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Scope> {
        let parsed = self.filters(window, cx);
        let directory = field_text(&self.directory_field, cx).trim().to_owned();
        if directory.is_empty() {
            window.focus(&self.directory_field.focus_handle(cx), cx);
            return None;
        }
        self.state.update(cx, |state, _| {
            status::add_to_history(&mut state.directory_history, &directory)
        });
        Some(Scope {
            folder: std::path::PathBuf::from(directory),
            filters: parsed,
            walk: self.state.read(cx).walk,
        })
    }

    /// What the Find in Files or Find in Projects tab searches: its folder, or its Filters over
    /// the checked Project panels (`findAllIn(FILES_IN_PROJECTS)`, `:2424-2432`), which needs a
    /// checked panel that is shown, as the buttons do (`enableProjectCheckmarks`, `:4896-4931`).
    fn files_where(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Where> {
        match self.state.read(cx).dialog.tab {
            Tab::FindInFiles => self.files_scope(window, cx).map(Where::Folder),
            Tab::FindInProjects if self.projects_searchable(cx) => {
                Some(Where::Projects(self.filters(window, cx)))
            }
            _ => None,
        }
    }

    /// The files `place` names, read as the search starts; None when the folder does not open
    /// or no checked Project panel is shown (`createFilelistForProjects`,
    /// `Notepad_plus.cpp:2023-2045`).
    fn files(&self, place: Where, cx: &App) -> Option<Files> {
        match place {
            Where::Folder(scope) => Files::of(scope),
            Where::Projects(filters) => {
                let checked = self.state.read(cx).saved.fif_projects;
                let multi = self.owner(cx)?.read(cx).ok()?;
                let paths = crate::panels::project::files_in_projects(
                    multi.workspace().read(cx),
                    checked,
                    &filters,
                    cx,
                )?;
                Some(Files::List(paths))
            }
        }
    }

    /// Which Project panels the owner shows: a Find in Projects box is enabled only then
    /// (`enableProjectCheckmarks`, `:4896-4931`).
    fn projects_shown(&self, cx: &App) -> [bool; 3] {
        self.owner(cx)
            .and_then(|owner| owner.read(cx).ok())
            .map(|multi| crate::panels::project::projects_shown(multi.workspace().read(cx), cx))
            .unwrap_or_default()
    }

    /// Find All and Replace in Projects are enabled while a checked panel is shown (`:2902-2904`,
    /// `:4928-4929`).
    fn projects_searchable(&self, cx: &App) -> bool {
        let checked = self.state.read(cx).saved.fif_projects;
        let shown = self.projects_shown(cx);
        (0..3).any(|n| checked[n] && shown[n])
    }

    /// The owner window's workspace.
    fn owner(&self, cx: &App) -> Option<WindowHandle<MultiWorkspace>> {
        self.state
            .read(cx)
            .owner
            .and_then(|owner| owner.downcast::<MultiWorkspace>())
    }

    /// Find All on the Find in Files tab (`IDD_FINDINFILES_FIND_BUTTON`, `:2386-2435`): the
    /// files' block goes to the owner's results panel; with a hit the dialog hides. A folder
    /// that does not exist focuses the Directory field.
    fn find_in_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tab = self.state.read(cx).dialog.tab;
        if !matches!(tab, Tab::FindInFiles | Tab::FindInProjects)
            || self.state.read(cx).is_replacing_in_files()
        {
            return;
        }
        self.state.update(cx, |state, _| state.status = None);
        let Some(place) = self.files_where(window, cx) else {
            return;
        };
        let Some(paths) = self.files(place, cx) else {
            if tab == Tab::FindInFiles {
                window.focus(&self.directory_field.focus_handle(cx), cx);
            }
            return;
        };
        let text = self.take_query(cx);
        let options = self.state.read(cx).dialog.options.clone();
        let Some(owner) = self.owner(cx) else {
            return;
        };
        let grouping = grouping_separator();
        let task = owner
            .update(cx, |multi, window, cx| {
                let workspace = multi.workspace().clone();
                crate::find_in_files::find_in_files(
                    &workspace, paths, text, options, grouping, window, cx,
                )
            })
            .log_err();
        let Some(task) = task else {
            return;
        };
        let generation = self.state.update(cx, |state, _| {
            state.next_search_gen = state.next_search_gen.wrapping_add(1);
            let gen_id = state.next_search_gen;
            state.session = FilesSession::Searching { generation: gen_id };
            gen_id
        });
        self.find_in_files_task = Some(cx.spawn_in(window, async move |this, cx| {
            let done = task.await;
            this.update_in(cx, |this, window, cx| {
                if this.state.read(cx).session != (FilesSession::Searching { generation }) {
                    return;
                }
                this.state
                    .update(cx, |state, _| state.session = FilesSession::Idle);
                match done {
                    Some(FindAll {
                        error: Some(error), ..
                    }) => {
                        let line = status::invalid_regex(&match error {
                            npp_core::search::Error::InvalidRegex(message) => message,
                            error => error.to_string(),
                        });
                        set_status(&this.state, Some(line), cx);
                    }
                    Some(FindAll { hits, .. }) if hits > 0 => {
                        owner
                            .update(cx, |_, window, _| window.activate_window())
                            .log_err();
                        if !searching(cx).always_visible {
                            this.close(window, cx);
                        }
                    }
                    _ => {}
                }
            })
            .log_err();
        }));
    }

    /// Replace in Files (`IDD_FINDINFILES_REPLACEINFILES`, `:2437-2476`): asked first
    /// (`replaceInFilesConfirmCheck`, `:5645-5663`), then every file of the scope is replaced
    /// and the status line counts the occurrences (`Notepad_plus.cpp:2158-2170`).
    fn replace_in_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(
            self.state.read(cx).dialog.tab,
            Tab::FindInFiles | Tab::FindInProjects
        ) || self.state.read(cx).is_replacing_in_files()
        {
            return;
        }
        self.find_in_files_task = None;
        self.state.update(cx, |state, _| {
            state.status = None;
            state.session = FilesSession::ReplacingInFiles;
        });
        let Some(place) = self.files_where(window, cx) else {
            self.state.update(cx, |state, _| {
                state.session = FilesSession::Idle;
            });
            return;
        };
        let message = match &place {
            Where::Folder(scope) => {
                let filters = field_text(&self.filters_field, cx);
                format!(
                    "Are you sure you want to replace all occurrences in:\n\n{}\n\nFor file type:\n\n{}",
                    scope.folder.display(),
                    if filters.is_empty() { "*.*" } else { &filters }
                )
            }
            // `replaceInProjectsConfirmCheck` (`:5665-5675`).
            Where::Projects(_) => "Do you want to replace all occurrences in all documents in the \
                selected Project Panel(s)?"
                .to_owned(),
        };
        let answer = window.prompt(
            gpui::PromptLevel::Warning,
            "Are you sure?",
            Some(&message),
            &["OK", "Cancel"],
            cx,
        );
        let state = self.state.clone();
        let app = cx.to_async();
        cx.spawn_in(window, async move |this, cx| {
            let mut guard = ReplaceSessionGuard {
                app,
                state,
                active: true,
            };
            if answer.await != Ok(0) {
                guard.clear();
                return;
            }
            let task = this
                .update(cx, |this, cx| {
                    let text = this.read_query(cx);
                    let replacement = field_text(&this.replace_with, cx);
                    this.state.update(cx, |state, _| {
                        state.text = text.clone();
                        status::add_to_history(&mut state.history, &text);
                        status::add_to_history(&mut state.replace_history, &replacement);
                    });
                    let options = this.state.read(cx).dialog.options.clone();
                    let owner = this.owner(cx)?;
                    let paths = this.files(place, cx)?;
                    owner
                        .update(cx, |multi, window, cx| {
                            let workspace = multi.workspace().clone();
                            crate::find_in_files::replace_in_files(
                                &workspace,
                                paths,
                                text,
                                replacement,
                                options,
                                window,
                                cx,
                            )
                        })
                        .log_err()
                        .flatten()
                })
                .ok()
                .flatten();
            let Some(task) = task else {
                guard.clear();
                return;
            };
            let done = task.await;
            guard.clear();
            this.update(cx, |this, cx| {
                let line = replaced_line("Replace in Files", done);
                set_status(&this.state, Some(line), cx);
            })
            .log_err();
        })
        .detach();
    }

    /// Replace All in All Opened Documents (`IDC_REPLACE_OPENEDFILES`, `:2517-2540`): asked
    /// first (`confirmReplaceInAllOpenDocs`, on by default, `:5678-5685`).
    fn replace_in_opened(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.read(cx).dialog.tab != Tab::Replace {
            return;
        }
        // Asked only with `confirmReplaceInAllOpenDocs` (`:2524`).
        let answer = searching(cx).confirm_replace_in_open_docs.then(|| {
            window.prompt(
                gpui::PromptLevel::Warning,
                "Are you sure?",
                Some("Are you sure you want to replace all occurrences in all open documents?"),
                &["OK", "Cancel"],
                cx,
            )
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Some(answer) = answer
                && answer.await != Ok(0)
            {
                return;
            }
            this.update(cx, |this, cx| {
                this.state.update(cx, |state, _| state.status = None);
                let text = this.read_query(cx);
                let replacement = field_text(&this.replace_with, cx);
                this.state.update(cx, |state, _| {
                    status::add_to_history(&mut state.replace_history, &replacement);
                    state.text = text.clone();
                    status::add_to_history(&mut state.history, &text);
                });
                let options = this.state.read(cx).dialog.options.clone();
                let Some(owner) = this.owner(cx) else {
                    return;
                };
                let done = owner
                    .update(cx, |multi, window, cx| {
                        let workspace = multi.workspace().clone();
                        crate::find_in_files::replace_in_open_documents(
                            &workspace,
                            &text,
                            &replacement,
                            &options,
                            window,
                            cx,
                        )
                    })
                    .log_err();
                if let Some(done) = done {
                    let line = replaced_line("Replace in Opened Files", done);
                    set_status(&this.state, Some(line), cx);
                }
            })
            .log_err();
        })
        .detach();
    }

    /// The dialog's Find Next (`:2107-2175`): `direction`, or the dialog's own reversed when
    /// `reverse`; up with Regex is refused. On the Mark tab the default button is Mark All
    /// (`setDefaultButton(IDCMARKALL)`, `:5527`).
    fn find(&mut self, direction: Option<Direction>, reverse: bool, cx: &mut Context<Self>) {
        if direction.is_none() && self.state.read(cx).dialog.tab == Tab::Mark {
            self.mark_all(cx);
            return;
        }
        let text = self.take_query(cx);
        let state = self.state.clone();
        let (mut options, regex_backward) = {
            let state = state.read(cx);
            (state.dialog.options.clone(), state.dialog.regex_backward())
        };
        options.direction = match (direction, reverse, options.direction) {
            (Some(direction), _, _) => direction,
            (None, true, Direction::Down) => Direction::Up,
            (None, true, Direction::Up) => Direction::Down,
            (None, false, direction) => direction,
        };
        on_owner(&state, cx, |editor, window, cx| {
            if options.direction == Direction::Up && options.mode == Mode::Regex && !regex_backward
            {
                regex_backward_refused(&state, window, cx);
                return;
            }
            let outcome = find::find_next(editor, Query::Text(text), &options, window, cx);
            report(&state, outcome, &options, cx);
        });
        self.refresh_highlight_matches(cx);
    }

    fn toggle_highlight_matches(&mut self, on: bool, cx: &mut Context<Self>) {
        self.state.update(cx, |state, cx| {
            state.highlight_matches = on;
            cx.notify();
        });
        self.refresh_highlight_matches(cx);
    }

    fn refresh_highlight_matches(&self, cx: &mut App) {
        let state = self.state.clone();
        let (enabled, text, options) = {
            let s = state.read(cx);
            (s.highlight_matches, s.text.clone(), s.dialog.options.clone())
        };
        on_owner(&state, cx, |editor, window, cx| {
            if !enabled || text.is_empty() {
                editor.update(cx, |editor, cx| {
                    editor.clear_background_highlights(HIGHLIGHT_MATCHES, cx);
                });
                return;
            }
            let runs = find::with_view(editor, window, cx, |engine, selections| {
                let main = selections.main();
                let hits = engine
                    .searcher
                    .find_all(&text, &options, main)
                    .ok()
                    .map(|ranges| {
                        ranges
                            .into_iter()
                            .map(|r| engine.view.to_lf(r.start)..engine.view.to_lf(r.end))
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                (None, hits)
            })
            .unwrap_or_default();
            editor.update(cx, |editor, cx| {
                if runs.is_empty() {
                    editor.clear_background_highlights(HIGHLIGHT_MATCHES, cx);
                    return;
                }
                let snapshot = editor.buffer().read(cx).snapshot(cx);
                let anchors: Vec<_> = runs
                    .into_iter()
                    .map(|r| {
                        snapshot.anchor_after(editor::MultiBufferOffset(r.start))
                            ..snapshot.anchor_before(editor::MultiBufferOffset(r.end))
                    })
                    .collect();
                let colour: gpui::Hsla = gpui::rgba(HIGHLIGHT_COLOUR).into();
                editor.highlight_background(HIGHLIGHT_MATCHES, &anchors, move |_, _| colour, cx);
            });
        });
    }

    /// Count (`:2605-2645`).
    fn count(&mut self, cx: &mut Context<Self>) {
        let text = self.take_query(cx);
        let state = self.state.clone();
        let options = state.read(cx).dialog.options.clone();
        let mut counted = None;
        on_owner(&state, cx, |editor, window, cx| {
            counted = find::count(editor, &text, &options, window, cx);
        });
        let Some(counted) = counted else {
            return;
        };
        let line = match counted {
            Ok(count) => {
                let empty_found = state.update(cx, |state, _| {
                    state.dialog.regex_empty_found |= count.empty_found;
                    state.dialog.regex_empty_found
                });
                status::count(count.matches, &options, &grouping_separator(), empty_found)
            }
            Err(npp_core::search::Error::InvalidRegex(message)) => status::invalid_regex(&message),
            Err(error) => status::invalid_regex(&error.to_string()),
        };
        set_status(&state, Some(line), cx);
    }

    /// Down or Up in Find what puts the history entry after or before its text there, selected,
    /// as a drop-down combo box does (`status::recall`); past either end nothing changes.
    fn recall(&mut self, step: status::Step, window: &mut Window, cx: &mut Context<Self>) {
        let focused = |field: &Entity<Editor>| field.focus_handle(cx).is_focused(window);
        let state = self.state.read(cx);
        let (field, history) = if focused(&self.replace_with) {
            (self.replace_with.clone(), &state.replace_history)
        } else if focused(&self.filters_field) {
            (self.filters_field.clone(), &state.filter_history)
        } else if focused(&self.directory_field) {
            (self.directory_field.clone(), &state.directory_history)
        } else {
            (self.find_what.clone(), &state.history)
        };
        let text = field.read(cx).text(cx);
        let Some(entry) = status::recall(history, &text, step) else {
            return;
        };
        let entry = entry.to_owned();
        field.update(cx, |field, cx| {
            field.set_text(entry, window, cx);
            field.select_all(&editor::actions::SelectAll, window, cx);
        });
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // `IDCANCEL` cancels the call tip and clears the status line (`:2087-2089`).
        find::cancel_call_tip(cx);
        on_owner(&self.state, cx, |editor, _, cx| {
            editor.update(cx, |editor, cx| {
                editor.clear_background_highlights(HIGHLIGHT_MATCHES, cx);
            });
        });
        self.state.update(cx, |state, _| state.status = None);
        window.remove_window();
    }

    fn check(&self, id: &'static str, label: &'static str, check: Check, cx: &App) -> Checkbox {
        let dialog = &self.state.read(cx).dialog;
        let control = match check {
            Check::WholeWord => Some(Control::WholeWord),
            Check::Backward => Some(Control::Backward),
            Check::DotMatchesNewline => Some(Control::DotMatchesNewline),
            Check::InSelection => Some(Control::InSelection),
            _ => None,
        };
        let state = self.state.clone();
        Checkbox::new(id, ToggleState::from(dialog.checked(check)))
            .label(label)
            .disabled(control.is_some_and(|control| !dialog.enabled(control)))
            .on_click(move |toggled, _, cx| {
                let on = *toggled == ToggleState::Selected;
                state.update(cx, |state, cx| {
                    state.dialog.toggle(check, on);
                    cx.notify();
                });
            })
    }

    /// A tab of the dialog (`DIALOG_TYPE`): Find, Replace and Mark so far (M3 tickets 4-6).
    fn tab_button(&self, id: &'static str, label: &'static str, tab: Tab, cx: &App) -> Button {
        let state = self.state.clone();
        Button::new(id, label)
            .toggle_state(self.state.read(cx).dialog.tab == tab)
            .on_click(move |_, _, cx| {
                state.update(cx, |state, cx| {
                    state.dialog.tab = tab;
                    cx.notify();
                });
            })
    }

    fn mode(&self, id: &'static str, label: &'static str, mode: Mode, cx: &App) -> Checkbox {
        let state = self.state.clone();
        let current = self.state.read(cx).dialog.options.mode;
        Checkbox::new(id, ToggleState::from(current == mode))
            .label(label)
            .on_click(move |_, _, cx| {
                state.update(cx, |state, cx| {
                    state.dialog.set_mode(mode);
                    cx.notify();
                });
            })
    }
}

impl FindWindow {
    /// The less-mode button (`IDD_RESIZE_TOGGLE_BUTTON`, `:2937-2957`): `˄` shrinks the window
    /// to its top rows, hiding the match, mode and transparency groups and each tab's others
    /// (`hideOrShowCtrl4reduceOrNormalMode`, `:5289-5356`, `FindReplaceDlg.h:512-524`); `˅`
    /// brings them back. The width and position stay.
    fn less_toggle(&self, less: bool, cx: &mut Context<Self>) -> impl IntoElement {
        Button::new("less-mode", if less { "˅" } else { "˄" })
            .on_click(cx.listener(|this, _, window, cx| this.toggle_less(window, cx)))
    }

    fn toggle_less(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let less = self.state.update(cx, |state, cx| {
            state.position.less_mode = !state.position.less_mode;
            cx.notify();
            state.position.less_mode
        });
        let width = window.bounds().size.width;
        window.resize(size(width, window_height(less)));
        cx.notify();
    }

    /// The Transparency group (`IDC_TRANSPARENT_*`, `IDC_PERCENTAGE_SLIDER`): the check box, On
    /// losing focus and Always, and the slider as a value stepped by 10 within 20-200.
    fn transparency(&self, saved: &settings::FindHistory, cx: &mut Context<Self>) -> gpui::Div {
        use settings::Transparency;
        let mode = saved.transparency_mode;
        let on = mode != Transparency::None;
        let value = saved.transparency.clamp(20, 200);
        let step = |delta: i16| {
            cx.listener(move |this: &mut Self, _, window, cx| {
                let next = (i16::from(value) + delta).clamp(20, 200);
                this.set_transparency(
                    |saved| saved.transparency = u8::try_from(next).unwrap_or(150),
                    window,
                    cx,
                );
            })
        };
        h_flex()
            .gap_2()
            .child(
                Checkbox::new("transparency", ToggleState::from(on))
                    .label("Transparency")
                    .on_click(cx.listener(|this, toggled: &ToggleState, window, cx| {
                        let on = *toggled == ToggleState::Selected;
                        this.set_transparency(
                            |saved| {
                                saved.transparency_mode = if on {
                                    Transparency::OnLosingFocus
                                } else {
                                    Transparency::None
                                }
                            },
                            window,
                            cx,
                        );
                    })),
            )
            .child(
                Checkbox::new(
                    "transparency-focus",
                    ToggleState::from(mode == Transparency::OnLosingFocus),
                )
                .label("On losing focus")
                .disabled(!on)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.set_transparency(
                        |saved| saved.transparency_mode = Transparency::OnLosingFocus,
                        window,
                        cx,
                    );
                })),
            )
            .child(
                Checkbox::new(
                    "transparency-always",
                    ToggleState::from(mode == Transparency::Always),
                )
                .label("Always")
                .disabled(!on)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.set_transparency(
                        |saved| saved.transparency_mode = Transparency::Always,
                        window,
                        cx,
                    );
                })),
            )
            .child(
                Button::new("transparency-less", "−")
                    .disabled(!on)
                    .on_click(step(-10)),
            )
            .child(Label::new(value.to_string()).size(LabelSize::Small))
            .child(
                Button::new("transparency-more", "+")
                    .disabled(!on)
                    .on_click(step(10)),
            )
    }
}

impl Render for FindWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let owner = self.state.read(cx).owner;
        let mut root = v_flex()
            .key_context("FindWindow")
            .track_focus(&self.focus)
            .size_full()
            .p_3()
            .gap_2()
            .bg(cx.theme().colors().background)
            .on_action(cx.listener(|this, _: &FindNext, _, cx| this.find(None, false, cx)))
            .on_action(cx.listener(|this, _: &FindNextReversed, _, cx| this.find(None, true, cx)))
            .on_action(
                cx.listener(|this, _: &FindDown, _, cx| {
                    this.find(Some(Direction::Down), false, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &FindUp, _, cx| this.find(Some(Direction::Up), false, cx)),
            )
            .on_action(cx.listener(|this, _: &Count, _, cx| this.count(cx)))
            .on_action(cx.listener(|this, _: &Replace, _, cx| this.replace(cx)))
            .on_action(cx.listener(|this, _: &ReplaceAll, _, cx| this.replace_all(cx)))
            .on_action(cx.listener(|this, _: &MarkAll, _, cx| this.mark_all(cx)))
            .on_action(cx.listener(|this, _: &ClearMarks, _, cx| this.clear_marks(cx)))
            .on_action(cx.listener(|this, _: &CopyMarked, _, cx| this.copy_marked(cx)))
            .on_action(cx.listener(|this, _: &FindAllCurrent, window, cx| {
                this.find_all(InWhat::CurrentDocument, window, cx)
            }))
            .on_action(cx.listener(|this, _: &FindAllOpened, window, cx| {
                this.find_all(InWhat::OpenDocuments, window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &FindInFiles, window, cx| this.find_in_files(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &ReplaceInFiles, window, cx| {
                    this.replace_in_files(window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &ReplaceInOpened, window, cx| {
                this.replace_in_opened(window, cx)
            }))
            .on_action(cx.listener(|this, _: &Close, window, cx| this.close(window, cx)))
            .on_action(cx.listener(|this, _: &HistoryOlder, window, cx| {
                this.recall(status::Step::Older, window, cx)
            }))
            .on_action(cx.listener(|this, _: &HistoryNewer, window, cx| {
                this.recall(status::Step::Newer, window, cx)
            }))
            // Find Next and Find Previous by their menu keys are the dialog's own buttons on the
            // Find and Replace tabs, so Find what joins the history, and nothing on the other
            // tabs or for an upward regex the dialog refuses (`FindReplaceDlg.cpp:2093-2126`);
            // every other command goes on to the owner. Registered before the forwarding, so it
            // is asked first (`Z/gpui/src/window.rs:6841-6862`).
            .on_action(cx.listener(|this, action: &NppCommand, _, cx| {
                let direction = match action.id.name {
                    "IDM_SEARCH_FINDNEXT" => Direction::Down,
                    "IDM_SEARCH_FINDPREV" => Direction::Up,
                    _ => return cx.propagate(),
                };
                let dialog = &this.state.read(cx).dialog;
                let refused = direction == Direction::Up
                    && dialog.options.mode == Mode::Regex
                    && !dialog.regex_backward();
                if matches!(dialog.tab, Tab::Find | Tab::Replace) && !refused {
                    this.find(Some(direction), false, cx);
                }
            }));
        if let Some(owner) = owner {
            let has_results = owner
                .downcast::<MultiWorkspace>()
                .and_then(|owner| owner.read(cx).ok())
                .and_then(|multi| multi.workspace().read(cx).panel::<ResultsPanel>(cx))
                .is_some_and(|panel| panel.read(cx).has_results());
            root = forward_menu_actions(root, owner, has_results, &self.menu_actions);
        }
        let dialog = &self.state.read(cx).dialog;
        let find_previous = dialog.enabled(Control::FindPrevious);
        let replace_tab = dialog.tab == Tab::Replace;
        let mark_tab = dialog.tab == Tab::Mark;
        let projects_tab = dialog.tab == Tab::FindInProjects;
        let files_tab = matches!(dialog.tab, Tab::FindInFiles | Tab::FindInProjects);
        let saved = self.state.read(cx).saved.clone();
        let two_buttons = saved.two_buttons;
        let less = self.state.read(cx).position.less_mode;
        let status = self.state.read(cx).status.clone();
        let field = |label: &'static str, editor: &Entity<Editor>, cx: &App| {
            h_flex()
                .gap_2()
                .child(div().w(px(90.)).child(Label::new(label)))
                .child(
                    div()
                        .flex_1()
                        .border_1()
                        .border_color(cx.theme().colors().border)
                        .rounded_sm()
                        .px_2()
                        .py_1()
                        .child(editor.clone()),
                )
        };
        root.child(
            h_flex()
                .gap_1()
                .child(self.tab_button("tab-find", "Find", Tab::Find, cx))
                .child(self.tab_button("tab-replace", "Replace", Tab::Replace, cx))
                .child(self.tab_button("tab-files", "Find in Files", Tab::FindInFiles, cx))
                .child(self.tab_button("tab-projects", "Find in Projects", Tab::FindInProjects, cx))
                .child(self.tab_button("tab-mark", "Mark", Tab::Mark, cx))
                .child(self.less_toggle(less, cx)),
        )
        .child(field("Find what:", &self.find_what, cx))
        .when(replace_tab || files_tab, |this| {
            this.child(field("Replace with:", &self.replace_with, cx))
        })
        // `IDC_REPLACEANDSTOP` and `IDC_CONFIRMREPLACEOPENDOCS` write the Searching setting
        // directly (`:2347-2351`, `:2510-2514`); their labels are their tooltips (`:1722-1726`).
        .when(replace_tab && !less, |this| {
            let searching = searching(cx);
            let toggle = |attr: &'static str| {
                move |toggled: &ToggleState, _: &mut Window, cx: &mut App| {
                    let on = *toggled == ToggleState::Selected;
                    cx.global_mut::<Preferences>().change(
                        "Searching",
                        Some(attr),
                        if on { "yes" } else { "no" },
                    );
                    cx.refresh_windows();
                }
            };
            this.child(
                h_flex()
                    .gap_4()
                    .child(
                        Checkbox::new("replace-stops", ToggleState::from(searching.replace_stops))
                            .label("After replacing, don't move to the following occurrence")
                            .on_click(toggle("replaceStopsWithoutFindingNext")),
                    )
                    .child(
                        Checkbox::new(
                            "confirm-replace-open",
                            ToggleState::from(searching.confirm_replace_in_open_docs),
                        )
                        .label("Confirm \"Replace All in All Opened Documents\" action")
                        .on_click(toggle("confirmReplaceInAllOpenDocs")),
                    ),
            )
        })
        // The Find in Projects tab: Filters and the three panels' boxes
        // (`enableFindInFilesControls`, `:4345-4360`).
        .when(projects_tab && !less, |this| {
            let shown = self.projects_shown(cx);
            let checked = saved.fif_projects;
            this.child(field("Filters:", &self.filters_field, cx))
                .child(h_flex().gap_4().children((0..3).map(|n| {
                    let state = self.state.clone();
                    Checkbox::new(
                        ("project-panel", n),
                        ToggleState::from(checked[n] && shown[n]),
                    )
                    .label(format!("Project Panel {}", n + 1))
                    .disabled(!shown[n])
                    .on_click(
                        move |toggled: &ToggleState, _: &mut Window, cx: &mut App| {
                            // `_options` and the history together (`:2884-2906`).
                            state.update(cx, |state, cx| {
                                state.saved.fif_projects[n] = *toggled == ToggleState::Selected;
                                cx.notify();
                            });
                        },
                    )
                })))
        })
        .when(files_tab && !projects_tab && !less, |this| {
            let walk = self.state.read(cx).walk;
            let state = self.state.clone();
            let toggle = move |sub: bool| {
                let state = state.clone();
                move |toggled: &ToggleState, _: &mut Window, cx: &mut App| {
                    let on = *toggled == ToggleState::Selected;
                    state.update(cx, |state, cx| {
                        if sub {
                            state.walk.sub_folders = on;
                        } else {
                            state.walk.hidden_folders = on;
                        }
                        cx.notify();
                    });
                }
            };
            this.child(field("Filters:", &self.filters_field, cx))
                .child(field("Directory:", &self.directory_field, cx))
                .child(
                    h_flex()
                        .gap_4()
                        .child(
                            Checkbox::new("sub-folders", ToggleState::from(walk.sub_folders))
                                .label("In all sub-folders")
                                .on_click(toggle(true)),
                        )
                        .child(
                            Checkbox::new("hidden-folders", ToggleState::from(walk.hidden_folders))
                                .label("In hidden folders")
                                .on_click(toggle(false)),
                        ),
                )
        })
        .child(
            h_flex()
                .gap_4()
                .items_start()
                .when(!less, |this| {
                    this.child(
                        v_flex()
                            .gap_1()
                            .debug_selector(|| "find-match-group".to_owned())
                            // The Mark tab's own boxes (`IDC_MARKLINE_CHECK`, `IDC_PURGE_CHECK`,
                            // `enableMarkAllControls`, `:4286-4296`).
                            .when(mark_tab, |this| {
                                this.child(self.check(
                                    "bookmark-line",
                                    "Bookmark line",
                                    Check::BookmarkLine,
                                    cx,
                                ))
                                .child(self.check(
                                    "purge",
                                    "Purge for each search",
                                    Check::Purge,
                                    cx,
                                ))
                            })
                            .child(self.check(
                                "backward",
                                "Backward direction",
                                Check::Backward,
                                cx,
                            ))
                            .child(self.check(
                                "whole-word",
                                "Match whole word only",
                                Check::WholeWord,
                                cx,
                            ))
                            .child(self.check("match-case", "Match case", Check::MatchCase, cx))
                            .child(self.check("wrap", "Wrap around", Check::Wrap, cx))
                            .child(self.check(
                                "in-selection",
                                "In selection",
                                Check::InSelection,
                                cx,
                            ))
                            .when(!mark_tab && !files_tab, |this| {
                                let checked = self.state.read(cx).highlight_matches;
                                this.child(
                                    Checkbox::new(
                                        "highlight-matches",
                                        ToggleState::from(checked),
                                    )
                                    .label("Highlight all matches")
                                    .on_click(cx.listener(|this, toggled, _, cx| {
                                        this.toggle_highlight_matches(
                                            *toggled == ToggleState::Selected,
                                            cx,
                                        );
                                    })),
                                )
                            }),
                    )
                })
                .when(!less, |this| {
                    this.child(
                        v_flex()
                            .gap_1()
                            .child(Label::new("Search Mode").size(LabelSize::Small))
                            .child(self.mode("normal", "Normal", Mode::Normal, cx))
                            .child(self.mode(
                                "extended",
                                "Extended (\\n, \\r, \\t, \\0, \\x...)",
                                Mode::Extended,
                                cx,
                            ))
                            .child(self.mode("regex", "Regular expression", Mode::Regex, cx))
                            .child(self.check(
                                "dot-newline",
                                ". matches newline",
                                Check::DotMatchesNewline,
                                cx,
                            )),
                    )
                })
                .child(
                    v_flex()
                        .gap_1()
                        // The Mark tab hides Find Next, Find Previous and Count
                        // (`enableMarkFunc`, `:5496-5530`).
                        // Find Next (`IDOK`), or in two-buttons mode ▲ and ▼ Find Next
                        // (`IDC_FINDPREV`, `IDC_FINDNEXT`, `:1734-1735`, `:2076-2084`).
                        .when(!mark_tab && !files_tab && !two_buttons, |this| {
                            this.child(
                                Button::new("find-next", "Find Next").on_click(
                                    cx.listener(|this, _, _, cx| this.find(None, false, cx)),
                                ),
                            )
                        })
                        .when(!mark_tab && !files_tab && two_buttons, |this| {
                            this.child(
                                h_flex()
                                    .gap_1()
                                    .child(
                                        Button::new("find-previous", "▲")
                                            .disabled(!find_previous)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.find(Some(Direction::Up), false, cx)
                                            })),
                                    )
                                    .child(Button::new("find-down", "▼ Find Next").on_click(
                                        cx.listener(|this, _, _, cx| {
                                            this.find(Some(Direction::Down), false, cx)
                                        }),
                                    )),
                            )
                        })
                        .when(!mark_tab && !files_tab, |this| {
                            let state = self.state.clone();
                            this.child(
                                Checkbox::new("two-buttons", ToggleState::from(two_buttons))
                                    .label("2 find buttons mode")
                                    .on_click(move |toggled, _, cx| {
                                        let on = *toggled == ToggleState::Selected;
                                        state.update(cx, |state, cx| {
                                            state.saved.two_buttons = on;
                                            cx.notify();
                                        });
                                    }),
                            )
                        })
                        .when(mark_tab, |this| {
                            this.child(
                                Button::new("mark-all", "Mark All")
                                    .on_click(cx.listener(|this, _, _, cx| this.mark_all(cx))),
                            )
                            .child(
                                Button::new("clear-marks", "Clear all marks")
                                    .on_click(cx.listener(|this, _, _, cx| this.clear_marks(cx))),
                            )
                            .when(!less, |this| {
                                this.child(
                                    Button::new("copy-marked", "Copy Marked Text").on_click(
                                        cx.listener(|this, _, _, cx| this.copy_marked(cx)),
                                    ),
                                )
                            })
                        })
                        .when(!replace_tab && !mark_tab && !files_tab, |this| {
                            this.child(
                                Button::new("count", "Count")
                                    .on_click(cx.listener(|this, _, _, cx| this.count(cx))),
                            )
                            .when(!less, |this| {
                                this.child(
                                    Button::new("find-all-current", "Find All in Current Document")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.find_all(InWhat::CurrentDocument, window, cx)
                                        })),
                                )
                                .child(
                                    Button::new(
                                        "find-all-opened",
                                        "Find All in All Opened Documents",
                                    )
                                    .on_click(cx.listener(
                                        |this, _, window, cx| {
                                            this.find_all(InWhat::OpenDocuments, window, cx)
                                        },
                                    )),
                                )
                            })
                        })
                        .when(replace_tab, |this| {
                            this.child(
                                Button::new("replace", "Replace")
                                    .on_click(cx.listener(|this, _, _, cx| this.replace(cx))),
                            )
                            .when(!less, |this| {
                                this.child(
                                    Button::new("replace-all", "Replace All").on_click(
                                        cx.listener(|this, _, _, cx| this.replace_all(cx)),
                                    ),
                                )
                                .child(
                                    Button::new(
                                        "replace-opened",
                                        "Replace All in All Opened Documents",
                                    )
                                    .on_click(cx.listener(
                                        |this, _, window, cx| this.replace_in_opened(window, cx),
                                    )),
                                )
                            })
                        })
                        .when(files_tab, |this| {
                            let off = projects_tab && !self.projects_searchable(cx);
                            let replace = if projects_tab {
                                "Replace in Projects"
                            } else {
                                "Replace in Files"
                            };
                            this.child(
                                Button::new("files-find-all", "Find All")
                                    .disabled(off)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.find_in_files(window, cx)
                                    })),
                            )
                            .child(
                                Button::new("files-replace", replace)
                                    .disabled(off)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.replace_in_files(window, cx)
                                    })),
                            )
                        })
                        .when(!less, |this| {
                            this.child(Button::new("close", "Close").on_click(
                                cx.listener(|this, _, window, cx| this.close(window, cx)),
                            ))
                        }),
                ),
        )
        .when(!less, |this| this.child(self.transparency(&saved, cx)))
        .when_some(status, |this, line| {
            let color = match line.kind {
                Kind::NotFound => Color::Error,
                Kind::Message => Color::Accent,
                Kind::Reached => Color::Success,
            };
            // The reason is the line's tooltip (`setStatusbarMessage`, `:4433-4440`).
            let status = div()
                .id("find-status")
                .debug_selector(|| "find-status".to_owned())
                .child(Label::new(format!(" {}", line.text)).color(color));
            this.child(match line.reason {
                Some(reason) => status.tooltip(Tooltip::element(move |_, _| {
                    div()
                        .debug_selector(|| "find-status-reason".to_owned())
                        .max_w(px(420.))
                        .child(Label::new(reason.clone()))
                        .into_any_element()
                })),
                None => status,
            })
        })
    }
}

/// The status line after a replace across documents.
fn replaced_line(prefix: &str, done: ReplacedIn) -> Line {
    match done {
        ReplacedIn::Done {
            count,
            open,
            skipped,
            not_replaced,
        } => Line {
            text: {
                let mut text = crate::find_in_files::replaced_status(prefix, count);
                for (label, paths) in [("Open document", open), ("Skipped (link)", skipped)] {
                    if !paths.is_empty() {
                        let names: Vec<String> = paths
                            .iter()
                            .map(|path| path.display().to_string())
                            .collect();
                        text.push_str(&format!(" {label}: {}", names.join(", ")));
                    }
                }
                if !not_replaced.is_empty() {
                    let names: Vec<String> = not_replaced
                        .iter()
                        .map(|(path, reason)| format!("{} ({reason})", path.display()))
                        .collect();
                    text.push_str(&format!(" Not replaced: {}", names.join(", ")));
                }
                text
            },
            kind: Kind::Message,
            reason: None,
        },
        ReplacedIn::Failed(npp_core::search::Error::InvalidRegex(message)) => {
            status::invalid_regex(&message)
        }
        ReplacedIn::Failed(error) => status::invalid_regex(&error.to_string()),
    }
}

/// `-[NSWindow setAlphaValue:]` on the window behind GPUI's AppKit view, as
/// `SetLayeredWindowAttributes` (`Parameters.cpp:1995-2003`); nothing on a platform without
/// one, such as GPUI's test platform.
fn set_alpha(window: &Window, alpha: f64) {
    use objc2::msg_send;
    use objc2::runtime::AnyObject;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return;
    };
    // SAFETY: the view is GPUI's live NSView for `window`, on the main thread.
    unsafe {
        let view = handle.ns_view.as_ptr().cast::<AnyObject>();
        let ns_window: *mut AnyObject = msg_send![view, window];
        if let Some(ns_window) = ns_window.as_ref() {
            let _: () = msg_send![ns_window, setAlphaValue: alpha];
        }
    }
}

/// A field's text, at most `FINDREPLACE_MAXLENGTH` UTF-16 units (`getTextFromCombo`).
fn field_text(field: &Entity<Editor>, cx: &App) -> String {
    let text = field.read(cx).text(cx);
    let units: Vec<u16> = text.encode_utf16().collect();
    if units.len() > MAX_LENGTH {
        return String::from_utf16_lossy(&units[..MAX_LENGTH]);
    }
    text
}

/// The menu bar's action types that carry several values. GPUI hands an action listener the
/// action only as `&dyn Any`, so a type-wide listener (`on_boxed_action`) sends the one value it
/// was built with; these are forwarded by their concrete type instead, value and all.
pub(crate) fn typed_forwards() -> [TypeId; 5] {
    [
        TypeId::of::<NppCommand>(),
        TypeId::of::<crate::menus::NppOnResults>(),
        TypeId::of::<SelectNext>(),
        TypeId::of::<ActivateItem>(),
        TypeId::of::<MoveItemToPaneInDirection>(),
    ]
}

fn forward_typed<A: Action + Clone>(root: gpui::Div, owner: AnyWindowHandle) -> gpui::Div {
    root.on_action(move |action: &A, _, cx| forward(owner, action.boxed_clone(), cx))
}

fn forward(owner: AnyWindowHandle, action: Box<dyn Action>, cx: &mut App) {
    cx.defer(move |cx| {
        owner
            .update(cx, |_, window, cx| window.dispatch_action(action, cx))
            .log_err();
    });
}

/// While the Find window is key, the menu bar sends its actions there (`app_menu.rs:351-357`,
/// `app.rs:2942`): `root` forwards them to `owner`, the typed ones value and all, the rest as
/// the one value of `menu_actions`. `NppMissing` is never forwarded, so its items stay disabled;
/// nor are Next and Previous Search Result before the owner's results panel holds a search
/// (`has_results`, `Notepad_plus.cpp:700-701`).
pub(crate) fn forward_menu_actions(
    mut root: gpui::Div,
    owner: AnyWindowHandle,
    has_results: bool,
    menu_actions: &[Box<dyn Action>],
) -> gpui::Div {
    // The funnel performs a Zed-performed command on the focused element (CMD-FUNNEL-1): when an
    // element here handles it (Select All, Cut, Copy, Paste, Undo in a field), it acts here, as
    // its key did before the menu keys took it, and is never recorded; the rest go to the owner.
    root = root.on_action(move |action: &NppCommand, window, cx| {
        match crate::menus::zed_action(action.id.name) {
            Some((zed, _)) if window.is_action_available(&*zed, cx) => {
                window.dispatch_action(zed, cx)
            }
            _ => forward(owner, action.boxed_clone(), cx),
        }
    });
    if has_results {
        root = forward_typed::<crate::menus::NppOnResults>(root, owner);
    }
    root = forward_typed::<SelectNext>(root, owner);
    root = forward_typed::<ActivateItem>(root, owner);
    root = forward_typed::<MoveItemToPaneInDirection>(root, owner);
    for action in menu_actions {
        root = root.on_boxed_action(&**action, move |action, _, cx| {
            forward(owner, action.boxed_clone(), cx)
        });
    }
    root
}

/// Every action of the menu bar with a single value, one per type, and the names of the types
/// that carry several values but are not forwarded typed (empty unless a menu change adds one).
pub(crate) fn menu_actions_by_type() -> (Vec<Box<dyn Action>>, Vec<&'static str>) {
    fn walk(
        items: &[MenuItem],
        found: &mut HashMap<TypeId, Box<dyn Action>>,
        several: &mut Vec<&'static str>,
    ) {
        for item in items {
            match item {
                MenuItem::Action { action, .. } => {
                    let type_id = action.as_any().type_id();
                    if type_id == TypeId::of::<NppMissing>() || typed_forwards().contains(&type_id)
                    {
                        continue;
                    }
                    match found.get(&type_id) {
                        Some(seen) if !seen.partial_eq(&**action) => several.push(action.name()),
                        Some(_) => {}
                        None => {
                            found.insert(type_id, action.boxed_clone());
                        }
                    }
                }
                MenuItem::Submenu(menu) => walk(&menu.items, found, several),
                _ => {}
            }
        }
    }
    let mut found = HashMap::new();
    let mut several = Vec::new();
    for menu in crate::menus::app_menus(&crate::menus::MenuState::default(), None) {
        walk(&menu.items, &mut found, &mut several);
    }
    several.sort_unstable();
    several.dedup();
    (found.into_values().collect(), several)
}

#[cfg(test)]
pub(crate) mod tests {
    use editor::Editor;
    use gpui::{Entity, Focusable as _, TestAppContext, WindowHandle};
    use npp_core::search::Mode;
    use npp_core::search::dialog::{Check, Control};
    use npp_core::search::status::Kind;
    use workspace::MultiWorkspace;

    use super::{FindDialog, FindWindow};
    use crate::find::tests::{command, open, select, selection, send};

    thread_local! {
        /// The beeps `beep` would have played on this test's thread.
        pub(super) static BEEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// `FSNotFound` beeps unless `MISC`'s `muteSounds` is `yes` (`FindReplaceDlg.cpp:4445-4446`).
    #[gpui::test]
    async fn not_found_beeps_unless_sounds_are_muted(cx: &mut TestAppContext) {
        let (window, _editor, _folder) = setup(b" abc\n", cx).await;
        let not_found = |cx: &mut TestAppContext| {
            send(window, command("IDM_SEARCH_FIND"), cx);
            type_query("zzz", cx);
            in_find_window(super::FindNext, cx);
            assert_eq!(status(cx).map(|(_, kind)| kind), Some(Kind::NotFound));
            BEEPS.with(|beeps| beeps.get())
        };
        assert_eq!(not_found(cx), 1);
        set_config(
            r#"<NotepadPlus><GUIConfigs><GUIConfig name="MISC" muteSounds="yes" />
            </GUIConfigs></NotepadPlus>"#,
            cx,
        );
        assert_eq!(not_found(cx), 1, "muted");
    }

    /// The workspace window with `bytes` open and Tessera's keymap bound over Zed's.
    async fn setup(
        bytes: &[u8],
        cx: &mut TestAppContext,
    ) -> (
        WindowHandle<MultiWorkspace>,
        Entity<Editor>,
        tempfile::TempDir,
    ) {
        let (window, _, editor, folder) = open(bytes, cx).await;
        cx.update(|cx| {
            crate::keymap::load(cx);
        });
        window
            .update(cx, |_, window, cx| {
                window.focus(&editor.focus_handle(cx), cx)
            })
            .expect("window");
        cx.run_until_parked();
        (window, editor, folder)
    }

    pub(crate) fn state(cx: &mut TestAppContext) -> Entity<FindDialog> {
        cx.update(|cx| super::dialog(cx))
            .expect("the dialog was created")
    }

    pub(crate) fn find_window(cx: &mut TestAppContext) -> WindowHandle<FindWindow> {
        let state = state(cx);
        cx.read(|cx| state.read(cx).window)
            .expect("the Find window was opened")
    }

    /// Types `text` into Find what.
    pub(crate) fn type_query(text: &str, cx: &mut TestAppContext) {
        let text = text.to_owned();
        find_window(cx)
            .update(cx, |find, window, cx| {
                find.find_what
                    .update(cx, |field, cx| field.set_text(text, window, cx))
            })
            .expect("window");
        cx.run_until_parked();
    }

    /// Types `replacement`, `filters` and `directory` into the Find in Files tab's fields.
    pub(crate) fn type_files_fields(
        replacement: &str,
        filters: &str,
        directory: &str,
        cx: &mut TestAppContext,
    ) {
        let texts = [replacement, filters, directory].map(str::to_owned);
        find_window(cx)
            .update(cx, |find, window, cx| {
                let fields = [
                    find.replace_with.clone(),
                    find.filters_field.clone(),
                    find.directory_field.clone(),
                ];
                for (field, text) in fields.iter().zip(texts) {
                    field.update(cx, |field, cx| field.set_text(text, window, cx));
                }
            })
            .expect("window");
        cx.run_until_parked();
    }

    pub(crate) fn in_find_window(action: impl gpui::Action, cx: &mut TestAppContext) {
        find_window(cx)
            .update(cx, |_, window, cx| {
                window.dispatch_action(Box::new(action), cx)
            })
            .expect("window");
        cx.run_until_parked();
    }

    fn status(cx: &mut TestAppContext) -> Option<(String, Kind)> {
        let state = state(cx);
        cx.read(|cx| {
            state
                .read(cx)
                .status
                .clone()
                .map(|line| (line.text, line.kind))
        })
    }

    /// ⌘F in the document, bound over Zed's search bar, opens the Find window, active, with the
    /// word at the caret selected and put in Find what (SRCH-FILL-1). Return in the window finds
    /// it in the owner's document, adding it to the history; the third wraps with the status.
    #[gpui::test]
    async fn cmd_f_opens_the_find_window_and_return_finds(cx: &mut TestAppContext) {
        let (window, editor, _folder) = setup(b"bar x bar\r\n", cx).await;
        select(window, &editor, 1..1, cx);
        cx.simulate_keystrokes(window.into(), "cmd-f");
        cx.run_until_parked();
        let find = find_window(cx);
        assert_eq!(cx.update(|cx| cx.active_window()), Some(find.into()));
        assert_eq!(selection(&editor, cx), 0..3, "the caret's word is selected");
        let field = find
            .read_with(cx, |find, cx| find.find_what.read(cx).text(cx))
            .expect("window");
        assert_eq!(field, "bar");

        cx.simulate_keystrokes(find.into(), "enter");
        cx.run_until_parked();
        assert_eq!(selection(&editor, cx), 6..9);
        assert_eq!(status(cx), None, "a plain match clears the line");
        let state = state(cx);
        assert_eq!(cx.read(|cx| state.read(cx).history.clone()), ["bar"]);
        cx.simulate_keystrokes(find.into(), "enter");
        cx.run_until_parked();
        assert_eq!(selection(&editor, cx), 0..3);
        assert_eq!(
            status(cx),
            Some((
                "Find: Reached document end, first occurrence from the top found.".to_owned(),
                Kind::Reached
            ))
        );
        // Shift+Return reverses the dialog's direction for that search only.
        cx.simulate_keystrokes(find.into(), "shift-enter");
        cx.run_until_parked();
        assert_eq!(selection(&editor, cx), 6..9);
    }

    /// Notepad++'s editing keys are menu keys sent through the funnel (CMD-FUNNEL-1), which
    /// performs a Zed action on the focused element: in Find what they edit the field, and the
    /// document behind the window keeps its text and selection.
    #[gpui::test]
    async fn editing_keys_edit_find_what_not_the_document(cx: &mut TestAppContext) {
        let (window, editor, _folder) = setup(b"doc text\n", cx).await;
        select(window, &editor, 0..0, cx);
        send(window, command("IDM_SEARCH_FIND"), cx);
        // Find selects the caret's word (`setSearchText`); the keys below leave it.
        let selected = selection(&editor, cx);
        type_query("abc", cx);
        let find = find_window(cx);
        let query = |cx: &mut TestAppContext| {
            find.read_with(cx, |find, cx| find.find_what.read(cx).text(cx))
                .expect("window")
        };
        let document = |cx: &mut TestAppContext| editor.read_with(cx, |e, cx| e.text(cx));
        cx.simulate_keystrokes(find.into(), "cmd-a cmd-x");
        cx.run_until_parked();
        assert_eq!(query(cx), "");
        assert_eq!(
            cx.read_from_clipboard()
                .and_then(|item| item.text())
                .as_deref(),
            Some("abc")
        );
        cx.simulate_keystrokes(find.into(), "cmd-v cmd-v");
        cx.run_until_parked();
        assert_eq!(query(cx), "abcabc");
        assert_eq!(document(cx), "doc text\n");
        assert_eq!(
            selection(&editor, cx),
            selected,
            "the document's selection stays"
        );
    }

    /// Count names its scope (SRCH-STAT-1, `:2605-2645`): the whole file with Wrap around, from
    /// the caret down without it; "Count: 1 match" in the singular.
    #[gpui::test]
    async fn count_names_scope(cx: &mut TestAppContext) {
        let (window, editor, _folder) = setup(b"bar x bar\n", cx).await;
        send(window, command("IDM_SEARCH_FIND"), cx);
        type_query("bar", cx);
        in_find_window(super::Count, cx);
        assert_eq!(
            status(cx),
            Some(("Count: 2 matches in entire file".to_owned(), Kind::Message))
        );
        select(window, &editor, 4..4, cx);
        let state = state(cx);
        state.update(cx, |state, _| state.dialog.toggle(Check::Wrap, false));
        in_find_window(super::Count, cx);
        assert_eq!(
            status(cx).map(|(text, _)| text),
            Some("Count: 1 match from caret to end-of-file".to_owned())
        );
        assert_eq!(selection(&editor, cx), 4..4, "Count selects nothing");
    }

    /// Find Previous with Regex shows the message box and does not search (`NppCommands.cpp:1608-
    /// 1614`, `:2139-2146`), from the menu and from the window alike.
    #[gpui::test]
    async fn regex_backward_refused(cx: &mut TestAppContext) {
        let (window, editor, _folder) = setup(b"bar x bar\n", cx).await;
        send(window, command("IDM_SEARCH_FIND"), cx);
        type_query("b.r", cx);
        let state = state(cx);
        state.update(cx, |state, _| state.dialog.set_mode(Mode::Regex));
        select(window, &editor, 6..9, cx);
        send(window, command("IDM_SEARCH_FINDPREV"), cx);
        assert!(cx.has_pending_prompt(), "the message box");
        cx.simulate_prompt_answer("Cancel");
        cx.run_until_parked();
        assert_eq!(selection(&editor, cx), 6..9, "nothing searched");
        in_find_window(super::FindUp, cx);
        assert!(cx.has_pending_prompt());
        cx.simulate_prompt_answer("OK");
        cx.run_until_parked();
        assert_eq!(selection(&editor, cx), 6..9);
        // Down is allowed.
        send(window, command("IDM_SEARCH_FINDNEXT"), cx);
        assert_eq!(selection(&editor, cx), 0..3);
    }

    /// F3 does nothing before the dialog was opened this session (`NppCommands.cpp:1604`); once
    /// it was, it finds Find what with the dialog's options, after the window closed too,
    /// leaving no status (the line is shown only with the dialog).
    #[gpui::test]
    async fn find_next_waits_for_the_dialog_and_outlives_its_window(cx: &mut TestAppContext) {
        let (window, editor, _folder) = setup(b"bar x bar\n", cx).await;
        select(window, &editor, 0..0, cx);
        cx.simulate_keystrokes(window.into(), "f3");
        cx.run_until_parked();
        assert_eq!(selection(&editor, cx), 0..0);
        assert!(cx.update(|cx| super::dialog(cx)).is_none());

        send(window, command("IDM_SEARCH_FIND"), cx);
        type_query("x", cx);
        in_find_window(super::Close, cx);
        select(window, &editor, 0..0, cx);
        window
            .update(cx, |_, window, cx| {
                window.focus(&editor.focus_handle(cx), cx)
            })
            .expect("window");
        cx.simulate_keystrokes(window.into(), "f3");
        cx.run_until_parked();
        assert_eq!(selection(&editor, cx), 4..5);
        let state = state(cx);
        let open = cx.read(|cx| state.read(cx).is_open(cx));
        assert!(!open, "the window stays closed");
        // Not found: the selection stays, and no status is kept while the dialog is closed.
        state.update(cx, |state, _| state.text = "zz".to_owned());
        send(window, command("IDM_SEARCH_FINDNEXT"), cx);
        assert_eq!(selection(&editor, cx), 4..5);
        assert_eq!(status(cx), None, "not shown while the dialog is closed");
    }

    /// MAC-04: the shortcut and searches publish the user's raw query. Pasting into the
    /// system's Find pasteboard from elsewhere never changes what Tessera searches for.
    #[gpui::test]
    async fn mac_find_selection_and_replace_all_share_the_raw_query(cx: &mut TestAppContext) {
        let (window, editor, _folder) = setup(b"abc xx abc yy abc\n", cx).await;
        let read_find = |cx: &TestAppContext| {
            cx.read(|cx| cx.read_from_find_pasteboard().and_then(|item| item.text()))
        };
        let write_external = |cx: &mut TestAppContext| {
            cx.update(|cx| {
                cx.write_to_find_pasteboard(gpui::ClipboardItem::new_string("external".to_owned()));
            });
        };
        set_config(
            r#"<NotepadPlus><GUIConfigs><GUIConfig name="Searching"
                fillFindFieldWithSelected="no" fillFindFieldSelectCaret="no" />
            </GUIConfigs></NotepadPlus>"#,
            cx,
        );
        write_external(cx);
        select(window, &editor, 1..1, cx);
        cx.simulate_keystrokes(window.into(), "cmd-e");
        cx.run_until_parked();
        assert_eq!(read_find(cx).as_deref(), Some("external"));
        assert!(cx.read(super::dialog).is_none());

        select(window, &editor, 0..3, cx);
        cx.simulate_keystrokes(window.into(), "cmd-e");
        cx.run_until_parked();
        let state = state(cx);
        assert!(!cx.read(|cx| state.read(cx).is_open(cx)));
        assert_eq!(selection(&editor, cx), 0..3, "⌘E seeds without searching");
        assert_eq!(read_find(cx).as_deref(), Some("abc"));

        write_external(cx);
        cx.simulate_keystrokes(window.into(), "f3");
        cx.run_until_parked();
        assert_eq!(selection(&editor, cx), 7..10, "F3 uses the seeded query");
        assert_eq!(read_find(cx).as_deref(), Some("abc"));

        send(window, command("IDM_SEARCH_FIND"), cx);
        state.update(cx, |state, _| state.dialog.set_mode(Mode::Extended));
        type_query(r"a\x62c", cx);
        assert_eq!(
            read_find(cx).as_deref(),
            Some("abc"),
            "typing only edits the field"
        );
        in_find_window(super::FindDown, cx);
        assert_eq!(read_find(cx).as_deref(), Some(r"a\x62c"));
        write_external(cx);
        in_find_window(super::Count, cx);
        assert_eq!(read_find(cx).as_deref(), Some(r"a\x62c"));

        send(window, command("IDM_SEARCH_MARK"), cx);
        write_external(cx);
        in_find_window(super::MarkAll, cx);
        assert_eq!(read_find(cx).as_deref(), Some(r"a\x62c"));

        send(window, command("IDM_SEARCH_REPLACE"), cx);
        type_replacement("done", cx);
        write_external(cx);
        in_find_window(super::Replace, cx);
        assert_eq!(read_find(cx).as_deref(), Some(r"a\x62c"));
        write_external(cx);
        in_find_window(super::ReplaceAll, cx);
        assert_eq!(read_find(cx).as_deref(), Some(r"a\x62c"));
        assert_eq!(
            cx.read(|cx| editor.read(cx).text(cx)),
            "done xx done yy done\n"
        );

        let folder = tempfile::tempdir().expect("second fixture");
        let path = folder.path().join("second.txt");
        std::fs::write(&path, "done z done\n").expect("second document");
        let app_state = window
            .read_with(cx, |multi, cx| {
                multi.workspace().read(cx).app_state().clone()
            })
            .expect("first workspace");
        let (opening, documents) =
            cx.update(|cx| crate::open_in_new_window_with(vec![path], false, app_state, cx));
        opening.await.expect("open a second workspace");
        let second_editor = documents
            .await
            .expect("second workspace loaded")
            .into_iter()
            .next()
            .expect("second editor");
        cx.run_until_parked();
        let second = cx
            .read(|cx| {
                cx.windows()
                    .into_iter()
                    .filter_map(|handle| handle.downcast::<MultiWorkspace>())
                    .find(|handle| *handle != window)
            })
            .expect("second workspace");
        select(second, &second_editor, 0..4, cx);
        cx.simulate_keystrokes(second.into(), "cmd-e");
        cx.run_until_parked();
        type_replacement("second", cx);
        in_find_window(super::ReplaceAll, cx);
        assert_eq!(
            cx.read(|cx| editor.read(cx).text(cx)),
            "done xx done yy done\n"
        );
        assert_eq!(
            cx.read(|cx| second_editor.read(cx).text(cx)),
            "second z second\n",
            "Replace All uses the window that supplied the selection"
        );
    }

    /// Select and Find Next (`NppCommands.cpp:1636-1670`) creates the dialog without showing it,
    /// takes the word at the caret as Find what and finds it as Normal text, whatever the
    /// dialog's mode.
    #[gpui::test]
    async fn set_and_find_takes_the_selection(cx: &mut TestAppContext) {
        let (window, editor, _folder) = setup(b"a.c x abc a.c\n", cx).await;
        select(window, &editor, 0..3, cx);
        send(window, command("IDM_SEARCH_SETANDFINDNEXT"), cx);
        assert_eq!(selection(&editor, cx), 10..13, "Normal: the dot is literal");
        let state = state(cx);
        let (text, open) = cx.read(|cx| (state.read(cx).text.clone(), state.read(cx).is_open(cx)));
        assert_eq!(text, "a.c");
        assert!(!open, "the dialog is created, not shown");
        state.update(cx, |state, _| state.dialog.set_mode(Mode::Regex));
        send(window, command("IDM_SEARCH_SETANDFINDPREV"), cx);
        assert_eq!(
            selection(&editor, cx),
            0..3,
            "up, Normal, though the dialog is Regex"
        );
    }

    /// Not found names the text and the scope, red, the selection staying (`:3115-3141`,
    /// `:4501-4516`); an invalid regex says so (`:4486-4499`).
    #[gpui::test]
    async fn not_found_and_invalid_regex_status(cx: &mut TestAppContext) {
        let (window, editor, _folder) = setup(b"bar x bar\n", cx).await;
        send(window, command("IDM_SEARCH_FIND"), cx);
        select(window, &editor, 4..5, cx);
        let state = state(cx);
        state.update(cx, |state, _| state.text = "zz".to_owned());
        send(window, command("IDM_SEARCH_FINDNEXT"), cx);
        assert_eq!(selection(&editor, cx), 4..5);
        assert_eq!(
            status(cx),
            Some((
                "Find: Can't find the text \"zz\" in entire file".to_owned(),
                Kind::NotFound
            ))
        );
        state.update(cx, |state, _| {
            state.dialog.set_mode(Mode::Regex);
            state.text = "(".to_owned();
        });
        send(window, command("IDM_SEARCH_FINDNEXT"), cx);
        assert_eq!(
            status(cx),
            Some((
                "Find: Invalid Regular Expression".to_owned(),
                Kind::NotFound
            ))
        );
    }

    /// Puts `xml` in the preferences as if `config.xml` held it.
    pub(crate) fn set_config(xml: &str, cx: &mut TestAppContext) {
        let config = npp_core::formats::config::Config::parse(xml.as_bytes()).expect("config.xml");
        cx.update(|cx| cx.global_mut::<crate::preferences::Preferences>().config = config);
    }

    pub(crate) fn config_value(entry: &str, attr: &str, cx: &mut TestAppContext) -> String {
        cx.read(|cx| {
            cx.global::<crate::preferences::Preferences>()
                .config
                .value(entry, Some(attr))
                .unwrap_or_default()
                .to_owned()
        })
    }

    /// `FindWindowPosition`: the window opens at the saved left and top with the saved width
    /// (`FindReplaceDlg.cpp:379-391`) and in less mode, whose button shows the hidden groups
    /// again (`:2937-2957`); the exit write saves its frame and mode (`Notepad_plus.cpp:1005-1013`).
    /// A zero height is no frame: the window is centred.
    #[gpui::test]
    async fn the_window_opens_where_it_was_and_in_its_mode(cx: &mut TestAppContext) {
        let (window, _editor, _folder) = setup(b" one\n", cx).await;
        set_config(
            r#"<NotepadPlus><GUIConfigs><GUIConfig name="FindWindowPosition" left="100"
            top="120" right="700" bottom="400" isLessModeOn="yes" /></GUIConfigs></NotepadPlus>"#,
            cx,
        );
        send(window, command("IDM_SEARCH_FIND"), cx);
        let bounds = |cx: &mut TestAppContext| {
            find_window(cx)
                .update(cx, |_, window, _| window.bounds())
                .expect("the Find window")
        };
        let shown = |cx: &mut TestAppContext| {
            let mut visual = gpui::VisualTestContext::from_window(find_window(cx).into(), cx);
            visual.run_until_parked();
            visual.debug_bounds("find-match-group").is_some()
        };
        let opened = bounds(cx);
        assert_eq!(
            (opened.origin.x, opened.origin.y, opened.size.width),
            (gpui::px(100.), gpui::px(120.), gpui::px(600.))
        );
        assert_eq!(opened.size.height, super::window_height(true));
        assert!(!shown(cx), "less mode hides the match group");
        find_window(cx)
            .update(cx, |find, window, cx| find.toggle_less(window, cx))
            .expect("the Find window");
        assert!(shown(cx));
        assert_eq!(bounds(cx).size.height, super::window_height(false));
        cx.update(super::before_quit);
        for (attr, value) in [
            ("left", "100"),
            ("top", "120"),
            ("right", "700"),
            ("bottom", "420"),
            ("isLessModeOn", "no"),
        ] {
            assert_eq!(
                config_value("FindWindowPosition", attr, cx),
                value,
                "{attr}"
            );
        }
    }

    #[gpui::test]
    async fn a_zero_height_position_opens_centred(cx: &mut TestAppContext) {
        let (window, _editor, _folder) = setup(b" one\n", cx).await;
        set_config(
            r#"<NotepadPlus><GUIConfigs><GUIConfig name="FindWindowPosition" left="100"
            top="120" right="700" bottom="120" /></GUIConfigs></NotepadPlus>"#,
            cx,
        );
        send(window, command("IDM_SEARCH_FIND"), cx);
        let opened = find_window(cx)
            .update(cx, |_, window, _| window.bounds())
            .expect("the Find window");
        assert_ne!(
            (opened.origin.x, opened.origin.y),
            (gpui::px(100.), gpui::px(120.))
        );
        assert_eq!(opened.size.width, gpui::px(560.));
    }

    /// The dialog is created from `<FindHistory>` (`fillFindHistory`, `:402-488`): its boxes,
    /// mode, Find in Files boxes and the four combo boxes, Find what showing the newest entry.
    /// The exit write saves them back (`saveFindHistory`, `:510-553`): the caps, the empty first
    /// Replace with entry, and the incremental boxes the bar wrote meanwhile.
    #[gpui::test]
    async fn find_history_is_read_at_creation_and_written_at_quit(cx: &mut TestAppContext) {
        // The caret is on no word, so Find leaves Find what as the history set it.
        let (window, _editor, _folder) = setup(b" one two\n", cx).await;
        set_config(
            r#"<NotepadPlus><FindHistory nbMaxFindHistoryFind="2" matchCase="yes" wrap="no"
            directionDown="no" searchMode="1" fifRecuisive="no" fifInHiddenFolder="yes"
            fifProjectPanel2="yes" purge="yes" bookmarkLine="yes" isSearch2ButtonsMode="yes"
            transparencyMode="2" transparency="99" regexBackward4PowerUser="yes">
            <Path name="/tmp/a" /><Filter name="*.rs" /><Find name="two" /><Find name="one" />
            <Replace name="" /><Replace name="zz" /></FindHistory></NotepadPlus>"#,
            cx,
        );
        // Project Panel 2 is shown, so activation keeps its box (`enableProjectCheckmarks`).
        send(window, command("IDM_VIEW_PROJECT_PANEL_2"), cx);
        send(window, command("IDM_SEARCH_FIND"), cx);
        let state = state(cx);
        cx.read(|cx| {
            let state = state.read(cx);
            assert_eq!(state.text, "two");
            assert_eq!(state.history, ["two", "one"]);
            assert_eq!(
                state.replacement, "",
                "an empty first entry leaves the field empty"
            );
            assert_eq!(state.replace_history, ["zz"]);
            assert_eq!(
                (state.filters.as_str(), state.directory.as_str()),
                ("*.rs", "/tmp/a")
            );
            assert!(!state.walk.sub_folders && state.walk.hidden_folders);
            let dialog = &state.dialog;
            assert!(dialog.checked(Check::MatchCase) && !dialog.checked(Check::Wrap));
            assert!(dialog.checked(Check::Backward) && dialog.regex_backward());
            assert_eq!(dialog.options.mode, Mode::Extended);
            assert!(dialog.purge && dialog.bookmark_line);
            assert!(state.saved.two_buttons);
            assert_eq!(state.saved.fif_projects, [false, true, false]);
        });

        type_query("three", cx);
        in_find_window(super::FindDown, cx);
        cx.update(|cx| {
            state.update(cx, |state, _| {
                state.dialog.toggle(Check::Wrap, true);
                state.dialog.set_mode(Mode::Regex);
                state.walk.sub_folders = true;
            });
            super::set_incremental(
                npp_core::search::settings::Incremental {
                    match_case: true,
                    highlight_all: true,
                    count: false,
                },
                cx,
            );
            super::before_quit(cx);
        });
        for (attr, value) in [
            ("matchCase", "yes"),
            ("wrap", "yes"),
            ("directionDown", "no"),
            ("searchMode", "2"),
            ("fifRecuisive", "yes"),
            ("fifInHiddenFolder", "yes"),
            ("fifProjectPanel2", "yes"),
            ("isSearch2ButtonsMode", "yes"),
            ("transparencyMode", "2"),
            ("transparency", "99"),
            ("purge", "yes"),
            ("bookmarkLine", "yes"),
            ("regexBackward4PowerUser", "yes"),
            ("incrementalMatchCase", "yes"),
            ("incrementalHighlightAll", "yes"),
            ("incrementalCount", "no"),
        ] {
            assert_eq!(config_value("FindHistory", attr, cx), value, "{attr}");
        }
        let lists = cx.read(|cx| {
            cx.global::<crate::preferences::Preferences>()
                .config
                .find_lists
                .clone()
        });
        assert_eq!(lists.finds, ["three", "two"], "nbMaxFindHistoryFind is 2");
        assert_eq!(lists.replaces, ["", "zz"]);
        assert_eq!(lists.filters, ["*.rs"]);
        assert_eq!(lists.paths, ["/tmp/a"]);
        assert_eq!(
            cx.update(|cx| super::incremental(cx)),
            npp_core::search::settings::Incremental {
                match_case: true,
                highlight_all: true,
                count: false,
            }
        );
    }

    /// Transparency on losing focus (`:1884-1895`): the Find window takes the slider's alpha when
    /// another window becomes active and loses it when it is active again; Always keeps it, and
    /// the box off removes it. The controls write `<FindHistory>`'s copy.
    #[gpui::test]
    async fn transparency_follows_focus_and_the_controls(cx: &mut TestAppContext) {
        let (window, _editor, _folder) = setup(b"x\n", cx).await;
        set_config(
            r#"<NotepadPlus><FindHistory transparency="102" /></NotepadPlus>"#,
            cx,
        );
        send(window, command("IDM_SEARCH_FIND"), cx);
        let find = find_window(cx);
        let alpha =
            |cx: &mut TestAppContext| find.read_with(cx, |find, _| find.alpha).expect("window");
        assert_eq!(alpha(cx), 1.0);
        window
            .update(cx, |_, window, _| window.activate_window())
            .expect("window");
        cx.run_until_parked();
        assert_eq!(alpha(cx), 102.0 / 255.0, "on losing focus");
        find.update(cx, |_, window, _| window.activate_window())
            .expect("window");
        cx.run_until_parked();
        assert_eq!(alpha(cx), 1.0, "focus regained");
        find.update(cx, |find, window, cx| {
            find.set_transparency(
                |saved| saved.transparency_mode = npp_core::search::settings::Transparency::Always,
                window,
                cx,
            )
        })
        .expect("window");
        assert_eq!(alpha(cx), 102.0 / 255.0, "always");
        find.update(cx, |find, window, cx| {
            find.set_transparency(
                |saved| saved.transparency_mode = npp_core::search::settings::Transparency::None,
                window,
                cx,
            )
        })
        .expect("window");
        assert_eq!(alpha(cx), 1.0);
        cx.update(super::before_quit);
        assert_eq!(config_value("FindHistory", "transparencyMode", cx), "0");
    }

    /// `<GUIConfig name="Searching">` (SRCH-FILL-1, SRCH-CFG-1): the fill options and threshold,
    /// the directory from the active document, the monospaced Find what, In selection's
    /// threshold, and Find All keeping the dialog with `findDlgAlwaysVisible`.
    #[gpui::test]
    async fn searching_options_apply(cx: &mut TestAppContext) {
        let (window, editor, folder) = setup(b"bar x bar\n", cx).await;
        set_config(
            r#"<NotepadPlus><GUIConfigs><GUIConfig name="Searching" fillFindFieldSelectCaret="no"
            fillFindWhatThreshold="2" inSelectionAutocheckThreshold="3" findDlgAlwaysVisible="yes"
            monospacedFontFindDlg="yes" fillDirFieldFromActiveDoc="yes" />
            </GUIConfigs></NotepadPlus>"#,
            cx,
        );
        select(window, &editor, 1..1, cx);
        send(window, command("IDM_SEARCH_FIND"), cx);
        let state = state(cx);
        let text = |cx: &mut TestAppContext| cx.read(|cx| state.read(cx).text.clone());
        assert_eq!(text(cx), "", "no word is selected at the caret");
        assert_eq!(selection(&editor, cx), 1..1);
        let folder = folder.path().canonicalize().expect("canonical");
        assert_eq!(
            cx.read(|cx| state.read(cx).directory.clone()),
            folder.to_string_lossy()
        );
        let family = find_window(cx)
            .update(cx, |find, _, cx| {
                find.find_what
                    .update(cx, |field, cx| field.style(cx).text.font().family.clone())
            })
            .expect("window");
        assert_eq!(family.as_ref(), "Menlo");

        // Over the threshold of 2 the selection does not fill; at it, it does.
        select(window, &editor, 0..3, cx);
        send(window, command("IDM_SEARCH_FIND"), cx);
        assert_eq!(text(cx), "");
        assert!(
            cx.read(|cx| state.read(cx).dialog.checked(Check::InSelection)),
            "3 characters reach inSelectionAutocheckThreshold"
        );
        select(window, &editor, 4..5, cx);
        send(window, command("IDM_SEARCH_FIND"), cx);
        assert_eq!(text(cx), "x");
        assert!(!cx.read(|cx| state.read(cx).dialog.checked(Check::InSelection)));

        type_query("bar", cx);
        in_find_window(super::FindAllCurrent, cx);
        assert!(
            cx.read(|cx| state.read(cx).is_open(cx)),
            "findDlgAlwaysVisible keeps the dialog after a hit"
        );

        set_config(
            r#"<NotepadPlus><GUIConfigs><GUIConfig name="Searching" fillFindFieldWithSelected="no" />
            </GUIConfigs></NotepadPlus>"#,
            cx,
        );
        select(window, &editor, 0..3, cx);
        send(window, command("IDM_SEARCH_FIND"), cx);
        assert_eq!(text(cx), "bar", "Find what keeps its text");
        select(window, &editor, 4..5, cx);
        send(window, command("IDM_SEARCH_FIND"), cx);
        assert_eq!(text(cx), "bar", "no fill at all");
    }

    /// The Replace tab's boxes (`:2347-2351`, `:2510-2514`): Replace All in All Opened Documents
    /// asks only with `confirmReplaceInAllOpenDocs`, and Replace stops on the replacement with
    /// `replaceStopsWithoutFindingNext`.
    #[gpui::test]
    async fn replace_boxes_write_and_apply(cx: &mut TestAppContext) {
        let (window, editor, _folder) = setup(b"a a a\n", cx).await;
        set_config(
            r#"<NotepadPlus><GUIConfigs><GUIConfig name="Searching"
            confirmReplaceInAllOpenDocs="no" replaceStopsWithoutFindingNext="yes" />
            </GUIConfigs></NotepadPlus>"#,
            cx,
        );
        select(window, &editor, 0..1, cx);
        send(window, command("IDM_SEARCH_REPLACE"), cx);
        type_query("a", cx);
        type_replacement("b", cx);
        in_find_window(super::Replace, cx);
        assert_eq!(
            selection(&editor, cx),
            1..1,
            "it stops after the replacement, not on the next match"
        );
        in_find_window(super::ReplaceInOpened, cx);
        assert!(!cx.has_pending_prompt(), "not asked");
        let text = editor.read_with(cx, |editor, cx| editor.text(cx));
        assert_eq!(text, "b b b\n");
    }

    /// `fifFilterFollowsDoc` (`Notepad_plus.cpp:7222-7255`): opening the dialog sets Filters to
    /// the document language's extensions; off, Filters keeps the saved entry.
    #[gpui::test]
    async fn the_filter_follows_the_document(cx: &mut TestAppContext) {
        let (window, _editor, _folder) = setup(b" x\n", cx).await;
        set_config(
            r#"<NotepadPlus><FindHistory fifFilterFollowsDoc="yes"><Filter name="*.rs" />
            </FindHistory></NotepadPlus>"#,
            cx,
        );
        send(window, command("IDM_SEARCH_FIND"), cx);
        let state = state(cx);
        assert_eq!(cx.read(|cx| state.read(cx).filters.clone()), "*.txt ");
        let field = find_window(cx)
            .read_with(cx, |find, cx| find.filters_field.read(cx).text(cx))
            .expect("window");
        assert_eq!(field, "*.txt ");
        assert_eq!(
            cx.read(|cx| state.read(cx).filter_history.clone()),
            ["*.rs"]
        );
    }

    /// Find what's history is recalled with the arrow keys, as a drop-down combo box steps through
    /// its list (SRCH-MAC-1, SRCH-HIST-1): after searching "a" and then "b", Down brings "a" back
    /// without reordering the list, and searching it puts it first (`addText2Combo`, `:74-85`).
    #[gpui::test]
    async fn arrows_recall_the_history(cx: &mut TestAppContext) {
        let (window, _editor, _folder) = setup(b"a b a b\n", cx).await;
        send(window, command("IDM_SEARCH_FIND"), cx);
        type_query("a", cx);
        in_find_window(super::FindNext, cx);
        type_query("b", cx);
        in_find_window(super::FindNext, cx);
        let state = state(cx);
        let history = |cx: &mut TestAppContext| cx.read(|cx| state.read(cx).history.clone());
        assert_eq!(history(cx), ["b", "a"]);
        let find = find_window(cx);
        let field = |cx: &mut TestAppContext| {
            find.read_with(cx, |find, cx| find.find_what.read(cx).text(cx))
                .expect("window")
        };
        cx.simulate_keystrokes(find.into(), "down");
        cx.run_until_parked();
        assert_eq!(field(cx), "a");
        assert_eq!(cx.read(|cx| state.read(cx).text.clone()), "a");
        assert_eq!(history(cx), ["b", "a"], "recalling does not reorder");
        cx.simulate_keystrokes(find.into(), "down");
        cx.run_until_parked();
        assert_eq!(field(cx), "a", "the oldest stays");
        cx.simulate_keystrokes(find.into(), "up");
        cx.run_until_parked();
        assert_eq!(field(cx), "b");
        cx.simulate_keystrokes(find.into(), "down");
        cx.simulate_keystrokes(find.into(), "enter");
        cx.run_until_parked();
        assert_eq!(history(cx), ["a", "b"]);
    }

    /// F3 and Shift+F3 while the Find window is key are its own Find Next and Find Previous
    /// buttons: the accelerator reaches the dialog as `IDM_SEARCH_FINDNEXT` with `HIWORD` 1 and
    /// falls through to `IDC_FINDNEXT`, which reads Find what, adds it to the history
    /// (`updateCombo`) and searches down, or up for `FINDPREV` (`FindReplaceDlg.cpp:2093-2126`).
    /// On the Find in Files and Mark tabs it does nothing (`:2096-2099`).
    #[gpui::test]
    async fn f3_in_the_find_window_adds_to_the_history(cx: &mut TestAppContext) {
        let (window, editor, _folder) = setup(b"a b a b\n", cx).await;
        send(window, command("IDM_SEARCH_FIND"), cx);
        type_query("b", cx);
        let find = find_window(cx);
        cx.simulate_keystrokes(find.into(), "f3");
        cx.run_until_parked();
        let state = state(cx);
        let history = |cx: &mut TestAppContext| cx.read(|cx| state.read(cx).history.clone());
        assert_eq!(history(cx), ["b"], "F3 adds Find what to the history");
        assert_eq!(selection(&editor, cx), 2..3);
        type_query("a", cx);
        cx.simulate_keystrokes(find.into(), "shift-f3");
        cx.run_until_parked();
        assert_eq!(history(cx), ["a", "b"], "Shift+F3 too");
        assert_eq!(selection(&editor, cx), 0..1, "up from the selection");

        send(window, command("IDM_SEARCH_MARK"), cx);
        type_query("b", cx);
        cx.simulate_keystrokes(find.into(), "f3");
        cx.run_until_parked();
        assert_eq!(history(cx), ["a", "b"], "the Mark tab takes no F3");
        assert_eq!(selection(&editor, cx), 0..1);
    }

    /// Types `text` into Replace with, on the Replace tab.
    fn type_replacement(text: &str, cx: &mut TestAppContext) {
        let text = text.to_owned();
        find_window(cx)
            .update(cx, |find, window, cx| {
                find.replace_with
                    .update(cx, |field, cx| field.set_text(text, window, cx))
            })
            .expect("window");
        cx.run_until_parked();
    }

    fn buffer_of(editor: &Entity<Editor>, cx: &mut TestAppContext) -> Entity<language::Buffer> {
        cx.read(|cx| editor.read(cx).buffer().read(cx).as_singleton())
            .expect("one document")
    }

    fn text_of(editor: &Entity<Editor>, cx: &mut TestAppContext) -> String {
        let buffer = buffer_of(editor, cx);
        cx.read(|cx| buffer.read(cx).text())
    }

    /// Search > Replace opens the dialog on its Replace tab (`NppCommands.cpp:1561-1566`).
    fn open_replace(window: WindowHandle<MultiWorkspace>, cx: &mut TestAppContext) {
        send(window, command("IDM_SEARCH_REPLACE"), cx);
    }

    /// Search > Replace and ⌥⌘F open the dialog on the Replace tab, and Search > Find puts it
    /// back on the Find tab (`doDialog(dlgID)`, `NppCommands.cpp:1556-1575`).
    #[gpui::test]
    async fn search_replace_opens_the_replace_tab(cx: &mut TestAppContext) {
        use npp_core::search::dialog::Tab;
        let (window, editor, _folder) = setup(b"a b a\n", cx).await;
        let tab = |cx: &mut TestAppContext| {
            let state = state(cx);
            cx.read(|cx| state.read(cx).dialog.tab)
        };
        open_replace(window, cx);
        assert_eq!(tab(cx), Tab::Replace);
        assert_eq!(
            cx.update(|cx| cx.active_window()),
            Some(find_window(cx).into())
        );
        send(window, command("IDM_SEARCH_FIND"), cx);
        assert_eq!(tab(cx), Tab::Find);
        window
            .update(cx, |_, window, cx| {
                window.focus(&editor.focus_handle(cx), cx)
            })
            .expect("window");
        cx.simulate_keystrokes(window.into(), "ctrl-h");
        cx.run_until_parked();
        assert_eq!(tab(cx), Tab::Replace, "ctrl-h is Replace (CMD-KEY-1)");
    }

    /// Replace All is one Undo (`SCI_BEGINUNDOACTION`/`SCI_ENDUNDOACTION` around `processAll`,
    /// `:2564-2566`) and reports its count and scope (`:2575-2597`); Replace with joins its
    /// history.
    #[gpui::test]
    async fn replace_all_is_one_undo(cx: &mut TestAppContext) {
        let (window, editor, _folder) = setup(b"a b a\r\nb a\r\n", cx).await;
        open_replace(window, cx);
        type_query("a", cx);
        type_replacement("xy", cx);
        in_find_window(super::ReplaceAll, cx);
        assert_eq!(text_of(&editor, cx), "xy b xy\nb xy\n");
        assert_eq!(
            status(cx),
            Some((
                "Replace All: 3 occurrences were replaced in entire file".to_owned(),
                Kind::Message
            ))
        );
        let state = state(cx);
        assert_eq!(cx.read(|cx| state.read(cx).replace_history.clone()), ["xy"]);
        let buffer = buffer_of(&editor, cx);
        buffer.update(cx, |buffer, cx| buffer.undo(cx));
        cx.run_until_parked();
        assert_eq!(
            text_of(&editor, cx),
            "a b a\nb a\n",
            "one Undo reverts it all"
        );
        assert!(
            !cx.read(|cx| buffer.read(cx).is_dirty()),
            "and the clean state"
        );
    }

    /// Replacing the CR of one break (Extended `b\r` with `b`) saves a lone LF there and every
    /// other byte as it was (M3 plan, "Coordinates"; ENC-SAVE-1).
    #[gpui::test]
    async fn replace_cr_saves_lone_lf_byte_exact(cx: &mut TestAppContext) {
        let (window, editor, folder) = setup(b"a\r\nb\r\nc\r\n", cx).await;
        open_replace(window, cx);
        let state = state(cx);
        state.update(cx, |state, _| state.dialog.set_mode(Mode::Extended));
        type_query("b\\r", cx);
        type_replacement("b", cx);
        in_find_window(super::ReplaceAll, cx);
        let buffer = buffer_of(&editor, cx);
        assert!(cx.read(|cx| buffer.read(cx).is_dirty()), "unsaved");
        let project = window
            .read_with(cx, |multi, cx| multi.workspace().read(cx).project().clone())
            .expect("window");
        let task = project.update(cx, |project, cx| project.save_buffer(buffer.clone(), cx));
        for _ in 0..400 {
            cx.run_until_parked();
            if !cx.read(|cx| buffer.read(cx).is_dirty()) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        drop(task);
        let path = folder
            .path()
            .canonicalize()
            .expect("canonical")
            .join("a.txt");
        assert_eq!(std::fs::read(path).expect("read"), b"a\r\nb\nc\r\n");
    }

    /// Closing the window only hides Notepad++'s dialog (`IDCANCEL`, `display(false)`,
    /// `:2087-2090`), so Replace with keeps what was typed: a reopened window shows it, and the
    /// next Replace All writes it instead of deleting the matches.
    #[gpui::test]
    async fn replace_with_survives_close(cx: &mut TestAppContext) {
        let (window, editor, _folder) = setup(b"foo x foo\n", cx).await;
        open_replace(window, cx);
        type_query("foo", cx);
        type_replacement("bar", cx);
        in_find_window(super::Close, cx);
        open_replace(window, cx);
        let field = find_window(cx)
            .read_with(cx, |find, cx| find.replace_with.read(cx).text(cx))
            .expect("window");
        assert_eq!(field, "bar", "the reopened window shows Replace with");
        in_find_window(super::ReplaceAll, cx);
        assert_eq!(text_of(&editor, cx), "bar x bar\n");
    }

    /// Replace All that deletes the whole selection unchecks and disables In selection at once
    /// (`processAll`, `:3449-3456`).
    #[gpui::test]
    async fn replace_all_emptying_the_selection_unchecks_in_selection(cx: &mut TestAppContext) {
        let (window, editor, _folder) = setup(b"xaaay\n", cx).await;
        let state = state_after_open(window, &editor, 1..4, cx);
        state.update(cx, |state, cx| {
            state.dialog.tab = npp_core::search::dialog::Tab::Replace;
            state.dialog.toggle(Check::InSelection, true);
            cx.notify();
        });
        type_query("a", cx);
        type_replacement("", cx);
        in_find_window(super::ReplaceAll, cx);
        assert_eq!(text_of(&editor, cx), "xy\n");
        let boxes = cx.read(|cx| {
            let dialog = &state.read(cx).dialog;
            (
                dialog.checked(Check::InSelection),
                dialog.enabled(Control::InSelection),
            )
        });
        assert_eq!(boxes, (false, false), "unchecked and disabled");
    }

    /// Replace (`IDREPLACE`, `:2326-2345`, `processReplace`, `:3185-3317`) in a CR LF document:
    /// the first click only selects the next match; the next replaces it, selects the one after
    /// and says so; the last wraps to the top. Each replacement is one Undo.
    #[gpui::test]
    async fn replace_selects_then_replaces(cx: &mut TestAppContext) {
        let (window, editor, _folder) = setup(b"a\r\nb a\r\n", cx).await;
        open_replace(window, cx);
        let state = state(cx);
        state.update(cx, |state, _| state.dialog.toggle(Check::Wrap, true));
        select(window, &editor, 1..1, cx);
        type_query("a", cx);
        type_replacement("xy", cx);
        in_find_window(super::Replace, cx);
        assert_eq!(
            text_of(&editor, cx),
            "a\nb a\n",
            "the first click only selects"
        );
        assert_eq!(selection(&editor, cx), 4..5);
        assert_eq!(status(cx), None);
        in_find_window(super::Replace, cx);
        assert_eq!(text_of(&editor, cx), "a\nb xy\n");
        assert_eq!(selection(&editor, cx), 0..1, "the next match, from the top");
        assert_eq!(
            status(cx),
            Some((
                "Replace: Reached document end, started from top.".to_owned(),
                Kind::Reached
            ))
        );
        assert_eq!(cx.read(|cx| state.read(cx).replace_history.clone()), ["xy"]);
        in_find_window(super::Replace, cx);
        assert_eq!(text_of(&editor, cx), "xy\nb xy\n");
        assert_eq!(
            selection(&editor, cx),
            2..2,
            "the caret after the replacement"
        );
        assert_eq!(
            status(cx),
            Some((
                "Replace: 1 occurrence was replaced. No more occurrences were found.".to_owned(),
                Kind::Message
            ))
        );
        let buffer = buffer_of(&editor, cx);
        buffer.update(cx, |buffer, cx| buffer.undo(cx));
        cx.run_until_parked();
        assert_eq!(
            text_of(&editor, cx),
            "a\nb xy\n",
            "one Undo per replacement"
        );
    }

    /// Replace keeps the regex wrapper's state (`BoostRegExSearch.cxx:144-163`): `x*` replaced at
    /// 0 selects the empty match at 2 (SRCH-REPL-02) with its calltip, and Find Next from there
    /// continues it to 3 rather than finding 2 again.
    #[gpui::test]
    async fn replace_keeps_the_search_state(cx: &mut TestAppContext) {
        let (window, editor, _folder) = setup(b"abc\n", cx).await;
        open_replace(window, cx);
        let state = state(cx);
        state.update(cx, |state, _| state.dialog.set_mode(Mode::Regex));
        select(window, &editor, 0..0, cx);
        type_query("x*", cx);
        type_replacement("y", cx);
        in_find_window(super::Replace, cx);
        assert_eq!(text_of(&editor, cx), "yabc\n");
        assert_eq!(selection(&editor, cx), 2..2);
        assert!(call_tip_shown(window, cx), "the next match is zero-length");
        in_find_window(super::FindNext, cx);
        assert_eq!(selection(&editor, cx), 3..3);
    }

    /// Replace on a read-only document (`:3194-3198`): refused with the line, after Replace with
    /// and Find what joined their histories (`updateCombos`, `:2333-2337`); an empty Find what
    /// does nothing (`:3189`).
    #[gpui::test]
    async fn replace_refuses_read_only(cx: &mut TestAppContext) {
        let (window, editor, _folder) = setup(b"a b a\n", cx).await;
        cx.dispatch_action(window.into(), workspace::ToggleReadOnlyFile);
        cx.run_until_parked();
        open_replace(window, cx);
        type_query("", cx);
        in_find_window(super::Replace, cx);
        assert_eq!(status(cx), None, "an empty Find what does nothing");
        type_query("a", cx);
        type_replacement("bb", cx);
        in_find_window(super::Replace, cx);
        assert_eq!(
            status(cx),
            Some((
                "Replace: Cannot replace text. The current document is read only.".to_owned(),
                Kind::NotFound
            ))
        );
        assert_eq!(text_of(&editor, cx), "a b a\n");
        let state = state(cx);
        let histories = cx.read(|cx| {
            let state = state.read(cx);
            (state.history.clone(), state.replace_history.clone())
        });
        assert_eq!(histories, (vec!["a".to_owned()], vec!["bb".to_owned()]));
    }

    /// A read-only document is refused before anything is searched (`:2549-2554`): the status
    /// says so, the text and clean state stay, and a Find Next still finds the original text.
    #[gpui::test]
    async fn read_only_refused(cx: &mut TestAppContext) {
        let (window, editor, _folder) = setup(b"a b a\n", cx).await;
        cx.dispatch_action(window.into(), workspace::ToggleReadOnlyFile);
        cx.run_until_parked();
        open_replace(window, cx);
        type_query("a", cx);
        type_replacement("bb", cx);
        in_find_window(super::ReplaceAll, cx);
        assert_eq!(
            status(cx),
            Some((
                "Replace: Cannot replace text. The current document is read only.".to_owned(),
                Kind::NotFound
            ))
        );
        assert_eq!(text_of(&editor, cx), "a b a\n");
        let buffer = buffer_of(&editor, cx);
        assert!(!cx.read(|cx| buffer.read(cx).is_dirty()));
        select(window, &editor, 1..1, cx);
        type_query("b", cx);
        in_find_window(super::FindNext, cx);
        assert_eq!(
            selection(&editor, cx),
            2..3,
            "the search document is the buffer's"
        );
    }

    /// In selection follows the owner's selection each time the dialog becomes active
    /// (SRCH-INSEL-1, `:1830-1880`): enabled for a single range of at least one character,
    /// checked once it reaches `inSelectionAutocheckThreshold` (1024), disabled with several
    /// ranges; Count then counts inside the selection and names it (`:3378-3410`, `:4536-4560`).
    #[gpui::test]
    async fn in_selection_follows_activation_and_scopes_count(cx: &mut TestAppContext) {
        let (window, editor, _folder) = setup("bar ".repeat(300).as_bytes(), cx).await;
        let state = state_after_open(window, &editor, 0..7, cx);
        let effective = |cx: &mut TestAppContext| {
            cx.read(|cx| {
                let dialog = &state.read(cx).dialog;
                (
                    dialog.enabled(Control::InSelection),
                    dialog.checked(Check::InSelection),
                    dialog.options.in_selection,
                )
            })
        };
        assert_eq!(
            effective(cx),
            (true, false, false),
            "7 characters: enabled only"
        );
        state.update(cx, |state, _| state.dialog.toggle(Check::InSelection, true));
        type_query("bar", cx);
        in_find_window(super::Count, cx);
        assert_eq!(
            status(cx).map(|(text, _)| text),
            Some("Count: 2 matches in selected text".to_owned())
        );

        let state = state_after_open(window, &editor, 0..1024, cx);
        assert_eq!(
            effective(cx),
            (true, true, true),
            "1024 characters: checked"
        );
        type_query("bar", cx);
        in_find_window(super::Count, cx);
        assert_eq!(
            status(cx).map(|(text, _)| text),
            Some("Count: 256 matches in selected text".to_owned())
        );

        window
            .update(cx, |_, window, cx| {
                editor.update(cx, |editor, cx| {
                    editor.change_selections(Default::default(), window, cx, |s| {
                        s.select_ranges([
                            editor::MultiBufferOffset(0)..editor::MultiBufferOffset(3),
                            editor::MultiBufferOffset(8)..editor::MultiBufferOffset(11),
                        ])
                    })
                })
            })
            .expect("window");
        send(window, command("IDM_SEARCH_FIND"), cx);
        assert_eq!(
            cx.read(|cx| {
                let dialog = &state.read(cx).dialog;
                (
                    dialog.enabled(Control::InSelection),
                    dialog.options.in_selection,
                )
            }),
            (false, false),
            "several ranges disable it"
        );
        type_query("bar", cx);
        in_find_window(super::Count, cx);
        assert_eq!(
            status(cx).map(|(text, _)| text),
            Some("Count: 300 matches in entire file".to_owned())
        );
    }

    /// Selects `range` in the document and opens the dialog, which activates it.
    fn state_after_open(
        window: WindowHandle<MultiWorkspace>,
        editor: &Entity<Editor>,
        range: std::ops::Range<usize>,
        cx: &mut TestAppContext,
    ) -> Entity<FindDialog> {
        select(window, editor, range, cx);
        send(window, command("IDM_SEARCH_FIND"), cx);
        state(cx)
    }

    /// A zero-length match shows the calltip "^ zero length match" at it (`:3161-3166`); the
    /// next Find Next cancels it first (`:3009`), and so do Close (`:2088`) and moving the caret
    /// (Scintilla's key commands, `ScintillaBase.cxx:185-201`). Two zero-length matches in a
    /// row: the second search cancels the first tip and shows its own, one line lower.
    #[gpui::test]
    async fn zero_length_match_shows_the_calltip(cx: &mut TestAppContext) {
        let (window, editor, _folder) = setup(b"a\n\n\nb\n", cx).await;
        send(window, command("IDM_SEARCH_FIND"), cx);
        let state = state(cx);
        state.update(cx, |state, _| state.dialog.set_mode(Mode::Regex));
        select(window, &editor, 0..0, cx);
        type_query("^$", cx);
        in_find_window(super::FindNext, cx);
        assert_eq!(selection(&editor, cx), 2..2);
        assert!(call_tip_shown(window, cx), "the calltip under the match");
        let first = call_tip_top(window, cx).expect("shown");
        in_find_window(super::FindNext, cx);
        assert_eq!(selection(&editor, cx), 3..3, "the next empty line");
        let second = call_tip_top(window, cx).expect("the second match has its calltip");
        assert!(
            second > first,
            "under the second match: {second:?} > {first:?}"
        );
        type_query("b", cx);
        in_find_window(super::FindNext, cx);
        assert_eq!(selection(&editor, cx), 4..5);
        assert!(
            !call_tip_shown(window, cx),
            "a match with length cancels it"
        );

        type_query("^$", cx);
        select(window, &editor, 0..0, cx);
        in_find_window(super::FindNext, cx);
        assert!(call_tip_shown(window, cx));
        select(window, &editor, 0..0, cx);
        assert!(!call_tip_shown(window, cx), "moving the caret cancels it");

        select(window, &editor, 0..0, cx);
        in_find_window(super::FindNext, cx);
        assert!(call_tip_shown(window, cx));
        in_find_window(super::Close, cx);
        assert!(!call_tip_shown(window, cx), "Close cancels it");
    }

    /// The calltip tests the raw match, not the selection made of it (`:3152-3166`): an
    /// Extended `\n` matches the LF of a CR LF, whose selection is moved out of the pair and
    /// may collapse to a caret, but the match has a length, so no calltip shows, on Find Next or
    /// on Replace's first click.
    #[gpui::test]
    async fn a_match_inside_crlf_shows_no_calltip(cx: &mut TestAppContext) {
        let (window, editor, _folder) = setup(b"a\r\nb\r\n", cx).await;
        send(window, command("IDM_SEARCH_FIND"), cx);
        let state = state(cx);
        state.update(cx, |state, _| state.dialog.set_mode(Mode::Extended));
        select(window, &editor, 0..0, cx);
        type_query("\\n", cx);
        in_find_window(super::FindNext, cx);
        assert!(!call_tip_shown(window, cx), "Find Next");
        open_replace(window, cx);
        select(window, &editor, 0..0, cx);
        type_replacement("x", cx);
        in_find_window(super::Replace, cx);
        assert!(!call_tip_shown(window, cx), "Replace");
    }

    fn call_tip_shown(window: WindowHandle<MultiWorkspace>, cx: &mut TestAppContext) -> bool {
        let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        visual.update(|window, _| window.refresh());
        visual.run_until_parked();
        visual.debug_bounds("zero-length-calltip").is_some()
    }

    fn call_tip_top(
        window: WindowHandle<MultiWorkspace>,
        cx: &mut TestAppContext,
    ) -> Option<gpui::Pixels> {
        let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        visual.update(|window, _| window.refresh());
        visual.run_until_parked();
        visual
            .debug_bounds("zero-length-calltip")
            .map(|bounds| bounds.origin.y)
    }

    /// The status line's reason is its tooltip (`setStatusbarMessage`, `:4433-4440`): the
    /// not-found guidance outside the most lax options, Boost's message for an invalid regex;
    /// a line without one has none.
    #[gpui::test]
    async fn status_reason_is_the_tooltip(cx: &mut TestAppContext) {
        let (window, editor, _folder) = setup(b"bar x bar\n", cx).await;
        send(window, command("IDM_SEARCH_FIND"), cx);
        let state = state(cx);
        state.update(cx, |state, _| state.dialog.toggle(Check::MatchCase, true));
        select(window, &editor, 4..4, cx);
        type_query("zz", cx);
        in_find_window(super::FindNext, cx);
        assert!(hover_status(cx), "the not-found reason");

        state.update(cx, |state, _| state.dialog.toggle(Check::MatchCase, false));
        select(window, &editor, 5..5, cx);
        type_query("x", cx);
        in_find_window(super::FindNext, cx);
        assert_eq!(status(cx).map(|(_, kind)| kind), Some(Kind::Reached));
        assert!(!hover_status(cx), "a wrap has no reason");
    }

    /// Hovers the status line until a tooltip would show; whether the reason's is painted.
    fn hover_status(cx: &mut TestAppContext) -> bool {
        let mut visual = gpui::VisualTestContext::from_window(find_window(cx).into(), cx);
        visual.run_until_parked();
        let bounds = visual.debug_bounds("find-status").expect("the status line");
        visual.simulate_mouse_move(
            gpui::point(gpui::px(0.), gpui::px(0.)),
            None,
            Default::default(),
        );
        visual.simulate_mouse_move(bounds.center(), None, Default::default());
        visual
            .executor()
            .advance_clock(std::time::Duration::from_millis(600));
        visual.run_until_parked();
        let shown = visual.debug_bounds("find-status-reason").is_some();
        visual.simulate_mouse_move(
            gpui::point(gpui::px(0.), gpui::px(0.)),
            None,
            Default::default(),
        );
        visual.run_until_parked();
        shown
    }

    /// The dialog's own Find Previous, Find Next and Shift+Return switch `_options`' direction
    /// before searching (`:2119-2137`), so a failure names the scope of the direction searched
    /// (`:4514`, `:4536-4560`). Find Previous from the menu searches a copy (`NppCommands.cpp:
    /// 1617-1620`) and names the dialog's direction.
    #[gpui::test]
    async fn not_found_names_the_direction_searched(cx: &mut TestAppContext) {
        let (window, editor, _folder) = setup(b"bar x bar\n", cx).await;
        send(window, command("IDM_SEARCH_FIND"), cx);
        let state = state(cx);
        state.update(cx, |state, _| state.dialog.toggle(Check::Wrap, false));
        select(window, &editor, 4..4, cx);
        type_query("zz", cx);
        let text = |cx: &mut TestAppContext| status(cx).map(|(text, _)| text);
        let up = "Find: Can't find the text \"zz\" from start-of-file to caret".to_owned();
        let down = "Find: Can't find the text \"zz\" from caret to end-of-file".to_owned();
        in_find_window(super::FindUp, cx);
        assert_eq!(text(cx), Some(up.clone()), "Find Previous");
        in_find_window(super::FindNextReversed, cx);
        assert_eq!(text(cx), Some(up.clone()), "Shift+Return, Backward off");
        in_find_window(super::FindNext, cx);
        assert_eq!(text(cx), Some(down.clone()), "Return, Backward off");
        send(window, command("IDM_SEARCH_FINDPREV"), cx);
        assert_eq!(text(cx), Some(down.clone()), "the menu names the dialog's");
        state.update(cx, |state, _| state.dialog.toggle(Check::Backward, true));
        in_find_window(super::FindDown, cx);
        assert_eq!(text(cx), Some(down.clone()), "Find Next, Backward on");
        in_find_window(super::FindNextReversed, cx);
        assert_eq!(text(cx), Some(down), "Shift+Return, Backward on");
        in_find_window(super::FindNext, cx);
        assert_eq!(text(cx), Some(up), "Return, Backward on");
    }

    /// Find (Volatile) Next's status goes to the dialog's line while it is open: it always
    /// wraps, so finding the only "x" again reports the end reached.
    #[gpui::test]
    async fn volatile_reports_to_the_dialog(cx: &mut TestAppContext) {
        let (window, editor, _folder) = setup(b"bar x\n", cx).await;
        send(window, command("IDM_SEARCH_FIND"), cx);
        select(window, &editor, 4..5, cx);
        send(window, command("IDM_SEARCH_VOLATILE_FINDNEXT"), cx);
        assert_eq!(selection(&editor, cx), 4..5);
        assert_eq!(status(cx).map(|(_, kind)| kind), Some(Kind::Reached));
    }

    /// Search > Mark... opens the Mark tab (`NppCommands.cpp:1558-1567`). Mark All fills
    /// indicator 31 over each match on the document's editor, bookmarks their lines with
    /// Bookmark line and reports "Mark: N matches" with its scope (`:2659-2712`). Return is Mark
    /// All there (`setDefaultButton(IDCMARKALL)`, `:5527`). Purge for each search clears the
    /// earlier marks and bookmarks first (`:3546-3552`); Clear all marks clears both and the
    /// status line (`:2713-2722`).
    #[gpui::test]
    // A run list of one is what the assertion means, not a misspelt range.
    #[allow(clippy::single_range_in_vec_init)]
    async fn mark_all_marks_bookmarks_and_purges(cx: &mut TestAppContext) {
        use crate::marks::tests::{bookmarks, painted, runs};
        use npp_core::search::dialog::Tab;
        use npp_core::search::marks::FOUND;
        let (window, editor, _folder) = setup(b"cat concat cat\r\nx cat\r\n", cx).await;
        send(window, command("IDM_SEARCH_MARK"), cx);
        let state = state(cx);
        assert_eq!(cx.read(|cx| state.read(cx).dialog.tab), Tab::Mark);
        type_query("cat", cx);
        state.update(cx, |state, _| {
            state.dialog.toggle(Check::BookmarkLine, true)
        });
        in_find_window(super::MarkAll, cx);
        assert_eq!(
            status(cx),
            Some(("Mark: 4 matches in entire file".to_owned(), Kind::Message))
        );
        assert_eq!(runs(&editor, FOUND, cx), [0..3, 7..10, 11..14, 17..20]);
        assert_eq!(
            painted(window, &editor, FOUND, cx),
            [
                (0, 0)..(0, 3),
                (0, 7)..(0, 10),
                (0, 11)..(0, 14),
                (1, 2)..(1, 5)
            ]
        );
        assert_eq!(bookmarks(&editor, cx), [0, 1]);

        state.update(cx, |state, _| state.dialog.toggle(Check::Purge, true));
        type_query("x", cx);
        let find = find_window(cx);
        cx.simulate_keystrokes(find.into(), "enter");
        cx.run_until_parked();
        assert_eq!(
            status(cx).map(|(text, _)| text),
            Some("Mark: 1 match in entire file".to_owned())
        );
        assert_eq!(runs(&editor, FOUND, cx), [15..16]);
        assert_eq!(bookmarks(&editor, cx), [1]);

        in_find_window(super::ClearMarks, cx);
        assert!(runs(&editor, FOUND, cx).is_empty());
        assert!(painted(window, &editor, FOUND, cx).is_empty());
        assert_eq!(bookmarks(&editor, cx), Vec::<usize>::new());
        assert_eq!(status(cx), None);
    }

    /// Copy Marked Text, the button and Search > Copy Styled Text > Find Mark Style
    /// (`IDM_SEARCH_MARKEDTOCLIP`, `NppCommands.cpp:1893-1897`), copies indicator 31's runs, each
    /// followed by CR LF when there are several (SRCH-MARK-2). Jump Down and Jump Up > Find Mark
    /// Style (`_DEF`, `:1803-1851`) select the next and previous run from the caret, wrapping
    /// (SRCH-STYLE-1); a run the caret ends is found again by Jump Up, caret at its start.
    #[gpui::test]
    async fn copy_marked_text_and_jump_find_mark_style(cx: &mut TestAppContext) {
        let (window, editor, _folder) = setup(b"cat concat cat\r\nx cat\r\n", cx).await;
        let clipboard = |cx: &mut TestAppContext| {
            cx.read_from_clipboard()
                .and_then(|item| item.text())
                .unwrap_or_default()
        };
        send(window, command("IDM_SEARCH_MARK"), cx);
        type_query("cat", cx);
        in_find_window(super::MarkAll, cx);
        in_find_window(super::CopyMarked, cx);
        assert_eq!(clipboard(cx), "cat\r\ncat\r\ncat\r\ncat\r\n");
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("other".to_owned()));
        send(window, command("IDM_SEARCH_MARKEDTOCLIP"), cx);
        assert_eq!(clipboard(cx), "cat\r\ncat\r\ncat\r\ncat\r\n");

        select(window, &editor, 0..0, cx);
        send(window, command("IDM_SEARCH_GONEXTMARKER_DEF"), cx);
        assert_eq!(selection(&editor, cx), 7..10);
        send(window, command("IDM_SEARCH_GOPREVMARKER_DEF"), cx);
        assert_eq!(selection(&editor, cx), 7..10, "the run the caret ended");
        send(window, command("IDM_SEARCH_GOPREVMARKER_DEF"), cx);
        assert_eq!(selection(&editor, cx), 0..3);
        send(window, command("IDM_SEARCH_GOPREVMARKER_DEF"), cx);
        assert_eq!(selection(&editor, cx), 17..20, "wrapped to the last run");
    }

    /// Overlapping Replace in Files invocations are ignored while one is already in flight.
    #[gpui::test]
    async fn replace_in_files_guards_against_overlapping_invocations(cx: &mut TestAppContext) {
        let (window, _editor, folder) = setup(b"ab\n", cx).await;
        let root = folder.path().canonicalize().expect("canonical");
        send(window, command("IDM_SEARCH_FINDINFILES"), cx);
        type_query("ab", cx);
        type_files_fields("zz", "*.txt", &root.to_string_lossy(), cx);
        in_find_window(super::ReplaceInFiles, cx);
        let dialog = state(cx);
        assert!(cx.read(|cx| dialog.read(cx).is_replacing_in_files()));
        // Second click while prompt is pending must be ignored (no second prompt queued).
        in_find_window(super::ReplaceInFiles, cx);
        cx.simulate_prompt_answer("Cancel");
        cx.run_until_parked();
        assert!(!cx.read(|cx| dialog.read(cx).is_replacing_in_files()));
        assert!(
            !cx.has_pending_prompt(),
            "second ReplaceInFiles click must not queue a second prompt"
        );
    }

    #[gpui::test]
    async fn highlight_all_matches_paints_and_clears_on_close(cx: &mut TestAppContext) {
        let (window, editor, _folder) = setup(b"bar x bar y bar\n", cx).await;
        let painted = |cx: &mut TestAppContext| -> Vec<std::ops::Range<u32>> {
            let colour: gpui::Hsla = gpui::rgba(super::HIGHLIGHT_COLOUR).into();
            window
                .update(cx, |_, window, cx| {
                    editor.update(cx, |editor, cx| {
                        editor
                            .all_text_background_highlights(window, cx)
                            .into_iter()
                            .filter(|(_, painted)| *painted == colour)
                            .map(|(range, _)| range.start.column()..range.end.column())
                            .collect()
                    })
                })
                .expect("window")
        };

        send(window, command("IDM_SEARCH_FIND"), cx);
        type_query("bar", cx);
        let find = find_window(cx);
        find.update(cx, |fw, _, cx| fw.toggle_highlight_matches(true, cx))
            .expect("window");
        cx.run_until_parked();
        assert_eq!(painted(cx), [0..3, 6..9, 12..15]);

        find.update(cx, |fw, _, cx| fw.toggle_highlight_matches(false, cx))
            .expect("window");
        cx.run_until_parked();
        assert!(painted(cx).is_empty());

        find.update(cx, |fw, _, cx| fw.toggle_highlight_matches(true, cx))
            .expect("window");
        cx.run_until_parked();
        assert_eq!(painted(cx), [0..3, 6..9, 12..15]);
        in_find_window(super::Close, cx);
        assert!(painted(cx).is_empty());
    }
}
