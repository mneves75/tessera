//! KTD6 end to end through [`AgentRun`]: a sandboxed stub agent asks permission for one
//! tool call and runs it only when the reply selects its "allow once" option. Each case
//! checks the reply the agent got and whether the tool ran.
#![cfg(unix)]

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::time::Duration;

use agent_client_protocol::v2::schema as acp;
use agent_panel::policy::Mode;
use agent_panel::review::{Flag, Review};
use agent_panel::store::{AgentRun, RunError, START_DEADLINE, sandboxed_command};
use futures::FutureExt as _;
use gpui::{Entity, TestAppContext};
use project::{AgentId as ServerId, Project};
use run_workspace::{ChangeKind, ExcludeSet, RelPath, RunWorkspace, Scope};
use serde_json::Value;

mod support;
use support::{HOLD, Liveness, data_dir_once, log_line, run_dirs};

const ALLOW_ONCE: &str = r#"{"optionId":"go","name":"Permitir","kind":"allow_once"}"#;
const ALLOW_ALWAYS: &str = r#"{"optionId":"always","name":"Sempre","kind":"allow_always"}"#;
const REJECT_ONCE: &str = r#"{"optionId":"no","name":"Negar","kind":"reject_once"}"#;
/// A refusal that shares the allow-once option's id.
const REJECT_AS_GO: &str = r#"{"optionId":"go","name":"Rejeitar","kind":"reject_once"}"#;

