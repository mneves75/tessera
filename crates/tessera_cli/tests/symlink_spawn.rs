use std::os::unix::fs::{PermissionsExt as _, symlink};
use std::path::PathBuf;
use std::process::Command;

#[test]
fn symlinked_cli_resolves_target_dir_and_refuses_startup_loop() {
    let dir = tempfile::tempdir().expect("tempdir");
    let app_dir = dir.path().join("app");
    let bin_dir = dir.path().join("bin");
    let sock_dir = dir.path().join("sock");
    std::fs::create_dir_all(&app_dir).expect("app_dir");
    std::fs::create_dir_all(&bin_dir).expect("bin_dir");
    std::fs::create_dir_all(&sock_dir).expect("sock_dir");
    std::fs::set_permissions(&sock_dir, std::fs::Permissions::from_mode(0o700)).expect("chmod");

    let real_cli = app_dir.join("tessera-cli");
    std::fs::copy(env!("CARGO_BIN_EXE_tessera-cli"), &real_cli).expect("copy cli");

    let sock_path = sock_dir.join("tessera-cli.sock");
    let fake_app = app_dir.join("tessera");
    let script = format!(
        "#!/usr/bin/env python3\nimport os, socket\ns = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)\ns.bind({:?})\ns.listen(1)\nc, _ = s.accept()\nc.recv(4096)\nc.sendall(b'{{\"error\":null,\"documents\":[],\"text\":null}}\\n')\nc.close()\ns.close()\n",
        sock_path.to_string_lossy()
    );
    std::fs::write(&fake_app, script).expect("write fake app");
    std::fs::set_permissions(&fake_app, std::fs::Permissions::from_mode(0o755)).expect("chmod");

    // Symlink outside any .app bundle, mirroring ~/.local/bin/tessera -> .../tessera-cli.
    let link_cli = bin_dir.join("tessera");
    symlink(&real_cli, &link_cli).expect("symlink");

    // 1. Invoked through the symlink with no app running: must canonicalize `me` and spawn
    //    `app_dir/tessera` rather than looping on `bin_dir/tessera`.
    let out = Command::new(&link_cli)
        .arg("list")
        .env("TESSERA_CLI_SOCKET", &sock_path)
        .env_remove("TESSERA_APP")
        .output()
        .expect("run symlinked cli");
    assert!(
        out.status.success(),
        "symlinked cli failed: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );

    // 2. Invoked with STARTUP_ARG when no socket exists: must refuse immediately without spawning.
    let missing_sock = sock_dir.join("missing.sock");
    let loop_out = Command::new(&link_cli)
        .arg("--tessera-cli-startup=loop-check")
        .env("TESSERA_CLI_SOCKET", &missing_sock)
        .env_remove("TESSERA_APP")
        .output()
        .expect("run with startup arg");
    assert!(!loop_out.status.success());
    assert!(
        String::from_utf8_lossy(&loop_out.stderr).contains("startup invocation"),
        "expected startup refusal, got: {}",
        String::from_utf8_lossy(&loop_out.stderr)
    );
}

#[test]
fn non_utf8_argument_returns_usage_error_without_panicking() {
    use std::os::unix::ffi::OsStringExt as _;
    let bad = std::ffi::OsString::from_vec(vec![0xff, 0xfe]);
    let out = Command::new(env!("CARGO_BIN_EXE_tessera-cli"))
        .arg(&bad)
        .output()
        .expect("run cli");
    assert_eq!(out.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("non-UTF-8 argument"),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn checked_start_command_refuses_recursive_fallback() {
    let dir = tempfile::tempdir().expect("tempdir");
    let real_cli = dir.path().join("tessera-cli");
    std::fs::write(&real_cli, b"").expect("write");
    let tessera_link = dir.path().join("tessera");
    symlink(&real_cli, &tessera_link).expect("symlink");
    let err =
        tessera_cli::checked_start_command(tessera_cli::Launch::default(), &tessera_link, None)
            .expect_err("must refuse recursive fallback");
    assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
    let _: PathBuf = real_cli;
}
