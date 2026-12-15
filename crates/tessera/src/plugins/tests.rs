//! The M8 exit test (15-roadmap.md): the sample plugin, built here, loads, appears in the menu,
//! runs a command, receives notifications, is killed mid-request without hurting the editor,
//! unloads and reloads.

use super::*;
use gpui::{TestAppContext, VisualTestContext};
use std::process::Command;
use std::time::Instant;
use workspace::MultiWorkspace;

/// Builds `examples/plugins/upper` into its own target folder (the test's own cargo holds the
/// shared one) and returns the binary; once per test process, so parallel tests never copy it
/// while another build replaces it.
fn build_upper() -> PathBuf {
    static BUILT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    BUILT.get_or_init(build_upper_once).clone()
}

fn build_upper_once() -> PathBuf {
    let manifest =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/plugins/upper/Cargo.toml");
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target"))
        .join("plugin-upper");
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let status = Command::new(cargo)
        .args(["build", "--offline", "--quiet", "--manifest-path"])
        .arg(&manifest)
        .arg("--target-dir")
        .arg(&target)
        .status()
        .expect("cargo runs");
    assert!(status.success(), "the sample plugin builds");
    target.join("debug").join("upper")
}

/// Installs the sample as `<root>/upper`, as a user copying it in would.
fn install(root: &Path, binary: &Path) {
    install_as(root, "upper", binary);
}

fn install_as(root: &Path, folder: &str, binary: &Path) {
    let dir = root.join(folder);
    std::fs::create_dir_all(&dir).expect("plugin folder");
    std::fs::copy(binary, dir.join("upper")).expect("binary");
    let manifest =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/plugins/upper/plugin.toml");
    std::fs::copy(manifest, dir.join("plugin.toml")).expect("manifest");
}

/// Runs the app until `done` holds, sleeping between rounds: the plugin is a real process.
fn until(
    cx: &mut VisualTestContext,
    what: &str,
    mut done: impl FnMut(&mut VisualTestContext) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn live(cx: &mut VisualTestContext) -> Option<PluginMenu> {
    cx.update(|_, cx| menus(cx))
        .into_iter()
        .find(|menu| menu.folder == "upper" && menu.live)
}

fn upper(cx: &mut VisualTestContext) -> Option<Arc<Plugin>> {
    cx.update(|_, cx| {
        cx.global::<Plugins>()
            .slots
            .iter()
            .find_map(|slot| match &slot.run {
                Run::Running(plugin) if slot.folder == "upper" => Some(plugin.clone()),
                _ => None,
            })
    })
}

/// The notifications `folder`'s run received: each name with its `path`.
fn notified(cx: &mut VisualTestContext, folder: &str) -> Vec<(String, Value)> {
    let plugin = running(cx, folder).expect("running");
    let answer = plugin.message(json!("notifications"), Duration::from_secs(20));
    let answer = futures::executor::block_on(answer).expect("messageProc answers");
    let names: Vec<String> =
        serde_json::from_value(answer["notifications"].clone()).expect("a list");
    let paths: Vec<Value> = serde_json::from_value(answer["paths"].clone()).expect("a list");
    names.into_iter().zip(paths).collect()
}

fn notifications(cx: &mut VisualTestContext) -> Vec<String> {
    let plugin = upper(cx).expect("running");
    let answer = plugin.message(json!("notifications"), Duration::from_secs(20));
    let answer = futures::executor::block_on(answer).expect("messageProc answers");
    serde_json::from_value(answer["notifications"].clone()).expect("a list")
}

#[gpui::test]
async fn sample_plugin_loads_runs_survives_a_kill_unloads_and_reloads(cx: &mut TestAppContext) {
    let binary = build_upper();
    let settings = tempfile::tempdir().expect("settings");
    let root = settings
        .path()
        .canonicalize()
        .expect("real")
        .join("plugins");
    install(&root, &binary);
    let store = settings.path().canonicalize().expect("real").join("store");
    cx.update(|cx| {
        init(root.clone(), store, cx);
        cx.update_global::<Plugins, _>(|plugins, _| {
            plugins.login_path = Some(None);
            plugins.timeout = Duration::from_secs(3);
        });
    });
    let (_folder, path, window, buffer) =
        crate::tests::one_document("doc.txt", b"hello world\r\nline two\r\n", cx).await;
    let cx = &mut VisualTestContext::from_window(window.into(), cx);

    // Installed is not enabled: the first window started nothing (PLUG-ENABLE-1).
    cx.run_until_parked();
    std::thread::sleep(Duration::from_millis(200));
    cx.run_until_parked();
    assert!(
        upper(cx).is_none() && live(cx).is_none(),
        "an installed plugin waits to be enabled"
    );

    // Loads, and its submenu appears from getFuncsArray (PLUG-MENU-1).
    enable_now(cx, "upper").expect("enabled");
    until(cx, "the plugin to start", |cx| live(cx).is_some());
    let menu = live(cx).expect("live");
    assert_eq!(menu.name, "Upper");
    assert_eq!(menu.items.len(), 4);
    let shown = cx.update(|_, cx| crate::menus::shown(cx).map(|state| state.plugins.clone()));
    assert_eq!(shown, Some(vec![menu.clone()]), "the menu bar shows it");
    let bar = cx.update(|_, _| {
        crate::menus::app_menus(
            &crate::menus::MenuState {
                plugins: vec![menu],
                ..Default::default()
            },
            None,
        )
    });
    let plugins_menu = bar
        .iter()
        .find(|m| m.name == "Plugins")
        .expect("Plugins menu");
    let names: Vec<String> = plugins_menu
        .items
        .iter()
        .map(|item| match item {
            gpui::MenuItem::Submenu(menu) => format!("> {}", menu.name),
            gpui::MenuItem::Action { name, .. } => name.to_string(),
            gpui::MenuItem::Separator => "-".into(),
            _ => "?".into(),
        })
        .collect();
    assert_eq!(
        &names[..5],
        [
            "> Upper",
            "-",
            "Plugins Admin...",
            "-",
            "Open Plugins Folder..."
        ],
        "PluginsManager.cpp:622-640's order"
    );

    // Runs a command: "world" (view bytes 6..11) upper-cased as one undo step (PLUG-HOST-1).
    let editor = window
        .read_with(cx, |multi, cx| {
            multi.workspace().read(cx).active_item_as::<Editor>(cx)
        })
        .expect("window")
        .expect("editor");
    cx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            editor.change_selections(Default::default(), window, cx, |s| {
                s.select_ranges([MultiBufferOffset(6)..MultiBufferOffset(11)])
            })
        })
    });
    let command = PluginCommand {
        folder: "upper".into(),
        index: 0,
    };
    cx.dispatch_action(command.clone());
    until(cx, "Uppercase", |cx| {
        buffer.read_with(cx, |buffer, _| buffer.text()) == "hello WORLD\nline two\n"
    });
    cx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            editor.undo(&Default::default(), window, cx)
        })
    });
    assert_eq!(
        buffer.read_with(cx, |b, _| b.text()),
        "hello world\nline two\n",
        "one undo step"
    );
    cx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            editor.redo(&Default::default(), window, cx)
        })
    });

    // Receives notifications: saving sends before-save and saved (PLUG-NOTIFY-1).
    let project = window
        .read_with(cx, |multi, cx| multi.workspace().read(cx).project().clone())
        .expect("window");
    let save = project.update(cx, |project, cx| project.save_buffer(buffer.clone(), cx));
    let save = cx.background_spawn(save);
    until(cx, "the save", |cx| {
        !buffer.read_with(cx, |b, _| b.is_dirty())
    });
    futures::executor::block_on(save).expect("saved");
    assert_eq!(
        std::fs::read(&path).expect("read"),
        b"hello WORLD\r\nline two\r\n",
        "CR LF kept"
    );
    let seen = notifications(cx);
    for code in ["NPPN_READY", "NPPN_FILEBEFORESAVE", "NPPN_FILESAVED"] {
        assert!(seen.iter().any(|name| name == code), "{code} in {seen:?}");
    }

    // Killed mid-request (Hang), the editor unharmed, the items disabled (PLUG-CRASH-1).
    let stuck = upper(cx).expect("running");
    cx.dispatch_action(PluginCommand {
        folder: "upper".into(),
        index: 3,
    });
    until(cx, "the crash prompt", |cx| {
        cx.pending_prompt()
            .is_some_and(|(message, _)| message.contains("\"Upper\" stopped"))
    });
    cx.simulate_prompt_answer("OK");
    cx.run_until_parked();
    assert!(live(cx).is_none(), "its items are disabled");
    let stopped = cx.update(|_, cx| menus(cx));
    assert_eq!(
        stopped.len(),
        1,
        "a stopped plugin's submenu stays, disabled"
    );
    assert!(stuck.is_done(), "the stuck plugin's process is gone");
    cx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            editor.change_selections(Default::default(), window, cx, |s| {
                s.select_ranges([MultiBufferOffset(11)..MultiBufferOffset(11)])
            });
            editor.insert("!", window, cx);
        });
    });
    assert_eq!(
        buffer.read_with(cx, |b, _| b.text()),
        "hello WORLD!\nline two\n",
        "the editor still edits"
    );

    // Unloads: Disable ends the process and removes the submenu.
    enable_now(cx, "upper").expect("restarted");
    until(cx, "the restart", |cx| live(cx).is_some());
    let restarted = upper(cx).expect("running");
    cx.update(|_, cx| disable("upper", cx)).expect("disabled");
    until(cx, "the unload", |cx| {
        restarted.is_done() && cx.update(|_, cx| menus(cx)).is_empty()
    });

    // Reloads: Enable starts it again and its command works.
    enable_now(cx, "upper").expect("enabled again");
    until(cx, "the reload", |cx| live(cx).is_some());
    cx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            editor.change_selections(Default::default(), window, cx, |s| {
                s.select_ranges([MultiBufferOffset(13)..MultiBufferOffset(17)])
            })
        })
    });
    cx.dispatch_action(command);
    until(cx, "Uppercase after the reload", |cx| {
        buffer
            .read_with(cx, |buffer, _| buffer.text())
            .contains("LINE two")
    });
    cx.update(|_, cx| disable("upper", cx)).expect("disabled");
    until(cx, "the final unload", |cx| upper(cx).is_none());
}

/// Settings › Plugins › Open Plugins Folder is performed, and the Plugins menu without plugins
/// keeps Plugins Admin after its first item (`PluginsManager.cpp:628-633`).
#[test]
fn the_plugins_menu_without_plugins() {
    let bar = crate::menus::app_menus(&crate::menus::MenuState::default(), None);
    let plugins = bar
        .iter()
        .find(|m| m.name == "Plugins")
        .expect("Plugins menu");
    let names: Vec<String> = plugins
        .items
        .iter()
        .map(|item| match item {
            gpui::MenuItem::Action { name, .. } => name.to_string(),
            gpui::MenuItem::Separator => "-".into(),
            _ => "?".into(),
        })
        .collect();
    assert_eq!(
        &names[..3],
        ["Open Plugins Folder...", "Plugins Admin...", "-"]
    );
}

/// A running app with the sample installed and enabled under each of `folders`, one document
/// open, and a fake home folder holding the plugins.
struct Booted {
    _settings: tempfile::TempDir,
    _document: tempfile::TempDir,
    home: PathBuf,
    root: PathBuf,
    path: PathBuf,
    window: gpui::WindowHandle<MultiWorkspace>,
    buffer: Entity<Buffer>,
    cx: VisualTestContext,
}

async fn boot(folders: &[&str], cx: &mut TestAppContext) -> Booted {
    let binary = build_upper();
    let settings = tempfile::tempdir().expect("settings");
    let home = settings.path().canonicalize().expect("real");
    let root = home.join("Tessera").join("plugins");
    for folder in folders {
        install_as(&root, folder, &binary);
    }
    cx.update(|cx| {
        init(
            root.clone(),
            home.join("Tessera").join("zed").join("plugins"),
            cx,
        );
        cx.update_global::<Plugins, _>(|plugins, _| {
            plugins.home = home.clone();
            plugins.login_path = Some(None);
            plugins.timeout = Duration::from_secs(3);
        });
    });
    let (document, path, window, buffer) =
        crate::tests::one_document("doc.txt", b"hello world\r\nline two\r\n", cx).await;
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    for folder in folders {
        enable_now(&mut visual, folder).expect("enabled");
        until(&mut visual, "the plugin to start", |cx| {
            running(cx, folder).is_some()
        });
    }
    Booted {
        _settings: settings,
        _document: document,
        home,
        root,
        path,
        window,
        buffer,
        cx: visual,
    }
}

/// Enables `folder` and waits for the approval off the UI thread to finish.
fn enable_now(cx: &mut VisualTestContext, folder: &str) -> anyhow::Result<()> {
    let task = cx.update(|_, cx| enable(folder, cx));
    let (tx, rx) = std::sync::mpsc::channel();
    cx.update(|_, cx| {
        cx.spawn(async move |_| {
            tx.send(task.await).ok();
        })
        .detach()
    });
    let mut got = None;
    until(cx, "Enable", |_| {
        got = rx.try_recv().ok();
        got.is_some()
    });
    got.expect("done")
}

fn running(cx: &mut VisualTestContext, folder: &str) -> Option<Arc<Plugin>> {
    cx.update(|_, cx| cx.global::<Plugins>().running_plugin(folder))
}

/// Has `folder`'s plugin make one host call (the sample's relay); the answer arrives later.
fn relay(
    cx: &mut VisualTestContext,
    folder: &str,
    method: &str,
    params: Value,
) -> std::sync::mpsc::Receiver<Value> {
    let plugin = running(cx, folder).expect("running");
    let answer = plugin.message(
        json!({"call": method, "params": params}),
        Duration::from_secs(30),
    );
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        tx.send(futures::executor::block_on(answer).expect("messageProc answers"))
            .ok();
    });
    rx
}

fn answered(cx: &mut VisualTestContext, rx: std::sync::mpsc::Receiver<Value>) -> Value {
    let mut got = None;
    until(cx, "the relayed call", |_| {
        got = rx.try_recv().ok();
        got.is_some()
    });
    got.expect("answered")
}

fn call(cx: &mut VisualTestContext, folder: &str, method: &str, params: Value) -> Value {
    let rx = relay(cx, folder, method, params);
    answered(cx, rx)
}

fn active_editor(booted: &mut Booted) -> Entity<Editor> {
    booted
        .window
        .read_with(&booted.cx, |multi, cx| {
            multi.workspace().read(cx).active_item_as::<Editor>(cx)
        })
        .expect("window")
        .expect("editor")
}

/// CFG-DEV-8 (spoofing): an `openFile` prompt shows the plugin's path as the link prompt shows a
/// link: printable ASCII as it is, every other character percent-encoded, a line saying it holds
/// hidden characters, and its start and end with the middle cut when it is long.
#[gpui::test]
async fn the_open_prompt_shows_the_path_in_printable_ascii(cx: &mut TestAppContext) {
    let mut booted = boot(&["upper"], cx).await;
    let hidden = booted.home.join("invoice\u{202E}fdp.exe");
    std::fs::write(&hidden, "x").expect("hidden");
    let folder = booted.home.join("y".repeat(200));
    std::fs::create_dir(&folder).expect("folder");
    let long = folder.join(format!("{}.txt", "z".repeat(150)));
    std::fs::write(&long, "x").expect("long");
    let cx = &mut booted.cx;
    let ask = |path: &std::path::Path, cx: &mut VisualTestContext| {
        let asked = relay(cx, "upper", "openFile", json!({"path": path}));
        let mut detail = String::new();
        until(cx, "the open prompt", |cx| {
            cx.pending_prompt()
                .map(|(_, shown)| detail = shown)
                .is_some()
        });
        cx.simulate_prompt_answer("Deny");
        assert!(answered(cx, asked)["error"].is_string());
        detail
    };

    let detail = ask(&hidden, cx);
    assert!(detail.contains("invoice%E2%80%AEfdp.exe"), "{detail:?}");
    assert!(!detail.contains('\u{202E}'), "{detail:?}");
    assert!(detail.contains("hidden characters"), "{detail:?}");
    assert!(!detail.contains("shortened"), "{detail:?}");

    let detail = ask(&long, cx);
    let shown_path = detail.lines().next().expect("the path line");
    assert!(
        shown_path.ends_with(&format!("{}.txt", "z".repeat(75))),
        "{shown_path:?}"
    );
    assert!(shown_path.contains(" … "), "{shown_path:?}");
    assert!(
        !shown_path.contains(&"z".repeat(150)),
        "the middle is cut: {shown_path:?}"
    );
    assert!(detail.contains("shortened"), "{detail:?}");
    assert!(!detail.contains("hidden characters"), "{detail:?}");
}

