//! The app side of the agent CLI (ADR 0021, MAC-CLI-1): a thread accepts `tessera-cli`
//! connections on the user's socket and each request is handled on the main thread by
//! [`handle`]. Nothing here writes a document: `text` reads an open buffer, `open` and `run` take
//! the paths the menu takes.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use editor::Editor;
use futures::StreamExt as _;
use gpui::{AnyWindowHandle, App, AsyncApp, Entity, WindowHandle};
use language::{Buffer, Capability, Point};
use tessera_cli::{Document, Incoming, Reply, Request};
use workspace::{AppState, MultiWorkspace, NewFile, OpenOptions, OpenVisible};

/// How often `wait` looks whether its documents are still open.
const WAIT_POLL: Duration = Duration::from_millis(200);
/// Notepad++'s default tab size, which `SCI_FINDCOLUMN` counts a tab to.
const TAB: usize = 4;

/// Listens on the user's socket. Another running Tessera keeps it, and this app then serves no CLI.
pub fn start(app_state: Arc<AppState>, cx: &mut App) {
    let listener = match tessera_cli::socket_path().and_then(|path| tessera_cli::bind(&path)) {
        Ok(listener) => listener,
        Err(error) => {
            log::warn!("the tessera command line is not served: {error}");
            return;
        }
    };
    let (incoming_tx, mut incoming_rx) = futures::channel::mpsc::unbounded::<Incoming>();
    let serving = std::thread::Builder::new()
        .name("tessera-cli".into())
        .spawn(move || {
            tessera_cli::serve(listener, |incoming| {
                if incoming_tx.unbounded_send(incoming).is_err() {
                    log::debug!("a tessera-cli request after the app stopped listening");
                }
            })
        });
    if let Err(error) = serving {
        log::error!("the tessera command line could not start: {error}");
        return;
    }
    cx.spawn(async move |cx| {
        while let Some(incoming) = incoming_rx.next().await {
            let app_state = app_state.clone();
            cx.spawn(async move |cx| {
                let reply = handle(incoming.request.clone(), app_state, cx).await;
                incoming.reply(&reply);
            })
            .detach();
        }
    })
    .detach();
}

/// Performs one request.
pub(crate) async fn handle(request: Request, app_state: Arc<AppState>, cx: &mut AsyncApp) -> Reply {
    match request {
        Request::List => cx.update(|cx| Reply {
            documents: open_documents(cx)
                .into_iter()
                .map(|(name, buffer)| Document {
                    name,
                    dirty: buffer.read(cx).is_dirty(),
                })
                .collect(),
            ..Reply::default()
        }),
        Request::Text { path } => cx.update(|cx| {
            let found = open_documents(cx)
                .into_iter()
                .find(|(name, _)| Path::new(name) == path);
            match found {
                Some((_, buffer)) => Reply {
                    text: Some(crate::commands::document_view(&buffer, cx).2),
                    ..Reply::default()
                },
                None => Reply::refused(format!("{} is not open in Tessera", path.display())),
            }
        }),
        Request::Goto { line, column } => cx.update(|cx| {
            let Some(window) = front_window(cx) else {
                return Reply::refused("Tessera has no window");
            };
            in_window(window.into(), cx, |multi, window, cx| {
                let Some(editor) = multi.workspace().read(cx).active_item_as::<Editor>(cx) else {
                    return Reply::refused("no document is active");
                };
                editor.update(cx, |editor, cx| {
                    place_caret(editor, line, column, window, cx)
                });
                Reply::default()
            })
        }),
        Request::Run { command } => cx.update(|cx| run(&command, cx)),
        Request::Open {
            paths,
            line,
            column,
            language,
            read_only,
            new_window,
            wait,
        } => {
            let opened = open(paths, new_window, app_state, cx).await;
            let (window, editors, errors) = match opened {
                Ok(opened) => opened,
                Err(error) => return Reply::refused(format!("{error:#}")),
            };
            in_window(window, cx, |_, window, cx| {
                for editor in &editors {
                    editor.update(cx, |editor, cx| {
                        if read_only && let Some(buffer) = editor.buffer().read(cx).as_singleton() {
                            buffer.update(cx, |buffer, cx| {
                                if buffer.capability() == Capability::ReadWrite {
                                    buffer.set_capability(Capability::Read, cx);
                                }
                            });
                        }
                        if let Some(line) = line {
                            place_caret(editor, line, column, window, cx);
                        }
                    });
                }
                Reply::default()
            });
            if let Some(language) = language {
                // `-l` (`winmain.cpp:267–273`) names a language as `langs.xml` does; the
                // Language menu command of that name sets it on the active document.
                let command = format!("IDM_LANG_{}", language.to_uppercase());
                if lookup(&command).is_some() {
                    cx.update(|cx| run(&command, cx));
                }
            }
            if !errors.is_empty() {
                return Reply::refused(errors.join("\n"));
            }
            if wait {
                let names: Vec<PathBuf> = cx.update(|cx| {
                    editors
                        .iter()
                        .filter_map(|editor| editor.read(cx).buffer().read(cx).as_singleton())
                        .filter_map(|buffer| abs_path(&buffer, cx))
                        .collect()
                });
                loop {
                    let still_open = cx.update(|cx| {
                        open_documents(cx)
                            .iter()
                            .any(|(name, _)| names.iter().any(|path| Path::new(name) == path))
                    });
                    if !still_open {
                        break;
                    }
                    cx.background_executor().timer(WAIT_POLL).await;
                }
            }
            Reply::default()
        }
    }
}

