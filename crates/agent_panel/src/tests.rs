use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use crate::policy::{
    Decision, Mode, OptionKind, PermOption, ToolKind, decide, inside, pick_option,
};
use crate::sandbox::{
    AGENT_CONFIGS, AgentHome, AgentId, DENY_WRITES, HomeLock, MAX_PACKAGE_JSON_BYTES, SandboxError,
    SandboxSpec, StatePath, agent_reach, agents_root, is_kept_env, linux_argv, macos_profile, wrap,
};

// ---- policy ----

/// Every call asks but a mode switch, and a change in Perguntar, which are refused: a read,
/// search or edit inside the snapshot included.
#[test]
fn decide_covers_every_kind_in_both_modes() {
    use Decision::{AskUser, Deny};
    // (kind, Perguntar, Editar)
    let rows: [(Option<ToolKind>, [Decision; 2]); 11] = [
        (Some(ToolKind::Read), [AskUser, AskUser]),
        (Some(ToolKind::Search), [AskUser, AskUser]),
        (Some(ToolKind::Think), [AskUser, AskUser]),
        (Some(ToolKind::Edit), [Deny, AskUser]),
        (Some(ToolKind::Delete), [Deny, AskUser]),
        (Some(ToolKind::Move), [Deny, AskUser]),
        (Some(ToolKind::Execute), [AskUser, AskUser]),
        (Some(ToolKind::Fetch), [AskUser, AskUser]),
        (Some(ToolKind::Other), [AskUser, AskUser]),
        (None, [AskUser, AskUser]),
        (Some(ToolKind::SwitchMode), [Deny, Deny]),
    ];
    for (kind, want) in rows {
        let got = [decide(Mode::Perguntar, kind), decide(Mode::Editar, kind)];
        assert_eq!(got, want, "{kind:?}");
    }
}

#[test]
fn a_dangling_link_or_an_unreadable_lookup_is_not_inside() {
    let tmp = tempfile::tempdir().expect("fixture");
    let snap = tmp.path().join("snap");
    fs::create_dir_all(&snap).expect("fixture");
    fs::write(snap.join("a.md"), "").expect("fixture");
    // Writing through it would create a file outside, in a folder that exists.
    symlink(tmp.path().join("ainda-nao.md"), snap.join("pendente")).expect("fixture");
    symlink(tmp.path().join("pasta/nada"), snap.join("pendente-fundo")).expect("fixture");
    assert!(!inside(&snap, &[snap.join("pendente")]), "dangling link");
    assert!(
        !inside(&snap, &[snap.join("pendente-fundo/x.md")]),
        "below a dangling link"
    );
    assert!(
        !inside(&snap, &[snap.join("a.md/x")]),
        "a lookup that fails for a reason other than absence"
    );
    assert!(
        inside(&snap, &[snap.join("nova/pasta/b.md")]),
        "new folders"
    );
}

#[test]
fn inside_means_every_named_path_resolves_into_the_snapshot() {
    let tmp = tempfile::tempdir().expect("fixture");
    let snap = tmp.path().join("snap");
    fs::create_dir_all(snap.join("notas")).expect("fixture");
    fs::write(snap.join("notas/a.md"), "").expect("fixture");
    fs::write(tmp.path().join("segredo"), "").expect("fixture");
    symlink(tmp.path().join("segredo"), snap.join("atalho")).expect("fixture");
    symlink(tmp.path(), snap.join("fora")).expect("fixture");
    let p = |s: &str| PathBuf::from(s);
    assert!(inside(&snap, &[snap.join("notas/a.md")]));
    assert!(
        inside(&snap, &[p("notas/a.md"), p("notas/nova.md")]),
        "relative and new"
    );
    // `..` is never resolved lexically: the OS follows a link before climbing, so any
    // `..` asks the user, even one that would land back inside.
    assert!(
        !inside(&snap, &[snap.join("notas/../notas/a.md")]),
        "any .."
    );
    fs::create_dir_all(tmp.path().join("longe/x")).expect("fixture");
    symlink(tmp.path().join("longe/x"), snap.join("salto")).expect("fixture");
    assert!(
        !inside(&snap, &[snap.join("salto/../segredo2")]),
        "a link then .. climbs from the link's target"
    );
    assert!(!inside(&snap, &[]), "no path named");
    assert!(!inside(&snap, &[tmp.path().join("segredo")]));
    assert!(!inside(&snap, &[p("../segredo")]));
    assert!(
        !inside(&snap, &[p("notas/a.md"), p("/etc/passwd")]),
        "one outside"
    );
    assert!(!inside(&snap, &[snap.join("atalho")]), "symlink out");
    assert!(
        !inside(&snap, &[snap.join("fora/nova.md")]),
        "new file under a symlinked dir"
    );
    assert!(!inside(
        &snap,
        &[p("../../../../../../../../../../etc/passwd")]
    ));
    assert!(
        !inside(&tmp.path().join("missing"), &[p("a.md")]),
        "no snapshot"
    );
}

fn opt(id: &str, kind: OptionKind) -> PermOption {
    PermOption {
        id: id.to_owned(),
        kind,
    }
}

#[test]
fn allow_picks_allow_once_never_allow_always() {
    let all = [
        opt("aa", OptionKind::AllowAlways),
        opt("ao", OptionKind::AllowOnce),
        opt("ro", OptionKind::RejectOnce),
    ];
    assert_eq!(pick_option(&all, true), Some("ao"));
    let only_always = [
        opt("aa", OptionKind::AllowAlways),
        opt("ro", OptionKind::RejectOnce),
    ];
    assert_eq!(pick_option(&only_always, true), None);
}

#[test]
fn deny_prefers_reject_once_then_reject_always_then_none() {
    let both = [
        opt("ra", OptionKind::RejectAlways),
        opt("ro", OptionKind::RejectOnce),
    ];
    assert_eq!(pick_option(&both, false), Some("ro"));
    let always = [
        opt("ao", OptionKind::AllowOnce),
        opt("ra", OptionKind::RejectAlways),
    ];
    assert_eq!(pick_option(&always, false), Some("ra"));
    let none = [
        opt("ao", OptionKind::AllowOnce),
        opt("aa", OptionKind::AllowAlways),
    ];
    assert_eq!(pick_option(&none, false), None);
    assert_eq!(pick_option(&[], false), None);
}

// ---- sandbox fixtures ----

struct Fixture {
    _tmp: tempfile::TempDir,
    _lock: HomeLock,
    root: PathBuf,
    agent_home: AgentHome,
    spec: SandboxSpec,
}

fn fixture(agent: AgentId, snapshot_writable: bool) -> Fixture {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = fs::canonicalize(tmp.path()).expect("canonical tempdir");
    let home = root.join("home");
    let agent_home = AgentHome::new(&home.join("data/agentnotes/agents"), agent);
    let lock = agent_home.prepare().expect("prepare home");
    let spec = SandboxSpec {
        snapshot: root.join("run/snapshot"),
        snapshot_writable,
        run_tmp: root.join("run/tmp"),
        agent_dir: root.join("agent"),
        node_dir: root.join("node"),
        agent,
        config_dir: agent_home.config_dir(),
        extra_read: Vec::new(),
        home,
    };
    for dir in [
        &spec.snapshot,
        &spec.run_tmp,
        &spec.agent_dir,
        &spec.node_dir,
    ] {
        fs::create_dir_all(dir).expect("create fixture dir");
    }
    Fixture {
        _tmp: tmp,
        _lock: lock,
        root,
        agent_home,
        spec,
    }
}

fn write(path: &Path) {
    fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    fs::write(path, "x").expect("write");
}

// ---- validation ----

#[test]
fn path_with_quote_is_refused() {
    let mut f = fixture(AgentId::Claude, false);
    f.spec.snapshot = f.root.join("run/sn\"ap");
    assert!(matches!(
        f.spec.validate(),
        Err(SandboxError::UnsafeChar {
            field: "snapshot",
            ..
        })
    ));
}

