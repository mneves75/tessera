//! Live checks against real agent binaries; `#[ignore]`d, run by hand:
//!
//! ```sh
//! AGENTNOTES_CLAUDE_BIN=$(readlink -f "$(command -v claude)") \
//!   cargo test -p agent_panel --test live_canary -- --ignored --nocapture
//! ```
//!
//! `claude_starts_in_an_empty_private_home` needs no login: it shows the sandbox lets
//! Claude start on a fresh private home with `.claude.json` write-denied, and stop at
//! its own "not logged in" message.
#![cfg(target_os = "macos")]

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use agent_panel::sandbox::{AgentHome, AgentId, SandboxSpec, macos_profile};

fn bin(var: &str) -> PathBuf {
    let path = std::env::var_os(var).unwrap_or_else(|| panic!("set {var}"));
    fs::canonicalize(path).expect("canonical agent binary")
}

#[test]
#[ignore = "needs a Claude Code binary in AGENTNOTES_CLAUDE_BIN"]
fn claude_starts_in_an_empty_private_home() {
    let claude = bin("AGENTNOTES_CLAUDE_BIN");
    let tmp = tempfile::Builder::new()
        .prefix("agent_panel-live-")
        .tempdir_in(std::env::temp_dir())
        .expect("tempdir");
    let root = fs::canonicalize(tmp.path()).expect("canonical");
    let user_home = fs::canonicalize(std::env::var_os("HOME").expect("HOME")).expect("home");
    let agent_home = AgentHome::new(&root.join("agents"), AgentId::Claude);
    fs::create_dir_all(agent_home.config_dir()).expect("mkdir");
    fs::write(agent_home.config_dir().join(".claude.json"), "{}").expect("seed");
    let _lock = agent_home.prepare().expect("prepare");
    let spec = SandboxSpec {
        snapshot: root.join("run/snapshot"),
        snapshot_writable: false,
        run_tmp: root.join("run/tmp"),
        agent_dir: claude.parent().expect("install dir").to_path_buf(),
        node_dir: root.join("node"),
        agent: AgentId::Claude,
        config_dir: agent_home.config_dir(),
        extra_read: Vec::new(),
        home: user_home,
    };
    for dir in [&spec.snapshot, &spec.run_tmp, &spec.node_dir] {
        fs::create_dir_all(dir).expect("mkdir");
    }
    let profile = root.join("run.sb");
    fs::write(&profile, macos_profile(&spec).expect("profile")).expect("write");
    let out = Command::new("/usr/bin/sandbox-exec")
        .arg("-f")
        .arg(&profile)
        .arg(&claude)
        .args(["-p", "oi", "--output-format", "text"])
        .envs(agent_home.run_env(&spec.run_tmp))
        .current_dir(&spec.snapshot)
        .stdin(Stdio::null())
        .output()
        .expect("run claude");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    eprintln!("exit {:?}\n{text}", out.status.code());
    assert!(text.contains("Not logged in"), "stops at sign-in: {text}");
    assert!(!text.contains("EPERM"), "no refused read or write: {text}");
    assert_eq!(
        fs::read_to_string(agent_home.config_dir().join(".claude.json")).expect("read"),
        "{}",
        ".claude.json untouched"
    );
}