type Opened = (AnyWindowHandle, Vec<Entity<Editor>>, Vec<String>);

/// Opens `paths` as tabs of the front window, or of a new one (`-multiInst`, or no window), as
/// File > Open does: files as invisible worktrees. No paths opens one new document.
async fn open(
    paths: Vec<PathBuf>,
    new_window: bool,
    app_state: Arc<AppState>,
    cx: &mut AsyncApp,
) -> anyhow::Result<Opened> {
    let front = if new_window {
        None
    } else {
        cx.update(|cx| front_window(cx)).map(AnyWindowHandle::from)
    };
    let window = match front {
        Some(window) => {
            if paths.is_empty() {
                in_window(window, cx, |multi, window, cx| {
                    multi.workspace().update(cx, |workspace, cx| {
                        Editor::new_file(workspace, &NewFile, window, cx)
                    })
                });
            }
            window
        }
        None => {
            let (window_tx, window_rx) = futures::channel::oneshot::channel();
            let empty = paths.is_empty();
            cx.update(|cx| {
                workspace::open_new(
                    OpenOptions::default(),
                    app_state,
                    cx,
                    move |w, window, cx| {
                        if empty {
                            Editor::new_file(w, &NewFile, window, cx);
                        }
                        window_tx.send(window.window_handle()).ok();
                    },
                )
            })
            .await?;
            window_rx.await?
        }
    };
    if paths.is_empty() {
        return Ok((window, Vec::new(), Vec::new()));
    }
    let opening = window.update(cx, |root, window, cx| {
        window.activate_window();
        let multi = root.downcast::<MultiWorkspace>().ok()?;
        let workspace = multi.read(cx).workspace().clone();
        Some(workspace.update(cx, |workspace, cx| {
            let options = OpenOptions {
                visible: Some(OpenVisible::OnlyDirectories),
                ..Default::default()
            };
            workspace.open_paths(paths.clone(), options, None, window, cx)
        }))
    })?;
    let Some(opening) = opening else {
        anyhow::bail!("the window has no workspace");
    };
    let mut editors = Vec::new();
    let mut errors = Vec::new();
    for (path, item) in paths.iter().zip(opening.await) {
        match item {
            Some(Ok(item)) => {
                if let Some(editor) = cx.update(|cx| item.act_as::<Editor>(cx)) {
                    editors.push(editor);
                }
            }
            Some(Err(error)) => errors.push(format!("{}: {error:#}", path.display())),
            None => errors.push(format!("{}: not opened", path.display())),
        }
    }
    Ok((window, editors, errors))
}

fn in_window<R: Default>(
    window: AnyWindowHandle,
    cx: &mut impl gpui::AppContext,
    f: impl FnOnce(&mut MultiWorkspace, &mut gpui::Window, &mut gpui::Context<MultiWorkspace>) -> R,
) -> R {
    let Some(window) = window.downcast::<MultiWorkspace>() else {
        return R::default();
    };
    window.update(cx, f).unwrap_or_default()
}

fn front_window(cx: &App) -> Option<WindowHandle<MultiWorkspace>> {
    cx.window_stack()
        .unwrap_or_else(|| cx.windows())
        .into_iter()
        .find_map(|window| window.downcast::<MultiWorkspace>())
}

/// Every open document, front window first: its path, or its tab name when it has none.
fn open_documents(cx: &App) -> Vec<(String, Entity<Buffer>)> {
    let windows = cx.window_stack().unwrap_or_else(|| cx.windows());
    let mut documents: Vec<(String, Entity<Buffer>)> = Vec::new();
    for window in windows {
        let Some(multi) = window
            .downcast::<MultiWorkspace>()
            .and_then(|window| window.read(cx).ok())
        else {
            continue;
        };
        let workspace = multi.workspace().read(cx);
        for pane in workspace.panes() {
            for item in pane.read(cx).items() {
                let Some(editor) = item.act_as::<Editor>(cx) else {
                    continue;
                };
                let multi_buffer = editor.read(cx).buffer().read(cx);
                let Some(buffer) = multi_buffer.as_singleton() else {
                    continue;
                };
                if documents.iter().any(|(_, seen)| *seen == buffer) {
                    continue;
                }
                let name = abs_path(&buffer, cx).map_or_else(
                    || multi_buffer.title(cx).to_string(),
                    |path| path.to_string_lossy().into_owned(),
                );
                documents.push((name, buffer));
            }
        }
    }
    documents
}

