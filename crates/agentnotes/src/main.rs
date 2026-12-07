//! Agents Notes: Markdown notes on Tessera's engine, for macOS and Linux.
//!
//! One window per vault (`docs/specs/agentnotes/plan.md`, U12): Zed's workspace over the vault's
//! folder, the library in the left dock, notes as editor items. Every byte of a note is read and
//! written through `safe_save` ([`fs::NotesFs`]).

mod agent;
mod ajustes;
mod app;
mod cli;
mod conflict;
mod export;
mod format;
mod fs;
mod library;
mod menus;
mod ops;
mod preview;
mod routes;
mod slides;
mod versions;

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::Context as _;
use assets::Assets;
use client::{Client, UserStore};
use gpui::{AppContext as _, BorrowAppContext as _, WindowOptions};
use http_client::BlockedHttpClient;
use language::LanguageRegistry;
use node_runtime::NodeRuntime;
use session::{AppSession, Session};
use settings::SettingsStore;
use workspace::{AppState, WorkspaceStore};

/// The Wayland app id and the macOS bundle id.
const APP_ID: &str = "dev.mneves.agentnotes";

fn main() -> anyhow::Result<()> {
    // The login shell's environment is read by running this binary with `--printenv` from it.
    if std::env::args().nth(1).as_deref() == Some("--printenv") {
        util::shell_env::print_env();
        return Ok(());
    }
    env_logger::builder()
        .filter_level(log::LevelFilter::Info)
        .parse_default_env()
        .init();
    // Before anything reads a Zed path, so Zed's own folders are never touched.
    let data = data_dir(
        std::env::var_os("AGENTNOTES_DATA_DIR").map(PathBuf::from),
        std::env::var_os("XDG_DATA_HOME").map(PathBuf::from),
        paths::home_dir(),
    );
    create_private(&data)
        .with_context(|| format!("creating the data folder {}", data.display()))?;
    let command = cli::parse(std::env::args_os().skip(1)).map_err(anyhow::Error::msg)?;
    let (vault, notes, initial_routes) = match command {
        cli::Command::Gui {
            vault,
            notes,
            routes,
        } => (vault, notes, routes),
        other => {
            let mut stdout = std::io::stdout().lock();
            cli::run_headless(other, &data, &mut stdout).map_err(anyhow::Error::msg)?;
            return Ok(());
        }
    };
    paths::set_custom_data_dir(&data.to_string_lossy());
    // Notes named on the command line are relative to the folder the shell launched from.
    let cwd = std::env::current_dir().unwrap_or_default();

    let (urls_tx, mut urls_rx) = futures::channel::mpsc::unbounded::<Vec<String>>();
    let application = gpui_platform::application().with_assets(Assets);
    application.on_open_urls(move |urls| {
        let links: Vec<String> = urls
            .into_iter()
            .filter(|url| url.starts_with("agentnotes://"))
            .collect();
        if !links.is_empty() {
            let _ = urls_tx.unbounded_send(links);
        }
    });
    application.run(move |cx| {
        let version = release_channel::AppVersion::load(env!("CARGO_PKG_VERSION"), None, None);
        release_channel::init(version, cx);
        cx.set_global(db::AppDatabase::new());
        if let Err(error) = Assets.load_fonts(cx) {
            log::error!("fonts: {error:#}");
        }
        cx.set_http_client(Arc::new(BlockedHttpClient::new()));

        let real = ::fs::RealFs::new(None, cx.background_executor().clone());
        let notes_fs = fs::NotesFs::new(real, [data.clone()]).with_versions(
            notes_core::Versions::new(data.join(fs::VERSIONS), notes_core::DEFAULT_CAP),
        );
        notes_fs.install(cx);
        let fs: Arc<dyn ::fs::Fs> = Arc::new(notes_fs);
        <dyn ::fs::Fs>::set_global(fs.clone(), cx);

        settings::init(cx);
        cx.update_global::<SettingsStore, _>(|store, cx| {
            if let Some(error) = store.set_global_settings(app::SETTINGS, cx).parse_error() {
                log::error!("Agents Notes default settings: {error}");
            }
        });
        theme_settings::init(theme::LoadThemes::All(Box::new(Assets)), cx);
        // The owner's settings, over the defaults; a bad file is logged and left as it is.
        if let Err(error) = ajustes::Ajustes::load(&data).and_then(|a| a.apply(cx)) {
            log::error!("{error}");
        }

        let languages = Arc::new(LanguageRegistry::new(cx.background_executor().clone()));
        // Markdown's grammar for notes and their preview; language servers stay off.
        languages::init(
            languages.clone(),
            fs.clone(),
            NodeRuntime::unavailable(),
            cx,
        );
        let client = Client::production(cx);
        let user_store = cx.new(|cx| UserStore::new(client.clone(), cx));
        let workspace_store = cx.new(|cx| WorkspaceStore::new(client.clone(), cx));
        Client::set_global(client.clone(), cx);
        project::Project::init(&client, cx);
        project::trusted_worktrees::init(Default::default(), cx);
        cx.set_global(project::git_store::NoRepositories);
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
            node_runtime: NodeRuntime::unavailable(),
            session,
        });
        AppState::set_global(app_state.clone(), cx);
        set_agent_backend(&data, cx);
        app::init(app_state.clone(), cx);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        let explicit = vault.is_some();
        let startup =
            cli::resolve_startup(vault.clone(), app::last_vault(&data), notes.clone(), &cwd);
        for problem in &startup.problems {
            log::warn!("{problem}");
        }
        let opening = match startup.vault {
            Some(vault) if explicit => {
                let opening = app::open_vault(vault, startup.notes, app_state, cx);
                cx.spawn(async move |_| opening.await.map(|r| Some(r.window)))
            }
            // The vault of the last launch (R1); if it no longer opens, an empty window.
            Some(last) => {
                let opening = app::open_vault(last, startup.notes, app_state.clone(), cx);
                cx.spawn(async move |cx| match opening.await {
                    Ok(r) => Ok(Some(r.window)),
                    Err(error) => {
                        log::warn!("a última pasta não abriu: {error:#}");
                        cx.update(|cx| app::open_empty(app_state, cx))
                            .await
                            .map(|()| None)
                    }
                })
            }
            None => {
                let empty = app::open_empty(app_state, cx);
                cx.spawn(async move |_| empty.await.map(|()| None))
            }
        };
        cx.spawn(async move |cx| {
            match opening.await {
                Ok(Some(window_handle)) => {
                    cx.update(|cx| cx.activate(true));
                    for link in initial_routes {
                        let _ = window_handle.update(cx, |multi, window, cx| {
                            multi.workspace().clone().update(cx, |workspace, cx| {
                                routes::open_link(&link, workspace, window, cx);
                            });
                        });
                    }
                }
                Ok(None) => {
                    cx.update(|cx| cx.activate(true));
                }
                Err(error) => {
                    // `cx.quit()` would be lost on Linux before the event loop starts; with no
                    // window open, nothing is left to save.
                    log::error!("opening the window: {error:#}");
                    std::process::exit(1);
                }
            }
            use futures::StreamExt as _;
            while let Some(links) = urls_rx.next().await {
                cx.update(|cx| open_links(links, cx));
            }
        })
        .detach();
        cx.activate(true);
    });
    Ok(())
}