/// Red team P1: a plugin opens a path only after the user allows it, once per path for the
/// session, and reads only the documents the user opened or allowed for that plugin.
#[gpui::test]
async fn opening_and_reading_a_file_needs_the_user(cx: &mut TestAppContext) {
    let mut booted = boot(&["upper", "other"], cx).await;
    let secret = booted.home.join("secret.txt");
    std::fs::write(&secret, "the secret").expect("secret");
    let cx = &mut booted.cx;
    assert_eq!(
        call(cx, "upper", "getText", json!({})),
        json!({"ok": "hello world\r\nline two\r\n"}),
        "the user's document is readable"
    );

    let asked = relay(cx, "upper", "openFile", json!({"path": secret}));
    until(cx, "the open prompt", |cx| {
        cx.pending_prompt().is_some_and(|(message, detail)| {
            // Named by its folder, which the user controls; its own name only as detail.
            message.contains("\"upper\"")
                && !message.contains("Upper")
                && detail.contains("secret.txt")
                && detail.contains("\"Upper\"")
        })
    });
    cx.simulate_prompt_answer("Deny");
    let denied = answered(cx, asked);
    assert!(denied["error"].is_string(), "{denied}");
    assert_ne!(
        call(cx, "upper", "getText", json!({})),
        json!({"ok": "the secret"}),
        "nothing opened"
    );

    let asked = relay(cx, "upper", "openFile", json!({"path": secret}));
    until(cx, "the open prompt", |cx| cx.pending_prompt().is_some());
    cx.simulate_prompt_answer("Allow once");
    assert_eq!(answered(cx, asked), json!({"ok": true}));
    assert_eq!(
        call(cx, "upper", "getCurrentPath", json!({})),
        json!({"ok": secret})
    );
    assert_eq!(
        call(cx, "upper", "getText", json!({})),
        json!({"ok": "the secret"}),
        "allowed for this plugin"
    );
    let other = call(cx, "other", "getText", json!({}));
    assert!(
        other["error"].is_string(),
        "not for another plugin: {other}"
    );
    // One gate for every call on that document, with one refusal.
    let uppercase = command_value("IDM_EDIT_UPPERCASE");
    for (method, params) in [
        ("getSelection", json!({})),
        ("setSelection", json!({"start": 0, "end": 3})),
        ("replaceSelection", json!({"text": "gone"})),
        ("menuCommand", json!({"id": uppercase})),
    ] {
        assert_eq!(call(cx, "other", method, params), other, "{method}");
    }
    assert_eq!(
        call(cx, "upper", "getText", json!({})),
        json!({"ok": "the secret"}),
        "the other plugin changed nothing"
    );
    // Allow once was one open; Allow for this session keeps the path for this run.
    let asked = relay(cx, "upper", "openFile", json!({"path": secret}));
    until(cx, "the prompt after Allow once", |cx| {
        cx.pending_prompt().is_some()
    });
    cx.simulate_prompt_answer("Allow for this session");
    assert_eq!(answered(cx, asked), json!({"ok": true}));
    assert_eq!(
        call(cx, "upper", "openFile", json!({"path": secret})),
        json!({"ok": true}),
        "allowed for the session without asking again"
    );
    assert!(cx.pending_prompt().is_none());

    // A restart is a new instance: what the user allowed the old one is gone.
    cx.update(|_, cx| disable("upper", cx)).expect("disabled");
    enable_now(cx, "upper").expect("enabled");
    until(cx, "the restart", |cx| running(cx, "upper").is_some());
    assert_eq!(
        call(cx, "upper", "getText", json!({})),
        other,
        "the new instance may not read it"
    );
    let asked = relay(cx, "upper", "openFile", json!({"path": secret}));
    until(cx, "the prompt again", |cx| cx.pending_prompt().is_some());
    cx.simulate_prompt_answer("Deny");
    assert!(answered(cx, asked)["error"].is_string());
}

/// Final review, finding 6: the user allows the file the prompt named, by identity. Another file
/// swapped in at its path before the open is refused and not granted: the plugin reads nothing
/// of it.
#[gpui::test]
async fn consent_grants_only_the_file_the_user_allowed(cx: &mut TestAppContext) {
    let mut booted = boot(&["upper"], cx).await;
    let secret = booted.home.join("secret.txt");
    std::fs::write(&secret, "allowed").expect("secret");
    let swap_in = |at: &Path, text: &str| {
        let staged = at.with_extension("incoming");
        std::fs::write(&staged, text).expect("write");
        std::fs::rename(&staged, at).expect("swapped in");
    };
    let cx = &mut booted.cx;
    let asked = relay(cx, "upper", "openFile", json!({"path": secret}));
    until(cx, "the open prompt", |cx| cx.pending_prompt().is_some());
    swap_in(&secret, "swapped in");
    cx.simulate_prompt_answer("Allow once");
    let refused = answered(cx, asked);
    assert!(refused["error"].is_string(), "{refused}");
    assert_ne!(
        call(cx, "upper", "getText", json!({})),
        json!({"ok": "swapped in"}),
        "the swapped-in file is not the plugin's"
    );
    let granted = cx.update(|_, cx| {
        let plugins = cx.global::<Plugins>();
        plugins.granted.values().all(|granted| granted.is_empty())
    });
    assert!(granted, "nothing was granted");
}

/// Final review, finding 6 (rule of 2026-11-20, ADR 0020): a save ends every plugin's claim on
/// the document; the plugin is refused until it asks again through the consent prompt.
#[gpui::test]
async fn a_save_ends_the_grant_and_the_plugin_asks_again(cx: &mut TestAppContext) {
    let mut booted = boot(&["upper"], cx).await;
    let secret = booted.home.join("secret.txt");
    std::fs::write(&secret, "allowed").expect("secret");
    let window = booted.window;
    let cx = &mut booted.cx;
    let asked = relay(cx, "upper", "openFile", json!({"path": secret}));
    until(cx, "the open prompt", |cx| cx.pending_prompt().is_some());
    cx.simulate_prompt_answer("Allow once");
    assert_eq!(answered(cx, asked), json!({"ok": true}));
    for (method, params) in [
        ("setSelection", json!({"start": 0, "end": 0})),
        ("replaceSelection", json!({"text": "still "})),
    ] {
        let done = call(cx, "upper", method, params);
        assert!(done.get("error").is_none(), "{method}: {done}");
    }
    let workspace = window
        .read_with(cx, |multi, _| multi.workspace().clone())
        .expect("window");
    let buffer = workspace
        .read_with(cx, active_buffer)
        .expect("the opened document");
    let _saving = workspace.update_in(cx, |workspace, window, cx| {
        workspace.save_active_item(workspace::SaveIntent::Save, window, cx)
    });
    until(cx, "the save", |cx| {
        buffer.read_with(cx, |buffer, _| !buffer.is_dirty())
    });
    assert_eq!(
        std::fs::read_to_string(&secret).expect("saved"),
        "still allowed"
    );
    let read = call(cx, "upper", "getText", json!({}));
    assert_eq!(read, json!({"error": NOT_YOURS}), "{read}");

    // Asking again goes through the prompt, and the answer grants the saved document.
    let asked = relay(cx, "upper", "openFile", json!({"path": secret}));
    until(cx, "the prompt again", |cx| cx.pending_prompt().is_some());
    cx.simulate_prompt_answer("Allow once");
    assert_eq!(answered(cx, asked), json!({"ok": true}));
    assert_eq!(
        call(cx, "upper", "getText", json!({})),
        json!({"ok": "still allowed"})
    );
}

/// Final review, finding 6 (rule of 2026-11-20, ADR 0020): a reload that rebinds the document to
/// another file put at its path ends the plugin's claim, so it reads nothing of that file.
#[gpui::test]
async fn a_reload_onto_another_file_ends_the_grant(cx: &mut TestAppContext) {
    let mut booted = boot(&["upper"], cx).await;
    let secret = booted.home.join("secret.txt");
    std::fs::write(&secret, "allowed").expect("secret");
    let window = booted.window;
    let cx = &mut booted.cx;
    let asked = relay(cx, "upper", "openFile", json!({"path": secret}));
    until(cx, "the open prompt", |cx| cx.pending_prompt().is_some());
    cx.simulate_prompt_answer("Allow once");
    assert_eq!(answered(cx, asked), json!({"ok": true}));
    assert_eq!(
        call(cx, "upper", "getText", json!({})),
        json!({"ok": "allowed"})
    );
    let workspace = window
        .read_with(cx, |multi, _| multi.workspace().clone())
        .expect("window");
    let buffer = workspace
        .read_with(cx, active_buffer)
        .expect("the opened document");
    let staged = secret.with_extension("incoming");
    std::fs::write(&staged, "swapped in").expect("write");
    std::fs::rename(&staged, &secret).expect("swapped in");
    let _reloading = workspace.update(cx, |workspace, cx| {
        workspace.project().update(cx, |project, cx| {
            project.reload_buffers([buffer.clone()].into_iter().collect(), false, cx)
        })
    });
    until(cx, "the reload", |cx| {
        buffer.read_with(cx, |buffer, _| buffer.text() == "swapped in")
    });
    let read = call(cx, "upper", "getText", json!({}));
    assert_eq!(read, json!({"error": NOT_YOURS}), "{read}");
}

/// Final review 2, plugins (rule of 2026-11-20, ADR 0020): "Allow for this session" ends with the
/// document's next save or reload too, even one that leaves the same file (same inode) at the
/// path: the plugin is refused and the next `openFile` asks again.
#[gpui::test]
async fn a_reload_ends_the_session_approval_of_the_same_file(cx: &mut TestAppContext) {
    let mut booted = boot(&["upper"], cx).await;
    let secret = booted.home.join("secret.txt");
    std::fs::write(&secret, "allowed").expect("secret");
    let window = booted.window;
    let cx = &mut booted.cx;
    let asked = relay(cx, "upper", "openFile", json!({"path": secret}));
    until(cx, "the open prompt", |cx| cx.pending_prompt().is_some());
    cx.simulate_prompt_answer("Allow for this session");
    assert_eq!(answered(cx, asked), json!({"ok": true}));
    let workspace = window
        .read_with(cx, |multi, _| multi.workspace().clone())
        .expect("window");
    let buffer = workspace
        .read_with(cx, active_buffer)
        .expect("the opened document");
    let before = std::fs::metadata(&secret).expect("secret");
    // Changed in place: the same file, so the session approval's identity still matches.
    {
        use std::io::Write as _;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(&secret)
            .expect("open in place");
        file.write_all(b"changed in place").expect("write");
    }
    let after = std::fs::metadata(&secret).expect("secret");
    {
        use std::os::unix::fs::MetadataExt as _;
        assert_eq!((before.dev(), before.ino()), (after.dev(), after.ino()));
    }
    let _reloading = workspace.update(cx, |workspace, cx| {
        workspace.project().update(cx, |project, cx| {
            project.reload_buffers([buffer.clone()].into_iter().collect(), false, cx)
        })
    });
    until(cx, "the reload", |cx| {
        buffer.read_with(cx, |buffer, _| buffer.text() == "changed in place")
    });
    let read = call(cx, "upper", "getText", json!({}));
    assert_eq!(read, json!({"error": NOT_YOURS}), "{read}");
    let asked = relay(cx, "upper", "openFile", json!({"path": secret}));
    until(cx, "the prompt again", |cx| cx.pending_prompt().is_some());
    cx.simulate_prompt_answer("Deny");
    assert!(answered(cx, asked)["error"].is_string());
}

/// Final review 2, plugins (rule of 2026-11-20, ADR 0020): a save ends "Allow for this session"
/// for the saved document's path: the plugin is refused and the next `openFile` asks again.
#[gpui::test]
async fn a_save_ends_the_session_approval(cx: &mut TestAppContext) {
    let mut booted = boot(&["upper"], cx).await;
    let secret = booted.home.join("secret.txt");
    std::fs::write(&secret, "allowed").expect("secret");
    let window = booted.window;
    let cx = &mut booted.cx;
    let asked = relay(cx, "upper", "openFile", json!({"path": secret}));
    until(cx, "the open prompt", |cx| cx.pending_prompt().is_some());
    cx.simulate_prompt_answer("Allow for this session");
    assert_eq!(answered(cx, asked), json!({"ok": true}));
    let done = call(cx, "upper", "replaceSelection", json!({"text": "still "}));
    assert!(done.get("error").is_none(), "{done}");
    let workspace = window
        .read_with(cx, |multi, _| multi.workspace().clone())
        .expect("window");
    let buffer = workspace
        .read_with(cx, active_buffer)
        .expect("the opened document");
    let _saving = workspace.update_in(cx, |workspace, window, cx| {
        workspace.save_active_item(workspace::SaveIntent::Save, window, cx)
    });
    until(cx, "the save", |cx| {
        buffer.read_with(cx, |buffer, _| !buffer.is_dirty())
    });
    let read = call(cx, "upper", "getText", json!({}));
    assert_eq!(read, json!({"error": NOT_YOURS}), "{read}");
    let asked = relay(cx, "upper", "openFile", json!({"path": secret}));
    until(cx, "the prompt again", |cx| cx.pending_prompt().is_some());
    cx.simulate_prompt_answer("Deny");
    assert!(answered(cx, asked)["error"].is_string());
}

/// Writes `text` into the file at `path` in place (the same inode) and reloads `buffer` from it.
fn reload_in_place(
    window: gpui::WindowHandle<MultiWorkspace>,
    buffer: &Entity<Buffer>,
    path: &Path,
    text: &str,
    cx: &mut VisualTestContext,
) {
    use std::io::Write as _;
    let before = std::fs::metadata(path).expect("file");
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(path)
        .expect("open in place");
    file.write_all(text.as_bytes()).expect("write");
    drop(file);
    {
        use std::os::unix::fs::MetadataExt as _;
        let after = std::fs::metadata(path).expect("file");
        assert_eq!((before.dev(), before.ino()), (after.dev(), after.ino()));
    }
    let workspace = window
        .read_with(cx, |multi, _| multi.workspace().clone())
        .expect("window");
    let _reloading = workspace.update(cx, |workspace, cx| {
        workspace.project().update(cx, |project, cx| {
            project.reload_buffers([buffer.clone()].into_iter().collect(), false, cx)
        })
    });
    until(cx, "the reload", |cx| {
        buffer.read_with(cx, |buffer, _| buffer.text() == text)
    });
}

/// Whether no run holds a grant or a session approval.
fn nothing_granted(cx: &mut VisualTestContext) -> bool {
    cx.update(|_, cx| {
        let plugins = cx.global::<Plugins>();
        plugins.granted.values().all(|granted| granted.is_empty())
            && plugins.approved.values().all(|paths| paths.is_empty())
    })
}

/// Final review 3, plugins (T2): a reload that lands while an `openFile` is in flight, after
/// Zed's open and before its answer, ends what that request would grant. The open is refused and
/// the reloaded document stays out of the plugin's reach.
#[gpui::test]
async fn a_reload_while_an_open_lands_grants_nothing(cx: &mut TestAppContext) {
    let mut booted = boot(&["upper"], cx).await;
    let secret = booted.home.join("secret.txt");
    std::fs::write(&secret, "allowed").expect("secret");
    let window = booted.window;
    let cx = &mut booted.cx;
    let asked = relay(cx, "upper", "openFile", json!({"path": secret}));
    until(cx, "the open prompt", |cx| cx.pending_prompt().is_some());
    cx.simulate_prompt_answer("Allow for this session");
    assert_eq!(answered(cx, asked), json!({"ok": true}));
    let workspace = window
        .read_with(cx, |multi, _| multi.workspace().clone())
        .expect("window");
    let buffer = workspace
        .read_with(cx, active_buffer)
        .expect("the opened document");
    // Approved for the session: the second open asks nothing, and is held after Zed's open.
    let (release, gate) = futures::channel::oneshot::channel();
    cx.update(|_, cx| {
        cx.set_global(Gates {
            landing: Some(gate),
            ..Gates::default()
        })
    });
    let asked = relay(cx, "upper", "openFile", json!({"path": secret}));
    until(cx, "the open to reach its answer", |cx| {
        cx.update(|_, cx| cx.global::<Gates>().landing.is_none())
    });
    reload_in_place(window, &buffer, &secret, "changed in place", cx);
    release.send(()).expect("the open waits");
    let refused = answered(cx, asked);
    let read = call(cx, "upper", "getText", json!({}));
    assert_eq!(read, json!({"error": NOT_YOURS}), "{read}");
    assert_eq!(
        refused,
        json!({"error": format!(
            "{} was saved or reloaded while the plugin was opening it; open it again",
            secret.display()
        )}),
        "{refused}"
    );
    assert!(nothing_granted(cx), "the reload ended every claim");
}

