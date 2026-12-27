//! Tessera: a Notepad++-compatible editor for macOS on Zed's editor and workspace (ADR 0011).

mod agent;
mod ai_panel;
mod app_position;
mod autocomplete;
mod chars_in_range;
mod cli_server;
mod command_line;
#[cfg(test)]
mod command_seams;
mod commands;
mod configurator;
mod context_menu;
mod dialog;
mod documents;
mod edge;
mod edit_keys;
mod find;
mod find_in_files;
mod find_window;
mod fs;
mod highlight;
mod incremental;
mod install_cli;
mod keymap;
mod lifecycle;
mod links;
mod localization;
mod marks;
mod matching;
mod menus;
#[cfg(test)]
mod open_order_tests;
mod panels;
#[cfg(feature = "perf-probe")]
mod perf_probe;
mod playback;
mod plugins;
mod preferences;
mod preferences_dialog;
mod quit_event;
mod quit_saves;
mod recent;
mod rescue;
mod results;
#[cfg(test)]
mod scale;
#[cfg(test)]
mod seams;
#[cfg(test)]
mod search_seams;
mod services;
mod shortcut_mapper;
#[cfg(tessera_front_document_intents)]
mod shortcuts_host;
mod smart_highlight;
mod spotlight;
mod tessera_defaults;
mod tessera_modals;
mod tessera_tools;
mod themes;
mod title;
mod toolbar;
mod udl_dialog;
mod udls;
mod user_shortcuts;

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use assets::Assets;
use client::{Client, UserStore};
use editor::Editor;
use gpui::{AppContext as _, BorrowAppContext as _, Entity, PromptLevel, Window, WindowHandle};
use http_client::BlockedHttpClient;
use language::LanguageRegistry;
use session::{AppSession, Session};
use settings::SettingsStore;
use workspace::{
    AppState, MultiWorkspace, NewFile, OpenOptions, OpenVisible, Pane, Workspace, WorkspaceStore,
};

/// Tessera's defaults on top of Zed's. Nothing reaches the network unless the user asks (spec R7;
/// the local side effects Zed keeps are in ADR 0011). A save writes the document as it is, with no
/// whitespace trimmed or newline added (spec R4). A quit always asks about unsaved documents,
/// because Tessera does not restore Zed's sessions. The status bar's line ending and encoding are
/// Tessera's own (`documents::DocumentStatus`), not Zed's selectors. Zed's buffer-word list is
/// off while typing: the list is Notepad++'s (`autocomplete`, EDIT-AC-1); Word Completion still
/// opens Zed's on request. The path panels are Tessera's
/// (`documents::register`), so Save As can claim its path for the document it saves.
const TESSERA_SETTINGS: &str = r#"{
  "telemetry": { "diagnostics": false, "metrics": false },
  "auto_update": false,
  "disable_ai": true,
  "enable_language_server": false,
  "show_edit_predictions": false,
  "edit_predictions": { "provider": "none" },
  "completions": { "words": "disabled" },
  "use_autoclose": false,
  "use_auto_surround": false,
  "jsx_tag_auto_close": { "enabled": false },
  "git": { "disable_git": true },
  "load_direnv": "disabled",
  "prettier": { "allowed": false },
  "node": { "ignore_system_version": true },
  "format_on_save": "off",
  "remove_trailing_whitespace_on_save": false,
  "show_whitespaces": "none",
  "ensure_final_newline_on_save": false,
  "restore_on_startup": "none",
  "session": { "restore_unsaved_buffers": false },
  "use_system_path_prompts": false,
  "on_last_window_closed": "quit_app",
  "auto_install_extensions": {}
}"#;

fn main() -> anyhow::Result<()> {
    let started = std::time::Instant::now();
    forbid_git_lazy_fetch();
    // Zed captures a login shell's environment by running this binary with `--printenv`, so the
    // variable above is in that environment too, which Zed's `git` commands are given.
    if std::env::args().nth(1).as_deref() == Some("--printenv") {
        util::shell_env::print_env();
        return Ok(());
    }
    env_logger::builder()
        .filter_level(log::LevelFilter::Info)
        .parse_default_env()
        // The pinned shell-capture code can include raw shell output in its warnings.
        .filter_module("util::shell_env", log::LevelFilter::Off)
        .init();
    raise_open_file_limit();

    // Notepad++'s options (`-multiInst`, `-nosession`, `-n`, `-c`, `-l`, `-settingsDir=`) are
    // read, never opened as files (VIEW-INST-1).
    let mut args: Vec<_> = std::env::args().skip(1).collect();
    let startup_id = tessera_cli::take_startup_id(&mut args);
    let cli_socket = tessera_cli::socket_path().and_then(|path| tessera_cli::bind(&path));
    if startup_id.is_some()
        && matches!(&cli_socket, Err(error) if error.kind() == std::io::ErrorKind::AddrInUse)
    {
        // The socket owner handles this invocation. Leave before loading any settings.
        return Ok(());
    }
    let command_line = npp_core::command_line::parse(args);
    // Before anything reads a Zed path (ADR 0011).
    let Folders {
        data: data_dir,
        settings: settings_dir,
        plugins: plugins_root,
        invalid_settings_dir,
    } = folders(
        std::env::var_os("TESSERA_DATA_DIR").map(PathBuf::from),
        paths::home_dir(),
        command_line.settings_dir.as_deref(),
    );
    // A run on throwaway data keeps its untitled documents there too (MAC-QUIT-1).
    let untitled_folder = match std::env::var_os("TESSERA_DATA_DIR") {
        Some(data) => PathBuf::from(data).join("Documents"),
        None => paths::home_dir().join("Documents/Tessera"),
    };
    paths::set_custom_data_dir(&data_dir.to_string_lossy());
    // The data folder holds Tessera's logs and databases and the agents' homes; it is this
    // user's alone even when `TESSERA_DATA_DIR` or the folders above it are permissive.
    run_workspace::create_private_dir(&data_dir).map_err(|error| {
        anyhow::anyhow!(
            "não foi possível preparar a pasta de dados {}: {error}",
            data_dir.display()
        )
    })?;
    let paths = launch_paths(
        &command_line.files,
        &std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/")),
    );
    // CLI-APP-1: a session file or Folder as Workspace's folders open no tab.
    let (paths, named) = (crate::command_line::tabs(&command_line, &paths), paths);

    let (opened_tx, opened_rx) = futures::channel::mpsc::unbounded::<Vec<PathBuf>>();
    let finder_tx = opened_tx.clone();
    let app = gpui_platform::application().with_assets(Assets);
    app.on_open_urls(move |urls| {
        let paths: Vec<PathBuf> = urls
            .iter()
            .filter_map(|url| url.strip_prefix("file://"))
            .filter_map(|path| urlencoding::decode(path).ok())
            .map(|path| PathBuf::from(path.into_owned()))
            .collect();
        if !paths.is_empty() && finder_tx.unbounded_send(paths).is_err() {
            log::error!("open request arrived after the app stopped listening");
        }
    });

    app.run(move |cx| {
        commands::launch_flags::init(&command_line, started, startup_id, cx);
        if let Some(message) = invalid_settings_dir {
            log::error!("{message}");
            cx.set_global(InvalidSettingsDir(message));
        }
        let version = release_channel::AppVersion::load(env!("CARGO_PKG_VERSION"), None, None);
        release_channel::init(version, cx);
        cx.set_global(db::AppDatabase::new());
        if let Err(error) = Assets.load_fonts(cx) {
            log::error!("fonts: {error:#}");
        }
        cx.set_http_client(Arc::new(BlockedHttpClient::new()));

        let tessera_fs = fs::TesseraFs::new(
            ::fs::RealFs::new(None, cx.background_executor().clone()),
            cx.background_executor().clone(),
        );
        let registry = tessera_fs.documents();
        documents::init(registry.clone(), cx);
        tessera_fs.install(cx);
        cx.set_global(tessera_fs.refused_save());
        let fs: Arc<dyn ::fs::Fs> = Arc::new(tessera_fs);
        <dyn ::fs::Fs>::set_global(fs.clone(), cx);
        lifecycle::init(settings_dir.clone(), command_line.no_session, cx);
        cx.set_global(quit_saves::DocumentsFolder(untitled_folder));
        crate::command_line::init(&command_line, cx);
        lifecycle::start_timer(cx);

        settings::init(cx);
        cx.update_global::<SettingsStore, _>(|store, cx| {
            let result = store.set_global_settings(TESSERA_SETTINGS, cx);
            if let Some(error) = result.parse_error() {
                log::error!("Tessera default settings: {error}");
            }
        });
        theme_settings::init(theme::LoadThemes::All(Box::new(Assets)), cx);

        let languages = Arc::new(LanguageRegistry::new(cx.background_executor().clone()));
        let client = Client::production(cx);
        let no_node = agent_panel::no_node::store(cx);
        languages::init(languages.clone(), fs.clone(), no_node.clone(), cx);
        highlight::init(registry, languages.clone(), themes::init(&settings_dir, cx), cx);
        preferences::init(cx);
        user_shortcuts::init(cx);
        spotlight::init(cx);
        localization::init(cx);
        context_menu::init(cx);
        autocomplete::init(cx);
        let user_store = cx.new(|cx| UserStore::new(client.clone(), cx));
        let workspace_store = cx.new(|cx| WorkspaceStore::new(client.clone(), cx));
        Client::set_global(client.clone(), cx);
        project::Project::init(&client, cx);
        confine_folders(cx);
        client::init(&client, cx);

        let kvp = db::kvp::KeyValueStore::global(cx);
        let session = cx
            .foreground_executor()
            .block_on(Session::new(uuid::Uuid::new_v4().to_string(), kvp));
        let session = cx.new(|cx| AppSession::new(session, cx));
        let app_state = Arc::new(AppState {
            languages,
            client,
            user_store,
            workspace_store,
            fs,
            build_window_options: window_options,
            managed_resources: no_node,
            session,
        });
        AppState::set_global(app_state.clone(), cx);
        #[cfg(tessera_front_document_intents)]
        shortcuts_host::init(cx);

        editor::init(cx);
        marks::init(cx);
        links::init(cx);
        tessera_tools::init(cx);
        workspace::init(app_state.clone(), cx);
        command_palette::init(cx);
        never_empty(cx);
        project_panel::init(cx);
        go_to_line::init(cx);

        close_windows(cx);

        commands::init(cx);
        plugins::init(plugins_root, paths::data_dir().join("plugins"), cx);
        cx.observe_new(|workspace: &mut Workspace, window, cx| {
            let Some(window) = window else { return };
            menus::register(workspace);
            menus::watch(workspace, window, cx);
            recent::watch(workspace, window, cx);
            workspace.register_action(|_, _: &menus::InstallCommandLineTool, window, cx| {
                install_cli::run(install_cli::bundled_tool(), window, cx)
            });
            workspace.register_action(|_, _: &menus::About, window, cx| {
                let detail = format!(
                    "Version {}\nA Notepad++-compatible editor built on Zed's editor. GPL-3.0-or-later.",
                    env!("CARGO_PKG_VERSION")
                );
                let answer = window.prompt(PromptLevel::Info, "Tessera", Some(&detail), &["OK"], cx);
                cx.background_spawn(answer).detach();
            });
            let cursor_position =
                cx.new(|_| go_to_line::cursor_position::CursorPosition::new(workspace));
            highlight::add_status_item(workspace, window, cx);
            documents::add_status_item(workspace, window, cx);
            workspace.status_bar().update(cx, |status_bar, cx| {
                status_bar.add_right_item(cursor_position, window, cx);
            });
            ai_panel::register(workspace, window, cx);
            themes::show_notices(window, cx);
            show_invalid_settings_dir(window, cx);
            results::register(workspace, window, cx);
            commands::words::register(workspace);
            incremental::register(workspace, window, cx);
            panels::register(workspace, window, cx);
            toolbar::register(workspace, window, cx);
            tessera_tools::register(workspace, window, cx);
        })
        .detach();

        cx.on_action(menus::quit);
        cx.on_action(|_: &menus::Hide, cx| cx.hide());
        cx.on_action(|_: &menus::HideOthers, cx| cx.hide_other_apps());
        cx.on_action(|_: &menus::ShowAll, cx| cx.unhide_other_apps());
        cx.on_action(menus::perform_without_a_window);
        let shadowed = keymap::load(cx);
        keymap::notify_once(shadowed, cx);
        menus::refresh(cx);

        // The Dock's Quit and AppleScript `quit` take the same path as Quit in the menu.
        let (quit_tx, mut quit_rx) = futures::channel::mpsc::unbounded::<()>();
        quit_event::route_to(quit_tx);
        cx.spawn(async move |cx| {
            use futures::StreamExt as _;
            while quit_rx.next().await.is_some() {
                cx.update(|cx| menus::quit(&menus::Quit, cx));
            }
        })
        .detach();

        let mut opened_rx = opened_rx;
        let paths = with_queued_opens(paths, &mut opened_rx);
        let app_state_for_urls = app_state.clone();
        cx.spawn(async move |cx| {
            use futures::StreamExt as _;
            while let Some(paths) = opened_rx.next().await {
                let app_state = app_state_for_urls.clone();
                cx.update(|cx| open_in_front_window(paths, app_state, cx));
            }
        })
        .detach();

        if let Err(error) = cli_socket.and_then(|listener| cli_server::start(listener, app_state.clone(), cx)) {
            log::warn!("the tessera command line is not served: {error}");
        }
        services::start(app_state.clone(), opened_tx, cx);
        // MAC-LAUNCH-1: Shift as the app starts, before a window can take the key.
        let shift = shift_held();
        // VIEW-POS-1: AppPosition, before the first window.
        app_position::init(command_line.x.zip(command_line.y), cx);
        let (opening, files) =
            open_in_new_window_with(paths, command_line.recursive, app_state, cx);
        cx.spawn(async move |cx| {
            match opening.await {
                Ok(()) => {
                    let opened = std::time::Instant::now();
                    let session = if command_line.no_session {
                        Vec::new()
                    } else {
                        let keep_active = !command_line.files.is_empty();
                        cx.update(|cx| lifecycle::restore_at_launch(keep_active, shift, cx))
                            .await
                    };
                    let restored = std::time::Instant::now();
                    // Notepad_plus_Window.cpp:311-318: the panels after the session.
                    cx.update(panels::folder_workspace::reopen_at_launch);
                    commands::launch_flags::after_launch(
                        opened,
                        restored,
                        named,
                        files,
                        session,
                        cx,
                    )
                    .await;
                }
                Err(error) => {
                    log::error!("open failed: {error:#}");
                    commands::launch_flags::fail_launch(format!("open failed: {error:#}"), cx);
                }
            }
        })
        .detach();
        #[cfg(feature = "perf-probe")]
        perf_probe::start(started, cx);
        if !commands::launch_flags::hidden(cx) {
            cx.activate(true);
        }
    });
    Ok(())
}

