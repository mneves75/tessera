//! Tessera: a Notepad++-compatible editor for macOS on Zed's editor and workspace (ADR 0011).

mod ai_panel;
mod commands;
mod fs;
mod menus;
mod quit_event;

use std::{path::PathBuf, sync::Arc};

use anyhow::Context as _;
use assets::Assets;
use client::{Client, UserStore};
use editor::Editor;
use gpui::{
    AppContext as _, BorrowAppContext as _, Entity, KeyBinding, PromptLevel, Window, WindowHandle,
};
use http_client::BlockedHttpClient;
use language::LanguageRegistry;
use node_runtime::NodeRuntime;
use session::{AppSession, Session};
use settings::{KeymapFile, KeymapFileLoadResult, SettingsStore};
use workspace::{
    AppState, MultiWorkspace, NewFile, OpenOptions, OpenVisible, Pane, Workspace, WorkspaceStore,
};

/// Tessera's defaults on top of Zed's. Nothing reaches the network unless the user asks (spec R7;
/// the local side effects Zed keeps are in ADR 0011). A save writes the document as it is, with no
/// whitespace trimmed or newline added (spec R4). A quit always asks about unsaved documents,
/// because Tessera does not restore Zed's sessions. The status bar always shows the line ending and
/// the encoding, as Notepad++'s does (spec R4).
const TESSERA_SETTINGS: &str = r#"{
  "telemetry": { "diagnostics": false, "metrics": false },
  "auto_update": false,
  "disable_ai": true,
  "enable_language_server": false,
  "show_edit_predictions": false,
  "edit_predictions": { "provider": "none" },
  "git": { "disable_git": true },
  "load_direnv": "disabled",
  "prettier": { "allowed": false },
  "format_on_save": "off",
  "remove_trailing_whitespace_on_save": false,
  "show_whitespaces": "none",
  "ensure_final_newline_on_save": false,
  "restore_on_startup": "none",
  "session": { "restore_unsaved_buffers": false },
  "on_last_window_closed": "quit_app",
  "auto_install_extensions": {},
  "status_bar": { "line_endings_button": true, "active_encoding_button": "enabled" }
}"#;