/// Opens incoming `agentnotes://` links in the vault window [`routes::link_window`] picks; when
/// none fits, says why in a window if there is one.
fn open_links(links: Vec<String>, cx: &mut gpui::App) {
    let windows: Vec<_> = cx
        .windows()
        .into_iter()
        .filter_map(|w| w.downcast::<workspace::MultiWorkspace>())
        .collect();
    let with_vault: Vec<_> = windows
        .iter()
        .copied()
        .filter(|window| {
            window.read(cx).is_ok_and(|multi| {
                multi
                    .workspace()
                    .read(cx)
                    .panel::<library::Library>(cx)
                    .is_some_and(|library| library.read(cx).vault().is_some())
            })
        })
        .collect();
    let active = cx.active_window().and_then(|w| w.downcast());
    let front_to_back: Vec<_> = cx
        .window_stack()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|w| w.downcast())
        .collect();
    match routes::link_window(active, &front_to_back, &with_vault) {
        Ok(window_handle) => {
            for link in links {
                let _ = window_handle.update(cx, |multi, window, cx| {
                    multi.workspace().clone().update(cx, |workspace, cx| {
                        routes::open_link(&link, workspace, window, cx);
                    });
                });
            }
        }
        Err(message) => {
            log::warn!("{message}");
            if let Some(window_handle) = active.or(windows.first().copied()) {
                let _ = window_handle.update(cx, |multi, _, cx| {
                    multi.workspace().clone().update(cx, |workspace, cx| {
                        app::show_notice(workspace, message, cx);
                    });
                });
            }
        }
    }
}

