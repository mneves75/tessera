//! The agent panel's views against a real ACP agent: a `/bin/sh` script under the OS
//! sandbox, as in `run.rs`. Nothing of `AgentRun` is mocked; each test drives the views
//! through their entity methods or keystrokes, reads their state, and draws each state
//! once so a panic in `render` fails the test.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use agent_client_protocol::v1::schema as acp_v1;
use agent_panel::panel::{AgentPanelEvent, AgentPanelView, PanelHost, Phase, Running, Starter};
use agent_panel::policy::Mode;
use agent_panel::review::Flag;
use agent_panel::review_view::{Applied, Outcome, ReviewEvent, ReviewView};
use agent_panel::store::{AgentRun, START_DEADLINE, sandboxed_command};
use agent_panel::thread_view::Row;
use gpui::{
    App, Entity, Focusable as _, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, MouseButton,
    MouseDownEvent, MouseUpEvent, PlatformInput, Task, TestAppContext, VisualTestContext,
};
use project::{AgentId as ServerId, Project};
use run_workspace::{ChangeKind, ExcludeSet, RelPath, RunWorkspace, Scope};
use serde_json::Value;

mod support;
use support::{HOLD, Liveness, data_dir_once, log_line, run_dirs};

const ALLOW_ONCE: &str = r#"{"optionId":"go","name":"Permitir","kind":"allow_once"}"#;
const ALLOW_ALWAYS: &str = r#"{"optionId":"always","name":"Sempre","kind":"allow_always"}"#;
const REJECT_ONCE: &str = r#"{"optionId":"no","name":"Negar","kind":"reject_once"}"#;

/// The shell side of the handshake: answers `initialize`, then reads `session/new`.
fn handshake() -> &'static str {
    r#"
read_request() {
    IFS= read -r request || exit 2
    request_id=$(printf '%s' "$request" | sed -nE 's/.*"id":("[^"]*"|[0-9]+).*/\1/p')
}
respond() {
    printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$request_id" "$1"
}
read_request
respond '{"protocolVersion":1,"agentCapabilities":{},"authMethods":[]}'
read_request
"#
}

fn chunk(text: &str) -> String {
    format!(
        r#"printf '%s\n' '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"s1","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"{text}"}}}}}}}}'
"#
    )
}

/// What the agent was told: the option it got, or `None` when the request was cancelled.
fn outcome(log: &str) -> Option<String> {
    let reply: Value = serde_json::from_str(log_line(log, "perm")).expect("reply is JSON");
    let outcome = &reply["result"]["outcome"];
    match outcome["outcome"].as_str() {
        Some("selected") => Some(outcome["optionId"].as_str().expect("optionId").to_owned()),
        Some("cancelled") => None,
        _ => panic!("unexpected permission reply: {reply}"),
    }
}

/// The test app: settings, the theme, the editor, and the panel's key bindings.
fn setup(cx: &mut TestAppContext) {
    data_dir_once();
    cx.update(|cx| {
        let store = settings::SettingsStore::test(cx);
        cx.set_global(store);
        theme_settings::init(theme::LoadThemes::JustBase, cx);
        editor::init(cx);
        agent_panel::panel::init(cx);
    });
    cx.executor().allow_parking();
}

/// A vault of `a.md` and `c.md`, its run workspace, and the run's dirs on its snapshot.
struct Fixture {
    run: support::Run,
    vault: PathBuf,
    workspace: RunWorkspace,
}

fn fixture(writable: bool) -> Fixture {
    let mut run = run_dirs(writable);
    let root = run.spec.home.parent().expect("root").to_path_buf();
    let vault = root.join("vault");
    fs::create_dir_all(&vault).expect("vault");
    fs::write(vault.join("a.md"), "# A\n").expect("a");
    fs::write(vault.join("c.md"), "# C\n").expect("c");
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
    Fixture {
        run,
        vault,
        workspace,
    }
}

/// A starter that runs `script` (the whole agent) under the sandbox, as a host would.
async fn stub_starter(
    cx: &mut TestAppContext,
    run: &support::Run,
    script: String,
    mode: Mode,
    deadline: Duration,
) -> Starter {
    let spec = &run.spec;
    let login = [("PATH".into(), "/usr/bin:/bin".into())];
    let env = run.agent_home.agent_env(login, &spec.home, &spec.run_tmp);
    let command = sandboxed_command(
        spec,
        &env,
        Path::new("/bin/sh"),
        &["-c".into(), script.into()],
    )
    .expect("command");
    let project = Project::example([spec.snapshot.as_path()], &mut cx.to_async()).await;
    let store = project.read_with(cx, |project, _| project.agent_server_store().downgrade());
    let snapshot = spec.snapshot.clone();
    Box::new(move |cx| {
        AgentRun::start(
            ServerId::new("run-stub"),
            command.clone(),
            project.clone(),
            store.clone(),
            snapshot.clone(),
            mode,
            None,
            None,
            deadline,
            cx,
        )
    })
}

fn open_panel(
    cx: &mut TestAppContext,
    fixture: Fixture,
    start: Starter,
) -> (
    Entity<AgentPanelView>,
    &mut VisualTestContext,
    PathBuf,
    support::Run,
) {
    // The run's dirs (the snapshot among them) live as long as the test holds `Run`.
    let Fixture {
        run,
        vault,
        workspace,
    } = fixture;
    let host = PanelHost {
        start,
        workspace,
        vault: vault.clone(),
        unsaved: Box::new(|_| BTreeSet::new()),
    };
    let (panel, cx) = cx.add_window_view(|_, cx| AgentPanelView::new(host, cx));
    (panel, cx, vault, run)
}

/// Lays out and paints the window, so `render` runs for the current state.
fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| {
        let _ = window.draw(cx);
    });
}