/// Whether Shift is held now (`+[NSEvent modifierFlags]`), for MAC-LAUNCH-1.
fn shift_held() -> bool {
    use objc2::{class, msg_send};
    /// `NSEventModifierFlagShift`.
    const SHIFT: usize = 1 << 17;
    // SAFETY: an AppKit class method with no argument that returns `NSEventModifierFlags`, an
    // `NSUInteger`.
    let flags: usize = unsafe { msg_send![class!(NSEvent), modifierFlags] };
    flags & SHIFT != 0
}

/// Closing a window asks about its unsaved documents ([`close_window`]), and closing the last
/// window quits, as Notepad++ does (VIEW-WIN-1; owner decision in
/// docs/spec/12-macos-integration.md). Zed's `zed` crate reads `on_last_window_closed` for this;
/// Tessera does not link it.
fn close_windows(cx: &mut gpui::App) {
    cx.on_window_closed(|cx, _| {
        if cx.windows().is_empty() {
            cx.quit();
        }
    })
    .detach();
    cx.observe_new(|_: &mut MultiWorkspace, window, cx| {
        let Some(window) = window else { return };
        window.on_window_should_close(cx, move |window, cx| {
            close_instance(window, cx, |_, cx| {
                crate::menus::quit(&crate::menus::Quit, cx)
            })
        });
    })
    .detach();
}

/// A window closes as a Notepad++ instance exits: the last one through `quit`, the caller's way
/// to Quit (VIEW-WIN-1, VIEW-QUIT-1, with its session and snapshots; `menus::quit` ends the app
/// once it may), any other through [`close_window`]. False when Tessera closes it, true for a
/// window that is no workspace's, which closes as it is.
fn close_instance(
    window: &mut Window,
    cx: &mut gpui::App,
    quit: impl FnOnce(&mut Window, &mut gpui::App),
) -> bool {
    if workspace_windows(cx) == 1 {
        quit(window, cx);
        return false;
    }
    match window.window_handle().downcast::<MultiWorkspace>() {
        Some(handle) => {
            close_window(handle, cx);
            false
        }
        None => true,
    }
}

#[derive(Default)]
struct ClosingWindows(std::collections::HashSet<gpui::WindowId>);

impl gpui::Global for ClosingWindows {}

struct ClosingWindowGuard {
    id: gpui::WindowId,
    cx: gpui::AsyncApp,
    disarmed: bool,
}

impl ClosingWindowGuard {
    fn clear(mut self, cx: &gpui::AsyncApp) {
        self.disarmed = true;
        let id = self.id;
        cx.update(|cx| {
            if cx.has_global::<ClosingWindows>() {
                cx.global_mut::<ClosingWindows>().0.remove(&id);
            }
        });
    }
}

impl Drop for ClosingWindowGuard {
    fn drop(&mut self) {
        if self.disarmed {
            return;
        }
        let id = self.id;
        self.cx
            .spawn(async move |cx| {
                cx.update(|cx| {
                    if cx.has_global::<ClosingWindows>() {
                        cx.global_mut::<ClosingWindows>().0.remove(&id);
                    }
                });
            })
            .detach();
    }
}

/// A window that is not the last closes as a Notepad++ instance exits (`WM_CLOSE`,
/// `NppBigSwitch.cpp:2964-2989`), without its session: `fileCloseAll`'s questions over its
/// documents, Yes to all and No to all while more than one is unsaved, and every tab closes once
/// they are all answered ([`crate::commands::close::close_all_windows`]); then, whatever those
/// answered, `saveProjectPanelsParams` asks about its unsaved workspaces and records its panels'
/// files (PRJ-QUIT-1, [`crate::panels::project::ask_at_exit`]). A Cancel in either keeps the
/// window. Zed's `close_window` follows, asks again about any document still unsaved, and
/// removes the window.
fn close_window(handle: gpui::WindowHandle<MultiWorkspace>, cx: &mut gpui::App) {
    if crate::lifecycle::is_quitting(cx) {
        return;
    }
    let id = handle.window_id();
    if !cx.default_global::<ClosingWindows>().0.insert(id) {
        return;
    }
    cx.spawn(async move |cx| {
        let guard = ClosingWindowGuard {
            id,
            cx: cx.clone(),
            disarmed: false,
        };
        let documents = crate::commands::close::close_all_windows(&[handle], false, cx).await;
        let workspaces = crate::panels::project::ask_at_exit(&[handle], cx).await;
        if documents && workspaces {
            handle
                .update(cx, |multi_workspace, window, cx| {
                    multi_workspace.close_window(&workspace::CloseWindow, window, cx)
                })
                .ok();
        }
        guard.clear(cx);
    })
    .detach();
}

/// How many Tessera windows are open: the find and preference windows do not count.
fn workspace_windows(cx: &gpui::App) -> usize {
    cx.windows()
        .into_iter()
        .filter(|window| window.downcast::<MultiWorkspace>().is_some())
        .count()
}

/// A window is never left without a document, as in Notepad++ (`Notepad_plus::removeBufferFromView`,
/// Notepad_plus.cpp:4972-4992; VIEW-CLOSE-1 rules 4 and 6): no pane shows Zed's welcome page
/// (pane.rs:4668); the window's last document, when it is a clean untitled one, is put back, as
/// Notepad++ refuses that close; any other last document gets a new untitled one in its place.
/// Zed offers no way to refuse a clean item's close (`Pane::close_items`), so the same item is
/// added back, whichever path closed it. Closing the window removes no item, so it opens nothing.
fn never_empty(cx: &mut gpui::App) {
    fn watch(pane: &Entity<Pane>, window: &mut Window, cx: &mut gpui::Context<Workspace>) {
        pane.update(cx, |pane, cx| {
            pane.set_should_display_welcome_page(false);
            cx.notify();
        });
        cx.subscribe_in(pane, window, |workspace, pane, event, window, cx| {
            if let workspace::pane::Event::AddItem { item } = event {
                replace_clean_untitled(pane, item.as_ref(), window, cx);
                return;
            }
            let workspace::pane::Event::RemovedItem { item } = event else {
                return;
            };
            crate::lifecycle::tab_closed(cx);
            if !workspace
                .panes()
                .iter()
                .all(|pane| pane.read(cx).items_len() == 0)
            {
                return;
            }
            // Rule 4 holds for an untitled buffer only (`isUntitled`, Notepad_plus.cpp:4977):
            // Tessera's own untitled editor, not every item with no path (Zed's tab for a file
            // that cannot be opened has none and is never dirty).
            let clean_untitled = item.downcast::<Editor>().is_some_and(|editor| {
                editor
                    .read(cx)
                    .buffer()
                    .read(cx)
                    .as_singleton()
                    .is_some_and(|buffer| {
                        let buffer = buffer.read(cx);
                        buffer.file().is_none() && !buffer.has_unsaved_edits()
                    })
            });
            if clean_untitled {
                let item = item.boxed_clone();
                pane.update(cx, |pane, cx| {
                    pane.add_item(item, true, true, None, window, cx)
                });
            } else {
                Editor::new_file(workspace, &NewFile, window, cx);
            }
            // `TabBar quitOnEmpty`: the user closed the last document, so File > Exit
            // (`NppIO.cpp:957-964`; VIEW-TABBAR-1). Each window stands for a Notepad++ instance:
            // the last one quits through Tessera's quit sequence, any other closes as its close
            // button does.
            // Never while quit or a window close closes every tab (`!_isAttemptingCloseOnQuit`,
            // `NppIO.cpp:960`).
            if crate::commands::tab_colours::look(cx).quit_on_empty
                && !crate::commands::close::closing_on_quit(cx)
            {
                close_instance(window, cx, |window, cx| {
                    window.dispatch_action(Box::new(crate::menus::Quit), cx)
                });
            }
        })
        .detach();
    }
    // `observe_new` sees a workspace only after its window's first draw (gpui app.rs:1625), so
    // Tessera's own windows turn the welcome page off earlier (`open_in_new_window`), and Zed's
    // New Window (editor.rs:408) opens one of them; registered later, it runs first.
    cx.on_action(|_: &workspace::NewWindow, cx| {
        let opening = open_in_new_window(Vec::new(), AppState::global(cx), cx);
        cx.spawn(async move |_| {
            if let Err(error) = opening.await {
                log::error!("new window: {error:#}");
            }
        })
        .detach();
    });
    cx.observe_new(|workspace: &mut Workspace, window, cx| {
        let Some(window) = window else { return };
        watch(&workspace.active_pane().clone(), window, cx);
        cx.subscribe_in(&cx.entity(), window, |_, _, event, window, cx| {
            if let workspace::Event::PaneAdded(pane) = event {
                watch(pane, window, cx);
            }
        })
        .detach();
    })
    .detach();
}

