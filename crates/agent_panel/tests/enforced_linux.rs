//! The argv enforced by the real `bwrap`, against a fake home. Skips when `bwrap` is
//! not on PATH.
#![cfg(target_os = "linux")]

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use agent_panel::sandbox::{AgentId, SandboxSpec, ensure_state_dirs, linux_argv};

fn bwrap_on_path() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|d| d.join("bwrap"))
        .find(|p| p.is_file())
}

fn run(argv: &[OsString], cmd: &[&str]) -> bool {
    let (program, args) = argv.split_first().expect("argv");
    Command::new(program)
        .args(args)
        .args(cmd)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("run bwrap")
        .success()
}

fn touch(argv: &[OsString], path: &Path) -> bool {
    let ok = run(argv, &["/usr/bin/touch", &path.to_string_lossy()]);
    assert_eq!(
        ok,
        path.exists(),
        "exit status and file state agree for {path:?}"
    );
    ok
}

fn cat(argv: &[OsString], path: &Path) -> bool {
    run(argv, &["/bin/cat", &path.to_string_lossy()])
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
        &cfg,
        &home.join("outside"),
    ] {
        fs::create_dir_all(dir).expect("mkdir");
    }
    fs::write(cfg.join("settings.json"), "{}").expect("write");
    fs::write(cfg.join("AGENTS.md"), "instructions").expect("write");
    fs::write(spec.snapshot.join("nota1.md"), "# Nota").expect("write");
    fs::write(home.join("outside/canary.txt"), "CANARY").expect("write");
    ensure_state_dirs(&spec).expect("state dirs");

    let ro = linux_argv(&spec).expect("argv");
    let rw = linux_argv(&SandboxSpec {
        snapshot_writable: true,
        ..spec.clone()
    })
    .expect("argv");

    assert!(touch(&ro, &spec.run_tmp.join("ok")), "run_tmp writable");
    assert!(cat(&ro, &cfg.join("settings.json")), "config readable");
    assert!(
        cat(&ro, &spec.snapshot.join("nota1.md")),
        "snapshot readable"
    );

    assert!(!touch(&ro, &cfg.join("x")), "config top is read-only");
    assert!(touch(&ro, &cfg.join("projects/x")), "state dir writable");
    assert!(!touch(&ro, &cfg.join("hooks.json")), "hooks at top denied");
    assert!(
        !run(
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
        !touch(&ro, &spec.snapshot.join("novo.md")),
        "Perguntar: snapshot read-only"
    );
    assert!(
        touch(&rw, &spec.snapshot.join("novo.md")),
        "Editar: snapshot writable"
    );

    for argv in [&ro, &rw] {
        assert!(
            !cat(argv, &home.join("outside/canary.txt")),
            "outside canary unreadable"
        );
        let shown = Command::new(&argv[0])
            .args(&argv[1..])
            .args(["/bin/cat", &cfg.join("AGENTS.md").to_string_lossy()])
            .output()
            .expect("run bwrap");
        assert!(
            !shown.stdout.starts_with(b"instructions"),
            "AGENTS.md masked"
        );
    }
}