async fn wait(cx: &mut VisualTestContext, what: &str, cond: impl Fn(&mut App) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if cx.update(|_, cx| cond(cx)) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out: {what}");
        cx.executor().timer(Duration::from_millis(20)).await;
    }
}

/// Enter pressed and released on the focused control: a keyboard click.
fn press_enter(cx: &mut VisualTestContext) {
    let enter = Keystroke::parse("enter").expect("keystroke");
    cx.simulate_event(KeyDownEvent {
        keystroke: enter.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    cx.simulate_event(KeyUpEvent { keystroke: enter });
}

fn press_start(cx: &mut VisualTestContext, panel: &Entity<AgentPanelView>) {
    // On macOS concurrent forks can inherit another launch's pipes and stall
    // Command::spawn. Drive the starter through its first poll under one lock.
    static LAUNCH: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = LAUNCH.lock().expect("test launch lock");
    cx.update(|window, cx| panel.update(cx, |panel, cx| panel.start(window, cx)));
    cx.run_until_parked();
}

fn phase(cx: &mut VisualTestContext, panel: &Entity<AgentPanelView>) -> Phase {
    cx.update(|_, cx| panel.read(cx).phase())
}

fn running<R>(
    cx: &mut VisualTestContext,
    panel: &Entity<AgentPanelView>,
    f: impl FnOnce(&Running, &App) -> R,
) -> R {
    cx.update(|_, cx| {
        let running = panel.read(cx).running().expect("running");
        f(running, cx)
    })
}

/// Types `text` into the composer and sends it, as Enviar does.
fn say(cx: &mut VisualTestContext, panel: &Entity<AgentPanelView>, text: &str) {
    let composer = running(cx, panel, |r, _| r.composer.clone());
    cx.update(|window, cx| {
        composer.update(cx, |composer, cx| {
            composer
                .editor()
                .update(cx, |editor, cx| editor.set_text(text, window, cx));
            composer.send(window, cx);
        })
    });
}

fn turn_running(cx: &mut VisualTestContext, panel: &Entity<AgentPanelView>) -> bool {
    running(cx, panel, |r, cx| r.composer.read(cx).is_running(cx))
}

async fn start_running(cx: &mut VisualTestContext, panel: &Entity<AgentPanelView>) {
    press_start(cx, panel);
    draw(cx);
    wait(cx, "running", |cx| {
        panel.read(cx).phase() != Phase::Starting
    })
    .await;
    assert_eq!(
        phase(cx, panel),
        Phase::Running,
        "{:?}",
        cx.update(|_, cx| panel.read(cx).error().cloned())
    );
}

async fn wait_turn_end(cx: &mut VisualTestContext, panel: &Entity<AgentPanelView>) {
    wait(cx, "turn end", |cx| {
        let running = panel.read(cx).running().expect("running");
        !running.composer.read(cx).is_running(cx)
    })
    .await;
}

#[gpui::test]
async fn an_ask_streams_into_the_thread_view(cx: &mut TestAppContext) {
    setup(cx);
    let fixture = fixture(false);
    let script = format!(
        "{}respond '{{\"sessionId\":\"s1\"}}'\nread_request\n{}{}respond '{{\"stopReason\":\"end_turn\"}}'\nexec sleep 600\n",
        handshake(),
        chunk("Olá, "),
        chunk("mundo.")
    );
    let start = stub_starter(cx, &fixture.run, script, Mode::Perguntar, START_DEADLINE).await;
    let (panel, cx, _vault, _run) = open_panel(cx, fixture, start);
    draw(cx);
    assert_eq!(phase(cx, &panel), Phase::Idle);

    // Keyboard only: tab reaches Iniciar, enter presses it.
    cx.update(|window, cx| {
        let focus = panel.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
    });
    draw(cx);
    cx.simulate_keystrokes("tab");
    draw(cx);
    assert!(
        cx.update(|window, cx| !panel.read(cx).focus_handle(cx).is_focused(window)),
        "tab moves focus off the panel, to Iniciar"
    );
    press_enter(cx);
    wait(cx, "running", |cx| panel.read(cx).phase() == Phase::Running).await;
    draw(cx);
    assert_eq!(
        running(cx, &panel, |r, cx| r.composer.read(cx).mode(cx)),
        Mode::Perguntar
    );

    // The panel's focus is the composer; shift-enter breaks the line, enter sends.
    cx.update(|window, cx| {
        let focus = panel.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
    });
    cx.simulate_keystrokes("o i shift-enter x");
    let editor = running(cx, &panel, |r, cx| r.composer.read(cx).editor().clone());
    assert_eq!(editor.read_with(cx, |e, cx| e.text(cx)), "oi\nx");
    cx.simulate_keystrokes("enter");
    assert_eq!(
        editor.read_with(cx, |e, cx| e.text(cx)),
        "",
        "Enviar clears the field"
    );
    assert!(turn_running(cx, &panel), "the turn runs");
    draw(cx);
    wait_turn_end(cx, &panel).await;
    draw(cx);

    let thread = running(cx, &panel, |r, _| r.thread.clone());
    let text = thread.read_with(cx, |thread, _| thread.text());
    assert!(text.contains("oi\nx"), "the user's message: {text}");
    assert!(text.contains("Olá, mundo."), "the streamed answer: {text}");
    let rows = thread.read_with(cx, |thread, _| thread.rows().to_vec());
    assert!(matches!(rows.first(), Some(Row::User(_))), "{rows:?}");
    assert!(matches!(rows.get(1), Some(Row::Assistant(_))), "{rows:?}");
    assert!(
        running(cx, &panel, |r, _| r.review.is_none()),
        "an ask changes nothing, so there is no review"
    );
}

#[gpui::test]
async fn negar_refuses_the_waiting_request(cx: &mut TestAppContext) {
    setup(cx);
    let fixture = fixture(true);
    let tmp = fixture.run.spec.run_tmp.clone();
    let options = [ALLOW_ONCE, ALLOW_ALWAYS, REJECT_ONCE].join(",");
    let script = format!(
        r#"{}respond '{{"sessionId":"s1"}}'
read_request
printf '%s\n' '{{"jsonrpc":"2.0","id":"p1","method":"session/request_permission","params":{{"sessionId":"s1","toolCall":{{"toolCallId":"t1","title":"ferramenta","kind":"execute","status":"pending","rawInput":{{"command":"ls","args":["-la","/"]}},"locations":[{{"path":"/etc/hosts"}}]}},"options":[{options}]}}}}'
while IFS= read -r reply || exit 4; do
    case "$reply" in *'"id":"p1"'*) break ;; esac
done
printf 'perm %s\n' "$reply" >> {tmp}/log
case "$reply" in *'"optionId":"go"'*|*'"optionId":"always"'*) : > {tmp}/ran ;; esac
respond '{{"stopReason":"end_turn"}}'
exec sleep 600
"#,
        handshake(),
        tmp = tmp.display(),
    );
    let start = stub_starter(cx, &fixture.run, script, Mode::Editar, START_DEADLINE).await;
    let (panel, cx, _vault, _run) = open_panel(cx, fixture, start);
    start_running(cx, &panel).await;

    say(cx, &panel, "rode o comando");
    let permission = running(cx, &panel, |r, _| r.permission.clone());
    wait(cx, "prompt", |cx| permission.read(cx).prompt(cx).is_some()).await;
    draw(cx);
    let prompt = cx
        .update(|_, cx| permission.read(cx).prompt(cx))
        .expect("prompt");
    assert_eq!(prompt.title.as_ref(), "ferramenta");
    assert_eq!(prompt.kind, "Comando");
    // The title is the agent's; the prompt also shows what it would run and touch.
    // A sibling argument never hides behind the bare command.
    let input = prompt.input.as_ref().expect("input shown").text.as_ref();
    assert!(input.contains("\"ls\"") && input.contains("-la"), "{input}");
    assert_eq!(prompt.locations, [("/etc/hosts".into(), true)]);
    assert_eq!(prompt.more_locations, 0);

    permission.update(cx, |permission, cx| permission.deny(cx));
    wait_turn_end(cx, &panel).await;
    draw(cx);
    assert!(cx.update(|_, cx| permission.read(cx).prompt(cx)).is_none());
    let log = fs::read_to_string(tmp.join("log")).expect("agent log");
    assert_eq!(outcome(&log).as_deref(), Some("no"), "{log}");
    assert!(!tmp.join("ran").exists(), "the command never ran");
}

