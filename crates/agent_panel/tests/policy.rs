//! What gets past the user unasked: a tool call the policy allows (KTD6), and a login
//! variable that reaches an agent (KTD8). Only the public API is used.

use std::ffi::OsString;
use std::fs;
use std::path::PathBuf;

use agent_panel::policy::{Decision, Mode, ToolKind, judge};
use agent_panel::sandbox::{AgentHome, AgentId};
use serde_json::json;

/// A snapshot holding `a.md`, and that note as an ACP location.
fn snapshot() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let tmp = tempfile::tempdir().expect("fixture");
    let snap = fs::canonicalize(tmp.path()).expect("fixture").join("snap");
    fs::create_dir_all(&snap).expect("fixture");
    fs::write(snap.join("a.md"), "").expect("fixture");
    let note = snap.join("a.md");
    (tmp, snap, note)
}

/// A location in the snapshot does not stand in for the target the input leaves out.
#[test]
fn an_input_that_names_no_target_asks_whatever_its_locations() {
    let (_tmp, snap, note) = snapshot();
    let here = [note];
    for (mode, kind) in [
        (Mode::Perguntar, ToolKind::Read),
        (Mode::Editar, ToolKind::Edit),
        (Mode::Perguntar, ToolKind::Search),
    ] {
        assert_eq!(
            judge(mode, Some(kind), &snap, &here, Some(&json!({}))),
            Decision::AskUser,
            "{kind:?}"
        );
    }
    // Named, the same targets are allowed.
    for (mode, kind, input) in [
        (
            Mode::Perguntar,
            ToolKind::Read,
            json!({"file_path": "a.md"}),
        ),
        (
            Mode::Editar,
            ToolKind::Edit,
            json!({"file_path": "a.md", "content": "x"}),
        ),
        (
            Mode::Perguntar,
            ToolKind::Search,
            json!({"pattern": "x", "path": snap}),
        ),
        (
            Mode::Perguntar,
            ToolKind::Search,
            json!({"pattern": "x", "file_path": "a.md"}),
        ),
    ] {
        assert_eq!(
            judge(mode, Some(kind), &snap, &here, Some(&input)),
            Decision::Allow,
            "{kind:?} {input}"
        );
    }
}

/// A search with no `path` runs from the agent's working folder, which the run starts in the
/// snapshot: it is allowed with no location at all, and a location outside still asks.
#[test]
fn a_search_with_only_a_pattern_runs_from_the_snapshot() {
    let (_tmp, snap, note) = snapshot();
    let search = |locations: &[PathBuf]| {
        judge(
            Mode::Perguntar,
            Some(ToolKind::Search),
            &snap,
            locations,
            Some(&json!({"pattern": "x"})),
        )
    };
    assert_eq!(search(&[]), Decision::Allow);
    assert_eq!(search(&[note]), Decision::Allow);
    let outside = snap.parent().expect("fixture").join("segredo");
    assert_eq!(search(&[outside]), Decision::AskUser);
}

/// A target is a string: an array, empty or not, or a null does not name it.
#[test]
fn a_target_that_is_no_string_asks() {
    let (_tmp, snap, note) = snapshot();
    let here = [note];
    for input in [
        json!({"file_path": []}),
        json!({"file_path": ["a.md"]}),
        json!({"file_path": null}),
    ] {
        assert_eq!(
            judge(
                Mode::Perguntar,
                Some(ToolKind::Read),
                &snap,
                &here,
                Some(&input)
            ),
            Decision::AskUser,
            "{input}"
        );
    }
    assert_eq!(
        judge(
            Mode::Perguntar,
            Some(ToolKind::Search),
            &snap,
            &here,
            Some(&json!({"pattern": "x", "path": []}))
        ),
        Decision::AskUser
    );
}

/// A proxy URL reaches an agent only as a scheme, a host and a port: a path, a query or a
/// fragment can carry a token as well as credentials can.
#[test]
fn a_proxy_url_with_a_path_query_or_fragment_never_reaches_an_agent() {
    let tmp = tempfile::tempdir().expect("fixture");
    let home = AgentHome::new(tmp.path(), AgentId::Claude);
    let login = [
        ("HTTP_PROXY", "http://proxy:8080/?token=x"),
        ("HTTPS_PROXY", "http://proxy:8080/abc"),
        ("ALL_PROXY", "socks5h://proxy:1080/abc"),
        ("http_proxy", "http://proxy:8080?token=x"),
        ("https_proxy", "http://proxy:8080/#token"),
        ("all_proxy", "http://proxy:8080/?"),
        ("Http_Proxy", "http://proxy:8080"),
        ("Https_Proxy", "https://proxy:8443/"),
        ("All_Proxy", "socks5://proxy:1080"),
    ]
    .map(|(name, value)| (OsString::from(name), OsString::from(value)));
    let env = home.agent_env(login, &tmp.path().join("home"), &tmp.path().join("tmp"));
    let proxies: Vec<(&str, &str)> = env
        .iter()
        .map(|(name, value)| {
            (
                name.to_str().expect("utf-8"),
                value.to_str().expect("utf-8"),
            )
        })
        .filter(|(name, _)| name.to_ascii_uppercase().ends_with("_PROXY"))
        .collect();
    assert_eq!(
        proxies,
        [
            ("Http_Proxy", "http://proxy:8080"),
            ("Https_Proxy", "https://proxy:8443/"),
            ("All_Proxy", "socks5://proxy:1080"),
        ]
    );
}