#[test]
fn path_with_backslash_or_control_char_is_refused() {
    for bad in ["a\\b", "a\nb", "a\u{7f}b"] {
        let mut f = fixture(AgentId::Claude, false);
        f.spec.extra_read = vec![f.root.join(bad)];
        assert!(
            matches!(
                f.spec.validate(),
                Err(SandboxError::UnsafeChar {
                    field: "extra_read",
                    ..
                })
            ),
            "{bad:?}"
        );
    }
}

#[test]
fn relative_path_is_refused() {
    let mut f = fixture(AgentId::Claude, false);
    f.spec.run_tmp = PathBuf::from("run/tmp");
    assert!(matches!(
        f.spec.validate(),
        Err(SandboxError::NotAbsolute {
            field: "run_tmp",
            ..
        })
    ));
}

#[test]
fn any_root_containing_home_is_refused() {
    for field in ["snapshot", "run_tmp", "agent_dir", "node_dir", "extra_read"] {
        let mut f = fixture(AgentId::Claude, false);
        let up = f.root.clone();
        match field {
            "snapshot" => f.spec.snapshot = f.spec.home.clone(),
            "run_tmp" => f.spec.run_tmp = up,
            "agent_dir" => f.spec.agent_dir = up,
            "node_dir" => f.spec.node_dir = up,
            _ => f.spec.extra_read = vec![up],
        }
        assert!(
            matches!(f.spec.validate(), Err(SandboxError::ContainsHome { field: got }) if got == field),
            "{field}"
        );
    }
}

#[test]
fn a_root_containing_the_keychain_is_refused() {
    let mut f = fixture(AgentId::Codex, false);
    let library = f.spec.home.join("Library");
    std::fs::create_dir_all(library.join("Keychains")).expect("keychains");
    f.spec.node_dir = library;
    assert!(matches!(
        f.spec.validate(),
        Err(SandboxError::ContainsKeychain { field: "node_dir" })
    ));
}

#[test]
fn path_through_a_link_is_refused() {
    let mut f = fixture(AgentId::Claude, false);
    let alias = f.root.join("alias");
    symlink(f.root.join("agent"), &alias).expect("symlink");
    f.spec.agent_dir = alias;
    assert!(matches!(
        f.spec.validate(),
        Err(SandboxError::NotCanonical {
            field: "agent_dir",
            ..
        })
    ));
    let mut f = fixture(AgentId::Claude, false);
    f.spec.node_dir = f.root.join("agent/../node");
    assert!(matches!(
        f.spec.validate(),
        Err(SandboxError::NotCanonical {
            field: "node_dir",
            ..
        })
    ));
}

#[cfg(target_os = "macos")]
#[test]
fn case_variant_spelling_is_refused_on_macos() {
    let mut f = fixture(AgentId::Claude, false);
    f.spec.node_dir = f.root.join("NODE");
    assert!(matches!(
        f.spec.validate(),
        Err(SandboxError::NotCanonical {
            field: "node_dir",
            ..
        })
    ));
}

#[test]
fn missing_path_is_refused() {
    let mut f = fixture(AgentId::Claude, false);
    f.spec.extra_read = vec![f.root.join("missing")];
    assert!(matches!(f.spec.validate(), Err(SandboxError::Io { .. })));
}

#[test]
fn writable_root_overlapping_another_root_is_refused() {
    let mut f = fixture(AgentId::Claude, true);
    f.spec.snapshot = f.spec.config_dir.join("projects");
    assert!(matches!(
        f.spec.validate(),
        Err(SandboxError::Overlap {
            writable: "snapshot",
            other: "config_dir"
        })
    ));
    let mut f = fixture(AgentId::Claude, false);
    f.spec.run_tmp = f.spec.snapshot.join("tmp");
    fs::create_dir_all(&f.spec.run_tmp).expect("mkdir");
    assert!(matches!(
        f.spec.validate(),
        Err(SandboxError::Overlap {
            writable: "run_tmp",
            other: "snapshot"
        })
    ));
    let mut f = fixture(AgentId::Claude, false);
    f.spec.extra_read = vec![f.spec.config_dir.clone()];
    assert!(matches!(
        f.spec.validate(),
        Err(SandboxError::Overlap {
            writable: "config_dir",
            ..
        })
    ));
}

#[test]
fn read_only_snapshot_inside_a_read_root_is_allowed() {
    let mut f = fixture(AgentId::Claude, false);
    f.spec.extra_read = vec![f.spec.snapshot.clone()];
    f.spec.validate().expect("read roots may nest");
    f.spec.snapshot_writable = true;
    assert!(matches!(
        f.spec.validate(),
        Err(SandboxError::Overlap {
            writable: "snapshot",
            other: "extra_read"
        })
    ));
}

#[test]
fn valid_fixture_passes() {
    fixture(AgentId::Codex, true)
        .spec
        .validate()
        .expect("valid spec");
}

// ---- agent home ----

#[test]
fn home_paths_and_env_per_agent() {
    let root = Path::new("/data/agents");
    let claude = AgentHome::new(root, AgentId::Claude);
    assert_eq!(
        claude.env(),
        ("CLAUDE_CONFIG_DIR", root.join("claude/home"))
    );
    assert_eq!(claude.config_dir(), root.join("claude/home"));
    let codex = AgentHome::new(root, AgentId::Codex);
    assert_eq!(codex.env(), ("CODEX_HOME", root.join("codex/home")));
    let gemini = AgentHome::new(root, AgentId::Gemini);
    assert_eq!(gemini.env(), ("HOME", root.join("gemini/home")));
    assert_eq!(gemini.config_dir(), root.join("gemini/home/.gemini"));
    let pi = AgentHome::new(root, AgentId::Pi);
    assert_eq!(pi.env(), ("PI_CODING_AGENT_DIR", root.join("pi/home")));
}

#[test]
fn agents_root_is_per_platform() {
    let home = Path::new("/u");
    let got = agents_root(home, Some(Path::new("/xdg")), "agentnotes");
    if cfg!(target_os = "macos") {
        assert_eq!(
            got,
            home.join("Library/Application Support/agentnotes/agents")
        );
    } else {
        assert_eq!(got, Path::new("/xdg/agentnotes/agents"));
        assert_eq!(
            agents_root(home, Some(Path::new("rel")), "agentnotes"),
            home.join(".local/share/agentnotes/agents")
        );
    }
}

#[test]
fn prepare_creates_every_folder_owner_only() {
    use std::os::unix::fs::PermissionsExt as _;

    let tmp = tempfile::tempdir().expect("tmp");
    let home = AgentHome::new(tmp.path(), AgentId::Claude);
    let _lock = home.prepare().expect("prepare");
    let mut folders = vec![
        home.env_dir().parent().expect("root").to_path_buf(),
        home.env_dir(),
        home.config_dir(),
    ];
    for state in AgentId::Claude.config().state_writes {
        if let StatePath::Dir(name) = state {
            folders.push(home.config_dir().join(name));
        }
    }
    for folder in folders {
        let mode = std::fs::metadata(&folder)
            .unwrap_or_else(|error| panic!("{}: {error}", folder.display()))
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o700, "{} is not owner-only", folder.display());
    }
}

#[test]
fn prepare_keeps_only_the_login_and_transcripts() {
    let f = fixture(AgentId::Codex, false);
    let cfg = &f.spec.config_dir;
    for name in [
        "auth.json",
        "installation_id",
        "sessions/2026/rollout.jsonl",
        "config.toml",
        "AGENTS.md",
        "hooks.json",
        "memories_1.sqlite",
        "shell-snapshots/s.sh",
        "log/codex.log",
    ] {
        write(&cfg.join(name));
    }
    drop(f._lock);
    let _lock = f.agent_home.prepare().expect("prepare");
    let mut left: Vec<String> = fs::read_dir(cfg)
        .expect("list")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    left.sort();
    assert_eq!(
        left,
        [
            "auth.json",
            "cache",
            "installation_id",
            "log",
            "mcp-oauth-locks",
            "sessions",
            "tmp"
        ]
    );
    assert!(cfg.join("sessions/2026/rollout.jsonl").is_file());
    assert_eq!(fs::read_dir(cfg.join("log")).expect("log").count(), 0);
}

