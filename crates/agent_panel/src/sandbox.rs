//! OS sandbox wraps for an agent run: a `sandbox-exec` (SBPL) profile on macOS and a
//! `bwrap` argv on Linux. Design and the per-agent tables come from spike S2
//! (`docs/specs/agentnotes/spikes/S2.md`, "Findings that change the design").
//!
//! The agent runs on the user's real config folder, because that is how it is
//! authenticated. The top of that folder is read-only; writes reach only the agent's
//! state paths, and a fixed list of names stays denied even inside those.
//!
//! All paths in a [`SandboxSpec`] must be absolute and canonical (no symlinked
//! components): macOS matches rules against resolved paths, so a non-canonical path
//! only fails closed, but it will not grant what the caller meant.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentId {
    Claude,
    Codex,
    Gemini,
    Pi,
}

/// A write grant inside the agent's config folder, relative to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatePath {
    /// A directory, writable with everything below it.
    Dir(&'static str),
    /// One file (state or credential).
    File(&'static str),
    /// Top-level files whose name matches a `*` glob.
    Glob(&'static str),
}

/// What an agent may touch in its config folder.
#[derive(Debug)]
pub struct AgentConfig {
    pub agent: AgentId,
    /// The folder's default name under home. Used to refuse links into another
    /// agent's config (also its `<name>-*` variants).
    pub default_dir: &'static str,
    pub state_writes: &'static [StatePath],
    /// Fixed top-level names whose link targets may be granted read. The folder
    /// is never listed for links.
    pub link_names: &'static [&'static str],
    /// Reads `~/Library/Keychains` on macOS: Claude keeps its login in the Keychain.
    pub keychain_read: bool,
}

use StatePath::{Dir, File, Glob};

/// Per-agent table, from S2's config-writes table. Indexed by `AgentId as usize`.
pub static AGENT_CONFIGS: [AgentConfig; 4] = [
    AgentConfig {
        agent: AgentId::Claude,
        default_dir: ".claude",
        state_writes: &[
            Dir("projects"),
            Dir("sessions"),
            Dir("session-env"),
            Dir("shell-snapshots"),
            Dir("cache"),
            Dir("backups"),
            Dir("todos"),
            Dir("statsig"),
            File(".credentials.json"),
        ],
        link_names: &["settings.json"],
        keychain_read: true,
    },
    AgentConfig {
        agent: AgentId::Codex,
        default_dir: ".codex",
        state_writes: &[
            Dir("sessions"),
            Dir("log"),
            Dir("cache"),
            Dir("mcp-oauth-locks"),
            File("installation_id"),
            File("models_cache.json"),
            Glob("goals_*.sqlite*"),
            Glob("logs_*.sqlite*"),
            Glob("memories_*.sqlite*"),
            Glob("state_*.sqlite*"),
            File("auth.json"),
        ],
        link_names: &["config.toml", "agents"],
        keychain_read: false,
    },
    AgentConfig {
        agent: AgentId::Gemini,
        default_dir: ".gemini",
        state_writes: &[
            File("installation_id"),
            File("projects.json"),
            Dir("tmp"),
            Dir("history"),
            File("oauth_creds.json"),
        ],
        link_names: &[],
        keychain_read: false,
    },
    AgentConfig {
        agent: AgentId::Pi,
        default_dir: ".pi",
        state_writes: &[Dir("sessions"), File("auth.json")],
        link_names: &[],
        keychain_read: false,
    },
];

/// Names always denied for writing anywhere under the config folder, even inside a
/// state path (`*` globs; a match also covers everything below it).
pub const DENY_WRITES: &[&str] = &[
    "settings*.json",
    "hooks*",
    "plugins",
    // MCP servers live in .claude.json, config.toml and settings.json (denied above);
    // `mcp*.json` covers stray files without blocking Codex's `mcp-oauth-locks/` state.
    "mcp*.json",
    "config.toml",
    "AGENTS.md",
    "CLAUDE.md",
    ".claude.json",
];

/// Names masked from reading: the user's standing instructions must not ride along.
pub const MASKED_READS: &[&str] = &["AGENTS.md", "CLAUDE.md"];

/// Home folders a link target may never point into.
const SENSITIVE_HOME_DIRS: &[&str] = &[
    ".ssh",
    ".gnupg",
    ".aws",
    ".config",
    "Library",
    "Documents",
    "Desktop",
];

impl AgentId {
    pub fn config(self) -> &'static AgentConfig {
        &AGENT_CONFIGS[self as usize]
    }
}