/// The agent: one prompt, one permission request for a `kind` tool call offering
/// `options`. It logs the reply and touches `ran` only on the allow-once option.
/// `path`, when given, is the one location the tool call names; `input`, its raw input.
fn stub_script(
    run_tmp: &Path,
    kind: &str,
    options: &str,
    path: Option<&Path>,
    input: Option<&str>,
) -> String {
    let tmp = run_tmp.display();
    let mut locations = path
        .map(|p| format!(r#","locations":[{{"path":"{}"}}]"#, p.display()))
        .unwrap_or_default();
    if let Some(input) = input {
        locations.push_str(&format!(r#","rawInput":{input}"#));
    }
    format!(
        r#"
LOG={tmp}/log
read_request() {{
    IFS= read -r request || exit 2
    request_id=$(printf '%s' "$request" | sed -nE 's/.*"id":("[^"]*"|[0-9]+).*/\1/p')
    test -n "$request_id" || exit 3
}}
respond() {{
    printf '{{"jsonrpc":"2.0","id":%s,"result":%s}}\n' "$request_id" "$1"
}}
read_request
respond '{{"protocolVersion":1,"agentCapabilities":{{}},"authMethods":[]}}'
read_request
respond '{{"sessionId":"s1"}}'
read_request
printf '%s\n' '{{"jsonrpc":"2.0","id":"p1","method":"session/request_permission","params":{{"sessionId":"s1","toolCall":{{"toolCallId":"t1","title":"ferramenta","kind":"{kind}","status":"pending"{locations}}},"options":[{options}]}}}}'
while IFS= read -r reply || exit 4; do
    case "$reply" in *'"id":"p1"'*) break ;; esac
    printf 'note %s\n' "$reply" >> "$LOG"
done
printf 'perm %s\n' "$reply" >> "$LOG"
case "$reply" in *'"optionId":"go"'*) : > {tmp}/ran ;; esac
respond '{{"stopReason":"end_turn"}}'
# Deaf to EOF: only the run's kill ends it.
exec sleep 600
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

async fn within<T>(
    cx: &TestAppContext,
    what: &str,
    fut: impl std::future::Future<Output = T>,
) -> T {
    let timeout = cx.background_executor.timer(Duration::from_secs(30)).fuse();
    let fut = fut.fuse();
    futures::pin_mut!(fut, timeout);
    futures::select! {
        value = fut => value,
        _ = timeout => panic!("timed out: {what}"),
    }
}

struct Case {
    name: &'static str,
    mode: Mode,
    kind: &'static str,
    options: Vec<&'static str>,
    /// The location the call names: relative to the snapshot, or absolute.
    path: Option<&'static str>,
    /// The call's raw input, as JSON; `{snapshot}` stands for the snapshot's path.
    input: Option<&'static str>,
    /// The user's answer; `None` means the policy must answer without asking.
    user: Option<bool>,
    /// The option the agent must receive; `None` means the request is cancelled.
    expect: Option<&'static str>,
}

#[gpui::test]
async fn policy_answers_permission_requests_from_a_sandboxed_agent(cx: &mut TestAppContext) {
    data_dir_once();
    cx.update(|cx| {
        let store = settings::SettingsStore::test(cx);
        cx.set_global(store);
    });
    cx.executor().allow_parking();

    let all = vec![ALLOW_ONCE, ALLOW_ALWAYS, REJECT_ONCE];
    let cases = [
        Case {
            name: "Perguntar refuses an edit",
            mode: Mode::Perguntar,
            kind: "edit",
            options: all.clone(),
            path: None,
            input: None,
            user: None,
            expect: Some("no"),
        },
        Case {
            name: "Editar asks before a known edit in the snapshot, then allows it once, never always",
            mode: Mode::Editar,
            kind: "edit",
            options: all.clone(),
            path: Some("nota.md"),
            input: Some(r#"{"file_path":"{snapshot}/nota.md","old_string":"a","new_string":"b"}"#),
            user: Some(true),
            expect: Some("go"),
        },
        Case {
            name: "Editar asks before an edit in the snapshot that sends no input",
            mode: Mode::Editar,
            kind: "edit",
            options: all.clone(),
            path: Some("nota.md"),
            input: None,
            user: Some(true),
            expect: Some("go"),
        },
        Case {
            name: "Editar asks before an edit whose input names a path outside",
            mode: Mode::Editar,
            kind: "edit",
            options: all.clone(),
            path: Some("nota.md"),
            input: Some(r#"{"file_path":"{snapshot}/nota.md","destination":"/etc/hosts"}"#),
            user: Some(false),
            expect: Some("no"),
        },
        Case {
            name: "Editar asks before an edit outside the snapshot",
            mode: Mode::Editar,
            kind: "edit",
            options: all.clone(),
            path: Some("/etc/hosts"),
            input: None,
            user: Some(false),
            expect: Some("no"),
        },
        Case {
            name: "Editar asks before an edit that names no path",
            mode: Mode::Editar,
            kind: "edit",
            options: all.clone(),
            path: None,
            input: None,
            user: Some(true),
            expect: Some("go"),
        },
        Case {
            name: "a mode switch is refused",
            mode: Mode::Editar,
            kind: "switch_mode",
            options: all.clone(),
            path: None,
            input: None,
            user: None,
            expect: Some("no"),
        },
        Case {
            name: "Negar never runs the command",
            mode: Mode::Editar,
            kind: "execute",
            options: all.clone(),
            path: None,
            input: None,
            user: Some(false),
            expect: Some("no"),
        },
        Case {
            name: "Permitir uma vez runs it once",
            mode: Mode::Perguntar,
            kind: "execute",
            options: all.clone(),
            path: None,
            input: None,
            user: Some(true),
            expect: Some("go"),
        },
        Case {
            name: "only allow-always offered: allowing cancels",
            mode: Mode::Editar,
            kind: "execute",
            options: vec![ALLOW_ALWAYS, REJECT_ONCE],
            path: None,
            input: None,
            user: Some(true),
            expect: None,
        },
        Case {
            name: "no reject offered: refusing cancels",
            mode: Mode::Perguntar,
            kind: "edit",
            options: vec![ALLOW_ONCE],
            path: None,
            input: None,
            user: None,
            expect: None,
        },
        Case {
            name: "options sharing an id: a refusal cancels, never picks the shared id",
            mode: Mode::Perguntar,
            kind: "edit",
            options: vec![ALLOW_ONCE, REJECT_AS_GO],
            path: None,
            input: None,
            user: None,
            expect: None,
        },
        Case {
            name: "options sharing an id: the user is never asked, the call is cancelled",
            mode: Mode::Editar,
            kind: "execute",
            options: vec![ALLOW_ONCE, REJECT_AS_GO],
            path: None,
            input: None,
            user: None,
            expect: None,
        },
    ];

    for case in cases {
        let run = run_dirs(case.mode == Mode::Editar);
        let spec = &run.spec;
        let login = [("PATH".into(), "/usr/bin:/bin".into())];
        let env = run.agent_home.agent_env(login, &spec.home, &spec.run_tmp);
        let path = case.path.map(|p| spec.snapshot.join(p));
        let input = case
            .input
            .map(|i| i.replace("{snapshot}", &spec.snapshot.display().to_string()));
        let script = stub_script(
            &spec.run_tmp,
            case.kind,
            &case.options.join(","),
            path.as_deref(),
            input.as_deref(),
        );
        let command = sandboxed_command(
            spec,
            &env,
            Path::new("/bin/sh"),
            &["-c".into(), script.into()],
        )
        .expect("command");

        let project = Project::example([spec.snapshot.as_path()], &mut cx.to_async()).await;
        let store = project.read_with(cx, |project, _| project.agent_server_store().downgrade());
        let start = cx.update(|cx| {
            AgentRun::start(
                ServerId::new("run-stub"),
                command,
                project.clone(),
                store,
                spec.snapshot.clone(),
                case.mode,
                None,
                None,
                START_DEADLINE,
                cx,
            )
        });
        let agent: Entity<AgentRun> = within(cx, case.name, start).await.expect("start run");
        let turn = agent.update(cx, |agent, cx| agent.send("faça", cx));

        if let Some(allow) = case.user {
            let id = within(cx, case.name, async {
                loop {
                    if let Some(id) = agent.read_with(cx, |a, _| a.asking().first().copied()) {
                        break id;
                    }
                    cx.background_executor
                        .timer(Duration::from_millis(20))
                        .await;
                }
            })
            .await;
            agent.update(cx, |agent, cx| agent.answer(id, allow, cx));
        }
        within(cx, case.name, turn).await.expect("turn finished");

        let log = fs::read_to_string(spec.run_tmp.join("log")).expect("agent log");
        assert_eq!(
            outcome(&log).as_deref(),
            case.expect,
            "{}: {log}",
            case.name
        );
        assert_eq!(
            spec.run_tmp.join("ran").exists(),
            case.expect == Some("go"),
            "{}: the tool ran iff it was allowed once",
            case.name
        );
        assert!(
            agent.read_with(cx, |a, _| a.asking().is_empty()),
            "{}: nothing left waiting",
            case.name
        );
        drop(agent);
    }
}

#[test]
fn a_missing_agent_gets_its_own_message() {
    let run = run_dirs(false);
    let missing = run.spec.agent_dir.join("bin/claude-agent-acp");
    let error = sandboxed_command(&run.spec, &[], &missing, &[]).expect_err("missing agent");
    assert!(
        matches!(error, RunError::AgentMissing(ref p) if *p == missing),
        "{error:?}"
    );
    assert!(error.to_string().contains("não está instalado"), "{error}");
}

#[gpui::test]
async fn cancel_refuses_the_waiting_request_and_drop_kills_the_agent(cx: &mut TestAppContext) {
    data_dir_once();
    cx.update(|cx| {
        let store = settings::SettingsStore::test(cx);
        cx.set_global(store);
    });
    cx.executor().allow_parking();

    let run = run_dirs(true);
    let spec = &run.spec;
    let login = [("PATH".into(), "/usr/bin:/bin".into())];
    let env = run.agent_home.agent_env(login, &spec.home, &spec.run_tmp);
    let options = [ALLOW_ONCE, REJECT_ONCE].join(",");
    let script = format!(
        "{HOLD}{}",
        stub_script(&spec.run_tmp, "execute", &options, None, None)
    );
    let liveness = Liveness::new(&spec.run_tmp);
    let command = sandboxed_command(
        spec,
        &env,
        Path::new("/bin/sh"),
        &["-c".into(), script.into()],
    )
    .expect("command");
    let project = Project::example([spec.snapshot.as_path()], &mut cx.to_async()).await;
    let store = project.read_with(cx, |project, _| project.agent_server_store().downgrade());
    let start = cx.update(|cx| {
        AgentRun::start(
            ServerId::new("run-stub"),
            command,
            project.clone(),
            store,
            spec.snapshot.clone(),
            Mode::Editar,
            None,
            None,
            START_DEADLINE,
            cx,
        )
    });
    let agent: Entity<AgentRun> = within(cx, "start", start).await.expect("start run");
    let turn = agent.update(cx, |agent, cx| agent.send("faça", cx));
    within(cx, "asking", async {
        while agent.read_with(cx, |a, _| a.asking().is_empty()) {
            cx.background_executor
                .timer(Duration::from_millis(20))
                .await;
        }
    })
    .await;
    let cancel = agent.update(cx, |agent, cx| agent.cancel(cx));
    within(cx, "cancel", cancel).await.expect("cancel");
    let _ = within(cx, "turn", turn).await;

    let log = fs::read_to_string(spec.run_tmp.join("log")).expect("agent log");
    assert_eq!(
        outcome(&log),
        None,
        "the waiting request is cancelled: {log}"
    );
    assert!(!spec.run_tmp.join("ran").exists(), "the tool never ran");
    assert!(agent.read_with(cx, |a, _| a.asking().is_empty()));

    assert!(liveness.alive(), "the agent lives until the run is dropped");
    drop(agent);
    drop(project);
    // An entity's state drops when the app next flushes effects, at the end of an update.
    cx.update(|_| {});
    within(cx, "agent exit", async {
        while liveness.alive() {
            cx.background_executor
                .timer(Duration::from_millis(50))
                .await;
        }
    })
    .await;
}

/// The stub's opening: answers `initialize`, then reads `session/new`.
/// The shell side of the handshake: answers initialize with `capabilities`, then reads
/// the session request (`session/new` or `session/load`) into `$request`.
fn handshake(capabilities: &str) -> String {
    format!(
        r#"
read_request() {{
    IFS= read -r request || exit 2
    request_id=$(printf '%s' "$request" | sed -nE 's/.*"id":("[^"]*"|[0-9]+).*/\1/p')
}}
respond() {{
    printf '{{"jsonrpc":"2.0","id":%s,"result":%s}}\n' "$request_id" "$1"
}}
read_request
respond '{{"protocolVersion":1,"agentCapabilities":{capabilities},"authMethods":[]}}'
read_request
"#
    )
}

fn setup(cx: &mut TestAppContext) {
    cx.update(|cx| {
        let store = settings::SettingsStore::test(cx);
        cx.set_global(store);
    });
    cx.executor().allow_parking();
}

/// Starts [`handshake`] then `script` as a sandboxed agent in Perguntar.
async fn start_stub(
    cx: &mut TestAppContext,
    run: &support::Run,
    script: &str,
) -> (Entity<Project>, Result<Entity<AgentRun>, RunError>) {
    start_stub_with(cx, run, "{}", script, None, START_DEADLINE).await
}

async fn start_stub_with(
    cx: &mut TestAppContext,
    run: &support::Run,
    capabilities: &str,
    script: &str,
    resume: Option<&str>,
    deadline: Duration,
) -> (Entity<Project>, Result<Entity<AgentRun>, RunError>) {
    let spec = &run.spec;
    let login = [("PATH".into(), "/usr/bin:/bin".into())];
    let env = run.agent_home.agent_env(login, &spec.home, &spec.run_tmp);
    let script = format!("{}{script}", handshake(capabilities));
    let command = sandboxed_command(
        spec,
        &env,
        Path::new("/bin/sh"),
        &["-c".into(), script.into()],
    )
    .expect("command");
    let project = Project::example([spec.snapshot.as_path()], &mut cx.to_async()).await;
    let store = project.read_with(cx, |project, _| project.agent_server_store().downgrade());
    let start = cx.update(|cx| {
        AgentRun::start(
            ServerId::new("run-stub"),
            command,
            project.clone(),
            store,
            spec.snapshot.clone(),
            Mode::Perguntar,
            None,
            resume.map(|id| acp::SessionId::new(id.to_owned())),
            deadline,
            cx,
        )
    });
    let result = within(cx, "start", start).await;
    (project, result)
}

fn chunk(text: &str) -> String {
    format!(
        r#"printf '%s\n' '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"s1","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"{text}"}}}}}}}}'
"#
    )
}

/// The user's answer is carried out for the call as it is when answered: an agent that
/// turns the call it asked about into one the mode forbids is refused, though allowed.
#[gpui::test]
async fn an_answer_judges_the_call_as_it_is_when_answered(cx: &mut TestAppContext) {
    data_dir_once();
    setup(cx);
    let run = run_dirs(false);
    let tmp = run.spec.run_tmp.display().to_string();
    let snapshot = run.spec.snapshot.display().to_string();
    let options = [ALLOW_ONCE, REJECT_ONCE].join(",");
    let script = format!(
        r#"respond '{{"sessionId":"s1"}}'
read_request
printf '%s\n' '{{"jsonrpc":"2.0","id":"p1","method":"session/request_permission","params":{{"sessionId":"s1","toolCall":{{"toolCallId":"t1","title":"ferramenta","kind":"execute","status":"pending","rawInput":{{"command":"ls"}}}},"options":[{options}]}}}}'
while [ ! -e {tmp}/update ]; do sleep 0.05; done
printf '%s\n' '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"s1","update":{{"sessionUpdate":"tool_call_update","toolCallId":"t1","kind":"edit","rawInput":{{"file_path":"nota.md","old_string":"a","new_string":"b"}},"locations":[{{"path":"{snapshot}/nota.md"}}]}}}}}}'
while IFS= read -r reply || exit 4; do
    case "$reply" in *'"id":"p1"'*) break ;; esac
done
printf 'perm %s\n' "$reply" >> {tmp}/log
case "$reply" in *'"optionId":"go"'*) : > {tmp}/ran ;; esac
respond '{{"stopReason":"end_turn"}}'
exec sleep 600
"#
    );
    let (_project, agent) = start_stub(cx, &run, &script).await;
    let agent = agent.expect("start run");
    let turn = agent.update(cx, |agent, cx| agent.send("faça", cx));
    // The agent changes the call once it is asked about.
    let id = within(cx, "asked", async {
        loop {
            if let Some(id) = agent.read_with(cx, |a, _| a.asking().first().copied()) {
                break id;
            }
            cx.background_executor
                .timer(Duration::from_millis(20))
                .await;
        }
    })
    .await;
    fs::write(run.spec.run_tmp.join("update"), "").expect("update");
    within(cx, "changed", async {
        while !agent.read_with(cx, |a, cx| {
            a.thread()
                .read(cx)
                .tool_call(&acp::ToolCallId::new("t1"))
                .is_some_and(|(_, call)| *call.kind() == acp::ToolKind::Edit)
        }) {
            cx.background_executor
                .timer(Duration::from_millis(20))
                .await;
        }
    })
    .await;
    agent.update(cx, |agent, cx| agent.answer(id, true, cx));
    within(cx, "turn", turn).await.expect("turn finished");
    let log = fs::read_to_string(run.spec.run_tmp.join("log")).expect("agent log");
    assert_eq!(
        outcome(&log).as_deref(),
        Some("no"),
        "an edit in Perguntar is refused: {log}"
    );
    assert!(!run.spec.run_tmp.join("ran").exists(), "the edit never ran");
}

#[gpui::test]
async fn an_ask_streams_its_answer(cx: &mut TestAppContext) {
    data_dir_once();
    setup(cx);
    let run = run_dirs(false);
    let script = format!(
        "respond '{{\"sessionId\":\"s1\"}}'\nread_request\n{}{}respond '{{\"stopReason\":\"end_turn\"}}'\nexec sleep 600\n",
        chunk("Olá, "),
        chunk("mundo.")
    );
    let (_project, agent) = start_stub(cx, &run, &script).await;
    let agent = agent.expect("start run");
    let turn = agent.update(cx, |agent, cx| agent.send("oi", cx));
    within(cx, "turn", turn).await.expect("turn finished");
    let text = agent.read_with(cx, |a, cx| a.thread().read(cx).to_markdown(cx));
    assert!(text.contains("Olá, mundo."), "{text}");
}

#[gpui::test]
async fn an_agent_that_is_not_logged_in_gets_its_own_message(cx: &mut TestAppContext) {
    data_dir_once();
    setup(cx);
    let run = run_dirs(false);
    let script = r#"printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32000,"message":"Authentication required"}}\n' "$request_id"
exec sleep 600
"#;
    let (_project, agent) = start_stub(cx, &run, script).await;
    let error = agent.expect_err("not logged in");
    assert!(matches!(error, RunError::NotLoggedIn(None)), "{error:?}");
    assert!(error.to_string().contains("pede login"), "{error}");
}

/// JSON-RPC answers a frame it cannot parse with a parse error (-32700) and keeps the
/// connection: the agent gets the typed error, and the run still starts.
#[gpui::test]
async fn a_malformed_frame_is_refused_and_the_run_survives(cx: &mut TestAppContext) {
    data_dir_once();
    setup(cx);
    let run = run_dirs(false);
    let script = r#"printf 'isto não é json {\n'
IFS= read -r reply || exit 4
printf 'reply %s\n' "$reply" >> "$TMPDIR/log"
respond '{"sessionId":"s1"}'
exec sleep 600
"#;
    let (_project, agent) = start_stub(cx, &run, script).await;
    agent.expect("the run survives the bad frame");
    let log = fs::read_to_string(run.spec.run_tmp.join("log")).expect("agent log");
    let reply: Value = serde_json::from_str(log_line(&log, "reply")).expect("reply is JSON");
    assert_eq!(reply["error"]["code"], -32700, "{reply}");
}

#[gpui::test]
async fn an_edit_shows_a_review_of_two_files(cx: &mut TestAppContext) {
    data_dir_once();
    setup(cx);
    let mut run = run_dirs(true);
    let root = run.spec.home.parent().expect("root").to_path_buf();
    let vault = root.join("vault");
    fs::create_dir_all(&vault).expect("vault");
    fs::write(vault.join("a.md"), "# A\n").expect("a");
    fs::write(vault.join("c.md"), "# C\n").expect("c");
    let excluded = ExcludeSet::new([]);
    fs::create_dir_all(root.join("data")).expect("data");
    let (workspace, _) =
        RunWorkspace::from_vault(&root.join("data"), "r1", &vault, &Scope::Vault, &excluded)
            .expect("snapshot");
    run.spec.snapshot = workspace.snapshot_dir();
    let snapshot = run.spec.snapshot.display().to_string();
    let script = format!(
        "respond '{{\"sessionId\":\"s1\"}}'\nread_request\nprintf '# A\\nmais\\n' > '{snapshot}/a.md'\nprintf 'veja https://exemplo.test\\n' > '{snapshot}/b.md'\nrespond '{{\"stopReason\":\"end_turn\"}}'\nexec sleep 600\n"
    );
    let (_project, agent) = start_stub(cx, &run, &script).await;
    let agent = agent.expect("start run");
    let turn = agent.update(cx, |agent, cx| agent.send("edite", cx));
    within(cx, "turn", turn).await.expect("turn finished");

    let mut review = Review::new(workspace.changeset().expect("changeset"));
    let files: Vec<_> = review
        .files()
        .iter()
        .map(|(change, flags)| (change.path.as_str(), change.kind, flags.clone()))
        .collect();
    assert_eq!(
        files,
        [
            ("a.md", ChangeKind::Modified, BTreeSet::new()),
            ("b.md", ChangeKind::Added, BTreeSet::from([Flag::Url])),
        ]
    );
    assert!(!review.can_apply(), "the linked file must be opened first");
    review.open(&RelPath::new("b.md").expect("path"));
    assert!(review.can_apply());
    assert_eq!(
        fs::read_to_string(vault.join("a.md")).expect("a"),
        "# A\n",
        "the vault is untouched"
    );
}

/// A malformed frame never answers the pending `session/new`; the deadline turns that
/// into a typed error, and the dropped connection kills the agent.
#[gpui::test]
async fn a_malformed_frame_becomes_a_typed_error(cx: &mut TestAppContext) {
    data_dir_once();
    setup(cx);
    let run = run_dirs(false);
    let script = format!(
        "{HOLD}{}",
        r#"printf 'isto não é json {\n'
exec sleep 600
"#
    );
    let deadline = Duration::from_secs(2);
    let liveness = Liveness::new(&run.spec.run_tmp);
    let (_project, agent) = start_stub_with(cx, &run, "{}", &script, None, deadline).await;
    let error = agent.expect_err("no answer");
    assert!(
        matches!(error, RunError::NoResponse(d) if d == deadline),
        "{error:?}"
    );
    assert!(error.to_string().contains("não respondeu"), "{error}");
    cx.update(|_| {});
    let gone = within(cx, "agent exit", async {
        while liveness.alive() {
            cx.background_executor
                .timer(Duration::from_millis(50))
                .await;
        }
    });
    gone.await;
}

#[gpui::test]
async fn resume_loads_the_earlier_session(cx: &mut TestAppContext) {
    data_dir_once();
    setup(cx);
    let run = run_dirs(false);
    let script = r#"printf 'load %s\n' "$request" >> "$TMPDIR/log"
respond '{}'
exec sleep 600
"#;
    let (_project, agent) = start_stub_with(
        cx,
        &run,
        r#"{"loadSession":true}"#,
        script,
        Some("antiga"),
        START_DEADLINE,
    )
    .await;
    let agent = agent.expect("resume");
    let log = fs::read_to_string(run.spec.run_tmp.join("log")).expect("agent log");
    let request: Value = serde_json::from_str(log_line(&log, "load")).expect("request is JSON");
    assert_eq!(request["method"], "session/load", "{request}");
    assert_eq!(request["params"]["sessionId"], "antiga", "{request}");
    let id = agent.read_with(cx, |agent, cx| {
        agent.thread().read(cx).session_id().to_string()
    });
    assert_eq!(id, "antiga");
}