/// A command far longer than a screen is shown whole, in a scrolling area, and the drawn
/// "Permitir uma vez" answers the request it was drawn for.
#[gpui::test]
async fn a_long_input_is_shown_whole_and_permitir_answers_its_request(cx: &mut TestAppContext) {
    setup(cx);
    let fixture = fixture(true);
    let tmp = fixture.run.spec.run_tmp.clone();
    let options = [ALLOW_ONCE, ALLOW_ALWAYS, REJECT_ONCE].join(",");
    let command = format!("echo {} FIM-DO-COMANDO", "x".repeat(5000));
    let script = format!(
        r#"{}respond '{{"sessionId":"s1"}}'
read_request
printf '%s\n' '{{"jsonrpc":"2.0","id":"p1","method":"session/request_permission","params":{{"sessionId":"s1","toolCall":{{"toolCallId":"t1","title":"ferramenta","kind":"execute","status":"pending","rawInput":{{"command":"{command}"}}}},"options":[{options}]}}}}'
while IFS= read -r reply || exit 4; do
    case "$reply" in *'"id":"p1"'*) break ;; esac
done
printf 'perm %s\n' "$reply" >> {tmp}/log
case "$reply" in *'"optionId":"go"'*) : > {tmp}/ran ;; esac
respond '{{"stopReason":"end_turn"}}'
exec sleep 600
"#,
        handshake(),
        tmp = tmp.display(),
    );
    let start = stub_starter(cx, &fixture.run, script, Mode::Editar, START_DEADLINE).await;
    let (panel, cx, _vault, _run) = open_panel(cx, fixture, start);
    start_running(cx, &panel).await;

    say(cx, &panel, "rode o comando");
    let permission = running(cx, &panel, |r, _| r.permission.clone());
    wait(cx, "prompt", |cx| permission.read(cx).prompt(cx).is_some()).await;
    draw(cx);
    let prompt = cx
        .update(|_, cx| permission.read(cx).prompt(cx))
        .expect("prompt");
    let input = prompt.input.as_ref().expect("input shown");
    assert_eq!(
        input.text.as_ref(),
        command.as_str(),
        "the whole command is shown"
    );
    assert_eq!(input.size_line(), "1 linha, 5020 caracteres");

    // "Permitir uma vez" turns on once what it allows has been drawn.
    draw(cx);
    let allow = cx
        .debug_bounds("permitir-uma-vez")
        .expect("Permitir uma vez is drawn");
    cx.simulate_click(allow.center(), Modifiers::none());
    wait_turn_end(cx, &panel).await;
    draw(cx);
    assert!(cx.update(|_, cx| permission.read(cx).prompt(cx)).is_none());
    let log = fs::read_to_string(tmp.join("log")).expect("agent log");
    assert_eq!(outcome(&log).as_deref(), Some("go"), "{log}");
    assert!(tmp.join("ran").exists(), "the command ran once");
}

