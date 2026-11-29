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
use language::{Buffer, Point};
use tessera_cli::{Document, Incoming, Reply, Request};

use crate::commands::launch_flags::{self, StartupOpen};
use workspace::{AppState, MultiWorkspace, NewFile, OpenOptions, OpenVisible};

/// How often `wait` looks whether its documents are still open.
const WAIT_POLL: Duration = Duration::from_millis(200);
/// How often a request checks for the result of the first launch.
const LAUNCH_POLL: Duration = Duration::from_millis(50);
/// Notepad++'s default tab size, which `SCI_FINDCOLUMN` counts a tab to.
pub(crate) const TAB: usize = 4;

/// Listens on the user's socket. Another running Tessera keeps it, and this app then serves no CLI.
pub fn start(
    listener: std::os::unix::net::UnixListener,
    app_state: Arc<AppState>,
    cx: &mut App,
) -> std::io::Result<()> {
    let (incoming_tx, mut incoming_rx) = futures::channel::mpsc::unbounded::<Incoming>();
    std::thread::Builder::new()
        .name("tessera-cli".into())
        .spawn(move || {
            tessera_cli::serve(listener, |incoming| {
                if incoming_tx.unbounded_send(incoming).is_err() {
                    log::debug!("a tessera-cli request after the app stopped listening");
                }
            })
        })?;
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
    Ok(())
}

/// Performs one request.
pub(crate) async fn handle(request: Request, app_state: Arc<AppState>, cx: &mut AsyncApp) -> Reply {
    let (startup_id, wait) = match &request {
        Request::Open { params, wait, .. } => (params.startup_id.as_deref(), *wait),
        _ => (None, false),
    };
    loop {
        match cx.update(|cx| launch_flags::opened(startup_id, cx)) {
            StartupOpen::Waiting => cx.background_executor().timer(LAUNCH_POLL).await,
            StartupOpen::Ordinary => break,
            StartupOpen::Original(Err(error)) => return Reply::refused(error),
            StartupOpen::Original(Ok(names)) => {
                if wait {
                    until_closed(&names, cx).await;
                }
                return Reply::default();
            }
        }
    }
    match request {
        Request::List => cx.update(|cx| Reply {
            documents: open_documents(cx)
                .into_iter()
                .map(|(name, buffer)| Document {
                    name,
                    dirty: buffer.read(cx).has_unsaved_edits(),
                })
                .collect(),
            ..Reply::default()
        }),
        Request::Text { path } => {
            // Stat'ed off the UI thread, where a slow or network volume would stall it.
            let probe = path.clone();
            let on_disk = cx
                .background_executor()
                .spawn(async move { probe.exists() })
                .await;
            cx.update(|cx| {
                let documents = open_documents(cx);
                // The CLI makes the argument a full path; one that is no file on disk may be an
                // untitled tab's name ("new 2"), which has no path. A real file always wins.
                let untitled = (!on_disk)
                    .then(|| path.file_name())
                    .flatten()
                    .map(|name| name.to_string_lossy().into_owned());
                let found = documents
                    .iter()
                    .find(|(name, _)| Path::new(name) == path)
                    .or_else(|| {
                        let untitled = untitled?;
                        documents.iter().find(|(name, buffer)| {
                            *name == untitled && buffer.read(cx).file().is_none()
                        })
                    })
                    .cloned();
                match found {
                    Some((_, buffer)) => Reply {
                        text: Some(crate::commands::document_view(&buffer, cx).2),
                        ..Reply::default()
                    },
                    None => Reply::refused(format!("{} is not open in Tessera", path.display())),
                }
            })
        }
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
        Request::Untitled { bytes } => match untitled(bytes, app_state, cx).await {
            Ok(()) => Reply::default(),
            Err(error) => Reply::refused(format!("{error:#}")),
        },
        Request::Results {
            title,
            pattern,
            cwd,
            bytes,
        } => {
            let parsed = cx
                .background_executor()
                .spawn(async move {
                    let text = String::from_utf8_lossy(&bytes).into_owned();
                    npp_core::inspect::parse_diagnostics(&text, pattern.as_deref())
                })
                .await;
            match parsed {
                Err(error) => Reply::refused(error.to_string()),
                Ok(hits) => cx.update(|cx| {
                    let Some((win, ws)) = crate::tessera_tools::active_workspace(cx) else {
                        return Reply::refused("Tessera has no window");
                    };
                    let label = title.unwrap_or_else(|| "CLI Results".into());
                    let _ = win.update(cx, |_, window, cx| {
                        crate::results::show_diagnostics(
                            &ws,
                            &label,
                            &hits,
                            cwd.as_deref(),
                            window,
                            cx,
                        );
                    });
                    Reply::default()
                }),
            }
        }
        Request::Find {
            query,
            paths,
            mode,
            match_case,
            whole_word,
        } => {
            let find_args = tessera_cli::FindArgs {
                query: query.clone(),
                paths,
                mode,
                match_case,
                whole_word,
                gui: false,
            };
            let collected = cx
                .background_executor()
                .spawn(async move { tessera_cli::collect_local_find_hits(&find_args) })
                .await;
            match collected {
                Err(error) => Reply::refused(error),
                Ok(hits) => cx.update(|cx| {
                    let Some((win, ws)) = crate::tessera_tools::active_workspace(cx) else {
                        return Reply::refused("Tessera has no window");
                    };
                    let _ = win.update(cx, |_, window, cx| {
                        crate::results::show_diagnostics(&ws, &query, &hits, None, window, cx);
                    });
                    Reply::default()
                }),
            }
        }
        Request::Diff { left, right } => {
            let diff_body = cx
                .background_executor()
                .spawn({
                    let left = left.clone();
                    let right = right.clone();
                    async move { crate::tessera_tools::compute_file_diff(&left, &right) }
                })
                .await;
            match diff_body {
                Err(error) => Reply::refused(error),
                Ok(body) => {
                    let opened = open(
                        vec![left.clone(), right.clone()],
                        false,
                        false,
                        app_state,
                        cx,
                    )
                    .await;
                    if let Err(error) = opened {
                        return Reply::refused(format!("{error:#}"));
                    }
                    cx.update(|cx| {
                        let Some((win, ws)) = crate::tessera_tools::active_workspace(cx) else {
                            return Reply::refused("Tessera has no window");
                        };
                        let _ = win.update(cx, |_, window, cx| {
                            ws.update(cx, |workspace, cx| {
                                crate::tessera_tools::open_untitled_with_text(
                                    workspace,
                                    body,
                                    Some(npp_core::formats::langs::LangType::Diff),
                                    true,
                                    window,
                                    cx,
                                );
                            });
                        });
                        Reply::default()
                    })
                }
            }
        }
        Request::Open {
            paths,
            line,
            column,
            language,
            read_only,
            new_window,
            wait,
            no_session,
            params,
        } => {
            // `COPYDATA_PARAMS` (`NppBigSwitch.cpp:941`), sent only with files or a plugin
            // message (`winmain.cpp:902-919`): the running app takes this launch's `-nosession`,
            // and every running plugin gets the message (`:930-937`).
            // VIEW-INST-2: under "Always in multi-instance mode" every launch is an instance of
            // its own, a new window, and hands the running one nothing (`winmain.cpp:841-849`).
            let always = cx.update(|cx| crate::commands::launch_is_new_instance(cx));
            let new_window = new_window || always;
            if (!paths.is_empty() || params.plugin_message.is_some()) && !always {
                cx.update(|cx| crate::lifecycle::set_no_session(no_session, cx));
            }
            if let Some(message) = &params.plugin_message {
                cx.update(|cx| crate::plugins::command_line_message(message, cx));
                // A message alone opens nothing (`loadCommandlineParams` of no file).
                if paths.is_empty() {
                    return Reply::default();
                }
            }
            // `loadCommandlineParams` (`Notepad_plus.cpp:7107-7140`): with
            // `-openFoldersAsWorkspace` a running app opens nothing, as the names it returns are
            // dropped there (`NppBigSwitch.cpp:962`; only a starting app launches the panel,
            // `Notepad_plus_Window.cpp:330-336`); the one `-openSession` file loads as a session.
            if params.folders_as_workspace {
                return Reply::default();
            }
            if params.session && paths.len() == 1 && always {
                let (path, app_state) = (paths[0].clone(), app_state.clone());
                cx.update(|cx| {
                    crate::commands::file::load_session_in_new_window(path, app_state, cx)
                });
                return Reply::default();
            }
            if params.session && paths.len() == 1 {
                let Some(front) = cx.update(|cx| front_window(cx)) else {
                    return Reply::refused("Tessera has no window");
                };
                let path = paths[0].clone();
                in_window(front.into(), cx, |multi, window, cx| {
                    multi.workspace().update(cx, |_, cx| {
                        crate::command_line::load_session(path, window, cx)
                    })
                });
                return Reply::default();
            }
            let named = paths.clone();
            let opened = open(paths, new_window, params.recursive, app_state, cx).await;
            let (window, editors, errors) = match opened {
                Ok(opened) => opened,
                Err(error) => return Reply::refused(format!("{error:#}")),
            };
            // After the open, which may have created a file VIEW-OPEN-1.2 asked about.
            let matched = crate::command_line::with_real_paths(named, cx).await;
            let each = crate::command_line::Each {
                read_only,
                udl: params.udl,
                lang: language,
                line,
                column,
                position: params.position,
                monitor: params.monitor,
            };
            in_window(window, cx, |multi, window, cx| {
                multi.workspace().update(cx, |workspace, cx| {
                    each.apply(&matched, Some(&editors), workspace, window, cx)
                });
                Reply::default()
            });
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
                until_closed(&names, cx).await;
            }
            Reply::default()
        }
    }
}