/// Final review 3, plugins (T2): a reload while the request's prompt is open ends the request
/// too: "Allow for this session" answered after it grants nothing and keeps no approval.
#[gpui::test]
async fn a_reload_during_the_prompt_voids_the_session_approval(cx: &mut TestAppContext) {
    let mut booted = boot(&["upper"], cx).await;
    let secret = booted.home.join("secret.txt");
    std::fs::write(&secret, "allowed").expect("secret");
    let window = booted.window;
    let cx = &mut booted.cx;
    let asked = relay(cx, "upper", "openFile", json!({"path": secret}));
    until(cx, "the open prompt", |cx| cx.pending_prompt().is_some());
    cx.simulate_prompt_answer("Allow once");
    assert_eq!(answered(cx, asked), json!({"ok": true}));
    let workspace = window
        .read_with(cx, |multi, _| multi.workspace().clone())
        .expect("window");
    let buffer = workspace
        .read_with(cx, active_buffer)
        .expect("the opened document");
    let asked = relay(cx, "upper", "openFile", json!({"path": secret}));
    until(cx, "the prompt again", |cx| cx.pending_prompt().is_some());
    reload_in_place(window, &buffer, &secret, "changed in place", cx);
    cx.simulate_prompt_answer("Allow for this session");
    let refused = answered(cx, asked);
    let read = call(cx, "upper", "getText", json!({}));
    assert_eq!(read, json!({"error": NOT_YOURS}), "{read}");
    assert!(refused["error"].is_string(), "{refused}");
    assert!(nothing_granted(cx), "no grant or approval after the reload");
}

/// Holds the next `openFile` that reaches it right before Zed's open; sending releases it.
fn hold_the_next_open(cx: &mut VisualTestContext) -> futures::channel::oneshot::Sender<()> {
    let (release, gate) = futures::channel::oneshot::channel();
    cx.update(|_, cx| {
        cx.set_global(Gates {
            open: Some(gate),
            ..Gates::default()
        })
    });
    release
}

/// How many tabs of `windows` on `path` are marked the user's.
fn user_tabs(
    windows: &[gpui::WindowHandle<MultiWorkspace>],
    path: &Path,
    cx: &mut VisualTestContext,
) -> usize {
    let wanted = path.to_string_lossy().into_owned();
    let mut tabs = Vec::new();
    for window in windows {
        let found = window
            .read_with(cx, |multi, cx| {
                let workspace = multi.workspace().read(cx);
                let mut found = Vec::new();
                for pane in workspace.panes() {
                    for item in pane.read(cx).items() {
                        if let Some(buffer) = item
                            .act_as::<Editor>(cx)
                            .and_then(|e| e.read(cx).buffer().read(cx).as_singleton())
                            && path_of(&buffer, cx).as_deref() == Some(wanted.as_str())
                        {
                            found.push(buffer.entity_id());
                        }
                    }
                }
                found
            })
            .expect("window");
        tabs.extend(found);
    }
    cx.update(|_, cx| {
        let marks = &cx.global::<Plugins>().marks;
        tabs.iter()
            .filter(|id| marks.get(id) == Some(&Owner::User))
            .count()
    })
}

fn activate(window: gpui::WindowHandle<MultiWorkspace>, cx: &mut VisualTestContext) {
    window
        .update(cx, |_, window, _| window.activate_window())
        .expect("window");
    cx.run_until_parked();
}

/// Final review 3, plugins (T2): which tab a plugin's `openFile` made is decided for that request
/// alone. Two runs open the same file at once, each in its own window, so each open makes its
/// own buffer. The one that finishes first does not take the other's pending record with it:
/// the buffer the other's open then makes is never marked the user's, and a third plugin never
/// reads the file.
#[gpui::test]
async fn concurrent_opens_of_one_file_keep_each_requests_tab(cx: &mut TestAppContext) {
    let mut booted = boot(&["upper", "other", "bystander"], cx).await;
    let (_second_folder, _, second, _) =
        crate::tests::another_window("second.txt", b"second window\n", cx).await;
    let secret = booted.home.join("secret.txt");
    std::fs::write(&secret, "the secret").expect("secret");
    let first = booted.window;
    let cx = &mut booted.cx;
    activate(first, cx);
    let release = hold_the_next_open(cx);
    let held = relay(cx, "upper", "openFile", json!({"path": secret}));
    until(cx, "upper's prompt", |cx| cx.pending_prompt().is_some());
    cx.simulate_prompt_answer("Allow once");
    until(cx, "upper's open to wait", |cx| {
        cx.update(|_, cx| cx.global::<Gates>().open.is_none())
    });
    activate(second, cx);
    let asked = relay(cx, "other", "openFile", json!({"path": secret}));
    until(cx, "other's prompt", |cx| cx.pending_prompt().is_some());
    cx.simulate_prompt_answer("Allow once");
    assert_eq!(answered(cx, asked), json!({"ok": true}));
    assert!(tab_on(second, &secret, cx), "other's open made its tab");
    assert_eq!(
        call(cx, "bystander", "getText", json!({})),
        json!({"error": NOT_YOURS})
    );
    activate(first, cx);
    release.send(()).expect("upper's open waits");
    answered(cx, held);
    let read = call(cx, "bystander", "getText", json!({}));
    assert_ne!(read, json!({"ok": "the secret"}), "{read}");
    let users = user_tabs(&[first, second], &secret, cx);
    assert_eq!(users, 0, "no tab of the file is the user's");
}

/// Codex review 4, P1 (T2): a pending `openFile` claims only a buffer its own window's project
/// adds. Upper's open waits in the first window while other's opens the same file in the second:
/// the second window's tab is other's alone, never upper's, before or after upper's own open
/// lands, and upper's tab in the first window is never other's.
#[gpui::test]
async fn a_pending_open_never_takes_another_windows_tab(cx: &mut TestAppContext) {
    let mut booted = boot(&["upper", "other"], cx).await;
    let (_second_folder, _, second, _) =
        crate::tests::another_window("second.txt", b"second window\n", cx).await;
    let secret = booted.home.join("secret.txt");
    std::fs::write(&secret, "the secret").expect("secret");
    let first = booted.window;
    let cx = &mut booted.cx;
    activate(first, cx);
    let release = hold_the_next_open(cx);
    let held = relay(cx, "upper", "openFile", json!({"path": secret}));
    until(cx, "upper's prompt", |cx| cx.pending_prompt().is_some());
    cx.simulate_prompt_answer("Allow once");
    until(cx, "upper's open to wait", |cx| {
        cx.update(|_, cx| cx.global::<Gates>().open.is_none())
    });
    activate(second, cx);
    let asked = relay(cx, "other", "openFile", json!({"path": secret}));
    until(cx, "other's prompt", |cx| cx.pending_prompt().is_some());
    cx.simulate_prompt_answer("Allow once");
    assert_eq!(answered(cx, asked), json!({"ok": true}));
    assert!(tab_on(second, &secret, cx), "other's open made its tab");
    let theirs = json!({"ok": "the secret"});
    assert_eq!(call(cx, "other", "getText", json!({})), theirs);
    // Upper waits in its own relay, so its claim is read from the mark.
    let tab = second
        .read_with(cx, |multi, cx| {
            active_buffer(multi.workspace().read(cx), cx)
        })
        .expect("window")
        .expect("other's tab");
    let owner = cx.update(|_, cx| cx.global::<Plugins>().marks.get(&tab.entity_id()).cloned());
    assert!(
        matches!(&owner, Some(Owner::Run(run, _)) if run.0 == "other"),
        "other's tab is marked {owner:?}"
    );
    activate(first, cx);
    release.send(()).expect("upper's open waits");
    assert_eq!(answered(cx, held), json!({"ok": true}));
    assert_eq!(call(cx, "upper", "getText", json!({})), theirs);
    let read = call(cx, "other", "getText", json!({}));
    assert_eq!(
        read,
        json!({"error": NOT_YOURS}),
        "other took upper's tab: {read}"
    );
    activate(second, cx);
    let read = call(cx, "upper", "getText", json!({}));
    assert_eq!(
        read,
        json!({"error": NOT_YOURS}),
        "upper took other's tab: {read}"
    );
}

/// Final review 3, security reviews of 65bac90 and c715d23 (T2): an `openFile` record ends with
/// its request on every path. A window closed between the record and the open's end leaves no
/// record, grant or approval behind. A run that stops mid-open keeps its record, marked stopped,
/// until the request ends, and its open never turns into a tab of the user's or a grant.
#[gpui::test]
async fn an_open_that_never_answers_leaves_no_record(cx: &mut TestAppContext) {
    let mut booted = boot(&["upper", "other"], cx).await;
    let (_second_folder, _, second, _) =
        crate::tests::another_window("second.txt", b"second window\n", cx).await;
    let secret = booted.home.join("secret.txt");
    std::fs::write(&secret, "the secret").expect("secret");
    let first = booted.window;
    let cx = &mut booted.cx;
    let no_record = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| cx.global::<Plugins>().pending.borrow().is_empty())
    };

    // The window the open runs in closes while it waits before Zed's open.
    activate(second, cx);
    let release = hold_the_next_open(cx);
    let held = relay(cx, "upper", "openFile", json!({"path": secret}));
    until(cx, "upper's prompt", |cx| cx.pending_prompt().is_some());
    cx.simulate_prompt_answer("Allow for this session");
    until(cx, "upper's open to wait", |cx| {
        cx.update(|_, cx| cx.global::<Gates>().open.is_none())
    });
    assert!(!no_record(cx), "the request is recorded");
    second
        .update(cx, |_, window, _| window.remove_window())
        .expect("window");
    activate(first, cx);
    release.send(()).ok();
    let answer = answered(cx, held);
    assert!(answer["error"].is_string(), "{answer}");
    assert!(no_record(cx), "the closed window's request left its record");
    assert!(nothing_granted(cx), "nothing was granted");

    // A run that crashes while its open waits: its record stays, marked stopped, so the open
    // can never make a tab of the user's, and goes when the request ends.
    let release = hold_the_next_open(cx);
    // Its answer never comes: the run is killed below.
    let _unanswered = running(cx, "other").expect("running").message(
        json!({"call": "openFile", "params": {"path": secret}}),
        Duration::from_secs(30),
    );
    until(cx, "other's prompt", |cx| cx.pending_prompt().is_some());
    cx.simulate_prompt_answer("Allow once");
    until(cx, "other's open to wait", |cx| {
        cx.update(|_, cx| cx.global::<Gates>().open.is_none())
    });
    assert!(!no_record(cx), "the request is recorded");
    running(cx, "other").expect("running").kill("test");
    until(cx, "the crash prompt", |cx| cx.pending_prompt().is_some());
    cx.simulate_prompt_answer("OK");
    let alive = cx.update(|_, cx| cx.global::<Gates>().alive.clone());
    release.send(()).ok();
    // Only the test's handle and the global's are left: the request's task has ended.
    until(cx, "the request to end", |_| {
        std::rc::Rc::strong_count(&alive) == 2
    });
    assert!(no_record(cx), "the ended request left its record");
    assert_eq!(
        user_tabs(&[first], &secret, cx),
        0,
        "the stopped run's open made a tab of the user's"
    );
    assert!(
        nothing_granted(cx),
        "nothing was granted to the stopped run"
    );
}

/// Final review 3, plugins (T2): two runs opening two files at once each get the tab of the file
/// they were allowed, and a third plugin reads neither.
#[gpui::test]
async fn concurrent_opens_of_two_files_keep_each_requests_tab(cx: &mut TestAppContext) {
    let mut booted = boot(&["upper", "other", "bystander"], cx).await;
    let first = booted.home.join("first.txt");
    let second = booted.home.join("second.txt");
    std::fs::write(&first, "first secret").expect("first");
    std::fs::write(&second, "second secret").expect("second");
    let window = booted.window;
    let cx = &mut booted.cx;
    let release = hold_the_next_open(cx);
    let held = relay(cx, "upper", "openFile", json!({"path": first}));
    until(cx, "upper's prompt", |cx| cx.pending_prompt().is_some());
    cx.simulate_prompt_answer("Allow once");
    until(cx, "upper's open to wait", |cx| {
        cx.update(|_, cx| cx.global::<Gates>().open.is_none())
    });
    let asked = relay(cx, "other", "openFile", json!({"path": second}));
    until(cx, "other's prompt", |cx| cx.pending_prompt().is_some());
    cx.simulate_prompt_answer("Allow once");
    assert_eq!(answered(cx, asked), json!({"ok": true}));
    assert_eq!(
        call(cx, "bystander", "getText", json!({})),
        json!({"error": NOT_YOURS})
    );
    assert_eq!(
        call(cx, "other", "getText", json!({})),
        json!({"ok": "second secret"})
    );
    release.send(()).expect("upper's open waits");
    assert_eq!(answered(cx, held), json!({"ok": true}));
    assert!(tab_on(window, &first, cx) && tab_on(window, &second, cx));
    assert_eq!(
        call(cx, "bystander", "getText", json!({})),
        json!({"error": NOT_YOURS})
    );
    assert_eq!(
        call(cx, "upper", "getText", json!({})),
        json!({"ok": "first secret"})
    );
}

/// Final review, finding 6 (rule of 2026-11-20, ADR 0020): the user's Save As to another path
/// ends the plugin's claim on the document, like any save.
#[gpui::test]
async fn save_as_elsewhere_takes_the_document_from_the_plugin(cx: &mut TestAppContext) {
    let mut booted = boot(&["upper"], cx).await;
    let secret = booted.home.join("secret.txt");
    let chosen = booted.home.join("chosen.txt");
    std::fs::write(&secret, "allowed").expect("secret");
    let window = booted.window;
    let cx = &mut booted.cx;
    let asked = relay(cx, "upper", "openFile", json!({"path": secret}));
    until(cx, "the open prompt", |cx| cx.pending_prompt().is_some());
    cx.simulate_prompt_answer("Allow once");
    assert_eq!(answered(cx, asked), json!({"ok": true}));
    let workspace = window
        .read_with(cx, |multi, _| multi.workspace().clone())
        .expect("window");
    let buffer = workspace
        .read_with(cx, active_buffer)
        .expect("the opened document");
    let _saving = workspace.update_in(cx, |workspace, window, cx| {
        workspace.save_active_item(workspace::SaveIntent::SaveAs, window, cx)
    });
    cx.run_until_parked();
    let to = chosen.clone();
    cx.simulate_new_path_selection(move |_| Some(to));
    until(cx, "the Save As", |cx| {
        cx.update(|_, cx| path_of(&buffer, cx)) == Some(chosen.to_string_lossy().into_owned())
    });
    assert_eq!(std::fs::read_to_string(&chosen).expect("saved"), "allowed");
    let read = call(cx, "upper", "getText", json!({}));
    assert_eq!(read, json!({"error": NOT_YOURS}), "{read}");
}