#[test]
fn prepare_strips_hooks_settings_and_links_from_kept_transcripts() {
    for agent in [AgentId::Codex, AgentId::Pi] {
        let f = fixture(agent, false);
        let sessions = f.spec.config_dir.join("sessions");
        let outside = f.root.join("outside.json");
        write(&outside);
        for name in [
            "2026/11/29/rollout.jsonl",
            "settings.json",
            "2026/Settings.Local.JSON",
            "2026/hooks/pre.sh",
            "2026/11/AGENTS.md",
            "plugins/p/index.js",
            "2026/11/29/config.toml",
            "mcp.json",
        ] {
            write(&sessions.join(name));
        }
        symlink(&outside, sessions.join("2026/11/linked.jsonl")).expect("symlink");
        drop(f._lock);
        let _lock = f.agent_home.prepare().expect("prepare");
        let mut left = Vec::new();
        let mut folders = vec![sessions.clone()];
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(&folder).expect("list") {
                let path = entry.expect("entry").path();
                if path.is_dir() && !path.is_symlink() {
                    folders.push(path.clone());
                }
                left.push(
                    path.strip_prefix(&sessions)
                        .expect("below")
                        .display()
                        .to_string(),
                );
            }
        }
        left.sort();
        assert_eq!(
            left,
            ["2026", "2026/11", "2026/11/29", "2026/11/29/rollout.jsonl"],
            "{agent:?}"
        );
        assert!(outside.is_file(), "a link's target is never touched");
    }
}

#[test]
fn prepare_wipes_claude_memory_and_shell_snapshots() {
    let f = fixture(AgentId::Claude, false);
    let cfg = &f.spec.config_dir;
    write(&cfg.join(".credentials.json"));
    write(&cfg.join(".claude.json"));
    write(&cfg.join("projects/-notes/memory/MEMORY.md"));
    write(&cfg.join("shell-snapshots/snapshot-zsh.sh"));
    write(&cfg.join("plugins/p/hooks.json"));
    write(&cfg.join("settings.json"));
    drop(f._lock);
    let _lock = f.agent_home.prepare().expect("prepare");
    assert!(cfg.join(".credentials.json").is_file());
    assert!(cfg.join(".claude.json").is_file());
    assert!(!cfg.join("projects/-notes").exists());
    assert_eq!(
        fs::read_dir(cfg.join("shell-snapshots"))
            .expect("dir")
            .count(),
        0
    );
    assert!(!cfg.join("plugins").exists());
    assert!(!cfg.join("settings.json").exists());
}

#[test]
fn prepare_removes_links_and_wrong_kinds_without_following_them() {
    let f = fixture(AgentId::Codex, false);
    let cfg = &f.spec.config_dir;
    let outside = f.root.join("outside");
    write(&outside.join("keep.txt"));
    symlink(&outside, cfg.join("sessions-link")).expect("symlink");
    fs::remove_dir_all(cfg.join("sessions")).expect("rm");
    symlink(&outside, cfg.join("sessions")).expect("symlink");
    symlink(outside.join("keep.txt"), cfg.join("auth.json")).expect("symlink");
    fs::create_dir(cfg.join("installation_id")).expect("mkdir");
    drop(f._lock);
    let _lock = f.agent_home.prepare().expect("prepare");
    assert!(outside.join("keep.txt").is_file(), "link target untouched");
    for name in ["sessions-link", "auth.json", "installation_id"] {
        assert!(
            fs::symlink_metadata(cfg.join(name)).is_err(),
            "{name} removed"
        );
    }
    let sessions = fs::symlink_metadata(cfg.join("sessions")).expect("sessions");
    assert!(sessions.file_type().is_dir(), "recreated as a real folder");
}

#[test]
fn prepare_refuses_a_linked_config_folder() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = fs::canonicalize(tmp.path()).expect("canonical");
    let home = AgentHome::new(&root.join("agents"), AgentId::Pi);
    let elsewhere = root.join("elsewhere");
    write(&elsewhere.join("keep.txt"));
    fs::create_dir_all(root.join("agents/pi")).expect("mkdir");
    symlink(&elsewhere, root.join("agents/pi/home")).expect("symlink");
    assert!(matches!(home.prepare(), Err(SandboxError::Io { .. })));
    assert!(elsewhere.join("keep.txt").is_file());
}

#[test]
fn second_run_of_the_same_agent_is_busy() {
    let f = fixture(AgentId::Pi, false);
    assert!(matches!(
        f.agent_home.prepare(),
        Err(SandboxError::Busy { agent: AgentId::Pi })
    ));
    drop(f._lock);
    f.agent_home
        .prepare()
        .expect("free after the first run ends");
}

#[test]
fn run_env_points_every_agent_at_its_home_and_run_tmp() {
    for config in &AGENT_CONFIGS {
        let f = fixture(config.agent, false);
        let env = f.agent_home.run_env(&f.spec.run_tmp);
        assert_eq!(env[0], f.agent_home.env(), "{:?}", config.agent);
        assert!(
            env.contains(&("TMPDIR", f.spec.run_tmp.clone())),
            "{:?}",
            config.agent
        );
    }
    let f = fixture(AgentId::Claude, false);
    let env = f.agent_home.run_env(&f.spec.run_tmp);
    assert!(env.contains(&("CLAUDE_CODE_TMPDIR", f.spec.run_tmp.clone())));
}

/// KTD8: a login shell's tokens, keys, loader hooks and the user's own agent config never reach
/// an agent; the path, locale, proxy and CA settings do, and the app sets the home and temp.
#[test]
fn agent_env_keeps_only_the_allowlist() {
    let f = fixture(AgentId::Claude, false);
    let login = [
        ("PATH", "/usr/bin:/bin"),
        ("LANG", "pt_BR.UTF-8"),
        ("LC_ALL", "pt_BR.UTF-8"),
        ("https_proxy", "http://proxy:3128"),
        ("NO_PROXY", "localhost"),
        ("SSL_CERT_FILE", "/etc/ssl/cert.pem"),
        ("GITHUB_TOKEN", "segredo"),
        ("ANTHROPIC_API_KEY", "segredo"),
        ("OPENAI_API_KEY", "segredo"),
        ("AWS_SECRET_ACCESS_KEY", "segredo"),
        ("CLAUDE_CONFIG_DIR", "/Users/x/.claude"),
        ("HOME", "/Users/x"),
        ("TMPDIR", "/var/folders/x"),
        ("DYLD_INSERT_LIBRARIES", "/tmp/x.dylib"),
        ("LD_PRELOAD", "/tmp/x.so"),
        ("NODE_OPTIONS", "--require /tmp/x.js"),
        ("PATHX", "/tmp"),
    ]
    .map(|(name, value)| (OsString::from(name), OsString::from(value)));
    let env = f.agent_home.agent_env(login, &f.spec.home, &f.spec.run_tmp);
    let names: Vec<&str> = env
        .iter()
        .map(|(name, _)| name.to_str().expect("utf-8"))
        .collect();
    let value = |name: &str| {
        let found: Vec<&OsString> = env
            .iter()
            .filter(|(found, _)| found == name)
            .map(|(_, value)| value)
            .collect();
        assert_eq!(found.len(), 1, "{name} once in {names:?}");
        found[0].clone()
    };
    for kept in [
        "PATH",
        "LANG",
        "LC_ALL",
        "https_proxy",
        "NO_PROXY",
        "SSL_CERT_FILE",
    ] {
        assert!(names.contains(&kept), "{kept} kept: {names:?}");
    }
    for dropped in [
        "GITHUB_TOKEN",
        "ANTHROPIC_API_KEY",
        "OPENAI_API_KEY",
        "AWS_SECRET_ACCESS_KEY",
        "DYLD_INSERT_LIBRARIES",
        "LD_PRELOAD",
        "NODE_OPTIONS",
        "PATHX",
    ] {
        assert!(!names.contains(&dropped), "{dropped} dropped: {names:?}");
    }
    assert!(env.iter().all(|(_, value)| value != "segredo"));
    assert_eq!(value("HOME"), OsString::from(&f.spec.home));
    assert_eq!(
        value("CLAUDE_CONFIG_DIR"),
        OsString::from(f.agent_home.env_dir())
    );
    assert_eq!(value("TMPDIR"), OsString::from(&f.spec.run_tmp));
    assert_eq!(value("CLAUDE_CODE_TMPDIR"), OsString::from(&f.spec.run_tmp));
    assert!(!is_kept_env("LC") && is_kept_env("Http_Proxy") && !is_kept_env("path"));
}

