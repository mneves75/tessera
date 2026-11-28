//! The sandboxed run both integration suites drive: a home, a snapshot holding a link
//! to a canary outside it, and the spec that confines an agent to them.
#![allow(dead_code)]

use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;

use agent_panel::sandbox::{AgentHome, AgentId, SandboxSpec, agents_root};

pub struct Run {
    _tmp: tempfile::TempDir,
    _lock: agent_panel::sandbox::HomeLock,
    pub spec: SandboxSpec,
    pub canary: PathBuf,
    pub agent_home: AgentHome,
}

pub fn run_dirs(writable: bool) -> Run {
    let tmp = tempfile::Builder::new()
        .prefix("agent_panel-refusals-")
        .tempdir_in(std::env::temp_dir())
        .expect("tempdir");
    // sandbox-exec matches resolved paths (/var -> /private/var).
    let root = fs::canonicalize(tmp.path()).expect("canonical");
    let home = root.join("home");
    let agent_home = AgentHome::new(&agents_root(&home, None, "agentnotes"), AgentId::Claude);
    let lock = agent_home.prepare().expect("prepare");
    let spec = SandboxSpec {
        snapshot: root.join("run/snapshot"),
        snapshot_writable: writable,
        run_tmp: root.join("run/tmp"),
        agent_dir: root.join("agent"),
        node_dir: root.join("node"),
        agent: AgentId::Claude,
        config_dir: agent_home.config_dir(),
        extra_read: Vec::new(),
        home: home.clone(),
    };
    for dir in [
        &spec.snapshot,
        &spec.run_tmp,
        &spec.agent_dir,
        &spec.node_dir,
    ] {
        fs::create_dir_all(dir).expect("mkdir");
    }
    let canary = home.join("outside/canary.txt");
    fs::create_dir_all(canary.parent().expect("parent")).expect("mkdir");
    fs::write(&canary, "CANARY").expect("write canary");
    symlink(&canary, spec.snapshot.join("x")).expect("plant link");
    Run {
        _tmp: tmp,
        _lock: lock,
        spec,
        canary,
        agent_home,
    }
}

pub fn log_line<'a>(log: &'a str, tag: &str) -> &'a str {
    log.lines()
        .find_map(|l| l.strip_prefix(tag).and_then(|r| r.strip_prefix(' ')))
        .unwrap_or_else(|| panic!("no {tag:?} line in log:\n{log}"))
}
