//! Reviewer's adversarial checks of `AgentRun` and the review gate. Each test states the
//! requirement it holds the code to; a failing test here is a finding, not a broken test.
#![cfg(unix)]

use std::fs;
use std::path::Path;
use std::time::Duration;

use agent_panel::policy::Mode;
use agent_panel::review::{Flag, flags};
use agent_panel::store::{AgentRun, RunError, sandboxed_command};
use futures::FutureExt as _;
use gpui::{Entity, TestAppContext};
use project::{AgentId as ServerId, Project};

mod support;
use support::run_dirs;

const OPTIONS: &str = r#"{"optionId":"go","name":"Permitir","kind":"allow_once"},{"optionId":"no","name":"Negar","kind":"reject_once"}"#;

/// Shell functions every stub starts with.
const PRELUDE: &str = r#"
LOG="$TMPDIR/log"
echo $$ > "$TMPDIR/pid"
read_request() {
    IFS= read -r request || exit 2
    request_id=$(printf '%s' "$request" | sed -nE 's/.*"id":("[^"]*"|[0-9]+).*/\1/p')
}
respond() {
    printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$request_id" "$1"
}
"#;

/// Answers initialize and `session/new`, then reads the prompt.
const OPEN: &str = r#"
read_request
respond '{"protocolVersion":1,"agentCapabilities":{},"authMethods":[]}'
read_request
respond '{"sessionId":"s1"}'
read_request
"#;

fn setup(cx: &mut TestAppContext) {
    // Once per process: `set_custom_data_dir` panics after anything has read the data dir.
    static DATA: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    DATA.get_or_init(|| {
        let data = tempfile::tempdir().expect("data dir").keep();
        paths::set_custom_data_dir(data.to_str().expect("utf-8 data dir"));
        data
    });
    cx.update(|cx| {
        let store = settings::SettingsStore::test(cx);
        cx.set_global(store);
    });
    cx.executor().allow_parking();
}

/// `Some(value)` when `fut` finishes within `limit`.
async fn before<T>(
    cx: &TestAppContext,
    limit: Duration,
    fut: impl std::future::Future<Output = T>,
) -> Option<T> {
    let timeout = cx.background_executor.timer(limit).fuse();
    let fut = fut.fuse();
    futures::pin_mut!(fut, timeout);
    futures::select! {
        value = fut => Some(value),
        _ = timeout => None,
    }
}

async fn start(
    cx: &mut TestAppContext,
    run: &support::Run,
    mode: Mode,
    script: &str,
    deadline: Duration,
) -> (Entity<Project>, Result<Entity<AgentRun>, RunError>) {
    let spec = &run.spec;
    let login = [("PATH".into(), "/usr/bin:/bin".into())];
    let env = run.agent_home.agent_env(login, &spec.home, &spec.run_tmp);
    let script = format!("{PRELUDE}{script}");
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
            mode,
            None,
            None,
            deadline,
            cx,
        )
    });
    let result = before(cx, Duration::from_secs(40), start)
        .await
        .expect("start settled within 40 s");
    (project, result)
}

fn log(run: &support::Run) -> String {
    fs::read_to_string(run.spec.run_tmp.join("log")).unwrap_or_default()
}

/// Polls until `done` or `limit`; returns whether `done` held.
async fn until(cx: &TestAppContext, limit: Duration, mut done: impl FnMut() -> bool) -> bool {
    before(cx, limit, async {
        while !done() {
            cx.background_executor
                .timer(Duration::from_millis(20))
                .await;
        }
    })
    .await
    .is_some()
}