/// A call's input that changes while its prompt is up: a click on the button drawn for the
/// old input does not allow the new one; once the new input has been drawn, its overflow
/// notice follows it and "Permitir uma vez" answers.
#[gpui::test]
async fn an_input_changed_after_it_was_shown_is_shown_before_permitir_counts(
    cx: &mut TestAppContext,
) {
    setup(cx);
    let fixture = fixture(true);
    let tmp = fixture.run.spec.run_tmp.clone();
    let options = [ALLOW_ONCE, ALLOW_ALWAYS, REJECT_ONCE].join(",");
    let script = format!(
        r#"{}respond '{{"sessionId":"s1"}}'
read_request
printf '%s\n' '{{"jsonrpc":"2.0","id":"p1","method":"session/request_permission","params":{{"sessionId":"s1","toolCall":{{"toolCallId":"t1","title":"ferramenta","kind":"execute","status":"pending","rawInput":{{"command":"ls"}}}},"options":[{options}]}}}}'
while IFS= read -r reply || exit 4; do
    case "$reply" in *'"id":"p1"'*) break ;; esac
done
printf 'perm %s\n' "$reply" >> {tmp}/log
case "$reply" in *'"optionId":"go"'*) : > {tmp}/ran ;; esac
respond '{{"stopReason":"end_turn"}}'
exec sleep 600
"#,
        handshake(),
        tmp = tmp.display(),
    );
    let start = stub_starter(cx, &fixture.run, script, Mode::Editar, START_DEADLINE).await;
    let (panel, cx, _vault, _run) = open_panel(cx, fixture, start);
    start_running(cx, &panel).await;

    say(cx, &panel, "rode o comando");
    let (run, permission) = running(cx, &panel, |r, _| (r.run.clone(), r.permission.clone()));
    wait(cx, "prompt", |cx| permission.read(cx).prompt(cx).is_some()).await;
    draw(cx);
    draw(cx);
    assert!(
        cx.debug_bounds("entrada-longa").is_none(),
        "a short input does not overflow"
    );

    // The agent's update and the click land in one stretch, with no frame between them, so
    // the click is on the button drawn for `ls`.
    let allow = cx
        .debug_bounds("permitir-uma-vez")
        .expect("Permitir uma vez is drawn")
        .center();
    let command = format!("echo {}FIM-DO-COMANDO", "palavra ".repeat(2000));
    let update: acp_v1::SessionUpdate = serde_json::from_value(serde_json::json!({
        "sessionUpdate": "tool_call_update",
        "toolCallId": "t1",
        "rawInput": {"command": command},
    }))
    .expect("update");
    cx.update(|window, cx| {
        let thread = run.read(cx).thread().clone();
        thread
            .update(cx, |thread, cx| thread.handle_session_update(update, cx))
            .expect("the update applies");
        let (button, modifiers) = (MouseButton::Left, Modifiers::none());
        window.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                button,
                position: allow,
                modifiers,
                click_count: 1,
                first_mouse: false,
            }),
            cx,
        );
        window.dispatch_event(
            PlatformInput::MouseUp(MouseUpEvent {
                button,
                position: allow,
                modifiers,
                click_count: 1,
            }),
            cx,
        );
    });
    let prompt = cx.update(|_, cx| permission.read(cx).prompt(cx));
    assert!(
        prompt
            .and_then(|p| p.input)
            .is_some_and(|input| input.text.ends_with("FIM-DO-COMANDO")),
        "a click on what was shown before does not answer for the new input"
    );

    draw(cx);
    draw(cx);
    assert!(
        cx.debug_bounds("entrada-longa").is_some(),
        "the overflow notice follows the new input"
    );
    let allow = cx
        .debug_bounds("permitir-uma-vez")
        .expect("Permitir uma vez is drawn");
    cx.simulate_click(allow.center(), Modifiers::none());
    wait_turn_end(cx, &panel).await;
    draw(cx);
    let log = fs::read_to_string(tmp.join("log")).expect("agent log");
    assert_eq!(outcome(&log).as_deref(), Some("go"), "{log}");
    assert!(tmp.join("ran").exists(), "the command ran once");
}

/// A call whose ninth path changes while its prompt is up, to another path in the snapshot:
/// the eight paths shown, the hidden counts and the input stay the same, and still a click
/// on the button drawn before does not allow the changed call.
#[gpui::test]
async fn a_hidden_location_changed_after_it_was_shown_is_shown_before_permitir_counts(
    cx: &mut TestAppContext,
) {
    let paths = |snapshot: &Path, ninth: &str| -> Value {
        (0..10)
            .map(|i| {
                let name = if i == 8 {
                    ninth.to_owned()
                } else {
                    format!("n{i}.md")
                };
                serde_json::json!({"path": snapshot.join(name)})
            })
            .collect()
    };
    a_click_on_a_stale_drawing_does_not_answer(
        cx,
        |snapshot| paths(snapshot, "n8.md"),
        |snapshot| paths(snapshot, "trocado.md"),
        (8, 2),
    )
    .await;
}

/// A call whose only location moves to another line while its prompt is up: the prompt shows
/// no line, so the drawing stays the same, and still a click on it does not allow the call.
#[gpui::test]
async fn a_location_whose_line_changed_after_it_was_shown_is_shown_before_permitir_counts(
    cx: &mut TestAppContext,
) {
    let at = |snapshot: &Path, line: u32| -> Value {
        serde_json::json!([{"path": snapshot.join("n0.md"), "line": line}])
    };
    a_click_on_a_stale_drawing_does_not_answer(
        cx,
        |snapshot| at(snapshot, 1),
        |snapshot| at(snapshot, 40),
        (1, 0),
    )
    .await;
}

