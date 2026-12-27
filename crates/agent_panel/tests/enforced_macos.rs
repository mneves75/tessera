//! The profile enforced by the real `sandbox-exec`, against a fake home. Every refusal
//! runs the same command under an allow-all control profile first and requires it to
//! succeed there, so a refusal always comes from the profile.
#![cfg(target_os = "macos")]

use std::fs;
use std::io::Write as _;
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use agent_panel::sandbox::{
    AgentHome, AgentId, HomeLock, SandboxSpec, agents_root, macos_profile, wrap,
};

struct Home {
    _tmp: tempfile::TempDir,
    _lock: HomeLock,
    root: PathBuf,
    spec: SandboxSpec,
    control: PathBuf,
}

fn home(agent: AgentId) -> Home {
    let tmp = tempfile::Builder::new()
        .prefix("agent_panel-enforced-")
        .tempdir_in(std::env::temp_dir())
        .expect("tempdir");
    // sandbox-exec matches resolved paths (/var -> /private/var).
    let root = fs::canonicalize(tmp.path()).expect("canonical");
    let home = root.join("home");
    // The real agents root, with its space, under the fake home.
    let agent_home = AgentHome::new(&agents_root(&home, None, "agentnotes"), agent);
    let lock = agent_home.prepare().expect("prepare");
    let spec = SandboxSpec {
        snapshot: root.join("run/snapshot"),
        snapshot_writable: false,
        run_tmp: root.join("run/tmp"),
        agent_dir: root.join("agent"),
        node_dir: root.join("node"),
        agent,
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
    // The user's own config and files, which a run must never see.
    for (path, text) in [
        (".claude/settings.json", "{}"),
        (".claude/CLAUDE.md", "instructions"),
        ("outside/canary.txt", "CANARY"),
        ("Library/Keychains/login.keychain-db", "KEYCHAIN"),
    ] {
        let path = home.join(path);
        fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        fs::write(path, text).expect("write");
    }
    fs::write(spec.snapshot.join("nota1.md"), "# Nota").expect("write");
    let control = root.join("control.sb");
    fs::write(&control, "(version 1)\n(allow default)\n").expect("write control");
    Home {
        _tmp: tmp,
        _lock: lock,
        root,
        spec,
        control,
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

fn run(profile: &Path, cmd: &[&str]) -> Output {
    Command::new("/usr/bin/sandbox-exec")
        .arg("-f")
        .arg(profile)
        .args(cmd)
        .stdin(Stdio::null())
        .output()
        .expect("run sandbox-exec")
}

fn ok(profile: &Path, cmd: &[&str]) -> bool {
    run(profile, cmd).status.success()
}

fn s(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// `cmd` creates `made`: it must work under the control profile (then the result is
/// removed) and fail under `profile`, leaving nothing behind.
fn refused_create(h: &Home, profile: &Path, cmd: &[&str], made: &Path, why: &str) {
    assert!(ok(&h.control, cmd), "control: {why}");
    assert!(made.exists(), "control created {made:?}");
    if made.is_dir() {
        fs::remove_dir_all(made).expect("undo control");
    } else {
        fs::remove_file(made).expect("undo control");
    }
    assert!(!ok(profile, cmd), "{why}");
    assert!(
        fs::symlink_metadata(made).is_err(),
        "{why}: {made:?} left behind"
    );
}

fn refused_touch(h: &Home, profile: &Path, path: &Path, why: &str) {
    refused_create(h, profile, &["/usr/bin/touch", &s(path)], path, why);
}

fn refused_read(h: &Home, profile: &Path, path: &Path, why: &str) {
    let cmd = ["/bin/cat", &s(path)];
    assert!(ok(&h.control, &cmd), "control: {why}");
    assert!(!ok(profile, &cmd), "{why}");
}

fn allowed_touch(profile: &Path, path: &Path, why: &str) {
    assert!(ok(profile, &["/usr/bin/touch", &s(path)]), "{why}");
    assert!(path.exists(), "{why}");
}

#[test]
fn claude_profile_is_enforced_by_sandbox_exec() {
    let h = home(AgentId::Claude);
    let cfg = h.spec.config_dir.clone();
    let ro = profile(&h, false);

    allowed_touch(&ro, &h.spec.run_tmp.join("ok"), "run_tmp writable");
    allowed_touch(&ro, &cfg.join("projects/x"), "state dir writable");
    allowed_touch(
        &ro,
        &cfg.join(".credentials.json"),
        "credential file writable",
    );
    assert!(ok(
        &ro,
        &["/bin/cat", &s(&h.spec.snapshot.join("nota1.md"))]
    ));
    assert!(ok(&ro, &["/bin/sh", "-c", "echo hi"]), "shell runs");

    refused_touch(&h, &ro, &cfg.join("x"), "config top is read-only");
    refused_touch(&h, &ro, &cfg.join(".claude.json"), ".claude.json denied");
    for name in [
        "settings.json",
        "SETTINGS.json",
        "AGENTS.md",
        "CLAUDE.md",
        "hooks.json",
        "mcp.json",
        "MCP-servers.json",
    ] {
        refused_touch(&h, &ro, &cfg.join("projects").join(name), name);
    }
    let plugins = cfg.join("projects/plugins");
    refused_create(
        &h,
        &ro,
        &["/bin/mkdir", &s(&plugins)],
        &plugins,
        "plugins dir denied",
    );
    let locks = cfg.join("projects/mcp-oauth-locks");
    assert!(
        ok(&ro, &["/bin/mkdir", &s(&locks)]),
        "mcp-oauth-locks name stays writable"
    );

    refused_touch(
        &h,
        &ro,
        &h.spec.snapshot.join("novo.md"),
        "Perguntar: snapshot read-only",
    );
    let rw = profile(&h, true);
    allowed_touch(
        &rw,
        &h.spec.snapshot.join("novo.md"),
        "Editar: snapshot writable",
    );

    // A hard link to a file outside, made in a writable folder.
    let canary = h.spec.home.join("outside/canary.txt");
    let link = h.spec.snapshot.join("hl.md");
    refused_create(
        &h,
        &rw,
        &["/bin/ln", &s(&canary), &s(&link)],
        &link,
        "hard link refused",
    );
    assert_eq!(fs::metadata(&canary).expect("meta").nlink(), 1);
    // A hard link to a readable, write-denied file would let a run write it.
    let claude_json = cfg.join(".claude.json");
    fs::write(&claude_json, "{}").expect("write");
    let alias = cfg.join("projects/alias");
    let ln = ["/bin/ln", &s(&claude_json), &s(&alias)];
    refused_create(&h, &ro, &ln, &alias, "hard link to .claude.json refused");
    assert_eq!(fs::metadata(&claude_json).expect("meta").nlink(), 1);

    // Programs started through LaunchServices or launchd run outside the sandbox.
    let ctl = ["/bin/sh", "-c", "/bin/launchctl version"];
    assert!(ok(&h.control, &ctl), "control: launchctl runs");
    let out = run(&ro, &ctl);
    assert_eq!(out.status.code(), Some(126), "launchctl exec refused");
    let security = ["/bin/sh", "-c", "/usr/bin/security help"];
    assert!(ok(&h.control, &security), "control: security runs");
    let out = run(&ro, &security);
    assert_eq!(out.status.code(), Some(126), "security exec refused");
    let open = ["/bin/sh", "-c", "/usr/bin/open -h"];
    let denied =
        |out: &Output| String::from_utf8_lossy(&out.stderr).contains("Operation not permitted");
    assert!(!denied(&run(&h.control, &open)), "control: open runs");
    assert!(denied(&run(&ro, &open)), "open exec refused");

    // Nothing of the user's own home, the Keychain included.
    for p in [&ro, &rw] {
        refused_read(&h, p, &canary, "outside canary unreadable");
        refused_read(
            &h,
            p,
            &h.spec.home.join(".claude/settings.json"),
            "user settings unreadable",
        );
        refused_read(
            &h,
            p,
            &h.spec.home.join(".claude/CLAUDE.md"),
            "user instructions unreadable",
        );
        refused_touch(
            &h,
            p,
            &h.spec.home.join("outside/tocado.txt"),
            "outside not writable",
        );
    }
    let listing = ["/bin/ls", &s(&h.spec.home.join("outside"))];
    assert!(ok(&h.control, &listing));
    assert!(!ok(&ro, &listing), "outside folder not listable");
    let keychain = h.spec.home.join("Library/Keychains/login.keychain-db");
    assert!(ok(&h.control, &["/bin/cat", &s(&keychain)]));
    refused_read(&h, &ro, &keychain, "Claude never reads the Keychain");
    refused_touch(
        &h,
        &ro,
        &h.spec.home.join("Library/Keychains/new"),
        "Keychain read-only",
    );
}

/// The profile must not hand out an unscoped `user-preference-read`: `cfprefsd` resolves a
/// domain against the real home outside the sandbox, so `defaults` would read every plist.
#[test]
fn codex_profile_reads_no_user_preferences() {
    let h = home(AgentId::Codex);
    let profile = profile(&h, false);
    let argv = ["/usr/bin/defaults", "read", "-g", "AppleLanguages"];
    assert!(
        run(&h.control, &argv).status.success(),
        "the control profile could not read a global preference"
    );
    let refused = run(&profile, &argv);
    assert!(
        !refused.status.success(),
        "the sandboxed agent read the user's preferences: {refused:?}"
    );
}

#[test]
fn codex_profile_reads_no_keychain() {
    let h = home(AgentId::Codex);
    let ro = profile(&h, false);
    let cfg = &h.spec.config_dir;
    allowed_touch(&ro, &cfg.join("sessions/r.jsonl"), "sessions writable");
    allowed_touch(&ro, &cfg.join("state_5.sqlite"), "state glob writable");
    allowed_touch(&ro, &cfg.join("tmp/arg0"), "PATH alias folder writable");
    refused_touch(&h, &ro, &cfg.join("config.toml"), "config.toml denied");
    refused_touch(&h, &ro, &cfg.join("sessions/AGENTS.md"), "AGENTS.md denied");
    let keychain = h.spec.home.join("Library/Keychains/login.keychain-db");
    refused_read(&h, &ro, &keychain, "Codex never reads the Keychain");
}

#[test]
fn claude_profile_blocks_af_unix_connect_outside_sandbox() {
    let h = home(AgentId::Claude);
    // Bind a real AF_UNIX socket in a temp dir outside every sandbox-allowed path (and short for sun_path).
    let sock_dir = tempfile::Builder::new()
        .prefix("ap-sock-")
        .tempdir_in("/tmp")
        .expect("sock tempdir");
    let sock_real = fs::canonicalize(sock_dir.path()).expect("canonical sock dir");
    let sock_path = sock_real.join("host.sock");
    let listener = UnixListener::bind(&sock_path).expect("bind unix listener");

    let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();
    listener.set_nonblocking(true).expect("nonblocking");
    let server = std::thread::spawn(move || {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while std::time::Instant::now() < deadline {
            if stop_rx.try_recv().is_ok() {
                break;
            }
            if let Ok((mut stream, _)) = listener.accept() {
                let _ = stream.write_all(b"PONG\n");
                let _ = stream.flush();
            } else {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
    });

    let perl_script = "use Socket; socket(my $s, PF_UNIX, SOCK_STREAM, 0) or die $!; connect($s, sockaddr_un($ARGV[0])) or die $!; my $r = <$s>; print $r // '';";
    let sock_arg = s(&sock_path);

    // Control profile must succeed so the denial proves sandbox-exec enforcement.
    let ctl_out = run(&h.control, &["/usr/bin/perl", "-e", perl_script, &sock_arg]);
    assert!(
        ctl_out.status.success(),
        "control profile failed to connect to AF_UNIX socket: {ctl_out:?}"
    );
    assert_eq!(String::from_utf8_lossy(&ctl_out.stdout), "PONG\n");

    let (program, args) = wrap(
        &h.spec,
        &[],
        Path::new("/usr/bin/perl"),
        &["-e".into(), perl_script.into(), sock_arg.into()],
    )
    .expect("wrap");
    let sandboxed = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .expect("run wrapped");

    let _ = stop_tx.send(());
    let _ = server.join();

    assert!(
        !sandboxed.status.success(),
        "sandboxed child connected to host AF_UNIX socket outside allowed paths! stdout={:?} stderr={:?}",
        String::from_utf8_lossy(&sandboxed.stdout),
        String::from_utf8_lossy(&sandboxed.stderr),
    );
    let stderr = String::from_utf8_lossy(&sandboxed.stderr);
    assert!(
        stderr.contains("Operation not permitted") || stderr.contains("Permission denied"),
        "expected EPERM/EACCES in stderr, got: {stderr:?}"
    );
}