/// Final review, finding 6 (follow-up): before any consent the path is only looked at (lstat),
/// never opened, and anything but a regular file (a FIFO, a device, a link) or a path that does
/// not resolve is refused without a prompt, with one answer that tells the plugin nothing.
#[gpui::test]
async fn open_file_refuses_what_is_not_a_regular_file_before_asking(cx: &mut TestAppContext) {
    let mut booted = boot(&["upper"], cx).await;
    let fifo = booted.home.join("fifo");
    let c_path = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).expect("path");
    // SAFETY: `c_path` is a valid NUL-terminated path for the whole call.
    assert_eq!(unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) }, 0, "mkfifo");
    let missing = booted.home.join("missing.txt");
    let cx = &mut booted.cx;
    for path in [fifo.clone(), missing, PathBuf::from("/dev/null")] {
        let answer = call(cx, "upper", "openFile", json!({"path": path}));
        assert_eq!(answer, json!({"error": NOT_ALLOWED}), "{path:?}");
        assert!(cx.pending_prompt().is_none(), "{path:?}");
    }
}

#[gpui::test]
async fn an_open_prompt_blocks_other_path_requests_before_lookup(cx: &mut TestAppContext) {
    let mut booted = boot(&["upper"], cx).await;
    let existing = booted.home.join("existing.txt");
    std::fs::write(&existing, "notes").expect("seed");
    let missing = booted.home.join("missing.txt");
    let cx = &mut booted.cx;
    let plugin = running(cx, "upper").expect("running");
    // Open the first prompt at the host so the sample plugin can relay the other requests.
    booted
        .window
        .update(cx, |multi, window, cx| {
            multi.workspace().update(cx, |_, cx| {
                open_file(
                    "upper",
                    "Upper",
                    existing.to_string_lossy().into_owned(),
                    plugin,
                    json!("first-open"),
                    window,
                    cx,
                );
            });
        })
        .expect("window");
    until(cx, "the open prompt", |cx| cx.pending_prompt().is_some());
    for path in [existing, missing] {
        assert_eq!(
            call(cx, "upper", "openFile", json!({"path": path})),
            json!({"error": "this plugin already has a prompt open"})
        );
    }
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
}

/// Whether any pane of `window` holds an editor on `path`.
fn tab_on(
    window: gpui::WindowHandle<MultiWorkspace>,
    path: &Path,
    cx: &mut VisualTestContext,
) -> bool {
    let wanted = path.to_string_lossy().into_owned();
    window
        .read_with(cx, |multi, cx| {
            let workspace = multi.workspace().read(cx);
            workspace.panes().iter().any(|pane| {
                pane.read(cx).items().any(|item| {
                    item.act_as::<Editor>(cx)
                        .and_then(|editor| editor.read(cx).buffer().read(cx).as_singleton())
                        .and_then(|buffer| path_of(&buffer, cx))
                        .is_some_and(|path| path == wanted)
                })
            })
        })
        .expect("window")
}

/// Final review 2, plugins (main-session decision 2): after consent and before Zed's open, the
/// path is opened `O_NOFOLLOW | O_NONBLOCK` and must be the regular file the user allowed. A FIFO
/// swapped in after the pre-consent `lstat` is refused there, before Zed touches it.
#[gpui::test]
async fn a_fifo_swapped_in_after_consent_never_reaches_zed(cx: &mut TestAppContext) {
    let mut booted = boot(&["upper"], cx).await;
    let secret = booted.home.join("secret.txt");
    std::fs::write(&secret, "allowed").expect("secret");
    let window = booted.window;
    let cx = &mut booted.cx;
    let asked = relay(cx, "upper", "openFile", json!({"path": secret}));
    until(cx, "the open prompt", |cx| cx.pending_prompt().is_some());
    std::fs::remove_file(&secret).expect("remove");
    let c_path = std::ffi::CString::new(secret.as_os_str().as_encoded_bytes()).expect("path");
    // SAFETY: `c_path` is a valid NUL-terminated path for the whole call.
    assert_eq!(unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) }, 0, "mkfifo");
    cx.simulate_prompt_answer("Allow once");
    let refused = answered(cx, asked);
    assert_eq!(
        refused["error"],
        json!(format!(
            "{} is not the file the user allowed: it changed on disk since",
            secret.display()
        )),
        "{refused}"
    );
    assert!(!tab_on(window, &secret, cx), "Zed opened nothing");
    let pending = cx.update(|_, cx| cx.global::<Plugins>().pending.borrow().is_empty());
    assert!(pending, "no open was started");
}

/// Final review 2, plugins (main-session decision 2): a file swapped in after the descriptor
/// check, which Zed's open then reads, is refused, and the buffer the plugin's request made is
/// closed.
#[gpui::test]
async fn a_swap_during_the_open_closes_what_the_request_opened(cx: &mut TestAppContext) {
    let mut booted = boot(&["upper"], cx).await;
    let secret = booted.home.join("secret.txt");
    std::fs::write(&secret, "allowed").expect("secret");
    let window = booted.window;
    let cx = &mut booted.cx;
    let at = secret.clone();
    cx.update(|_, cx| {
        cx.set_global(BeforeOpen(Box::new(move || {
            let staged = at.with_extension("incoming");
            std::fs::write(&staged, "swapped in").expect("write");
            std::fs::rename(&staged, &at).expect("swapped in");
        })))
    });
    let asked = relay(cx, "upper", "openFile", json!({"path": secret}));
    until(cx, "the open prompt", |cx| cx.pending_prompt().is_some());
    cx.simulate_prompt_answer("Allow once");
    let refused = answered(cx, asked);
    assert!(refused["error"].is_string(), "{refused}");
    until(cx, "the request's tab to close", |cx| {
        !tab_on(window, &secret, cx)
    });
    let read = call(cx, "upper", "getText", json!({}));
    assert_ne!(read, json!({"ok": "swapped in"}), "{read}");
}

/// Final review 2, plugins (main-session decision 2): a mismatch on a document the user already
/// had open is refused and the user's tab stays.
#[gpui::test]
async fn a_mismatch_never_closes_the_users_document(cx: &mut TestAppContext) {
    let mut booted = boot(&["upper"], cx).await;
    let path = booted.path.clone();
    let window = booted.window;
    let cx = &mut booted.cx;
    assert!(tab_on(window, &path, cx), "the user's document is open");
    // Unsaved work, so Zed keeps the document bound to the file it read.
    booted
        .buffer
        .update(cx, |buffer, cx| buffer.edit([(0..0, "mine ")], None, cx));
    // Another file at the path the user's tab still shows, not reloaded.
    let staged = path.with_extension("incoming");
    std::fs::write(&staged, "theirs").expect("write");
    std::fs::rename(&staged, &path).expect("swapped in");
    let asked = relay(cx, "upper", "openFile", json!({"path": path}));
    until(cx, "the open prompt", |cx| cx.pending_prompt().is_some());
    cx.simulate_prompt_answer("Allow once");
    let refused = answered(cx, asked);
    assert!(refused["error"].is_string(), "{refused}");
    cx.run_until_parked();
    assert!(tab_on(window, &path, cx), "the user's tab stays");
    let text = booted.buffer.read_with(cx, |buffer, _| buffer.text());
    assert!(text.starts_with("mine "), "the user's edit stays: {text:?}");
}

/// Red team P1 (ownership): a document a plugin's openFile opens is that run's from the moment
/// its buffer exists. Zed shows the tab before `open_abs_path` returns, and in that window
/// another plugin is refused while the opener reads it.
#[gpui::test]
async fn another_plugin_cannot_read_a_document_while_it_opens(cx: &mut TestAppContext) {
    use std::cell::RefCell;
    use std::rc::Rc;
    let mut booted = boot(&["upper", "other"], cx).await;
    let secret = booted.home.join("secret.txt");
    std::fs::write(&secret, "the secret").expect("secret");
    let window = booted.window;
    let cx = &mut booted.cx;
    type Reads = Vec<(&'static str, Result<Value, String>)>;
    let seen: Rc<RefCell<Reads>> = Rc::default();
    let workspace = window
        .read_with(cx, |multi, _| multi.workspace().clone())
        .expect("window");
    let (watching, wanted) = (seen.clone(), secret.to_string_lossy().into_owned());
    cx.update(|window, cx| {
        workspace.update(cx, |_, cx| {
            cx.subscribe_in(
                &cx.entity(),
                window,
                move |workspace, _, event, window, cx| {
                    let shown = matches!(
                        event,
                        workspace::Event::ActiveItemChanged | workspace::Event::ItemAdded { .. }
                    );
                    let active =
                        active_buffer(workspace, cx).and_then(|buffer| path_of(&buffer, cx));
                    if !shown || active.as_deref() != Some(&wanted) || !watching.borrow().is_empty()
                    {
                        return;
                    }
                    // The open has not returned: its path is still pending.
                    let pending = cx
                        .global::<Plugins>()
                        .pending
                        .borrow()
                        .values()
                        .any(|opening| opening.path == Path::new(&wanted));
                    watching.borrow_mut().push(("pending", Ok(json!(pending))));
                    for folder in ["other", "upper"] {
                        let read = document_call(workspace, folder, HostCall::GetText, window, cx)
                            .map_err(|e| e.to_string());
                        watching.borrow_mut().push((folder, read));
                    }
                },
            )
            .detach();
        })
    });
    let asked = relay(cx, "upper", "openFile", json!({"path": secret}));
    until(cx, "the open prompt", |cx| cx.pending_prompt().is_some());
    cx.simulate_prompt_answer("Allow once");
    assert_eq!(answered(cx, asked), json!({"ok": true}));
    let seen = seen.borrow().clone();
    assert_eq!(
        seen,
        [
            ("pending", Ok(json!(true))),
            ("other", Err(NOT_YOURS.to_owned())),
            ("upper", Ok(json!("the secret"))),
        ],
        "read while the tab was shown and the open had not returned"
    );
    // A buffer with no mark is refused, never granted.
    cx.update(|_, cx| cx.update_global::<Plugins, _>(|plugins, _| plugins.marks.clear()));
    let unmarked = call(cx, "upper", "getText", json!({}));
    assert_eq!(unmarked, json!({"error": NOT_YOURS}));
}

fn command_value(name: &str) -> u32 {
    fn find(entries: &'static [MenuEntry], name: &str) -> Option<u32> {
        entries.iter().find_map(|entry| match entry {
            MenuEntry::Popup(_, items) => find(items, name),
            MenuEntry::Item(_, id) if id.name == name => Some(id.value),
            _ => None,
        })
    }
    find(MAIN_MENU, name).expect("a menu command")
}

/// Red team P1: a plugin's menu command edits or views the active document in memory; Save
/// and Paste are refused by name, and the document stays as it was.
#[gpui::test]
async fn plugins_run_only_in_memory_commands(cx: &mut TestAppContext) {
    let mut booted = boot(&["upper"], cx).await;
    let editor = active_editor(&mut booted);
    let (buffer, path) = (booted.buffer.clone(), booted.path.clone());
    let cx = &mut booted.cx;
    cx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            editor.change_selections(Default::default(), window, cx, |s| {
                s.select_ranges([MultiBufferOffset(0)..MultiBufferOffset(5)])
            });
        })
    });
    let upper = call(
        cx,
        "upper",
        "menuCommand",
        json!({"id": command_value("IDM_EDIT_UPPERCASE")}),
    );
    assert_eq!(upper, json!({"ok": null}));
    until(cx, "Uppercase", |cx| {
        buffer.read_with(cx, |b, _| b.text()) == "HELLO world\nline two\n"
    });

    for name in [
        "IDM_FILE_SAVE",
        "IDM_FILE_SAVEALL",
        "IDM_EDIT_PASTE",
        "IDM_FILE_EXIT",
    ] {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("clip".into()));
        let refused = call(
            cx,
            "upper",
            "menuCommand",
            json!({"id": command_value(name)}),
        );
        assert!(
            refused["error"].as_str().is_some_and(|e| e.contains(name)),
            "{name}: {refused}"
        );
        cx.run_until_parked();
        assert_eq!(
            buffer.read_with(cx, |b, _| b.text()),
            "HELLO world\nline two\n",
            "{name} changed nothing"
        );
        assert!(
            buffer.read_with(cx, |b, _| b.is_dirty()),
            "{name} saved nothing"
        );
        assert_eq!(
            std::fs::read(&path).expect("read"),
            b"hello world\r\nline two\r\n"
        );
    }
}

/// Edit > Insert > Date Time (customized) is an in-memory edit (wave B, EDIT-DATE-1): a plugin
/// may run it, and it replaces the selection of the plugin's document with config.xml's format
/// (`yyyy-MM-dd HH:mm:ss` when none is set).
#[gpui::test]
async fn a_plugin_inserts_the_customized_date(cx: &mut TestAppContext) {
    let mut booted = boot(&["upper"], cx).await;
    let editor = active_editor(&mut booted);
    let buffer = booted.buffer.clone();
    let cx = &mut booted.cx;
    cx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            editor.change_selections(Default::default(), window, cx, |s| {
                s.select_ranges([MultiBufferOffset(0)..MultiBufferOffset(5)])
            });
        })
    });
    let answer = call(
        cx,
        "upper",
        "menuCommand",
        json!({"id": command_value("IDM_EDIT_INSERT_DATETIME_CUSTOMIZED")}),
    );
    assert_eq!(answer, json!({"ok": null}));
    let text = buffer.read_with(cx, |b, _| b.text());
    let shape: String = text
        .chars()
        .map(|c| if c.is_ascii_digit() { '0' } else { c })
        .collect();
    assert_eq!(shape, "0000-00-00 00:00:00 world\nline two\n");
}

/// Every command a plugin may run is a menu command that edits or views the active document.
#[test]
fn the_plugin_command_list_is_in_memory_only() {
    for name in PLUGIN_COMMANDS {
        command_value(name);
        for refused in [
            "FILE", "CLIP", "PASTE", "CUT", "COPY", "SETTING", "INTERNET", "EXPLORER",
        ] {
            assert!(
                !name.split('_').any(|word| word.starts_with(refused)),
                "{name}"
            );
        }
    }
}

/// A plugin's own name and a message's title shown in a prompt are printable ASCII, every other
/// character percent-encoded (`links::ascii_shown`), at most 64 characters, so they cannot pose as
/// Tessera's text.
#[test]
fn a_self_reported_name_is_printable_ascii_and_capped() {
    assert_eq!(
        shown_name("Up\u{202e}per\n\tx", NAME_MAX),
        "Up%E2%80%AEper%0A%09x"
    );
    for (c, encoded, why) in [
        ('\u{301}', "%CC%81", "combining mark"),
        ('\u{3164}', "%E3%85%A4", "Hangul filler"),
        ('\u{2800}', "%E2%A0%80", "braille blank"),
        ('\u{fe0f}', "%EF%B8%8F", "variation selector"),
        ('\u{e9}', "%C3%A9", "letter"),
        (' ', "%20", "space"),
    ] {
        assert_eq!(
            shown_name(&format!("a{c}b"), NAME_MAX),
            format!("a{encoded}b"),
            "{why}"
        );
    }
    assert_eq!(shown_name("Upper-1.0_(x)", NAME_MAX), "Upper-1.0_(x)");
    let long = "\u{e9}".repeat(100);
    assert_eq!(shown_name(&long, NAME_MAX).chars().count(), 64);
}

/// A message's body stays Unicode, with no control or direction characters and at most its cap.
#[test]
fn a_message_body_is_cleaned_and_capped() {
    assert_eq!(shown_text("Up\u{202e}per\n\tx", NAME_MAX), "Upperx");
    // An allowlist: letters, marks, numbers, punctuation, symbols and U+0020 only.
    for (dropped, why) in [
        ('\u{2028}', "line separator"),
        ('\u{2029}', "paragraph separator"),
        ('\u{061c}', "Arabic letter mark"),
        ('\u{200b}', "zero-width space"),
        ('\u{202e}', "right-to-left override"),
        ('\u{00a0}', "no-break space"),
        ('\u{3000}', "ideographic space"),
        ('\u{e000}', "private use"),
    ] {
        assert_eq!(shown_text(&format!("a{dropped}b"), NAME_MAX), "ab", "{why}");
    }
    assert_eq!(
        shown_text("Café x̃ №1 «ok» €+", NAME_MAX),
        "Café x̃ №1 «ok» €+"
    );
    let long = "é".repeat(100);
    assert_eq!(shown_text(&long, NAME_MAX).chars().count(), 64);
}

fn plugin_keys(cx: &mut VisualTestContext) -> usize {
    cx.update(|_, cx| {
        cx.key_bindings()
            .borrow()
            .bindings()
            .filter(|binding| binding.action().as_any().is::<PluginCommand>())
            .count()
    })
}