/// Puts up a prompt for a call at `first`, changes its locations to `changed` and clicks the
/// "Permitir uma vez" drawn before with no frame between, then checks that the click answers
/// nothing, that the drawing showed `shown` (paths drawn, paths not drawn) before and after,
/// and that a click once the changed call is drawn answers it.
async fn a_click_on_a_stale_drawing_does_not_answer(
    cx: &mut TestAppContext,
    first: impl Fn(&Path) -> Value,
    changed: impl Fn(&Path) -> Value,
    shown: (usize, usize),
) {
    setup(cx);
    let fixture = fixture(true);
    let tmp = fixture.run.spec.run_tmp.clone();
    let snapshot = fixture.run.spec.snapshot.clone();
    let options = [ALLOW_ONCE, ALLOW_ALWAYS, REJECT_ONCE].join(",");
    let script = format!(
        r#"{}respond '{{"sessionId":"s1"}}'
read_request
printf '%s\n' '{{"jsonrpc":"2.0","id":"p1","method":"session/request_permission","params":{{"sessionId":"s1","toolCall":{{"toolCallId":"t1","title":"ferramenta","kind":"execute","status":"pending","rawInput":{{"command":"ls"}},"locations":{locations}}},"options":[{options}]}}}}'
while IFS= read -r reply || exit 4; do
    case "$reply" in *'"id":"p1"'*) break ;; esac
done
printf 'perm %s\n' "$reply" >> {tmp}/log
respond '{{"stopReason":"end_turn"}}'
exec sleep 600
"#,
        handshake(),
        locations = first(&snapshot),
        tmp = tmp.display(),
    );
    let start = stub_starter(cx, &fixture.run, script, Mode::Editar, START_DEADLINE).await;
    let (panel, cx, _vault, _run) = open_panel(cx, fixture, start);
    start_running(cx, &panel).await;

    say(cx, &panel, "rode o comando");
    let (run, permission) = running(cx, &panel, |r, _| (r.run.clone(), r.permission.clone()));
    wait(cx, "prompt", |cx| permission.read(cx).prompt(cx).is_some()).await;
    draw(cx);
    draw(cx);
    let before = cx
        .update(|_, cx| permission.read(cx).prompt(cx))
        .expect("prompt");
    assert_eq!((before.locations.len(), before.more_locations), shown);

    // The update and the click land with no frame between them, as in the test above.
    let allow = cx
        .debug_bounds("permitir-uma-vez")
        .expect("Permitir uma vez is drawn")
        .center();
    let update: acp_v1::SessionUpdate = serde_json::from_value(serde_json::json!({
        "sessionUpdate": "tool_call_update",
        "toolCallId": "t1",
        "locations": changed(&snapshot),
    }))
    .expect("update");
    cx.update(|window, cx| {
        let thread = run.read(cx).thread().clone();
        thread
            .update(cx, |thread, cx| thread.handle_session_update(update, cx))
            .expect("the update applies");
        let (button, modifiers) = (MouseButton::Left, Modifiers::none());
        window.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                button,
                position: allow,
                modifiers,
                click_count: 1,
                first_mouse: false,
            }),
            cx,
        );
        window.dispatch_event(
            PlatformInput::MouseUp(MouseUpEvent {
                button,
                position: allow,
                modifiers,
                click_count: 1,
            }),
            cx,
        );
    });
    let after = cx.update(|_, cx| permission.read(cx).prompt(cx));
    assert!(
        after.is_some(),
        "a click on what was drawn before does not answer for the changed call"
    );
    let after = after.expect("prompt");
    assert_eq!(
        (&after.locations, after.more_locations, after.more_outside),
        (
            &before.locations,
            before.more_locations,
            before.more_outside
        ),
        "what is shown did not change"
    );
    assert!(!tmp.join("log").exists(), "the agent got no answer");

    // Once the changed call has been drawn, "Permitir uma vez" answers for it.
    draw(cx);
    draw(cx);
    let allow = cx
        .debug_bounds("permitir-uma-vez")
        .expect("Permitir uma vez is drawn");
    cx.simulate_click(allow.center(), Modifiers::none());
    wait_turn_end(cx, &panel).await;
    let log = fs::read_to_string(tmp.join("log")).expect("agent log");
    assert_eq!(outcome(&log).as_deref(), Some("go"), "{log}");
}

/// The agent answers `initialize`, then never answers `session/new`.
fn silent_script() -> String {
    format!("{HOLD}{}exec sleep 600\n", handshake())
}

async fn wait_up(cx: &mut VisualTestContext, liveness: &Liveness) {
    wait(cx, "agent up", |_| liveness.is_up()).await;
}

async fn wait_gone(cx: &mut VisualTestContext, liveness: &Liveness) {
    // An entity's state drops when the app next flushes effects, at the end of an update.
    cx.update(|_, _| {});
    wait(cx, "agent exit", |_| !liveness.alive()).await;
}

#[gpui::test]
async fn cancelar_while_starting_leaves_no_agent(cx: &mut TestAppContext) {
    setup(cx);
    let fixture = fixture(false);
    let liveness = Liveness::new(&fixture.run.spec.run_tmp);
    let start = stub_starter(
        cx,
        &fixture.run,
        silent_script(),
        Mode::Perguntar,
        START_DEADLINE,
    )
    .await;
    let (panel, cx, _vault, _run) = open_panel(cx, fixture, start);
    press_start(cx, &panel);
    wait_up(cx, &liveness).await;
    assert_eq!(phase(cx, &panel), Phase::Starting);
    assert!(liveness.alive(), "the agent is up while Starting");
    draw(cx);

    panel.update(cx, |panel, cx| panel.cancel_start(cx));
    assert_eq!(phase(cx, &panel), Phase::Idle);
    wait_gone(cx, &liveness).await;
    draw(cx);
}

