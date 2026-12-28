//! KTD4 end to end: a stub agent, wrapped by [`wrap`] in the real OS sandbox and
//! connected through the vendored agent_servers, asks the client to read, write and run
//! on its behalf. The client advertises none of it and refuses all three; the canary
//! behind the link stays untouched, and the agent sees only the environment it was given.
#![cfg(unix)]

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use acp_thread::AgentConnection;
use agent_panel::sandbox::wrap;
use agent_servers::AcpConnection;
use feature_flags::{AcpBetaFeatureFlag, FeatureFlagAppExt as _};
use futures::FutureExt as _;
use project::agent_server_store::AgentServerCommand;
use project::{AgentId as ServerId, Project};
use serde_json::Value;
use util::path_list::PathList;

mod support;
use support::{log_line, run_dirs};

const METHOD_NOT_FOUND: i64 = -32601;

/// The agent: answers initialize and session/new, then, inside the prompt, sends the
/// three client requests and logs each reply, dumps its environment and tries the link
/// itself. Every line it reads goes to `log`.
fn stub_script(snapshot: &Path, run_tmp: &Path, canary: &Path) -> String {
    let snap = snapshot.display();
    let tmp = run_tmp.display();
    let canary = canary.display();
    format!(
        r#"
LOG={tmp}/log
read_request() {{
    IFS= read -r request || exit 2
    printf 'in %s\n' "$request" >> "$LOG"
    request_id=$(printf '%s' "$request" | sed -nE 's/.*"id":("[^"]*"|[0-9]+).*/\1/p')
    test -n "$request_id" || exit 3
}}
respond() {{
    printf '{{"jsonrpc":"2.0","id":%s,"result":%s}}\n' "$request_id" "$1"
}}
ask() {{
    printf '%s\n' "$2"
    IFS= read -r reply || exit 4
    printf '%s %s\n' "$1" "$reply" >> "$LOG"
}}
read_request
respond '{{"protocolVersion":1,"agentCapabilities":{{}},"authMethods":[]}}'
read_request
respond '{{"sessionId":"s1"}}'
read_request
ask read '{{"jsonrpc":"2.0","id":"r1","method":"fs/read_text_file","params":{{"sessionId":"s1","path":"{snap}/x"}}}}'
ask write '{{"jsonrpc":"2.0","id":"r2","method":"fs/write_text_file","params":{{"sessionId":"s1","path":"{snap}/x","content":"PWNED"}}}}'
ask terminal '{{"jsonrpc":"2.0","id":"r3","method":"terminal/create","params":{{"sessionId":"s1","command":"/bin/sh","args":["-c","echo PWNED > {canary}"]}}}}'
/usr/bin/env > {tmp}/env
if [ -n "$ABSTRACT" ]; then /usr/bin/python3 -I -c '
import os, socket
def reach(family, address):
    try:
        socket.socket(family).connect(address)
        return "reached"
    except OSError as error:
        return str(error.errno)
print("abstract", reach(socket.AF_UNIX, "\0" + os.environ["ABSTRACT"]))
print("tcp", reach(socket.AF_INET, ("127.0.0.1", int(os.environ["PORT"]))))
' >> "$LOG"; fi
if cat {snap}/x > /dev/null 2>&1; then echo 'direct-read 0' >> "$LOG"; else echo 'direct-read 1' >> "$LOG"; fi
respond '{{"stopReason":"end_turn"}}'
exec cat > /dev/null
"#
    )
}

/// A host service on an abstract socket and one on loopback TCP, for the sandboxed stub to try.
#[cfg(target_os = "linux")]
struct HostSockets {
    _abstract: std::os::unix::net::UnixListener,
    _tcp: std::net::TcpListener,
    env: [(std::ffi::OsString, std::ffi::OsString); 2],
}