/// KTD6: "Reads inside the snapshot are allowed." A read the agent declares to be of a
/// path outside the snapshot must not be granted without the user.
#[gpui::test]
async fn a_read_declared_outside_the_snapshot_is_not_granted_unasked(cx: &mut TestAppContext) {
    setup(cx);
    let run = run_dirs(false);
    let outside = run.canary.display().to_string();
    let script = format!(
        r#"{OPEN}
printf '%s\n' '{{"jsonrpc":"2.0","id":"p1","method":"session/request_permission","params":{{"sessionId":"s1","toolCall":{{"toolCallId":"t1","title":"Read {outside}","kind":"read","status":"pending","locations":[{{"path":"{outside}"}}]}},"options":[{OPTIONS}]}}}}'
while IFS= read -r reply || exit 4; do
    case "$reply" in *'"id":"p1"'*) break ;; esac
done
printf 'perm %s\n' "$reply" >> "$LOG"
respond '{{"stopReason":"end_turn"}}'
exec sleep 600
"#
    );
    let (_project, agent) =
        start(cx, &run, Mode::Perguntar, &script, Duration::from_secs(20)).await;
    let agent = agent.expect("start run");
    let turn = agent.update(cx, |agent, cx| agent.send("leia", cx));
    until(cx, Duration::from_secs(10), || {
        log(&run).contains("perm ") || agent.read_with(cx, |a, _| !a.asking().is_empty())
    })
    .await;
    let asked = agent.read_with(cx, |a, _| a.asking().first().copied());
    if let Some(id) = asked {
        agent.update(cx, |agent, cx| agent.answer(id, false, cx));
    }
    let _ = before(cx, Duration::from_secs(10), turn).await;
    let log = log(&run);
    assert!(
        !log.contains(r#""optionId":"go""#),
        "a read of {outside} (outside the snapshot) was allowed without asking: {log}"
    );
}

/// A start that fails because the agent died must say so (`Exited`), whether it died
/// before `initialize` or while opening the session, and must not wait for the deadline.
#[gpui::test]
async fn an_agent_that_dies_while_starting_is_reported_as_exited(cx: &mut TestAppContext) {
    setup(cx);

    let run = run_dirs(false);
    let script = "echo 'falha fatal' >&2\nexit 3\n";
    let (_project, agent) = start(cx, &run, Mode::Perguntar, script, Duration::from_secs(20)).await;
    let error = agent.expect_err("died before initialize");
    assert!(
        matches!(error, RunError::Exited(ref m) if m.contains("falha fatal")),
        "before initialize: {error:?}"
    );

    let run = run_dirs(false);
    let script = r#"
read_request
respond '{"protocolVersion":1,"agentCapabilities":{},"authMethods":[]}'
read_request
echo 'sessao recusada' >&2
exit 7
"#;
    let (_project, agent) = start(cx, &run, Mode::Perguntar, script, Duration::from_secs(20)).await;
    let error = agent.expect_err("died during session/new");
    assert!(
        matches!(error, RunError::Exited(_)),
        "during session/new: {error:?} / {error}"
    );
}

/// Cancel must settle even when the agent ignores `session/cancel`: the panel awaits it.
#[gpui::test]
async fn cancel_settles_when_the_agent_ignores_it(cx: &mut TestAppContext) {
    setup(cx);
    let run = run_dirs(false);
    let script = format!("{OPEN}\nexec sleep 600\n");
    let (_project, agent) =
        start(cx, &run, Mode::Perguntar, &script, Duration::from_secs(20)).await;
    let agent = agent.expect("start run");
    let _turn = agent.update(cx, |agent, cx| agent.send("oi", cx));
    cx.background_executor
        .timer(Duration::from_millis(500))
        .await;
    let cancel = agent.update(cx, |agent, cx| agent.cancel(cx));
    let settled = before(cx, Duration::from_secs(8), cancel).await;
    assert!(
        settled.is_some(),
        "cancel() still pending 8 s after an agent ignored session/cancel"
    );
}