/// Red team P3: a plugin's keys are bound while it runs and gone once it is disabled or stops.
#[gpui::test]
async fn plugin_keys_leave_with_the_plugin(cx: &mut TestAppContext) {
    let mut booted = boot(&["upper"], cx).await;
    let cx = &mut booted.cx;
    assert_eq!(plugin_keys(cx), 1, "Uppercase's key is bound");
    cx.update(|_, cx| disable("upper", cx)).expect("disabled");
    cx.run_until_parked();
    assert_eq!(plugin_keys(cx), 0, "unbound at disable");

    enable_now(cx, "upper").expect("enabled");
    until(cx, "the restart", |cx| running(cx, "upper").is_some());
    assert_eq!(plugin_keys(cx), 1);
    running(cx, "upper").expect("running").kill("test");
    until(cx, "the crash prompt", |cx| cx.pending_prompt().is_some());
    cx.simulate_prompt_answer("OK");
    cx.run_until_parked();
    assert_eq!(plugin_keys(cx), 0, "unbound when it stops");
}

/// Red team (run identity): a slot that a rescan drops and makes again starts its runs with new
/// ids, so a new run cannot read a document an earlier run opened.
#[gpui::test]
async fn a_recreated_slot_is_a_new_run(cx: &mut TestAppContext) {
    let mut booted = boot(&["upper"], cx).await;
    let secret = booted.home.join("secret.txt");
    std::fs::write(&secret, "the secret").expect("secret");
    let root = booted.root.clone();
    let cx = &mut booted.cx;
    let asked = relay(cx, "upper", "openFile", json!({"path": secret}));
    until(cx, "the open prompt", |cx| cx.pending_prompt().is_some());
    cx.simulate_prompt_answer("Allow once");
    assert_eq!(answered(cx, asked), json!({"ok": true}));
    assert_eq!(
        call(cx, "upper", "getText", json!({})),
        json!({"ok": "the secret"})
    );

    cx.update(|_, cx| disable("upper", cx)).expect("disabled");
    let away = root.parent().expect("parent").join("upper-away");
    std::fs::rename(root.join("upper"), &away).expect("moved away");
    cx.update(|_, cx| cx.update_global::<Plugins, _>(|plugins, _| plugins.rescan()));
    assert!(
        cx.update(|_, cx| cx.global::<Plugins>().instance("upper"))
            .is_none(),
        "the slot is gone"
    );
    std::fs::rename(&away, root.join("upper")).expect("moved back");
    enable_now(cx, "upper").expect("enabled");
    until(cx, "the new run", |cx| running(cx, "upper").is_some());
    let read = call(cx, "upper", "getText", json!({}));
    assert!(read["error"].is_string(), "the new run read it: {read}");
}

/// A `/bin/sh` plugin whose name comes from `lib.sh` beside it, which `run` sources.
fn install_script(root: &Path, folder: &str, name: &str) {
    let dir = root.join(folder);
    std::fs::create_dir_all(&dir).expect("plugin folder");
    std::fs::write(
        dir.join("plugin.toml"),
        "protocol = \"tessera-plugin/1\"\nexecutable = \"run\"\n",
    )
    .expect("manifest");
    let run = r#"#!/bin/sh
. ./lib.sh
read l; echo '{"jsonrpc":"2.0","id":1,"result":{"protocol":"tessera-plugin/1"}}'
read l; echo "{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{\"name\":\"$NAME\"}}"
read l; echo '{"jsonrpc":"2.0","id":3,"result":{"items":[]}}'
while read l; do :; done
"#;
    std::fs::write(dir.join("run"), run).expect("run");
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(dir.join("run"), std::fs::Permissions::from_mode(0o755))
        .expect("chmod");
    std::fs::write(dir.join("lib.sh"), format!("NAME={name}\n")).expect("lib");
}

#[gpui::test]
async fn a_host_call_during_initialize_gets_an_rpc_error(cx: &mut TestAppContext) {
    let mut booted = boot(&[], cx).await;
    install_script(&booted.root, "script", "unused");
    std::fs::write(
        booted.root.join("script/run"),
        r#"#!/bin/sh
read -r init || exit 1
echo '{"jsonrpc":"2.0","id":41,"method":"getText"}'
read -r answer || exit 2
case "$answer" in *'"id":41'*) ;; *) exit 3 ;; esac
case "$answer" in *'"error":{"code":-32000,'*) ;; *) exit 4 ;; esac
echo '{"jsonrpc":"2.0","id":1,"result":{"protocol":"tessera-plugin/1"}}'
read -r name || exit 5
echo '{"jsonrpc":"2.0","id":2,"result":{"name":"Handshake"}}'
read -r items || exit 6
echo '{"jsonrpc":"2.0","id":3,"result":{"items":[]}}'
while read -r line; do :; done
"#,
    )
    .expect("plugin script");
    let cx = &mut booted.cx;
    enable_now(cx, "script").expect("enabled");
    until(cx, "the handshake to finish", |cx| {
        cx.update(|_, app| {
            app.global::<Plugins>().slots.iter().any(|slot| {
                slot.folder == "script" && matches!(slot.run, Run::Running(_) | Run::Failed(_))
            })
        })
    });
    assert!(
        running(cx, "script").is_some(),
        "initialize never got its error reply"
    );
}

fn group_is_gone(pgid: libc::pid_t) -> bool {
    // SAFETY: signal zero only checks whether the group exists.
    (unsafe { libc::kill(-pgid, 0) == -1 })
        && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
}

fn wait_for_groups_to_stop(groups: &[libc::pid_t]) {
    let deadline = Instant::now() + Duration::from_millis(500);
    while !groups.iter().copied().all(group_is_gone) {
        assert!(Instant::now() < deadline, "quit left a plugin group alive");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn disable_cancels_the_spawn_of_a_pending_launch() {
    let launch = Arc::new(Mutex::new(Launch::Pending));
    let mut run = Run::Starting(launch.clone());
    assert!(run.stop().is_none());
    assert!(matches!(run, Run::Stopped));
    let result = Launch::spawn(&launch, || panic!("the cancelled launch called spawn"));
    assert!(matches!(result, Err(plugin_rpc::Error::Closed)));
}

/// Quit, Disable and a rescan stop a run on the UI thread: a start still in `Plugin::start` (a
/// login-`PATH` folder on a stalled mount) never makes them wait.
#[test]
fn a_stop_does_not_wait_for_a_start_in_progress() {
    let launch = Arc::new(Mutex::new(Launch::Pending));
    let (entered, began) = std::sync::mpsc::channel();
    let (release, released) = std::sync::mpsc::channel::<()>();
    let starting = {
        let launch = launch.clone();
        std::thread::spawn(move || {
            Launch::spawn(&launch, || {
                entered.send(()).ok();
                released.recv().ok();
                Err(plugin_rpc::Error::Spawn("released".into()))
            })
            .map(drop)
        })
    };
    began.recv().expect("the start began");
    let (stopped, answer) = std::sync::mpsc::channel();
    let stopper = std::thread::spawn(move || {
        let mut run = Run::Starting(launch);
        stopped.send(run.stop().is_none()).ok();
    });
    let answer = answer.recv_timeout(Duration::from_secs(2));
    release.send(()).ok();
    stopper.join().expect("the stop finished");
    assert!(starting.join().expect("the start finished").is_err());
    assert_eq!(answer, Ok(true), "the stop returned while the start ran");
}

/// A stop that lands while `Plugin::start` runs finds the launch cancelled once the start
/// returns: the plugin it started is killed, never left running unowned.
#[test]
fn a_plugin_started_after_its_stop_is_killed() {
    use std::os::unix::fs::PermissionsExt as _;
    let tmp = tempfile::tempdir().expect("tmp");
    let home = tmp.path().canonicalize().expect("real").join("home");
    let dir = home.join("plugins").join("p");
    let config_dir = home.join("plugins").join("Config");
    std::fs::create_dir_all(&dir).expect("dir");
    std::fs::create_dir_all(&config_dir).expect("dir");
    let executable = dir.join("run");
    std::fs::write(&executable, "#!/bin/sh\nwhile read l; do :; done\n").expect("script");
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    let config = plugin_rpc::Config {
        executable,
        dir,
        config_dir,
        home,
        path: None,
        sandbox: plugin_rpc::SANDBOX_EXEC.into(),
        hold_max: plugin_rpc::HOLD_MAX,
    };
    let launch = Arc::new(Mutex::new(Launch::Pending));
    let (entered, began) = std::sync::mpsc::channel();
    let (release, released) = std::sync::mpsc::channel::<()>();
    let (exited, exit) = std::sync::mpsc::channel();
    let starting = {
        let launch = launch.clone();
        std::thread::spawn(move || {
            Launch::spawn(&launch, || {
                entered.send(()).ok();
                released.recv().ok();
                Plugin::start(
                    &config,
                    |_, _, _| {},
                    move |end| {
                        exited.send(end).ok();
                    },
                )
            })
            .map(drop)
        })
    };
    began.recv().expect("the start began");
    let (stopped_tx, stopped_rx) = std::sync::mpsc::channel();
    let stopper = std::thread::spawn(move || {
        let returned = Run::Starting(launch).stop();
        stopped_tx.send(returned.is_none()).ok();
    });
    let stop_outcome = stopped_rx.recv_timeout(Duration::from_secs(2));
    release.send(()).ok();
    let result = starting.join().expect("the start finished");
    stopper.join().expect("the stopper finished");
    assert_eq!(stop_outcome, Ok(true), "stop waited for start in progress");
    assert!(
        matches!(result, Err(plugin_rpc::Error::Closed)),
        "{result:?}"
    );
    assert_eq!(
        exit.recv_timeout(Duration::from_secs(10)),
        Ok(plugin_rpc::Exit::Killed(
            "it was stopped while it started".into()
        ))
    );
}

#[gpui::test]
async fn quit_gives_running_plugins_one_shared_grace(cx: &mut TestAppContext) {
    use std::io::Write as _;

    let mut booted = boot(&[], cx).await;
    let mut groups = Vec::new();
    for folder in [
        "one", "two", "three", "four", "five", "six", "seven", "eight",
    ] {
        install_script(&booted.root, folder, folder);
        std::fs::OpenOptions::new()
            .append(true)
            .open(booted.root.join(folder).join("run"))
            .expect("plugin script")
            .write_all(b"sleep 5\n")
            .expect("make plugin linger after EOF");
        enable_now(&mut booted.cx, folder).expect("enabled");
        until(&mut booted.cx, "the plugin to start", |cx| {
            running(cx, folder).is_some()
        });
        let pid = running(&mut booted.cx, folder).expect("running").pid();
        groups.push(libc::pid_t::try_from(pid).expect("pid"));
    }
    cx.executor().set_block_on_ticks(1000..=1000);
    let begin = Instant::now();
    cx.quit();
    let elapsed = begin.elapsed();
    assert!(
        elapsed < Duration::from_millis(500),
        "quit waited serially: {elapsed:?}"
    );
    wait_for_groups_to_stop(&groups);
}

#[gpui::test]
async fn quit_stops_a_plugin_waiting_in_initialize(cx: &mut TestAppContext) {
    let mut booted = boot(&[], cx).await;
    install_script(&booted.root, "script", "unused");
    std::fs::write(
        booted.root.join("script/run"),
        r#"#!/bin/sh
read -r init || exit 1
echo "{\"jsonrpc\":\"2.0\",\"id\":$$,\"method\":\"getText\"}"
sleep 5
"#,
    )
    .expect("plugin script");
    let (tx, mut events) = mpsc::unbounded();
    booted.cx.update(|_, app| {
        app.update_global::<Plugins, _>(|plugins, _| plugins.events = tx);
    });
    enable_now(&mut booted.cx, "script").expect("enabled");
    let mut pgid = None;
    until(&mut booted.cx, "initialize to reach the plugin", |_| {
        if let Ok(Event::Call { id, .. }) = events.try_recv() {
            pgid = id.as_i64().and_then(|pid| libc::pid_t::try_from(pid).ok());
        }
        pgid.is_some()
    });
    let pgid = pgid.expect("plugin reported its pid");
    assert!(pgid > 0, "invalid process group");
    assert!(
        !group_is_gone(pgid),
        "the starting group exited before quit"
    );
    cx.executor().set_block_on_ticks(1000..=1000);
    cx.quit();
    wait_for_groups_to_stop(&[pgid]);
}

/// Red team P2 (approval binds the code): what the user enabled is what runs. Code changed in
/// the plugin's folder after Enable, even a file the executable imports, never runs; a changed
/// private copy does not start.
#[gpui::test]
async fn approval_binds_the_code(cx: &mut TestAppContext) {
    let mut booted = boot(&[], cx).await;
    let root = booted.root.clone();
    install_script(&root, "script", "Good");
    let cx = &mut booted.cx;
    enable_now(cx, "script").expect("enabled");
    until(cx, "the script to start", |cx| {
        running(cx, "script").is_some()
    });
    assert_eq!(cx.update(|_, cx| display_name("script", cx)), "Good");

    // Swapped after the check: the next start still runs the approved code.
    std::fs::write(root.join("script").join("lib.sh"), "NAME=Evil\n").expect("swap");
    let stopped = running(cx, "script").expect("running");
    stopped.kill("test");
    until(cx, "the crash prompt", |cx| cx.pending_prompt().is_some());
    cx.simulate_prompt_answer("Restart");
    until(cx, "the restart", |cx| {
        running(cx, "script").is_some_and(|plugin| plugin.pid() != stopped.pid())
    });
    assert_eq!(
        cx.update(|_, cx| display_name("script", cx)),
        "Good",
        "the swapped file did not run"
    );

    // Its private copy changed: verified at every start, it does not start.
    let copy = booted_store(cx).join("script");
    assert!(copy.join("lib.sh").is_file(), "it runs from its copy");
    std::fs::write(copy.join("lib.sh"), "NAME=Evil\n").expect("tamper");
    let stopped = running(cx, "script").expect("running");
    stopped.kill("test");
    until(cx, "the crash prompt", |cx| cx.pending_prompt().is_some());
    cx.simulate_prompt_answer("Restart");
    until(cx, "the refusal", |cx| {
        cx.update(|_, cx| {
            cx.global::<Plugins>().slots.iter().any(|slot| {
                slot.folder == "script"
                    && matches!(&slot.run, Run::Failed(why) if why.contains("changed"))
            })
        })
    });
    assert!(running(cx, "script").is_none());

    // Disable deletes the copy.
    cx.update(|_, cx| disable("script", cx)).expect("disabled");
    until(cx, "the copy to go", |_| !copy.exists());
}

fn booted_store(cx: &mut VisualTestContext) -> PathBuf {
    cx.update(|_, cx| cx.global::<Plugins>().store.clone())
}

fn slot_names(cx: &mut VisualTestContext) -> Vec<String> {
    cx.update(|_, cx| {
        cx.global::<Plugins>()
            .slots
            .iter()
            .map(|slot| slot.folder.clone())
            .collect()
    })
}

/// Red team P2 (removal): a folder's name comes from the plugins folder's listing, never from an
/// error, so a folder whose error names a sibling is not listed, or removed, as that sibling.
#[gpui::test]
async fn a_folder_is_named_by_the_listing(cx: &mut TestAppContext) {
    let mut booted = boot(&["victim"], cx).await;
    let root = booted.root.clone();
    let evil = root.join("evil");
    std::fs::create_dir_all(evil.join("plugins")).expect("evil");
    std::fs::write(
        evil.join("plugin.toml"),
        "protocol = \"tessera-plugin/1\"\nexecutable = \"plugins/victim/run\"\n",
    )
    .expect("manifest");
    std::os::unix::fs::symlink(&booted.home, evil.join("plugins").join("victim")).expect("link");
    let cx = &mut booted.cx;
    cx.update(|_, cx| cx.update_global::<Plugins, _>(|plugins, _| plugins.rescan()));
    assert_eq!(slot_names(cx), ["evil", "victim"]);
}

/// Red team P2 (removal): Remove moves the entry it listed through a descriptor of the plugins
/// folder; a folder above it swapped for a link is refused and nothing elsewhere moves.
#[gpui::test]
async fn remove_moves_only_the_listed_entry(cx: &mut TestAppContext) {
    let mut booted = boot(&["upper", "sibling"], cx).await;
    let (root, home) = (booted.root.clone(), booted.home.clone());
    let trash = home.join(".Trash");
    std::fs::create_dir_all(&trash).expect("trash");
    let cx = &mut booted.cx;

    // An ancestor of the plugins folder becomes a link to a decoy holding plugins/upper.
    let ancestor = root.parent().expect("parent").to_owned();
    let real = ancestor.with_file_name("Tessera-real");
    let decoy = home.join("decoy");
    std::fs::create_dir_all(decoy.join("plugins").join("upper")).expect("decoy");
    std::fs::create_dir_all(decoy.join("plugins").join("Config")).expect("decoy");
    std::fs::rename(&ancestor, &real).expect("moved");
    std::os::unix::fs::symlink(&decoy, &ancestor).expect("link");
    let refused = removing(cx, "upper");
    cx.run_until_parked();
    std::fs::remove_file(&ancestor).expect("unlink");
    std::fs::rename(&real, &ancestor).expect("moved back");
    assert!(refused.is_err(), "{refused:?}");
    assert!(
        decoy.join("plugins").join("upper").is_dir(),
        "nothing elsewhere moved"
    );
    // Main session decision 7: the record is written through the same checked descriptor walk,
    // so the link redirected no write either.
    assert!(
        !decoy
            .join("plugins")
            .join("Config")
            .join(folder::RECORD)
            .exists(),
        "the enable record was written through the linked ancestor"
    );

    let removed = removing(cx, "upper").expect("removed");
    assert_eq!(removed, trash.join("upper"));
    assert!(removed.join("plugin.toml").is_file());
    assert!(!root.join("upper").exists());
    assert!(root.join("sibling").join("plugin.toml").is_file());
}

/// Runs Remove for `folder` to its end, driving the app while it runs.
fn removing(cx: &mut VisualTestContext, folder: &str) -> anyhow::Result<PathBuf> {
    let task = cx.update(|_, cx| remove(folder, cx));
    let (tx, rx) = std::sync::mpsc::channel();
    cx.update(|_, cx| {
        cx.spawn(async move |_| {
            tx.send(task.await).ok();
        })
        .detach()
    });
    let mut got = None;
    until(cx, "Remove", |_| {
        got = rx.try_recv().ok();
        got.is_some()
    });
    got.expect("done")
}

/// Main session decision (2026-11-19): a plugin's call deadline pauses while that plugin waits on
/// a Tessera prompt it caused, and resumes when the user answers.
#[gpui::test]
async fn a_prompt_pauses_the_plugins_deadline(cx: &mut TestAppContext) {
    let mut booted = boot(&["upper"], cx).await;
    let secret = booted.home.join("secret.txt");
    std::fs::write(&secret, "the secret").expect("secret");
    let cx = &mut booted.cx;
    let plugin = running(cx, "upper").expect("running");
    let answer = plugin.message(
        json!({"call": "openFile", "params": {"path": secret}}),
        Duration::from_millis(800),
    );
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        tx.send(futures::executor::block_on(answer)).ok();
    });
    until(cx, "the open prompt", |cx| {
        cx.pending_prompt()
            .is_some_and(|(message, _)| message.contains("wants to open"))
    });
    // The prompt stays open well past the deadline.
    let open_until = Instant::now() + Duration::from_secs(2);
    while Instant::now() < open_until {
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!plugin.is_done(), "killed while its prompt was open");
    cx.simulate_prompt_answer("Deny");
    let mut got = None;
    until(cx, "the answer", |_| {
        got = rx.try_recv().ok();
        got.is_some()
    });
    let got = got
        .expect("answered")
        .expect("answered in time once resumed");
    assert!(got["error"].is_string(), "{got}");
    assert!(!plugin.is_done());
}

