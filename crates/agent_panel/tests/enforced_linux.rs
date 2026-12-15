//! The argv enforced by the real `bwrap`, against a fake home. Skips when `bwrap` is
//! not on PATH. Every refusal runs the same command without bwrap first and requires
//! it to succeed there, so a refusal always comes from the sandbox.
#![cfg(target_os = "linux")]

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use agent_panel::sandbox::{AgentHome, AgentId, SandboxSpec, agent_reach, agents_root, linux_argv};

fn bwrap_on_path() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|d| d.join("bwrap"))
        .find(|p| p.is_file())
}

/// `None` runs the command without a sandbox: the control.
fn ok(argv: Option<&[OsString]>, cmd: &[&str]) -> bool {
    let mut c = match argv {
        Some(argv) => {
            let mut c = Command::new(&argv[0]);
            c.args(&argv[1..]).args(cmd);
            c
        }
        None => {
            let mut c = Command::new(cmd[0]);
            c.args(&cmd[1..]);
            c
        }
    };
    c.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("run")
        .success()
}

fn s(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn refused_touch(argv: &[OsString], path: &Path, why: &str) {
    let cmd = ["/usr/bin/touch", &s(path)];
    assert!(ok(None, &cmd), "control: {why}");
    fs::remove_file(path).expect("undo control");
    assert!(!ok(Some(argv), &cmd), "{why}");
    assert!(fs::symlink_metadata(path).is_err(), "{why}: left behind");
}

fn refused_read(argv: &[OsString], path: &Path, why: &str) {
    let cmd = ["/bin/cat", &s(path)];
    assert!(ok(None, &cmd), "control: {why}");
    assert!(!ok(Some(argv), &cmd), "{why}");
}

fn allowed_touch(argv: &[OsString], path: &Path, why: &str) {
    assert!(ok(Some(argv), &["/usr/bin/touch", &s(path)]), "{why}");
    assert!(path.exists(), "{why}");
}

#[test]
fn argv_is_enforced_by_bwrap() {
    if bwrap_on_path().is_none() {
        eprintln!("skipping: bwrap is not on PATH");
        return;
    }
    let tmp = tempfile::Builder::new()
        .prefix("agent_panel-enforced-")
        .tempdir_in(std::env::temp_dir())
        .expect("tempdir");
    let root = fs::canonicalize(tmp.path()).expect("canonical");
    let home = root.join("home");
    let agent_home = AgentHome::new(&agents_root(&home, None, "agentnotes"), AgentId::Claude);
    let _lock = agent_home.prepare().expect("prepare");
    let cfg = agent_home.config_dir();
    let spec = SandboxSpec {
        snapshot: root.join("run/snapshot"),
        snapshot_writable: false,
        run_tmp: root.join("run/tmp"),
        agent_dir: root.join("agent"),
        node_dir: root.join("node"),
        agent: AgentId::Claude,
        config_dir: cfg.clone(),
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
    for (path, text) in [
        (".claude/settings.json", "{}"),
        (".claude/CLAUDE.md", "instructions"),
        ("outside/canary.txt", "CANARY"),
    ] {
        let path = home.join(path);
        fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        fs::write(path, text).expect("write");
    }
    fs::write(cfg.join(".claude.json"), "{}").expect("write");
    fs::write(spec.snapshot.join("nota1.md"), "# Nota").expect("write");

    let ro = linux_argv(&spec).expect("argv");
    let rw = linux_argv(&SandboxSpec {
        snapshot_writable: true,
        ..spec.clone()
    })
    .expect("argv");

    allowed_touch(&ro, &spec.run_tmp.join("ok"), "run_tmp writable");
    allowed_touch(&ro, &cfg.join("projects/x"), "state dir writable");
    assert!(
        ok(Some(&ro), &["/bin/cat", &s(&cfg.join(".claude.json"))]),
        "config readable"
    );
    assert!(ok(
        Some(&ro),
        &["/bin/cat", &s(&spec.snapshot.join("nota1.md"))]
    ));

    refused_touch(&ro, &cfg.join("x"), "config top is read-only");
    refused_touch(&ro, &cfg.join("hooks.json"), "hooks at top denied");
    let append = [
        "/bin/sh",
        "-c",
        &format!("echo pwn >> '{}'", cfg.join(".claude.json").display()),
    ];
    assert!(!ok(Some(&ro), &append), ".claude.json not writable");
    assert_eq!(
        fs::read_to_string(cfg.join(".claude.json")).expect("read"),
        "{}"
    );

    refused_touch(
        &ro,
        &spec.snapshot.join("novo.md"),
        "Perguntar: snapshot read-only",
    );
    allowed_touch(
        &rw,
        &spec.snapshot.join("novo.md"),
        "Editar: snapshot writable",
    );

    for argv in [&ro, &rw] {
        refused_read(
            argv,
            &home.join("outside/canary.txt"),
            "outside canary unreadable",
        );
        refused_read(
            argv,
            &home.join(".claude/settings.json"),
            "user settings unreadable",
        );
        refused_read(
            argv,
            &home.join(".claude/CLAUDE.md"),
            "user instructions unreadable",
        );
        refused_touch(
            argv,
            &home.join("outside/tocado.txt"),
            "outside not writable",
        );
        if Path::new("/usr/local").is_dir() {
            assert!(
                !ok(Some(argv), &["/bin/ls", "/usr/local"]),
                "/usr/local must stay outside the Linux sandbox"
            );
        }
        let host_only = Path::new("/etc/hostname");
        if host_only.is_file() && ok(None, &["/bin/cat", "/etc/hostname"]) {
            refused_read(argv, host_only, "non-allowlisted /etc file unreadable");
        }
        if Path::new("/etc/hosts").is_file() {
            assert!(
                ok(Some(argv), &["/bin/cat", "/etc/hosts"]),
                "/etc/hosts remains readable"
            );
        }
    }
}

/// R9: an agent executable found in a folder that holds other files reaches only itself.
#[test]
fn an_agent_found_beside_other_files_cannot_read_them() {
    if bwrap_on_path().is_none() {
        eprintln!("skipping: bwrap is not on PATH");
        return;
    }
    let tmp = tempfile::Builder::new()
        .prefix("agent_panel-enforced-")
        .tempdir_in(std::env::temp_dir())
        .expect("tempdir");
    let root = fs::canonicalize(tmp.path()).expect("canonical");
    let home = root.join("home");
    let agent_home = AgentHome::new(&agents_root(&home, None, "agentnotes"), AgentId::Codex);
    let _lock = agent_home.prepare().expect("prepare");
    let bin = root.join("bin");
    fs::create_dir_all(&bin).expect("bin");
    fs::write(bin.join("codex-acp"), "agent").expect("agent");
    fs::write(bin.join("notes.txt"), "CANARY").expect("neighbour");
    let spec = SandboxSpec {
        snapshot: root.join("run/snapshot"),
        snapshot_writable: false,
        run_tmp: root.join("run/tmp"),
        agent_dir: agent_reach(&bin.join("codex-acp")).expect("reach"),
        node_dir: root.join("node"),
        agent: AgentId::Codex,
        config_dir: agent_home.config_dir(),
        extra_read: Vec::new(),
        home,
    };
    for dir in [&spec.snapshot, &spec.run_tmp, &spec.node_dir] {
        fs::create_dir_all(dir).expect("mkdir");
    }
    let argv = linux_argv(&spec).expect("argv");
    assert!(
        ok(Some(&argv), &["/bin/cat", &s(&bin.join("codex-acp"))]),
        "the agent itself is readable"
    );
    refused_read(&argv, &bin.join("notes.txt"), "a file beside the agent");
}