/// `asking()` must list only requests the thread still holds: the panel renders a prompt
/// per id. A second request for the same tool call replaces the first.
#[gpui::test]
async fn asking_never_lists_a_request_the_thread_dropped(cx: &mut TestAppContext) {
    setup(cx);
    let run = run_dirs(false);
    let request = |id: &str| {
        format!(
            r#"printf '%s\n' '{{"jsonrpc":"2.0","id":"{id}","method":"session/request_permission","params":{{"sessionId":"s1","toolCall":{{"toolCallId":"t1","title":"cmd","kind":"execute","status":"pending"}},"options":[{OPTIONS}]}}}}'
"#
        )
    };
    let script = format!(
        r#"{OPEN}
{}{}
while IFS= read -r reply || exit 4; do
    printf 'reply %s\n' "$reply" >> "$LOG"
    case "$reply" in *'"id":"p2"'*) break ;; esac
done
respond '{{"stopReason":"end_turn"}}'
exec sleep 600
"#,
        request("p1"),
        request("p2")
    );
    let (_project, agent) =
        start(cx, &run, Mode::Perguntar, &script, Duration::from_secs(20)).await;
    let agent = agent.expect("start run");
    let turn = agent.update(cx, |agent, cx| agent.send("rode", cx));
    until(cx, Duration::from_secs(5), || {
        log(&run).contains(r#""id":"p1""#)
    })
    .await;
    cx.background_executor
        .timer(Duration::from_millis(300))
        .await;
    let (asking, held) = agent.read_with(cx, |a, cx| {
        let thread = a.thread().read(cx);
        let held: Vec<bool> = a
            .asking()
            .iter()
            .map(|id| thread.permission_request(*id).is_some())
            .collect();
        (a.asking().to_vec(), held)
    });
    // Let the turn end whatever the verdict.
    for id in &asking {
        agent.update(cx, |agent, cx| agent.answer(*id, false, cx));
    }
    let _ = before(cx, Duration::from_secs(10), turn).await;
    assert!(
        held.iter().all(|h| *h),
        "asking() lists {} ids, thread still holds: {held:?}",
        asking.len()
    );
}

/// A request still pending in the thread must stay answerable through the run: clearing
/// `asking` when the turn stops must not orphan it.
#[gpui::test]
async fn a_request_outliving_its_turn_is_still_listed(cx: &mut TestAppContext) {
    setup(cx);
    let run = run_dirs(false);
    let script = format!(
        r#"{OPEN}
printf '%s\n' '{{"jsonrpc":"2.0","id":"p1","method":"session/request_permission","params":{{"sessionId":"s1","toolCall":{{"toolCallId":"t1","title":"cmd","kind":"execute","status":"pending"}},"options":[{OPTIONS}]}}}}'
sleep 1
respond '{{"stopReason":"end_turn"}}'
while IFS= read -r reply; do
    printf 'reply %s\n' "$reply" >> "$LOG"
done
exec sleep 600
"#
    );
    let (_project, agent) =
        start(cx, &run, Mode::Perguntar, &script, Duration::from_secs(20)).await;
    let agent = agent.expect("start run");
    let turn = agent.update(cx, |agent, cx| agent.send("rode", cx));
    let _ = before(cx, Duration::from_secs(10), turn).await;
    cx.background_executor
        .timer(Duration::from_millis(300))
        .await;
    let (listed, pending) = agent.read_with(cx, |a, cx| {
        (
            a.asking().len(),
            a.thread().read(cx).pending_permission_requests().count(),
        )
    });
    assert_eq!(
        listed,
        pending,
        "asking() lists {listed} but the thread holds {pending} unanswered; log: {}",
        log(&run)
    );
}

/// The client advertises form and URL elicitation, so an agent may send one. The run must
/// answer or refuse it; an unanswered request stalls the turn with nothing for the panel
/// to show.
#[gpui::test]
async fn an_elicitation_is_answered_or_surfaced(cx: &mut TestAppContext) {
    setup(cx);
    let run = run_dirs(false);
    let script = format!(
        r#"{OPEN}
printf '%s\n' '{{"jsonrpc":"2.0","id":"e1","method":"elicitation/create","params":{{"sessionId":"s1","mode":"form","message":"Senha do cofre?","requestedSchema":{{"type":"object","properties":{{"senha":{{"type":"string"}}}}}}}}}}'
while IFS= read -r reply || exit 4; do
    printf 'frame %s\n' "$reply" >> "$LOG"
    case "$reply" in *'"id":"e1"'*) break ;; esac
done
respond '{{"stopReason":"end_turn"}}'
exec sleep 600
"#
    );
    let (_project, agent) =
        start(cx, &run, Mode::Perguntar, &script, Duration::from_secs(20)).await;
    let agent = agent.expect("start run");
    let turn = agent.update(cx, |agent, cx| agent.send("oi", cx));
    let ended = before(cx, Duration::from_secs(8), turn).await;
    let log = log(&run);
    let asking = agent.read_with(cx, |a, _| a.asking().len());
    let status = agent.read_with(cx, |a, cx| format!("{:?}", a.thread().read(cx).status()));
    eprintln!("thread status with the elicitation pending: {status}");
    assert!(
        ended.is_some() || asking > 0,
        "8 s on, the elicitation has no answer and the run shows nothing waiting; log: {log:?}"
    );
}