/// A proxy variable rides along only as a plain proxy URL: credentials in it, or a value that
/// is not one, never reach an agent. A kept value is passed as it was.
#[test]
fn a_proxy_with_credentials_or_no_url_never_reaches_an_agent() {
    let f = fixture(AgentId::Claude, false);
    let login = [
        ("HTTPS_PROXY", "http://user:senha@proxy.test:3128"),
        ("http_proxy", "http://senha@proxy.test:3128"),
        ("ALL_PROXY", "user:senha@proxy.test:1080"),
        ("https_proxy", "não é uma url senha"),
        ("Http_Proxy", "file:///senha"),
        ("HTTP_PROXY", "http://proxy.test:3128"),
        ("all_proxy", "socks5h://proxy.test:1080"),
        ("NO_PROXY", "localhost,.corp.test"),
    ]
    .map(|(name, value)| (OsString::from(name), OsString::from(value)));
    let env = f.agent_home.agent_env(login, &f.spec.home, &f.spec.run_tmp);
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
            ("HTTP_PROXY", "http://proxy.test:3128"),
            ("all_proxy", "socks5h://proxy.test:1080"),
            ("NO_PROXY", "localhost,.corp.test"),
        ]
    );
}

#[test]
fn only_claude_reads_its_managed_settings() {
    let claude = macos_profile(&fixture(AgentId::Claude, false).spec).expect("profile");
    assert!(
        claude.contains("(allow file-read* (subpath \"/Library/Application Support/ClaudeCode\"))")
    );
    let codex = macos_profile(&fixture(AgentId::Codex, false).spec).expect("profile");
    assert!(!codex.contains("ClaudeCode"));
}

#[test]
fn only_claude_and_codex_have_a_sign_in() {
    for config in &AGENT_CONFIGS {
        let ready = matches!(config.agent, AgentId::Claude | AgentId::Codex);
        assert_eq!(config.login.is_some(), ready, "{:?}", config.agent);
        for p in config.persist {
            assert!(
                config.state_writes.contains(p) || *p == StatePath::File(".claude.json"),
                "{:?} persists {p:?} that a run cannot write",
                config.agent
            );
        }
    }
}

// ---- macOS profile text ----

fn lit(path: &Path) -> String {
    format!("\"{}\"", path.display())
}

#[test]
fn profile_puts_every_deny_after_every_allow() {
    let f = fixture(AgentId::Claude, true);
    let profile = macos_profile(&f.spec).expect("profile");
    let last_allow = profile.rfind("(allow ").expect("an allow");
    let mut rules: Vec<String> = DENY_WRITES
        .iter()
        .map(|name| {
            format!(
                "(deny file-write* {})",
                crate::sandbox::name_rule(&f.spec.config_dir, name)
            )
        })
        .collect();
    rules.push("(deny file-link)".to_owned());
    for rule in rules {
        let at = profile
            .find(&rule)
            .unwrap_or_else(|| panic!("missing {rule}"));
        assert!(at > last_allow, "{rule} comes before an allow");
    }
}

fn write_lines(profile: &str) -> Vec<&str> {
    profile
        .lines()
        .filter(|l| l.starts_with("(allow file-write*"))
        .collect()
}

#[test]
fn perguntar_profile_has_no_snapshot_write() {
    let f = fixture(AgentId::Claude, false);
    let profile = macos_profile(&f.spec).expect("profile");
    let snap = lit(&f.spec.snapshot);
    assert!(profile.contains(&snap), "snapshot is readable");
    assert!(write_lines(&profile).iter().all(|l| !l.contains(&snap)));
}

#[test]
fn editar_profile_writes_the_snapshot() {
    let f = fixture(AgentId::Claude, true);
    let profile = macos_profile(&f.spec).expect("profile");
    let snap = lit(&f.spec.snapshot);
    assert!(write_lines(&profile).iter().any(|l| l.contains(&snap)));
}

#[test]
fn profile_never_grants_write_on_config_top() {
    let f = fixture(AgentId::Codex, true);
    let profile = macos_profile(&f.spec).expect("profile");
    let cfg = format!("(subpath {})", lit(&f.spec.config_dir));
    assert!(write_lines(&profile).iter().all(|l| !l.contains(&cfg)));
    let state = format!("(subpath {})", lit(&f.spec.config_dir.join("sessions")));
    assert!(write_lines(&profile).iter().any(|l| l.contains(&state)));
}

#[test]
fn profile_reads_nothing_of_home() {
    for agent in [AgentId::Claude, AgentId::Codex] {
        let f = fixture(agent, false);
        let profile = macos_profile(&f.spec).expect("profile");
        let home = f.spec.home.display().to_string();
        let mut under_home: Vec<&str> = profile
            .match_indices(&home)
            .map(|(i, _)| profile[i..].split('"').next().expect("path"))
            .filter(|p| !p.starts_with(&f.spec.config_dir.display().to_string()))
            .collect();
        under_home.sort_unstable();
        under_home.dedup();
        assert!(under_home.is_empty(), "{agent:?}: {under_home:?}");
    }
}

#[test]
fn profile_does_not_open_the_users_preferences() {
    let f = fixture(AgentId::Codex, false);
    let profile = macos_profile(&f.spec).expect("profile");
    assert!(
        !profile.contains("user-preference-read"),
        "an unscoped preference read reaches every app's plist"
    );
    assert!(
        !profile.contains("cfprefsd"),
        "cfprefsd resolves domains outside the sandbox"
    );
}

#[test]
fn profile_reads_and_runs_only_the_systems_own_usr_folders() {
    let f = fixture(AgentId::Codex, false);
    let profile = macos_profile(&f.spec).expect("profile");
    assert!(
        !profile.contains("(subpath \"/usr\")"),
        "all of /usr, /usr/local included, is granted"
    );
    for usr in ["/usr/bin", "/usr/lib", "/usr/libexec", "/usr/share"] {
        assert!(profile.contains(&format!("(subpath \"{usr}\")")), "{usr}");
    }
    assert!(!profile.contains("/usr/local"));
    assert!(profile.contains(&format!("(subpath {})", lit(&f.spec.agent_dir))));
    // The fixture's Node folder is no known Node layout: only its executable is granted.
    assert!(!profile.contains(&format!("(subpath {})", lit(&f.spec.node_dir))));
    assert!(profile.contains(&format!(
        "(literal {})",
        lit(&f.spec.node_dir.join("bin/node"))
    )));
}

#[test]
fn a_shared_node_prefix_grants_only_the_node_executable() {
    // `/usr/local/bin/node`: agentnotes passes the prefix, Tessera the bin folder. The spec
    // refuses a Node folder that does not exist, and a Mac without `/usr/local/bin` (no Intel
    // Homebrew, no installer that made it) has none to try.
    let shared: &[&str] = if Path::new("/usr/local/bin").is_dir() {
        &["/usr/local", "/usr/local/bin"]
    } else {
        eprintln!("skipped the /usr/local half: this machine has no /usr/local/bin");
        &[]
    };
    for &node_dir in shared {
        let mut f = fixture(AgentId::Codex, false);
        f.spec.node_dir = PathBuf::from(node_dir);
        let profile = macos_profile(&f.spec).expect("profile");
        assert!(
            !profile.contains(&format!("(subpath \"{node_dir}\")")),
            "{node_dir}: the whole shared prefix is granted"
        );
        assert!(
            profile.contains("(literal \"/usr/local/bin/node\")"),
            "{node_dir}: Node itself is not granted"
        );
    }
    // Node's own prefix (nvm, a Cellar keg, Volta) is granted whole.
    let f = fixture(AgentId::Codex, false);
    let nvm = f.root.join(".nvm/versions/node/v22.1.0");
    fs::create_dir_all(nvm.join("bin")).expect("fixture");
    for node_dir in [nvm.clone(), nvm.join("bin")] {
        let mut f = fixture(AgentId::Codex, false);
        f.spec.node_dir = node_dir.clone();
        let profile = macos_profile(&f.spec).expect("profile");
        assert!(
            profile.contains(&format!("(subpath {})", lit(&node_dir))),
            "{node_dir:?}"
        );
    }
}