fn abs_path(buffer: &Entity<Buffer>, cx: &App) -> Option<PathBuf> {
    Some(buffer.read(cx).file()?.as_local()?.abs_path(cx))
}

/// The menu command named `command` (`IDM_*`) or numbered so (`menuCmdID.h`).
fn lookup(command: &str) -> Option<npp_core::menu::CommandId> {
    let number = command.parse::<u32>().ok();
    npp_core::menu::commands()
        .into_iter()
        .map(|(_, _, id)| id)
        .find(|id| id.name == command || Some(id.value) == number)
}

/// The menu commands `run` performs (ADR 0021): editor commands that start no other program,
/// open no URL and reach no network. Every other performed command is refused by name, so a
/// command Tessera learns later stays refused here until it is added. The tests list what is left
/// out and why.
const RUN_ALLOWED: &[&str] = &[
    "IDM_ABOUT",
    "IDM_CMDLINEARGUMENTS",
    "IDM_DEBUGINFO",
    "IDM_EDIT_AUTOCOMPLETE_CURRENTFILE",
    "IDM_EDIT_AUTOCOMPLETE_PATH",
    "IDM_EDIT_BEGINENDSELECT",
    "IDM_EDIT_BEGINENDSELECT_COLUMNMODE",
    "IDM_EDIT_BLANKLINEABOVECURRENT",
    "IDM_EDIT_BLANKLINEBELOWCURRENT",
    "IDM_EDIT_CLEARREADONLYFORALLDOCS",
    "IDM_EDIT_COLUMNMODE",
    "IDM_EDIT_COLUMNMODETIP",
    "IDM_EDIT_COPY",
    "IDM_EDIT_COPY_ALL_NAMES",
    "IDM_EDIT_COPY_ALL_PATHS",
    "IDM_EDIT_CURRENTDIRTOCLIP",
    "IDM_EDIT_CUT",
    "IDM_EDIT_DELETE",
    "IDM_EDIT_DUP_LINE",
    "IDM_EDIT_EOL2WS",
    "IDM_EDIT_FILENAMETOCLIP",
    "IDM_EDIT_FULLPATHTOCLIP",
    "IDM_EDIT_INSERT_DATETIME_LONG",
    "IDM_EDIT_INSERT_DATETIME_SHORT",
    "IDM_EDIT_INS_TAB",
    "IDM_EDIT_INVERTCASE",
    "IDM_EDIT_JOIN_LINES",
    "IDM_EDIT_LINE_DOWN",
    "IDM_EDIT_LINE_UP",
    "IDM_EDIT_LOWERCASE",
    "IDM_EDIT_MULTISELECTALL",
    "IDM_EDIT_MULTISELECTALLMATCHCASE",
    "IDM_EDIT_MULTISELECTALLMATCHCASEWHOLEWORD",
    "IDM_EDIT_MULTISELECTALLWHOLEWORD",
    "IDM_EDIT_MULTISELECTNEXT",
    "IDM_EDIT_MULTISELECTNEXTMATCHCASE",
    "IDM_EDIT_MULTISELECTNEXTMATCHCASEWHOLEWORD",
    "IDM_EDIT_MULTISELECTNEXTWHOLEWORD",
    "IDM_EDIT_MULTISELECTSSKIP",
    "IDM_EDIT_MULTISELECTUNDO",
    "IDM_EDIT_OPENSELECTEDFILETOEDIT",
    "IDM_EDIT_PASTE",
    "IDM_EDIT_PASTE_AS_HTML",
    "IDM_EDIT_PASTE_AS_RTF",
    "IDM_EDIT_PROPERCASE_BLEND",
    "IDM_EDIT_PROPERCASE_FORCE",
    "IDM_EDIT_RANDOMCASE",
    "IDM_EDIT_REDACT_SELECTION",
    "IDM_EDIT_REDO",
    "IDM_EDIT_REMOVEEMPTYLINES",
    "IDM_EDIT_REMOVEEMPTYLINESWITHBLANK",
    "IDM_EDIT_REMOVE_ANY_DUP_LINES",
    "IDM_EDIT_REMOVE_CONSECUTIVE_DUP_LINES",
    "IDM_EDIT_RMV_TAB",
    "IDM_EDIT_SELECTALL",
    "IDM_EDIT_SENTENCECASE_BLEND",
    "IDM_EDIT_SENTENCECASE_FORCE",
    "IDM_EDIT_SETREADONLYFORALLDOCS",
    "IDM_EDIT_SORTLINES_DECIMALCOMMA_ASCENDING",
    "IDM_EDIT_SORTLINES_DECIMALCOMMA_DESCENDING",
    "IDM_EDIT_SORTLINES_DECIMALDOT_ASCENDING",
    "IDM_EDIT_SORTLINES_DECIMALDOT_DESCENDING",
    "IDM_EDIT_SORTLINES_INTEGER_ASCENDING",
    "IDM_EDIT_SORTLINES_INTEGER_DESCENDING",
    "IDM_EDIT_SORTLINES_LENGTH_ASCENDING",
    "IDM_EDIT_SORTLINES_LENGTH_DESCENDING",
    "IDM_EDIT_SORTLINES_LEXICOGRAPHIC_ASCENDING",
    "IDM_EDIT_SORTLINES_LEXICOGRAPHIC_DESCENDING",
    "IDM_EDIT_SORTLINES_LEXICO_CASE_INSENS_ASCENDING",
    "IDM_EDIT_SORTLINES_LEXICO_CASE_INSENS_DESCENDING",
    "IDM_EDIT_SORTLINES_LOCALE_ASCENDING",
    "IDM_EDIT_SORTLINES_LOCALE_DESCENDING",
    "IDM_EDIT_SORTLINES_RANDOMLY",
    "IDM_EDIT_SORTLINES_REVERSE_ORDER",
    "IDM_EDIT_SW2TAB_ALL",
    "IDM_EDIT_SW2TAB_LEADING",
    "IDM_EDIT_TAB2SW",
    "IDM_EDIT_TOGGLEREADONLY",
    "IDM_EDIT_TRIMALL",
    "IDM_EDIT_TRIMLINEHEAD",
    "IDM_EDIT_TRIMTRAILING",
    "IDM_EDIT_TRIM_BOTH",
    "IDM_EDIT_UNDO",
    "IDM_EDIT_UPPERCASE",
    "IDM_FILE_CLOSE",
    "IDM_FILE_CLOSEALL",
    "IDM_FILE_CLOSEALL_BUT_CURRENT",
    "IDM_FILE_CLOSEALL_BUT_PINNED",
    "IDM_FILE_CLOSEALL_TOLEFT",
    "IDM_FILE_CLOSEALL_TORIGHT",
    "IDM_FILE_CLOSEALL_UNCHANGED",
    "IDM_FILE_DELETE",
    "IDM_FILE_EXIT",
    "IDM_FILE_NEW",
    "IDM_FILE_OPEN",
    "IDM_FILE_RELOAD",
    "IDM_FILE_SAVE",
    "IDM_FILE_SAVEALL",
    "IDM_FILE_SAVEAS",
    "IDM_FILE_SAVECOPYAS",
    "IDM_FORMAT_AS_UTF_8",
    "IDM_FORMAT_BIG5",
    "IDM_FORMAT_CONV2_AS_UTF_8",
    "IDM_FORMAT_CONV2_UTF_16BE",
    "IDM_FORMAT_CONV2_UTF_16LE",
    "IDM_FORMAT_CONV2_UTF_8",
    "IDM_FORMAT_DOS_437",
    "IDM_FORMAT_DOS_720",
    "IDM_FORMAT_DOS_737",
    "IDM_FORMAT_DOS_775",
    "IDM_FORMAT_DOS_850",
    "IDM_FORMAT_DOS_852",
    "IDM_FORMAT_DOS_855",
    "IDM_FORMAT_DOS_857",
    "IDM_FORMAT_DOS_858",
    "IDM_FORMAT_DOS_860",
    "IDM_FORMAT_DOS_861",
    "IDM_FORMAT_DOS_862",
    "IDM_FORMAT_DOS_863",
    "IDM_FORMAT_DOS_865",
    "IDM_FORMAT_DOS_866",
    "IDM_FORMAT_DOS_869",
    "IDM_FORMAT_EUC_KR",
    "IDM_FORMAT_GB2312",
    "IDM_FORMAT_ISO_8859_1",
    "IDM_FORMAT_ISO_8859_13",
    "IDM_FORMAT_ISO_8859_14",
    "IDM_FORMAT_ISO_8859_15",
    "IDM_FORMAT_ISO_8859_2",
    "IDM_FORMAT_ISO_8859_3",
    "IDM_FORMAT_ISO_8859_4",
    "IDM_FORMAT_ISO_8859_5",
    "IDM_FORMAT_ISO_8859_6",
    "IDM_FORMAT_ISO_8859_7",
    "IDM_FORMAT_ISO_8859_8",
    "IDM_FORMAT_ISO_8859_9",
    "IDM_FORMAT_KOI8R_CYRILLIC",
    "IDM_FORMAT_KOI8U_CYRILLIC",
    "IDM_FORMAT_KOREAN_WIN",
    "IDM_FORMAT_MAC_CYRILLIC",
    "IDM_FORMAT_SHIFT_JIS",
    "IDM_FORMAT_TIS_620",
    "IDM_FORMAT_TODOS",
    "IDM_FORMAT_TOMAC",
    "IDM_FORMAT_TOUNIX",
    "IDM_FORMAT_UTF_16BE",
    "IDM_FORMAT_UTF_16LE",
    "IDM_FORMAT_UTF_8",
    "IDM_FORMAT_WIN_1250",
    "IDM_FORMAT_WIN_1251",
    "IDM_FORMAT_WIN_1252",
    "IDM_FORMAT_WIN_1253",
    "IDM_FORMAT_WIN_1254",
    "IDM_FORMAT_WIN_1255",
    "IDM_FORMAT_WIN_1256",
    "IDM_FORMAT_WIN_1257",
    "IDM_FORMAT_WIN_1258",
    "IDM_LANG_BASH",
    "IDM_LANG_C",
    "IDM_LANG_CPP",
    "IDM_LANG_CSS",
    "IDM_LANG_DIFF",
    "IDM_LANG_GOLANG",
    "IDM_LANG_JS",
    "IDM_LANG_JSON",
    "IDM_LANG_PYTHON",
    "IDM_LANG_RUST",
    "IDM_LANG_TEXT",
    "IDM_LANG_TYPESCRIPT",
    "IDM_LANG_YAML",
    "IDM_MACRO_STARTRECORDINGMACRO",
    "IDM_MACRO_STOPRECORDINGMACRO",
    "IDM_SEARCH_CLEAR_BOOKMARKS",
    "IDM_SEARCH_COPYMARKEDLINES",
    "IDM_SEARCH_CUTMARKEDLINES",
    "IDM_SEARCH_DELETEMARKEDLINES",
    "IDM_SEARCH_DELETEUNMARKEDLINES",
    "IDM_SEARCH_FIND",
    "IDM_SEARCH_FINDNEXT",
    "IDM_SEARCH_FINDPREV",
    "IDM_SEARCH_GOTOLINE",
    "IDM_SEARCH_GOTOMATCHINGBRACE",
    "IDM_SEARCH_INVERSEMARKS",
    "IDM_SEARCH_NEXT_BOOKMARK",
    "IDM_SEARCH_PASTEMARKEDLINES",
    "IDM_SEARCH_PREV_BOOKMARK",
    "IDM_SEARCH_REPLACE",
    "IDM_SEARCH_SELECTMATCHINGBRACES",
    "IDM_SEARCH_SETANDFINDNEXT",
    "IDM_SEARCH_SETANDFINDPREV",
    "IDM_SEARCH_TOGGLE_BOOKMARK",
    "IDM_SEARCH_VOLATILE_FINDNEXT",
    "IDM_SEARCH_VOLATILE_FINDPREV",
    "IDM_TOOL_MD5_GENERATE",
    "IDM_TOOL_MD5_GENERATEFROMFILE",
    "IDM_TOOL_MD5_GENERATEINTOCLIPBOARD",
    "IDM_TOOL_SHA1_GENERATE",
    "IDM_TOOL_SHA1_GENERATEFROMFILE",
    "IDM_TOOL_SHA1_GENERATEINTOCLIPBOARD",
    "IDM_TOOL_SHA256_GENERATE",
    "IDM_TOOL_SHA256_GENERATEFROMFILE",
    "IDM_TOOL_SHA256_GENERATEINTOCLIPBOARD",
    "IDM_TOOL_SHA512_GENERATE",
    "IDM_TOOL_SHA512_GENERATEFROMFILE",
    "IDM_TOOL_SHA512_GENERATEINTOCLIPBOARD",
    "IDM_VIEW_ALL_CHARACTERS",
    "IDM_VIEW_ALWAYSONTOP",
    "IDM_VIEW_CLONE_TO_ANOTHER_VIEW",
    "IDM_VIEW_DISTRACTIONFREE",
    "IDM_VIEW_EOL",
    "IDM_VIEW_FOLDALL",
    "IDM_VIEW_FOLD_1",
    "IDM_VIEW_FOLD_2",
    "IDM_VIEW_FOLD_3",
    "IDM_VIEW_FOLD_4",
    "IDM_VIEW_FOLD_5",
    "IDM_VIEW_FOLD_6",
    "IDM_VIEW_FOLD_7",
    "IDM_VIEW_FOLD_8",
    "IDM_VIEW_FOLD_CURRENT",
    "IDM_VIEW_FULLSCREENTOGGLE",
    "IDM_VIEW_GOTO_ANOTHER_VIEW",
    "IDM_VIEW_GOTO_END",
    "IDM_VIEW_GOTO_START",
    "IDM_VIEW_INDENT_GUIDE",
    "IDM_VIEW_POSTIT",
    "IDM_VIEW_SUMMARY",
    "IDM_VIEW_SWITCHTO_OTHER_VIEW",
    "IDM_VIEW_TAB1",
    "IDM_VIEW_TAB2",
    "IDM_VIEW_TAB3",
    "IDM_VIEW_TAB4",
    "IDM_VIEW_TAB5",
    "IDM_VIEW_TAB6",
    "IDM_VIEW_TAB7",
    "IDM_VIEW_TAB8",
    "IDM_VIEW_TAB9",
    "IDM_VIEW_TAB_END",
    "IDM_VIEW_TAB_MOVEBACKWARD",
    "IDM_VIEW_TAB_MOVEFORWARD",
    "IDM_VIEW_TAB_NEXT",
    "IDM_VIEW_TAB_PREV",
    "IDM_VIEW_TAB_SPACE",
    "IDM_VIEW_TAB_START",
    "IDM_VIEW_UNFOLDALL",
    "IDM_VIEW_UNFOLD_1",
    "IDM_VIEW_UNFOLD_2",
    "IDM_VIEW_UNFOLD_3",
    "IDM_VIEW_UNFOLD_4",
    "IDM_VIEW_UNFOLD_5",
    "IDM_VIEW_UNFOLD_6",
    "IDM_VIEW_UNFOLD_7",
    "IDM_VIEW_UNFOLD_8",
    "IDM_VIEW_UNFOLD_CURRENT",
    "IDM_VIEW_WRAP",
    "IDM_VIEW_ZOOMIN",
    "IDM_VIEW_ZOOMOUT",
    "IDM_VIEW_ZOOMRESTORE",
    "IDM_WINDOW_MRU_FIRST",
    "IDM_WINDOW_SORT_FD_ASC",
    "IDM_WINDOW_SORT_FD_DSC",
    "IDM_WINDOW_SORT_FN_ASC",
    "IDM_WINDOW_SORT_FN_DSC",
    "IDM_WINDOW_SORT_FP_ASC",
    "IDM_WINDOW_SORT_FP_DSC",
    "IDM_WINDOW_SORT_FS_ASC",
    "IDM_WINDOW_SORT_FS_DSC",
    "IDM_WINDOW_SORT_FT_ASC",
    "IDM_WINDOW_SORT_FT_DSC",
];

