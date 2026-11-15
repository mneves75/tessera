//! Tessera: a Notepad++-compatible editor for macOS on Zed's editor and workspace (ADR 0011).

mod ai_panel;
mod fs;
mod menus;

use std::{path::PathBuf, sync::Arc};

use anyhow::Context as _;
use assets::Assets;
use client::{Client, UserStore};
use editor::Editor;
use gpui::{AppContext as _, BorrowAppContext as _, KeyBinding, PromptLevel, WindowHandle};
use http_client::BlockedHttpClient;
use language::LanguageRegistry;
use node_runtime::NodeRuntime;
use session::{AppSession, Session};
use settings::{KeymapFile, KeymapFileLoadResult, SettingsStore};
use workspace::{
    AppState, MultiWorkspace, NewFile, OpenOptions, OpenVisible, Workspace, WorkspaceStore,
};

/// Tessera's defaults on top of Zed's. Nothing reaches the network unless the user asks (spec R7;
/// the local side effects Zed keeps are in ADR 0011). A quit always asks about unsaved documents,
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
        let user_store = cx.new(|cx| UserStore::new(client.clone(), cx));
        let workspace_store = cx.new(|cx| WorkspaceStore::new(client.clone(), cx));
        Client::set_global(client.clone(), cx);
        project::Project::init(&client, cx);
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
        cx.set_global(workspace::PaneSearchBarCallbacks {
            setup_search_bar: |languages, toolbar, window, cx| {
                let search_bar = cx.new(|cx| search::BufferSearchBar::new(languages, window, cx));
                toolbar.update(cx, |toolbar, cx| toolbar.add_item(search_bar, window, cx));
            },
            wrap_div_with_search_actions: search::buffer_search::register_pane_search_actions,
        });
        go_to_line::init(cx);
        language_selector::init(cx);
        encoding_selector::init(cx);
        line_ending_selector::init(cx);

        // Closing the last window quits, as Notepad++ does (VIEW-WIN-1; owner decision in
        // docs/spec/12-macos-integration.md). Zed's `zed` crate reads `on_last_window_closed`
        // for this; Tessera does not link it.
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        // Closing a window asks about its unsaved documents (Zed does this in its `zed` crate).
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

        let app_state_for_urls = app_state.clone();
        cx.spawn(async move |cx| {
            use futures::StreamExt as _;
            let mut opened_rx = opened_rx;
            while let Some(paths) = opened_rx.next().await {
                let app_state = app_state_for_urls.clone();
                cx.update(|cx| open_in_front_window(paths, app_state, cx));
            }
        })
        .detach();

        let opening = if paths.is_empty() {
            workspace::open_new(OpenOptions::default(), app_state, cx, |workspace, window, cx| {
                Editor::new_file(workspace, &NewFile, window, cx)
            })
        } else {
            let open = workspace::open_paths(&paths, app_state, OpenOptions::default(), cx);
            cx.background_spawn(async move { open.await.map(|_| ()) })
        };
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
        KeyBinding::new("cmd-h", menus::Hide, None),
        KeyBinding::new("alt-cmd-h", menus::HideOthers, None),
    ]);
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
                            visible: Some(OpenVisible::None),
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
        workspace::open_paths(&paths, app_state, OpenOptions::default(), cx).detach();
    }
}

#[cfg(test)]
mod tests {
    use settings::{EncodingDisplayOptions, SettingsContent};

    use super::TESSERA_SETTINGS;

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

    /// Zed's telemetry log is created at every launch, telemetry on or off; it must land in
    /// Tessera's folder, not truncate Zed's own `~/Library/Logs/Zed/telemetry.log`
    /// (vendor/zed/paths, docs/spec/portability-ledger.csv).
    #[test]
    fn zed_logs_stay_in_tesseras_data_folder() {
        let folder = tempfile::tempdir().expect("temporary folder");
        paths::set_custom_data_dir(&folder.path().to_string_lossy());
        let log = client::telemetry::Telemetry::log_file_path();
        assert!(
            log.starts_with(paths::data_dir()),
            "{log:?} is outside {:?}",
            paths::data_dir()
        );
    }
}