#[test]
fn a_node_folder_outside_a_known_node_layout_grants_only_the_executable() {
    let f = fixture(AgentId::Codex, false);
    let grant = |node_dir: &Path| {
        fs::create_dir_all(node_dir.join("bin")).expect("fixture");
        let mut f = fixture(AgentId::Codex, false);
        f.spec.node_dir = node_dir.to_path_buf();
        macos_profile(&f.spec).expect("profile")
    };
    // `~/.local/bin/node` and `/usr/local/opt/node/bin/node`, and lookalikes of a layout.
    for prefix in [
        f.spec.home.join(".local"),
        f.root.join("usr/local/opt/node"),
        f.root.join(".nvm/versions/node"),
        f.root.join("Cellar/nodejs/22.1.0"),
        f.root.join("other/installs/node/22.1.0"),
    ] {
        for node_dir in [prefix.clone(), prefix.join("bin")] {
            let profile = grant(&node_dir);
            assert!(
                !profile.contains(&format!("(subpath {})", lit(&node_dir))),
                "{node_dir:?}: the whole folder is granted"
            );
            assert!(
                profile.contains(&format!("(literal {})", lit(&prefix.join("bin/node")))),
                "{node_dir:?}: Node itself is not granted"
            );
        }
    }
    // nvm, a Homebrew keg of `node` or `node@<n>`, Volta, fnm, asdf and mise.
    for prefix in [
        ".nvm/versions/node/v22.1.0",
        "Cellar/node/23.1.0",
        "Cellar/node@22/22.11.0",
        ".volta/tools/image/node/22.1.0",
        "fnm/node-versions/v22.1.0/installation",
        ".asdf/installs/nodejs/22.1.0",
        "mise/installs/node/22.1.0",
    ] {
        let prefix = f.root.join(prefix);
        for node_dir in [prefix.clone(), prefix.join("bin")] {
            let profile = grant(&node_dir);
            assert!(
                profile.contains(&format!("(subpath {})", lit(&node_dir))),
                "{node_dir:?}: Node's own folder is not granted"
            );
        }
    }
}

#[test]
fn glob_and_name_regexes_escape_metacharacters() {
    let rule = crate::sandbox::name_rule(Path::new("/a.b"), "x*.json");
    if cfg!(target_os = "macos") {
        assert_eq!(
            rule,
            "(regex #\"^/a\\.b/(.*/)?[xX][^/]*\\.[jJ][sS][oO][nN](/.*)?$\")"
        );
    } else {
        assert_eq!(rule, "(regex #\"^/a\\.b/(.*/)?x[^/]*\\.json(/.*)?$\")");
    }
}

// ---- Linux argv ----

fn os(s: &Path) -> OsString {
    s.as_os_str().to_os_string()
}

/// Every `(flag, src, dest)` bind triple in an argv.
fn binds(argv: &[OsString], flag: &str) -> Vec<(OsString, OsString)> {
    argv.windows(3)
        .filter(|w| w[0] == flag)
        .map(|w| (w[1].clone(), w[2].clone()))
        .collect()
}

#[test]
fn linux_binds_nodes_whole_folder_only_in_a_known_node_layout() {
    let f = fixture(AgentId::Codex, false);
    let binds_for = |node_dir: &Path| {
        fs::create_dir_all(node_dir.join("bin")).expect("fixture");
        let mut f = fixture(AgentId::Codex, false);
        f.spec.node_dir = node_dir.to_path_buf();
        let argv = linux_argv(&f.spec).expect("argv");
        let mut all = binds(&argv, "--ro-bind");
        all.extend(binds(&argv, "--ro-bind-try"));
        all
    };
    // `~/.local/bin/node`, as the prefix agentnotes passes and the bin folder Tessera does.
    let local = f.spec.home.join(".local");
    for node_dir in [local.clone(), local.join("bin")] {
        let binds = binds_for(&node_dir);
        let node = os(&local.join("bin/node"));
        assert!(
            binds.iter().all(|(s, _)| *s != os(&node_dir)),
            "{node_dir:?}: the whole folder is bound"
        );
        assert!(
            binds.contains(&(node.clone(), node)),
            "{node_dir:?}: Node itself is not bound"
        );
    }
    for prefix in [".nvm/versions/node/v22.1.0", "mise/installs/node/22.1.0"] {
        let prefix = f.root.join(prefix);
        for node_dir in [prefix.clone(), prefix.join("bin")] {
            let dir = os(&node_dir);
            assert!(
                binds_for(&node_dir).contains(&(dir.clone(), dir)),
                "{node_dir:?}: Node's own folder is not bound"
            );
        }
    }
}

#[test]
fn linux_perguntar_snapshot_is_read_only() {
    let f = fixture(AgentId::Claude, false);
    let argv = linux_argv(&f.spec).expect("argv");
    let snap = os(&f.spec.snapshot);
    assert!(binds(&argv, "--ro-bind").contains(&(snap.clone(), snap.clone())));
    assert!(binds(&argv, "--bind").iter().all(|(s, _)| *s != snap));
    assert_eq!(argv[argv.len() - 2..], [OsString::from("--chdir"), snap]);
}

#[test]
fn linux_editar_snapshot_is_writable() {
    let f = fixture(AgentId::Claude, true);
    let argv = linux_argv(&f.spec).expect("argv");
    let snap = os(&f.spec.snapshot);
    assert!(binds(&argv, "--bind").contains(&(snap.clone(), snap)));
}

#[test]
fn linux_argv_never_binds_config_dir_writable() {
    let f = fixture(AgentId::Codex, true);
    write(&f.spec.config_dir.join("auth.json"));
    write(&f.spec.config_dir.join("state_5.sqlite"));
    write(&f.spec.config_dir.join("state_5.sqlite-wal"));
    write(&f.spec.config_dir.join("config.toml"));
    let argv = linux_argv(&f.spec).expect("argv");
    let cfg = os(&f.spec.config_dir);
    assert!(
        binds(&argv, "--bind")
            .iter()
            .all(|(s, d)| *s != cfg && *d != cfg)
    );
    assert!(binds(&argv, "--ro-bind").contains(&(cfg.clone(), cfg)));
    let rw = binds(&argv, "--bind");
    for name in [
        "sessions",
        "log",
        "auth.json",
        "state_5.sqlite",
        "state_5.sqlite-wal",
    ] {
        let p = os(&f.spec.config_dir.join(name));
        assert!(rw.contains(&(p.clone(), p)), "{name} bound rw");
    }
    let toml = os(&f.spec.config_dir.join("config.toml"));
    assert!(rw.iter().all(|(s, _)| *s != toml));
}

#[test]
fn linux_argv_starts_with_the_namespace_flags() {
    let f = fixture(AgentId::Pi, false);
    let argv = linux_argv(&f.spec).expect("argv");
    let head: Vec<OsString> = [
        "bwrap",
        "--unshare-all",
        "--share-net",
        "--die-with-parent",
        "--new-session",
    ]
    .map(OsString::from)
    .to_vec();
    assert_eq!(argv[..5], head[..]);
    let home = os(&f.spec.home);
    let tmpfs_home = argv
        .windows(2)
        .position(|w| w[0] == "--tmpfs" && w[1] == home);
    let cfg_bind = argv.iter().position(|a| *a == os(&f.spec.config_dir));
    assert!(tmpfs_home.expect("tmpfs home") < cfg_bind.expect("config bind"));
}