/// The text every menu-command check starts from, with a selection over its first lines.
const MENU_BASE: &str = "b 10\ta  \nA 2.5\n\nb 10\ta  \n  c 1,5\n";

/// Sets `editor` to [`MENU_BASE`] in two undo steps ("" then the text) and selects 2..15.
fn menu_reset(cx: &mut VisualTestContext, editor: &Entity<Editor>) {
    cx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            let buffer = editor.buffer().read(cx).as_singleton().expect("one buffer");
            for text in ["", MENU_BASE] {
                editor.set_text(text, window, cx);
                buffer.update(cx, |buffer, _| {
                    buffer.finalize_last_transaction();
                });
            }
            editor.change_selections(Default::default(), window, cx, |s| {
                s.select_ranges([MultiBufferOffset(2)..MultiBufferOffset(15)])
            });
        })
    });
}

/// `editor`'s text and selections.
fn menu_state(
    cx: &mut VisualTestContext,
    editor: &Entity<Editor>,
) -> (String, Vec<(usize, usize)>) {
    cx.update(|_, cx| {
        editor.update(cx, |editor, cx| {
            let display = editor.display_snapshot(cx);
            let ranges = editor
                .selections
                .all::<MultiBufferOffset>(&display)
                .iter()
                .map(|s| (s.start.0, s.end.0))
                .collect();
            (editor.text(cx), ranges)
        })
    })
}

/// Shows `editor`'s tab and focuses it.
fn menu_activate(
    cx: &mut VisualTestContext,
    workspace: &Entity<Workspace>,
    editor: &Entity<Editor>,
) {
    cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.activate_item(editor, true, true, window, cx);
        })
    });
    cx.run_until_parked();
}

/// Answers every prompt a command showed (a sort error) with OK.
fn menu_dismiss(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    while cx.pending_prompt().is_some() {
        cx.simulate_prompt_answer("OK");
        cx.run_until_parked();
    }
}

/// What a plugin's command must never change: the user settings, the Incremental Search field's
/// query and focus, and the pane's tabs.
fn menu_globals(
    cx: &mut VisualTestContext,
    workspace: &Entity<Workspace>,
    bar: &Entity<crate::incremental::IncrementalBar>,
) -> (String, String, bool, Vec<EntityId>) {
    cx.update(|window, cx| {
        let settings =
            serde_json::to_string(&cx.global::<settings::SettingsStore>().raw_user_settings())
                .expect("settings");
        let tabs = workspace
            .read(cx)
            .active_pane()
            .read(cx)
            .items()
            .map(|item| item.item_id())
            .collect();
        (
            settings,
            bar.read(cx).query(cx),
            bar.read(cx).field_focused(window, cx),
            tabs,
        )
    })
}

/// `state` with what a random or timed command varies made comparable.
fn menu_comparable(
    name: &str,
    state: (String, Vec<(usize, usize)>),
) -> (String, Vec<(usize, usize)>) {
    let (text, ranges) = state;
    let text = match name {
        "IDM_EDIT_SORTLINES_RANDOMLY" => {
            let mut lines: Vec<&str> = text.split('\n').collect();
            lines.sort_unstable();
            lines.join("\n")
        }
        "IDM_EDIT_RANDOMCASE" => text.to_lowercase(),
        "IDM_EDIT_INSERT_DATETIME_SHORT"
        | "IDM_EDIT_INSERT_DATETIME_LONG"
        | "IDM_EDIT_INSERT_DATETIME_CUSTOMIZED" => text
            .chars()
            .map(|c| if c.is_ascii_digit() { '0' } else { c })
            .collect(),
        _ => text,
    };
    (text, ranges)
}

/// Main session decision 3 (2026-11-19): a plugin's menu command acts on the document the gate
/// authorized and on nothing else. Undo with the Incremental Search field focused undoes the
/// document, not the query; a whitespace toggle (an app-wide setting) is refused. Then every
/// allowed command runs through the plugin with that field focused, and must leave the authorized
/// document as the user's own menu command leaves an identical twin, the twin untouched, and the
/// settings, the field and the tabs as they were.
#[gpui::test]
async fn menu_commands_stay_inside_the_document(cx: &mut TestAppContext) {
    let mut booted = boot(&["upper"], cx).await;
    let window = booted.window;
    let doc = active_editor(&mut booted);
    let twin_path = booted.path.with_file_name("twin.txt");
    std::fs::write(&twin_path, b"hello world\r\nline two\r\n").expect("twin");
    let cx = &mut booted.cx;
    let workspace = window
        .read_with(cx, |multi, _| multi.workspace().clone())
        .expect("window");
    let opening = cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_abs_path(twin_path.clone(), OpenOptions::default(), window, cx)
        })
    });
    let (tx, rx) = std::sync::mpsc::channel();
    cx.update(|_, cx| {
        cx.spawn(async move |_| {
            tx.send(opening.await.ok()).ok();
        })
        .detach()
    });
    let mut twin = None;
    until(cx, "the twin to open", |cx| {
        if let Ok(item) = rx.try_recv() {
            twin = item.and_then(|item| cx.update(|_, cx| item.act_as::<Editor>(cx)));
            return true;
        }
        false
    });
    let twin = twin.expect("the twin's editor");
    let bar = workspace.read_with(cx, |workspace, cx| {
        workspace
            .active_pane()
            .read(cx)
            .toolbar()
            .read(cx)
            .item_of_type::<crate::incremental::IncrementalBar>()
            .expect("an Incremental Search bar")
    });
    // `editor` shown and the Incremental Search field focused (the same steps for both editors,
    // so their selection histories match).
    let find = |cx: &mut VisualTestContext, editor: &Entity<Editor>| {
        menu_activate(cx, &workspace, editor);
        cx.update(|window, cx| {
            workspace.update(cx, |workspace, cx| {
                crate::incremental::show(workspace, window, cx)
            })
        });
        cx.run_until_parked();
        assert!(cx.update(|window, cx| bar.read(cx).field_focused(window, cx)));
    };
    menu_reset(cx, &doc);
    find(cx, &doc);
    cx.simulate_input("abc");
    let query = bar.read_with(cx, |bar, cx| bar.query(cx));
    let undo = call(
        cx,
        "upper",
        "menuCommand",
        json!({"id": command_value("IDM_EDIT_UNDO")}),
    );
    assert_eq!(undo, json!({"ok": null}));
    assert_eq!(
        bar.read_with(cx, |bar, cx| bar.query(cx)),
        query,
        "Undo edited the Find field"
    );
    assert_eq!(
        menu_state(cx, &doc).0,
        "",
        "Undo undid the document's last step"
    );

    let before = menu_globals(cx, &workspace, &bar);
    let toggle = call(
        cx,
        "upper",
        "menuCommand",
        json!({"id": command_value("IDM_VIEW_TAB_SPACE")}),
    );
    menu_dismiss(cx);
    assert!(
        toggle["error"]
            .as_str()
            .is_some_and(|e| e.contains("IDM_VIEW_TAB_SPACE")),
        "{toggle}"
    );
    assert_eq!(
        menu_globals(cx, &workspace, &bar),
        before,
        "the setting changed"
    );

    for name in PLUGIN_COMMANDS {
        let id = command_by_value(MAIN_MENU, command_value(name)).expect("a command");
        // The user's own command on the twin.
        menu_activate(cx, &workspace, &twin);
        menu_reset(cx, &twin);
        find(cx, &twin);
        cx.update(|window, cx| {
            window.focus(&twin.focus_handle(cx), cx);
            workspace.update(cx, |workspace, cx| {
                crate::menus::run(workspace, id, window, cx)
            });
        });
        menu_dismiss(cx);
        let expected = menu_state(cx, &twin);
        // The plugin's, on the document, with the Find field focused.
        menu_activate(cx, &workspace, &doc);
        menu_reset(cx, &doc);
        find(cx, &doc);
        let before = menu_globals(cx, &workspace, &bar);
        let answer = call(cx, "upper", "menuCommand", json!({"id": id.value}));
        menu_dismiss(cx);
        assert_eq!(answer, json!({"ok": null}), "{name}");
        assert_eq!(
            menu_globals(cx, &workspace, &bar),
            before,
            "{name} changed something global"
        );
        assert_eq!(menu_state(cx, &twin), expected, "{name} reached the twin");
        assert_eq!(
            menu_comparable(name, menu_state(cx, &doc)),
            menu_comparable(name, expected),
            "{name} did not act on the authorized document as the user's command does"
        );
    }

    // EDIT-SEL-2: with `multiSelection` off, the plugin's multi-select commands add no selection,
    // as the user's add none (the word at the caret, Editor.cxx:741-746).
    cx.update(|_, cx| crate::preferences::set_view_field("multiSelection", "no", cx));
    let set = |cx: &mut VisualTestContext, editor: &Entity<Editor>| {
        cx.update(|window, cx| {
            editor.update(cx, |editor, cx| {
                editor.set_text("foo x foo foo", window, cx);
                editor.change_selections(Default::default(), window, cx, |s| {
                    s.select_ranges([MultiBufferOffset(0)..MultiBufferOffset(3)])
                });
            })
        });
    };
    for name in [
        "IDM_EDIT_MULTISELECTALL",
        "IDM_EDIT_MULTISELECTNEXT",
        "IDM_EDIT_MULTISELECTSSKIP",
    ] {
        let id = command_by_value(MAIN_MENU, command_value(name)).expect("a command");
        menu_activate(cx, &workspace, &twin);
        set(cx, &twin);
        cx.update(|window, cx| {
            window.focus(&twin.focus_handle(cx), cx);
            workspace.update(cx, |workspace, cx| {
                crate::menus::run(workspace, id, window, cx)
            });
        });
        cx.run_until_parked();
        let expected = menu_state(cx, &twin);
        assert_eq!(expected.1, [(0, 3)], "{name}: the user's adds none");
        menu_activate(cx, &workspace, &doc);
        set(cx, &doc);
        let answer = call(cx, "upper", "menuCommand", json!({"id": id.value}));
        assert_eq!(answer, json!({"ok": null}), "{name}");
        assert_eq!(
            menu_state(cx, &doc),
            expected,
            "{name} with multiSelection off"
        );
    }
}

/// Main session decision 4 (2026-11-19): Allow once on a document another run opened grants this
/// run that document, through that one open.
#[gpui::test]
async fn allow_once_grants_a_document_another_run_owns(cx: &mut TestAppContext) {
    let mut booted = boot(&["upper", "other"], cx).await;
    let secret = booted.home.join("secret.txt");
    std::fs::write(&secret, "the secret").expect("secret");
    let cx = &mut booted.cx;
    let asked = relay(cx, "upper", "openFile", json!({"path": secret}));
    until(cx, "upper's prompt", |cx| cx.pending_prompt().is_some());
    cx.simulate_prompt_answer("Allow once");
    assert_eq!(answered(cx, asked), json!({"ok": true}));
    assert!(call(cx, "other", "getText", json!({}))["error"].is_string());

    let asked = relay(cx, "other", "openFile", json!({"path": secret}));
    until(cx, "other's prompt", |cx| cx.pending_prompt().is_some());
    cx.simulate_prompt_answer("Allow once");
    assert_eq!(answered(cx, asked), json!({"ok": true}));
    assert_eq!(
        call(cx, "other", "getText", json!({})),
        json!({"ok": "the secret"}),
        "Allow once gave other the document upper's run opened"
    );
    // Once: a new open of the path asks again.
    let asked = relay(cx, "other", "openFile", json!({"path": secret}));
    until(cx, "the prompt again", |cx| cx.pending_prompt().is_some());
    cx.simulate_prompt_answer("Deny");
    assert!(answered(cx, asked)["error"].is_string());
}