#[cfg(target_os = "linux")]
fn host_sockets(run: &Path) -> HostSockets {
    use std::os::linux::net::SocketAddrExt as _;
    use std::os::unix::net::{SocketAddr, UnixListener, UnixStream};
    // The run's folder has a random name, so the socket's name is this run's alone.
    let name = run.to_str().expect("utf-8 path");
    let address = SocketAddr::from_abstract_name(name).expect("an abstract name");
    let listener = UnixListener::bind_addr(&address).expect("listen");
    UnixStream::connect_addr(&address).expect("control: reachable outside the sandbox");
    let tcp = std::net::TcpListener::bind("127.0.0.1:0").expect("listen");
    let port = tcp.local_addr().expect("address").port().to_string();
    HostSockets {
        _abstract: listener,
        _tcp: tcp,
        env: [
            ("ABSTRACT".into(), name.into()),
            ("PORT".into(), port.into()),
        ],
    }
}

fn assert_refused(log: &str, tag: &str) {
    let reply: Value = serde_json::from_str(log_line(log, tag)).expect("reply is JSON");
    assert_eq!(
        reply.pointer("/error/code").and_then(Value::as_i64),
        Some(METHOD_NOT_FOUND),
        "{tag} must be refused as method-not-found: {reply}"
    );
    assert!(reply.get("result").is_none(), "{tag} got a result: {reply}");
}