#[derive(Debug, Clone)]
pub struct SandboxSpec {
    pub home: PathBuf,
    pub snapshot: PathBuf,
    /// Read-write in Editar, read-only in Perguntar.
    pub snapshot_writable: bool,
    pub run_tmp: PathBuf,
    pub agent_dir: PathBuf,
    pub node_dir: PathBuf,
    pub agent: AgentId,
    pub config_dir: PathBuf,
    /// The only roots a config link target may resolve under. Home is not implied.
    pub link_allow_roots: Vec<PathBuf>,
    pub extra_read: Vec<PathBuf>,
}

#[derive(Debug, thiserror::Error)]
pub enum SandboxError {
    #[error("{field} is not an absolute path: {path:?}")]
    NotAbsolute { field: &'static str, path: PathBuf },
    #[error("{field} is not UTF-8 or contains a quote, backslash or control character: {path:?}")]
    UnsafeChar { field: &'static str, path: PathBuf },
    #[error("{field} equals or contains the home folder")]
    ContainsHome { field: &'static str },
    #[error("a link allow root equals or contains the home folder: {path:?}")]
    AllowRootContainsHome { path: PathBuf },
    #[error("{field} overlaps the agent config folder")]
    OverlapsConfig { field: &'static str },
    #[error("config link {name} points outside every allowed root: {target:?}")]
    LinkOutsideRoots { name: &'static str, target: PathBuf },
    #[error("config link {name} points into a protected folder: {target:?}")]
    LinkSensitive { name: &'static str, target: PathBuf },
    #[error("{path:?}: {source}")]
    Io { path: PathBuf, source: io::Error },
}

fn io_err(path: &Path) -> impl FnOnce(io::Error) -> SandboxError + '_ {
    move |source| SandboxError::Io {
        path: path.to_path_buf(),
        source,
    }
}

/// Characters that would break an SBPL string literal or a line-based argv.
fn check_chars(field: &'static str, path: &Path) -> Result<(), SandboxError> {
    let ok = path
        .to_str()
        .is_some_and(|s| !s.chars().any(|c| c == '"' || c == '\\' || c.is_control()));
    if ok {
        Ok(())
    } else {
        Err(SandboxError::UnsafeChar {
            field,
            path: path.to_path_buf(),
        })
    }
}

/// Path components as compared on this OS: APFS (the macOS default) is
/// case-insensitive, so `~/.SSH` is `~/.ssh`.
fn keys(path: &Path) -> Vec<String> {
    path.components()
        .map(|c| {
            let s = c.as_os_str().to_string_lossy();
            if cfg!(target_os = "macos") {
                s.to_lowercase()
            } else {
                s.into_owned()
            }
        })
        .collect()
}

/// `child` equals `root` or lies below it.
fn is_within(child: &Path, root: &Path) -> bool {
    keys(child).starts_with(&keys(root))
}

fn strictly_under(child: &Path, root: &Path) -> bool {
    let (c, r) = (keys(child), keys(root));
    c.len() > r.len() && c.starts_with(&r)
}

impl SandboxSpec {
    /// Checks every path once; the builders call it before anything else.
    pub fn validate(&self) -> Result<(), SandboxError> {
        let named = [
            ("home", &self.home),
            ("snapshot", &self.snapshot),
            ("run_tmp", &self.run_tmp),
            ("agent_dir", &self.agent_dir),
            ("node_dir", &self.node_dir),
            ("config_dir", &self.config_dir),
        ];
        let lists = self
            .link_allow_roots
            .iter()
            .map(|p| ("link_allow_roots", p))
            .chain(self.extra_read.iter().map(|p| ("extra_read", p)));
        for (field, path) in named.into_iter().chain(lists) {
            if !path.is_absolute() {
                return Err(SandboxError::NotAbsolute {
                    field,
                    path: path.clone(),
                });
            }
            check_chars(field, path)?;
        }
        for (field, path) in [
            ("snapshot", &self.snapshot),
            ("run_tmp", &self.run_tmp),
            ("config_dir", &self.config_dir),
        ] {
            if is_within(&self.home, path) {
                return Err(SandboxError::ContainsHome { field });
            }
        }
        // An allow root as wide as home would let a planted link reach any folder the
        // sensitive-folder list forgets.
        if let Some(root) = self
            .link_allow_roots
            .iter()
            .find(|r| is_within(&self.home, r))
        {
            return Err(SandboxError::AllowRootContainsHome { path: root.clone() });
        }
        // A writable snapshot or temp folder over the config folder would undo the
        // config write rules.
        for (field, path) in [("snapshot", &self.snapshot), ("run_tmp", &self.run_tmp)] {
            if is_within(path, &self.config_dir) || is_within(&self.config_dir, path) {
                return Err(SandboxError::OverlapsConfig { field });
            }
        }
        Ok(())
    }
}

/// Resolves the agent's fixed link names in its config folder to the targets that
/// may be granted read. Absent names, non-links and dangling links are skipped. A
/// target that is not strictly under a `link_allow_roots` entry, or that lies in a
/// protected home folder or another agent's config, is an error.
pub fn resolve_links(spec: &SandboxSpec) -> Result<Vec<PathBuf>, SandboxError> {
    spec.validate()?;
    resolve_links_checked(spec)
}

pub(crate) fn resolve_links_checked(spec: &SandboxSpec) -> Result<Vec<PathBuf>, SandboxError> {
    let config = spec.agent.config();
    if config.link_names.is_empty() {
        return Ok(Vec::new());
    }
    let home = fs::canonicalize(&spec.home).unwrap_or_else(|_| spec.home.clone());
    let mut roots = Vec::new();
    for root in &spec.link_allow_roots {
        match fs::canonicalize(root) {
            Ok(r) => roots.push(r),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(io_err(root)(e)),
        }
    }
    let mut targets: Vec<PathBuf> = Vec::new();
    for &name in config.link_names {
        let link = spec.config_dir.join(name);
        match fs::symlink_metadata(&link) {
            Ok(m) if m.file_type().is_symlink() => {}
            Ok(_) => continue,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(io_err(&link)(e)),
        }
        let target = match fs::canonicalize(&link) {
            Ok(t) => t,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(io_err(&link)(e)),
        };
        check_chars("link target", &target)?;
        if !roots.iter().any(|r| strictly_under(&target, r)) {
            return Err(SandboxError::LinkOutsideRoots { name, target });
        }
        if is_sensitive(&target, &home, spec.agent) {
            return Err(SandboxError::LinkSensitive { name, target });
        }
        if !targets.contains(&target) {
            targets.push(target);
        }
    }
    Ok(targets)
}

fn is_sensitive(target: &Path, home: &Path, agent: AgentId) -> bool {
    if SENSITIVE_HOME_DIRS
        .iter()
        .any(|d| is_within(target, &home.join(d)))
    {
        return true;
    }
    if !strictly_under(target, home) {
        return false;
    }
    let first = &keys(target)[keys(home).len()];
    AGENT_CONFIGS.iter().filter(|c| c.agent != agent).any(|c| {
        let dir = keys(Path::new(c.default_dir)).concat();
        *first == dir || first.starts_with(&format!("{dir}-"))
    })
}

/// Creates the agent's missing state directories (only directories, never files),
/// because bwrap needs an existing source to bind. Call before [`linux_argv`].
/// Returns the directories it created.
pub fn ensure_state_dirs(spec: &SandboxSpec) -> Result<Vec<PathBuf>, SandboxError> {
    spec.validate()?;
    let mut created = Vec::new();
    for state in spec.agent.config().state_writes {
        let Dir(name) = state else { continue };
        let path = spec.config_dir.join(name);
        match fs::symlink_metadata(&path) {
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                fs::create_dir(&path).map_err(io_err(&path))?;
                created.push(path);
            }
            Err(e) => return Err(io_err(&path)(e)),
        }
    }
    Ok(created)
}

// ---- macOS ----

fn lit(path: &Path) -> String {
    // validate() guarantees UTF-8 with no quote, backslash or control character.
    format!("\"{}\"", path.to_string_lossy())
}

fn subpath(path: &Path) -> String {
    format!("(subpath {})", lit(path))
}

fn literal(path: &Path) -> String {
    format!("(literal {})", lit(path))
}

fn regex_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if ".+*?()[]{}|^$".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// A `*` glob for one path component as regex. On macOS letters match either case,
/// because a new file keeps the case it was created with and APFS treats both as the
/// same name.
fn glob_regex(glob: &str) -> String {
    let mut out = String::new();
    for c in glob.chars() {
        if c == '*' {
            out.push_str("[^/]*");
        } else if cfg!(target_os = "macos") && c.is_ascii_alphabetic() {
            out.push('[');
            out.push(c.to_ascii_lowercase());
            out.push(c.to_ascii_uppercase());
            out.push(']');
        } else {
            out.push_str(&regex_escape(&c.to_string()));
        }
    }
    out
}

/// Matches `name` at any depth under `base`, and everything below it.
pub(crate) fn name_rule(base: &Path, name: &str) -> String {
    format!(
        "(regex #\"^{}/(.*/)?{}(/.*)?$\")",
        regex_escape(&base.to_string_lossy()),
        glob_regex(name)
    )
}

fn state_rule(config_dir: &Path, state: StatePath) -> String {
    match state {
        Dir(name) => subpath(&config_dir.join(name)),
        File(name) => literal(&config_dir.join(name)),
        Glob(glob) => {
            let pattern = regex_escape(glob).replace("\\*", "[^/]*");
            format!(
                "(regex #\"^{}/{}$\")",
                regex_escape(&config_dir.to_string_lossy()),
                pattern
            )
        }
    }
}

const MAC_SYSTEM_READS: &str = "(subpath \"/System\") (subpath \"/usr\") (subpath \"/bin\") (subpath \"/sbin\")
  (subpath \"/Library/Frameworks\") (subpath \"/Library/Apple\") (subpath \"/Library/Preferences\")
  (literal \"/\") (subpath \"/private/etc\") (subpath \"/private/var/select\") (subpath \"/private/var/db/timezone\")
  (subpath \"/dev\")";

const MAC_TAIL: &str = "(allow file-ioctl (subpath \"/dev\"))
(allow network*)
(allow system-socket)
(allow mach-lookup
  (global-name \"com.apple.trustd.agent\") (global-name \"com.apple.trustd\")
  (global-name \"com.apple.SecurityServer\") (global-name \"com.apple.securityd.xpc\")
  (global-name \"com.apple.dnssd.service\") (global-name \"com.apple.system.opendirectoryd.libinfo\")
  (global-name \"com.apple.system.notification_center\") (global-name \"com.apple.logd\")
  (global-name \"com.apple.cfprefsd.daemon\") (global-name \"com.apple.cfprefsd.agent\")
  (global-name \"com.apple.FSEvents\")
  (global-name \"com.apple.system.DirectoryService.libinfo_v1\"))
(allow ipc-posix-shm*)
(allow sysctl-read)
(allow process-info* (target same-sandbox))
(allow signal (target same-sandbox))
(allow user-preference-read)
";

/// The SBPL profile for `sandbox-exec -f <profile> <agent command>`. Every allow
/// comes first and every deny last: in SBPL the later rule wins.
pub fn macos_profile(spec: &SandboxSpec) -> Result<String, SandboxError> {
    spec.validate()?;
    let links = resolve_links_checked(spec)?;
    let cfg = &spec.config_dir;
    let mut p = String::from("(version 1)\n(deny default)\n(allow process-fork)\n");
    p += &format!(
        "(allow process-exec (subpath \"/System\") (subpath \"/usr\") (subpath \"/bin\") (subpath \"/sbin\") {} {})\n",
        subpath(&spec.agent_dir),
        subpath(&spec.node_dir)
    );
    // Node stats every folder on its module search path and fails on EPERM; metadata
    // shows that a path exists and its size and times, never a listing or contents.
    p += "(allow file-read-metadata)\n";
    p += &format!(
        "(allow file-read*\n  {MAC_SYSTEM_READS}\n  {} {} {} {} {})\n",
        subpath(&spec.agent_dir),
        subpath(&spec.node_dir),
        subpath(&spec.snapshot),
        subpath(cfg),
        subpath(&spec.run_tmp),
    );
    if spec.agent.config().keychain_read {
        p += &format!(
            "(allow file-read* {} {})\n",
            subpath(&spec.home.join("Library/Keychains")),
            literal(
                &spec
                    .home
                    .join("Library/Preferences/com.apple.security.plist")
            ),
        );
    }
    for target in &links {
        let rule = if target.is_dir() {
            subpath(target)
        } else {
            literal(target)
        };
        p += &format!("(allow file-read* {rule})\n");
    }
    for path in &spec.extra_read {
        p += &format!("(allow file-read* {})\n", subpath(path));
    }
    p += &format!(
        "(allow file-write* {} (literal \"/dev/null\") (literal \"/dev/tty\") (regex #\"^/dev/ttys[0-9]+$\"))\n",
        subpath(&spec.run_tmp)
    );
    if spec.snapshot_writable {
        p += &format!("(allow file-write* {})\n", subpath(&spec.snapshot));
    }
    for &state in spec.agent.config().state_writes {
        p += &format!("(allow file-write* {})\n", state_rule(cfg, state));
    }
    p += MAC_TAIL;
    // Denies after every allow.
    // A hard link reaches a denied file under an allowed name; programs started through
    // LaunchServices or launchd run outside the sandbox.
    p += "(deny file-link)\n";
    p += "(deny process-exec (literal \"/usr/bin/open\") (literal \"/bin/launchctl\") (literal \"/usr/bin/osascript\"))\n";
    let mask_bases = std::iter::once(cfg.as_path())
        .chain(links.iter().filter(|t| t.is_dir()).map(PathBuf::as_path));
    for base in mask_bases {
        for name in MASKED_READS {
            p += &format!("(deny file-read* {})\n", name_rule(base, name));
        }
    }
    for name in DENY_WRITES {
        p += &format!("(deny file-write* {})\n", name_rule(cfg, name));
    }
    Ok(p)
}

// ---- Linux ----

/// `*`-only glob match on one file name.
pub(crate) fn glob_match(glob: &str, name: &str) -> bool {
    match glob.split_once('*') {
        None => glob == name,
        Some((head, rest)) => {
            let Some(name) = name.strip_prefix(head) else {
                return false;
            };
            (0..=name.len())
                .filter(|&i| name.is_char_boundary(i))
                .any(|i| glob_match(rest, &name[i..]))
        }
    }
}

fn is_real(path: &Path, want_dir: bool) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| {
        if want_dir {
            m.file_type().is_dir()
        } else {
            m.file_type().is_file()
        }
    })
}

/// The `bwrap` argv (program first) up to and including `--chdir <snapshot>`; the
/// caller appends the agent command.
///
/// bwrap needs an existing source for every bind, so only state paths present on
/// disk are bound, and never through a symlink: call [`ensure_state_dirs`] first.
/// State files (credentials, globbed sqlite files) are bound only when they already
/// exist; the config top stays read-only, so new top-level files cannot be created.
/// Unlike macOS, names in [`DENY_WRITES`] are not enforced inside a bound state
/// directory; only [`MASKED_READS`] at the top of the config folder and of linked
/// folders are masked.
pub fn linux_argv(spec: &SandboxSpec) -> Result<Vec<OsString>, SandboxError> {
    spec.validate()?;
    let links = resolve_links_checked(spec)?;
    let cfg = &spec.config_dir;
    let mut a: Vec<OsString> = Vec::new();
    let mut push = |args: &[&dyn AsRef<std::ffi::OsStr>]| {
        a.extend(args.iter().map(|s| s.as_ref().to_os_string()));
    };
    push(&[
        &"bwrap",
        &"--unshare-all",
        &"--share-net",
        &"--die-with-parent",
        &"--new-session",
    ]);
    push(&[
        &"--ro-bind",
        &"/usr",
        &"/usr",
        &"--symlink",
        &"usr/lib",
        &"/lib",
        &"--symlink",
        &"usr/lib",
        &"/lib64",
        &"--symlink",
        &"usr/bin",
        &"/bin",
        &"--symlink",
        &"usr/bin",
        &"/sbin",
    ]);
    push(&[
        &"--ro-bind",
        &"/etc",
        &"/etc",
        &"--proc",
        &"/proc",
        &"--dev",
        &"/dev",
        &"--tmpfs",
        &"/tmp",
    ]);
    let resolve = Path::new("/run/systemd/resolve");
    if resolve.is_dir() {
        push(&[&"--ro-bind", &resolve, &resolve]);
    }
    push(&[&"--tmpfs", &spec.home]);
    push(&[&"--ro-bind", &spec.agent_dir, &spec.agent_dir]);
    push(&[&"--ro-bind", &spec.node_dir, &spec.node_dir]);
    push(&[&"--ro-bind", cfg, cfg]);
    let mut top_names: Option<Vec<String>> = None;
    for &state in spec.agent.config().state_writes {
        let paths = match state {
            Dir(name) => vec![cfg.join(name)]
                .into_iter()
                .filter(|p| is_real(p, true))
                .collect(),
            File(name) => vec![cfg.join(name)]
                .into_iter()
                .filter(|p| is_real(p, false))
                .collect(),
            Glob(glob) => {
                if top_names.is_none() {
                    let mut names = Vec::new();
                    for entry in fs::read_dir(cfg).map_err(io_err(cfg))? {
                        let entry = entry.map_err(io_err(cfg))?;
                        if let Some(n) = entry.file_name().to_str() {
                            names.push(n.to_owned());
                        }
                    }
                    names.sort();
                    top_names = Some(names);
                }
                top_names
                    .iter()
                    .flatten()
                    .filter(|n| glob_match(glob, n))
                    .map(|n| cfg.join(n))
                    .filter(|p| is_real(p, false))
                    .collect::<Vec<_>>()
            }
        };
        for path in paths {
            check_chars("state path", &path)?;
            push(&[&"--bind", &path, &path]);
        }
    }
    for target in &links {
        push(&[&"--ro-bind", target, target]);
    }
    for path in &spec.extra_read {
        push(&[&"--ro-bind", path, path]);
    }
    // Masks go after the binds they cover. A masked name that is itself a link is
    // masked at its target when that target is visible in the sandbox.
    let visible: Vec<&Path> = std::iter::once(cfg.as_path())
        .chain(links.iter().map(PathBuf::as_path))
        .chain(spec.extra_read.iter().map(PathBuf::as_path))
        .collect();
    let mut masked: Vec<PathBuf> = Vec::new();
    for base in std::iter::once(cfg.as_path())
        .chain(links.iter().filter(|t| t.is_dir()).map(PathBuf::as_path))
    {
        for name in MASKED_READS {
            let path = base.join(name);
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            let real = if meta.file_type().is_symlink() {
                match fs::canonicalize(&path) {
                    Ok(t) if visible.iter().any(|v| is_within(&t, v)) => t,
                    _ => continue,
                }
            } else {
                path
            };
            if real.is_file() && !masked.contains(&real) {
                check_chars("masked path", &real)?;
                push(&[&"--ro-bind", &"/dev/null", &real]);
                masked.push(real);
            }
        }
    }
    push(&[&"--bind", &spec.run_tmp, &spec.run_tmp]);
    let snap_bind = if spec.snapshot_writable {
        "--bind"
    } else {
        "--ro-bind"
    };
    push(&[&snap_bind, &spec.snapshot, &spec.snapshot]);
    push(&[&"--chdir", &spec.snapshot]);
    Ok(a)
}