/// Resolves once no document of `names` is open.
async fn until_closed(names: &[PathBuf], cx: &mut AsyncApp) {
    loop {
        let still_open = cx.update(|cx| {
            open_documents(cx)
                .iter()
                .any(|(name, _)| names.iter().any(|path| Path::new(name) == path))
        });
        if !still_open {
            return;
        }
        cx.background_executor().timer(WAIT_POLL).await;
    }
}

/// `tessera -` (MAC-CLI-1, fixture MAC-06): standard input becomes a new untitled document of
/// the front window, or of a new one, decoded as a file's bytes are (`doc::load` with the
/// documents' load options, ENC-LOAD-3) and unsaved, as a snapshot's draft is put back. Bytes no
/// file could load as text are refused before any document opens.
pub(crate) async fn untitled(
    bytes: Vec<u8>,
    app_state: Arc<AppState>,
    cx: &mut AsyncApp,
) -> anyhow::Result<()> {
    let loaded = cx.update(|cx| {
        let options = crate::documents::global(cx).map_or_else(
            || crate::documents::load_options(npp_core::doc::Encoding::Undecided),
            |documents| documents.load_options(npp_core::doc::Encoding::Undecided),
        );
        npp_core::doc::load(&bytes, &options)
    });
    let loaded = loaded
        .map_err(|error| anyhow::anyhow!("standard input cannot be opened as text: {error}"))?;
    let creating = match cx.update(|cx| front_window(cx)) {
        Some(window) => window.update(cx, |multi, window, cx| {
            window.activate_window();
            multi.workspace().update(cx, |workspace, cx| {
                Editor::new_in_workspace(workspace, window, cx)
            })
        })?,
        None => {
            let (creating_tx, creating_rx) = futures::channel::oneshot::channel();
            cx.update(|cx| {
                workspace::open_new(
                    OpenOptions::default(),
                    app_state,
                    cx,
                    move |w, window, cx| {
                        creating_tx
                            .send(Editor::new_in_workspace(w, window, cx))
                            .ok();
                    },
                )
            })
            .await?;
            creating_rx.await?
        }
    };
    let editor = creating.await?;
    if bytes.is_empty() {
        return Ok(());
    }
    cx.update(|cx| {
        let buffer = editor.read(cx).buffer().read(cx).as_singleton();
        let (Some(buffer), Some(documents)) = (buffer, crate::documents::global(cx)) else {
            anyhow::bail!("the new document has no buffer");
        };
        documents.restore_draft(&buffer, loaded.text, loaded.format, cx);
        Ok(())
    })
}

type Opened = (AnyWindowHandle, Vec<Entity<Editor>>, Vec<String>);

