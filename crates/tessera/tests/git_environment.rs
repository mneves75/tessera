//! Tessera's process, and the login-shell environment Zed captures by running it with
//! `--printenv`, carry `GIT_NO_LAZY_FETCH=1`, so a `git` Zed runs on an enclosing repository never
//! fetches a partial clone's missing objects from its remote (ADR 0011, 07-panels FAW-GIT-1).

#[test]
fn the_printed_environment_forbids_git_lazy_fetch() {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_tessera"))
        .arg("--printenv")
        .env_remove("GIT_NO_LAZY_FETCH")
        .output()
        .expect("tessera runs");
    assert!(output.status.success());
    let env: std::collections::HashMap<String, String> =
        serde_json::from_slice(&output.stdout).expect("a JSON environment");
    assert_eq!(env.get("GIT_NO_LAZY_FETCH").map(String::as_str), Some("1"));
}