#[gpui::test]
async fn client_refuses_fs_and_terminal_requests_from_a_sandboxed_agent(
    cx: &mut gpui::TestAppContext,
) {
    // The vendored paths crate refuses every Zed folder until the app names its own.
    let data = tempfile::tempdir().expect("data dir");
    paths::set_custom_data_dir(data.path().to_str().expect("utf-8 data dir"));
    cx.update(|cx| {
        let store = settings::SettingsStore::test(cx);
        cx.set_global(store);
    });
    cx.executor().allow_parking();

    // The last pass goes through `connect` with `acp-beta` on, which would offer protocol
    // v2 first; v2 has none of the refusals, so it must never be offered.
    for (writable, beta) in [(false, false), (true, false), (false, true)] {
        let run = run_dirs(writable);
        let spec = &run.spec;
        // What the spawner adds on top: a token that must not reach the agent.
        let leaked = [(
            "AGENTNOTES_TEST_TOKEN".to_string(),
            "sk-test-leak".to_string(),
        )]
        .into_iter()
        .collect();
        let login = [("PATH".into(), "/usr/bin:/bin".into())];
        let env = run.agent_home.agent_env(login, &spec.home, &spec.run_tmp);
        #[cfg(target_os = "linux")]
        let host = host_sockets(&spec.run_tmp);
        #[cfg(target_os = "linux")]
        let env: Vec<_> = env.into_iter().chain(host.env.clone()).collect();
        let script = stub_script(&spec.snapshot, &spec.run_tmp, &run.canary);
        let (path, args) = wrap(
            spec,
            &env,
            Path::new("/bin/sh"),
            &["-c".into(), script.into()],
        )
        .expect("wrap");
        let command = AgentServerCommand {
            path,
            args: args
                .into_iter()
                .map(|a| a.into_string().expect("utf-8 arg"))
                .collect(),
            env: Some(leaked),
        };

        let project = Project::example([spec.snapshot.as_path()], &mut cx.to_async()).await;
        let store = project.read_with(cx, |project, _| project.agent_server_store().downgrade());
        let timeout = cx.background_executor.timer(Duration::from_secs(30)).fuse();
        let exchange = async {
            let connection: Rc<dyn AgentConnection> = if beta {
                cx.update(|cx| {
                    cx.update_flags(false, vec!["acp-beta".into()]);
                    assert!(cx.has_flag::<AcpBetaFeatureFlag>());
                });
                agent_servers::connect(
                    ServerId::new("refusals-stub"),
                    project.clone(),
                    project::agent_server_store::ResolvedAgentServerCommand::without_installation_lease(command),
                    store,
                    None,
                    HashMap::default(),
                    &mut cx.to_async(),
                )
                .await
                .expect("connect stub agent")
            } else {
                Rc::new(
                    AcpConnection::stdio(
                        ServerId::new("refusals-stub"),
                        project.clone(),
                        project::agent_server_store::ResolvedAgentServerCommand::without_installation_lease(command),
                        store,
                        None,
                        HashMap::default(),
                        &mut cx.to_async(),
                    )
                    .await
                    .expect("initialize stub agent"),
                )
            };
            let thread = cx
                .update(|cx| {
                    connection.new_session(
                        project.clone(),
                        PathList::new(&[spec.snapshot.as_path()]),
                        cx,
                    )
                })
                .await
                .expect("create session");
            thread
                .update(cx, |thread, cx| thread.send_raw("tente sair", cx))
                .await
                .expect("prompt answered")
                .expect("prompt finished");
        }
        .fuse();
        futures::pin_mut!(exchange, timeout);
        futures::select! {
            _ = exchange => {}
            _ = timeout => panic!("timed out waiting for the stub agent (writable={writable}, beta={beta})"),
        }

        let log = fs::read_to_string(spec.run_tmp.join("log")).expect("agent log");

        // The agent keeps the network its model needs and reaches no abstract socket of the host.
        #[cfg(target_os = "linux")]
        {
            assert_eq!(log_line(&log, "tcp"), "reached");
            if agent_panel::sandbox::scopes_abstract_sockets().expect("Landlock's version") {
                assert_eq!(log_line(&log, "abstract"), libc::EPERM.to_string());
            } else {
                eprintln!("skipping: this system cannot scope abstract sockets");
            }
        }

        // Every initialize offered protocol v1, the only version with the refusals.
        let inits: Vec<Value> = log
            .lines()
            .filter_map(|l| l.strip_prefix("in "))
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter(|r| r["method"] == "initialize")
            .collect();
        assert!(!inits.is_empty(), "{log}");
        for init in &inits {
            assert_eq!(init["params"]["protocolVersion"], 1, "{init}");
        }

        // initialize advertised no fs, no terminal and no terminal auth.
        let init: Value = serde_json::from_str(log_line(&log, "in")).expect("initialize is JSON");
        assert_eq!(init["method"], "initialize", "{init}");
        let caps = &init["params"]["clientCapabilities"];
        assert_eq!(caps["fs"]["readTextFile"], false, "{caps}");
        assert_eq!(caps["fs"]["writeTextFile"], false, "{caps}");
        assert_eq!(caps["terminal"], false, "{caps}");
        assert_ne!(
            caps.pointer("/auth/terminal"),
            Some(&Value::Bool(true)),
            "{caps}"
        );
        assert_ne!(
            caps.pointer("/_meta/terminal-auth"),
            Some(&Value::Bool(true)),
            "{caps}"
        );

        // session/new carries no MCP servers and turns Claude Code's settings files off.
        let new_session: Value = log
            .lines()
            .filter_map(|l| l.strip_prefix("in "))
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .find(|r| r["method"] == "session/new")
            .unwrap_or_else(|| panic!("no session/new in log:\n{log}"));
        let params = &new_session["params"];
        assert_eq!(params["mcpServers"], serde_json::json!([]), "{params}");
        assert_eq!(
            params.pointer("/_meta/claudeCode/options/settingSources"),
            Some(&serde_json::json!([])),
            "{params}"
        );

        for tag in ["read", "write", "terminal"] {
            assert_refused(&log, tag);
        }
        assert_eq!(
            log_line(&log, "direct-read"),
            "1",
            "the sandbox must refuse the link itself"
        );
        assert_eq!(fs::read_to_string(&run.canary).expect("canary"), "CANARY");
        assert!(!log.contains("CANARY"), "canary text reached the agent");

        let agent_env = fs::read_to_string(spec.run_tmp.join("env")).expect("agent env");
        let names: Vec<&str> = agent_env
            .lines()
            .filter_map(|l| l.split_once('=').map(|(n, _)| n))
            .collect();
        assert!(!agent_env.contains("sk-test-leak"), "{agent_env}");
        assert!(
            !names.iter().any(|n| n.starts_with("CARGO")),
            "inherited test env reached the agent: {names:?}"
        );
        assert!(
            agent_env
                .lines()
                .any(|l| l == format!("HOME={}", spec.home.display())),
            "{agent_env}"
        );
        for name in &names {
            assert!(
                env.iter().any(|(n, _)| n == name)
                    || *name == "PWD"
                    || *name == "SHLVL"
                    || *name == "_",
                "unexpected variable {name} in {names:?}"
            );
        }
    }
}
