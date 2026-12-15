//! Renders the panel's states with Metal and saves PNGs, for a person to look at:
//! `AGENT_PANEL_SHOTS=<dir> cargo test -p agent_panel --test screenshots -- --ignored`.
//! It asserts only that each state renders; the pictures are the point.
#![cfg(target_os = "macos")]

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_panel::panel::{AgentPanelView, PanelHost, Phase, Starter};
use agent_panel::policy::Mode;
use agent_panel::store::{AgentRun, START_DEADLINE, sandboxed_command};
use gpui::{
    AnyWindowHandle, App, AppContext as _, Entity, HeadlessAppContext, Task, WindowHandle, px, size,
};
use project::{AgentId as ServerId, Project};
use run_workspace::{ExcludeSet, RelPath, RunWorkspace, Scope};

mod support;

const SHELL: &str = r#"
read_request() {
    IFS= read -r request || exit 2
    request_id=$(printf '%s' "$request" | sed -nE 's/.*"id":("[^"]*"|[0-9]+).*/\1/p')
}
respond() {
    printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$request_id" "$1"
}
update() {
    printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s1","update":%s}}\n' "$1"
}
read_request
respond '{"protocolVersion":1,"agentCapabilities":{},"authMethods":[]}'
read_request
respond '{"sessionId":"s1"}'
"#;

/// Turn one: a thought, an answer, a tool call, two edits. Turn two: a permission request
/// it waits on.
fn script(snapshot: &Path) -> String {
    let snapshot = snapshot.display();
    format!(
        r#"{SHELL}read_request
update '{{"sessionUpdate":"agent_thought_chunk","content":{{"type":"text","text":"Ler a nota antes de editar."}}}}'
update '{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"Acrescentei uma linha em a.md e criei b.md com o link pedido."}}}}'
update '{{"sessionUpdate":"tool_call","toolCallId":"t0","title":"Editar a.md","kind":"edit","status":"completed"}}'
printf '# A\nmais\n' > '{snapshot}/a.md'
printf 'veja https://exemplo.test\n' > '{snapshot}/b.md'
respond '{{"stopReason":"end_turn"}}'
read_request
printf '%s\n' '{{"jsonrpc":"2.0","id":"p1","method":"session/request_permission","params":{{"sessionId":"s1","toolCall":{{"toolCallId":"t1","title":"git status","kind":"execute","status":"pending"}},"options":[{{"optionId":"go","name":"Permitir","kind":"allow_once"}},{{"optionId":"no","name":"Negar","kind":"reject_once"}}]}}}}'
exec sleep 600
"#
    )
}

fn shots_dir() -> PathBuf {
    let dir = PathBuf::from(std::env::var("AGENT_PANEL_SHOTS").expect("AGENT_PANEL_SHOTS"));
    fs::create_dir_all(&dir).expect("shots dir");
    dir
}

fn headless() -> HeadlessAppContext {
    let text_system: Arc<dyn gpui::PlatformTextSystem> =
        Arc::new(gpui_apple::AppleTextSystem::new());
    let mut cx = HeadlessAppContext::with_platform(
        text_system,
        Arc::new(()),
        gpui_platform::current_headless_renderer,
    );
    cx.update(|cx| {
        let store = settings::SettingsStore::test(cx);
        cx.set_global(store);
        theme_settings::init(theme::LoadThemes::JustBase, cx);
        editor::init(cx);
        agent_panel::panel::init(cx);
    });
    cx.allow_parking();
    cx
}

fn shoot(cx: &mut HeadlessAppContext, window: AnyWindowHandle, dir: &Path, name: &str) {
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        let _ = window.draw(cx);
    })
    .expect("draw");
    let image = cx
        .capture_screenshot(window)
        .expect("Metal renders headless");
    image
        .save(dir.join(format!("{name}.png")))
        .expect("save png");
}

