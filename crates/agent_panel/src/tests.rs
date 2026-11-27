use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use crate::policy::{Decision, Mode, OptionKind, PermOption, ToolKind, decide, pick_option};
use crate::sandbox::{
    AGENT_CONFIGS, AgentId, DENY_WRITES, SandboxError, SandboxSpec, ensure_state_dirs, linux_argv,
    macos_profile, resolve_links, resolve_links_checked,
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
    root: PathBuf,
    spec: SandboxSpec,
}

fn fixture(agent: AgentId, snapshot_writable: bool) -> Fixture {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = fs::canonicalize(tmp.path()).expect("canonical tempdir");
    let home = root.join("home");
    let config_dir = home.join(agent.config().default_dir);
    let spec = SandboxSpec {
        snapshot: root.join("run/snapshot"),
        snapshot_writable,
        run_tmp: root.join("run/tmp"),
        agent_dir: root.join("agent"),
        node_dir: root.join("node"),
        agent,
        config_dir,
        link_allow_roots: vec![home.join("shared")],
        extra_read: Vec::new(),
        home,
    };
    for dir in [
        &spec.snapshot,
        &spec.run_tmp,
        &spec.agent_dir,
        &spec.node_dir,
        &spec.config_dir,
        &spec.home.join("shared"),
    ] {
        fs::create_dir_all(dir).expect("create fixture dir");
    }
    Fixture {
        _tmp: tmp,
        root,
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
    let mut f = fixture(AgentId::Claude, false);
    f.spec.link_allow_roots = vec![PathBuf::from("shared")];
    assert!(matches!(
        f.spec.validate(),
        Err(SandboxError::NotAbsolute {
            field: "link_allow_roots",
            ..
        })
    ));
}

#[test]
fn snapshot_or_run_tmp_containing_home_is_refused() {
    let mut f = fixture(AgentId::Claude, false);
    f.spec.snapshot = f.spec.home.clone();
    assert!(matches!(
        f.spec.validate(),
        Err(SandboxError::ContainsHome { field: "snapshot" })
    ));
    let mut f = fixture(AgentId::Claude, false);
    f.spec.run_tmp = f.root.clone();
    assert!(matches!(
        f.spec.validate(),
        Err(SandboxError::ContainsHome { field: "run_tmp" })
    ));
}

#[test]
fn snapshot_inside_config_dir_is_refused() {
    let mut f = fixture(AgentId::Claude, true);
    f.spec.snapshot = f.spec.config_dir.join("projects");
    assert!(matches!(
        f.spec.validate(),
        Err(SandboxError::OverlapsConfig { field: "snapshot" })
    ));
}

#[test]
fn valid_fixture_passes() {
    fixture(AgentId::Codex, true)
        .spec
        .validate()
        .expect("valid spec");
}

// ---- links ----

#[test]
fn planted_link_not_in_link_names_is_ignored() {
    let f = fixture(AgentId::Claude, false);
    let target = f.spec.home.join("shared/anything");
    write(&target);
    symlink(&target, f.spec.config_dir.join("evil")).expect("symlink");
    symlink(
        f.spec.home.join("Documents"),
        f.spec.config_dir.join("docs"),
    )
    .expect("symlink");
    assert_eq!(
        resolve_links(&f.spec).expect("resolve"),
        Vec::<PathBuf>::new()
    );
}

#[test]
fn link_name_under_allow_root_is_granted() {
    let f = fixture(AgentId::Codex, false);
    let toml = f.spec.home.join("shared/codex/config.toml");
    let agents = f.spec.home.join("shared/codex/agents");
    write(&toml);
    fs::create_dir_all(&agents).expect("mkdir");
    symlink(&toml, f.spec.config_dir.join("config.toml")).expect("symlink");
    symlink(&agents, f.spec.config_dir.join("agents")).expect("symlink");
    assert_eq!(resolve_links(&f.spec).expect("resolve"), vec![toml, agents]);
}

#[test]
fn absent_non_link_and_dangling_names_are_skipped() {
    let f = fixture(AgentId::Codex, false);
    write(&f.spec.config_dir.join("config.toml"));
    symlink(
        f.spec.home.join("shared/missing"),
        f.spec.config_dir.join("agents"),
    )
    .expect("symlink");
    assert_eq!(
        resolve_links(&f.spec).expect("resolve"),
        Vec::<PathBuf>::new()
    );
}

#[test]
fn link_name_pointing_outside_home_is_refused() {
    let f = fixture(AgentId::Claude, false);
    let target = f.root.join("outside/settings.json");
    write(&target);
    symlink(&target, f.spec.config_dir.join("settings.json")).expect("symlink");
    assert!(matches!(
        resolve_links(&f.spec),
        Err(SandboxError::LinkOutsideRoots {
            name: "settings.json",
            ..
        })
    ));
}

#[test]
fn link_under_home_but_outside_every_allow_root_is_refused() {
    let f = fixture(AgentId::Claude, false);
    let target = f.spec.home.join("notes/settings.json");
    write(&target);
    symlink(&target, f.spec.config_dir.join("settings.json")).expect("symlink");
    assert!(matches!(
        resolve_links(&f.spec),
        Err(SandboxError::LinkOutsideRoots { .. })
    ));
}

#[test]
fn link_to_allow_root_itself_is_refused() {
    let f = fixture(AgentId::Codex, false);
    symlink(f.spec.home.join("shared"), f.spec.config_dir.join("agents")).expect("symlink");
    assert!(matches!(
        resolve_links(&f.spec),
        Err(SandboxError::LinkOutsideRoots { .. })
    ));
}

fn assert_sensitive(rel: &str, agent: AgentId, link_name: &str) {
    let mut f = fixture(agent, false);
    // Validation refuses home as a root; past it, the sensitive-folder check still holds.
    f.spec.link_allow_roots = vec![f.spec.home.clone()];
    let target = f.spec.home.join(rel);
    write(&target);
    symlink(&target, f.spec.config_dir.join(link_name)).expect("symlink");
    assert!(
        matches!(
            resolve_links_checked(&f.spec),
            Err(SandboxError::LinkSensitive { .. })
        ),
        "{rel}"
    );
}

#[test]
fn link_into_ssh_is_refused() {
    assert_sensitive(".ssh/x", AgentId::Claude, "settings.json");
}

#[test]
fn link_into_other_protected_home_dirs_is_refused() {
    for rel in [
        ".gnupg/x",
        ".aws/x",
        ".config/x",
        "Library/x",
        "Documents/x",
        "Desktop/x",
    ] {
        assert_sensitive(rel, AgentId::Claude, "settings.json");
    }
}

#[test]
fn link_into_another_agents_config_is_refused() {
    assert_sensitive(".claude/settings.json", AgentId::Codex, "config.toml");
    assert_sensitive(".claude-work/settings.json", AgentId::Codex, "config.toml");
    assert_sensitive(".codex/config.toml", AgentId::Claude, "settings.json");
}

#[cfg(target_os = "macos")]
#[test]
fn link_into_ssh_case_variant_is_refused_on_macos() {
    assert_sensitive(".SSH/x", AgentId::Claude, "settings.json");
    assert_sensitive("documents/x", AgentId::Claude, "settings.json");
}

#[cfg(target_os = "macos")]
#[test]
fn allow_root_matches_case_insensitively_on_macos() {
    let mut f = fixture(AgentId::Claude, false);
    f.spec.link_allow_roots = vec![f.spec.home.join("SHARED")];
    let target = f.spec.home.join("shared/s.json");
    write(&target);
    symlink(&target, f.spec.config_dir.join("settings.json")).expect("symlink");
    assert_eq!(resolve_links(&f.spec).expect("resolve").len(), 1);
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
    for name in DENY_WRITES {
        let rule = format!(
            "(deny file-write* {})",
            crate::sandbox::name_rule(&f.spec.config_dir, name)
        );
        let at = profile
            .find(&rule)
            .unwrap_or_else(|| panic!("missing {rule}"));
        assert!(at > last_allow, "{rule} comes before an allow");
    }
    for name in ["AGENTS.md", "CLAUDE.md"] {
        let rule = format!(
            "(deny file-read* {})",
            crate::sandbox::name_rule(&f.spec.config_dir, name)
        );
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
fn profile_grants_resolved_links_read() {
    let f = fixture(AgentId::Claude, false);
    let target = f.spec.home.join("shared/settings.json");
    write(&target);
    symlink(&target, f.spec.config_dir.join("settings.json")).expect("symlink");
    let profile = macos_profile(&f.spec).expect("profile");
    assert!(profile.contains(&format!("(allow file-read* (literal {}))", lit(&target))));
}

#[test]
fn profile_build_fails_on_refused_link() {
    let f = fixture(AgentId::Claude, false);
    let target = f.root.join("outside/s.json");
    write(&target);
    symlink(&target, f.spec.config_dir.join("settings.json")).expect("symlink");
    assert!(macos_profile(&f.spec).is_err());
    assert!(linux_argv(&f.spec).is_err());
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
    ensure_state_dirs(&f.spec).expect("state dirs");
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
fn linux_masks_instruction_files_and_skips_symlinked_state() {
    let f = fixture(AgentId::Claude, false);
    write(&f.spec.config_dir.join("AGENTS.md"));
    write(&f.spec.config_dir.join("CLAUDE.md"));
    let elsewhere = f.root.join("elsewhere");
    fs::create_dir_all(&elsewhere).expect("mkdir");
    symlink(&elsewhere, f.spec.config_dir.join("projects")).expect("symlink");
    let argv = linux_argv(&f.spec).expect("argv");
    let ro = binds(&argv, "--ro-bind");
    for name in ["AGENTS.md", "CLAUDE.md"] {
        let p = os(&f.spec.config_dir.join(name));
        assert!(
            ro.contains(&(OsString::from("/dev/null"), p)),
            "{name} masked"
        );
    }
    let projects = os(&f.spec.config_dir.join("projects"));
    assert!(binds(&argv, "--bind").iter().all(|(s, _)| *s != projects));
}

#[test]
fn ensure_state_dirs_creates_only_missing_directories() {
    let f = fixture(AgentId::Claude, false);
    fs::create_dir(f.spec.config_dir.join("projects")).expect("mkdir");
    symlink(f.root.join("elsewhere"), f.spec.config_dir.join("cache")).expect("symlink");
    let created = ensure_state_dirs(&f.spec).expect("ensure");
    let names: Vec<_> = created
        .iter()
        .map(|p| p.file_name().expect("name").to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        names,
        [
            "sessions",
            "session-env",
            "shell-snapshots",
            "backups",
            "todos",
            "statsig"
        ]
    );
    assert!(!f.spec.config_dir.join(".credentials.json").exists());
    assert!(!f.root.join("elsewhere").exists(), "never follows a link");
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

#[test]
fn home_as_link_allow_root_is_refused() {
    let mut f = fixture(AgentId::Codex, false);
    f.spec.link_allow_roots = vec![f.spec.home.clone()];
    assert!(matches!(
        f.spec.validate(),
        Err(SandboxError::AllowRootContainsHome { .. })
    ));
    f.spec.link_allow_roots = vec![f.root.clone()];
    assert!(matches!(
        f.spec.validate(),
        Err(SandboxError::AllowRootContainsHome { .. })
    ));
}