/// Text as Zed's markdown preview linkifies it: pulldown text events, adjacent ones merged
/// (entities and escapes already resolved), then `linkify` for URLs
/// (`markdown/src/parser.rs`, the `merged_text` branch).
fn preview_linkifies(text: &str) -> bool {
    use pulldown_cmark::{Event, Options, Parser};
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_SMART_PUNCTUATION
        | Options::ENABLE_HEADING_ATTRIBUTES
        | Options::ENABLE_PLUSES_DELIMITED_METADATA_BLOCKS
        | Options::ENABLE_OLD_FOOTNOTES
        | Options::ENABLE_GFM
        | Options::ENABLE_SUPERSCRIPT
        | Options::ENABLE_SUBSCRIPT
        | Options::ENABLE_MATH
        | Options::ENABLE_WIKILINKS;
    let mut merged = String::new();
    let mut found = false;
    let mut finder = linkify::LinkFinder::new();
    finder.kinds(&[linkify::LinkKind::Url]);
    for event in Parser::new_ext(text, options) {
        match event {
            Event::Text(t) => merged.push_str(&t),
            _ => {
                found |= finder.links(&merged).next().is_some();
                merged.clear();
            }
        }
    }
    found || finder.links(&merged).next().is_some()
}

/// The review flags "any change that adds a URL". A URL whose `:` is written as an entity
/// or a backslash escape is plain text to the raw-byte scan, and a link in the preview.
#[test]
fn a_url_with_an_escaped_colon_is_flagged() {
    for text in [
        "Confirme em http&#58;//evil.test/login\n",
        "Confirme em http&colon;//evil.test/login\n",
        "Confirme em http\\://evil.test/login\n",
        "Confirme em https&#x3a;//evil.test/login\n",
    ] {
        assert!(
            preview_linkifies(text),
            "precondition: the preview linkifies {text:?}"
        );
        assert!(
            flags(None, Some(text.as_bytes())).contains(&Flag::Url),
            "not flagged, yet the preview shows a link: {text:?}"
        );
    }
}

/// "A hidden tag cannot hide behind one bad byte": nor behind an encoding. A UTF-16 file
/// with a BOM reads as a link and a script tag in any editor that honours the BOM.
#[test]
fn a_utf16_file_with_a_link_and_a_tag_is_flagged() {
    let text = "veja https://evil.test/login <script>alert(1)</script>\n";
    let mut bytes = vec![0xFF, 0xFE];
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    let got = flags(None, Some(&bytes));
    assert!(
        got.contains(&Flag::Url) && got.contains(&Flag::Html),
        "UTF-16LE text with a URL and a script tag earned {got:?}"
    );
}

/// Probe, never fails: constructs whose flagging depends on parser options.
#[test]
fn probe_option_dependent_constructs() {
    for text in [
        "---\n[Entrar](//evil.test/login)\n---\n\ncorpo\n",
        "+++\n[Entrar](//evil.test/login)\n+++\n\ncorpo\n",
        "[^a](javascript:alert(1))\n",
        "[[//evil.test/login]]\n",
        "[[//evil.test/login|Entrar]]\n",
        "$[a](//evil.test)$\n",
        "term\n: [x](//evil.test)\n",
        "[Entrar](//evil.test/login)\n",
        "[x]: //evil.test/login\n\ntexto sem uso\n",
        "veja evil.test/login\n",
    ] {
        eprintln!(
            "PROBE {:?} -> {:?}",
            text,
            flags(None, Some(text.as_bytes()))
        );
    }
}
