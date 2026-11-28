use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use crate::policy::{Decision, Mode, OptionKind, PermOption, ToolKind, decide, pick_option};
use crate::sandbox::{
    AGENT_CONFIGS, AgentHome, AgentId, DENY_WRITES, HomeLock, SandboxError, SandboxSpec, StatePath,
    agents_root, is_kept_env, linux_argv, macos_profile, wrap,
};

// ---- policy ----

#[test]
fn decide_covers_every_kind_in_both_modes() {
    use Decision::{Allow, AskUser, Deny};
    let rows: [(Option<ToolKind>, Decision, Decision); 11] = [
        (Some(ToolKind::Read), Allow, Allow),
        (Some(ToolKind::Search), Allow, Allow),
        (Some(ToolKind::Think), Allow, Allow),
        (Some(ToolKind::Edit), Deny, Allow),
        (Some(ToolKind::Delete), Deny, Allow),
        (Some(ToolKind::Move), Deny, Allow),
        (Some(ToolKind::Execute), AskUser, AskUser),
        (Some(ToolKind::Fetch), AskUser, AskUser),
        (Some(ToolKind::Other), AskUser, AskUser),
        (None, AskUser, AskUser),
        (Some(ToolKind::SwitchMode), Deny, Deny),
    ];
    for (kind, perguntar, editar) in rows {
        assert_eq!(
            decide(Mode::Perguntar, kind),
            perguntar,
            "{kind:?} in Perguntar"
        );
        assert_eq!(decide(Mode::Editar, kind), editar, "{kind:?} in Editar");
    }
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
fn profile_reads_nothing_of_home_but_the_keychain() {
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
        let keychain = [
            format!("{home}/Library/Keychains"),
            format!("{home}/Library/Preferences/com.apple.security.plist"),
        ];
        if agent == AgentId::Claude {
            assert_eq!(
                under_home,
                keychain.iter().map(String::as_str).collect::<Vec<_>>()
            );
        } else {
            assert!(under_home.is_empty(), "{under_home:?}");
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
    fn plain_edits_and_deletions_are_not_flagged() {
        assert_eq!(f(Some("# a\n"), Some("# a\nmais texto\n")), []);
        assert_eq!(f(Some("veja https://a.example\n"), None), []);
        assert_eq!(f(None, Some("nota nova, 2 < 3 e [[Outra nota]]\n")), []);
        // Entities render as text, never as a tag.
        assert_eq!(f(None, Some("&lt;script&gt;\n")), []);
    }

    #[test]
    fn an_added_link_is_flagged_whatever_its_spelling() {
        let old = "ver [doc](https://a.example/x)\n";
        assert_eq!(added(old, "outra linha"), []);
        for line in [
            "[clique](https://evil.example)",
            "WWW.evil.example",
            "texto https://evil.example/p solto",
            "[x](javascript:alert(1))",
            "[x](jav&#x61;script:alert(1))",
            "[x](relativo/evil)",
            "![](data:text/html;base64,AA)",
            "<file:///etc/passwd>",
            "<mailto:a@b.example>",
            "[[https://evil.example]]",
            // The same link twice: the second copy is new.
            "ver [doc](https://a.example/x)",
        ] {
            assert_eq!(added(old, line), [Flag::Url], "{line}");
        }
        assert_eq!(
            added("[x]\n", "\n[x]: https://evil.example"),
            [Flag::Url],
            "reference definition"
        );
        assert_eq!(
            f(Some(old), Some("ver [doc](https://a.example/y)\n")),
            [Flag::Url]
        );
    }

    #[test]
    fn added_html_is_flagged_by_its_whole_text() {
        for line in [
            "<script>x</script>",
            "<IMG src=x onerror=y>",
            "</div>",
            "<!-- oculto -->",
            "<details-x>",
            "`<script>` em codigo",
        ] {
            assert_eq!(added("a\n", line), [Flag::Html], "{line}");
        }
        let img = "<img src=ok>\n";
        // Text before or after a tag belongs to it.
        assert_eq!(f(Some(img), Some(&format!("texto\n{img}"))), [Flag::Html]);
        assert_eq!(added(img, "texto"), [Flag::Html]);
        // Deleting the wrapper that kept a tag inert makes it live.
        let live = "<img src=x onerror=y>\n";
        for wrapper in ["<!-- ", "<textarea>", "```\n", "    "] {
            let old = format!("{wrapper}{live}");
            assert_eq!(f(Some(&old), Some(live)), [Flag::Html], "{wrapper:?}");
        }
        // Removing a repeated stretch keeps every local window of the text.
        assert_eq!(
            f(
                Some("<b><textarea><b><img src=x onerror=y>\n"),
                Some("<b><img src=x onerror=y>\n")
            ),
            [Flag::Html]
        );
        // Any change anywhere in a file with a tag, and none in an unchanged one.
        assert_eq!(f(Some(img), Some(&img.replace('\n', " \n"))), [Flag::Html]);
        assert_eq!(f(Some(img), Some(img)), []);
        assert_eq!(f(Some("a <b> c\n"), Some("a c\n")), []);
        assert_eq!(added(img, "<img src=x onerror=y>"), [Flag::Html]);
        assert_eq!(f(Some(img), Some("<img src=ok onerror=y>\n")), [Flag::Html]);
        assert_eq!(added("<br>\n", "<br>"), [Flag::Html], "a second copy");
        assert_eq!(
            f(None, Some("<a href=\"https://x.example\">")),
            [Flag::Url, Flag::Html]
        );
    }

    #[test]
    fn a_changed_construct_is_flagged_where_a_naive_scan_would_miss_it() {
        // A false end tag inside a script body, and a quote outside any attribute value.
        let body = "<script>a</scriptx>b</script>\n";
        assert_eq!(
            f(Some(body), Some("<script>a</scriptx>evil</script>\n")),
            [Flag::Html]
        );
        assert_eq!(
            f(Some("<a b'c>t\n"), Some("<a b'c onerror=y>t\n")),
            [Flag::Html]
        );
        assert_eq!(
            f(
                Some("<img alt=\"<b\">\n"),
                Some("<img alt=\"<b\" onerror=x>\n")
            ),
            [Flag::Html]
        );
        // A `>` in a quoted value does not end the tag.
        let alt = "<img alt=\">\">\n";
        assert_eq!(
            f(Some(alt), Some("<img alt=\">\" onerror=x>\n")),
            [Flag::Html]
        );
        // A kept script with new content.
        let script = "<script>ok()</script>\n";
        assert_eq!(f(Some(script), Some(script)), []);
        assert_eq!(
            f(Some(script), Some("<script>evil()</script>\n")),
            [Flag::Html]
        );
        assert_eq!(
            f(Some("<!-- a -->\n"), Some("<!-- a b -->\n")),
            [Flag::Html]
        );
        // A path differing only in case is another link.
        assert_eq!(
            f(Some("https://a.example/x\n"), Some("https://a.example/X\n")),
            [Flag::Url]
        );
        // Two inert copies become one clickable link: the raw count drops, the rendered grows.
        assert_eq!(
            f(
                Some("`https://evil.example` `https://evil.example`\n"),
                Some("[x](https://evil.example)\n")
            ),
            [Flag::Url]
        );
        // A bare URL or `www.` token whose code fence, indent or backticks are removed.
        for (old, new) in [
            ("```\nhttps://evil.example\n```\n", "https://evil.example\n"),
            ("```\nwww.evil.example\n```\n", "www.evil.example\n"),
            ("    https://evil.example\n", "https://evil.example\n"),
            ("`www.evil.example`\n", "www.evil.example\n"),
        ] {
            assert_eq!(f(Some(old), Some(new)), [Flag::Url], "{old:?}");
        }
        // Inert text in code turned into a clickable link.
        assert_eq!(
            f(
                Some("`https://evil.example`\n"),
                Some("[x](https://evil.example)\n")
            ),
            [Flag::Url]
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
