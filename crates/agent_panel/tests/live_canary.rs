//! Live checks against real agent binaries; `#[ignore]`d, run by hand:
//!
//! ```sh
//! AGENTNOTES_CLAUDE_BIN=$(readlink -f "$(command -v claude)") \
//! AGENTNOTES_CODEX_BIN=<the native binary under @openai/codex-*/vendor> \
//!   cargo test -p agent_panel --test live_canary -- --ignored --nocapture
//! ```
//!
//! The `*_starts_in_an_empty_private_home` tests need no login: each shows the
//! sandbox lets the agent start on a fresh private home, with its config files
//! write-denied, and stop at its own "not logged in" message.
#![cfg(target_os = "macos")]

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use agent_panel::sandbox::{AgentHome, AgentId, SandboxSpec, macos_profile};

fn bin(var: &str) -> PathBuf {
    let path = std::env::var_os(var).unwrap_or_else(|| panic!("set {var}"));
    fs::canonicalize(path).expect("canonical agent binary")
}

/// Runs `args` on the agent binary in `var`, sandboxed on a fresh private home, and
/// returns its exit code and output with the home's config folder.
fn run_in_empty_home(
    agent: AgentId,
    var: &str,
    seed: &[(&str, &str)],
    args: &[&str],
) -> (Option<i32>, String, PathBuf, tempfile::TempDir) {
    let bin = bin(var);
    let tmp = tempfile::Builder::new()
        .prefix("agent_panel-live-")
        .tempdir_in(std::env::temp_dir())
        .expect("tempdir");
    let root = fs::canonicalize(tmp.path()).expect("canonical");
    let user_home = fs::canonicalize(std::env::var_os("HOME").expect("HOME")).expect("home");
    let agent_home = AgentHome::new(&root.join("agents"), agent);
    fs::create_dir_all(agent_home.config_dir()).expect("mkdir");
    for (name, text) in seed {
        fs::write(agent_home.config_dir().join(name), text).expect("seed");
    }
    let lock = agent_home.prepare().expect("prepare");
    let spec = SandboxSpec {
        snapshot: root.join("run/snapshot"),
        snapshot_writable: false,
        run_tmp: root.join("run/tmp"),
        agent_dir: bin.parent().expect("install dir").to_path_buf(),
        node_dir: root.join("node"),
        agent,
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
        .arg(&bin)
        .args(args)
        .env_clear()
        .envs(agent_home.agent_env(
            [("PATH".into(), "/usr/bin:/bin".into())],
            &spec.home,
            &spec.run_tmp,
        ))
        .current_dir(&spec.snapshot)
        .stdin(Stdio::null())
        .output()
        .expect("run agent");
    drop(lock);
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    eprintln!("exit {:?}\n{text}", out.status.code());
    (out.status.code(), text, spec.config_dir, tmp)
}

#[test]
#[ignore = "needs a Claude Code binary in AGENTNOTES_CLAUDE_BIN"]
fn claude_starts_in_an_empty_private_home() {
    let (_, text, cfg, _tmp) = run_in_empty_home(
        AgentId::Claude,
        "AGENTNOTES_CLAUDE_BIN",
        &[(".claude.json", "{}")],
        &["-p", "oi", "--output-format", "text"],
    );
    assert!(text.contains("Not logged in"), "stops at sign-in: {text}");
    assert!(!text.contains("EPERM"), "no refused read or write: {text}");
    let claude_json = fs::read_to_string(cfg.join(".claude.json")).expect("read");
    assert_eq!(claude_json, "{}", ".claude.json untouched");
}

#[test]
#[ignore = "needs a native Codex binary in AGENTNOTES_CODEX_BIN"]
fn codex_starts_in_an_empty_private_home() {
    let (code, text, cfg, _tmp) = run_in_empty_home(
        AgentId::Codex,
        "AGENTNOTES_CODEX_BIN",
        &[],
        &["login", "status"],
    );
    assert_eq!(code, Some(1), "not signed in: {text}");
    assert!(text.contains("Not logged in"), "stops at sign-in: {text}");
    assert!(!text.contains("Operation not permitted"), "{text}");
    assert!(!cfg.join("config.toml").exists());
}