#[test]
fn linux_skips_symlinked_state() {
    let f = fixture(AgentId::Claude, false);
    let elsewhere = f.root.join("elsewhere");
    fs::create_dir_all(&elsewhere).expect("mkdir");
    fs::remove_dir(f.spec.config_dir.join("projects")).expect("rm");
    symlink(&elsewhere, f.spec.config_dir.join("projects")).expect("symlink");
    let argv = linux_argv(&f.spec).expect("argv");
    let projects = os(&f.spec.config_dir.join("projects"));
    assert!(binds(&argv, "--bind").iter().all(|(s, _)| *s != projects));
    assert!(argv.iter().all(|a| *a != os(&elsewhere)));
}

#[test]
fn linux_argv_never_binds_whole_usr_or_etc() {
    let f = fixture(AgentId::Codex, false);
    let argv = linux_argv(&f.spec).expect("argv");
    let mut ro = binds(&argv, "--ro-bind");
    ro.extend(binds(&argv, "--ro-bind-try"));
    for forbidden in ["/usr", "/usr/local", "/etc"] {
        let p = OsString::from(forbidden);
        assert!(
            ro.iter().all(|(s, d)| *s != p && *d != p),
            "{forbidden} must not be bound wholesale"
        );
    }
    for expected in [
        "/usr/bin",
        "/usr/lib",
        "/usr/share",
        "/etc/ssl",
        "/etc/resolv.conf",
    ] {
        let p = OsString::from(expected);
        assert!(
            ro.contains(&(p.clone(), p)),
            "{expected} must be bound read-only"
        );
    }
}

#[test]
fn glob_match_handles_stars() {
    use crate::sandbox::glob_match;
    assert!(glob_match("goals_*.sqlite*", "goals_1.sqlite"));
    assert!(glob_match("goals_*.sqlite*", "goals_12.sqlite-wal"));
    assert!(!glob_match("goals_*.sqlite*", "goals_1.db"));
    assert!(!glob_match("goals_*.sqlite*", "xgoals_1.sqlite"));
    assert!(glob_match("auth.json", "auth.json"));
    assert!(!glob_match("auth.json", "auth.jsonx"));
}

#[test]
fn agent_table_is_indexed_by_id() {
    for id in [
        AgentId::Claude,
        AgentId::Codex,
        AgentId::Gemini,
        AgentId::Pi,
    ] {
        assert_eq!(id.config().agent, id);
    }
    assert_eq!(AGENT_CONFIGS.len(), 4);
}

// ---- wrap ----

#[test]
fn wrap_clears_the_environment_then_sandboxes_the_program() {
    let f = fixture(AgentId::Claude, false);
    let env = vec![
        (OsString::from("HOME"), OsString::from("/h")),
        (OsString::from("PATH"), OsString::from("/usr/bin:/bin")),
    ];
    let (path, argv) = wrap(
        &f.spec,
        &env,
        Path::new("/bin/sh"),
        &["-c".into(), "true".into()],
    )
    .expect("wrap");
    assert_eq!(path, Path::new("/usr/bin/env"));
    assert_eq!(argv[0], "-i");
    assert_eq!(argv[1], "HOME=/h");
    assert_eq!(argv[2], "PATH=/usr/bin:/bin");
    if cfg!(target_os = "macos") {
        assert_eq!(argv[3], "/usr/bin/sandbox-exec");
        assert_eq!(argv[4], "-p");
        assert_eq!(
            argv[5],
            OsString::from(macos_profile(&f.spec).expect("profile"))
        );
        assert_eq!(&argv[6..], ["/bin/sh", "-c", "true"]);
    } else {
        assert_eq!(argv[3], "/usr/bin/bwrap");
        let inner = linux_argv(&f.spec).expect("argv");
        assert_eq!(&argv[4..4 + inner.len() - 1], &inner[1..]);
        assert_eq!(&argv[argv.len() - 4..], ["--", "/bin/sh", "-c", "true"]);
    }
}

#[test]
fn wrap_refuses_a_program_or_name_env_would_misread() {
    let f = fixture(AgentId::Claude, false);
    for program in ["sh", "/opt/a=b/sh"] {
        assert!(
            wrap(&f.spec, &[], Path::new(program), &[]).is_err(),
            "{program}"
        );
    }
    for name in ["", "A=B"] {
        let env = [(OsString::from(name), OsString::from("v"))];
        assert!(matches!(
            wrap(&f.spec, &env, Path::new("/bin/sh"), &[]),
            Err(SandboxError::UnsafeChar {
                field: "env name",
                ..
            })
        ));
    }
}

#[test]
fn wrap_refuses_an_invalid_spec() {
    let f = fixture(AgentId::Claude, false);
    let spec = SandboxSpec {
        run_tmp: PathBuf::from("relative"),
        ..f.spec.clone()
    };
    assert!(wrap(&spec, &[], Path::new("/bin/sh"), &[]).is_err());
}

// ---- review ----

mod review_gate {
    use crate::review::{Flag, ReviewGate, flags};

    fn f(old: Option<&str>, new: Option<&str>) -> Vec<Flag> {
        flags(old.map(str::as_bytes), new.map(str::as_bytes))
            .into_iter()
            .collect()
    }

    fn added(old: &str, line: &str) -> Vec<Flag> {
        f(Some(old), Some(&format!("{old}{line}\n")))
    }

    #[test]
    fn plain_edits_unchanged_files_and_deletions_are_not_flagged() {
        assert_eq!(f(Some("# a\n"), Some("# a\nmais texto\n")), []);
        assert_eq!(f(None, Some("nota nova, 2 < 3 e [[Outra nota]]\n")), []);
        // Entities render as text, never as a tag.
        assert_eq!(f(None, Some("&lt;script&gt;\n")), []);
        let both = "<b>[x](https://a.example)</b>\n";
        assert_eq!(f(Some(both), Some(both)), []);
        assert_eq!(f(Some(both), None), []);
        // Removing the last link and tag leaves nothing to look at.
        assert_eq!(f(Some(both), Some("x\n")), []);
    }

    #[test]
    fn a_change_to_a_file_with_a_link_is_flagged_whatever_its_spelling() {
        for line in [
            "[clique](https://evil.example)",
            "WWW.evil.example",
            "texto https://evil.example/p solto",
            "[x](javascript:alert(1))",
            "[x](jav&#x61;script:alert(1))",
            "[x](relativo/evil)",
            "![](data:text/html;base64,AA)",
            "![](imagem.png)",
            "a@evil.example",
            "[[https://evil.example]]",
            "[[javascript:alert(1)]]",
            "`https://evil.example` em codigo",
            "```\nwww.evil.example\n```",
        ] {
            assert!(added("a\n", line).contains(&Flag::Url), "{line}");
        }
        assert_eq!(
            added("[x]\n", "\n[x]: https://evil.example"),
            [Flag::Url],
            "reference definition"
        );
        // A kept link with new anchor text, and an edit far from a kept link.
        let old = "ver [doc](https://a.example/x)\n";
        assert_eq!(
            f(Some(old), Some("ver [pague aqui](https://a.example/x)\n")),
            [Flag::Url]
        );
        assert_eq!(added(old, "outra linha"), [Flag::Url]);
        // Removing the fence around a kept URL.
        assert_eq!(
            f(
                Some("```\nhttps://evil.example\n```\n"),
                Some("https://evil.example\n")
            ),
            [Flag::Url]
        );
    }

    #[test]
    fn a_change_to_a_file_with_html_is_flagged() {
        for line in [
            "<script>x</script>",
            "<IMG src=x onerror=y>",
            "</div>",
            "<!-- oculto -->",
            "<?php ?>",
            "<details-x>",
            "`<script>` em codigo",
        ] {
            assert_eq!(added("a\n", line), [Flag::Html], "{line}");
        }
        let img = "<img src=ok>\n";
        assert_eq!(f(Some(img), Some(&format!("texto\n{img}"))), [Flag::Html]);
        assert_eq!(f(Some(img), Some("<img src=ok onerror=y>\n")), [Flag::Html]);
        // Deleting what kept a tag inert, or a repeated stretch before it.
        let live = "<img src=x onerror=y>\n";
        for wrapper in ["<!-- ", "<textarea>", "```\n", "    ", "<b><textarea>"] {
            let old = format!("{wrapper}{live}");
            assert_eq!(f(Some(&old), Some(live)), [Flag::Html], "{wrapper:?}");
        }
        assert_eq!(
            f(None, Some("<a href=\"https://x.example\">")),
            [Flag::Url, Flag::Html]
        );
    }