/// Runs a menu command through the funnel (CMD-FUNNEL-1), as its menu item would, in the front
/// window. A command the menu shows disabled, or not in [`RUN_ALLOWED`], is refused.
fn run(command: &str, cx: &mut App) -> Reply {
    let Some(id) = lookup(command) else {
        return Reply::refused(format!("{command} is not a Notepad++ menu command"));
    };
    if crate::menus::coverage(id) == crate::menus::Coverage::Missing {
        return Reply::refused(format!("Tessera does not perform {}", id.name));
    }
    if !RUN_ALLOWED.contains(&id.name) {
        return Reply::refused(format!(
            "tessera-cli run performs only editor commands; {} would leave the editor (another \
             program, a URL or recorded commands)",
            id.name
        ));
    }
    let Some(window) = front_window(cx) else {
        return Reply::refused("Tessera has no window");
    };
    in_window(window.into(), cx, |multi, window, cx| {
        multi.workspace().update(cx, |workspace, cx| {
            crate::menus::run(workspace, id, window, cx)
        });
        Reply::default()
    })
}

/// Puts the caret at a 1-based line and column, as Notepad++'s `-n`/`-c` do
/// (`Notepad_plus.cpp:7162–7187`): past the last line goes to the last line, and the column
/// counts a tab to the next tab stop (`SCI_FINDCOLUMN`), stopping at the end of the line.
fn place_caret(
    editor: &mut Editor,
    line: u32,
    column: Option<u32>,
    window: &mut gpui::Window,
    cx: &mut gpui::Context<Editor>,
) {
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let row = line.saturating_sub(1).min(snapshot.max_point().row);
    let end = snapshot.clip_point(Point::new(row, u32::MAX), text::Bias::Left);
    let text: String = snapshot.text_for_range(Point::new(row, 0)..end).collect();
    let byte = find_column(&text, column.unwrap_or(1).saturating_sub(1) as usize);
    let point = Point::new(row, byte as u32);
    editor.change_selections(Default::default(), window, cx, |selections| {
        selections.select_ranges([point..point])
    });
}