#[gpui::test]
async fn a_missing_agent_shows_its_own_message(cx: &mut TestAppContext) {
    setup(cx);
    let fixture = fixture(false);
    let spec = fixture.run.spec.clone();
    let missing = spec.agent_dir.join("bin/claude-agent-acp");
    let expected = sandboxed_command(&spec, &[], &missing, &[])
        .expect_err("missing agent")
        .to_string();
    let start: Starter = Box::new(
        move |_| match sandboxed_command(&spec, &[], &missing, &[]) {
            Ok(_) => panic!("the agent is missing"),
            Err(error) => Task::ready(Err(error)),
        },
    );
    let (panel, cx, _vault, _run) = open_panel(cx, fixture, start);
    for attempt in ["start", "Tentar de novo"] {
        press_start(cx, &panel);
        wait(cx, attempt, |cx| panel.read(cx).phase() == Phase::Failed).await;
        draw(cx);
        let error = cx.update(|_, cx| panel.read(cx).error().cloned());
        assert_eq!(error.as_deref(), Some(expected.as_str()), "{attempt}");
        assert!(expected.contains("não está instalado"), "{expected}");
    }
}

#[gpui::test]
async fn a_silent_agent_shows_the_deadline(cx: &mut TestAppContext) {
    setup(cx);
    let fixture = fixture(false);
    let liveness = Liveness::new(&fixture.run.spec.run_tmp);
    let deadline = Duration::from_secs(2);
    let start = stub_starter(cx, &fixture.run, silent_script(), Mode::Perguntar, deadline).await;
    let (panel, cx, _vault, _run) = open_panel(cx, fixture, start);
    press_start(cx, &panel);
    wait_up(cx, &liveness).await;
    wait(cx, "failed", |cx| panel.read(cx).phase() == Phase::Failed).await;
    draw(cx);
    let error = cx
        .update(|_, cx| panel.read(cx).error().cloned())
        .expect("error");
    assert_eq!(error.as_ref(), "o agente não respondeu em 2 s");
    wait_gone(cx, &liveness).await;
}

/// Turn one edits `a.md` and adds `b.md` with a link; turn two rewrites `b.md`.
fn editing_script(snapshot: &Path) -> String {
    let snapshot = snapshot.display();
    format!(
        "{}respond '{{\"sessionId\":\"s1\"}}'
read_request
printf '# A\\nmais\\n' > '{snapshot}/a.md'
printf 'veja https://exemplo.test\\n' > '{snapshot}/b.md'
respond '{{\"stopReason\":\"end_turn\"}}'
read_request
printf 'outra https://exemplo.test/2\\n' > '{snapshot}/b.md'
respond '{{\"stopReason\":\"end_turn\"}}'
exec sleep 600
",
        handshake()
    )
}

fn files(
    cx: &mut VisualTestContext,
    panel: &Entity<AgentPanelView>,
) -> Vec<(String, ChangeKind, BTreeSet<Flag>)> {
    running(cx, panel, |r, cx| {
        let review = r.review.as_ref().expect("review");
        review
            .read(cx)
            .review()
            .files()
            .iter()
            .map(|(change, flags)| (change.path.as_str().to_owned(), change.kind, flags.clone()))
            .collect()
    })
}

#[gpui::test]
async fn the_review_gates_aplicar_across_turns(cx: &mut TestAppContext) {
    setup(cx);
    let fixture = fixture(true);
    let script = editing_script(&fixture.run.spec.snapshot);
    let start = stub_starter(cx, &fixture.run, script, Mode::Editar, START_DEADLINE).await;
    let (panel, cx, vault, _run) = open_panel(cx, fixture, start);
    start_running(cx, &panel).await;

    say(cx, &panel, "edite");
    wait_turn_end(cx, &panel).await;
    wait(cx, "review", |cx| {
        panel.read(cx).running().is_some_and(|r| r.review.is_some())
    })
    .await;
    draw(cx);
    let expected = [
        ("a.md".to_owned(), ChangeKind::Modified, BTreeSet::new()),
        (
            "b.md".to_owned(),
            ChangeKind::Added,
            BTreeSet::from([Flag::Url]),
        ),
    ];
    assert_eq!(files(cx, &panel), expected);
    let review = running(cx, &panel, |r, _| r.review.clone().expect("review"));
    assert!(
        !review.read_with(cx, |r, _| r.can_apply()),
        "b.md is unopened"
    );

    // A disabled Aplicar does nothing.
    review.update(cx, |review, cx| review.apply(cx));
    assert!(review.read_with(cx, |r, _| r.outcome().is_none()));
    assert!(!vault.join("b.md").exists());

    let b = RelPath::new("b.md").expect("path");
    review.update(cx, |review, cx| review.open(&b, cx));
    draw(cx);
    assert_eq!(
        review.read_with(cx, |r, _| r.opened().cloned()),
        Some(b.clone())
    );
    let diff = review.read_with(cx, |r, _| r.diff().to_vec());
    assert!(
        diff.iter()
            .any(|(_, line)| line.as_ref() == "+veja https://exemplo.test"),
        "{diff:?}"
    );
    assert!(
        review.read_with(cx, |r, _| r.can_apply()),
        "every flagged file is opened"
    );

    // Turn two rewrites the opened b.md: a new review, and b.md must be opened again.
    say(cx, &panel, "mais uma");
    wait_turn_end(cx, &panel).await;
    wait(cx, "new review", |cx| {
        panel
            .read(cx)
            .running()
            .and_then(|r| r.review.as_ref())
            .is_some_and(|r| r.entity_id() != review.entity_id())
    })
    .await;
    draw(cx);
    assert_eq!(files(cx, &panel), expected);
    let second = running(cx, &panel, |r, _| r.review.clone().expect("review"));
    assert!(second.read_with(cx, |r, _| r.opened().is_none()));
    assert!(
        !second.read_with(cx, |r, _| r.can_apply()),
        "the rewrite is unseen"
    );
    let diff = {
        second.update(cx, |review, cx| review.open(&b, cx));
        second.read_with(cx, |r, _| r.diff().to_vec())
    };
    assert!(
        diff.iter()
            .any(|(_, line)| line.as_ref() == "+outra https://exemplo.test/2"),
        "the diff shows the second turn's text: {diff:?}"
    );

    // Descartar puts the snapshot back and closes the review; the vault never changed.
    second.update(cx, |review, cx| review.discard(cx));
    draw(cx);
    assert!(running(cx, &panel, |r, _| r.review.is_none()));
    let changeset = panel.read_with(cx, |p, _| p.workspace().changeset().expect("changeset"));
    assert!(changeset.is_empty(), "{changeset:?}");
    assert_eq!(fs::read_to_string(vault.join("a.md")).expect("a"), "# A\n");
    assert!(!vault.join("b.md").exists());
}