fn main() -> anyhow::Result<()> {
    // Zed captures a login shell's environment by running this binary with `--printenv`.
    if std::env::args().nth(1).as_deref() == Some("--printenv") {
        util::shell_env::print_env();
        return Ok(());
    }
    env_logger::builder()
        .filter_level(log::LevelFilter::Info)
        .parse_default_env()
        .init();

    // Before anything reads a Zed path: Zed's state lives under Tessera's folder, so the user's
    // own Zed settings, keymap and database are never read or written (ADR 0011).
    let data_dir = match std::env::var_os("TESSERA_DATA_DIR") {
        Some(dir) => PathBuf::from(dir),
        None => paths::home_dir().join("Library/Application Support/Tessera/zed"),
    };
    paths::set_custom_data_dir(&data_dir.to_string_lossy());

    let paths = std::env::args()
        .skip(1)
        .map(|path| std::fs::canonicalize(&path).with_context(|| format!("open {path}")))
        .collect::<anyhow::Result<Vec<PathBuf>>>()?;

    let (opened_tx, opened_rx) = futures::channel::mpsc::unbounded::<Vec<PathBuf>>();
    let app = gpui_platform::application().with_assets(Assets);
    app.on_open_urls(move |urls| {
        let paths: Vec<PathBuf> = urls
            .iter()
            .filter_map(|url| url.strip_prefix("file://"))
            .filter_map(|path| urlencoding::decode(path).ok())
            .map(|path| PathBuf::from(path.into_owned()))
            .collect();
        if !paths.is_empty() && opened_tx.unbounded_send(paths).is_err() {
            log::error!("open request arrived after the app stopped listening");
        }
    });

    app.run(move |cx| {
        let version = release_channel::AppVersion::load(env!("CARGO_PKG_VERSION"), None, None);
        release_channel::init(version, cx);
        cx.set_global(db::AppDatabase::new());
        if let Err(error) = Assets.load_fonts(cx) {
            log::error!("fonts: {error:#}");
        }
        cx.set_http_client(Arc::new(BlockedHttpClient::new()));

        let fs: Arc<dyn ::fs::Fs> = Arc::new(fs::TesseraFs::new(::fs::RealFs::new(
            None,
            cx.background_executor().clone(),
        )));
        <dyn ::fs::Fs>::set_global(fs.clone(), cx);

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
        let node_runtime = NodeRuntime::unavailable();
        languages::init(languages.clone(), fs.clone(), node_runtime.clone(), cx);
        color_syntax(languages.clone(), cx);
        let user_store = cx.new(|cx| UserStore::new(client.clone(), cx));
        let workspace_store = cx.new(|cx| WorkspaceStore::new(client.clone(), cx));
        Client::set_global(client.clone(), cx);
        project::Project::init(&client, cx);
        trust_no_folder(cx);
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
            build_window_options: |_, _| Default::default(),
            node_runtime,
            session,
        });
        AppState::set_global(app_state.clone(), cx);

        editor::init(cx);
        workspace::init(app_state.clone(), cx);
        command_palette::init(cx);
        search::init(cx);
        add_search_bars(cx);
        never_empty(cx);
        go_to_line::init(cx);
        language_selector::init(cx);
        encoding_selector::init(cx);
        line_ending_selector::init(cx);

        close_windows(cx);

        cx.observe_new(|workspace: &mut Workspace, window, cx| {
            let Some(window) = window else { return };
            menus::register(workspace);
            workspace.register_action(|_, _: &menus::About, window, cx| {
                let detail = format!(
                    "Version {}\nA Notepad++-compatible editor built on Zed's editor. GPL-3.0-or-later.",
                    env!("CARGO_PKG_VERSION")
                );
                let answer = window.prompt(PromptLevel::Info, "Tessera", Some(&detail), &["OK"], cx);
                cx.background_spawn(answer).detach();
            });
            let language = cx.new(|_| language_selector::ActiveBufferLanguage::new(workspace));
            let encoding = cx.new(|_| encoding_selector::ActiveBufferEncoding::new(workspace));
            let line_ending = cx.new(|_| line_ending_selector::LineEndingIndicator::default());
            let cursor_position =
                cx.new(|_| go_to_line::cursor_position::CursorPosition::new(workspace));
            workspace.status_bar().update(cx, |status_bar, cx| {
                status_bar.add_right_item(language, window, cx);
                status_bar.add_right_item(encoding, window, cx);
                status_bar.add_right_item(line_ending, window, cx);
                status_bar.add_right_item(cursor_position, window, cx);
            });
            ai_panel::register(workspace, window, cx);
        })
        .detach();

        cx.on_action(menus::quit);
        cx.on_action(|_: &menus::Hide, cx| cx.hide());
        cx.on_action(|_: &menus::HideOthers, cx| cx.hide_other_apps());
        cx.on_action(|_: &menus::ShowAll, cx| cx.unhide_other_apps());
        load_keymap(cx);
        cx.set_menus(menus::app_menus());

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

        let opening = open_in_new_window(paths, app_state, cx);
        cx.spawn(async move |_| {
            if let Err(error) = opening.await {
                log::error!("open failed: {error:#}");
            }
        })
        .detach();
        cx.activate(true);
    });
    Ok(())
}

/// Syntax colours come from the theme, which Zed's `zed` crate hands to the language registry
/// and Tessera, which does not link it, hands here; kept in step when the theme changes.
fn color_syntax(languages: Arc<LanguageRegistry>, cx: &mut gpui::App) {
    use theme::ActiveTheme as _;
    languages.set_theme(cx.theme().clone());
    cx.observe_global::<theme::GlobalTheme>(move |cx| languages.set_theme(cx.theme().clone()))
        .detach();
}

/// Every pane, the first and each one a split adds, gets Zed's in-document search bar, which
/// Search > Find and Replace open (spec R2, R5). Zed adds it in its `zed` crate, which Tessera
/// does not link.
fn add_search_bars(cx: &mut gpui::App) {
    fn add(workspace: &Workspace, pane: &Entity<Pane>, window: &mut Window, cx: &mut gpui::App) {
        let languages = workspace.project().read(cx).languages().clone();
        pane.update(cx, |pane, cx| {
            pane.toolbar().update(cx, |toolbar, cx| {
                let bar = cx.new(|cx| search::BufferSearchBar::new(Some(languages), window, cx));
                toolbar.add_item(bar, window, cx);
            });
        });
    }
    cx.observe_new(|workspace: &mut Workspace, window, cx| {
        let Some(window) = window else { return };
        add(workspace, &workspace.active_pane().clone(), window, cx);
        cx.subscribe_in(&cx.entity(), window, |workspace, _, event, window, cx| {
            if let workspace::Event::PaneAdded(pane) = event {
                add(workspace, pane, window, cx);
            }
        })
        .detach();
    })
    .detach();
}

