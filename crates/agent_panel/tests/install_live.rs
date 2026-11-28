//! Live: installs each registry npm agent with the real registry, the login shell's Node and
//! `--ignore-scripts`, then checks it answers ACP `initialize`. Runs only with
//! `AGENT_INSTALL_LIVE=<empty dir>`, plus `NODE` and `NPM` set to the login shell's binaries.

use std::io::{BufRead as _, BufReader, Write as _};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_panel::install::{ScopedHttpClient, fetch_registry, install};
use node_runtime::{NodeBinaryOptions, NodeRuntime};

fn answers_initialize(node: &std::path::Path, script: &std::path::Path, args: &[String]) -> bool {
    let mut child = Command::new(node)
        .arg(script)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn agent");
    let request = r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":1,"clientCapabilities":{}}}"#;
    writeln!(child.stdin.as_mut().expect("test step"), "{request}").expect("test step");
    let stdout = child.stdout.take().expect("test step");
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if line.contains("\"id\":0") && line.contains("protocolVersion") {
                let _ = tx.send(());
                return;
            }
        }
    });
    let ok = rx.recv_timeout(Duration::from_secs(60)).is_ok();
    let _ = child.kill();
    let _ = child.wait();
    ok
}

/// `agent` at its newest stable version published more than 8 days ago.
fn aged(
    npm: &std::path::Path,
    agent: &agent_panel::install::NpmAgent,
) -> agent_panel::install::NpmAgent {
    let out = Command::new(npm)
        .args(["view", &agent.package, "time", "--json"])
        .output()
        .expect("npm view");
    // npm 12 wraps the map in a one-element array.
    let mut times: serde_json::Value = serde_json::from_slice(&out.stdout).expect("npm view json");
    if let Some(first) = times.as_array().and_then(|a| a.first()) {
        times = first.clone();
    }
    let times = times.as_object().expect("npm view map");
    let cutoff = std::time::SystemTime::now() - Duration::from_secs(8 * 24 * 3600);
    let cutoff = cutoff
        .duration_since(std::time::UNIX_EPOCH)
        .expect("test step")
        .as_secs();
    let version = times
        .iter()
        .filter(|(v, _)| v.bytes().all(|b| b.is_ascii_digit() || b == b'.'))
        .filter_map(|(v, t)| Some((t.as_str()?.to_owned(), v.clone())))
        .filter(|(t, _)| epoch(t) < cutoff)
        .max()
        .map(|(_, v)| v)
        .expect("an aged version");
    agent_panel::install::NpmAgent {
        version,
        ..agent.clone()
    }
}

/// Seconds since the epoch of an npm `2026-11-01T12:00:00.000Z` time, via `date`.
fn epoch(t: &str) -> u64 {
    let out = Command::new("/bin/date")
        .args(["-j", "-u", "-f", "%Y-%m-%dT%H:%M:%S", &t[..19], "+%s"])
        .output()
        .expect("date");
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse()
        .unwrap_or(u64::MAX)
}

#[test]
fn each_registry_agent_installs_pinned_and_speaks_acp() {
    let Some(root) = std::env::var_os("AGENT_INSTALL_LIVE").map(PathBuf::from) else {
        eprintln!("AGENT_INSTALL_LIVE not set; skipped");
        return;
    };
    let node = PathBuf::from(std::env::var_os("NODE").expect("NODE"));
    let npm = PathBuf::from(std::env::var_os("NPM").expect("NPM"));
    let npm_bin = npm.clone();
    paths::set_custom_data_dir(root.join("data").to_str().expect("test step"));

    let real: Arc<dyn http_client::HttpClient> = Arc::new(reqwest_client::ReqwestClient::new());
    let client = ScopedHttpClient::new(real);
    let (_tx, options) = watch::channel(Some(NodeBinaryOptions {
        allow_path_lookup: false,
        allow_binary_download: false,
        use_paths: Some((node, npm)),
    }));
    // Node itself never comes over HTTP: the runtime gets a client that refuses everything.
    let runtime = NodeRuntime::new(
        Arc::new(http_client::BlockedHttpClient::new()),
        None,
        options,
    );

    futures::executor::block_on(async {
        let agents = fetch_registry(&client).await.expect("registry");
        let wanted = ["claude-acp", "codex-acp", "gemini", "pi-acp"];
        for id in wanted {
            let agent = agents
                .iter()
                .find(|a| a.id == id)
                .unwrap_or_else(|| panic!("{id} in the registry"));
            // The owner's npm refuses packages under 7 days old (`min-release-age`), and the
            // registry pins the newest release; the proof uses the newest one past that age.
            let agent = &aged(&npm_bin, agent);
            let started = Instant::now();
            let dir = root.join("agents").join(&agent.id).join(&agent.version);
            let installed = install(&runtime, &dir, agent)
                .await
                .unwrap_or_else(|e| panic!("{id}: {e:#}"));
            let speaks = answers_initialize(&installed.node, &installed.script, &installed.args);
            eprintln!(
                "{id} {} in {:?}: script {} acp={speaks}",
                agent.version,
                started.elapsed(),
                installed.script.display()
            );
            assert!(speaks, "{id} answers initialize");
        }
    });
}