#[gpui::test]
async fn aplicar_writes_the_vault_and_names_each_conflict(cx: &mut TestAppContext) {
    setup(cx);
    let fixture = fixture(true);
    let script = editing_script(&fixture.run.spec.snapshot);
    let start = stub_starter(cx, &fixture.run, script, Mode::Editar, START_DEADLINE).await;
    let (panel, cx, vault, _run) = open_panel(cx, fixture, start);
    let events = Rc::new(RefCell::new(Vec::new()));
    let _events = cx.update(|_, cx| {
        let events = events.clone();
        cx.subscribe(&panel, move |_, event: &AgentPanelEvent, _| {
            events.borrow_mut().push(event.clone())
        })
    });
    start_running(cx, &panel).await;

    say(cx, &panel, "edite");
    wait_turn_end(cx, &panel).await;
    wait(cx, "review", |cx| {
        panel.read(cx).running().is_some_and(|r| r.review.is_some())
    })
    .await;
    let review = running(cx, &panel, |r, _| r.review.clone().expect("review"));
    review.update(cx, |review, cx| {
        review.open(&RelPath::new("b.md").expect("path"), cx)
    });
    // The user edits a.md in the vault meanwhile: the vault keeps it.
    fs::write(vault.join("a.md"), "# A\neu\n").expect("user edit");

    review.update(cx, |review, cx| review.apply(cx));
    draw(cx);
    let a = RelPath::new("a.md").expect("path");
    let copy = RelPath::new("a (agente).md").expect("path");
    let expected = Applied {
        applied: 1,
        conflicts: vec![(a.clone(), Some(copy.clone()))],
        failed: Vec::new(),
    };
    assert_eq!(
        review.read_with(cx, |r, _| r.outcome().cloned()),
        Some(Outcome::Applied(expected.clone()))
    );
    let lines: Vec<String> = expected.lines().iter().map(|l| l.to_string()).collect();
    assert_eq!(
        lines,
        [
            "Aplicados: 1",
            "Conflito em a.md: a versão do agente está em a (agente).md",
        ]
    );
    assert!(
        !review.read_with(cx, |r, _| r.can_apply()),
        "Aplicar runs once"
    );

    assert_eq!(
        fs::read_to_string(vault.join("b.md")).expect("b"),
        "veja https://exemplo.test\n"
    );
    assert_eq!(
        fs::read_to_string(vault.join("a.md")).expect("a"),
        "# A\neu\n"
    );
    assert_eq!(
        fs::read_to_string(vault.join("a (agente).md")).expect("copy"),
        "# A\nmais\n"
    );
    let b = RelPath::new("b.md").expect("path");
    assert_eq!(*events.borrow(), [AgentPanelEvent::Applied(vec![b, copy])]);
}

/// One editing turn (a.md changed, b.md added) up to its review, with b.md opened so
/// Aplicar is allowed; the panel's events go to the returned list.
async fn reviewed_turn(
    cx: &mut VisualTestContext,
    panel: &Entity<AgentPanelView>,
) -> (
    Entity<ReviewView>,
    Rc<RefCell<Vec<AgentPanelEvent>>>,
    gpui::Subscription,
) {
    let events = Rc::new(RefCell::new(Vec::new()));
    let subscription = cx.update(|_, cx| {
        let events = events.clone();
        cx.subscribe(panel, move |_, event: &AgentPanelEvent, _| {
            events.borrow_mut().push(event.clone())
        })
    });
    start_running(cx, panel).await;
    say(cx, panel, "edite");
    wait_turn_end(cx, panel).await;
    wait(cx, "review", |cx| {
        panel.read(cx).running().is_some_and(|r| r.review.is_some())
    })
    .await;
    let review = running(cx, panel, |r, _| r.review.clone().expect("review"));
    review.update(cx, |review, cx| {
        review.open(&RelPath::new("b.md").expect("path"), cx)
    });
    (review, events, subscription)
}

fn read(vault: &Path, name: &str) -> Option<String> {
    fs::read_to_string(vault.join(name)).ok()
}

