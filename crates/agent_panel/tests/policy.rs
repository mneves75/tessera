//! What gets past the user unasked: no tool call (KTD6), and only the login variables kept
//! for an agent (KTD8). Only the public API is used.

use std::ffi::OsString;

use agent_panel::policy::{Decision, Mode, ToolKind, decide};
use agent_panel::sandbox::{AgentHome, AgentId};

/// No read, search or edit runs unasked, whatever it names: what the policy could check is
/// not bound to the file the tool opens when it runs.
#[test]
fn a_read_search_or_edit_always_asks() {
    for (mode, kind) in [
        (Mode::Perguntar, ToolKind::Read),
        (Mode::Editar, ToolKind::Read),
        (Mode::Perguntar, ToolKind::Search),
        (Mode::Editar, ToolKind::Search),
        (Mode::Editar, ToolKind::Edit),
    ] {
        assert_eq!(
            decide(mode, Some(kind)),
            Decision::AskUser,
            "{mode:?} {kind:?}"
        );
    }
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

/// A proxy URL is judged as written, not as parsed: a path the parser folds away to `/`
/// still carries its text, so it never reaches an agent.
#[test]
fn a_proxy_url_whose_path_folds_away_never_reaches_an_agent() {
    let tmp = tempfile::tempdir().expect("fixture");
    let home = AgentHome::new(tmp.path(), AgentId::Claude);
    let login = [
        ("HTTP_PROXY", "http://proxy:8080/tok/.."),
        ("HTTPS_PROXY", "http://proxy:8080/./"),
        ("ALL_PROXY", "http://proxy:8080/tok/%2e%2e"),
        ("http_proxy", "http://proxy:8080\\tok\\.."),
        ("https_proxy", "https://proxy:8443"),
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
    assert_eq!(proxies, [("https_proxy", "https://proxy:8443")]);
}