/// VIEW-OPEN-1 rule 3 (`loadBufferIntoView`, `Notepad_plus.cpp:4930-4953`): a document loaded
/// into a view whose only tab is a clean untitled one takes that tab, and the untitled document
/// closes. Every open of a file reaches it (`doOpen`, `NppIO.cpp:489`: File > Open, Finder, a
/// drop, the command line, `tessera-cli`, a session's files, a document moved to the other view,
/// `Notepad_plus.cpp:5215`); File > New does not, the one caller passing `dontClose`
/// (`NppIO.cpp:2421`), nor does any other new untitled document (a quote's, `tessera -`'s), since
/// only a document with a file replaces. A session placeholder for a missing file is no untitled
/// document (`Buffer.cpp:1898-1902` names it after the file).
fn replace_clean_untitled(
    pane: &Entity<Pane>,
    added: &dyn workspace::item::ItemHandle,
    window: &mut Window,
    cx: &mut gpui::Context<Workspace>,
) {
    let has_file = |item: &dyn workspace::item::ItemHandle, cx: &gpui::App| {
        item.act_as::<Editor>(cx).is_some_and(|editor| {
            editor
                .read(cx)
                .buffer()
                .read(cx)
                .as_singleton()
                .is_some_and(|buffer| buffer.read(cx).file().is_some())
        })
    };
    let clean_untitled = |item: &dyn workspace::item::ItemHandle, cx: &gpui::App| {
        let Some(editor) = item.downcast::<Editor>() else {
            return false;
        };
        let Some(buffer) = editor.read(cx).buffer().read(cx).as_singleton() else {
            return false;
        };
        let placeholder = crate::documents::global(cx)
            .is_some_and(|documents| documents.placeholder(buffer.entity_id()).is_some());
        let read = buffer.read(cx);
        read.file().is_none() && !read.has_unsaved_edits() && !placeholder
    };
    let read = pane.read(cx);
    if read.items_len() != 2 || !has_file(added, cx) {
        return;
    }
    let Some(untitled) = read
        .items()
        .find(|item| item.item_id() != added.item_id())
        .filter(|item| clean_untitled(item.as_ref(), cx))
        .map(|item| item.item_id())
    else {
        return;
    };
    pane.update(cx, |pane, cx| {
        pane.remove_item(untitled, false, false, window, cx)
    });
}

/// The files of the command line as absolute paths: a file that exists by its real path, one
/// that does not as written, for VIEW-OPEN-1's "Create it?" to ask about once a window is up.
fn launch_paths(files: &[String], current: &Path) -> Vec<PathBuf> {
    files
        .iter()
        .map(|file| std::fs::canonicalize(file).unwrap_or_else(|_| current.join(file)))
        .collect()
}

/// A Finder "Open With" that starts the app delivers its files before the first window exists:
/// they join the command line's, so the launch opens them instead of an empty document (R1).
fn with_queued_opens(
    mut paths: Vec<PathBuf>,
    queue: &mut futures::channel::mpsc::UnboundedReceiver<Vec<PathBuf>>,
) -> Vec<PathBuf> {
    while let Ok(more) = queue.try_recv() {
        paths.extend(more);
    }
    paths
}

/// The window a prompt, panel or opened file goes to: the active Tessera window, else the first
/// one open.
pub(crate) fn active_or_first_window(cx: &gpui::App) -> Option<WindowHandle<MultiWorkspace>> {
    cx.active_window()
        .and_then(|window| window.downcast::<MultiWorkspace>())
        .or_else(|| {
            cx.windows()
                .into_iter()
                .find_map(|window| window.downcast::<MultiWorkspace>())
        })
}

/// Files opened from Finder go into the front window as tabs, as in Notepad++.
fn open_in_front_window(paths: Vec<PathBuf>, app_state: Arc<AppState>, cx: &mut gpui::App) {
    let front: Option<WindowHandle<MultiWorkspace>> = cx
        .windows()
        .into_iter()
        .find_map(|window| window.downcast::<MultiWorkspace>())
        // VIEW-INST-2: "Always in multi-instance mode" opens a new window.
        .filter(|_| !commands::launch_is_new_instance(cx));
    if let Some(window) = front {
        let opened = window.update(cx, |multi_workspace, window, cx| {
            multi_workspace.workspace().update(cx, |workspace, cx| {
                workspace
                    .open_paths(
                        paths,
                        OpenOptions {
                            visible: Some(OpenVisible::OnlyDirectories),
                            ..Default::default()
                        },
                        None,
                        window,
                        cx,
                    )
                    .detach();
            });
            window.activate_window();
        });
        if let Err(error) = opened {
            log::error!("open from Finder: {error:#}");
        }
    } else {
        open_in_new_window(paths, app_state, cx).detach();
    }
}

/// A new window with the given files as tabs, or one empty document when there are none. Files
/// open as invisible single-file worktrees, as File > Open does; a folder stays visible, so Zed's
/// trust check holds back its own settings (see `confine_folders`). Zed's `open_paths` would
/// make every path visible, and a visible file brings Zed's trust prompt.
fn open_in_new_window(
    paths: Vec<PathBuf>,
    app_state: Arc<AppState>,
    cx: &mut gpui::App,
) -> gpui::Task<anyhow::Result<()>> {
    open_in_new_window_with(paths, false, app_state, cx).0
}

/// [`open_in_new_window`] for the command line's files: a folder or wildcard among them opens
/// its files, a wildcard in sub-folders too when `recursive` (`-r`; CLI-APP-1). The receiver
/// gets the documents the files opened as, once every load has finished, in the order given
/// (`open_paths`'s results, VIEW-OPEN-1 rule 5); a file that did not load has none. It is
/// dropped when no file is opened.
fn open_in_new_window_with(
    paths: Vec<PathBuf>,
    recursive: bool,
    app_state: Arc<AppState>,
    cx: &mut gpui::App,
) -> (
    gpui::Task<anyhow::Result<()>>,
    futures::channel::oneshot::Receiver<Vec<Entity<Editor>>>,
) {
    let (files_tx, files_rx) = futures::channel::oneshot::channel();
    let init = move |workspace: &mut Workspace,
                     window: &mut gpui::Window,
                     cx: &mut gpui::Context<Workspace>| {
        // Before the window's first draw, which comes before the new document's tab
        // (`never_empty` sees the workspace only after that draw).
        workspace
            .active_pane()
            .update(cx, |pane, _| pane.set_should_display_welcome_page(false));
        if paths.is_empty() {
            Editor::new_file(workspace, &NewFile, window, cx);
        } else {
            // VIEW-OPEN-1.2: a path that names no file is asked about once the window is up.
            let handle = window.window_handle();
            let fs = workspace.app_state().fs.clone();
            cx.spawn_in(window, async move |workspace, cx| {
                let paths = command_line::files_to_open(paths, recursive, fs, handle, cx).await;
                workspace.update_in(cx, |workspace, window, cx| {
                    if paths.is_empty() {
                        // Every file was declined: the window keeps "new 1", as with none.
                        if workspace.items(cx).next().is_none() {
                            Editor::new_file(workspace, &NewFile, window, cx);
                        }
                    } else {
                        let options = OpenOptions {
                            visible: Some(OpenVisible::OnlyDirectories),
                            ..Default::default()
                        };
                        let opening = workspace.open_paths(paths, options, None, window, cx);
                        cx.spawn(async move |_, cx| {
                            let mut editors = Vec::new();
                            for item in opening.await.into_iter().flatten().flatten() {
                                if let Some(editor) = cx.update(|cx| item.act_as::<Editor>(cx)) {
                                    editors.push(editor);
                                }
                            }
                            files_tx.send(editors).ok();
                        })
                        .detach();
                    }
                })
            })
            .detach();
        }
    };
    if !commands::launch_flags::hidden(cx) {
        return (
            workspace::open_new(OpenOptions::default(), app_state, cx, init),
            files_rx,
        );
    }
    // Exporting or printing runs hidden (`Notepad_plus_Window.cpp:191-195`): the window is
    // opened with `show` off (`window_options`) and never activated, which would order it front.
    let opening = Workspace::new_local(
        Vec::new(),
        app_state,
        None,
        None,
        Some(Box::new(init)),
        workspace::OpenMode::Add,
        cx,
    );
    (cx.spawn(async move |_| opening.await.map(drop)), files_rx)
}

/// The options of every window Tessera opens: Zed's defaults, targeting the saved display when
/// still connected, not shown in a run that exports or prints (`ShowWindow(_hSelf, SW_HIDE)`,
/// `Notepad_plus_Window.cpp:191-195`).
fn window_options(display: Option<uuid::Uuid>, cx: &mut gpui::App) -> gpui::WindowOptions {
    let display_id = display.and_then(|uuid| {
        cx.displays()
            .into_iter()
            .find(|screen| screen.uuid().ok() == Some(uuid))
            .map(|screen| screen.id())
    });
    gpui::WindowOptions {
        show: !commands::launch_flags::hidden(cx),
        display_id,
        ..Default::default()
    }
}

/// No folder is trusted: a folder's own `.zed/settings.json` and the language servers it names
/// wait, so they cannot turn back on what Tessera's settings turn off (spec R4, R7). Zed creates
/// this store in its `zed` crate, which Tessera does not link; without it Zed trusts every folder.
///
/// No repository is tracked, whatever opened it (a file, Folder as Workspace, a folder from
/// Finder), so Zed's git store runs no `git`: Notepad++ has no git features and Tessera none
/// (07-panels, FAW-GIT-1; ADR 0011).
fn confine_folders(cx: &mut gpui::App) {
    project::trusted_worktrees::init(Default::default(), cx);
    cx.set_global(project::git_store::NoRepositories);
}

/// The folders a run uses (01-architecture.md, Settings location).
#[derive(Debug, PartialEq)]
struct Folders {
    /// Zed's state: never the user's own Zed folders (ADR 0011).
    data: PathBuf,
    /// Notepad++'s settings tree (`config.xml`, `session.xml`, `backup/`, `stylers.xml`,
    /// `themes/`, `shortcuts.xml`, …), every read and write through the settings door.
    settings: PathBuf,
    /// The plugins (PLUG-DIR-1).
    plugins: PathBuf,
    /// Notepad++'s "Invalid directory" message, when `-settingsDir=` named no folder.
    invalid_settings_dir: Option<String>,
}

/// The folders for `TESSERA_DATA_DIR` (`data_env`), the home folder and `-settingsDir=`.
///
/// Tessera's folder holds Zed's state in `zed` and is Notepad++'s settings tree; a throwaway
/// `TESSERA_DATA_DIR` holds Zed's state and that tree in its `npp` folder, so a test run never
/// touches the user's files. `-settingsDir=` is the settings tree for the whole run when it is a
/// folder (`Parameters.cpp:1405-1423`: `_userPath`, and `_sessionPath` with it, so every file of
/// the tree and the default backup folder, `Buffer.cpp:1314`); a missing path, or one that is no
/// folder, gets Notepad++'s message and the default tree (`:1410-1417`). Only existence is
/// checked, as `doesDirectoryExist` does: a folder Tessera cannot write is still used, and each
/// write that fails says so as it does for the default folder. The path is resolved once, so
/// that the settings door, which refuses a link on its path, opens the folder a link such as
/// `/tmp` names. Zed's state and the plugins stay put: Notepad++'s plugins are in its install
/// folder and their `Config` under `%APPDATA%`, both set before `-settingsDir` is read and not
/// moved by it (`:1333-1365`).
fn folders(data_env: Option<PathBuf>, home: &Path, settings_dir: Option<&str>) -> Folders {
    let (data, default) = match data_env {
        Some(dir) => (dir.clone(), dir.join("npp")),
        None => {
            let tessera = home.join("Library/Application Support/Tessera");
            (tessera.join("zed"), tessera)
        }
    };
    let plugins = default.join("plugins");
    let (settings, invalid_settings_dir) = match settings_dir {
        None => (default, None),
        Some(given) => {
            let folder = std::fs::metadata(given)
                .ok()
                .filter(|meta| meta.is_dir())
                .and_then(|_| std::fs::canonicalize(given).ok());
            match folder {
                Some(folder) => (folder, None),
                None => (
                    default,
                    Some(npp_core::command_line::invalid_settings_dir(given)),
                ),
            }
        }
    };
    Folders {
        data,
        settings,
        plugins,
        invalid_settings_dir,
    }
}