#[gpui::test]
async fn desfazer_puts_the_vault_back_once(cx: &mut TestAppContext) {
    setup(cx);
    let fixture = fixture(true);
    let script = editing_script(&fixture.run.spec.snapshot);
    let start = stub_starter(cx, &fixture.run, script, Mode::Editar, START_DEADLINE).await;
    let (panel, cx, vault, _run) = open_panel(cx, fixture, start);
    let (review, events, _events) = reviewed_turn(cx, &panel).await;
    assert!(
        !review.read_with(cx, |r, _| r.can_undo()),
        "nothing to undo yet"
    );

    review.update(cx, |review, cx| review.apply(cx));
    draw(cx);
    assert_eq!(read(&vault, "a.md").as_deref(), Some("# A\nmais\n"));
    assert!(
        review.read_with(cx, |r, _| r.can_undo()),
        "Desfazer is offered"
    );
    let (a, b) = (
        RelPath::new("a.md").expect("path"),
        RelPath::new("b.md").expect("path"),
    );
    let written = AgentPanelEvent::Applied(vec![a, b]);
    assert_eq!(*events.borrow(), std::slice::from_ref(&written));

    review.update(cx, |review, cx| review.undo(cx));
    draw(cx);
    assert_eq!(
        review.read_with(cx, |r, _| r.outcome().cloned()),
        Some(Outcome::Undone)
    );
    assert_eq!(read(&vault, "a.md").as_deref(), Some("# A\n"));
    assert_eq!(read(&vault, "b.md"), None, "the agent's new note is gone");
    assert_eq!(read(&vault, "c.md").as_deref(), Some("# C\n"));
    assert_eq!(
        *events.borrow(),
        [written.clone(), written.clone()],
        "the host reloads what Desfazer put back"
    );

    // A second Desfazer, from the button or a stray event, does nothing.
    assert!(!review.read_with(cx, |r, _| r.can_undo()));
    review.update(cx, |review, cx| review.undo(cx));
    review.update(cx, |_, cx| cx.emit(ReviewEvent::Desfazer));
    draw(cx);
    assert_eq!(read(&vault, "a.md").as_deref(), Some("# A\n"));
    assert_eq!(read(&vault, "b.md"), None);
    assert_eq!(events.borrow().len(), 2);
    assert_eq!(
        review.read_with(cx, |r, _| r.outcome().cloned()),
        Some(Outcome::Undone)
    );
}

#[gpui::test]
async fn desfazer_is_refused_whole_once_the_vault_changed(cx: &mut TestAppContext) {
    setup(cx);
    let fixture = fixture(true);
    let script = editing_script(&fixture.run.spec.snapshot);
    let start = stub_starter(cx, &fixture.run, script, Mode::Editar, START_DEADLINE).await;
    let (panel, cx, vault, _run) = open_panel(cx, fixture, start);
    let (review, events, _events) = reviewed_turn(cx, &panel).await;
    review.update(cx, |review, cx| review.apply(cx));
    draw(cx);
    // The user edits a note Aplicar wrote.
    fs::write(vault.join("a.md"), "# A\nmais\neu\n").expect("user edit");

    review.update(cx, |review, cx| review.undo(cx));
    draw(cx);
    assert_eq!(
        review.read_with(cx, |r, _| r.alert().map(|a| a.to_string())),
        Some(
            "Desfazer recusado: a.md mudou desde o Aplicar ou saiu da Lixeira; nada foi desfeito."
                .to_owned()
        )
    );
    assert!(matches!(
        review.read_with(cx, |r, _| r.outcome().cloned()),
        Some(Outcome::Applied(_))
    ));
    assert_eq!(read(&vault, "a.md").as_deref(), Some("# A\nmais\neu\n"));
    assert_eq!(
        read(&vault, "b.md").as_deref(),
        Some("veja https://exemplo.test\n"),
        "nothing was put back"
    );
    assert_eq!(events.borrow().len(), 1, "nothing to reload");
    assert!(
        review.read_with(cx, |r, _| r.can_undo()),
        "the undo stays for another try"
    );
}

#[gpui::test]
async fn a_failed_record_after_aplicar_keeps_its_undo_and_says_so(cx: &mut TestAppContext) {
    use std::os::unix::fs::PermissionsExt as _;
    setup(cx);
    let fixture = fixture(true);
    let baseline = fixture
        .run
        .spec
        .home
        .parent()
        .expect("root")
        .join("data/runs/r1/baseline");
    assert!(baseline.is_dir(), "{}", baseline.display());
    let script = editing_script(&fixture.run.spec.snapshot);
    let start = stub_starter(cx, &fixture.run, script, Mode::Editar, START_DEADLINE).await;
    let (panel, cx, vault, _run) = open_panel(cx, fixture, start);
    let (review, events, _events) = reviewed_turn(cx, &panel).await;

    let mode =
        |mode| fs::set_permissions(&baseline, fs::Permissions::from_mode(mode)).expect("chmod");
    mode(0o500);
    review.update(cx, |review, cx| review.apply(cx));
    mode(0o700);
    draw(cx);
    let a = RelPath::new("a.md").expect("path");
    assert_eq!(
        review.read_with(cx, |r, _| r.outcome().cloned()),
        Some(Outcome::Applied(Applied {
            applied: 1,
            conflicts: Vec::new(),
            failed: Vec::new(),
        })),
        "the vault was written, and the review says what"
    );
    assert_eq!(
        review.read_with(cx, |r, _| r.alert().map(|a| a.to_string())),
        Some("As mudanças foram aplicadas, mas a conversa não conseguiu registrá-las.".to_owned())
    );
    assert_eq!(read(&vault, "a.md").as_deref(), Some("# A\nmais\n"));
    assert_eq!(
        *events.borrow(),
        [AgentPanelEvent::Applied(vec![a.clone()])]
    );
    assert!(
        review.read_with(cx, |r, _| r.can_undo()),
        "its undo is kept"
    );

    review.update(cx, |review, cx| review.undo(cx));
    draw(cx);
    assert_eq!(
        review.read_with(cx, |r, _| r.outcome().cloned()),
        Some(Outcome::Undone)
    );
    assert_eq!(read(&vault, "a.md").as_deref(), Some("# A\n"));
    assert_eq!(read(&vault, "b.md"), None);
    assert_eq!(review.read_with(cx, |r, _| r.alert().cloned()), None);
}
