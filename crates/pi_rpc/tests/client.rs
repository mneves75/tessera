//! `pi_rpc::Client` against `/bin/sh` stand-ins for pi: no network, no real pi.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use pi_rpc::{Agent, Client, Config, Error, Event, child_env};
use serde_json::Value;

const WAIT: Duration = Duration::from_secs(10);
/// Writing 64 MiB through the pipe can take much longer under load. The wait ends at `Exited`,
/// so only a failure uses the full budget.
const RECORD_WAIT: Duration = Duration::from_secs(120);

struct Rig {
    dir: tempfile::TempDir,
    /// The temp folder by its real path: agent mode refuses a link on its folder's path, and
    /// `/var` is one.
    real: PathBuf,
}

impl Rig {
    fn new() -> Rig {
        let dir = tempfile::tempdir().expect("temp dir");
        let real = dir.path().canonicalize().expect("real path");
        Rig { dir, real }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.real.join(name)
    }

    /// Writes an executable stand-in; `$OUT` in the body is a file in the temp dir.
    fn script(&self, body: &str) -> PathBuf {
        let path = self.path("pi");
        let out = self.path("out");
        let text = format!("#!/bin/sh\nOUT='{}'\n{body}\n", out.display());
        fs::write(&path, text).expect("write stand-in");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod stand-in");
        path
    }

    fn spawn(&self, program: PathBuf, extra_args: Vec<String>) -> (Client, Receiver<Event>) {
        let (tx, rx) = channel();
        let config = Config {
            program,
            cwd: self.dir.path().to_path_buf(),
            env: Vec::new(),
            extra_args,
            agent: None,
        };
        let client = Client::spawn(config, move |event| {
            let _ = tx.send(event);
        })
        .expect("spawn stand-in");
        (client, rx)
    }