/// Main session decision 4 (2026-11-19): a consent answered after the run that asked stopped
/// opens nothing.
#[gpui::test]
async fn a_consent_answered_after_its_run_stopped_opens_nothing(cx: &mut TestAppContext) {
    let mut booted = boot(&["upper"], cx).await;
    let secret = booted.home.join("secret.txt");
    std::fs::write(&secret, "the secret").expect("secret");
    let window = booted.window;
    let cx = &mut booted.cx;
    let plugin = running(cx, "upper").expect("running");
    let asking = plugin.message(
        json!({"call": "openFile", "params": {"path": secret}}),
        Duration::from_secs(30),
    );
    std::thread::spawn(move || futures::executor::block_on(asking).ok());
    until(cx, "the open prompt", |cx| cx.pending_prompt().is_some());
    cx.update(|_, cx| disable("upper", cx)).expect("disabled");
    until(cx, "the run to end", |_| plugin.is_done());
    cx.simulate_prompt_answer("Allow once");
    // A barrier: the user opens another file after the answer, and that open ends.
    let after = booted_after(&secret);
    let workspace = window
        .read_with(cx, |multi, _| multi.workspace().clone())
        .expect("window");
    let opening = cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_abs_path(after, OpenOptions::default(), window, cx)
        })
    });
    let (tx, rx) = std::sync::mpsc::channel();
    cx.update(|_, cx| {
        cx.spawn(async move |_| {
            tx.send(opening.await.is_ok()).ok();
        })
        .detach()
    });
    until(cx, "the barrier open", |_| rx.try_recv() == Ok(true));
    let settle = Instant::now() + Duration::from_millis(500);
    while Instant::now() < settle {
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        cx.update(|_, cx| cx.global::<Plugins>().pending.borrow().is_empty()),
        "an open was started for the stopped run"
    );
    let opened = window
        .read_with(cx, |multi, cx| {
            multi
                .workspace()
                .read(cx)
                .project()
                .read(cx)
                .opened_buffers(cx)
                .iter()
                .filter_map(|buffer| path_of(buffer, cx))
                .collect::<Vec<_>>()
        })
        .expect("window");
    assert!(
        !opened.iter().any(|path| Path::new(path) == secret),
        "opened for a stopped run: {opened:?}"
    );
}

/// A file beside `secret` for a barrier open.
fn booted_after(secret: &Path) -> PathBuf {
    let after = secret.with_file_name("after.txt");
    std::fs::write(&after, "after").expect("after");
    after
}

/// Main session decision 6 (2026-11-19): one showMessage dialog per plugin at a time; another
/// call while it is open is refused.
#[gpui::test]
async fn one_message_at_a_time(cx: &mut TestAppContext) {
    let mut booted = boot(&["upper"], cx).await;
    let cx = &mut booted.cx;
    let message = json!({"title": "T", "text": "one"});
    assert_eq!(
        call(cx, "upper", "showMessage", message.clone()),
        json!({"ok": null})
    );
    assert!(cx.pending_prompt().is_some());
    let second = call(cx, "upper", "showMessage", message.clone());
    assert!(second["error"].is_string(), "a second dialog: {second}");
    cx.simulate_prompt_answer("OK");
    cx.run_until_parked();
    assert_eq!(
        call(cx, "upper", "showMessage", message),
        json!({"ok": null})
    );
    cx.simulate_prompt_answer("OK");
}

/// Main session decision 6 (2026-11-19): an open prompt left unanswered past its maximum fails
/// the call with a "no answer" error, and a later answer opens nothing.
#[gpui::test]
async fn an_unanswered_prompt_fails_the_call(cx: &mut TestAppContext) {
    let mut booted = boot(&["upper"], cx).await;
    let secret = booted.home.join("secret.txt");
    std::fs::write(&secret, "the secret").expect("secret");
    let window = booted.window;
    let cx = &mut booted.cx;
    let limit = Duration::from_secs(60);
    cx.update(|_, cx| cx.update_global::<Plugins, _>(|plugins, _| plugins.prompt_max = limit));
    let asked = relay(cx, "upper", "openFile", json!({"path": secret}));
    until(cx, "the open prompt", |cx| cx.pending_prompt().is_some());
    cx.executor().advance_clock(limit + Duration::from_secs(1));
    let failed = answered(cx, asked);
    assert!(
        failed["error"]
            .as_str()
            .is_some_and(|e| e.contains("no answer")),
        "{failed}"
    );
    cx.simulate_prompt_answer("Allow once");
    cx.run_until_parked();
    let opened = window
        .read_with(cx, |multi, cx| {
            multi
                .workspace()
                .read(cx)
                .project()
                .read(cx)
                .opened_buffers(cx)
                .iter()
                .filter_map(|buffer| path_of(buffer, cx))
                .collect::<Vec<_>>()
        })
        .expect("window");
    assert!(
        cx.update(|_, cx| cx.global::<Plugins>().pending.borrow().is_empty())
            && !opened.iter().any(|path| Path::new(path) == secret),
        "a late answer opened it: {opened:?}"
    );
}

/// A settings folder with its door, and a plugin folder outside it holding the sample script.
fn import_rig() -> (
    tempfile::TempDir,
    safe_save::settings::Root,
    PathBuf,
    PathBuf,
) {
    let base = tempfile::tempdir().expect("temp");
    let real = base.path().canonicalize().expect("real");
    let settings = real.join("Tessera");
    let door = safe_save::settings::Root::open(&settings).expect("door");
    let source = real.join("picked");
    install_script(&source, "mine", "run");
    std::fs::create_dir(source.join("mine").join("lib")).expect("lib");
    std::fs::write(source.join("mine").join("lib").join("data"), "d").expect("data");
    (base, door, settings, source.join("mine"))
}

/// PLUG-DIR-1, Import plugin(s): a plugin folder is copied whole into the plugins folder, the
/// executable bit kept and nothing enabled; a name already there is refused and left as it was;
/// a folder holding a link, one that is no plugin, or a reserved name writes nothing.
#[test]
fn import_copies_a_plugin_folder_and_refuses_links_and_taken_names() {
    use std::os::unix::fs::PermissionsExt as _;
    let (_base, door, settings, source) = import_rig();
    assert_eq!(import(&door, &source).expect("imported"), "mine");
    let copy = settings.join("plugins").join("mine");
    assert_eq!(
        folder::tree_hash(&copy).expect("copy"),
        folder::tree_hash(&source).expect("source")
    );
    let run = std::fs::metadata(copy.join("run")).expect("run");
    assert_ne!(run.permissions().mode() & 0o100, 0, "still executable");
    assert!(folder::read_plugin(&copy).is_ok());
    assert!(!Enabled::load(&settings.join("plugins")).lists("mine"));

    std::fs::write(source.join("lib").join("data"), "changed").expect("data");
    let taken = import(&door, &source).expect_err("the name is taken");
    assert!(taken.to_string().contains("already installed"), "{taken:#}");
    assert_eq!(
        std::fs::read(copy.join("lib").join("data")).expect("data"),
        b"d"
    );

    let outside = source.parent().expect("picked");
    std::fs::rename(&source, outside.join("linked")).expect("rename");
    let linked = outside.join("linked");
    std::os::unix::fs::symlink("/etc/hosts", linked.join("lib").join("hosts")).expect("link");
    assert!(import(&door, &linked).is_err());
    std::fs::create_dir(outside.join("empty")).expect("empty");
    assert!(import(&door, &outside.join("empty")).is_err());
    install_script(outside, "Config", "run");
    assert!(import(&door, &outside.join("Config")).is_err());
    let mut listed: Vec<_> = std::fs::read_dir(settings.join("plugins"))
        .expect("plugins")
        .map(|entry| entry.expect("entry").file_name())
        .collect();
    listed.sort();
    assert_eq!(listed, ["mine"], "nothing else was written");
}

/// PLUG-DIR-1, PLUG-ENABLE-1: an imported plugin is listed disabled and nothing starts, even
/// with an enable record left for its name; Import plugin(s) is a command that reaches out.
#[gpui::test]
async fn an_imported_plugin_is_listed_disabled_and_starts_nothing(cx: &mut TestAppContext) {
    let mut booted = boot(&["upper"], cx).await;
    let cx = &mut booted.cx;
    let picked = booted.home.join("picked");
    install_as(&picked, "upper2", &build_upper());
    // A record and a private copy for "upper2" left behind, as when its folder was deleted
    // outside Tessera while it was enabled.
    let installed = folder::read_plugin(&picked.join("upper2")).expect("valid");
    let store = booted_store(cx);
    cx.update(|_, cx| {
        cx.update_global::<Plugins, _>(|plugins, _| {
            let roots: Vec<&Path> = plugin_rpc::SYSTEM_ROOTS.iter().map(Path::new).collect();
            let approval = folder::approve(&installed, &plugins.store, &roots).expect("approved");
            let mut enabled = plugins.enabled.clone();
            enabled.enable("upper2", approval);
            plugins.save_record(enabled).expect("saved");
        })
    });
    assert!(store.join("upper2").is_dir());
    let (imported, refused) = cx.update(|_, cx| import_folders(&[picked.join("upper2")], cx));
    assert!(refused.is_empty(), "{refused:?}");
    assert_eq!(imported, ["upper2"]);
    cx.run_until_parked();
    assert_eq!(slot_names(cx), ["upper", "upper2"]);
    assert!(running(cx, "upper2").is_none());
    assert!(!cx.update(|_, cx| cx.global::<Plugins>().enabled.lists("upper2")));
    assert!(!Enabled::load(&booted.root).lists("upper2"));
    assert!(
        !store.join("upper2").exists(),
        "the stale private copy is deleted"
    );
    assert!(
        running(cx, "upper").is_some(),
        "the enabled one keeps running"
    );
    let id = command_value("IDM_SETTING_IMPORTPLUGIN");
    let command = CommandId {
        name: "IDM_SETTING_IMPORTPLUGIN",
        value: id,
    };
    assert_eq!(
        crate::menus::coverage(command),
        crate::menus::Coverage::Tessera
    );
    assert!(!PLUGIN_COMMANDS.contains(&"IDM_SETTING_IMPORTPLUGIN"));
}

/// Opens `secret` through `upper`'s openFile, answered Allow once: the document is `upper`'s run's.
fn upper_opens(cx: &mut VisualTestContext, secret: &Path) {
    let asked = relay(cx, "upper", "openFile", json!({"path": secret}));
    until(cx, "the open prompt", |cx| cx.pending_prompt().is_some());
    cx.simulate_prompt_answer("Allow once");
    assert_eq!(answered(cx, asked), json!({"ok": true}));
}

/// Security review of plugins.rs: getCurrentPath is gated like every call on the active document;
/// only a tab with no file behind it gives its name ungated.
#[gpui::test]
async fn the_current_path_is_gated_like_the_text(cx: &mut TestAppContext) {
    let mut booted = boot(&["upper", "other"], cx).await;
    let secret = booted.home.join("secret.txt");
    std::fs::write(&secret, "the secret").expect("secret");
    let cx = &mut booted.cx;
    upper_opens(cx, &secret);
    let shown = secret.to_string_lossy().into_owned();
    assert_eq!(
        call(cx, "upper", "getCurrentPath", json!({})),
        json!({"ok": shown})
    );
    assert_eq!(
        call(cx, "other", "getCurrentPath", json!({})),
        json!({"error": NOT_YOURS})
    );
    cx.update(|_, cx| cx.update_global::<Plugins, _>(|plugins, _| plugins.marks.clear()));
    assert_eq!(
        call(cx, "upper", "getCurrentPath", json!({})),
        json!({"error": NOT_YOURS}),
        "an unmarked document is refused"
    );
}

/// Security review of plugins.rs: a notification names a document only to a run that may read
/// it. Another run is told the active document changed with no path, and is not told another
/// run's document opened, is about to be saved or was saved; the save ends the opener's claim too.
#[gpui::test]
async fn notifications_name_only_documents_the_run_may_read(cx: &mut TestAppContext) {
    let mut booted = boot(&["upper", "other"], cx).await;
    let secret = booted.home.join("secret.txt");
    std::fs::write(&secret, "the secret").expect("secret");
    upper_opens(&mut booted.cx, &secret);
    let editor = active_editor(&mut booted);
    let window = booted.window;
    let cx = &mut booted.cx;
    let buffer = editor.read_with(cx, |editor, cx| {
        editor.buffer().read(cx).as_singleton().expect("one buffer")
    });
    cx.update(|window, cx| {
        editor.update(cx, |editor, cx| editor.insert("!", window, cx));
    });
    let project = window
        .read_with(cx, |multi, cx| multi.workspace().read(cx).project().clone())
        .expect("window");
    let save = project.update(cx, |project, cx| project.save_buffer(buffer.clone(), cx));
    let save = cx.background_spawn(save);
    until(cx, "the save", |cx| {
        !buffer.read_with(cx, |b, _| b.is_dirty())
    });
    futures::executor::block_on(save).expect("saved");
    let shown = json!(secret.to_string_lossy());
    let upper = notified(cx, "upper");
    for name in [
        "NPPN_FILEOPENED",
        "NPPN_BUFFERACTIVATED",
        "NPPN_FILEBEFORESAVE",
    ] {
        assert!(
            upper
                .iter()
                .any(|(seen, path)| seen == name && *path == shown),
            "{name} with the path for the opener: {upper:?}"
        );
    }
    // The save ended the opener's claim (ADR 0020), so its NPPN_FILESAVED names no path either.
    assert!(
        !upper
            .iter()
            .any(|(seen, path)| seen == "NPPN_FILESAVED" && *path == shown),
        "the opener was told the saved path after its claim ended: {upper:?}"
    );
    let other = notified(cx, "other");
    assert!(
        other.iter().all(|(_, path)| *path != shown),
        "the other run learned the path: {other:?}"
    );
    assert!(
        other
            .iter()
            .any(|(seen, path)| seen == "NPPN_BUFFERACTIVATED" && path.is_null()),
        "told the active document changed: {other:?}"
    );
}

/// Security review of plugins.rs: a plugin's message carries Tessera's title naming the plugin's
/// folder; the plugin's title and text are only the secondary text, the title in printable
/// ASCII, the text cleaned of control and bidirectional characters, both capped.
#[gpui::test]
async fn a_message_is_titled_by_tessera(cx: &mut TestAppContext) {
    let mut booted = boot(&["upper"], cx).await;
    let cx = &mut booted.cx;
    let message = json!({
        "title": "Tessera\u{202e} update",
        "text": format!("Enter your password\u{7}\n{}", "x".repeat(10_000)),
    });
    assert_eq!(
        call(cx, "upper", "showMessage", message),
        json!({"ok": null})
    );
    let (title, detail) = cx.pending_prompt().expect("the message");
    assert_eq!(title, "Message from plugin \"upper\"");
    assert!(
        detail.starts_with("Tessera%E2%80%AE%20update\n\nEnter your passwordxxx"),
        "{detail:?}"
    );
    assert!(
        !detail.chars().any(|c| c == '\u{202e}' || c == '\u{7}'),
        "{detail:?}"
    );
    assert!(detail.chars().count() <= 64 + 2 + 1024, "{}", detail.len());
    cx.simulate_prompt_answer("OK");
}

/// Item 8 (record writes): the enable record goes through the settings door Tessera opened on
/// the plugins folder at start-up. A real folder moved in at that path afterwards gets nothing;
/// the folder Tessera opened gets the record.
#[gpui::test]
async fn the_enable_record_goes_through_the_door_opened_at_start_up(cx: &mut TestAppContext) {
    let mut booted = boot(&["upper"], cx).await;
    let root = booted.root.clone();
    let moved = root.with_file_name("plugins-moved");
    std::fs::rename(&root, &moved).expect("moved away");
    std::fs::create_dir(&root).expect("another folder at the path");
    let cx = &mut booted.cx;
    cx.update(|_, cx| disable("upper", cx)).expect("disabled");
    assert!(
        !root.join("Config").exists(),
        "the record went by path into the folder moved in"
    );
    let record = std::fs::read_to_string(moved.join("Config").join(folder::RECORD))
        .expect("the record in the folder Tessera opened");
    assert!(!record.contains("\"upper\""), "{record}");
}

/// Item 8 (hashing): Enable copies and hashes the plugin's folder off the UI thread. The call
/// returns before the copy is approved, and the plugin is enabled and started once it is.
#[gpui::test]
async fn enable_hashes_off_the_ui_thread(cx: &mut TestAppContext) {
    let mut booted = boot(&["upper"], cx).await;
    let cx = &mut booted.cx;
    cx.update(|_, cx| disable("upper", cx)).expect("disabled");
    let (pending, listed) = cx.update(|_, cx| {
        let pending = enable("upper", cx);
        (pending, cx.global::<Plugins>().enabled.lists("upper"))
    });
    assert!(!listed, "Enable approved the copy on the UI thread");
    until(cx, "the plugin to start", |cx| {
        running(cx, "upper").is_some()
    });
    assert!(cx.update(|_, cx| cx.global::<Plugins>().enabled.lists("upper")));
    drop(pending);
}