/// `SCI_FINDCOLUMN`: the byte offset in `line` of display column `column`, tabs to `TAB` stops.
fn find_column(line: &str, column: usize) -> usize {
    let mut at = 0;
    for (offset, c) in line.char_indices() {
        let next = if c == '\t' {
            (at / TAB + 1) * TAB
        } else {
            at + 1
        };
        if next > column {
            return offset;
        }
        at = next;
    }
    line.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    async fn request(request: Request, cx: &mut TestAppContext) -> gpui::Task<Reply> {
        let app_state = cx.update(|cx| {
            let window = front_window(cx).expect("a window");
            window
                .read(cx)
                .expect("window")
                .workspace()
                .read(cx)
                .app_state()
                .clone()
        });
        cx.spawn(async move |mut cx| handle(request, app_state, &mut cx).await)
    }

    async fn reply(r: Request, cx: &mut TestAppContext) -> Reply {
        let task = request(r, cx).await;
        for _ in 0..400 {
            cx.run_until_parked();
            if task.is_ready() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        task.await
    }

    fn open_request(paths: Vec<PathBuf>) -> Request {
        Request::Open {
            paths,
            line: None,
            column: None,
            language: None,
            read_only: false,
            new_window: false,
            wait: false,
        }
    }

    fn caret(window: WindowHandle<MultiWorkspace>, cx: &mut TestAppContext) -> (PathBuf, Point) {
        window
            .update(cx, |multi, _, cx| {
                let editor = multi
                    .workspace()
                    .read(cx)
                    .active_item_as::<Editor>(cx)
                    .expect("an editor");
                editor.update(cx, |editor, cx| {
                    let buffer = editor.buffer().read(cx).as_singleton().expect("a buffer");
                    let snapshot = editor.display_snapshot(cx);
                    let head = editor.selections.newest::<Point>(&snapshot).head();
                    (abs_path(&buffer, cx).expect("a path"), head)
                })
            })
            .expect("window")
    }

    #[test]
    fn find_column_counts_a_tab_to_its_stop() {
        assert_eq!(find_column("\tx", 0), 0);
        assert_eq!(find_column("\tx", 3), 0, "inside the tab stays on it");
        assert_eq!(find_column("\tx", 4), 1);
        assert_eq!(find_column("ab", 9), 2, "past the end goes to the end");
        assert_eq!(find_column("é\tz", 4), 3, "é is one column of two bytes");
    }

    /// `tessera b.txt -n3 -c5 -ro` opens b.txt as a tab of the front window, read-only, with the
    /// caret on line 3 at display column 5 (after the tab), as Notepad++'s flags do.
    #[gpui::test]
    async fn open_places_the_caret_and_opens_read_only(cx: &mut TestAppContext) {
        let (folder, _path, window, _buffer) =
            crate::tests::one_document("a.txt", b"first\n", cx).await;
        let second = folder.path().canonicalize().expect("folder").join("b.txt");
        std::fs::write(&second, b"one\ntwo\n\tx\n").expect("write");
        let Request::Open { paths, .. } = open_request(vec![second.clone()]) else {
            unreachable!()
        };
        let r = reply(
            Request::Open {
                paths,
                line: Some(3),
                column: Some(5),
                language: None,
                read_only: true,
                new_window: false,
                wait: false,
            },
            cx,
        )
        .await;
        assert_eq!(r.error, None);
        assert_eq!(caret(window, cx), (second.clone(), Point::new(2, 1)));
        let read_only = window
            .read_with(cx, |multi, cx| {
                let editor = multi.workspace().read(cx).active_item_as::<Editor>(cx);
                let buffer = editor
                    .expect("editor")
                    .read(cx)
                    .buffer()
                    .read(cx)
                    .as_singleton();
                buffer.expect("buffer").read(cx).capability()
            })
            .expect("window");
        assert_eq!(read_only, Capability::Read);
        let list = reply(Request::List, cx).await;
        let names: Vec<&str> = list.documents.iter().map(|d| d.name.as_str()).collect();
        assert!(
            names.contains(&second.to_str().expect("utf-8")),
            "{names:?}"
        );

        let r = reply(
            Request::Goto {
                line: 1,
                column: Some(3),
            },
            cx,
        )
        .await;
        assert_eq!(r.error, None);
        assert_eq!(caret(window, cx).1, Point::new(0, 2));
    }

    /// `text` gives the buffer as Notepad++ would hold it (its own breaks), not the file on disk,
    /// and refuses a file that is not open; `list` marks an unsaved document.
    #[gpui::test]
    async fn text_reads_the_open_buffer_never_the_disk(cx: &mut TestAppContext) {
        let (folder, path, _window, buffer) =
            crate::tests::one_document("crlf.txt", b"a\r\nb\r\n", cx).await;
        buffer.update(cx, |buffer, cx| buffer.edit([(0..1, "Z")], None, cx));
        std::fs::write(folder.path().join("other.txt"), b"secret").expect("write");
        let r = reply(Request::Text { path: path.clone() }, cx).await;
        assert_eq!(r.text.as_deref(), Some("Z\r\nb\r\n"));
        let r = reply(
            Request::Text {
                path: folder
                    .path()
                    .canonicalize()
                    .expect("folder")
                    .join("other.txt"),
            },
            cx,
        )
        .await;
        assert!(
            r.text.is_none() && r.error.is_some(),
            "a file not open is refused"
        );
        let list = reply(Request::List, cx).await;
        assert!(
            list.documents
                .iter()
                .any(|d| d.dirty && Path::new(&d.name) == path)
        );
    }

    /// `wait` replies only once the document it opened is closed (`EDITOR="tessera wait"`).
    #[gpui::test]
    async fn wait_returns_after_the_tab_closes(cx: &mut TestAppContext) {
        let (folder, _path, window, _buffer) =
            crate::tests::one_document("a.txt", b"a\n", cx).await;
        let message = folder
            .path()
            .canonicalize()
            .expect("folder")
            .join("COMMIT_EDITMSG");
        std::fs::write(&message, b"msg\n").expect("write");
        let Request::Open { paths, .. } = open_request(vec![message.clone()]) else {
            unreachable!()
        };
        let task = request(
            Request::Open {
                paths,
                line: None,
                column: None,
                language: None,
                read_only: false,
                new_window: false,
                wait: true,
            },
            cx,
        )
        .await;
        for _ in 0..50 {
            cx.run_until_parked();
            cx.executor().advance_clock(WAIT_POLL);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(caret(window, cx).0, message, "the file opened");
        assert!(!task.is_ready(), "wait holds while the tab is open");
        window
            .update(cx, |multi, window, cx| {
                multi.workspace().update(cx, |workspace, cx| {
                    workspace.active_pane().update(cx, |pane, cx| {
                        pane.close_active_item(&Default::default(), window, cx)
                            .detach()
                    })
                })
            })
            .expect("window");
        for _ in 0..50 {
            cx.run_until_parked();
            cx.executor().advance_clock(WAIT_POLL);
            if task.is_ready() {
                break;
            }
        }
        assert!(task.is_ready(), "wait returns once the tab closes");
        assert_eq!(task.await.error, None);
    }

    /// `run` performs a menu command through the funnel and refuses one Tessera shows disabled or
    /// that is no Notepad++ command.
    #[gpui::test]
    async fn run_performs_menu_commands_and_refuses_the_rest(cx: &mut TestAppContext) {
        let (_folder, _path, _window, buffer) =
            crate::tests::one_document("a.txt", b"a\n", cx).await;
        let r = reply(
            Request::Run {
                command: "IDM_EDIT_SETREADONLYFORALLDOCS".into(),
            },
            cx,
        )
        .await;
        assert_eq!(r.error, None);
        cx.run_until_parked();
        assert_eq!(
            buffer.read_with(cx, |b, _| b.capability()),
            Capability::Read
        );
        let r = reply(
            Request::Run {
                command: "rm -rf".into(),
            },
            cx,
        )
        .await;
        assert!(r.error.is_some());
        let missing = npp_core::menu::commands()
            .into_iter()
            .map(|(_, _, id)| id)
            .find(|id| crate::menus::coverage(*id) == crate::menus::Coverage::Missing)
            .expect("a command Tessera shows disabled");
        let r = reply(
            Request::Run {
                command: missing.value.to_string(),
            },
            cx,
        )
        .await;
        assert!(r.error.is_some(), "{} is refused", missing.name);
    }

    /// `run` never leaves the editor: Search on Internet, which would send the word at the caret
    /// to Google in a browser, is refused by name and opens nothing (ADR 0021).
    #[gpui::test]
    async fn run_refuses_a_command_that_leaves_the_editor(cx: &mut TestAppContext) {
        let (_folder, _path, _window, _buffer) =
            crate::tests::one_document("a.txt", b"secret\n", cx).await;
        let r = reply(
            Request::Run {
                command: "IDM_EDIT_SEARCHONINTERNET".into(),
            },
            cx,
        )
        .await;
        cx.run_until_parked();
        assert_eq!(cx.opened_url(), None);
        let error = r.error.expect("refused");
        assert!(error.contains("IDM_EDIT_SEARCHONINTERNET"), "{error}");
    }

    /// Performed commands `run` refuses: each opens a URL, another program (browser, Finder,
    /// Terminal, the default viewer, a printer) or replays recorded commands.
    const LEAVES_THE_EDITOR: &[&str] = &[
        "IDM_EDIT_OPENSELECTEDFILEFOLDERINEXPLORER",
        "IDM_EDIT_SEARCHONINTERNET",
        "IDM_FILE_OPEN_CMD",
        "IDM_FILE_OPEN_DEFAULT_VIEWER",
        "IDM_FILE_OPEN_FOLDER",
        "IDM_FILE_OPEN_POWERSHELL",
        "IDM_FILE_PRINT",
        "IDM_FILE_PRINTNOW",
        "IDM_FORUM",
        "IDM_HOMESWEETHOME",
        "IDM_LANG_UDLCOLLECTION_PROJECT_SITE",
        "IDM_MACRO_PLAYBACKRECORDEDMACRO",
        "IDM_ONLINEDOCUMENT",
        "IDM_PROJECTPAGE",
        "IDM_VIEW_IN_CHROME",
        "IDM_VIEW_IN_EDGE",
        "IDM_VIEW_IN_FIREFOX",
    ];

    /// The allowlist names only commands Tessera performs, and none that leaves the editor.
    #[test]
    fn run_allowlist_is_performed_commands_that_stay_in_the_editor() {
        for name in RUN_ALLOWED.iter().chain(LEAVES_THE_EDITOR) {
            let id = lookup(name).unwrap_or_else(|| panic!("{name} is a menu command"));
            assert_ne!(
                crate::menus::coverage(id),
                crate::menus::Coverage::Missing,
                "{name}"
            );
        }
        for name in LEAVES_THE_EDITOR {
            assert!(!RUN_ALLOWED.contains(name), "{name}");
        }
    }
}
