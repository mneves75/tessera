#[test]
fn command_errors_escape_terminal_controls() {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_tessera-cli"))
        .args(["results", "a\x1b[31m\u{9b}\x7f\nnext"])
        .output()
        .expect("run tessera-cli");
    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8(output.stderr).expect("UTF-8 diagnostics");
    assert_eq!(
        stderr.lines().next(),
        Some("tessera: unexpected results argument a\\u{1b}[31m\\u{9b}\\u{7f}\\nnext")
    );
}