fn wait(cx: &mut HeadlessAppContext, what: &str, cond: impl Fn(&mut App) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        cx.run_until_parked();
        if cx.update(|cx| cond(cx)) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn panel_window(
    cx: &mut HeadlessAppContext,
    width: f32,
    host: PanelHost,
) -> (WindowHandle<AgentPanelView>, Entity<AgentPanelView>) {
    let window = cx
        .open_window(size(px(width), px(720.)), |_, cx| {
            cx.new(|cx| AgentPanelView::new(host, cx))
        })
        .expect("window");
    let panel = cx.update(|cx| window.entity(cx).expect("panel"));
    (window, panel)
}

fn start(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<AgentPanelView>,
    panel: &Entity<AgentPanelView>,
) {
    cx.update_window(window.into(), |_, window, cx| {
        panel.update(cx, |panel, cx| panel.start(window, cx))
    })
    .expect("start");
}

#[test]
#[ignore = "writes PNGs; run with AGENT_PANEL_SHOTS set"]
fn render_every_state() {
    let dir = shots_dir();
    let data = tempfile::tempdir().expect("data dir");
    paths::set_custom_data_dir(data.path().to_str().expect("utf-8"));
    for width in [640.0f32, 320.0] {
        let mut cx = headless();
        let mut run = support::run_dirs(true);
        let root = run.spec.home.parent().expect("root").to_path_buf();
        let vault = root.join("vault");
        fs::create_dir_all(&vault).expect("vault");
        fs::write(vault.join("a.md"), "# A\n").expect("a");
        fs::create_dir_all(root.join("data")).expect("data");
        let (workspace, _) = RunWorkspace::from_vault(
            &root.join("data"),
            "r1",
            &vault,
            &Scope::Vault,
            &ExcludeSet::new([]),
        )
        .expect("snapshot");
        run.spec.snapshot = workspace.snapshot_dir();

        // Idle, Starting (a start that never ends) and Failed (a missing agent).
        let spec = run.spec.clone();
        let missing = spec.agent_dir.join("bin/claude-agent-acp");
        // The first start never ends (Starting, then Cancelar); the next fails.
        let calls = std::cell::Cell::new(0);
        let failing: Starter = Box::new(move |cx| {
            calls.set(calls.get() + 1);
            if calls.get() == 1 {
                return cx.background_spawn(futures::future::pending());
            }
            let error = sandboxed_command(&spec, &[], &missing, &[]).expect_err("missing");
            Task::ready(Err(error))
        });
        let (scratch, _) = RunWorkspace::from_vault(
            &root.join("data"),
            "r0",
            &vault,
            &Scope::Vault,
            &ExcludeSet::new([]),
        )
        .expect("snapshot");
        let host = PanelHost {
            start: failing,
            workspace: scratch,
            vault: vault.clone(),
            unsaved: Box::new(|_| BTreeSet::new()),
        };
        let (window, panel) = panel_window(&mut cx, width, host);
        let w = width as u32;
        shoot(&mut cx, window.into(), &dir, &format!("{w}-idle"));
        start(&mut cx, window, &panel);
        shoot(&mut cx, window.into(), &dir, &format!("{w}-starting"));
        assert_eq!(cx.update(|cx| panel.read(cx).phase()), Phase::Starting);
        cx.update(|cx| panel.update(cx, |panel, cx| panel.cancel_start(cx)));
        start(&mut cx, window, &panel);
        wait(&mut cx, "failed", |cx| {
            panel.read(cx).phase() == Phase::Failed
        });
        shoot(&mut cx, window.into(), &dir, &format!("{w}-failed"));

        // Running: the real stub agent.
        let login = [("PATH".into(), "/usr/bin:/bin".into())];
        let env = run
            .agent_home
            .agent_env(login, &run.spec.home, &run.spec.run_tmp);
        let script = script(&run.spec.snapshot);
        let command = sandboxed_command(
            &run.spec,
            &env,
            Path::new("/bin/sh"),
            &["-c".into(), script.into()],
        )
        .expect("command");
        let snapshot = run.spec.snapshot.clone();
        let async_cx = cx.update(|cx| cx.to_async());
        let project = block(&mut cx, "project", async move {
            let mut async_cx = async_cx;
            Project::example([snapshot.as_path()], &mut async_cx).await
        });
        let store = cx.update(|cx| project.read(cx).agent_server_store().downgrade());
        let snapshot = run.spec.snapshot.clone();
        let starter: Starter = Box::new(move |cx| {
            AgentRun::start(
                ServerId::new("run-stub"),
                command.clone(),
                project.clone(),
                store.clone(),
                snapshot.clone(),
                Mode::Editar,
                None,
                None,
                START_DEADLINE,
                cx,
            )
        });
        let host = PanelHost {
            start: starter,
            workspace,
            vault: vault.clone(),
            unsaved: Box::new(|_| BTreeSet::new()),
        };
        let (window, panel) = panel_window(&mut cx, width, host);
        start(&mut cx, window, &panel);
        wait(&mut cx, "running", |cx| {
            panel.read(cx).phase() == Phase::Running
        });
        say(
            &mut cx,
            window,
            &panel,
            "Acrescente uma linha em a.md e crie b.md com um link.",
        );
        wait(&mut cx, "review", |cx| {
            panel.read(cx).running().is_some_and(|r| r.review.is_some())
        });
        shoot(&mut cx, window.into(), &dir, &format!("{w}-review"));
        let review = cx.update(|cx| {
            panel
                .read(cx)
                .running()
                .and_then(|r| r.review.clone())
                .expect("review")
        });
        cx.update(|cx| {
            review.update(cx, |review, cx| {
                review.open(&RelPath::new("b.md").expect("path"), cx)
            })
        });
        shoot(&mut cx, window.into(), &dir, &format!("{w}-diff"));
        say(&mut cx, window, &panel, "Mostre o status do git.");
        wait(&mut cx, "prompt", |cx| {
            panel
                .read(cx)
                .running()
                .is_some_and(|r| r.permission.read(cx).prompt(cx).is_some())
        });
        shoot(&mut cx, window.into(), &dir, &format!("{w}-permission"));
        cx.update_window(window.into(), |_, window, _| window.remove_window())
            .expect("close");
        cx.run_until_parked();
        drop(run);
    }
}

fn say(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<AgentPanelView>,
    panel: &Entity<AgentPanelView>,
    text: &str,
) {
    cx.update_window(window.into(), |_, window, cx| {
        let composer = panel.read(cx).running().expect("running").composer.clone();
        composer.update(cx, |composer, cx| {
            composer
                .editor()
                .update(cx, |editor, cx| editor.set_text(text, window, cx));
            composer.send(window, cx);
        })
    })
    .expect("say");
}

/// Runs `fut` on the app's foreground executor until it finishes.
fn block<T: 'static>(
    cx: &mut HeadlessAppContext,
    what: &str,
    fut: impl std::future::Future<Output = T> + 'static,
) -> T {
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let out = slot.clone();
    cx.foreground_executor()
        .spawn(async move { *out.borrow_mut() = Some(fut.await) })
        .detach();
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        cx.run_until_parked();
        if let Some(value) = slot.borrow_mut().take() {
            return value;
        }
        assert!(Instant::now() < deadline, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}