/// Closing a window asks about its unsaved documents (Zed does this in its `zed` crate), and
/// closing the last window quits, as Notepad++ does (VIEW-WIN-1; owner decision in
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
        let multi_workspace = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            multi_workspace
                .update(cx, |multi_workspace, cx| {
                    multi_workspace.close_window(&workspace::CloseWindow, window, cx);
                    false
                })
                .unwrap_or(true)
        });
    })
    .detach();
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
            let workspace::pane::Event::RemovedItem { item } = event else {
                return;
            };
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
            let untitled = item.downcast::<Editor>().is_some_and(|editor| {
                editor
                    .read(cx)
                    .buffer()
                    .read(cx)
                    .as_singleton()
                    .is_some_and(|buffer| buffer.read(cx).file().is_none())
            });
            if untitled && !item.is_dirty(cx) {
                let item = item.boxed_clone();
                pane.update(cx, |pane, cx| {
                    pane.add_item(item, true, true, None, window, cx)
                });
            } else {
                Editor::new_file(workspace, &NewFile, window, cx);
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

/// Zed's macOS keymap, with Tessera's own app commands bound after it so they take precedence.
fn load_keymap(cx: &mut gpui::App) {
    let keymap = util::asset_str::<settings::SettingsAssets>(settings::DEFAULT_KEYMAP_PATH);
    match KeymapFile::load(&keymap, cx) {
        KeymapFileLoadResult::Success { key_bindings } => cx.bind_keys(key_bindings),
        KeymapFileLoadResult::SomeFailedToLoad {
            key_bindings,
            error_message,
        } => {
            log::warn!("keymap: some bindings were skipped: {}", error_message.0);
            cx.bind_keys(key_bindings)
        }
        KeymapFileLoadResult::JsonParseFailure { error } => log::error!("keymap: {error:#}"),
    }
    cx.bind_keys([
        KeyBinding::new("cmd-q", menus::Quit, None),
        KeyBinding::new("cmd-alt-s", menus::SaveAllDocuments, Some("Workspace")),
        KeyBinding::new("cmd-h", menus::Hide, None),
        KeyBinding::new("alt-cmd-h", menus::HideOthers, None),
    ]);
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

/// Files opened from Finder go into the front window as tabs, as in Notepad++.
fn open_in_front_window(paths: Vec<PathBuf>, app_state: Arc<AppState>, cx: &mut gpui::App) {
    let front: Option<WindowHandle<MultiWorkspace>> = cx
        .windows()
        .into_iter()
        .find_map(|window| window.downcast::<MultiWorkspace>());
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
/// trust check holds back its own settings (see `trust_no_folder`). Zed's `open_paths` would
/// make every path visible, and a visible file brings Zed's trust prompt.
fn open_in_new_window(
    paths: Vec<PathBuf>,
    app_state: Arc<AppState>,
    cx: &mut gpui::App,
) -> gpui::Task<anyhow::Result<()>> {
    workspace::open_new(
        OpenOptions::default(),
        app_state,
        cx,
        move |workspace, window, cx| {
            // Before the window's first draw, which comes before the new document's tab
            // (`never_empty` sees the workspace only after that draw).
            workspace
                .active_pane()
                .update(cx, |pane, _| pane.set_should_display_welcome_page(false));
            if paths.is_empty() {
                Editor::new_file(workspace, &NewFile, window, cx);
            } else {
                let options = OpenOptions {
                    visible: Some(OpenVisible::OnlyDirectories),
                    ..Default::default()
                };
                workspace
                    .open_paths(paths, options, None, window, cx)
                    .detach();
            }
        },
    )
}

/// No folder is trusted: a folder's own `.zed/settings.json` and the language servers it names
/// wait, so they cannot turn back on what Tessera's settings turn off (spec R4, R7). Zed creates
/// this store in its `zed` crate, which Tessera does not link; without it Zed trusts every folder.
fn trust_no_folder(cx: &mut gpui::App) {
    project::trusted_worktrees::init(Default::default(), cx);
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use settings::{EncodingDisplayOptions, SettingsContent};

    use super::TESSERA_SETTINGS;

    /// Points Zed's folders at one temporary folder for this test process, before anything reads
    /// them: Zed creates its telemetry log as it starts, and the user's own Zed folders are never
    /// written (spec R1). Every test that starts Zed code calls this first.
    fn isolate_zed_folders() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            let folder = tempfile::tempdir().expect("temporary folder").keep();
            paths::set_custom_data_dir(&folder.to_string_lossy());
        });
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
    fn tessera_settings_keep_the_quit_prompt_and_show_eol_and_encoding() {
        let content: SettingsContent =
            serde_json::from_str(TESSERA_SETTINGS).expect("Zed accepts Tessera's settings");
        let session = content.session.expect("session");
        assert_eq!(session.restore_unsaved_buffers, Some(false));
        let status_bar = content.status_bar.expect("status_bar");
        assert_eq!(status_bar.line_endings_button, Some(true));
        assert_eq!(
            status_bar.active_encoding_button,
            Some(EncodingDisplayOptions::Enabled)
        );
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

    /// Search > Find opens Zed's in-document search bar, and a split pane has one too (spec R2).
    #[gpui::test]
    async fn find_opens_a_search_bar_in_every_pane(cx: &mut gpui::TestAppContext) {
        isolate_zed_folders();
        use gpui::VisualTestContext;
        use search::BufferSearchBar;
        use workspace::{MultiWorkspace, NewFile, SplitDirection};

        cx.update(|cx| {
            let store = settings::SettingsStore::test(cx);
            cx.set_global(store);
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            editor::init(cx);
            search::init(cx);
            super::add_search_bars(cx);
        });
        let fs = ::fs::FakeFs::new(cx.executor());
        let project = project::Project::test(fs, [], cx).await;
        let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project, window, cx));
        let workspace = window
            .read_with(cx, |multi, _| multi.workspace().clone())
            .expect("window");
        let cx = &mut VisualTestContext::from_window(window.into(), cx);

        workspace.update_in(cx, |workspace, window, cx| {
            editor::Editor::new_file(workspace, &NewFile, window, cx)
        });
        cx.run_until_parked();
        cx.dispatch_action(zed_actions::buffer_search::Deploy::find());
        cx.run_until_parked();
        workspace.update_in(cx, |workspace, window, cx| {
            let bar = workspace
                .active_pane()
                .read(cx)
                .toolbar()
                .read(cx)
                .item_of_type::<BufferSearchBar>()
                .expect("the first pane has a search bar");
            assert!(!bar.read(cx).is_dismissed(), "Find opened the search bar");
            workspace.split_pane(
                workspace.active_pane().clone(),
                SplitDirection::Right,
                window,
                cx,
            );
        });
        workspace.read_with(cx, |workspace, cx| {
            assert_eq!(workspace.panes().len(), 2);
            for pane in workspace.panes() {
                let toolbar = pane.read(cx).toolbar().read(cx);
                assert!(toolbar.item_of_type::<BufferSearchBar>().is_some());
            }
        });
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
            super::trust_no_folder(cx);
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

    fn close_active_tab(cx: &mut gpui::VisualTestContext) {
        cx.dispatch_action(workspace::pane::CloseActiveItem {
            save_intent: None,
            close_pinned: false,
        });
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
            let fs: Arc<dyn ::fs::Fs> = Arc::new(crate::fs::TesseraFs::new(real));
            let app_state = Arc::new(AppState {
                fs,
                languages: test.languages.clone(),
                client: test.client.clone(),
                user_store: test.user_store.clone(),
                workspace_store: test.workspace_store.clone(),
                build_window_options: test.build_window_options,
                node_runtime: test.node_runtime.clone(),
                session: test.session.clone(),
            });
            editor::init(cx);
            workspace::init(app_state.clone(), cx);
            AppState::set_global(app_state.clone(), cx);
            super::trust_no_folder(cx);
            super::close_windows(cx);
            super::never_empty(cx);
            cx.observe_new(|workspace: &mut Workspace, _, _| crate::menus::register(workspace))
                .detach();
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
        let named = failed_save_after(cx, "Save all");
        assert_eq!(
            std::fs::read(folder.path().join("b.txt")).expect("b"),
            b"other\n"
        );
        let named = named.expect("a prompt names the refused save");
        assert!(named.contains("b.txt"), "{named}");
    }

    /// A language gets the theme's syntax colours (a Rust keyword has a highlight), so source is
    /// coloured as in Zed.
    #[gpui::test]
    fn languages_get_the_themes_syntax_colours(cx: &mut gpui::TestAppContext) {
        isolate_zed_folders();
        let languages = std::sync::Arc::new(language::LanguageRegistry::test(cx.executor()));
        cx.update(|cx| {
            let store = settings::SettingsStore::test(cx);
            cx.set_global(store);
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            super::color_syntax(languages.clone(), cx);
        });
        let rust = language::rust_lang();
        languages.add(rust.clone());
        let grammar = rust.grammar().expect("Rust has a grammar");
        assert!(grammar.highlight_id_for_name("keyword").is_some());
    }
}