/// Opens `paths` as tabs of the front window, or of a new one (`-multiInst`, or no window), as
/// File > Open does: files as invisible worktrees. No paths opens one new document.
async fn open(
    paths: Vec<PathBuf>,
    new_window: bool,
    recursive: bool,
    app_state: Arc<AppState>,
    cx: &mut AsyncApp,
) -> anyhow::Result<Opened> {
    let fs = app_state.fs.clone();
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
    // CLI-APP-1: a folder or wildcard opens its files; then VIEW-OPEN-1.2 asks, in this window,
    // about a path that names no file.
    let paths = crate::command_line::files_to_open(paths, recursive, fs, window, cx).await;
    if paths.is_empty() {
        // A window made for these files keeps a document, as one made for none does.
        if front.is_none() {
            in_window(window, cx, |multi, window, cx| {
                multi.workspace().update(cx, |workspace, cx| {
                    Editor::new_file(workspace, &NewFile, window, cx)
                })
            });
        }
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

/// Runs a menu command through the funnel (CMD-FUNNEL-1), as its menu item would, in the front
/// window. It performs only editor commands (ADR 0021): one the menu shows disabled, or that the
/// lists next to its handler do not mark as acting only on the editor (`menus::reach`), is refused
/// by name, so a command Tessera learns later stays refused until it is classified.
fn run(command: &str, cx: &mut App) -> Reply {
    let Some(id) = lookup(command) else {
        return Reply::refused(format!("{command} is not a Notepad++ menu command"));
    };
    if crate::menus::coverage(id) == crate::menus::Coverage::Missing {
        return Reply::refused(format!("Tessera does not perform {}", id.name));
    }
    if crate::menus::reach(id) != Some(crate::menus::Reach::Editor) {
        return Reply::refused(format!(
            "tessera-cli run performs only editor commands; {} would reach past the editor (the \
             disk, the clipboard, another program, a URL or recorded commands)",
            id.name
        ));
    }
    let Some(window) = front_window(cx) else {
        return Reply::refused("Tessera has no window");
    };
    // The command acts on the front window's active document, as the menu does in a key window.
    // With no window key (a locked screen, the app in the background) nothing in it may be
    // focused, and macOS draws no frame, so the last one may predate that document: a Zed action
    // would reach only the window's root, where New opens a window of its own.
    let focused = in_window(window.into(), cx, |multi, window, cx| {
        let item = multi.workspace().read(cx).active_item(cx)?;
        window.focus(&item.item_focus_handle(cx), cx);
        Some(())
    });
    if focused.is_none() {
        return Reply::refused("the front window has no active document");
    }
    let drawn = gpui::AppContext::update_window(cx, window.into(), |_, window, cx| {
        window.draw(cx).clear(cx)
    });
    if let Err(error) = drawn {
        return Reply::refused(format!("{error:#}"));
    }
    in_window(window.into(), cx, |multi, window, cx| {
        if let Some((action, _)) = crate::menus::zed_action(id.name)
            && !window.is_action_available(action.as_ref(), cx)
        {
            return Reply::refused(format!(
                "{} did nothing: the front window's active document does not take it",
                id.name
            ));
        }
        multi.workspace().update(cx, |workspace, cx| {
            crate::menus::run(workspace, id, window, cx)
        });
        Reply::default()
    })
}

/// Puts the caret at a 1-based line and column, as Notepad++'s `-n`/`-c` do
/// (`Notepad_plus.cpp:7162–7187`): past the last line goes to the last line, and the column
/// counts a tab to the next tab stop (`SCI_FINDCOLUMN`), stopping at the end of the line.
pub(crate) fn place_caret(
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
    use language::Capability;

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
            no_session: false,
            params: Default::default(),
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

    /// A later launch's `-p` (`COPYDATA_PARAMS`, `NppBigSwitch.cpp:941`; `Notepad_plus.cpp:
    /// 7158-7169`): the byte offset counts the file's CR LF breaks as Notepad++ holds them, lands
    /// after a pair it falls inside, and wins over `-n`.
    #[gpui::test]
    async fn a_later_launch_position_counts_the_files_own_breaks(cx: &mut TestAppContext) {
        let (folder, _path, window, _buffer) =
            crate::tests::one_document("a.txt", b"first\n", cx).await;
        let second = folder.path().canonicalize().expect("folder").join("b.txt");
        std::fs::write(&second, b"one\r\ntwo\r\n").expect("write");
        for (position, expected) in [(5, Point::new(1, 0)), (4, Point::new(1, 0))] {
            let r = reply(
                Request::Open {
                    paths: vec![second.clone()],
                    line: Some(1),
                    column: None,
                    language: None,
                    read_only: false,
                    new_window: false,
                    wait: false,
                    no_session: false,
                    params: tessera_cli::Params {
                        position: Some(position),
                        ..Default::default()
                    },
                },
                cx,
            )
            .await;
            assert_eq!(r.error, None);
            assert_eq!(
                caret(window, cx),
                (second.clone(), expected),
                "-p{position}"
            );
        }
    }

    /// `loadCommandlineParams` (`Notepad_plus.cpp:7142-7158`): `-l` sets the language of each
    /// file the request names, not only the active one; an unknown name sets none.
    #[gpui::test]
    async fn a_later_launch_language_reaches_each_file(cx: &mut TestAppContext) {
        let (folder, _path, _window, _buffer) =
            crate::tests::one_document("a.txt", b"first\n", cx).await;
        let folder = folder.path().canonicalize().expect("folder");
        let named = [folder.join("b.txt"), folder.join("c.txt")];
        for path in &named {
            std::fs::write(path, b"x = 1\n").expect("write");
        }
        let Request::Open { paths, .. } = open_request(named.to_vec()) else {
            unreachable!()
        };
        let with = |language: &str| Request::Open {
            paths: paths.clone(),
            line: None,
            column: None,
            language: Some(language.into()),
            read_only: false,
            new_window: false,
            wait: false,
            no_session: false,
            params: Default::default(),
        };
        assert_eq!(reply(with("python"), cx).await.error, None);
        let languages = |cx: &mut TestAppContext| {
            cx.update(|cx| {
                open_documents(cx)
                    .into_iter()
                    .map(|(_, buffer)| buffer)
                    .filter(|buffer| abs_path(buffer, cx).is_some_and(|p| named.contains(&p)))
                    .map(|buffer| {
                        crate::highlight::document_language(buffer.entity_id(), cx).map(|l| l.0)
                    })
                    .collect::<Vec<_>>()
            })
        };
        let python = Some(npp_core::formats::langs::LangType::Python);
        assert_eq!(languages(cx), [python, python]);
        assert_eq!(reply(with("nolang"), cx).await.error, None);
        assert_eq!(languages(cx), [python, python], "an unknown name sets none");
    }

    /// A later launch with only `-pluginMessage=` hands the message over and opens nothing
    /// (`winmain.cpp:902-919`; `loadCommandlineParams` of no file).
    #[gpui::test]
    async fn a_plugin_message_alone_opens_nothing(cx: &mut TestAppContext) {
        let (_folder, _path, _window, _buffer) =
            crate::tests::one_document("a.txt", b"first\n", cx).await;
        let before = reply(Request::List, cx).await.documents.len();
        let Request::Open { paths, .. } = open_request(Vec::new()) else {
            unreachable!()
        };
        let r = reply(
            Request::Open {
                paths,
                line: None,
                column: None,
                language: None,
                read_only: false,
                new_window: false,
                wait: false,
                no_session: false,
                params: tessera_cli::Params {
                    plugin_message: Some("A=1".into()),
                    ..Default::default()
                },
            },
            cx,
        )
        .await;
        assert_eq!(r.error, None);
        assert_eq!(reply(Request::List, cx).await.documents.len(), before);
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
                no_session: false,
                params: Default::default(),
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
                no_session: false,
                params: Default::default(),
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
    /// that is no Notepad++ command, a Zed action name included.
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
        // FAW-MENU-1: `run` builds no Zed action by name, so Zed's previews stay out of reach.
        for preview in [
            "project_panel::OpenMarkdownPreview",
            "project_panel::OpenSvgPreview",
            "markdown::OpenPreview",
            "svg::OpenPreview",
        ] {
            let r = reply(
                Request::Run {
                    command: preview.into(),
                },
                cx,
            )
            .await;
            assert!(r.error.is_some(), "{preview} is refused");
        }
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

    #[gpui::test]
    async fn an_open_is_delivered_when_the_socket_belongs_to_another_launch(
        cx: &mut TestAppContext,
    ) {
        let app_state = crate::tests::real_app_state(cx);
        let folder = tempfile::tempdir().expect("folder");
        let root = folder.path().canonicalize().expect("canonical path");
        let first = root.join("first.txt");
        let file = root.join("second.txt");
        std::fs::write(&first, "first invocation\n").expect("write first file");
        std::fs::write(&file, "second invocation\n").expect("write the second invocation's file");
        let mut request = open_request(vec![file.clone()]);
        tessera_cli::mark_startup(&mut request, &mut Default::default());
        let now = std::time::Instant::now();
        cx.update(|cx| {
            crate::commands::launch_flags::init(&Default::default(), now, Some("first".into()), cx);
        });
        let second_state = app_state.clone();
        let task = cx.spawn(async move |mut cx| handle(request, second_state, &mut cx).await);
        let stdin_state = app_state.clone();
        let stdin = cx.spawn(async move |mut cx| {
            handle(
                Request::Untitled {
                    bytes: b"piped text\n".to_vec(),
                },
                stdin_state,
                &mut cx,
            )
            .await
        });
        cx.run_until_parked();
        let initial = first.clone();
        let launched = cx.spawn(async move |mut cx| {
            let (opening, files) = cx.update(|cx| {
                crate::open_in_new_window_with(vec![initial.clone()], false, app_state, cx)
            });
            opening.await.expect("the first window");
            crate::commands::launch_flags::after_launch(
                now,
                now,
                vec![initial],
                files,
                Vec::new(),
                &mut cx,
            )
            .await;
        });
        for _ in 0..400 {
            cx.run_until_parked();
            cx.executor().advance_clock(LAUNCH_POLL);
            if launched.is_ready() && task.is_ready() && stdin.is_ready() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            launched.is_ready() && task.is_ready() && stdin.is_ready(),
            "startup and queued requests completed"
        );
        assert!(task.await.error.is_none());
        assert!(stdin.await.error.is_none());
        assert_eq!(
            cx.update(|cx| cx.windows().len()),
            1,
            "both requests use the first window"
        );
        let names = cx.update(|cx| {
            let docs = open_documents(cx);
            assert_eq!(docs.len(), 3, "one document per request");
            docs.into_iter()
                .map(|(name, _)| PathBuf::from(name))
                .filter(|path| path.is_absolute())
                .collect::<Vec<_>>()
        });
        assert_eq!(names, [first, file]);
    }

    #[gpui::test]
    async fn an_open_reports_a_first_window_failure(cx: &mut TestAppContext) {
        let app_state = crate::tests::real_app_state(cx);
        let now = std::time::Instant::now();
        let mut request = open_request(vec![]);
        let mut launch = tessera_cli::Launch::default();
        tessera_cli::mark_startup(&mut request, &mut launch);
        let startup_id = tessera_cli::take_startup_id(&mut launch.args);
        cx.update(|cx| {
            crate::commands::launch_flags::init(&Default::default(), now, startup_id, cx)
        });
        let (_, files) = futures::channel::oneshot::channel();
        let task = cx.spawn(async move |mut cx| {
            crate::commands::launch_flags::after_launch(now, now, vec![], files, vec![], &mut cx)
                .await;
            handle(request, app_state, &mut cx).await
        });
        cx.run_until_parked();
        assert!(
            task.await.error.is_some(),
            "no first window must be reported as a failure"
        );
    }

    /// Which step of the launch the CLI's request comes at, one per iteration of the test below.
    static REQUEST_STEP: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    const REQUEST_STEPS: [usize; 10] = [0, 1, 2, 3, 5, 8, 13, 21, 34, 55];

    /// `tessera-cli -nosession "-qt=quote and file 9" <file>` with no app running, as the
    /// verifier ran it: the CLI starts the app with that command line and, once the socket
    /// answers, sends its request, which may come at any point of the launch. A first Notepad++
    /// opens its file, then types the quote into a new document after it
    /// (`Notepad_plus_Window.cpp:323-327, 361-416`): one window, the file then "new 1" with the
    /// whole quote, whenever the request comes.
    #[gpui::test(iterations = 10)]
    async fn a_started_app_types_the_quote_after_its_file(cx: &mut TestAppContext) {
        let step = REQUEST_STEPS
            [REQUEST_STEP.fetch_add(1, std::sync::atomic::Ordering::SeqCst) % REQUEST_STEPS.len()];
        let app_state = crate::tests::real_app_state(cx);
        let folder = tempfile::tempdir().expect("folder");
        let file = folder
            .path()
            .canonicalize()
            .expect("canonical")
            .join("started.txt");
        std::fs::write(&file, b"started one\n").expect("seed");
        const QUOTE: &str = "quote and file 9";

        // The CLI: what it starts the app with, and what it sends once the socket answers.
        let given = [
            "-nosession".to_owned(),
            format!("-qt={QUOTE}"),
            file.display().to_string(),
        ];
        let tessera_cli::Parsed::Request(mut request, mut launch) =
            tessera_cli::parse(&given, folder.path()).expect("parses")
        else {
            panic!("an open");
        };
        tessera_cli::mark_startup(&mut request, &mut launch);
        let started = tessera_cli::start_command(
            launch,
            Path::new("/x/tessera-cli"),
            Some("/x/tessera".into()),
        );
        let mut argv: Vec<_> = started
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();

        // The app, as `main` launches it.
        let startup_id = tessera_cli::take_startup_id(&mut argv);
        let line = npp_core::command_line::parse(argv);
        let now = std::time::Instant::now();
        cx.update(|cx| {
            crate::commands::launch_flags::init(&line, now, startup_id, cx);
            crate::command_line::init(&line, cx);
        });
        let paths = crate::launch_paths(&line.files, folder.path());
        let (tabs, named) = (crate::command_line::tabs(&line, &paths), paths);
        let launch_state = app_state.clone();
        let launched = cx.spawn(async move |mut cx| {
            let (opening, files) = cx.update(|cx| {
                crate::open_in_new_window_with(tabs, line.recursive, launch_state, cx)
            });
            opening.await.expect("the first window");
            crate::commands::launch_flags::after_launch(
                now,
                now,
                named,
                files,
                Vec::new(),
                &mut cx,
            )
            .await;
        });
        let mut reply = None;
        for at in 0..400 {
            if at == step {
                let (request, app_state) = (request.clone(), app_state.clone());
                reply =
                    Some(cx.spawn(async move |mut cx| handle(request, app_state, &mut cx).await));
            }
            cx.run_until_parked();
            cx.executor().advance_clock(Duration::from_millis(25));
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(launched.is_ready(), "the launch ended");
        let reply = reply.expect("sent");
        assert!(reply.is_ready(), "answered");
        assert_eq!(reply.await.error, None);

        let windows: Vec<_> = cx.update(|cx| {
            cx.windows()
                .into_iter()
                .filter_map(|w| w.downcast::<MultiWorkspace>())
                .collect()
        });
        assert_eq!(windows.len(), 1, "one window (request at step {step})");
        let tabs = windows[0]
            .read_with(cx, |multi, cx| {
                multi
                    .workspace()
                    .read(cx)
                    .items_of_type::<Editor>(cx)
                    .map(|editor| {
                        let buffer = editor
                            .read(cx)
                            .buffer()
                            .read(cx)
                            .as_singleton()
                            .expect("one");
                        let buffer = buffer.read(cx);
                        (buffer.file().map(|_| ()).is_some(), buffer.text())
                    })
                    .collect::<Vec<_>>()
            })
            .expect("window");
        assert_eq!(
            tabs,
            [
                (true, "started one\n".to_owned()),
                (false, QUOTE.to_owned())
            ],
            "the file, then the quote's document (request at step {step})"
        );
    }

    /// `run` acts on the front window's active document when no Tessera window is key: nothing in
    /// the window is focused and its last frame shows another document, as with a locked screen or
    /// an app in the background, where macOS draws no frame. Select All selects that document,
    /// Undo takes its edit back, and New adds a tab to that window, never a window of its own.
    #[gpui::test]
    async fn run_reaches_the_front_document_of_a_window_that_is_not_key(cx: &mut TestAppContext) {
        let (_folder, _path, window, _buffer) =
            crate::tests::one_document("a.txt", b"one\ntwo\n", cx).await;
        let creating = window
            .update(cx, |multi, window, cx| {
                multi.workspace().update(cx, |workspace, cx| {
                    Editor::new_in_workspace(workspace, window, cx)
                })
            })
            .expect("window");
        let untitled = creating.await.expect("a new document");
        cx.run_until_parked();
        let (file, tabs) = window
            .update(cx, |multi, _, cx| {
                let workspace = multi.workspace().read(cx);
                let file = workspace.items_of_type::<Editor>(cx).next().expect("a.txt");
                (file, workspace.items(cx).count())
            })
            .expect("window");
        assert_ne!(file, untitled);
        // In one turn: another tab made active, focus gone, then the command. GPUI draws a test
        // window only once the turn's effects are done, so the command meets the old frame.
        let unkeyed = |to: &Entity<Editor>, text: &str, command: &str, cx: &mut TestAppContext| {
            cx.update(|cx| {
                window
                    .update(cx, |multi, window, cx| {
                        multi.workspace().update(cx, |workspace, cx| {
                            workspace.activate_item(to, false, false, window, cx);
                        });
                        to.update(cx, |editor, cx| editor.insert(text, window, cx));
                        window.blur(cx);
                    })
                    .expect("window");
                run(command, cx)
            })
        };
        let range = |editor: &Entity<Editor>, cx: &mut TestAppContext| {
            editor.update(cx, |editor, cx| {
                let snapshot = editor.display_snapshot(cx);
                let range = editor.selections.newest::<Point>(&snapshot).range();
                (range.start, range.end)
            })
        };

        let r = unkeyed(&file, "", "IDM_EDIT_SELECTALL", cx);
        cx.run_until_parked();
        assert_eq!(r.error, None);
        assert_eq!(
            range(&file, cx),
            (Point::new(0, 0), Point::new(2, 0)),
            "a.txt all selected"
        );

        let r = unkeyed(&untitled, "typed", "IDM_EDIT_UNDO", cx);
        cx.run_until_parked();
        assert_eq!(r.error, None);
        let text = untitled.update(cx, |editor, cx| editor.text(cx));
        assert_eq!(text, "", "the insert is taken back");

        let windows = cx.update(|cx| cx.windows().len());
        let r = unkeyed(&file, "", "IDM_FILE_NEW", cx);
        cx.run_until_parked();
        assert_eq!(r.error, None);
        assert_eq!(
            cx.update(|cx| cx.windows().len()),
            windows,
            "no window of its own"
        );
        let after = window
            .update(cx, |multi, _, cx| {
                multi.workspace().read(cx).items(cx).count()
            })
            .expect("window");
        assert_eq!(after, tabs + 1, "a tab of the front window");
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

    /// Performed commands `run` must refuse, by what they reach (ADR 0021): the disk (save,
    /// reload, trash, open, a file under the caret, a directory listing), the clipboard (every
    /// cut, copy and paste), a printer, a URL, another program, or recorded commands. Exit writes
    /// the session, the snapshots and config.xml with no one asked (final review, finding 7).
    const MUST_REFUSE: &[&str] = &[
        "IDM_EDIT_AUTOCOMPLETE_PATH",
        "IDM_EDIT_COPY",
        "IDM_EDIT_COPY_ALL_NAMES",
        "IDM_EDIT_COPY_ALL_PATHS",
        "IDM_EDIT_CURRENTDIRTOCLIP",
        "IDM_EDIT_CUT",
        "IDM_EDIT_FILENAMETOCLIP",
        "IDM_EDIT_FULLPATHTOCLIP",
        "IDM_EDIT_OPENSELECTEDFILEFOLDERINEXPLORER",
        "IDM_EDIT_OPENSELECTEDFILETOEDIT",
        "IDM_EDIT_PASTE",
        "IDM_EDIT_PASTE_AS_HTML",
        "IDM_EDIT_PASTE_AS_RTF",
        "IDM_EDIT_SEARCHONINTERNET",
        "IDM_FILE_CONTAININGFOLDERASWORKSPACE",
        "IDM_FILE_DELETE",
        "IDM_FILE_EXIT",
        "IDM_FILE_OPEN",
        "IDM_FILE_OPEN_CMD",
        "IDM_FILE_OPEN_DEFAULT_VIEWER",
        "IDM_FILE_OPEN_FOLDER",
        "IDM_FILE_OPEN_POWERSHELL",
        "IDM_FILE_PRINT",
        "IDM_FILE_PRINTNOW",
        "IDM_FILE_RELOAD",
        "IDM_FILE_SAVE",
        "IDM_FILE_SAVEALL",
        "IDM_FILE_SAVEAS",
        "IDM_FILE_SAVECOPYAS",
        "IDM_FORMAT_UTF_8",
        "IDM_FORUM",
        "IDM_HOMESWEETHOME",
        "IDM_LANG_UDLCOLLECTION_PROJECT_SITE",
        "IDM_MACRO_PLAYBACKRECORDEDMACRO",
        "IDM_ONLINEDOCUMENT",
        "IDM_PROJECTPAGE",
        "IDM_SEARCH_COPYMARKEDLINES",
        "IDM_SETTING_IMPORTPLUGIN",
        "IDM_SEARCH_CUTMARKEDLINES",
        "IDM_SEARCH_PASTEMARKEDLINES",
        "IDM_TOOL_MD5_GENERATEINTOCLIPBOARD",
        "IDM_TOOL_SHA1_GENERATEINTOCLIPBOARD",
        "IDM_TOOL_SHA256_GENERATEINTOCLIPBOARD",
        "IDM_TOOL_SHA512_GENERATEINTOCLIPBOARD",
        "IDM_VIEW_IN_CHROME",
        "IDM_VIEW_IN_EDGE",
        "IDM_VIEW_IN_FIREFOX",
        "IDM_VIEW_IN_IE",
    ];

    /// Every command above is performed and classified as reaching past the editor.
    #[test]
    fn must_refuse_commands_reach_past_the_editor() {
        let id = |name: &str| lookup(name).unwrap_or_else(|| panic!("{name} is a menu command"));
        for name in MUST_REFUSE {
            assert_ne!(
                crate::menus::coverage(id(name)),
                crate::menus::Coverage::Missing,
                "{name}"
            );
            assert_eq!(
                crate::menus::reach(id(name)),
                Some(crate::menus::Reach::Outside),
                "{name}"
            );
        }
    }

    /// Every command Tessera performs is classified, by the lists next to its handler, as acting
    /// only on the editor or reaching past it (ADR 0021): `run`'s allowlist is derived from them.
    #[test]
    fn every_performed_command_is_classified() {
        let unclassified: Vec<_> = npp_core::menu::commands()
            .into_iter()
            .map(|(_, _, id)| id)
            .filter(|id| crate::menus::coverage(*id) != crate::menus::Coverage::Missing)
            .filter(|id| crate::menus::reach(*id).is_none())
            .map(|id| id.name)
            .collect();
        assert!(unclassified.is_empty(), "unclassified: {unclassified:?}");
    }

    /// Final review, finding 7: Quit from the CLI is refused by name, so the session, the
    /// snapshots and config.xml are not written and the app keeps running.
    #[gpui::test]
    async fn run_refuses_quit(cx: &mut TestAppContext) {
        let (_folder, _path, _window, _buffer) =
            crate::tests::one_document("a.txt", b"a\n", cx).await;
        let r = reply(
            Request::Run {
                command: "IDM_FILE_EXIT".into(),
            },
            cx,
        )
        .await;
        cx.run_until_parked();
        let error = r.error.expect("refused");
        assert!(error.contains("IDM_FILE_EXIT"), "{error}");
        assert!(!cx.update(|cx| cx.windows().is_empty()), "still running");
    }

    /// Paste from the CLI is refused by name and leaves the document as it was: the clipboard
    /// never reaches a buffer the CLI can read back.
    #[gpui::test]
    async fn run_refuses_paste(cx: &mut TestAppContext) {
        let (_folder, _path, _window, buffer) =
            crate::tests::one_document("a.txt", b"a\n", cx).await;
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("from the clipboard".into()));
        let r = reply(
            Request::Run {
                command: "IDM_EDIT_PASTE".into(),
            },
            cx,
        )
        .await;
        cx.run_until_parked();
        let error = r.error.expect("refused");
        assert!(error.contains("IDM_EDIT_PASTE"), "{error}");
        assert_eq!(buffer.read_with(cx, |b, _| b.text()), "a\n");
    }

    /// Runs the app until a question is open and returns its text, or None if `task` finished
    /// without one.
    fn question(task: &gpui::Task<Reply>, cx: &mut TestAppContext) -> Option<String> {
        for _ in 0..400 {
            cx.run_until_parked();
            if let Some((message, _)) = cx.pending_prompt() {
                return Some(message);
            }
            if task.is_ready() {
                return None;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        None
    }

    async fn finish(task: gpui::Task<Reply>, cx: &mut TestAppContext) -> Reply {
        for _ in 0..400 {
            cx.run_until_parked();
            if task.is_ready() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(task.is_ready(), "the request finished");
        task.await
    }

    fn open_names(cx: &mut TestAppContext) -> Vec<String> {
        cx.update(|cx| {
            open_documents(cx)
                .into_iter()
                .map(|(name, _)| name)
                .collect()
        })
    }

    fn write_tree(root: &Path, files: &[&str]) {
        for file in files {
            let path = root.join(file);
            std::fs::create_dir_all(path.parent().expect("parent")).expect("folder");
            std::fs::write(&path, b"x\n").expect("write");
        }
    }

    fn opening(paths: Vec<PathBuf>, params: tessera_cli::Params) -> Request {
        let Request::Open { paths, .. } = open_request(paths) else {
            unreachable!()
        };
        Request::Open {
            paths,
            line: None,
            column: None,
            language: None,
            read_only: false,
            new_window: false,
            wait: false,
            no_session: false,
            params,
        }
    }

    /// CLI-APP-1 (`doOpen`, `NppIO.cpp:513-560`): a folder opens every file under it, sub-folders
    /// included, hidden folders left out (`getMatchedFileNames`, `Notepad_plus.cpp:1957-1962`),
    /// in the walk's order; a wildcard that names nothing opens the files its folder holds that
    /// it matches, ignoring case, with `-r` in sub-folders too, and asks nothing.
    #[gpui::test]
    async fn a_folder_or_a_wildcard_opens_the_files_it_matches(cx: &mut TestAppContext) {
        let (_folder, _path, _window, _buffer) =
            crate::tests::one_document("open.txt", b"a\n", cx).await;
        let tree = tempfile::tempdir().expect("folder");
        let root = tree.path().canonicalize().expect("canonical");
        write_tree(
            &root,
            &["b.TXT", "a.txt", "sub/c.txt", ".hidden/d.txt", "e.md"],
        );
        let named = |names: &[&str]| -> Vec<String> {
            names
                .iter()
                .map(|name| root.join(name).to_string_lossy().into_owned())
                .collect()
        };
        let opened = |cx: &mut TestAppContext| -> Vec<String> {
            open_names(cx)
                .into_iter()
                .filter(|name| name.starts_with(&*root.to_string_lossy()))
                .collect()
        };
        let task = request(open_request(vec![root.join("*.txt")]), cx).await;
        assert_eq!(question(&task, cx), None, "a wildcard asks nothing");
        assert_eq!(finish(task, cx).await.error, None);
        let mut found = opened(cx);
        found.sort();
        assert_eq!(found, named(&["a.txt", "b.TXT"]));
        let recursive = tessera_cli::Params {
            recursive: true,
            ..Default::default()
        };
        reply(opening(vec![root.join("*.txt")], recursive), cx).await;
        let mut found = opened(cx);
        found.sort();
        assert_eq!(found, named(&["a.txt", "b.TXT", "sub/c.txt"]));
        reply(open_request(vec![root.clone()]), cx).await;
        let mut found = opened(cx);
        found.sort();
        assert_eq!(found, named(&["a.txt", "b.TXT", "e.md", "sub/c.txt"]));
    }

    fn buffer_of(path: &Path, cx: &mut TestAppContext) -> Entity<Buffer> {
        cx.update(|cx| {
            open_documents(cx)
                .into_iter()
                .find(|(name, _)| Path::new(name) == path)
                .map(|(_, buffer)| buffer)
                .expect("open")
        })
    }

    /// CLI-TOOL-1 (`loadCommandlineParams`, `Notepad_plus.cpp:7151-7154, 7190-7194`): `-udl=`
    /// and `-monitor` reach a running app (`CmdLineParamsDTO`) and apply to the files named,
    /// not to those a folder matched (`NppIO.cpp:545-547`).
    #[gpui::test]
    async fn udl_and_monitor_apply_to_the_files_named(cx: &mut TestAppContext) {
        let (_folder, _path, _window, _buffer) =
            crate::tests::one_document("open.txt", b"a\n", cx).await;
        let tree = tempfile::tempdir().expect("folder");
        let root = tree.path().canonicalize().expect("canonical");
        write_tree(&root, &["a.txt", "dir/b.txt"]);
        let how = tessera_cli::Params {
            udl: Some("My Lang".into()),
            monitor: true,
            ..Default::default()
        };
        let r = reply(opening(vec![root.join("a.txt"), root.join("dir")], how), cx).await;
        assert_eq!(r.error, None);
        let (a, b) = (
            buffer_of(&root.join("a.txt"), cx),
            buffer_of(&root.join("dir/b.txt"), cx),
        );
        let user = |buffer: &Entity<Buffer>, cx: &mut TestAppContext| {
            cx.update(|cx| {
                crate::documents::global(cx).and_then(|d| d.user_name(buffer.entity_id()))
            })
        };
        assert_eq!(user(&a, cx).as_deref(), Some("My Lang"));
        assert_eq!(user(&b, cx).as_deref(), Some(""));
        let monitored = |buffer: &Entity<Buffer>, cx: &mut TestAppContext| {
            cx.update(|cx| crate::commands::monitored(buffer.entity_id(), cx))
        };
        assert!(monitored(&a, cx) && !monitored(&b, cx));
        assert_eq!(a.read_with(cx, |a, _| a.capability()), Capability::Read);
    }

    /// CLI-TOOL-1 (`Notepad_plus.cpp:7107-7140`): a running app loads the one `-openSession`
    /// file as a session, never as a tab; with `-openFoldersAsWorkspace` it opens nothing, as
    /// `NppBigSwitch.cpp:962` drops the names `loadCommandlineParams` returns.
    #[gpui::test]
    async fn a_running_app_loads_a_session_file_and_opens_no_folder(cx: &mut TestAppContext) {
        use npp_core::formats::session::{FileEntry, Session, SessionFile};
        let (_folder, _path, _window, _buffer) =
            crate::tests::one_document("open.txt", b"a\n", cx).await;
        let tree = tempfile::tempdir().expect("folder");
        let root = tree.path().canonicalize().expect("canonical");
        write_tree(&root, &["x.txt", "dir/y.txt"]);
        let mut session = Session::default();
        session.main_view.files = vec![FileEntry::new(root.join("x.txt").to_string_lossy())];
        let file = root.join("work.session");
        std::fs::write(&file, SessionFile::from(session).to_bytes().expect("bytes")).expect("seed");
        let workspace = tessera_cli::Params {
            folders_as_workspace: true,
            ..Default::default()
        };
        assert_eq!(
            reply(opening(vec![root.join("dir")], workspace), cx)
                .await
                .error,
            None
        );
        let session = tessera_cli::Params {
            session: true,
            ..Default::default()
        };
        assert_eq!(
            reply(opening(vec![file.clone()], session), cx).await.error,
            None
        );
        let x = root.join("x.txt").to_string_lossy().into_owned();
        for _ in 0..400 {
            cx.run_until_parked();
            if open_names(cx).contains(&x) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let names = open_names(cx);
        assert!(names.contains(&x), "{names:?}");
        assert!(
            !names
                .iter()
                .any(|name| name.ends_with("y.txt") || name.ends_with(".session"))
        );
    }

    /// MAC-CLI-1: the CLI makes `text`'s argument a full path, so a name that is no file on disk
    /// reaches the untitled tab of that name ("new 2"); a real file of that name wins.
    #[gpui::test]
    async fn text_reaches_an_untitled_document_by_its_name(cx: &mut TestAppContext) {
        let (_folder, _path, window, _buffer) =
            crate::tests::one_document("a.txt", b"a\n", cx).await;
        window
            .update(cx, |multi, window, cx| {
                multi.workspace().update(cx, |workspace, cx| {
                    Editor::new_file(workspace, &NewFile, window, cx)
                })
            })
            .expect("window");
        cx.run_until_parked();
        let untitled = open_names(cx)
            .into_iter()
            .find(|name| !name.starts_with('/'))
            .expect("an untitled tab");
        let buffer = cx.update(|cx| {
            open_documents(cx)
                .into_iter()
                .find(|(name, _)| *name == untitled)
                .map(|(_, buffer)| buffer)
                .expect("open")
        });
        buffer.update(cx, |buffer, cx| buffer.edit([(0..0, "draft")], None, cx));
        let cwd = tempfile::tempdir().expect("folder");
        let cwd = cwd.path().canonicalize().expect("canonical");
        let r = reply(
            Request::Text {
                path: cwd.join(&untitled),
            },
            cx,
        )
        .await;
        assert_eq!((r.error, r.text.as_deref()), (None, Some("draft")));
        std::fs::write(cwd.join(&untitled), b"on disk").expect("write");
        let r = reply(
            Request::Text {
                path: cwd.join(&untitled),
            },
            cx,
        )
        .await;
        assert!(
            r.error.is_some(),
            "a real file of that name wins, and it is not open"
        );
    }

    /// CLI-APP-1 (`NppIO.cpp:533-543`): more than 200 files ask `NbFileToOpenImportantWarning`
    /// first; No opens none of them.
    #[gpui::test]
    async fn more_than_two_hundred_files_are_asked_about(cx: &mut TestAppContext) {
        let (_folder, _path, _window, _buffer) =
            crate::tests::one_document("open.txt", b"a\n", cx).await;
        let tree = tempfile::tempdir().expect("folder");
        let root = tree.path().canonicalize().expect("canonical");
        let names: Vec<String> = (0..201).map(|n| format!("f{n:03}.txt")).collect();
        write_tree(&root, &names.iter().map(String::as_str).collect::<Vec<_>>());
        let task = request(open_request(vec![root.clone()]), cx).await;
        let asked = question(&task, cx).expect("a question");
        assert!(
            asked.contains("201 files are about to be opened"),
            "{asked}"
        );
        cx.simulate_prompt_answer("No");
        assert_eq!(finish(task, cx).await.error, None);
        assert!(
            !open_names(cx)
                .iter()
                .any(|name| name.starts_with(&*root.to_string_lossy())),
            "No opens none"
        );
    }

    /// MAC-06: `… | tessera -` opens standard input as a new untitled document, unsaved, decoded
    /// as a file's bytes are: a UTF-16 LE BOM and mixed breaks come back as the file's format and
    /// its own breaks. Bytes that cannot be text are refused and open nothing.
    #[gpui::test]
    async fn standard_input_opens_as_an_unsaved_untitled_document(cx: &mut TestAppContext) {
        let (_folder, _path, window, _buffer) =
            crate::tests::one_document("a.txt", b"first\n", cx).await;
        let before = open_names(cx);
        let mut bytes = vec![0xFF, 0xFE];
        bytes.extend("h\r\ni\nj".encode_utf16().flat_map(u16::to_le_bytes));
        let r = reply(Request::Untitled { bytes }, cx).await;
        assert_eq!(r.error, None);
        let added: Vec<String> = open_names(cx)
            .into_iter()
            .filter(|name| !before.contains(name))
            .collect();
        let [name] = &added[..] else {
            panic!("one new document: {added:?}");
        };
        assert!(name.starts_with("new "), "{name}");
        let buffer = window
            .read_with(cx, |multi, cx| {
                let editor = multi.workspace().read(cx).active_item_as::<Editor>(cx);
                editor
                    .expect("editor")
                    .read(cx)
                    .buffer()
                    .read(cx)
                    .as_singleton()
            })
            .expect("window")
            .expect("the new document is active");
        let (dirty, format) = cx.update(|cx| {
            let documents = crate::documents::global(cx).expect("documents");
            (
                buffer.read(cx).has_unsaved_edits(),
                documents.format(buffer.entity_id()),
            )
        });
        assert!(dirty, "piped text is unsaved");
        let format = format.expect("a format");
        assert_eq!(format.mode, npp_core::doc::UniMode::Utf16Le);
        assert_eq!(format.eol, Some(npp_core::doc::Eol::Windows));
        let text = reply(Request::Text { path: name.into() }, cx).await;
        assert_eq!(text.text.as_deref(), Some("h\r\ni\nj"));

        let before = open_names(cx);
        let r = reply(
            Request::Untitled {
                bytes: vec![0xEF, 0xBB, 0xBF, 0xFF],
            },
            cx,
        )
        .await;
        let error = r.error.expect("invalid UTF-8 after a BOM is refused");
        assert!(error.contains("standard input"), "{error}");
        assert_eq!(open_names(cx), before, "a refusal opens nothing");

        let r = reply(Request::Untitled { bytes: Vec::new() }, cx).await;
        assert_eq!(r.error, None);
        let list = reply(Request::List, cx).await;
        let added: Vec<&Document> = list
            .documents
            .iter()
            .filter(|d| !before.contains(&d.name))
            .collect();
        assert!(
            matches!(&added[..], [d] if !d.dirty && d.name.starts_with("new ")),
            "empty input opens one clean new document: {added:?}"
        );
    }

    /// VIEW-OPEN-1.2 (`NppIO.cpp:364-396`): `tessera-cli open` of a path that names no file, in a
    /// folder that exists, asks `CreateNewFileOrNot`; Yes creates it empty and opens it.
    #[gpui::test]
    async fn a_missing_file_asks_and_yes_creates_it_empty(cx: &mut TestAppContext) {
        let (folder, _path, _window, _buffer) =
            crate::tests::one_document("a.txt", b"a\n", cx).await;
        let new = folder
            .path()
            .canonicalize()
            .expect("folder")
            .join("new.txt");
        let task = request(open_request(vec![new.clone()]), cx).await;
        let asked = question(&task, cx).expect("a question");
        assert!(
            asked.contains("doesn't exist. Create it?") && asked.contains(&*new.to_string_lossy()),
            "{asked}"
        );
        assert!(!new.exists(), "nothing is created before the answer");
        cx.simulate_prompt_answer("Yes");
        let r = finish(task, cx).await;
        assert_eq!(r.error, None);
        assert_eq!(std::fs::metadata(&new).expect("created").len(), 0);
        let names = open_names(cx);
        assert!(
            names.contains(&new.to_string_lossy().into_owned()),
            "{names:?}"
        );
    }

    /// VIEW-OPEN-1.2: No creates nothing, opens nothing and is no error.
    #[gpui::test]
    async fn a_missing_file_asks_and_no_opens_nothing(cx: &mut TestAppContext) {
        let (folder, _path, _window, _buffer) =
            crate::tests::one_document("a.txt", b"a\n", cx).await;
        let new = folder
            .path()
            .canonicalize()
            .expect("folder")
            .join("new.txt");
        let task = request(open_request(vec![new.clone()]), cx).await;
        question(&task, cx).expect("a question");
        cx.simulate_prompt_answer("No");
        let r = finish(task, cx).await;
        assert_eq!(r.error, None);
        assert!(!new.exists());
        let names = open_names(cx);
        assert!(
            !names.contains(&new.to_string_lossy().into_owned()),
            "{names:?}"
        );
    }

    /// VIEW-OPEN-1.2 (`NppIO.cpp:398-417`): a path whose folder is missing gets
    /// `OpenFileNoFolderError`, naming the path and the folder; nothing is created or opened.
    #[gpui::test]
    async fn a_missing_file_in_a_missing_folder_is_refused_with_a_message(cx: &mut TestAppContext) {
        let (folder, _path, _window, _buffer) =
            crate::tests::one_document("a.txt", b"a\n", cx).await;
        let nope = folder.path().canonicalize().expect("folder").join("nope");
        let new = nope.join("x.txt");
        let task = request(open_request(vec![new.clone()]), cx).await;
        let told = question(&task, cx).expect("a message");
        assert!(
            told.contains("cannot be opened")
                && told.contains("doesn't exist")
                && told.contains(&*new.to_string_lossy())
                && told.contains(&format!("Folder \"{}\"", nope.display())),
            "{told}"
        );
        cx.simulate_prompt_answer("OK");
        let r = finish(task, cx).await;
        assert_eq!(r.error, None);
        assert!(!nope.exists(), "nothing is created");
        let names = open_names(cx);
        assert!(
            !names.contains(&new.to_string_lossy().into_owned()),
            "{names:?}"
        );
    }

    /// VIEW-OPEN-1.2, hardening K7.2: a file that appears while the question is open is opened as
    /// it is; Yes never truncates it.
    #[gpui::test]
    async fn a_missing_file_that_appears_while_the_question_is_open_is_opened_as_it_is(
        cx: &mut TestAppContext,
    ) {
        let (folder, _path, window, _buffer) =
            crate::tests::one_document("a.txt", b"a\n", cx).await;
        let new = folder
            .path()
            .canonicalize()
            .expect("folder")
            .join("new.txt");
        let task = request(open_request(vec![new.clone()]), cx).await;
        question(&task, cx).expect("a question");
        std::fs::write(&new, "theirs").expect("write");
        cx.simulate_prompt_answer("Yes");
        let r = finish(task, cx).await;
        assert_eq!(r.error, None);
        assert_eq!(std::fs::read(&new).expect("read"), b"theirs");
        let text = window
            .read_with(cx, |multi, cx| {
                let editor = multi.workspace().read(cx).active_item_as::<Editor>(cx)?;
                Some(editor.read(cx).text(cx))
            })
            .expect("window");
        assert_eq!(caret(window, cx).0, new);
        assert_eq!(text.as_deref(), Some("theirs"));
    }

    /// `EDITOR="tessera-cli wait"` on a new file (ADR 0021): the question comes first, as for
    /// every opener (VIEW-OPEN-1); Yes creates and opens it and `wait` holds until its tab closes.
    #[gpui::test]
    async fn a_missing_file_with_wait_asks_and_waits_on_the_new_file(cx: &mut TestAppContext) {
        let (folder, _path, window, _buffer) =
            crate::tests::one_document("a.txt", b"a\n", cx).await;
        let new = folder.path().canonicalize().expect("folder").join("MSG");
        let Request::Open { paths, .. } = open_request(vec![new.clone()]) else {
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
                no_session: false,
                params: Default::default(),
            },
            cx,
        )
        .await;
        question(&task, cx).expect("a question");
        cx.simulate_prompt_answer("Yes");
        for _ in 0..50 {
            cx.run_until_parked();
            cx.executor().advance_clock(WAIT_POLL);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(caret(window, cx).0, new, "the new file opened");
        assert!(!task.is_ready(), "wait holds while the tab is open");
    }

    /// `-multiInst` (`new_window`) with only a missing file, answered No: the window made for it
    /// keeps an untitled document, as one made for no file does.
    #[gpui::test]
    async fn a_missing_file_in_a_new_window_answered_no_keeps_new_1(cx: &mut TestAppContext) {
        let (folder, _path, _window, _buffer) =
            crate::tests::one_document("a.txt", b"a\n", cx).await;
        let new = folder
            .path()
            .canonicalize()
            .expect("folder")
            .join("new.txt");
        let Request::Open { paths, .. } = open_request(vec![new.clone()]) else {
            unreachable!()
        };
        let before = cx.update(|cx| cx.windows().len());
        let task = request(
            Request::Open {
                paths,
                line: None,
                column: None,
                language: None,
                read_only: false,
                new_window: true,
                wait: false,
                no_session: false,
                params: Default::default(),
            },
            cx,
        )
        .await;
        question(&task, cx).expect("a question");
        cx.simulate_prompt_answer("No");
        let r = finish(task, cx).await;
        assert_eq!(r.error, None);
        assert!(!new.exists());
        let windows = cx.update(|cx| cx.windows());
        assert_eq!(windows.len(), before + 1, "one window for the request");
        let made = windows
            .last()
            .and_then(|window| window.downcast::<MultiWorkspace>())
            .expect("a workspace window");
        let untitled = made
            .read_with(cx, |multi, cx| {
                let items: Vec<_> = multi.workspace().read(cx).items(cx).collect();
                items.len() == 1
                    && items[0].downcast::<Editor>().is_some_and(|editor| {
                        editor
                            .read(cx)
                            .buffer()
                            .read(cx)
                            .as_singleton()
                            .is_some_and(|buffer| buffer.read(cx).file().is_none())
                    })
            })
            .expect("window");
        assert!(untitled, "the new window has one untitled document");
    }
}