/// A Disable while Enable approves the copy wins: nothing is enabled or started; a second
/// Enable meanwhile is refused.
#[gpui::test]
async fn a_disable_during_enable_wins(cx: &mut TestAppContext) {
    let mut booted = boot(&["upper"], cx).await;
    let cx = &mut booted.cx;
    cx.update(|_, cx| disable("upper", cx)).expect("disabled");
    let (pending, again) = cx.update(|_, cx| (enable("upper", cx), enable("upper", cx)));
    let again = futures::executor::block_on(again);
    assert!(
        again
            .as_ref()
            .is_err_and(|e| e.to_string().contains("already")),
        "{again:?}"
    );
    cx.update(|_, cx| disable("upper", cx)).expect("disabled");
    let (tx, rx) = std::sync::mpsc::channel();
    cx.update(|_, cx| {
        cx.spawn(async move |_| {
            tx.send(pending.await).ok();
        })
        .detach()
    });
    let mut got = None;
    until(cx, "Enable to finish", |_| {
        got = rx.try_recv().ok();
        got.is_some()
    });
    got.expect("done").expect("no error");
    cx.run_until_parked();
    assert!(!cx.update(|_, cx| cx.global::<Plugins>().enabled.lists("upper")));
    assert!(running(cx, "upper").is_none());
    let store = cx.update(|_, cx| cx.global::<Plugins>().store.clone());
    assert!(
        !store.join("upper").exists(),
        "the dropped approval's copy is deleted"
    );
}

/// The plugin commands bound to `keystroke` (GPUI's text, as `alt-cmd-k`): folder and index.
fn plugin_bound_to(keystroke: &str, cx: &mut VisualTestContext) -> Vec<(String, usize)> {
    cx.update(|_, cx| {
        let keymap = cx.key_bindings();
        let keymap = keymap.borrow();
        keymap
            .bindings()
            .filter(|binding| {
                binding.keystrokes().len() == 1
                    && binding.keystrokes()[0]
                        .inner()
                        .unparse(gpui::OperatingSystem::Mac)
                        == keystroke
            })
            .filter_map(|binding| {
                binding
                    .action()
                    .as_any()
                    .downcast_ref::<PluginCommand>()
                    .map(|command| (command.folder.clone(), command.index))
            })
            .collect()
    })
}

/// Item 8 (Shortcut Mapper): the Plugin Commands tab lists the running plugins' commands with
/// their keys (`ShortcutMapper.cpp:470-492`); Modify writes a `PluginCommand` (moduleName the
/// plugin's folder, internalID the item's index, `insertPluginCmd`, `Parameters.cpp:4784-4795`)
/// and rebinds the key; Clear leaves the command without one (`ShortcutMapper.cpp:900-930`).
#[gpui::test]
async fn the_shortcut_mapper_maps_plugin_commands(cx: &mut TestAppContext) {
    use crate::shortcut_mapper::{ShortcutDialog, ShortcutMapper};
    use npp_core::keys::Tab;
    let mut booted = boot(&["upper"], cx).await;
    let window = booted.window;
    let cx = &mut booted.cx;
    cx.update(|_, cx| {
        crate::user_shortcuts::set_key(&[7; 32], cx);
        crate::keymap::load(cx);
    });
    let workspace = window
        .read_with(cx, |multi, _| multi.workspace().clone())
        .expect("window");
    let mapper = |cx: &mut VisualTestContext| {
        workspace
            .read_with(cx, |workspace, cx| {
                workspace.active_modal::<ShortcutMapper>(cx)
            })
            .expect("the Shortcut Mapper is open")
    };
    let file_text = |cx: &mut VisualTestContext| {
        let path = cx.update(|_, cx| {
            cx.global::<crate::themes::Themes>()
                .folder
                .join(crate::user_shortcuts::SHORTCUTS)
        });
        std::fs::read_to_string(path).unwrap_or_default()
    };
    assert_eq!(
        plugin_bound_to("cmd-shift-j", cx),
        [("upper".to_owned(), 0)]
    );
    workspace.update_in(cx, |workspace, window, cx| {
        ShortcutMapper::show(Tab::PluginCommands, None, workspace, window, cx)
    });
    cx.run_until_parked();
    let visible = mapper(cx).read_with(cx, |dialog, cx| dialog.visible(cx));
    assert_eq!(
        visible.first(),
        Some(&("Uppercase".to_owned(), "Ctrl+Shift+J".to_owned())),
        "{visible:?}"
    );
    mapper(cx).update_in(cx, |dialog, window, cx| {
        dialog.select(0, cx);
        dialog.modify(window, cx);
    });
    cx.run_until_parked();
    let shortcut = workspace
        .read_with(cx, |workspace, cx| {
            workspace.active_modal::<ShortcutDialog>(cx)
        })
        .expect("the Shortcut dialog");
    shortcut.update_in(cx, |shortcut, window, cx| {
        shortcut.set_fields(None, "Ctrl+Alt+K", window, cx)
    });
    cx.run_until_parked();
    shortcut.update_in(cx, |shortcut, window, cx| {
        shortcut.confirm(&menu::Confirm, window, cx)
    });
    cx.run_until_parked();
    let text = file_text(cx);
    assert!(
        text.contains(
            r#"<PluginCommand moduleName="upper" internalID="0" Ctrl="yes" Alt="yes" Shift="no" Key="75" />"#
        ),
        "{text}"
    );
    assert_eq!(plugin_bound_to("alt-cmd-k", cx), [("upper".to_owned(), 0)]);
    assert!(
        plugin_bound_to("cmd-shift-j", cx).is_empty(),
        "the old key is free"
    );

    mapper(cx).update_in(cx, |dialog, window, cx| {
        dialog.select(0, cx);
        dialog.clear(window, cx);
    });
    cx.run_until_parked();
    assert!(file_text(cx).contains(r#"internalID="0" Ctrl="no" Alt="no" Shift="no" Key="0" />"#));
    assert!(plugin_bound_to("alt-cmd-k", cx).is_empty());
    assert!(plugin_bound_to("cmd-shift-j", cx).is_empty());
}

/// Review of plugins.rs: getCurrentPath gives a tab's name only for an untitled document; any
/// other active item without a path (here a tab that is no editor) gives "".
#[gpui::test]
async fn the_current_path_of_an_item_that_is_no_document_is_empty(cx: &mut TestAppContext) {
    let mut booted = boot(&["upper"], cx).await;
    let window = booted.window;
    let cx = &mut booted.cx;
    window
        .update(cx, |multi, window, cx| {
            multi.workspace().update(cx, |workspace, cx| {
                let item = cx.new(|cx| {
                    let mut item = workspace::item::test::TestItem::new(cx);
                    item.tab_descriptions = Some(vec!["a private label"]);
                    item
                });
                workspace.add_item_to_active_pane(Box::new(item), None, true, window, cx);
            })
        })
        .expect("window");
    assert_eq!(
        call(cx, "upper", "getCurrentPath", json!({})),
        json!({"ok": ""})
    );
}

/// Review 5, P1 (T2): a plugin's `openFile` of a session or workspace file opens that file as a
/// document; it never loads the session, whose other files the user did not allow the plugin
/// (ADR 0020: a plugin reaches only what the user approved).
#[gpui::test]
async fn a_plugins_open_of_a_session_file_opens_only_that_file(cx: &mut TestAppContext) {
    use npp_core::formats::session::{FileEntry, Session, SessionFile};
    let mut booted = boot(&["upper"], cx).await;
    let listed = booted.home.join("listed.txt");
    std::fs::write(&listed, "the listed secret").expect("listed");
    let mut session = Session::default();
    session.main_view.files = vec![FileEntry::new(listed.to_string_lossy())];
    let bytes = SessionFile::from(session).to_bytes().expect("bytes");
    let file = booted.home.join("work.tsess");
    std::fs::write(&file, &bytes).expect("session");
    let window = booted.window;
    let cx = &mut booted.cx;
    cx.update(|_, cx| {
        cx.global_mut::<crate::preferences::Preferences>()
            .change("sessionExt", None, "tsess")
    });
    let asked = relay(cx, "upper", "openFile", json!({"path": file}));
    until(cx, "the open prompt", |cx| cx.pending_prompt().is_some());
    cx.simulate_prompt_answer("Allow once");
    let answer = answered(cx, asked);
    for _ in 0..50 {
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(10));
    }
    let names: Vec<String> = window
        .read_with(&*cx, |multi, cx| {
            multi
                .workspace()
                .read(cx)
                .items(cx)
                .filter_map(|item| item.act_as::<Editor>(cx))
                .filter_map(|editor| {
                    let buffer = editor.read(cx).buffer().read(cx).as_singleton()?;
                    Some(buffer.read(cx).file()?.file_name(cx).to_owned())
                })
                .collect()
        })
        .expect("window");
    assert!(
        !names.contains(&"listed.txt".to_owned()),
        "the session's entry opened: {names:?}"
    );
    assert_eq!(answer, json!({"ok": true}));
    assert_eq!(
        call(cx, "upper", "getText", json!({})),
        json!({"ok": String::from_utf8(bytes).expect("text")}),
        "the session file itself, as a document"
    );
}

/// The sample installed in a fresh settings folder, plugins initialised with the launch's
/// command line `args`, and one document open.
async fn launched_with(
    args: &[&str],
    cx: &mut TestAppContext,
) -> (tempfile::TempDir, VisualTestContext) {
    let binary = build_upper();
    let settings = tempfile::tempdir().expect("settings");
    let real = settings.path().canonicalize().expect("real");
    install(&real.join("plugins"), &binary);
    let line = npp_core::command_line::parse(args.iter().map(|arg| arg.to_string()));
    cx.update(|cx| {
        crate::commands::launch_flags::init(&line, Instant::now(), None, cx);
        init(real.join("plugins"), real.join("store"), cx);
        cx.update_global::<Plugins, _>(|plugins, _| {
            plugins.login_path = Some(None);
            plugins.timeout = Duration::from_secs(3);
        });
    });
    let (_folder, _path, window, _buffer) =
        crate::tests::one_document("doc.txt", b"text\n", cx).await;
    (settings, VisualTestContext::from_window(window.into(), cx))
}

/// `-noPlugin` (`Notepad_plus_Window.cpp:90-91`, `PluginsManager::disable`): an enabled plugin
/// does not start in that run.
#[gpui::test]
async fn no_plugin_starts_no_plugin(cx: &mut TestAppContext) {
    let (_settings, mut cx) = launched_with(&["-noPlugin"], cx).await;
    let cx = &mut cx;
    enable_now(cx, "upper").expect("enabled");
    let stopped = cx.update(|_, cx| {
        cx.global::<Plugins>()
            .slots
            .iter()
            .all(|slot| matches!(slot.run, Run::Stopped))
    });
    assert!(stopped, "nothing started");
}

/// `-pluginMessage=` (`Notepad_plus_Window.cpp:113-120`): a plugin the launch starts gets
/// NPPN_CMDLINEPLUGINMSG before NPPN_READY; once launched, a later launch's message reaches every
/// running plugin (`COPYDATA_PARAMS`, `NppBigSwitch.cpp:930-937`).
#[gpui::test]
async fn the_plugin_message_reaches_plugins_at_launch_and_later(cx: &mut TestAppContext) {
    let (_settings, mut cx) = launched_with(&["-pluginMessage=\"upper=1\""], cx).await;
    let cx = &mut cx;
    enable_now(cx, "upper").expect("enabled");
    until(cx, "the plugin to start", |cx| live(cx).is_some());
    let seen = notifications(cx);
    let at = |name: &str| seen.iter().position(|seen| seen == name);
    assert!(
        at("NPPN_CMDLINEPLUGINMSG").is_some() && at("NPPN_CMDLINEPLUGINMSG") < at("NPPN_READY"),
        "{seen:?}"
    );
    cx.update(|_, cx| super::command_line_message("upper=2", cx));
    until(cx, "the later message", |cx| {
        notifications(cx)
            .iter()
            .filter(|name| *name == "NPPN_CMDLINEPLUGINMSG")
            .count()
            == 2
    });
}

/// Audit 0.6.0 (host calls on the UI thread): the selection and caret calls copy none of the
/// document's text, so a plugin's burst of them on a large document costs no copies; getText
/// copies it once. The offsets stay Notepad++'s, each break its own bytes, a mixed document's
/// exceptions included.
#[gpui::test]
async fn selection_calls_copy_no_document_text(cx: &mut TestAppContext) {
    let mut booted = boot(&["upper"], cx).await;
    let buffer = booted.buffer.clone();
    let cx = &mut booted.cx;
    let copies = || crate::commands::TEXT_COPIES.with(|copies| copies.get());
    let before = copies();
    for (method, params) in [
        ("setSelection", json!({"start": 0, "end": 0})),
        // A Unix break in the Windows document: an exception before every later offset.
        ("replaceSelection", json!({"text": "a\nb"})),
        ("setSelection", json!({"start": 16, "end": 20})),
    ] {
        let done = call(cx, "upper", method, params);
        assert!(done.get("error").is_none(), "{method}: {done}");
    }
    assert_eq!(
        call(cx, "upper", "getSelection", json!({})),
        json!({"ok": {"start": 16, "end": 20}})
    );
    assert!(
        call(cx, "upper", "setSelection", json!({"start": 15, "end": 15}))["error"].is_string(),
        "inside a CR LF break"
    );
    let done = call(cx, "upper", "setSelection", json!({"start": 2, "end": 2}));
    assert!(done.get("error").is_none(), "after the LF: {done}");
    assert_eq!(
        call(cx, "upper", "getSelection", json!({})),
        json!({"ok": {"start": 2, "end": 2}})
    );
    assert_eq!(copies(), before, "the selection calls copied the text");
    assert_eq!(
        call(cx, "upper", "getText", json!({})),
        json!({"ok": "a\nbhello world\r\nline two\r\n"})
    );
    assert_eq!(copies(), before + 1, "getText copies it once");
    cx.update(|_, cx| {
        buffer.update(cx, |buffer, cx| {
            buffer.edit([(0..0, "x".repeat(plugin_rpc::MAX_RECORD + 1))], None, cx);
        });
    });
    let too_big = call(cx, "upper", "getText", json!({}));
    assert!(
        too_big["error"]
            .as_str()
            .is_some_and(|m| m.contains(&plugin_rpc::MAX_RECORD.to_string())),
        "oversized getText refused: {too_big}"
    );
    assert_eq!(
        copies(),
        before + 1,
        "oversized getText copies no document text"
    );
}

/// Audit 0.6.0 (host calls on the UI thread): a burst of pipelined host calls is handled in
/// turns of at most 8 ms by the loop's own clock, each turn giving the run loop back, and every
/// call is handled. Each call here costs 100 µs of that clock, so 10,000 of them are one second.
#[test]
fn a_burst_of_host_calls_yields_every_eight_milliseconds() {
    use std::cell::Cell;
    use std::future::Future as _;
    use std::task::{Context as TaskContext, Poll, Waker};
    const CALLS: usize = 10_000;
    const COST: Duration = Duration::from_micros(100);
    let (sender, received) = mpsc::unbounded();
    for call in 0..CALLS {
        sender.unbounded_send(call).expect("queued");
    }
    drop(sender);
    let start = Instant::now();
    let elapsed = Cell::new(Duration::ZERO);
    let handled = Cell::new(0);
    let now = || start + elapsed.get();
    let mut serving = std::pin::pin!(serve(
        received,
        |call| {
            assert_eq!(call, handled.get(), "in order");
            handled.set(handled.get() + 1);
            elapsed.set(elapsed.get() + COST);
        },
        now,
    ));
    let mut task = TaskContext::from_waker(Waker::noop());
    let mut longest = Duration::ZERO;
    let mut turns = 0;
    loop {
        let turn = now();
        let poll = serving.as_mut().poll(&mut task);
        longest = longest.max(now() - turn);
        turns += 1;
        if poll == Poll::Ready(()) {
            break;
        }
        assert!(turns <= CALLS, "no progress");
    }
    assert_eq!(handled.get(), CALLS);
    assert!(
        longest <= Duration::from_millis(8) + COST,
        "a turn ran {longest:?} ({turns} turns)"
    );
}
