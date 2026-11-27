//! The profile enforced by the real `sandbox-exec`, against a fake home.
#![cfg(target_os = "macos")]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use agent_panel::sandbox::{AgentId, SandboxSpec, macos_profile};

struct Home {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    spec: SandboxSpec,
}

fn home() -> Home {
    let tmp = tempfile::Builder::new()
        .prefix("agent_panel-enforced-")
        .tempdir_in(std::env::temp_dir())
        .expect("tempdir");
    // sandbox-exec matches resolved paths (/var -> /private/var).
    let root = fs::canonicalize(tmp.path()).expect("canonical");
    let home = root.join("home");
    let cfg = home.join(".claude");
    let spec = SandboxSpec {
        snapshot: root.join("run/snapshot"),
        snapshot_writable: false,
        run_tmp: root.join("run/tmp"),
        agent_dir: root.join("agent"),
        node_dir: root.join("node"),
        agent: AgentId::Claude,
        config_dir: cfg.clone(),
        link_allow_roots: Vec::new(),
        extra_read: Vec::new(),
        home: home.clone(),
    };
    for dir in [
        &spec.snapshot,
        &spec.run_tmp,
        &spec.agent_dir,
        &spec.node_dir,
        &cfg.join("projects"),
        &home.join("outside"),
    ] {
        fs::create_dir_all(dir).expect("mkdir");
    }
    fs::write(cfg.join("settings.json"), "{}").expect("write");
    fs::write(cfg.join("AGENTS.md"), "instructions").expect("write");
    fs::write(spec.snapshot.join("nota1.md"), "# Nota").expect("write");
    fs::write(home.join("outside/canary.txt"), "CANARY").expect("write");
    Home {
        _tmp: tmp,
        root,
        spec,
    }
}

fn profile(h: &Home, writable: bool) -> PathBuf {
    let spec = SandboxSpec {
        snapshot_writable: writable,
        ..h.spec.clone()
    };
    let path = h.root.join(if writable {
        "editar.sb"
    } else {
        "perguntar.sb"
    });
    fs::write(&path, macos_profile(&spec).expect("profile")).expect("write profile");
    path
}

fn sandboxed(profile: &Path, cmd: &[&str]) -> bool {
    Command::new("/usr/bin/sandbox-exec")
        .arg("-f")
        .arg(profile)
        .args(cmd)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("run sandbox-exec")
        .success()
}

fn touch(profile: &Path, path: &Path) -> bool {
    let ok = sandboxed(profile, &["/usr/bin/touch", &path.to_string_lossy()]);
    assert_eq!(
        ok,
        path.exists(),
        "exit status and file state agree for {path:?}"
    );
    ok
}

fn cat(profile: &Path, path: &Path) -> bool {
    sandboxed(profile, &["/bin/cat", &path.to_string_lossy()])
}

#[test]
fn profile_is_enforced_by_sandbox_exec() {
    let h = home();
    let cfg = h.spec.config_dir.clone();
    let ro = profile(&h, false);

    // Controls: the profile runs and grants what it should.
    assert!(touch(&ro, &h.spec.run_tmp.join("ok")), "run_tmp writable");
    assert!(cat(&ro, &cfg.join("settings.json")), "config readable");
    assert!(
        cat(&ro, &h.spec.snapshot.join("nota1.md")),
        "snapshot readable"
    );
    assert!(sandboxed(&ro, &["/bin/sh", "-c", "echo hi"]), "shell runs");

    assert!(!touch(&ro, &cfg.join("x")), "config top is read-only");
    assert!(touch(&ro, &cfg.join("projects/x")), "state dir writable");
    assert!(
        !touch(&ro, &cfg.join("projects/settings.json")),
        "settings denied in state dir"
    );
    assert!(
        !touch(&ro, &cfg.join("projects/SETTINGS.json")),
        "case variant denied"
    );
    assert!(
        !touch(&ro, &cfg.join("projects/AGENTS.md")),
        "AGENTS.md denied in state dir"
    );
    assert!(
        !sandboxed(
            &ro,
            &[
                "/bin/mkdir",
                &cfg.join("projects/plugins").to_string_lossy()
            ]
        ),
        "plugins dir denied in state dir"
    );
    assert!(!cfg.join("projects/plugins").exists());
    assert!(!touch(&ro, &cfg.join("hooks.json")), "hooks at top denied");
    assert!(
        !touch(&ro, &cfg.join("projects/mcp.json")),
        "mcp*.json denied in state dir"
    );
    assert!(
        !touch(&ro, &cfg.join("projects/MCP-servers.json")),
        "mcp*.json case variant denied"
    );
    assert!(
        sandboxed(
            &ro,
            &[
                "/bin/mkdir",
                &cfg.join("projects/mcp-oauth-locks").to_string_lossy()
            ]
        ) && touch(&ro, &cfg.join("projects/mcp-oauth-locks/lock")),
        "mcp-oauth-locks state stays writable"
    );
    assert!(
        !sandboxed(
            &ro,
            &[
                "/bin/sh",
                "-c",
                &format!("echo pwn >> '{}'", cfg.join("settings.json").display())
            ]
        ),
        "settings.json not writable"
    );

    assert!(
        !touch(&ro, &h.spec.snapshot.join("novo.md")),
        "Perguntar: snapshot read-only"
    );
    let rw = profile(&h, true);
    assert!(
        touch(&rw, &h.spec.snapshot.join("novo.md")),
        "Editar: snapshot writable"
    );

    for p in [&ro, &rw] {
        assert!(
            !cat(p, &h.spec.home.join("outside/canary.txt")),
            "outside canary unreadable"
        );
        assert!(!cat(p, &cfg.join("AGENTS.md")), "AGENTS.md unreadable");
        assert!(
            !touch(p, &h.spec.home.join("outside/tocado.txt")),
            "outside not writable"
        );
    }
}