/// The agents' setup: installs from the registry's CDN only, and the login shell's `PATH`, read
/// in the background since a Finder launch has almost none.
fn set_agent_backend(data: &Path, cx: &mut gpui::App) {
    let (Ok(data), Ok(home)) = (
        std::fs::canonicalize(data),
        std::fs::canonicalize(paths::home_dir()),
    ) else {
        log::error!("agents: the data or home folder has no real path");
        return;
    };
    match run_workspace::sweep(&data, std::time::SystemTime::now()) {
        Ok(swept) if !swept.is_empty() => log::info!("agents: removed {} old runs", swept.len()),
        Ok(_) => {}
        Err(error) => log::warn!("agents: sweeping old runs: {error}"),
    }
    let http =
        agent_panel::install::ScopedHttpClient::new(Arc::new(reqwest_client::ReqwestClient::new()));
    let env: Vec<_> = std::env::vars_os().collect();
    cx.set_global(agent::setup::Backend::installed(
        data,
        home.clone(),
        env,
        http,
    ));
    let shell = std::env::var_os("SHELL").unwrap_or_else(|| "/bin/sh".into());
    let capture = cx.background_spawn(async move {
        util::shell_env::capture(PathBuf::from(shell), &[], home).await
    });
    cx.spawn(async move |cx| match capture.await {
        Ok(env) => cx.update(|cx| {
            cx.update_global::<agent::setup::Backend, _>(|backend, _| {
                backend.login_env = env.into_iter().map(|(k, v)| (k.into(), v.into())).collect();
            })
        }),
        Err(error) => log::warn!("agents: the login shell's environment: {error:#}"),
    })
    .detach();
}

fn window_options(_display: Option<uuid::Uuid>, _cx: &mut gpui::App) -> WindowOptions {
    WindowOptions {
        app_id: Some(APP_ID.to_owned()),
        ..Default::default()
    }
}

/// `dir` and its parents, with `dir` itself readable by its owner alone: it holds snapshots of
/// the vault and the agents' sign-ins. `run_workspace::create_private_dir` also clears an ACL
/// that could grant access beside the mode.
fn create_private(dir: &Path) -> std::io::Result<()> {
    run_workspace::create_private_dir(dir)
}

/// `AGENTNOTES_DATA_DIR` when it is absolute; else the platform's application-data folder.
fn data_dir(custom: Option<PathBuf>, xdg_data: Option<PathBuf>, home: &Path) -> PathBuf {
    if let Some(dir) = custom.filter(|dir| dir.is_absolute()) {
        return dir;
    }
    if cfg!(target_os = "macos") {
        home.join("Library/Application Support/AgentNotes")
    } else {
        xdg_data
            .filter(|dir| dir.is_absolute())
            .unwrap_or_else(|| home.join(".local/share"))
            .join("agentnotes")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn the_data_folder_is_private() {
        use std::os::unix::fs::PermissionsExt as _;
        let tmp = tempfile::tempdir().expect("tmp");
        let dir = tmp.path().join("a/AgentNotes");
        create_private(&dir).expect("created");
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).expect("loosen");
        create_private(&dir).expect("again");
        let mode = std::fs::metadata(&dir).expect("meta").permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }
}