    fn out_lines(&self) -> Vec<String> {
        fs::read_to_string(self.path("out"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }
}

/// Collects events until `stop` matches one (included) or the wait runs out.
fn collect_until(rx: &Receiver<Event>, stop: impl Fn(&Event) -> bool) -> Vec<Event> {
    collect_within(rx, WAIT, stop)
}

fn collect_within(
    rx: &Receiver<Event>,
    wait: Duration,
    stop: impl Fn(&Event) -> bool,
) -> Vec<Event> {
    let deadline = Instant::now() + wait;
    let mut events = Vec::new();
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        match rx.recv_timeout(left) {
            Ok(event) => {
                let done = stop(&event);
                events.push(event);
                if done {
                    return events;
                }
            }
            Err(_) => break,
        }
    }
    panic!("stop event never came; got {events:?}");
}

fn is_exited(event: &Event) -> bool {
    matches!(event, Event::Exited(_))
}

fn marker(event: &Event) -> bool {
    *event == Event::Status("marker".into())
}

const MARKER: &str = r#"printf '%s\n' '{"type":"extension_ui_request","id":"m","method":"notify","message":"marker"}'"#;

/// ADR 0012: the child always gets the flags its table lists, then the extra arguments.
#[test]
fn flags_then_extra_args_reach_the_child() {
    let rig = Rig::new();
    let program = rig.script(r#"printf '%s\n' "$@" > "$OUT""#);
    let (client, rx) = rig.spawn(program, vec!["--provider".into(), "x y".into()]);
    collect_until(&rx, is_exited);
    assert_eq!(
        rig.out_lines(),
        [
            "--mode",
            "rpc",
            "--no-tools",
            "--no-mcp",
            "--no-skills",
            "--no-prompt-templates",
            "--no-context-files",
            "--no-approve",
            "--no-session",
            "--provider",
            "x y",
        ]
    );
    client.shutdown(WAIT).expect("shutdown");
}

/// Agent mode's child gets no built-in tool and only Tessera's four (ADR 0021): `--no-tools` is
/// replaced by `--no-builtin-tools`, the `--tools` allowlist and Tessera's extension.
#[test]
fn agent_mode_disables_built_in_tools_and_allows_only_tesseras() {
    let rig = Rig::new();
    let program = rig.script(r#"printf '%s\n' "$@" > "$OUT""#);
    let (tx, rx) = channel();
    let client = Client::spawn(
        Config {
            program,
            cwd: rig.dir.path().to_path_buf(),
            env: Vec::new(),
            extra_args: Vec::new(),
            agent: Some(Agent {
                extension: "export default function () {}",
                dir: rig.path("agent"),
                login: None,
            }),
        },
        move |event| {
            let _ = tx.send(event);
        },
    )
    .expect("spawn stand-in");
    collect_until(&rx, is_exited);
    let args = rig.out_lines();
    assert!(!args.contains(&"--no-tools".to_owned()), "{args:?}");
    for flag in [
        "--no-builtin-tools",
        "--no-extensions",
        "--no-mcp",
        "--no-skills",
        "--no-session",
        "--no-context-files",
    ] {
        assert!(args.contains(&flag.to_owned()), "{flag} in {args:?}");
    }
    let at = args
        .iter()
        .position(|a| a == "--tools")
        .expect("an allowlist");
    assert_eq!(
        args[at + 1],
        "tessera_list_open_documents,tessera_read_document,tessera_propose_edit,tessera_find",
        "ADR 0021's four tools and no other"
    );
    let at = args.iter().position(|a| a == "-e").expect("the extension");
    assert_eq!(
        args[at + 1],
        rig.path("agent/extension/tessera-tools.js")
            .to_string_lossy()
    );
    client.shutdown(WAIT).expect("shutdown");
}

/// Final review, finding 9: Tessera's extension is written by descriptor into its own folder in
/// the agent folder; a link planted at that folder's name is never followed, and agent mode does
/// not start.
#[test]
fn a_link_at_the_extension_folder_is_not_followed() {
    let rig = Rig::new();
    let program = rig.script(r#"printf '%s\n' "$@" > "$OUT""#);
    let elsewhere = rig.path("elsewhere");
    fs::create_dir_all(&elsewhere).expect("mkdir");
    fs::create_dir_all(rig.path("agent")).expect("mkdir");
    std::os::unix::fs::symlink(&elsewhere, rig.path("agent/extension")).expect("planted");
    let spawned = Client::spawn(
        Config {
            program,
            cwd: rig.dir.path().to_path_buf(),
            env: Vec::new(),
            extra_args: Vec::new(),
            agent: Some(Agent {
                extension: "export default function () {}",
                dir: rig.path("agent"),
                login: None,
            }),
        },
        |_| {},
    );
    assert!(matches!(spawned, Err(Error::Spawn(_))), "refused");
    assert_eq!(fs::read_dir(&elsewhere).expect("list").count(), 0);
    assert!(rig.out_lines().is_empty(), "pi did not start");
}

/// A tool call from Tessera's extension is surfaced, not cancelled, and answered with its value;
/// a malformed one is cancelled like any other dialog.
#[test]
fn tool_calls_are_surfaced_and_answered() {
    let rig = Rig::new();
    let program = rig.script(&format!(
        r#"exec 3<&0; cat <&3 > "$OUT" &
printf '%s\n' '{{"type":"extension_ui_request","id":"t1","method":"input","title":"tessera-tool","placeholder":"{{\"tool\":\"tessera_find\",\"arguments\":{{\"text\":\"a\"}}}}"}}'
printf '%s\n' '{{"type":"extension_ui_request","id":"t2","method":"input","title":"tessera-tool","placeholder":"not json"}}'
{MARKER}
wait"#
    ));
    let (client, rx) = rig.spawn(program, Vec::new());
    let events = collect_until(&rx, marker);
    assert_eq!(
        events[0],
        Event::ToolCall {
            id: "t1".into(),
            name: "tessera_find".into(),
            arguments: serde_json::json!({"text": "a"}),
        }
    );
    client
        .answer_tool(&"t1".into(), "line 1: a")
        .expect("answer");
    std::thread::sleep(Duration::from_millis(200));
    client.shutdown(WAIT).expect("shutdown");
    let responses: Vec<Value> = rig
        .out_lines()
        .iter()
        .map(|l| serde_json::from_str(l).expect("response is JSON"))
        .collect();
    assert_eq!(
        responses,
        vec![
            serde_json::json!({"type":"extension_ui_response","id":"t2","cancelled":true}),
            serde_json::json!({"type":"extension_ui_response","id":"t1","value":"line 1: a"}),
        ]
    );
}

#[test]
fn prompt_streams_deltas_then_agent_end_and_settled() {
    let rig = Rig::new();
    let program = rig.script(
        r#"read -r line; printf '%s\n' "$line" > "$OUT"
printf '%s\n' '{"id":"tessera-1","type":"response","command":"prompt","success":true,"data":{"disposition":"started"}}'
printf '%s\n' '{"type":"agent_start"}'
printf '%s\n' '{"type":"message_update","assistantMessageEvent":{"type":"text_delta","contentIndex":0,"delta":"Hel"}}'
printf '%s\n' '{"type":"message_update","assistantMessageEvent":{"type":"thinking_delta","contentIndex":1,"delta":"hmm"}}'
printf '%s\r\n' '{"type":"message_update","assistantMessageEvent":{"type":"text_delta","contentIndex":0,"delta":"lo"}}'
printf '%s\n' '{"type":"agent_end","messages":[],"willRetry":false}'
printf '%s\n' '{"type":"agent_settled","aborted":false}'
cat > /dev/null"#,
    );
    let (client, rx) = rig.spawn(program, Vec::new());
    client.prompt("Say \"hi\"\nplease").expect("prompt");
    let events = collect_until(&rx, |e| *e == Event::Settled);
    assert_eq!(
        events,
        vec![
            Event::TextDelta("Hel".into()),
            Event::TextDelta("lo".into()),
            Event::AgentEnd,
            Event::Settled,
        ]
    );
    let sent: Value = serde_json::from_str(&rig.out_lines()[0]).expect("prompt record is JSON");
    assert_eq!(sent["type"], "prompt");
    assert_eq!(sent["message"], "Say \"hi\"\nplease");
    assert!(sent["id"].is_string(), "prompt carries an id: {sent}");
    client.shutdown(WAIT).expect("shutdown");
}

#[test]
fn unicode_line_separators_inside_a_string_do_not_split_the_record() {
    let rig = Rig::new();
    // Raw U+2028 (e2 80 a8) and U+2029 (e2 80 a9) bytes inside the JSON string.
    let program = rig.script(
        r#"printf '{"type":"message_update","assistantMessageEvent":{"type":"text_delta","delta":"a\342\200\250b\342\200\251c"}}\n'"#,
    );
    let (client, rx) = rig.spawn(program, Vec::new());
    let events = collect_until(&rx, is_exited);
    assert_eq!(events.len(), 2, "{events:?}");
    assert_eq!(events[0], Event::TextDelta("a\u{2028}b\u{2029}c".into()));
    client.shutdown(WAIT).expect("shutdown");
}

#[test]
fn each_dialog_request_gets_exactly_one_cancellation() {
    let rig = Rig::new();
    let program = rig.script(&format!(
        r#"exec 3<&0; cat <&3 > "$OUT" &
printf '%s\n' '{{"type":"extension_ui_request","id":"d1","method":"select","title":"t","options":["a","b"]}}'
printf '%s\n' '{{"type":"extension_ui_request","id":"d2","method":"confirm","title":"t","message":"m"}}'
printf '%s\n' '{{"type":"extension_ui_request","id":"d3","method":"input","title":"t"}}'
printf '%s\n' '{{"type":"extension_ui_request","id":"d4","method":"editor","title":"t","prefill":"x"}}'
{MARKER}
wait"#
    ));
    let (client, rx) = rig.spawn(program, Vec::new());
    collect_until(&rx, marker);
    client.shutdown(WAIT).expect("shutdown");
    let responses: Vec<Value> = rig
        .out_lines()
        .iter()
        .map(|l| serde_json::from_str(l).expect("response is JSON"))
        .collect();
    let expected: Vec<Value> = ["d1", "d2", "d3", "d4"]
        .iter()
        .map(|id| serde_json::json!({"type":"extension_ui_response","id":id,"cancelled":true}))
        .collect();
    assert_eq!(responses, expected);
}

#[test]
fn fire_and_forget_requests_get_no_response() {
    let rig = Rig::new();
    let program = rig.script(&format!(
        r#"exec 3<&0; cat <&3 > "$OUT" &
printf '%s\n' '{{"type":"extension_ui_request","id":"f1","method":"notify","message":"hello","notifyType":"info"}}'
printf '%s\n' '{{"type":"extension_ui_request","id":"f2","method":"setStatus","statusKey":"k","statusText":"busy"}}'
printf '%s\n' '{{"type":"extension_ui_request","id":"f3","method":"setWidget","widgetKey":"k","widgetLines":["x"]}}'
printf '%s\n' '{{"type":"extension_ui_request","id":"f4","method":"setTitle","title":"t"}}'
printf '%s\n' '{{"type":"extension_ui_request","id":"f5","method":"set_editor_text","text":"t"}}'
{MARKER}
wait"#
    ));
    let (client, rx) = rig.spawn(program, Vec::new());
    let events = collect_until(&rx, marker);
    client.shutdown(WAIT).expect("shutdown");
    assert_eq!(
        events,
        vec![
            Event::Status("hello".into()),
            Event::Status("busy".into()),
            Event::Status("marker".into()),
        ]
    );
    assert_eq!(rig.out_lines(), Vec::<String>::new());
}

#[test]
fn malformed_lines_are_reported_and_reading_continues() {
    let rig = Rig::new();
    let program = rig.script(
        r#"printf '%s\n' 'not json' '[1,2]' '"str"' '{"type":"message_update","assistantMessageEvent":{"type":"text_delta","delta":"ok"}}'"#,
    );
    let (client, rx) = rig.spawn(program, Vec::new());
    let events = collect_until(&rx, is_exited);
    assert_eq!(
        &events[..4],
        &[
            Event::Malformed("8 bytes: \"xxx_xxxx\"".into()),
            Event::Malformed("5 bytes: \".0.0.\"".into()),
            Event::Malformed("5 bytes: \".xxx.\"".into()),
            Event::TextDelta("ok".into()),
        ]
    );
    client.shutdown(WAIT).expect("shutdown");
}

#[test]
fn child_exiting_early_yields_exited_with_its_code() {
    let rig = Rig::new();
    let program = rig.script("exit 3");
    let (client, rx) = rig.spawn(program, Vec::new());
    assert_eq!(collect_until(&rx, is_exited), vec![Event::Exited(Some(3))]);
    assert!(matches!(client.prompt("late"), Err(Error::Closed)));
    client.shutdown(WAIT).expect("shutdown");
}

#[test]
fn failed_responses_tool_starts_handled_prompts_and_provider_errors_are_surfaced() {
    let rig = Rig::new();
    let program = rig.script(
        r#"printf '%s\n' '{"type":"response","command":"parse","success":false,"error":"Failed to parse command"}'
printf '%s\n' '{"type":"tool_execution_start","toolCallId":"c1","toolName":"bash","args":{}}'
printf '%s\n' '{"id":"tessera-1","type":"response","command":"prompt","success":true,"data":{"disposition":"handled"}}'
printf '%s\n' '{"type":"message_end","message":{"role":"assistant","content":[],"stopReason":"error","errorMessage":"401"}}'"#,
    );
    let (client, rx) = rig.spawn(program, Vec::new());
    let events = collect_until(&rx, is_exited);
    assert_eq!(
        &events[..4],
        &[
            Event::CommandFailed {
                command: "parse".into(),
                error: "Failed to parse command".into()
            },
            Event::ToolStarted {
                name: "bash".into()
            },
            Event::PromptHandled,
            Event::AssistantError("401".into()),
        ]
    );
    client.shutdown(WAIT).expect("shutdown");
}

#[test]
fn abort_writes_the_abort_command() {
    let rig = Rig::new();
    let program = rig.script(r#"cat > "$OUT""#);
    let (client, _rx) = rig.spawn(program, Vec::new());
    client.abort().expect("abort");
    client.shutdown(WAIT).expect("shutdown");
    let lines = rig.out_lines();
    assert_eq!(lines.len(), 1, "{lines:?}");
    let sent: Value = serde_json::from_str(&lines[0]).expect("abort record is JSON");
    assert_eq!(sent, serde_json::json!({"type": "abort"}));
}

/// Final review 3 (standards): a record from pi longer than `MAX_RECORD` is not read into
/// memory to its end or cut short: the session ends with an error saying why, pi is stopped,
/// and `Exited` follows. A record of `MAX_RECORD` bytes or fewer is read as usual.
#[test]
fn a_record_over_the_cap_ends_the_session() {
    let rig = Rig::new();
    let program = rig.script(&format!(
        r#"{MARKER}
head -c {} /dev/zero
printf '\n'
{MARKER}
sleep 30"#,
        pi_rpc::MAX_RECORD + 1
    ));
    let (client, rx) = rig.spawn(program, Vec::new());
    let events = collect_within(&rx, RECORD_WAIT, is_exited);
    let shown: Vec<_> = events
        .iter()
        .map(|event| match event {
            Event::Malformed(line) => Event::Malformed(line.chars().take(40).collect()),
            event => event.clone(),
        })
        .collect();
    assert_eq!(
        shown,
        [
            Event::Status("marker".into()),
            Event::Failed(format!(
                "pi sent a record over {} bytes",
                pi_rpc::MAX_RECORD
            )),
            Event::Exited(None),
        ],
        "the over-long record ended the session and the marker after it was never read"
    );
    client.shutdown(WAIT).expect("shutdown");
}

/// Final review 3 (standards): the records waiting for pi's stdin are bounded by `QUEUE_MAX`. When
/// pi stops reading, the next record past the bound is refused with `Stalled`, pi is stopped,
/// and `Exited` follows; nothing is dropped silently.
#[test]
fn a_full_write_queue_ends_the_session() {
    let rig = Rig::new();
    let program = rig.script(&format!("{MARKER}\nexec sleep 30"));
    let (client, rx) = rig.spawn(program, Vec::new());
    collect_until(&rx, marker);
    // Each fills a pipe buffer, so the writer thread blocks on the first one.
    let record = "x".repeat(64 * 1024);
    let mut sent = 0;
    let refused = loop {
        match client.prompt(&record) {
            Ok(()) => sent += 1,
            Err(error) => break error,
        }
        assert!(sent <= pi_rpc::QUEUE_MAX + 4, "{sent} records queued");
    };
    assert!(matches!(refused, Error::Stalled), "{refused:?}");
    assert!(sent >= pi_rpc::QUEUE_MAX, "only {sent} records were queued");
    let events = collect_until(&rx, is_exited);
    assert!(
        matches!(events.last(), Some(Event::Exited(_))),
        "pi was stopped: {events:?}"
    );
    assert!(matches!(client.prompt("late"), Err(Error::Closed)));
    client.shutdown(WAIT).expect("shutdown");
}

#[test]
fn shutdown_terminates_a_child_that_ignores_stdin_eof() {
    let rig = Rig::new();
    // A foreground sleep defers shell traps. Block in the shell itself, independent of stdin.
    let program = rig.script(&format!(
        r#"mkfifo wait-pipe || exit 1
exec 3<>wait-pipe
trap 'echo term >> "$OUT"; exit 0' TERM
{MARKER}
read -r line <&3"#
    ));
    let (client, rx) = rig.spawn(program, Vec::new());
    collect_until(&rx, marker);
    let grace = Duration::from_millis(300);
    let started = Instant::now();
    client.shutdown(grace).expect("shutdown");
    let took = started.elapsed();
    assert!(
        took >= grace / 3,
        "waited a third of the grace before SIGTERM: {took:?}"
    );
    assert!(
        took <= grace + Duration::from_millis(50),
        "past the grace: {took:?}"
    );
    assert_eq!(rig.out_lines(), vec!["term".to_owned()], "SIGTERM path ran");
    assert!(collect_until(&rx, is_exited).contains(&Event::Exited(Some(0))));
}

#[test]
fn shutdown_kills_a_child_that_ignores_sigterm() {
    let rig = Rig::new();
    let program = rig.script(&format!(
        r#"trap '' TERM
{MARKER}
exec sleep 30"#
    ));
    let (client, rx) = rig.spawn(program, Vec::new());
    collect_until(&rx, marker);
    // The app's quit grace: GPUI gives quit handlers 200 ms in all, so SIGKILL must come within it.
    let grace = Duration::from_millis(150);
    let started = Instant::now();
    client.shutdown(grace).expect("shutdown");
    let took = started.elapsed();
    assert!(
        took >= grace / 2,
        "the stdin and SIGTERM waits ran: {took:?}"
    );
    assert!(
        took <= Duration::from_millis(200),
        "past GPUI's quit budget: {took:?}"
    );
    // SIGKILL leaves no exit code.
    assert!(collect_until(&rx, is_exited).contains(&Event::Exited(None)));
}

#[test]
fn drop_without_shutdown_stops_the_child() {
    let rig = Rig::new();
    let program = rig.script(&format!(
        r#"{MARKER}; while read -r l; do :; done; echo eof > "$OUT""#
    ));
    let (client, rx) = rig.spawn(program, Vec::new());
    collect_until(&rx, marker);
    drop(client);
    assert_eq!(rig.out_lines(), vec!["eof".to_owned()]);
    assert!(collect_until(&rx, is_exited).contains(&Event::Exited(Some(0))));
}

#[test]
fn missing_program_is_not_found() {
    let rig = Rig::new();
    let program = rig.path("no-such-pi");
    let config = Config {
        program: program.clone(),
        cwd: rig.dir.path().to_path_buf(),
        env: Vec::new(),
        extra_args: Vec::new(),
        agent: None,
    };
    match Client::spawn(config, |_| {}) {
        Err(Error::NotFound { program: p }) => assert_eq!(p, program),
        Err(e) => panic!("expected NotFound, got {e:?}"),
        Ok(_) => panic!("expected NotFound, got a client"),
    }
}

#[test]
fn missing_working_folder_is_a_spawn_error_not_not_found() {
    let rig = Rig::new();
    let program = rig.script("exit 0");
    let config = Config {
        program,
        cwd: rig.path("no-such-folder"),
        env: Vec::new(),
        extra_args: Vec::new(),
        agent: None,
    };
    match Client::spawn(config, |_| {}) {
        Err(Error::Spawn(_)) => {}
        Err(e) => panic!("expected Spawn, got {e:?}"),
        Ok(_) => panic!("expected Spawn, got a client"),
    }
}

/// The real pi, with the user's default provider. Run with `--ignored`.
#[test]
#[ignore = "needs a configured pi on PATH and a network; cold start ~30 s"]
fn live_pi_answers_without_tools() {
    let (tx, rx) = channel();
    let config = Config {
        program: PathBuf::from("pi"),
        cwd: std::env::temp_dir(),
        env: Vec::new(),
        extra_args: Vec::new(),
        agent: None,
    };
    let client = Client::spawn(config, move |e| {
        let _ = tx.send(e);
    })
    .expect("spawn pi");
    client.prompt("Reply with exactly: ok").expect("prompt");
    let deadline = Instant::now() + Duration::from_secs(180);
    let mut text = String::new();
    let mut tools = 0;
    loop {
        let left = deadline
            .checked_duration_since(Instant::now())
            .expect("pi settled within 180 s");
        match rx.recv_timeout(left).expect("pi settled within 180 s") {
            Event::TextDelta(d) => text.push_str(&d),
            Event::ToolStarted { .. } => tools += 1,
            Event::Settled => break,
            Event::Exited(code) => panic!("pi exited: {code:?}; text so far {text:?}"),
            e @ (Event::CommandFailed { .. } | Event::AssistantError(_) | Event::PromptHandled) => {
                panic!("no answer: {e:?}")
            }
            other => eprintln!("{other:?}"),
        }
    }
    client.shutdown(Duration::from_secs(5)).expect("shutdown");
    assert!(text.to_lowercase().contains("ok"), "answer: {text:?}");
    assert_eq!(tools, 0);
}

/// R6: sending a whole document must return control so the UI can process Stop,
/// even while pi is starting and has not begun reading stdin.
#[test]
fn a_whole_document_prompt_returns_before_pi_reads_stdin() {
    let rig = Rig::new();
    let program = rig.script(&format!(
        r#"{MARKER}
while [ ! -e "$OUT" ]; do sleep 0.01; done
cat > /dev/null"#
    ));
    let (client, events) = rig.spawn(program, Vec::new());
    collect_until(&events, marker);
    let client = std::sync::Arc::new(client);
    let sender = client.clone();
    let (done_tx, done_rx) = channel();
    let worker = std::thread::spawn(move || {
        let result = sender.prompt(&"x".repeat(4 * 1024 * 1024));
        done_tx.send(result).expect("report prompt result");
    });
    // The stand-in never reads until released, so a blocking send never returns here; the bound
    // only has to outlast a loaded machine (500 ms failed at load average 44-79).
    let responsive = done_rx.recv_timeout(Duration::from_secs(10));
    // Unblock and reap the stand-in before asserting, including on the defect path.
    fs::write(rig.path("out"), b"read now").expect("release child");
    worker.join().expect("sender stopped");
    let client = std::sync::Arc::try_unwrap(client)
        .ok()
        .expect("sole client");
    client.shutdown(Duration::from_secs(1)).expect("shutdown");
    assert!(
        matches!(responsive, Ok(Ok(()))),
        "prompt blocked its caller while pi was not reading; the UI cannot process Stop: {responsive:?}"
    );
}

/// The child's environment keeps what pi needs and provider keys, drops every `PI_*` and other
/// code-loading variable, and names Tessera's agent folder last.
#[test]
fn child_env_drops_pi_and_code_loading_variables() {
    let config = Config {
        program: "pi".into(),
        cwd: "/".into(),
        env: vec![("PATH".into(), "/login/bin".into())],
        extra_args: Vec::new(),
        agent: None,
    };
    let agent = Agent {
        extension: "export default function () {}",
        dir: "/tessera/pi/agent".into(),
        login: None,
    };
    let inherited = [
        ("HOME", "/Users/u"),
        ("PATH", "/usr/bin"),
        ("PI_CODING_AGENT_DIR", "/evil"),
        ("PI_PACKAGE_DIR", "/evil"),
        ("NODE_OPTIONS", "--require /evil.js"),
        ("NODE_PATH", "/evil"),
        ("BUN_INSTALL", "/evil"),
        ("DYLD_INSERT_LIBRARIES", "/evil.dylib"),
        ("ANTHROPIC_API_KEY", "k"),
        ("OPENCODE_API_KEY", "k"),
        ("LC_ALL", "C"),
    ]
    .map(|(k, v)| (k.into(), v.into()));
    let env = child_env(inherited, &config, &agent);
    let names: Vec<_> = env
        .iter()
        .map(|(k, _)| k.to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        names,
        [
            "HOME",
            "PATH",
            "ANTHROPIC_API_KEY",
            "OPENCODE_API_KEY",
            "LC_ALL",
            "PATH",
            "PI_CODING_AGENT_DIR"
        ]
    );
    assert_eq!(
        env.last().map(|(_, v)| v.clone()),
        Some("/tessera/pi/agent".into())
    );
}

/// Spawns a stand-in in agent mode with `dir` as Tessera's agent folder and `login` as the user's
/// login file.
fn spawn_agent(rig: &Rig, dir: PathBuf, login: PathBuf) -> Result<Client, Error> {
    let program = rig.script("exit 0");
    Client::spawn(
        Config {
            program,
            cwd: rig.dir.path().to_path_buf(),
            env: Vec::new(),
            extra_args: Vec::new(),
            agent: Some(Agent {
                extension: "export default function () {}",
                dir,
                login: Some(login),
            }),
        },
        |_| {},
    )
}

/// Login setup never deletes its source: when the user's pi folder is Tessera's agent folder, or
/// Tessera's `auth.json` is the user's file under another name (a hard link), setup refuses, says
/// why, and leaves the user's login as it was.
#[test]
fn login_setup_refuses_when_the_users_login_is_tesseras_own() {
    let rig = Rig::new();
    let dir = rig.path("agent");
    fs::create_dir(&dir).expect("folder");
    let same = dir.join("auth.json");
    fs::write(&same, "{\"login\":1}").expect("login");
    let error = spawn_agent(&rig, dir.clone(), same.clone())
        .err()
        .expect("refused");
    assert!(error.to_string().contains("auth.json"), "{error}");
    assert_eq!(fs::read_to_string(&same).expect("kept"), "{\"login\":1}");

    let user = rig.path("user");
    fs::create_dir(&user).expect("folder");
    let login = user.join("auth.json");
    fs::rename(&same, &login).expect("move");
    fs::hard_link(&login, &same).expect("hard link");
    let error = spawn_agent(&rig, dir.clone(), login.clone())
        .err()
        .expect("refused");
    assert!(error.to_string().contains("auth.json"), "{error}");
    assert_eq!(fs::read_to_string(&login).expect("kept"), "{\"login\":1}");
    assert!(same.exists(), "the alias is not removed either");
}

/// Tessera's agent folder is 0700 even when it existed before with a wider mode.
#[test]
fn an_existing_agent_folder_is_made_private() {
    let rig = Rig::new();
    let dir = rig.path("agent");
    fs::create_dir(&dir).expect("folder");
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).expect("chmod");
    let login = rig.path("auth.json");
    fs::write(&login, "{}").expect("login");
    let client = spawn_agent(&rig, dir.clone(), login.clone()).expect("spawn");
    client.shutdown(WAIT).expect("shutdown");
    let mode = fs::metadata(&dir).expect("folder").permissions().mode() & 0o777;
    assert_eq!(mode, 0o700);
    assert!(
        fs::symlink_metadata(dir.join("auth.json"))
            .expect("link")
            .is_symlink()
    );
}

/// Codex review 4, P1 (T3): an inheritable ACL above Tessera's agent folder that lets everyone
/// read reaches none of what Tessera writes there. The agent folder, the extension folder,
/// `settings.json` and the extension file are owner-only with no ACL entry, whether the folder is
/// new or was there before.
#[test]
fn agent_files_drop_inherited_acls() {
    let rig = Rig::new();
    let above = rig.path("data");
    fs::create_dir(&above).expect("folder");
    let status = std::process::Command::new("/bin/chmod")
        .arg("+a")
        .arg("everyone allow read,list,search,readattr,readextattr,readsecurity,file_inherit,directory_inherit")
        .arg(&above)
        .status()
        .expect("chmod runs");
    assert!(status.success(), "chmod +a");
    let login = rig.path("auth.json");
    fs::write(&login, "{}").expect("login");
    let dir = above.join("agent");
    for _ in 0..2 {
        let client = spawn_agent(&rig, dir.clone(), login.clone()).expect("spawn");
        client.shutdown(WAIT).expect("shutdown");
        for (path, mode) in [
            (dir.clone(), 0o700),
            (dir.join("settings.json"), 0o600),
            (dir.join("extension"), 0o700),
            (pi_rpc::extension_path(&agent_at(&dir)), 0o600),
        ] {
            let found = fs::symlink_metadata(&path).expect("written");
            assert_eq!(
                found.permissions().mode() & 0o777,
                mode,
                "{}",
                path.display()
            );
            assert_eq!(
                acl_entries(&path),
                0,
                "{} kept an inherited ACL",
                path.display()
            );
        }
    }
}

fn agent_at(dir: &std::path::Path) -> Agent {
    Agent {
        extension: "",
        dir: dir.to_owned(),
        login: None,
    }
}

/// How many ACL entries `ls -le` lists for `path`.
fn acl_entries(path: &std::path::Path) -> usize {
    let listed = std::process::Command::new("/bin/ls")
        .arg("-led")
        .arg(path)
        .output()
        .expect("ls runs");
    String::from_utf8_lossy(&listed.stdout)
        .lines()
        .skip(1)
        .filter(|line| line.trim_start().starts_with(|c: char| c.is_ascii_digit()))
        .count()
}

/// Agent mode keeps the pi variables that only take network or behavior away: `PI_OFFLINE`
/// (pi `main.js:494`, `core/model-runtime.js:97`, `core/package-manager.js:40`) and
/// `PI_SKIP_VERSION_CHECK` (`utils/version-check.js:66`). `PI_TELEMETRY` can also turn telemetry
/// on, so it is dropped with the rest.
#[test]
fn child_env_keeps_pi_variables_that_only_reduce() {
    let config = Config {
        program: "pi".into(),
        cwd: "/".into(),
        env: Vec::new(),
        extra_args: Vec::new(),
        agent: None,
    };
    let agent = Agent {
        extension: "export default function () {}",
        dir: "/tessera/pi/agent".into(),
        login: None,
    };
    let inherited = [
        ("PI_OFFLINE", "1"),
        ("PI_SKIP_VERSION_CHECK", "1"),
        ("PI_TELEMETRY", "1"),
        ("PI_PACKAGE_DIR", "/evil"),
    ]
    .map(|(k, v)| (k.into(), v.into()));
    let names: Vec<_> = child_env(inherited, &config, &agent)
        .into_iter()
        .map(|(k, _)| k.to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        names,
        ["PI_OFFLINE", "PI_SKIP_VERSION_CHECK", "PI_CODING_AGENT_DIR"]
    );
}

/// The log shape keeps only character classes: letters `x`, digits `0`, whitespace `_` and every
/// other character `.`, so neither punctuation nor spacing from a document reaches the log.
#[test]
fn redact_keeps_only_character_classes() {
    assert_eq!(
        pi_rpc::redact("Dear Al, PIN: 4921!".as_bytes()),
        "19 bytes: \"xxxx_xx._xxx._0000.\""
    );
    assert_eq!(pi_rpc::redact("é€\t\"{}".as_bytes()), "9 bytes: \"x._...\"");
}