    #[test]
    fn a_bad_byte_does_not_hide_a_tag() {
        let new = b"a\xff<script>".as_slice();
        assert!(flags(Some(b"a"), Some(new)).contains(&Flag::Html));
    }

    #[test]
    fn aplicar_waits_for_every_flagged_file() {
        let mut gate = ReviewGate::new(["a.md".to_string(), "b.md".to_string()]);
        assert!(!gate.can_apply());
        gate.open("c.md");
        gate.open("a.md");
        assert!(!gate.can_apply());
        gate.open("b.md");
        assert!(gate.can_apply());
        assert!(ReviewGate::new([]).can_apply());
        assert!(gate.is_flagged("a.md") && !gate.is_flagged("c.md"));
    }
}

mod review {
    use run_workspace::{ChangeKind, Changeset, FileChange, RelPath};

    use crate::review::{Flag, Review};

    fn change(path: &str, old: Option<&str>, new: Option<&str>) -> FileChange {
        FileChange {
            path: RelPath::new(path).expect("path"),
            kind: match (old, new) {
                (None, _) => ChangeKind::Added,
                (_, None) => ChangeKind::Deleted,
                _ => ChangeKind::Modified,
            },
            old: old.map(|s| s.as_bytes().to_vec()),
            new: new.map(|s| s.as_bytes().to_vec()),
        }
    }

    #[test]
    fn nothing_to_apply_keeps_aplicar_disabled() {
        assert!(!Review::new(Changeset::default()).can_apply());
    }

    #[test]
    fn only_flagged_files_must_be_opened() {
        let mut review = Review::new(Changeset {
            changes: vec![
                change("a.md", Some("a\n"), Some("a <b>x</b>\n")),
                change("c.md", Some("c\n"), Some("c2\n")),
                change("d.md", Some("<i>d</i>\n"), None),
            ],
        });
        let flagged: Vec<_> = review
            .files()
            .iter()
            .map(|(c, f)| (c.path.as_str(), f.iter().copied().collect::<Vec<_>>()))
            .collect();
        assert_eq!(
            flagged,
            [
                ("a.md", vec![Flag::Html]),
                ("c.md", vec![]),
                ("d.md", vec![])
            ]
        );
        assert!(!review.can_apply());
        review.open(&RelPath::new("c.md").expect("path"));
        assert!(
            !review.can_apply(),
            "opening an unflagged file is not enough"
        );
        review.open(&RelPath::new("a.md").expect("path"));
        assert!(review.can_apply());
    }
}

#[test]
fn a_command_prompt_shows_every_argument_whole() {
    use crate::permission::command_text;
    use serde_json::json;
    assert_eq!(
        command_text(&json!({"command": "git status"})),
        "git status"
    );
    let with_args = command_text(&json!({"command": "ls", "args": ["/"], "cwd": "/etc"}));
    assert!(
        with_args.contains("args") && with_args.contains("/etc"),
        "{with_args}"
    );
    assert_eq!(command_text(&json!(["rm", "x"])), r#"["rm","x"]"#);
    let long = format!("{} fim", "é".repeat(5000));
    assert_eq!(
        command_text(&json!({ "command": long.clone() })),
        long,
        "never cut"
    );
    // Bidi overrides, zero-width and control characters show as escapes.
    let hidden = command_text(&json!({"command": "ls\u{202E}fdp.exe\u{200B}\u{7}x"}));
    assert_eq!(hidden, "ls\\u{202E}fdp.exe\\u{200B}\\u{0007}x");
}

#[test]
fn blank_lines_cannot_push_a_command_out_of_view() {
    use crate::permission::command_text;
    let command = format!("{}cat segredo", "\n".repeat(200));
    let shown = command_text(&serde_json::json!({ "command": command }));
    assert!(!shown.contains('\n'), "a newline is shown, not followed");
    assert_eq!(shown, format!("{}cat segredo", "⏎".repeat(200)));
    let input = crate::permission::Input::new(&serde_json::json!({ "command": command }));
    assert!(input.text.ends_with("cat segredo"), "{}", input.text);
    assert_eq!(input.size_line(), "201 linhas, 211 caracteres");
    assert_eq!(
        command_text(&serde_json::json!({"command": "a\tb\rc\u{00A0}d\u{202E}e"})),
        "a\\tb\\rc\\u{00A0}d\\u{202E}e"
    );
}

#[test]
fn a_typed_escape_never_passes_for_the_character_it_names() {
    use crate::permission::command_text;
    use serde_json::json;
    let tab = command_text(&json!({"command": "a\tb"}));
    let typed = command_text(&json!({"command": "a\\tb"}));
    assert_ne!(tab, typed, "a typed backslash-t is not a tab");
    assert_eq!(typed, "a\\\\tb");
    let newline = command_text(&json!({"command": "a\nb"}));
    let glyph = command_text(&json!({"command": "a⏎b"}));
    assert_ne!(newline, glyph, "a typed ⏎ is not a line break");
    assert_eq!(glyph, "a\\u{23CE}b");
    assert_ne!(
        command_text(&json!({"command": "a\\u{202E}b"})),
        command_text(&json!({"command": "a\u{202E}b"})),
        "a typed escape is not the character it names"
    );
    // JSON already escapes a backslash, a quote and a line break; ⏎ is still escaped.
    assert_eq!(
        command_text(&json!({"command": "a⏎\\t", "cwd": "/"})),
        r#"{"command":"a\u{23CE}\\t","cwd":"/"}"#
    );
}

#[test]
fn a_prompt_lists_outside_paths_first_and_counts_hidden_ones() {
    use crate::permission::{MAX_LOCATIONS, shown_locations};
    let mut paths: Vec<(gpui::SharedString, bool)> = (0..MAX_LOCATIONS + 2)
        .map(|i| (format!("/snap/{i}").into(), false))
        .collect();
    paths.push(("/etc/a".into(), true));
    paths.push(("/etc/b".into(), true));
    let (shown, more, outside) = shown_locations(paths.clone());
    assert_eq!(shown.len(), MAX_LOCATIONS);
    assert_eq!(&shown[..2], &paths[MAX_LOCATIONS + 2..]);
    assert_eq!((more, outside), (4, 0));

    let many_outside: Vec<_> = (0..MAX_LOCATIONS + 3)
        .map(|i| (format!("/etc/{i}").into(), true))
        .collect();
    let (_, more, outside) = shown_locations(many_outside);
    assert_eq!((more, outside), (3, 3), "hidden outside paths are counted");
}

// ---- egress proxy ----

/// A stand-in for the registry: it accepts every connection and holds it open.
fn held_upstream() -> crate::install::Connect {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("upstream");
    let addr = listener.local_addr().expect("upstream");
    std::thread::spawn(move || {
        let mut held = Vec::new();
        for stream in listener.incoming().flatten() {
            held.push(stream);
        }
    });
    std::sync::Arc::new(move |_: &str| std::net::TcpStream::connect(addr).ok())
}

/// Opens a tunnel through `proxy` to the registry and reads the proxy's answer.
fn open_tunnel(proxy: &crate::install::EgressProxy) -> (std::net::TcpStream, String) {
    use std::io::{Read as _, Write as _};
    let mut stream = std::net::TcpStream::connect(proxy.addr()).expect("connect");
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(5)))
        .expect("timeout");
    let request = format!(
        "CONNECT registry.npmjs.org:443 HTTP/1.1\r\nProxy-Authorization: {}\r\n\r\n",
        proxy.authorization()
    );
    stream.write_all(request.as_bytes()).expect("send");
    let mut head = Vec::new();
    let mut byte = [0u8];
    while !head.ends_with(b"\r\n\r\n") && stream.read(&mut byte).is_ok_and(|n| n == 1) {
        head.push(byte[0]);
    }
    (stream, String::from_utf8_lossy(&head).into_owned())
}