/// Notepad++'s "Invalid directory" message box (`Parameters.cpp:1410-1417`), in the first window.
struct InvalidSettingsDir(String);

impl gpui::Global for InvalidSettingsDir {}

fn show_invalid_settings_dir(window: &mut Window, cx: &mut gpui::App) {
    let Some(InvalidSettingsDir(message)) = cx.try_global::<InvalidSettingsDir>() else {
        return;
    };
    let message = message.clone();
    cx.remove_global::<InvalidSettingsDir>();
    let answer = window.prompt(
        PromptLevel::Warning,
        "Invalid directory",
        Some(&message),
        &["OK"],
        cx,
    );
    cx.background_spawn(answer).detach();
}

/// Defense in depth: Zed's git store tracks no repository, but should any other path start
/// `git`, it never fetches the objects a partial clone left out from its remote (ADR 0011).
fn forbid_git_lazy_fetch() {
    // SAFETY: called before any thread starts, so nothing reads or writes the environment
    // concurrently.
    unsafe { std::env::set_var("GIT_NO_LAZY_FETCH", "1") };
}

/// MAC-FD-1 (12-macos-integration.md): launchd starts an app with a soft limit of 256 open
/// files; this raises it as Zed's own `main` does (`crates/zed/src/main.rs:303`).
fn raise_open_file_limit() {
    if let Err(error) = util::increase_open_file_limit() {
        log::warn!("the open-file limit was not raised: {error:#}");
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    /// MAC-FD-1: launchd starts an app with a soft limit of 256 open files, and startup raises
    /// it. The limit belongs to the process, and lowering it here would starve the tests running
    /// beside this one, so the check runs in a child: this test binary, this test alone.
    #[test]
    fn startup_raises_the_open_file_limit() {
        const CHILD: &str = "TESSERA_TEST_OPEN_FILE_LIMIT";
        if std::env::var_os(CHILD).is_none() {
            let child = std::process::Command::new(std::env::current_exe().expect("test binary"))
                .args([
                    "tests::startup_raises_the_open_file_limit",
                    "--exact",
                    "--test-threads=1",
                ])
                .env(CHILD, "1")
                .output()
                .expect("the child runs");
            let stdout = String::from_utf8_lossy(&child.stdout);
            assert!(
                child.status.success() && stdout.contains("1 passed"),
                "{stdout}{}",
                String::from_utf8_lossy(&child.stderr)
            );
            return;
        }
        let limit = || {
            let mut limit = libc::rlimit {
                rlim_cur: 0,
                rlim_max: 0,
            };
            // SAFETY: `limit` is a valid `rlimit` for the call to fill.
            let got = unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) };
            assert_eq!(got, 0);
            limit
        };
        let mut lowered = limit();
        lowered.rlim_cur = 256;
        // SAFETY: `lowered` is a valid `rlimit`; only this child process is affected.
        assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &lowered) }, 0);
        super::raise_open_file_limit();
        let raised = limit();
        assert!(
            raised.rlim_cur >= lowered.rlim_max.min(10_240),
            "soft limit {} after startup, hard limit {}",
            raised.rlim_cur,
            raised.rlim_max
        );
    }

    use settings::SettingsContent;

    use super::TESSERA_SETTINGS;

    /// Points Zed's folders at one temporary folder for this test process, before anything reads
    /// them: Zed creates its telemetry log as it starts, and the user's own Zed folders are never
    /// written (spec R1). Every test that starts Zed code calls this first.
    pub(crate) fn isolate_zed_folders() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            let folder = tempfile::tempdir().expect("temporary folder").keep();
            paths::set_custom_data_dir(&folder.to_string_lossy());
        });
    }

    /// `-settingsDir=` names the settings tree for the run when it is a folder, resolved to its
    /// real path for the settings door; Zed's state and the plugins stay with the default tree
    /// (`Parameters.cpp:1333-1365`, `:1405-1423`). A missing path or a file gets Notepad++'s
    /// "Invalid directory" message and the default tree; an empty or absent one is no change.
    #[test]
    fn settings_dir_moves_the_settings_tree_for_the_run() {
        use super::{Folders, folders};
        let scratch = tempfile::tempdir().expect("temporary folder");
        let real = scratch.path().canonicalize().expect("real");
        let home = real.join("home");
        let chosen = real.join("chosen settings");
        std::fs::create_dir(&chosen).expect("folder");
        let a_file = real.join("file");
        std::fs::write(&a_file, b"x").expect("file");
        let tessera = home.join("Library/Application Support/Tessera");
        let default = Folders {
            data: tessera.join("zed"),
            settings: tessera.clone(),
            plugins: tessera.join("plugins"),
            invalid_settings_dir: None,
        };
        assert_eq!(folders(None, &home, None), default);
        let moved = folders(None, &home, chosen.to_str());
        assert_eq!(
            moved,
            Folders {
                settings: chosen.clone(),
                ..default
            }
        );
        // A link on the path (`/tmp` on macOS) is resolved; the door refuses links.
        let link = real.join("link");
        std::os::unix::fs::symlink(&chosen, &link).expect("link");
        assert_eq!(folders(None, &home, link.to_str()).settings, chosen);
        for bad in [real.join("missing"), a_file] {
            let given = bad.to_str().expect("utf-8");
            let ignored = folders(None, &home, Some(given));
            assert_eq!(ignored.settings, tessera, "{given}");
            assert_eq!(
                ignored.invalid_settings_dir,
                Some(npp_core::command_line::invalid_settings_dir(given))
            );
        }
        // A throwaway `TESSERA_DATA_DIR` keeps Zed's state and the plugins.
        let throwaway = real.join("data");
        let under = folders(Some(throwaway.clone()), &home, chosen.to_str());
        assert_eq!(under.data, throwaway);
        assert_eq!(under.plugins, throwaway.join("npp/plugins"));
        assert_eq!(under.settings, chosen);
    }

    /// The "Invalid directory" message shows in the first window, once.
    #[gpui::test]
    async fn an_invalid_settings_dir_is_said_in_the_first_window(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.set_global(super::InvalidSettingsDir("the message".into())));
        let window = cx.add_empty_window();
        window.update(super::show_invalid_settings_dir);
        let (title, detail) = window.pending_prompt().expect("a prompt");
        assert_eq!(title, "Invalid directory");
        assert_eq!(detail, "the message");
        window.simulate_prompt_answer("OK");
        window.update(super::show_invalid_settings_dir);
        assert!(window.pending_prompt().is_none(), "said once");
    }

    /// Every key Tessera sets survives a round trip through Zed's own settings type. Serde ignores
    /// a key it does not know, so a misspelled one would otherwise vanish without an error.
    #[test]
    fn every_tessera_setting_is_a_key_zed_reads() {
        fn missing(
            set: &serde_json::Value,
            read: &serde_json::Value,
            at: &str,
            out: &mut Vec<String>,
        ) {
            let Some(set) = set.as_object() else { return };
            for (key, value) in set {
                let path = format!("{at}/{key}");
                match read.get(key) {
                    None | Some(serde_json::Value::Null) => out.push(path),
                    Some(read) => missing(value, read, &path, out),
                }
            }
        }
        let set: serde_json::Value = serde_json::from_str(TESSERA_SETTINGS).expect("valid JSON");
        let content: SettingsContent =
            serde_json::from_str(TESSERA_SETTINGS).expect("Zed accepts Tessera's settings");
        let read = serde_json::to_value(&content).expect("serializable");
        let mut out = Vec::new();
        missing(&set, &read, "", &mut out);
        assert!(out.is_empty(), "keys Zed does not read: {out:?}");
    }

    #[test]
    fn tessera_settings_keep_the_quit_prompt() {
        let content: SettingsContent =
            serde_json::from_str(TESSERA_SETTINGS).expect("Zed accepts Tessera's settings");
        let session = content.session.expect("session");
        assert_eq!(session.restore_unsaved_buffers, Some(false));
    }

    /// Zed closes brackets, quotes and JSX tags as they are typed, and wraps a selection in them;
    /// Notepad++ does neither unless `auto-insert` asks (EDIT-PAIR-1, every pair off by default,
    /// `Parameters.h:654-661`), and Tessera performs that itself (`autocomplete::auto_insert`).
    #[test]
    fn zed_closes_no_bracket_quote_or_tag() {
        let content: SettingsContent =
            serde_json::from_str(TESSERA_SETTINGS).expect("Zed accepts Tessera's settings");
        let defaults = content.project.all_languages.defaults;
        assert_eq!(defaults.use_autoclose, Some(false));
        assert_eq!(defaults.use_auto_surround, Some(false));
        let jsx = serde_json::to_value(&defaults.jsx_tag_auto_close).expect("serializable");
        assert_eq!(jsx["enabled"], serde_json::Value::Bool(false));
    }

    /// Whitespace is hidden until View > Show Symbol > Show Space and Tab, as in Notepad++
    /// (ScintillaEditView.h:420, SCWS_INVISIBLE by default). Zed shows it in selections.
    #[test]
    fn whitespace_is_hidden_by_default() {
        let content: SettingsContent =
            serde_json::from_str(TESSERA_SETTINGS).expect("Zed accepts Tessera's settings");
        assert_eq!(
            content.project.all_languages.defaults.show_whitespaces,
            Some(settings::ShowWhitespaceSetting::None)
        );
    }

    /// Notepad++ saves the bytes it holds: no trailing whitespace is trimmed and no final newline
    /// is added on save (spec R4). Zed does both by default.
    #[test]
    fn saving_keeps_trailing_whitespace_and_a_missing_final_newline() {
        let content: SettingsContent =
            serde_json::from_str(TESSERA_SETTINGS).expect("Zed accepts Tessera's settings");
        let defaults = content.project.all_languages.defaults;
        assert_eq!(defaults.remove_trailing_whitespace_on_save, Some(false));
        assert_eq!(defaults.ensure_final_newline_on_save, Some(false));
    }

    /// Zed's telemetry log is created at every launch, telemetry on or off; it must land in
    /// Tessera's folder, not truncate Zed's own `~/Library/Logs/Zed/telemetry.log`
    /// (vendor/zed/paths, docs/spec/portability-ledger.csv).
    #[test]
    fn zed_logs_stay_in_tesseras_data_folder() {
        isolate_zed_folders();
        let log = client::telemetry::Telemetry::log_file_path();
        assert!(
            log.starts_with(paths::data_dir()),
            "{log:?} is outside {:?}",
            paths::data_dir()
        );
    }

    #[test]
    fn files_finder_sent_before_launch_are_opened_at_launch() {
        let (tx, mut rx) = futures::channel::mpsc::unbounded();
        tx.unbounded_send(vec![PathBuf::from("/f/b.txt")])
            .expect("queued");
        tx.unbounded_send(vec![PathBuf::from("/f/c.txt")])
            .expect("queued");
        let paths = super::with_queued_opens(vec![PathBuf::from("/f/a.txt")], &mut rx);
        assert_eq!(
            paths,
            ["/f/a.txt", "/f/b.txt", "/f/c.txt"].map(PathBuf::from)
        );
        // Later requests still reach the running app.
        tx.unbounded_send(vec![PathBuf::from("/f/d.txt")])
            .expect("queued");
        assert_eq!(rx.try_recv().ok(), Some(vec![PathBuf::from("/f/d.txt")]));
    }

    /// A launch opens a file as a tab without Zed's trust prompt, and a folder's own settings
    /// wait for trust instead of overriding Tessera's (spec R1, R4, R7).
    #[gpui::test]
    async fn launch_opens_files_as_tabs_and_holds_back_a_folders_settings(
        cx: &mut gpui::TestAppContext,
    ) {
        use workspace::MultiWorkspace;
        isolate_zed_folders();

        let app_state = cx.update(|cx| {
            let app_state = workspace::AppState::test(cx);
            editor::init(cx);
            workspace::init(app_state.clone(), cx);
            project_panel::init(cx);
            super::confine_folders(cx);
            app_state
        });
        let fs = app_state.fs.as_fake();
        fs.insert_tree("/f", serde_json::json!({ "a.txt": "alpha  \n" }))
            .await;
        fs.insert_tree(
            "/dir",
            serde_json::json!({
                ".zed": { "settings.json": r#"{ "remove_trailing_whitespace_on_save": true }"# },
                "b.txt": "beta",
            }),
        )
        .await;
        let paths = vec![PathBuf::from("/f/a.txt"), PathBuf::from("/dir")];
        cx.update(|cx| super::open_in_new_window(paths, app_state.clone(), cx))
            .await
            .expect("opened");
        cx.run_until_parked();

        let window = cx
            .update(|cx| cx.windows()[0].downcast::<MultiWorkspace>())
            .expect("a workspace window");
        window
            .read_with(cx, |multi, cx| {
                let workspace = multi.workspace().read(cx);
                assert_eq!(workspace.items(cx).count(), 1, "a.txt is the one tab");
                let store = cx.global::<settings::SettingsStore>();
                let mut seen = Vec::new();
                for worktree in workspace.project().read(cx).worktrees(cx) {
                    let worktree = worktree.read(cx);
                    let path = worktree.abs_path().to_path_buf();
                    let visible = worktree.is_visible();
                    let local = store.local_settings(worktree.id()).count();
                    seen.push((path, visible, local));
                }
                seen.sort();
                assert_eq!(
                    seen,
                    [
                        (PathBuf::from("/dir"), true, 0),
                        (PathBuf::from("/f/a.txt"), false, 0),
                    ]
                );
            })
            .expect("window");
    }

    /// A file Tessera cannot read opens as Zed's error tab, which names the failure and has no text
    /// to save over the file. Runs on Tessera's own file system, `TesseraFs` over `RealFs`.
    #[gpui::test]
    async fn an_unreadable_file_opens_as_an_error_tab(cx: &mut gpui::TestAppContext) {
        use std::os::unix::fs::PermissionsExt as _;
        use workspace::{MultiWorkspace, invalid_item_view::InvalidItemView};

        let folder = tempfile::tempdir().expect("temporary folder");
        let locked = folder.path().join("locked.txt");
        std::fs::write(&locked, "secret").expect("write");
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).expect("chmod");
        let app_state = real_app_state(cx);
        cx.update(|cx| super::open_in_new_window(vec![locked.clone()], app_state, cx))
            .await
            .expect("window");
        let window = cx
            .update(|cx| cx.windows()[0].downcast::<MultiWorkspace>())
            .expect("a workspace window");
        let mut kinds = Vec::new();
        for _ in 0..200 {
            cx.run_until_parked();
            kinds = window
                .read_with(cx, |multi, cx| {
                    multi
                        .workspace()
                        .read(cx)
                        .items(cx)
                        .map(|item| {
                            let error_tab = item.downcast::<InvalidItemView>().is_some();
                            let editor = item.act_as::<editor::Editor>(cx).is_some();
                            (error_tab, editor)
                        })
                        .collect::<Vec<_>>()
                })
                .expect("window");
            if !kinds.is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o600)).expect("chmod");
        assert_eq!(kinds, [(true, false)], "one error tab, no editor");
    }

    /// A launch of `paths` in a new window, as `main` does, with Zed's welcome pages counted as
    /// they are made. Returns once the window holds a tab.
    async fn launch(
        paths: Vec<PathBuf>,
        cx: &mut gpui::TestAppContext,
    ) -> (
        gpui::WindowHandle<workspace::MultiWorkspace>,
        std::rc::Rc<std::cell::Cell<usize>>,
    ) {
        let app_state = real_app_state(cx);
        let welcome_pages = std::rc::Rc::new(std::cell::Cell::new(0));
        let count = welcome_pages.clone();
        cx.update(|cx| {
            cx.observe_new(move |_: &mut workspace::welcome::WelcomePage, _, _| {
                count.set(count.get() + 1)
            })
            .detach()
        });
        cx.update(|cx| super::open_in_new_window(paths, app_state, cx))
            .await
            .expect("window");
        let window = cx
            .update(|cx| cx.windows()[0].downcast::<workspace::MultiWorkspace>())
            .expect("a workspace window");
        for _ in 0..200 {
            cx.run_until_parked();
            let tabs = window
                .read_with(cx, |multi, cx| multi.workspace().read(cx).items(cx).count())
                .expect("window");
            if tabs > 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        (window, welcome_pages)
    }

    /// Every tab of the window, after drawing it: each one's editor and whether it is untitled.
    fn tabs(
        window: gpui::WindowHandle<workspace::MultiWorkspace>,
        cx: &mut gpui::VisualTestContext,
    ) -> Vec<(gpui::Entity<editor::Editor>, bool)> {
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        window
            .read_with(cx, |multi, cx| {
                multi
                    .workspace()
                    .read(cx)
                    .items(cx)
                    .map(|item| {
                        let editor = item.act_as::<editor::Editor>(cx).expect("an editor");
                        (editor, item.project_path(cx).is_none())
                    })
                    .collect()
            })
            .expect("window")
    }

    /// File › Close, as its menu item sends it.
    fn close_active_tab(cx: &mut gpui::VisualTestContext) {
        cx.dispatch_action(crate::find::tests::command("IDM_FILE_CLOSE"));
        cx.run_until_parked();
    }

    /// A launch with no file shows one untitled document (R1), never Zed's welcome page.
    #[gpui::test]
    async fn launch_without_files_shows_one_untitled_tab(cx: &mut gpui::TestAppContext) {
        let (window, welcome_pages) = launch(Vec::new(), cx).await;
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        let tabs = tabs(window, cx);
        assert_eq!(tabs.len(), 1);
        assert!(tabs[0].1, "untitled");
        assert_eq!(welcome_pages.get(), 0, "no welcome page");
    }

    /// Notepad++ never leaves a view empty: closing its only document puts a new empty one in
    /// its place (`Notepad_plus::removeBufferFromView`, Notepad_plus.cpp:4984-4992). Zed would
    /// show its welcome page in the empty pane (pane.rs:4668).
    #[gpui::test]
    async fn closing_the_only_file_leaves_a_new_untitled_tab(cx: &mut gpui::TestAppContext) {
        let folder = tempfile::tempdir().expect("temporary folder");
        let file = folder.path().join("a.txt");
        std::fs::write(&file, "text\n").expect("write");
        let (window, welcome_pages) = launch(vec![file], cx).await;
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        let before = tabs(window, cx);
        assert_eq!(before.len(), 1);
        assert!(!before[0].1, "the file's tab");
        close_active_tab(cx);
        let after = tabs(window, cx);
        assert_eq!(after.len(), 1, "one tab");
        assert!(after[0].1, "untitled");
        assert_eq!(welcome_pages.get(), 0, "no welcome page");
    }

    /// `TabBar quitOnEmpty` (`NppIO.cpp:957-964`; VIEW-TABBAR-1): closing the window's last
    /// document sends File > Exit, which runs Tessera's quit sequence; with it off, nothing quits.
    #[gpui::test]
    async fn closing_the_last_document_quits_when_config_says(cx: &mut gpui::TestAppContext) {
        let folder = tempfile::tempdir().expect("temporary folder");
        let file = folder.path().join("a.txt");
        std::fs::write(&file, "text\n").expect("write");
        let (window, _) = launch(vec![file], cx).await;
        let quits = std::rc::Rc::new(std::cell::Cell::new(0));
        let count = quits.clone();
        cx.update(|cx| {
            cx.on_action(move |_: &crate::menus::Quit, _| count.set(count.get() + 1));
        });
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        close_active_tab(cx);
        cx.run_until_parked();
        assert_eq!(quits.get(), 0, "off: no quit");
        cx.update(|_, cx| {
            gpui::BorrowAppContext::update_global::<crate::preferences::Preferences, _>(
                cx,
                |preferences, _| assert!(preferences.change("TabBar", Some("quitOnEmpty"), "yes")),
            )
        });
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("window");
        // b.txt takes the clean "new 1"'s tab (VIEW-OPEN-1 rule 3), c.txt opens beside it.
        for name in ["b.txt", "c.txt"] {
            let other = folder.path().join(name);
            std::fs::write(&other, "b\n").expect("write");
            workspace
                .update_in(cx, |workspace, window, cx| {
                    workspace.open_abs_path(other, Default::default(), window, cx)
                })
                .await
                .expect("opens");
        }
        close_active_tab(cx);
        cx.run_until_parked();
        assert_eq!(quits.get(), 0, "another document is still open");
        close_active_tab(cx);
        cx.run_until_parked();
        assert_eq!(quits.get(), 1, "the last one closed: File > Exit");
    }

    /// `TabBar quitOnEmpty` with two windows: each window is a Notepad++ instance, so closing the
    /// last document of one that is not the last window closes that window and quits nothing
    /// (`NppIO.cpp:957-964` exits only its own instance); the last window's last document then
    /// sends File > Exit.
    #[gpui::test]
    async fn closing_the_last_document_of_one_of_two_windows_closes_that_window(
        cx: &mut gpui::TestAppContext,
    ) {
        let folder = tempfile::tempdir().expect("temporary folder");
        let [first, second] = ["a.txt", "b.txt"].map(|name| {
            let file = folder.path().join(name);
            std::fs::write(&file, "text\n").expect("write");
            file
        });
        let (window, _) = launch(vec![first], cx).await;
        let quits = std::rc::Rc::new(std::cell::Cell::new(0));
        let count = quits.clone();
        cx.update(|cx| {
            cx.on_action(move |_: &crate::menus::Quit, _| count.set(count.get() + 1));
            gpui::BorrowAppContext::update_global::<crate::preferences::Preferences, _>(
                cx,
                |preferences, _| assert!(preferences.change("TabBar", Some("quitOnEmpty"), "yes")),
            );
        });
        let app_state = cx.update(|cx| workspace::AppState::global(cx));
        cx.update(|cx| super::open_in_new_window(vec![second], app_state, cx))
            .await
            .expect("a second window");
        let windows = |cx: &mut gpui::TestAppContext| {
            cx.update(|cx| {
                cx.windows()
                    .into_iter()
                    .filter_map(|window| window.downcast::<workspace::MultiWorkspace>())
                    .collect::<Vec<_>>()
            })
        };
        let other = *windows(cx)
            .iter()
            .find(|other| **other != window)
            .expect("the second window");
        for _ in 0..200 {
            cx.run_until_parked();
            let tabs = other
                .read_with(cx, |multi, cx| multi.workspace().read(cx).items(cx).count())
                .expect("window");
            if tabs > 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        {
            let cx = &mut gpui::VisualTestContext::from_window(other.into(), cx);
            close_active_tab(cx);
            cx.run_until_parked();
        }
        assert_eq!(quits.get(), 0, "not the last window: no quit");
        assert_eq!(windows(cx), [window], "its window closed");

        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        close_active_tab(cx);
        cx.run_until_parked();
        assert_eq!(
            quits.get(),
            1,
            "the last window's last document: File > Exit"
        );
    }

    /// The only tab of a view cannot be closed when it is a clean untitled document
    /// (`Notepad_plus::removeBufferFromView`, Notepad_plus.cpp:4972-4980; VIEW-CLOSE-1 rule 4):
    /// the same document stays, whether File > Close or the tab's close button asks.
    #[gpui::test]
    async fn closing_the_only_clean_untitled_tab_does_nothing(cx: &mut gpui::TestAppContext) {
        let (window, welcome_pages) = launch(Vec::new(), cx).await;
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        let before = tabs(window, cx);
        assert_eq!(before.len(), 1);
        close_active_tab(cx);
        assert_eq!(tabs(window, cx), before, "Close keeps the document");
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("window");
        let item = before[0].0.entity_id();
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.active_pane().update(cx, |pane, cx| {
                pane.close_item_by_id(item, workspace::SaveIntent::Close, window, cx)
                    .detach()
            })
        });
        assert_eq!(tabs(window, cx), before, "the close button keeps it");
        assert_eq!(welcome_pages.get(), 0, "no welcome page");
    }

    /// Only Tessera's own untitled document stays when closed (rule 4 needs an untitled buffer,
    /// Notepad_plus.cpp:4972-4980). Zed's tab for a file that cannot be opened has no path and is
    /// never dirty either, yet it closes, and a new untitled document takes its place (rule 6).
    #[gpui::test]
    async fn closing_an_only_error_tab_leaves_a_new_untitled_tab(cx: &mut gpui::TestAppContext) {
        use std::os::unix::fs::PermissionsExt as _;
        let folder = tempfile::tempdir().expect("temporary folder");
        let locked = folder.path().join("locked.txt");
        std::fs::write(&locked, "secret").expect("write");
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).expect("chmod");
        let (window, welcome_pages) = launch(vec![locked.clone()], cx).await;
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o600)).expect("chmod");
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        let kinds = |cx: &mut gpui::VisualTestContext| {
            window
                .read_with(cx, |multi, cx| {
                    multi
                        .workspace()
                        .read(cx)
                        .items(cx)
                        .map(|item| {
                            let error = item
                                .downcast::<workspace::invalid_item_view::InvalidItemView>()
                                .is_some();
                            (error, item.act_as::<editor::Editor>(cx).is_some())
                        })
                        .collect::<Vec<_>>()
                })
                .expect("window")
        };
        assert_eq!(kinds(cx), [(true, false)], "the error tab");
        close_active_tab(cx);
        cx.run_until_parked();
        assert_eq!(kinds(cx), [(false, true)], "a new untitled editor");
        assert_eq!(welcome_pages.get(), 0, "no welcome page");
    }

    /// A window from Zed's New Window (cmd-shift-n in Zed's keymap) has one untitled tab and never
    /// draws the welcome page, not even on its first frame.
    #[gpui::test]
    async fn new_window_shows_one_untitled_tab(cx: &mut gpui::TestAppContext) {
        let (first, welcome_pages) = launch(Vec::new(), cx).await;
        cx.update(|cx| cx.dispatch_action(&workspace::NewWindow));
        let mut windows = Vec::new();
        for _ in 0..200 {
            cx.run_until_parked();
            windows = cx.update(|cx| {
                cx.windows()
                    .into_iter()
                    .filter_map(|window| window.downcast::<workspace::MultiWorkspace>())
                    .collect::<Vec<_>>()
            });
            if windows.len() == 2 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(windows.len(), 2, "a second window");
        let window = windows
            .into_iter()
            .find(|window| window.window_id() != first.window_id())
            .expect("the new window");
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        let tabs = tabs(window, cx);
        assert_eq!(tabs.len(), 1);
        assert!(tabs[0].1, "untitled");
        assert_eq!(welcome_pages.get(), 0, "no welcome page");
    }

    /// `-export=functionList` and `-quickPrint` run hidden (`ShowWindow(_hSelf, SW_HIDE)`,
    /// `Notepad_plus_Window.cpp:191-195`): the first window is never shown nor made key; another
    /// run's window is.
    #[gpui::test]
    async fn an_export_or_print_run_opens_its_window_hidden(cx: &mut gpui::TestAppContext) {
        let app_state = real_app_state(cx);
        let folder = tempfile::tempdir().expect("folder");
        let path = folder.path().canonicalize().expect("real").join("a.py");
        std::fs::write(&path, b"def f():\n    pass\n").expect("file");
        let file = path.to_string_lossy().into_owned();
        let shown = |args: &[&str], cx: &mut gpui::TestAppContext| {
            let line = npp_core::command_line::parse(args.iter().map(|arg| arg.to_string()));
            cx.update(|cx| {
                crate::commands::launch_flags::init(&line, std::time::Instant::now(), None, cx);
                super::window_options(None, cx).show
            })
        };
        assert!(shown(&[&file], cx));
        assert!(!shown(&["-quickPrint", &file], cx));
        assert!(!shown(&["-export=functionList", &file], cx));
        let opening = cx.update(|cx| {
            super::open_in_new_window_with(vec![path.clone()], false, app_state.clone(), cx).0
        });
        opening.await.expect("window");
        cx.run_until_parked();
        assert_eq!(cx.update(|cx| cx.windows().len()), 1);
        assert!(
            cx.update(|cx| cx.active_window()).is_none(),
            "the hidden window is not activated"
        );
    }

    /// Tessera's app state on its own file system, `TesseraFs` over `RealFs`, with the
    /// workspace, its menus and the trust store set up as `main` does.
    pub(crate) fn real_app_state(
        cx: &mut gpui::TestAppContext,
    ) -> std::sync::Arc<workspace::AppState> {
        use gpui::BorrowAppContext as _;
        use std::sync::Arc;
        use workspace::{AppState, Workspace};

        isolate_zed_folders();
        cx.executor().allow_parking();
        cx.update(|cx| {
            let test = AppState::test(cx);
            cx.update_global::<settings::SettingsStore, _>(|store, cx| {
                let result = store.set_global_settings(TESSERA_SETTINGS, cx);
                assert!(result.parse_error().is_none(), "Tessera's settings parse");
            });
            let real = ::fs::RealFs::new(None, cx.background_executor().clone());
            let tessera_fs = crate::fs::TesseraFs::new(real, cx.background_executor().clone());
            crate::documents::init(tessera_fs.documents(), cx);
            // By its real path: the settings door refuses `/var`, a link.
            let settings = tempfile::tempdir()
                .expect("settings folder")
                .keep()
                .canonicalize()
                .expect("real");
            crate::highlight::init(
                tessera_fs.documents(),
                test.languages.clone(),
                crate::themes::init(&settings, cx),
                cx,
            );
            crate::preferences::init(cx);
            crate::user_shortcuts::init(cx);
            crate::spotlight::init(cx);
            crate::localization::init(cx);
            crate::context_menu::init(cx);
            crate::autocomplete::init(cx);
            tessera_fs.install(cx);
            cx.set_global(tessera_fs.refused_save());
            let fs: Arc<dyn ::fs::Fs> = Arc::new(tessera_fs);
            let app_state = Arc::new(AppState {
                fs,
                languages: test.languages.clone(),
                client: test.client.clone(),
                user_store: test.user_store.clone(),
                workspace_store: test.workspace_store.clone(),
                build_window_options: test.build_window_options,
                managed_resources: test.managed_resources.clone(),
                session: test.session.clone(),
            });
            editor::init(cx);
            crate::marks::init(cx);
            crate::links::init(cx);
            workspace::init(app_state.clone(), cx);
            AppState::set_global(app_state.clone(), cx);
            super::confine_folders(cx);
            super::close_windows(cx);
            super::never_empty(cx);
            cx.observe_new(|workspace: &mut Workspace, window, cx| {
                crate::menus::register(workspace);
                crate::commands::words::register(workspace);
                if let Some(window) = window {
                    crate::highlight::add_status_item(workspace, window, cx);
                    crate::documents::add_status_item(workspace, window, cx);
                    crate::results::register(workspace, window, cx);
                    crate::incremental::register(workspace, window, cx);
                    crate::panels::register(workspace, window, cx);
                    crate::recent::watch(workspace, window, cx);
                    crate::toolbar::register(workspace, window, cx);
                }
            })
            .detach();
            crate::commands::init(cx);
            app_state
        })
    }

    /// Opens `a.txt` and `b.txt` from a temporary folder in a new window, types into both, then
    /// replaces `b.txt` on disk with another file, so saving `b.txt` is refused (K1).
    async fn edits_and_replaced_files(
        cx: &mut gpui::TestAppContext,
        names: &[&str],
        replaced: &[&str],
    ) -> (
        tempfile::TempDir,
        gpui::WindowHandle<workspace::MultiWorkspace>,
    ) {
        let app_state = real_app_state(cx);
        let folder = tempfile::tempdir().expect("temporary folder");
        let paths: Vec<_> = names.iter().map(|name| folder.path().join(name)).collect();
        for path in &paths {
            std::fs::write(path, "a\n").expect("write");
        }
        cx.update(|cx| super::open_in_new_window(paths.clone(), app_state, cx))
            .await
            .expect("window");
        let window = cx
            .update(|cx| cx.windows()[0].downcast::<workspace::MultiWorkspace>())
            .expect("a workspace window");
        let mut editors = Vec::new();
        for _ in 0..200 {
            cx.run_until_parked();
            editors = window
                .read_with(cx, |multi, cx| {
                    multi
                        .workspace()
                        .read(cx)
                        .items(cx)
                        .filter_map(|item| item.act_as::<editor::Editor>(cx))
                        .collect::<Vec<_>>()
                })
                .expect("window");
            if editors.len() == names.len() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(editors.len(), names.len(), "every file open");
        for editor in editors {
            window
                .update(cx, |_, window, cx| {
                    editor.update(cx, |editor, cx| editor.insert("x", window, cx));
                })
                .expect("window");
        }
        for name in replaced {
            let replacement = folder.path().join("replacement.new");
            std::fs::write(&replacement, "other\n").expect("write replacement");
            std::fs::rename(&replacement, folder.path().join(name)).expect("replace");
        }
        (folder, window)
    }

    /// Answers each prompt in turn: `Overwrite` for Zed's "changed on disk" question, `answer`
    /// for any other question, and stops at "Failed to save", whose detail it returns.
    fn failed_save_after(cx: &mut gpui::VisualTestContext, answer: &str) -> Option<String> {
        for _ in 0..400 {
            cx.run_until_parked();
            if let Some((message, detail)) = cx.pending_prompt() {
                if message.contains("save all modified documents") {
                    cx.simulate_prompt_answer("Yes");
                    continue;
                }
                if message == "Failed to save" {
                    cx.simulate_prompt_answer("OK");
                    return Some(detail);
                }
                let button =
                    if message.contains("changed on disk") || detail.contains("changed on disk") {
                        "Overwrite"
                    } else {
                        answer
                    };
                cx.simulate_prompt_answer(button);
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        None
    }

    /// Save All saves every document it can, past the ones it cannot, and names each refused file,
    /// as Notepad++'s `fileSaveAll` saves every tab in turn (NppIO.cpp:1972-1988).
    #[gpui::test]
    async fn save_all_saves_past_refusals_and_names_each(cx: &mut gpui::TestAppContext) {
        let (folder, window) =
            edits_and_replaced_files(cx, &["a.txt", "b.txt", "c.txt"], &["a.txt", "b.txt"]).await;
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        window
            .update(cx, |multi, window, cx| {
                multi.workspace().update(cx, |workspace, cx| {
                    crate::menus::save_all(workspace, &crate::menus::SaveAllDocuments, window, cx)
                });
            })
            .expect("window");
        let named = failed_save_after(cx, "Cancel");
        let read = |name: &str| std::fs::read(folder.path().join(name)).expect("read");
        assert_eq!(
            read("c.txt"),
            b"xa\n",
            "the saveable document after the refusals is saved"
        );
        assert_eq!(read("a.txt"), b"other\n");
        assert_eq!(read("b.txt"), b"other\n");
        let named = named.expect("a prompt names the refused saves");
        assert!(
            named.contains("a.txt") && named.contains("b.txt"),
            "{named}"
        );
    }

    /// Quit with Save chosen for a file that was replaced: the app stays and names the refusal.
    #[gpui::test]
    async fn quit_names_a_save_it_refused(cx: &mut gpui::TestAppContext) {
        let (folder, window) = edits_and_replaced_files(cx, &["a.txt", "b.txt"], &["b.txt"]).await;
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        cx.update(|_, cx| crate::menus::quit(&crate::menus::Quit, cx));
        let named = failed_save_after(cx, "Yes");
        assert_eq!(
            std::fs::read(folder.path().join("b.txt")).expect("b"),
            b"other\n"
        );
        let named = named.expect("a prompt names the refused save");
        assert!(named.contains("b.txt"), "{named}");
    }

    /// A window that is not the last closes as a Notepad++ instance exits (`fileCloseAll`,
    /// `NppIO.cpp:1204-1400`, from `WM_CLOSE`, `NppBigSwitch.cpp:2964`): one unsaved document is
    /// asked `Save file "<path>" ?` with Yes, No and Cancel only (`doSaveOrNot`,
    /// `Notepad_plus.cpp:2585-2629`), never Zed's question. Cancel, or the question left
    /// unanswered, keeps the window and its edit (`NppIO.cpp:1264`); No closes it with the file
    /// as it was; Yes saves, then closes it. The other window stays.
    #[gpui::test]
    async fn closing_a_window_asks_notepad_s_question(cx: &mut gpui::TestAppContext) {
        let (_a_folder, _a, _a_window, _a_buffer) = one_document("a.txt", b"a\n", cx).await;
        let (_b_folder, b, b_window, b_buffer) = another_window("b.txt", b"b\n", cx).await;
        let (_c_folder, c, c_window, c_buffer) = another_window("c.txt", b"c\n", cx).await;
        for buffer in [&b_buffer, &c_buffer] {
            buffer.update(cx, |buffer, cx| buffer.edit([(0..0, "x")], None, cx));
        }
        let close = |window: gpui::WindowHandle<workspace::MultiWorkspace>,
                     cx: &mut gpui::TestAppContext| {
            let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
            visual.simulate_close();
            visual.run_until_parked();
        };
        let windows = |cx: &mut gpui::TestAppContext| cx.update(|cx| super::workspace_windows(cx));
        let question = |path: &std::path::Path| format!("Save file \"{}\" ?", path.display());
        let wait = |cx: &mut gpui::TestAppContext,
                    until: &dyn Fn(&mut gpui::TestAppContext) -> bool| {
            for _ in 0..400 {
                cx.run_until_parked();
                if until(cx) {
                    return true;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            false
        };
        assert_eq!(windows(cx), 3);

        close(b_window, cx);
        assert_eq!(
            cx.pending_prompt().map(|(message, _)| message),
            Some(question(&b))
        );
        let offered = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            cx.simulate_prompt_answer("No to all")
        }))
        .is_ok();
        assert!(!offered, "one unsaved document: Yes, No and Cancel only");
        cx.run_until_parked();
        assert!(!cx.has_pending_prompt(), "nothing else is asked");
        assert_eq!(windows(cx), 3, "the unanswered question keeps the window");

        close(b_window, cx);
        assert_eq!(
            cx.pending_prompt().map(|(message, _)| message),
            Some(question(&b))
        );
        cx.simulate_prompt_answer("Cancel");
        cx.run_until_parked();
        assert!(!cx.has_pending_prompt(), "Cancel asks no more");
        assert_eq!(windows(cx), 3, "Cancel keeps the window");
        assert_eq!(b_buffer.read_with(cx, |b, _| b.text()), "xb\n");
        assert!(b_buffer.read_with(cx, |b, _| b.has_unsaved_edits()));

        close(b_window, cx);
        cx.simulate_prompt_answer("No");
        assert!(wait(cx, &|cx| windows(cx) == 2), "No closes the window");
        assert!(!cx.has_pending_prompt(), "Zed asks nothing after it");
        assert_eq!(std::fs::read(&b).expect("b"), b"b\n", "No saves nothing");

        close(c_window, cx);
        assert_eq!(
            cx.pending_prompt().map(|(message, _)| message),
            Some(question(&c))
        );
        cx.simulate_prompt_answer("Yes");
        assert!(wait(cx, &|cx| windows(cx) == 1), "Yes closes the window");
        assert_eq!(std::fs::read(&c).expect("c"), b"xc\n", "Yes saves");
    }

    /// A window that is not the last closes as a Notepad++ instance exits: its closes keep off
    /// the recent list while *Remember current session* is on (`_lastRecentFileList.setLock`,
    /// `NppBigSwitch.cpp:2958-2962`; a second instance runs with `-nosession`,
    /// `winmain.cpp:843-849`, and the lock does not look at it), and join it with the option off
    /// (`doClose`, `NppIO.cpp:950-953`).
    #[gpui::test]
    async fn closing_a_window_locks_the_recent_list_only_with_the_session(
        cx: &mut gpui::TestAppContext,
    ) {
        let (_a_folder, _a, _a_window, _) = one_document("a.txt", b"a\n", cx).await;
        let (_b_folder, _b, b_window, _) = another_window("b.txt", b"b\n", cx).await;
        let windows = |cx: &mut gpui::TestAppContext| cx.update(|cx| super::workspace_windows(cx));
        let close = |window: gpui::WindowHandle<workspace::MultiWorkspace>,
                     cx: &mut gpui::TestAppContext| {
            gpui::VisualTestContext::from_window(window.into(), cx).simulate_close();
            for _ in 0..400 {
                cx.run_until_parked();
                assert!(!cx.has_pending_prompt(), "a clean window asks nothing");
                if cx.update(|cx| super::workspace_windows(cx)) == 1 {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            panic!("the window never closed");
        };
        let recent = |cx: &mut gpui::TestAppContext| cx.update(|cx| crate::recent::menu(cx).0);
        assert_eq!(windows(cx), 2);
        close(b_window, cx);
        assert!(
            recent(cx).is_empty(),
            "locked with the session: {:?}",
            recent(cx)
        );

        cx.update(|cx| {
            gpui::BorrowAppContext::update_global::<crate::preferences::Preferences, _>(
                cx,
                |preferences, _| assert!(preferences.change("RememberLastSession", None, "no")),
            )
        });
        let (_c_folder, _c, c_window, _) = another_window("c.txt", b"c\n", cx).await;
        close(c_window, cx);
        let labels = recent(cx);
        assert!(
            labels.len() == 1 && labels[0].ends_with("c.txt"),
            "the closed file joins the list without the session: {labels:?}"
        );
    }

    /// `_isAttemptingCloseOnQuit` (`NppIO.cpp:957-964`): with `TabBar quitOnEmpty` on, quit's
    /// closes empty the window, and that last close sends no second File > Exit.
    #[gpui::test]
    async fn quit_s_last_close_does_not_quit_again(cx: &mut gpui::TestAppContext) {
        let folder = tempfile::tempdir().expect("temporary folder");
        let file = folder.path().join("a.txt");
        std::fs::write(&file, "text\n").expect("write");
        let (window, _) = launch(vec![file], cx).await;
        let quits = std::rc::Rc::new(std::cell::Cell::new(0));
        let count = quits.clone();
        cx.update(|cx| {
            cx.on_action(move |_: &crate::menus::Quit, _| count.set(count.get() + 1));
            gpui::BorrowAppContext::update_global::<crate::preferences::Preferences, _>(
                cx,
                |preferences, _| assert!(preferences.change("TabBar", Some("quitOnEmpty"), "yes")),
            );
        });
        let quitting = cx.update(crate::lifecycle::quit);
        let done = std::rc::Rc::new(std::cell::Cell::new(None));
        let into = done.clone();
        cx.spawn(async move |_| into.set(Some(quitting.await)))
            .detach();
        for _ in 0..400 {
            cx.run_until_parked();
            if done.get().is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(done.get(), Some(true), "the app may quit");
        let tabs = window
            .read_with(cx, |multi, cx| {
                multi
                    .workspace()
                    .read(cx)
                    .items(cx)
                    .filter_map(|item| item.project_path(cx))
                    .count()
            })
            .expect("window");
        assert_eq!(tabs, 0, "quit closed the file's tab");
        assert_eq!(quits.get(), 0, "quit's own closes send no File > Exit");
    }

    /// Opens `bytes` as `name` in a new window and returns its buffer, once the registry has it.
    pub(crate) async fn one_document(
        name: &str,
        bytes: &[u8],
        cx: &mut gpui::TestAppContext,
    ) -> (
        tempfile::TempDir,
        std::path::PathBuf,
        gpui::WindowHandle<workspace::MultiWorkspace>,
        gpui::Entity<language::Buffer>,
    ) {
        let app_state = real_app_state(cx);
        document_window(app_state, name, bytes, cx).await
    }

    /// One more window, from the app state the first one made: one Fs and one document registry
    /// for every window, as in the app. (Another [`one_document`] makes a new registry, and the
    /// windows made before it report to the one it replaced.)
    pub(crate) async fn another_window(
        name: &str,
        bytes: &[u8],
        cx: &mut gpui::TestAppContext,
    ) -> (
        tempfile::TempDir,
        std::path::PathBuf,
        gpui::WindowHandle<workspace::MultiWorkspace>,
        gpui::Entity<language::Buffer>,
    ) {
        let app_state = cx.update(|cx| workspace::AppState::global(cx));
        document_window(app_state, name, bytes, cx).await
    }

    async fn document_window(
        app_state: std::sync::Arc<workspace::AppState>,
        name: &str,
        bytes: &[u8],
        cx: &mut gpui::TestAppContext,
    ) -> (
        tempfile::TempDir,
        std::path::PathBuf,
        gpui::WindowHandle<workspace::MultiWorkspace>,
        gpui::Entity<language::Buffer>,
    ) {
        let folder = tempfile::tempdir().expect("temporary folder");
        let path = folder.path().canonicalize().expect("canonical").join(name);
        std::fs::write(&path, bytes).expect("write");
        cx.update(|cx| super::open_in_new_window(vec![path.clone()], app_state, cx))
            .await
            .expect("window");
        let window = cx
            .update(|cx| cx.windows().last()?.downcast::<workspace::MultiWorkspace>())
            .expect("a workspace window");
        let mut buffer = None;
        for _ in 0..400 {
            cx.run_until_parked();
            buffer = window
                .read_with(cx, |multi, cx| {
                    let editor = multi
                        .workspace()
                        .read(cx)
                        .active_item_as::<editor::Editor>(cx)?;
                    editor.read(cx).buffer().read(cx).as_singleton()
                })
                .expect("window");
            if let Some(buffer) = &buffer
                && cx.update(|cx| {
                    crate::documents::global(cx)
                        .is_some_and(|documents| documents.format_of(buffer, cx).is_some())
                })
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        (folder, path, window, buffer.expect("a buffer"))
    }

    /// The format a view of `buffer` is built from now.
    fn format_now(
        documents: &crate::documents::Documents,
        buffer: &gpui::Entity<language::Buffer>,
        cx: &mut gpui::TestAppContext,
    ) -> npp_core::doc::Format {
        cx.update(|cx| documents.format_of(buffer, cx))
            .and_then(|(format, _)| format)
            .expect("a format")
    }

    /// M3's read (search, ticket 4): the shared registry gives a buffer's format, its exceptions
    /// included, and whether it is read-only, Edit › Read-Only too.
    #[gpui::test]
    async fn the_registry_reads_a_documents_format(cx: &mut gpui::TestAppContext) {
        use npp_core::doc::{Eol, UniMode};
        let (_folder, _path, window, buffer) =
            one_document("mixed.txt", b"a\r\nb\nc\r\n", cx).await;
        let read = |cx: &mut gpui::TestAppContext| {
            cx.update(|cx| {
                crate::documents::global(cx)
                    .expect("the registry")
                    .format_of(&buffer, cx)
                    .expect("a document")
            })
        };
        let (format, read_only) = read(cx);
        let format = format.expect("a format");
        assert_eq!(format.mode, UniMode::Utf8NoBom);
        assert_eq!(format.eol, Some(Eol::Windows));
        assert_eq!(format.exceptions, vec![(3, Eol::Unix)]);
        assert!(!read_only);
        cx.dispatch_action(window.into(), workspace::ToggleReadOnlyFile);
        cx.run_until_parked();
        assert!(read(cx).1, "Edit › Read-Only reads as read-only");
    }

    /// M3's Replace (search, ticket 5): view edits applied to a CR LF document. Replacing the CR of
    /// one break with nothing saves a lone LF there and nothing else changes; the document is
    /// unsaved; one Undo brings back the CR LF and the clean state, and Redo the LF.
    #[gpui::test]
    async fn view_edits_save_byte_exact_and_undo_as_one(cx: &mut gpui::TestAppContext) {
        let original: &[u8] = b"a\r\nb\r\nc\r\n";
        let (_folder, path, window, buffer) = one_document("crlf.txt", original, cx).await;
        let documents = cx.update(|cx| crate::documents::global(cx).expect("the registry"));
        let based_on = buffer.read_with(cx, |buffer, _| buffer.text_snapshot());
        let format = format_now(&documents, &buffer, cx);
        // The view "a\r\nb\r\nc\r\n" with view range 4..5 (the second CR) replaced by "", as
        // M3's `View::apply` gives it: no LF text changes and the second break is an exception.
        let applied = npp_core::doc::Applied {
            edits: Vec::new(),
            exceptions: vec![(3, npp_core::doc::Eol::Unix)],
        };
        cx.update(|cx| documents.apply_view_edits(&buffer, &based_on, &format, &applied, cx))
            .expect("applied");
        assert!(
            buffer.read_with(cx, |b, _| b.is_dirty()),
            "the replacement is unsaved"
        );
        let project = window
            .read_with(cx, |multi, cx| multi.workspace().read(cx).project().clone())
            .expect("window");
        let save = |cx: &mut gpui::TestAppContext| {
            let task = project.update(cx, |project, cx| project.save_buffer(buffer.clone(), cx));
            for _ in 0..400 {
                cx.run_until_parked();
                if !buffer.read_with(cx, |b, _| b.is_dirty()) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            drop(task);
        };
        save(cx);
        assert_eq!(std::fs::read(&path).expect("read"), b"a\r\nb\nc\r\n");

        buffer.update(cx, |buffer, cx| buffer.undo(cx));
        cx.run_until_parked();
        assert!(
            buffer.read_with(cx, |b, _| b.is_dirty()),
            "undo is unsaved against the save"
        );
        save(cx);
        assert_eq!(std::fs::read(&path).expect("read"), original);
        buffer.update(cx, |buffer, cx| buffer.redo(cx));
        cx.run_until_parked();
        save(cx);
        assert_eq!(std::fs::read(&path).expect("read"), b"a\r\nb\nc\r\n");
    }

    /// After Edit › EOL Conversion › Unix, a view edit that writes a CR LF keeps it: the
    /// conversion overrides only the endings placed before it.
    #[gpui::test]
    async fn view_edits_keep_their_endings_after_an_eol_conversion(cx: &mut gpui::TestAppContext) {
        use npp_core::doc::{Applied, Eol};
        let (_folder, path, window, buffer) = one_document("crlf.txt", b"a\r\nb\r\n", cx).await;
        let documents = cx.update(|cx| crate::documents::global(cx).expect("the registry"));
        cx.update(|cx| crate::documents::convert_eol(&buffer, Eol::Unix, cx));
        cx.run_until_parked();
        let based_on = buffer.read_with(cx, |buffer, _| buffer.text_snapshot());
        let format = format_now(&documents, &buffer, cx);
        // The view "a\nb\n" with "a" replaced by "x\r\ny".
        let applied = Applied {
            edits: vec![(0..1, "x\ny".to_string())],
            exceptions: vec![(1, Eol::Windows)],
        };
        cx.update(|cx| documents.apply_view_edits(&buffer, &based_on, &format, &applied, cx))
            .expect("applied");
        let (format, _) = cx.update(|cx| documents.format_of(&buffer, cx).expect("a document"));
        let format = format.expect("a format");
        assert_eq!(
            (format.eol, format.exceptions),
            (Some(Eol::Unix), vec![(1, Eol::Windows)])
        );
        let project = window
            .read_with(cx, |multi, cx| multi.workspace().read(cx).project().clone())
            .expect("window");
        let _save = project.update(cx, |project, cx| project.save_buffer(buffer.clone(), cx));
        for _ in 0..400 {
            cx.run_until_parked();
            if std::fs::read(&path).expect("read") == b"x\r\ny\nb\n" {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("saved {:?}", std::fs::read_to_string(&path));
    }

    /// A replacement computed before an EOL conversion that changed no text is refused: the view
    /// it was found in is gone (Codex review of f55f134). "\n\n" has no character to carry a
    /// conversion marker, so the conversion leaves the buffer's version as it was.
    #[gpui::test]
    async fn view_edits_refuse_a_format_changed_since(cx: &mut gpui::TestAppContext) {
        use npp_core::doc::{Applied, Eol};
        let (_folder, _path, _window, buffer) = one_document("breaks.txt", b"\n\n", cx).await;
        let documents = cx.update(|cx| crate::documents::global(cx).expect("the registry"));
        let based_on = buffer.read_with(cx, |buffer, _| buffer.text_snapshot());
        let format = format_now(&documents, &buffer, cx);
        // The view "\n\n" with all of it replaced by "x".
        let applied = Applied {
            edits: vec![(0..2, "x".to_string())],
            exceptions: Vec::new(),
        };
        cx.update(|cx| crate::documents::convert_eol(&buffer, Eol::Windows, cx));
        cx.run_until_parked();
        assert_eq!(
            buffer.read_with(cx, |b, _| b.version()),
            *based_on.version(),
            "the conversion made no edit"
        );
        let refused = cx
            .update(|cx| documents.apply_view_edits(&buffer, &based_on, &format, &applied, cx))
            .expect_err("a changed format is refused");
        assert!(
            matches!(refused, crate::documents::Refusal::Stale(_)),
            "{refused}"
        );
        assert_eq!(buffer.read_with(cx, |b, _| b.text()), "\n\n");
    }

    /// The same edit on a read-only document is refused with `begin_save`'s refusal and changes
    /// nothing; one made against an older text is refused too.
    #[gpui::test]
    async fn view_edits_refuse_a_read_only_or_changed_document(cx: &mut gpui::TestAppContext) {
        let original: &[u8] = b"a\r\nb\r\n";
        let (_folder, path, window, buffer) = one_document("crlf.txt", original, cx).await;
        let documents = cx.update(|cx| crate::documents::global(cx).expect("the registry"));
        let applied = npp_core::doc::Applied {
            edits: vec![(0..1, "x".to_string())],
            exceptions: Vec::new(),
        };
        let stale = buffer.read_with(cx, |buffer, _| buffer.text_snapshot());
        let stale_format = format_now(&documents, &buffer, cx);
        buffer.update(cx, |buffer, cx| buffer.edit([(0..0, "z")], None, cx));
        let refused = cx
            .update(|cx| documents.apply_view_edits(&buffer, &stale, &stale_format, &applied, cx))
            .expect_err("an older text is refused");
        assert!(
            matches!(refused, crate::documents::Refusal::Stale(_)),
            "{refused}"
        );
        buffer.update(cx, |buffer, cx| buffer.undo(cx));

        cx.dispatch_action(window.into(), workspace::ToggleReadOnlyFile);
        cx.run_until_parked();
        let based_on = buffer.read_with(cx, |buffer, _| buffer.text_snapshot());
        let format = format_now(&documents, &buffer, cx);
        let refused = cx
            .update(|cx| documents.apply_view_edits(&buffer, &based_on, &format, &applied, cx))
            .expect_err("read-only is refused");
        assert_eq!(
            refused,
            crate::documents::Refusal::ReadOnlyFile(path.clone()),
            "{refused}"
        );
        assert!(
            refused
                .to_string()
                .contains("read-only and cannot be saved"),
            "{refused}"
        );
        assert_eq!(buffer.read_with(cx, |b, _| b.text()), "a\nb\n");
        assert!(!buffer.read_with(cx, |b, _| b.is_dirty()));
        assert_eq!(std::fs::read(&path).expect("read"), original);
    }

    /// VIEW-OPEN-1.2: a command-line file that does not exist no longer stops the launch; it is
    /// kept as an absolute path for the question, and a file that exists by its real path.
    #[test]
    fn a_missing_file_argument_does_not_stop_the_launch() {
        let folder = tempfile::tempdir().expect("temporary folder");
        let real = folder.path().canonicalize().expect("canonical");
        std::fs::write(real.join("there.txt"), b"x").expect("write");
        std::os::unix::fs::symlink(real.join("gone"), real.join("dangling")).expect("link");
        let files = [
            format!("{}/there.txt", folder.path().display()),
            format!("{}/missing.txt", folder.path().display()),
            "relative.txt".to_owned(),
            format!("{}/dangling", real.display()),
        ];
        assert_eq!(
            super::launch_paths(&files, &real),
            vec![
                real.join("there.txt"),
                folder.path().join("missing.txt"),
                real.join("relative.txt"),
                real.join("dangling"),
            ]
        );
    }

    /// A launch whose only file is missing, answered No, still has its window and "new 1", as a
    /// launch with no files has (`NppIO.cpp:419-429` returns no buffer; the window keeps its
    /// untitled document).
    #[gpui::test]
    async fn a_missing_file_launch_answered_no_opens_new_1(cx: &mut gpui::TestAppContext) {
        let app_state = real_app_state(cx);
        let folder = tempfile::tempdir().expect("temporary folder");
        let missing = folder
            .path()
            .canonicalize()
            .expect("canonical")
            .join("x.txt");
        cx.update(|cx| super::open_in_new_window(vec![missing.clone()], app_state, cx))
            .await
            .expect("window");
        let window = cx
            .update(|cx| cx.windows().last()?.downcast::<workspace::MultiWorkspace>())
            .expect("a workspace window");
        let mut asked = None;
        for _ in 0..400 {
            cx.run_until_parked();
            asked = cx.pending_prompt().map(|(message, _)| message);
            if asked.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let asked = asked.expect("a question");
        assert!(asked.contains("doesn't exist. Create it?"), "{asked}");
        cx.simulate_prompt_answer("No");
        let mut untitled = false;
        for _ in 0..400 {
            cx.run_until_parked();
            untitled = window
                .read_with(cx, |multi, cx| {
                    let items: Vec<_> = multi.workspace().read(cx).items(cx).collect();
                    items.len() == 1
                        && items[0].downcast::<editor::Editor>().is_some_and(|editor| {
                            editor
                                .read(cx)
                                .buffer()
                                .read(cx)
                                .as_singleton()
                                .is_some_and(|buffer| buffer.read(cx).file().is_none())
                        })
                })
                .expect("window");
            if untitled {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(untitled, "one untitled document");
        assert!(!missing.exists());
    }

    /// CLI-APP-1 (`NppIO.cpp:513-531`): a launch's wildcard opens the files it matches, in
    /// sub-folders too with `-r`, and is never asked about as a missing file.
    #[gpui::test]
    async fn a_launch_wildcard_with_r_opens_the_matching_files(cx: &mut gpui::TestAppContext) {
        let app_state = real_app_state(cx);
        let folder = tempfile::tempdir().expect("temporary folder");
        let root = folder.path().canonicalize().expect("canonical");
        for file in ["a.log", "sub/b.log", "c.txt"] {
            let path = root.join(file);
            std::fs::create_dir_all(path.parent().expect("parent")).expect("folder");
            std::fs::write(&path, b"x\n").expect("write");
        }
        cx.update(|cx| {
            super::open_in_new_window_with(vec![root.join("*.log")], true, app_state, cx).0
        })
        .await
        .expect("window");
        let window = cx
            .update(|cx| cx.windows().last()?.downcast::<workspace::MultiWorkspace>())
            .expect("a workspace window");
        let mut opened = Vec::new();
        for _ in 0..400 {
            cx.run_until_parked();
            assert!(cx.pending_prompt().is_none(), "a wildcard asks nothing");
            opened = window
                .read_with(cx, |multi, cx| {
                    multi
                        .workspace()
                        .read(cx)
                        .items(cx)
                        .filter_map(|item| item.downcast::<editor::Editor>())
                        .filter_map(|editor| {
                            let buffer = editor.read(cx).buffer().read(cx).as_singleton()?;
                            let file = buffer.read(cx).file()?.as_local()?.abs_path(cx);
                            Some(file)
                        })
                        .collect::<Vec<_>>()
                })
                .expect("window");
            if opened.len() == 2 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        opened.sort();
        assert_eq!(opened, [root.join("a.log"), root.join("sub/b.log")]);
    }
}