#[test]
fn dropping_the_proxy_closes_its_open_tunnels() {
    use std::io::Read as _;
    let proxy =
        crate::install::EgressProxy::start_with(["registry.npmjs.org".to_owned()], held_upstream())
            .expect("proxy");
    let (mut stream, answer) = open_tunnel(&proxy);
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer:?}");
    drop(proxy);
    let mut byte = [0u8];
    let read = stream.read(&mut byte);
    assert!(
        matches!(read, Ok(0))
            || read
                .as_ref()
                .is_err_and(|e| e.kind() == std::io::ErrorKind::ConnectionReset),
        "the tunnel is still open after the proxy was dropped: {read:?}"
    );
}

#[test]
fn the_proxy_refuses_a_request_without_its_token() {
    use std::io::{Read as _, Write as _};
    let proxy =
        crate::install::EgressProxy::start_with(["registry.npmjs.org".to_owned()], held_upstream())
            .expect("proxy");
    let mut stream = std::net::TcpStream::connect(proxy.addr()).expect("connect");
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(5)))
        .expect("timeout");
    stream
        .write_all(b"CONNECT registry.npmjs.org:443 HTTP/1.1\r\n\r\n")
        .expect("send");
    let mut answer = String::new();
    stream.read_to_string(&mut answer).expect("answer");
    assert!(
        answer.starts_with("HTTP/1.1 407"),
        "an unauthenticated request was not refused: {answer:?}"
    );
    // The refused request took no tunnel slot.
    let (_stream, answer) = open_tunnel(&proxy);
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer:?}");
}

#[test]
fn a_request_gets_one_deadline_not_one_per_read() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("listener");
    let addr = listener.local_addr().expect("addr");
    let _client = std::net::TcpStream::connect(addr).expect("connect");
    let (mut server, _) = listener.accept().expect("accept");
    let started = std::time::Instant::now();
    let head = crate::install::read_head(&mut server, std::time::Duration::from_millis(150));
    assert!(head.is_none(), "a silent client was read: {head:?}");
    assert!(
        started.elapsed() < std::time::Duration::from_secs(5),
        "the deadline was not the whole request's"
    );
}

#[test]
fn the_proxy_refuses_a_connection_over_its_limit() {
    use std::io::{Read as _, Write as _};
    let proxy =
        crate::install::EgressProxy::start_with(["registry.npmjs.org".to_owned()], held_upstream())
            .expect("proxy");
    let open: Vec<_> = (0..crate::install::MAX_TUNNELS)
        .map(|_| {
            let (stream, answer) = open_tunnel(&proxy);
            assert!(answer.starts_with("HTTP/1.1 200"), "{answer:?}");
            stream
        })
        .collect();
    let mut extra = std::net::TcpStream::connect(proxy.addr()).expect("connect");
    extra
        .set_read_timeout(Some(std::time::Duration::from_secs(5)))
        .expect("timeout");
    extra
        .write_all(
            format!(
                "CONNECT registry.npmjs.org:443 HTTP/1.1\r\nProxy-Authorization: {}\r\n\r\n",
                proxy.authorization()
            )
            .as_bytes(),
        )
        .expect("send");
    let mut answer = Vec::new();
    let _ = extra.read_to_end(&mut answer);
    let answer = String::from_utf8_lossy(&answer);
    assert!(
        answer.starts_with("HTTP/1.1 503"),
        "a connection over the limit was not refused: {answer:?}"
    );
    drop(open);
}

/// R9: an agent found on `PATH` reaches its npm package, or only itself: never the rest of
/// the folder it was found in, which may hold the user's files and other programs.
#[test]
fn an_agent_found_on_path_reaches_its_package_or_itself_alone() {
    let tmp = tempfile::tempdir().expect("tmp");
    let root = fs::canonicalize(tmp.path()).expect("canonical");
    let bin = root.join("bin");
    fs::create_dir_all(&bin).expect("bin");
    fs::write(bin.join("codex-acp"), "binary").expect("agent");
    fs::write(bin.join("notes.txt"), "the user's").expect("neighbour");
    assert_eq!(
        agent_reach(&bin.join("codex-acp")).expect("reach"),
        bin.join("codex-acp")
    );

    // npm's global layout: `<prefix>/bin/<name>` links into `<prefix>/lib/node_modules/<package>`,
    // whose own `node_modules` holds its dependencies.
    let modules = root.join("lib/node_modules");
    for (link, package, script) in [
        ("codex", "@zed-industries/codex-acp", "bin/codex-acp.js"),
        ("gemini", "gemini-cli", "dist/index.js"),
    ] {
        let script = modules.join(package).join(script);
        fs::create_dir_all(script.parent().expect("parent")).expect("package");
        fs::write(&script, "#!/usr/bin/env node").expect("script");
        fs::write(
            modules.join(package).join("package.json"),
            format!(r#"{{"name":"{package}","version":"1.0.0"}}"#),
        )
        .expect("manifest");
        symlink(&script, bin.join(link)).expect("link");
        assert_eq!(
            agent_reach(&bin.join(link)).expect("reach"),
            modules.join(package),
            "{link}"
        );
    }

    // The shape alone is no package: a plain executable under `node_modules/<name>` with no
    // `package.json`, one naming another package, one that is a link to a real manifest (even
    // one naming this very package), one past the size bound, or one that is not JSON reaches
    // only itself.
    let real_manifest = modules.join("gemini-cli/package.json");
    let oversized = format!(
        r#"{{"name":"big","pad":"{}"}}"#,
        "x".repeat(usize::try_from(MAX_PACKAGE_JSON_BYTES).expect("fits"))
    );
    for (package, manifest) in [
        ("spoof", None),
        ("other", Some(r#"{"name":"gemini-cli"}"#.to_owned())),
        ("@scope/wrong", Some(r#"{"name":"wrong"}"#.to_owned())),
        ("linked", Some(String::new())),
        ("linked-match", Some(String::new())),
        ("big", Some(oversized)),
        ("garbage", Some("not json".to_owned())),
    ] {
        let dir = modules.join(package);
        fs::create_dir_all(dir.join("bin")).expect("folder");
        fs::write(dir.join("bin/tool"), "binary").expect("tool");
        fs::write(dir.join("secret.txt"), "the user's").expect("neighbour");
        match (package, manifest) {
            ("linked", _) => {
                symlink(&real_manifest, dir.join("package.json")).expect("manifest link");
                let linked: serde_json::Value =
                    serde_json::from_slice(&fs::read(dir.join("package.json")).expect("read"))
                        .expect("json");
                assert_eq!(
                    linked["name"], "gemini-cli",
                    "the link leads to a real manifest"
                );
            }
            ("linked-match", _) => {
                // The link leads outside the folder, to a manifest whose name matches it.
                let elsewhere = root.join("elsewhere.json");
                fs::write(&elsewhere, r#"{"name":"linked-match"}"#).expect("outside manifest");
                symlink(&elsewhere, dir.join("package.json")).expect("manifest link");
            }
            (_, Some(manifest)) => fs::write(dir.join("package.json"), manifest).expect("manifest"),
            (_, None) => {}
        }
        assert_eq!(
            agent_reach(&dir.join("bin/tool")).expect("reach"),
            dir.join("bin/tool"),
            "{package}"
        );
    }
    // A real scoped package still reaches its folder from a nested executable.
    let scoped = modules.join("@scope/right");
    fs::create_dir_all(scoped.join("bin")).expect("folder");
    fs::write(scoped.join("bin/tool"), "binary").expect("tool");
    fs::write(scoped.join("package.json"), r#"{"name":"@scope/right"}"#).expect("manifest");
    assert_eq!(
        agent_reach(&scoped.join("bin/tool")).expect("reach"),
        scoped
    );

    // `node_modules/.bin` holds only links: a file there is no package.
    let dot_bin = modules.join(".bin");
    fs::create_dir_all(&dot_bin).expect(".bin");
    fs::write(dot_bin.join("tool"), "binary").expect("tool");
    assert_eq!(
        agent_reach(&dot_bin.join("tool")).expect("reach"),
        dot_bin.join("tool")
    );
    assert!(agent_reach(&bin.join("absent")).is_err());
}
