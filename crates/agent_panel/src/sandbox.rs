//! OS sandbox wraps for an agent run: a `sandbox-exec` (SBPL) profile on macOS and a
//! `bwrap` argv on Linux. Design and the per-agent tables come from spike S2
//! (`docs/specs/agentnotes/spikes/S2.md`, "Findings that change the design").
//!
//! The agent never runs on the user's own config folder: host sessions load files
//! from it (shell snapshots, memory) outside any sandbox. Each agent gets an
//! [`AgentHome`] that the app owns, with its own sign-in. Before every run the home is
//! locked and wiped down to the login and plain session transcripts.
//!
//! All paths in a [`SandboxSpec`] must be absolute and canonical; [`SandboxSpec::validate`]
//! refuses anything else.

use std::ffi::{OsStr, OsString};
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

/// A path inside the agent's config folder, relative to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatePath {
    /// A directory, with everything below it.
    Dir(&'static str),
    /// One file (state or credential).
    File(&'static str),
    /// Top-level files whose name matches a `*` glob.
    Glob(&'static str),
}

/// How the app runs an agent's own sign-in, outside the sandbox: a browser login
/// needs LaunchServices, which the profile denies.
#[derive(Debug)]
pub struct Login {
    pub sign_in: &'static [&'static str],
    pub status: &'static [&'static str],
}

/// What an agent may touch in its config folder.
#[derive(Debug)]
pub struct AgentConfig {
    pub agent: AgentId,
    /// The home's folder name under the agents root.
    pub name: &'static str,
    /// The variable that points the agent at its home.
    pub config_env: &'static str,
    /// The config folder below the home; empty when the variable names it directly.
    pub config_subdir: &'static str,
    /// Writable during a run.
    pub state_writes: &'static [StatePath],
    /// Kept between runs; everything else in the config folder is wiped first.
    pub persist: &'static [StatePath],
    /// Reads `~/Library/Keychains` on macOS. No agent has it: a run that reads the Keychain
    /// can read, through `/usr/bin/security`, every item that trusts that tool, not only its
    /// own login.
    pub keychain_read: bool,
    /// Variables set to the run's temp folder: Claude ignores `TMPDIR` for its own
    /// `/tmp/claude-<uid>` folder unless `CLAUDE_CODE_TMPDIR` names one.
    pub tmp_env: &'static [&'static str],
    /// Admin policy the agent must still read on macOS (outside `/private/etc`, which
    /// is readable already); a run that cannot read it runs without the policy.
    pub policy_reads: &'static [&'static str],
    /// `None` until a non-interactive sign-in is known; such an agent stays parked.
    pub login: Option<Login>,
}

use StatePath::{Dir, File, Glob};

/// Per-agent table, from S2's config-writes table. Indexed by `AgentId as usize`.
pub static AGENT_CONFIGS: [AgentConfig; 4] = [
    AgentConfig {
        agent: AgentId::Claude,
        name: "claude",
        config_env: "CLAUDE_CONFIG_DIR",
        config_subdir: "",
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
        // `.claude.json` is written by the sign-in and denied during runs.
        persist: &[File(".credentials.json"), File(".claude.json")],
        keychain_read: false,
        tmp_env: &["TMPDIR", "CLAUDE_CODE_TMPDIR"],
        policy_reads: &["/Library/Application Support/ClaudeCode"],
        login: Some(Login {
            sign_in: &["auth", "login"],
            status: &["auth", "status"],
        }),
    },
    AgentConfig {
        agent: AgentId::Codex,
        name: "codex",
        config_env: "CODEX_HOME",
        config_subdir: "",
        state_writes: &[
            Dir("sessions"),
            Dir("log"),
            Dir("cache"),
            Dir("mcp-oauth-locks"),
            // `tmp/arg0-<os>/`: the PATH aliases behind its `apply_patch` tool.
            Dir("tmp"),
            File("installation_id"),
            File("models_cache.json"),
            Glob("goals_*.sqlite*"),
            Glob("logs_*.sqlite*"),
            Glob("memories_*.sqlite*"),
            Glob("state_*.sqlite*"),
            File("auth.json"),
        ],
        persist: &[File("auth.json"), File("installation_id"), Dir("sessions")],
        keychain_read: false,
        tmp_env: &["TMPDIR"],
        policy_reads: &[],
        login: Some(Login {
            sign_in: &["login"],
            status: &["login", "status"],
        }),
    },
    AgentConfig {
        agent: AgentId::Gemini,
        name: "gemini",
        // Gemini has no config-folder variable; it reads `~/.gemini`.
        config_env: "HOME",
        config_subdir: ".gemini",
        state_writes: &[
            File("installation_id"),
            File("projects.json"),
            Dir("tmp"),
            Dir("history"),
            File("oauth_creds.json"),
        ],
        persist: &[File("oauth_creds.json"), File("installation_id")],
        keychain_read: false,
        tmp_env: &["TMPDIR"],
        policy_reads: &[],
        login: None,
    },
    AgentConfig {
        agent: AgentId::Pi,
        name: "pi",
        config_env: "PI_CODING_AGENT_DIR",
        config_subdir: "",
        state_writes: &[Dir("sessions"), File("auth.json")],
        persist: &[File("auth.json"), Dir("sessions")],
        keychain_read: false,
        tmp_env: &["TMPDIR"],
        policy_reads: &[],
        login: None,
    },
];

/// Names always denied for writing anywhere under the config folder, even inside a
/// state path (`*` globs; a match also covers everything below it). A run must not
/// give itself hooks, plugins or MCP servers.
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

impl AgentId {
    pub fn config(self) -> &'static AgentConfig {
        &AGENT_CONFIGS[self as usize]
    }
}

/// Where the app keeps its agent homes: Application Support on macOS, the XDG data
/// folder on Linux. A relative `XDG_DATA_HOME` is ignored, as the spec says.
pub fn agents_root(home: &Path, xdg_data_home: Option<&Path>, app: &str) -> PathBuf {
    let base = if cfg!(target_os = "macos") {
        home.join("Library/Application Support")
    } else {
        xdg_data_home
            .filter(|p| p.is_absolute())
            .map_or_else(|| home.join(".local/share"), Path::to_path_buf)
    };
    base.join(app).join("agents")
}

/// One agent's home, owned by the app: `<agents root>/<name>/home`, plus a lock
/// file beside it. The path must stay fixed, because Claude keys its Keychain login
/// to its config folder's path.
#[derive(Debug, Clone)]
pub struct AgentHome {
    pub agent: AgentId,
    root: PathBuf,
}

/// Held for the whole run; a second run of the same agent waits for it.
#[derive(Debug)]
pub struct HomeLock {
    _file: fs::File,
}

impl AgentHome {
    pub fn new(agents_root: &Path, agent: AgentId) -> Self {
        Self {
            agent,
            root: agents_root.join(agent.config().name),
        }
    }

    /// The folder the agent's variable points at.
    pub fn env_dir(&self) -> PathBuf {
        self.root.join("home")
    }

    pub fn config_dir(&self) -> PathBuf {
        let sub = self.agent.config().config_subdir;
        if sub.is_empty() {
            self.env_dir()
        } else {
            self.env_dir().join(sub)
        }
    }

    /// The variable and value to add to the agent's environment, for runs and for
    /// the sign-in alike.
    pub fn env(&self) -> (&'static str, PathBuf) {
        (self.agent.config().config_env, self.env_dir())
    }

    /// The variables a run adds to the agent's environment: its home, and its temp
    /// folder set to `run_tmp`.
    pub fn run_env(&self, run_tmp: &Path) -> Vec<(&'static str, PathBuf)> {
        let mut env = vec![self.env()];
        env.extend(
            self.agent
                .config()
                .tmp_env
                .iter()
                .map(|&var| (var, run_tmp.to_path_buf())),
        );
        env
    }

    /// The whole environment of a run (KTD8), for `Command::env_clear().envs(..)`: from the
    /// login shell's `login` variables only the kept ones ([`is_kept_env`]), then `HOME` set to
    /// `home` and [`AgentHome::run_env`]. A login shell exports tokens and API keys; none of them
    /// reaches an agent, which has the network, nor does a proxy URL with credentials, a
    /// path, a query or a fragment (see `is_plain_proxy`).
    pub fn agent_env(
        &self,
        login: impl IntoIterator<Item = (OsString, OsString)>,
        home: &Path,
        run_tmp: &Path,
    ) -> Vec<(OsString, OsString)> {
        let mut env: Vec<(OsString, OsString)> = login
            .into_iter()
            .filter(|(name, value)| {
                name.to_str().is_some_and(|name| {
                    is_kept_env(name)
                        && (!is_proxy_url_var(name) || value.to_str().is_some_and(is_plain_proxy))
                })
            })
            .collect();
        env.push(("HOME".into(), home.into()));
        env.extend(
            self.run_env(run_tmp)
                .into_iter()
                .map(|(name, value)| (name.into(), value.into())),
        );
        env
    }

    /// Locks the home, then wipes the config folder down to the agent's `persist`
    /// entries and creates its state directories. A persisted name holding the wrong
    /// kind of entry (a link, a folder for a file) is removed too, and so is anything in a
    /// persisted folder named in [`DENY_WRITES`], or a link. Fails with
    /// [`SandboxError::Busy`] while another run holds the lock.
    pub fn prepare(&self) -> Result<HomeLock, SandboxError> {
        let config_dir = self.config_dir();
        // The agent's home, its config and the folders its runs write hold sign-ins, transcripts
        // and logs: each is this user's alone, whatever the folder above it allows.
        run_workspace::create_private_dir(&self.root).map_err(io_err(&self.root))?;
        run_workspace::create_private_dir(&self.env_dir()).map_err(io_err(&self.env_dir()))?;
        run_workspace::create_private_dir(&config_dir).map_err(io_err(&config_dir))?;
        let lock_path = self.root.join("lock");
        let file = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&lock_path)
            .map_err(io_err(&lock_path))?;
        match file.try_lock() {
            Ok(()) => {}
            Err(fs::TryLockError::WouldBlock) => {
                return Err(SandboxError::Busy { agent: self.agent });
            }
            Err(fs::TryLockError::Error(e)) => return Err(io_err(&lock_path)(e)),
        }
        let real_dir = fs::symlink_metadata(&config_dir)
            .map_err(io_err(&config_dir))?
            .file_type()
            .is_dir();
        if !real_dir {
            return Err(SandboxError::Io {
                path: config_dir,
                source: io::Error::other("not a real directory"),
            });
        }
        let config = self.agent.config();
        for entry in fs::read_dir(&config_dir).map_err(io_err(&config_dir))? {
            let entry = entry.map_err(io_err(&config_dir))?;
            let path = entry.path();
            let kind = entry.file_type().map_err(io_err(&path))?;
            let keep = entry.file_name().to_str().is_some_and(|name| {
                config.persist.iter().any(|p| match *p {
                    File(n) => n == name && kind.is_file(),
                    Dir(n) => n == name && kind.is_dir(),
                    Glob(g) => glob_match(g, name) && kind.is_file(),
                })
            });
            if keep {
                continue;
            }
            let removed = if kind.is_dir() {
                fs::remove_dir_all(&path)
            } else {
                fs::remove_file(&path)
            };
            removed.map_err(io_err(&path))?;
        }
        for kept in config.persist {
            if let Dir(name) = kept {
                let path = config_dir.join(name);
                if is_real(&path, true) {
                    strip_kept(&path)?;
                }
            }
        }
        for state in config.state_writes {
            if let Dir(name) = state {
                let path = config_dir.join(name);
                run_workspace::create_private_dir(&path).map_err(io_err(&path))?;
            }
        }
        Ok(HomeLock { _file: file })
    }
}

/// Removes from a kept folder what a run must not carry into the next: anything named in
/// [`DENY_WRITES`] (in any case; a Linux run can write such a file there), links (never
/// followed) and anything that is neither a file nor a folder.
fn strip_kept(dir: &Path) -> Result<(), SandboxError> {
    let mut folders = vec![dir.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).map_err(io_err(&folder))? {
            let entry = entry.map_err(io_err(&folder))?;
            let path = entry.path();
            let kind = entry.file_type().map_err(io_err(&path))?;
            let denied = entry.file_name().to_str().is_none_or(|name| {
                let name = name.to_ascii_lowercase();
                DENY_WRITES
                    .iter()
                    .any(|glob| glob_match(&glob.to_ascii_lowercase(), &name))
            });
            if !denied && kind.is_dir() {
                folders.push(path);
            } else if denied || !kind.is_file() {
                let removed = if kind.is_dir() {
                    fs::remove_dir_all(&path)
                } else {
                    fs::remove_file(&path)
                };
                removed.map_err(io_err(&path))?;
            }
        }
    }
    Ok(())
}

/// Whether a login-shell variable rides into an agent's run (KTD8): the path, locale, time
/// zone, terminal and user, and the proxy and CA settings a network behind a proxy needs.
pub fn is_kept_env(name: &str) -> bool {
    const KEPT: [&str; 10] = [
        "PATH",
        "LANG",
        "TZ",
        "TERM",
        "SHELL",
        "USER",
        "LOGNAME",
        "SSL_CERT_FILE",
        "SSL_CERT_DIR",
        "NODE_EXTRA_CA_CERTS",
    ];
    const PROXY: [&str; 4] = ["HTTP_PROXY", "HTTPS_PROXY", "NO_PROXY", "ALL_PROXY"];
    KEPT.contains(&name)
        || name.starts_with("LC_")
        || PROXY.iter().any(|proxy| name.eq_ignore_ascii_case(proxy))
}

/// `HTTP_PROXY`, `HTTPS_PROXY` or `ALL_PROXY`, any case: a variable that holds a proxy URL.
fn is_proxy_url_var(name: &str) -> bool {
    ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY"]
        .iter()
        .any(|proxy| name.eq_ignore_ascii_case(proxy))
}

/// Whether a proxy variable's value is a bare proxy URL: an `http`, `https` or `socks`
/// scheme, a host, an optional port, and nothing else: no user name or password, no path
/// past `/`, no query and no fragment, any of which can carry a token. A value without a
/// scheme does not count (`user:pass@proxy:1080` would parse with the scheme `user`), nor
/// does one that is no URL at all. The value is kept as it is, never rewritten.
fn is_plain_proxy(value: &str) -> bool {
    // As written, past the scheme, only an authority and an optional `/`: the parser folds
    // `/tok/..` to `/` and reads a backslash as `/`, so its path alone would let text through.
    let Some((_, rest)) = value.split_once("://") else {
        return false;
    };
    let authority = rest.strip_suffix('/').unwrap_or(rest);
    if authority.contains(['/', '\\', '?', '#', '@']) {
        return false;
    }
    http_client::Url::parse(value).is_ok_and(|url| {
        matches!(
            url.scheme(),
            "http" | "https" | "socks4" | "socks4a" | "socks5" | "socks5h"
        ) && url.host_str().is_some_and(|host| !host.is_empty())
            && url.username().is_empty()
            && url.password().is_none()
            && matches!(url.path(), "" | "/")
            && url.query().is_none()
            && url.fragment().is_none()
    })
}

#[derive(Debug, Clone)]
pub struct SandboxSpec {
    /// The user's real home: masked on Linux, and the base of the Keychain path.
    pub home: PathBuf,
    pub snapshot: PathBuf,
    /// Read-write in Editar, read-only in Perguntar.
    pub snapshot_writable: bool,
    pub run_tmp: PathBuf,
    /// The agent's own files, read and run: its install folder, or its executable alone
    /// ([`agent_reach`]).
    pub agent_dir: PathBuf,
    pub node_dir: PathBuf,
    pub agent: AgentId,
    /// [`AgentHome::config_dir`], prepared for this run.
    pub config_dir: PathBuf,
    pub extra_read: Vec<PathBuf>,
}

#[derive(Debug, thiserror::Error)]
pub enum SandboxError {
    #[error("{field} is not an absolute path: {path:?}")]
    NotAbsolute { field: &'static str, path: PathBuf },
    #[error("{field} is not UTF-8 or contains a quote, backslash or control character: {path:?}")]
    UnsafeChar { field: &'static str, path: PathBuf },
    #[error("{field} is not canonical (a link, `..` or another spelling): {path:?}")]
    NotCanonical { field: &'static str, path: PathBuf },
    #[error("{field} equals or contains the home folder")]
    ContainsHome { field: &'static str },
    #[error("{field} contains the Keychain folder")]
    ContainsKeychain { field: &'static str },
    #[error("{writable} overlaps {other}")]
    Overlap {
        writable: &'static str,
        other: &'static str,
    },
    #[error("another {agent:?} run holds its home")]
    Busy { agent: AgentId },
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

/// `child` equals `root` or lies below it. Both are canonical, so their components
/// carry the on-disk spelling and compare exactly.
fn is_within(child: &Path, root: &Path) -> bool {
    child.starts_with(root)
}

impl SandboxSpec {
    /// Checks every path once; the builders call it before anything else.
    pub fn validate(&self) -> Result<(), SandboxError> {
        let mut named: Vec<(&'static str, &PathBuf)> = vec![
            ("home", &self.home),
            ("snapshot", &self.snapshot),
            ("run_tmp", &self.run_tmp),
            ("agent_dir", &self.agent_dir),
            ("node_dir", &self.node_dir),
            ("config_dir", &self.config_dir),
        ];
        named.extend(self.extra_read.iter().map(|p| ("extra_read", p)));
        for &(field, path) in &named {
            if !path.is_absolute() {
                return Err(SandboxError::NotAbsolute {
                    field,
                    path: path.clone(),
                });
            }
            check_chars(field, path)?;
            if fs::canonicalize(path).map_err(io_err(path))? != *path {
                return Err(SandboxError::NotCanonical {
                    field,
                    path: path.clone(),
                });
            }
        }
        let roots = &named[1..];
        for &(field, path) in roots {
            if is_within(&self.home, path) {
                return Err(SandboxError::ContainsHome { field });
            }
            if is_within(&self.home.join("Library/Keychains"), path) {
                return Err(SandboxError::ContainsKeychain { field });
            }
        }
        // A writable root that meets any other root would grant writes there, or
        // let the agent swap what that root shows.
        let writable = |field: &str| {
            field == "run_tmp"
                || field == "config_dir"
                || (field == "snapshot" && self.snapshot_writable)
        };
        for (i, &(wf, w)) in roots.iter().enumerate() {
            if !writable(wf) {
                continue;
            }
            for (j, &(of, o)) in roots.iter().enumerate() {
                if i != j && (is_within(w, o) || is_within(o, w)) {
                    return Err(SandboxError::Overlap {
                        writable: wf,
                        other: of,
                    });
                }
            }
        }
        Ok(())
    }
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

/// The folders that hold one Node and nothing else, as path tails; `*` is that Node's version
/// and `node*` the Homebrew formula `node` or `node@<n>`.
/// - nvm: `$NVM_DIR/versions/node/<v>`, `NVM_DIR` defaulting to `~/.nvm` (github.com/nvm-sh/nvm).
/// - Homebrew: the keg `$(brew --prefix)/Cellar/<formula>/<v>` (docs.brew.sh/Formula-Cookbook).
/// - Volta: `~/.volta/tools/image/node/<v>` (github.com/volta-cli/volta).
/// - fnm: `<fnm dir>/node-versions/<v>/installation` (github.com/Schniz/fnm).
/// - asdf: `~/.asdf/installs/nodejs/<v>` (asdf-vm.com, plugin `nodejs`).
/// - mise: `<data dir>/mise/installs/node/<v>` (mise.jdx.dev/directories.html).
const NODE_LAYOUTS: [&[&str]; 6] = [
    &[".nvm", "versions", "node", "*"],
    &["Cellar", "node*", "*"],
    &[".volta", "tools", "image", "node", "*"],
    &["fnm", "node-versions", "*", "installation"],
    &[".asdf", "installs", "nodejs", "*"],
    &["mise", "installs", "node", "*"],
];

/// Whether `prefix` ends in one of [`NODE_LAYOUTS`].
fn is_node_layout(prefix: &Path) -> bool {
    let names: Vec<&OsStr> = prefix.iter().collect();
    NODE_LAYOUTS.iter().any(|layout| {
        names.len() >= layout.len()
            && names[names.len() - layout.len()..]
                .iter()
                .zip(layout.iter())
                .all(|(name, want)| match *want {
                    "*" => true,
                    "node*" => name.to_str().is_some_and(|name| {
                        name == "node" || name.strip_prefix("node@").is_some_and(|n| !n.is_empty())
                    }),
                    want => *name == want,
                })
    })
}

/// The most of a `package.json` [`agent_reach`] reads; npm's own are a few KiB.
pub(crate) const MAX_PACKAGE_JSON_BYTES: u64 = 1024 * 1024;

/// The agent's own files that a run may read and run, for the agent a `PATH` lookup found at
/// `executable` ([`SandboxSpec::agent_dir`]): the npm package that holds it
/// (`…/node_modules/<name>` or `…/node_modules/@scope/<name>`, that program and its
/// dependencies), or else the executable alone, since the folder it was found in
/// (`~/.local/bin`, `/usr/local/bin`) may hold the user's files and other programs. A layout
/// that keeps dependencies outside the package (Bun, pnpm) then fails to start instead.
/// The path's shape alone proves nothing: the folder is a package only when it holds a
/// regular `package.json` (not a link) naming it, and the executable, links resolved, lies
/// inside it.
pub fn agent_reach(executable: &Path) -> io::Result<PathBuf> {
    let real = fs::canonicalize(executable)?;
    let names: Vec<&OsStr> = real.iter().collect();
    let package = names
        .iter()
        .rposition(|name| *name == "node_modules")
        .and_then(|at| {
            let end = match names.get(at + 1)?.to_str()?.chars().next()? {
                '.' => return None,
                '@' => at + 3,
                _ => at + 2,
            };
            let name = names
                .get(at + 1..end)?
                .iter()
                .map(|n| n.to_str())
                .collect::<Option<Vec<_>>>()?
                .join("/");
            // `end < len`: the executable is inside the folder, not the folder itself.
            let dir: PathBuf = (end < names.len()).then(|| names[..end].iter().collect())?;
            is_npm_package(&dir, &name).then_some(dir)
        });
    Ok(package.unwrap_or(real))
}

/// Whether `dir` holds the npm package `name`: its own `package.json` entry, a regular file
/// opened from `dir`'s descriptor without following a link (a link there is refused, wherever
/// it leads) and refused past [`MAX_PACKAGE_JSON_BYTES`], names it.
fn is_npm_package(dir: &Path, name: &str) -> bool {
    safe_save::Folder::open(dir)
        .and_then(|folder| folder.read_at_most(OsStr::new("package.json"), MAX_PACKAGE_JSON_BYTES))
        .ok()
        .and_then(|(bytes, _)| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .is_some_and(|manifest| manifest.get("name").and_then(|n| n.as_str()) == Some(name))
}

/// What a run may read and run of Node.
enum NodeReach {
    /// All of `node_dir`: it holds one Node and nothing else ([`NODE_LAYOUTS`], as the
    /// prefix or its `bin`).
    Folder(PathBuf),
    /// Only `<prefix>/bin/node`, since any other folder (`~/.local`, `/usr/local`) may hold
    /// the user's data or other programs.
    Executable(PathBuf),
}

fn node_reach(spec: &SandboxSpec) -> NodeReach {
    let dir = &spec.node_dir;
    let prefix = if dir.ends_with("bin") {
        dir.parent().unwrap_or(dir)
    } else {
        dir
    };
    if is_node_layout(prefix) {
        NodeReach::Folder(dir.clone())
    } else {
        NodeReach::Executable(prefix.join("bin/node"))
    }
}

fn node_grant(spec: &SandboxSpec) -> String {
    match node_reach(spec) {
        NodeReach::Folder(dir) => subpath(&dir),
        NodeReach::Executable(node) => literal(&node),
    }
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

/// System reads: `/usr`'s own folders only, never all of it, since `/usr/local` is where
/// Homebrew and installers put the user's own files. Node and the agent are read from their
/// own install folders.
const MAC_SYSTEM_READS: &str = "(subpath \"/System\") (subpath \"/usr/bin\") (subpath \"/usr/sbin\")
  (subpath \"/usr/lib\") (subpath \"/usr/libexec\") (subpath \"/usr/share\") (subpath \"/bin\") (subpath \"/sbin\")
  (subpath \"/Library/Frameworks\") (subpath \"/Library/Apple\") (subpath \"/Library/Preferences\")
  (literal \"/\") (subpath \"/private/etc\") (subpath \"/private/var/select\") (subpath \"/private/var/db/timezone\")
  (subpath \"/dev\")";

const MAC_TAIL: &str = "(allow file-ioctl (subpath \"/dev\"))
(allow network-outbound (remote ip) (literal \"/private/var/run/mDNSResponder\"))
(allow network-bind (local ip \"localhost:*\"))
(allow network-inbound (local ip \"localhost:*\"))
(allow system-socket)
(allow mach-lookup
  (global-name \"com.apple.trustd.agent\") (global-name \"com.apple.trustd\")
  (global-name \"com.apple.SecurityServer\") (global-name \"com.apple.securityd.xpc\")
  (global-name \"com.apple.dnssd.service\") (global-name \"com.apple.system.opendirectoryd.libinfo\")
  (global-name \"com.apple.system.notification_center\") (global-name \"com.apple.logd\")
  (global-name \"com.apple.FSEvents\")
  (global-name \"com.apple.system.DirectoryService.libinfo_v1\"))
(allow ipc-posix-shm*)
(allow sysctl-read)
(allow process-info* (target same-sandbox))
(allow signal (target same-sandbox))
";

/// The SBPL profile for `sandbox-exec -f <profile> <agent command>`. Every allow
/// comes first and every deny last: in SBPL the later rule wins.
pub fn macos_profile(spec: &SandboxSpec) -> Result<String, SandboxError> {
    spec.validate()?;
    let cfg = &spec.config_dir;
    let mut p = String::from("(version 1)\n(deny default)\n(allow process-fork)\n");
    p += &format!(
        "(allow process-exec (subpath \"/System\") (subpath \"/usr/bin\") (subpath \"/usr/sbin\") (subpath \"/usr/libexec\") (subpath \"/bin\") (subpath \"/sbin\") {} {})\n",
        subpath(&spec.agent_dir),
        node_grant(spec)
    );
    // Node stats every folder on its module search path and fails on EPERM; metadata
    // shows that a path exists and its size and times, never a listing or contents.
    p += "(allow file-read-metadata)\n";
    p += &format!(
        "(allow file-read*\n  {MAC_SYSTEM_READS}\n  {} {} {} {} {})\n",
        subpath(&spec.agent_dir),
        node_grant(spec),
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
    for path in spec.agent.config().policy_reads {
        p += &format!("(allow file-read* {})\n", subpath(Path::new(path)));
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
    // The write rules already refuse a hard link whose source the run cannot write
    // (enforced test: a link to `.claude.json`); this denies links between writable
    // files too. Programs started through LaunchServices or launchd run outside the
    // sandbox, and `security` reads Keychain items through securityd.
    p += "(deny file-link)\n";
    p += "(deny process-exec (literal \"/usr/bin/open\") (literal \"/bin/launchctl\") (literal \"/usr/bin/osascript\") (literal \"/usr/bin/security\"))\n";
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
/// disk are bound, and never through a symlink: build the argv while holding the
/// [`HomeLock`] from [`AgentHome::prepare`], so nothing changes the home between the
/// checks here and bwrap's mounts. State files (credentials, globbed sqlite files)
/// are bound only when they already exist; the config top stays read-only, so new
/// top-level files cannot be created. Unlike macOS, names in [`DENY_WRITES`] are not
/// enforced inside a bound state directory during the run; the next `prepare` wipes what a
/// run left there, and strips them, with links, from persisted folders.
/// The sandbox program on this platform.
#[cfg(target_os = "macos")]
const SANDBOX_PROGRAM: &str = "/usr/bin/sandbox-exec";
#[cfg(not(target_os = "macos"))]
const SANDBOX_PROGRAM: &str = "/usr/bin/bwrap";

/// The program and arguments that run `program args` inside this platform's sandbox, with
/// exactly `env` (from [`AgentHome::agent_env`]) as its environment.
///
/// A spawner that adds variables on top of its own environment (agent_servers'
/// `spawn_stdio` does) would hand every login-shell token to the agent, so the command
/// starts with `/usr/bin/env -i`, which drops everything before it sets `env`.
pub fn wrap(
    spec: &SandboxSpec,
    env: &[(OsString, OsString)],
    program: &Path,
    args: &[OsString],
) -> Result<(PathBuf, Vec<OsString>), SandboxError> {
    // `env` would read a program path holding `=` as one more variable.
    if !program.is_absolute() {
        return Err(SandboxError::NotAbsolute {
            field: "program",
            path: program.to_path_buf(),
        });
    }
    if program.as_os_str().to_str().is_none_or(|p| p.contains('=')) {
        return Err(SandboxError::UnsafeChar {
            field: "program",
            path: program.to_path_buf(),
        });
    }
    let mut argv: Vec<OsString> = vec!["-i".into()];
    for (name, value) in env {
        let ok = name
            .to_str()
            .is_some_and(|n| !n.is_empty() && !n.contains('='));
        if !ok {
            return Err(SandboxError::UnsafeChar {
                field: "env name",
                path: PathBuf::from(name),
            });
        }
        let mut pair = name.clone();
        pair.push("=");
        pair.push(value);
        argv.push(pair);
    }
    argv.push(SANDBOX_PROGRAM.into());
    #[cfg(target_os = "macos")]
    {
        argv.push("-p".into());
        argv.push(macos_profile(spec)?.into());
    }
    #[cfg(not(target_os = "macos"))]
    {
        // `linux_argv` starts with the bare name `bwrap`; the absolute path above replaces it.
        argv.extend(linux_argv(spec)?.into_iter().skip(1));
        argv.push("--".into());
        #[cfg(target_os = "linux")]
        agent_servers::BEFORE_SPAWN.get_or_init(|| scope_abstract_sockets);
    }
    argv.push(program.into());
    argv.extend(args.iter().cloned());
    Ok((PathBuf::from("/usr/bin/env"), argv))
}

/// Landlock's first ABI that can scope abstract sockets (Linux 6.12).
#[cfg(target_os = "linux")]
const LANDLOCK_SCOPE_ABI: libc::c_long = 6;

/// `struct landlock_ruleset_attr` (`linux/landlock.h`), up to `scoped`.
#[cfg(target_os = "linux")]
#[repr(C)]
struct LandlockRuleset {
    handled_access_fs: u64,
    handled_access_net: u64,
    scoped: u64,
}

/// Whether this system can keep an agent from the host's abstract sockets. Only a kernel without
/// Landlock, with it turned off or with an older one is known not to; any other failure is an error.
#[cfg(target_os = "linux")]
pub fn scopes_abstract_sockets() -> io::Result<bool> {
    // SAFETY: a null ruleset of size 0 with this flag (LANDLOCK_CREATE_RULESET_VERSION) only asks
    // for the ABI version.
    let abi = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            std::ptr::null::<LandlockRuleset>(),
            0_usize,
            1_u32,
        )
    };
    if abi >= 0 {
        return Ok(abi >= LANDLOCK_SCOPE_ABI);
    }
    let error = io::Error::last_os_error();
    match error.raw_os_error() {
        Some(libc::ENOSYS | libc::EOPNOTSUPP) => Ok(false),
        _ => Err(error),
    }
}

/// A Landlock ruleset that refuses the abstract sockets outside it and handles nothing else.
#[cfg(target_os = "linux")]
fn abstract_socket_scope() -> io::Result<std::os::fd::OwnedFd> {
    use std::os::fd::{FromRawFd as _, OwnedFd};

    let ruleset = LandlockRuleset {
        handled_access_fs: 0,
        handled_access_net: 0,
        scoped: 1, // LANDLOCK_SCOPE_ABSTRACT_UNIX_SOCKET
    };
    // SAFETY: `ruleset` is a valid `landlock_ruleset_attr` of the size given, read by the call.
    let created = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            &raw const ruleset,
            std::mem::size_of::<LandlockRuleset>(),
            0_u32,
        )
    };
    match i32::try_from(created) {
        // SAFETY: the call returned a new close-on-exec descriptor that nothing else owns.
        Ok(fd) if fd >= 0 => Ok(unsafe { OwnedFd::from_raw_fd(fd) }),
        _ => Err(io::Error::last_os_error()),
    }
}

/// Keeps `command` and all it starts from every abstract Unix socket outside it. The agent shares
/// the host's network namespace to reach its model, and abstract sockets (an X server's, a session
/// bus's) live there with no file `bwrap` could leave out. Landlock's scope refuses them and leaves
/// TCP alone; it handles no file access, so `bwrap` can still mount. It needs `no_new_privs`, under
/// which a `bwrap` that works only setuid does not start. A system without the scope runs the agent
/// as before, with a warning; on any other failure the agent does not start.
#[cfg(target_os = "linux")]
fn scope_abstract_sockets(command: &mut std::process::Command) {
    use std::os::fd::AsRawFd as _;
    use std::os::unix::process::CommandExt as _;

    let scope = match scopes_abstract_sockets() {
        Ok(false) => {
            log::warn!("this system cannot keep an agent from the host's abstract sockets");
            return;
        }
        Ok(true) => abstract_socket_scope(),
        Err(error) => Err(error),
    };
    if let Err(error) = &scope {
        log::error!("the agent does not start without its abstract socket scope: {error}");
    }
    // Only the code goes past the fork, where making an error must not allocate.
    let scope = scope.map_err(|error| error.raw_os_error().unwrap_or(libc::EINVAL));
    let enforce = move || {
        let scope = scope
            .as_ref()
            .map_err(|code| io::Error::from_raw_os_error(*code))?;
        let (on, unused): (libc::c_ulong, libc::c_ulong) = (1, 0);
        // SAFETY: both calls take plain integers and touch no memory of this process.
        let refused = unsafe {
            libc::prctl(libc::PR_SET_NO_NEW_PRIVS, on, unused, unused, unused) != 0
                || libc::syscall(libc::SYS_landlock_restrict_self, scope.as_raw_fd(), 0_u32) != 0
        };
        if refused {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    };
    // SAFETY: `enforce` runs between fork and exec and only makes system calls; it allocates
    // nothing and takes no lock.
    unsafe {
        command.pre_exec(enforce);
    }
}

pub fn linux_argv(spec: &SandboxSpec) -> Result<Vec<OsString>, SandboxError> {
    spec.validate()?;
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
    // System reads: `/usr`'s own folders only (never `/usr/local`), matching the macOS Seatbelt
    // profile, and only the `/etc` runtime entries needed for DNS, TLS, linker, locale and users.
    push(&[
        &"--ro-bind",
        &"/usr/bin",
        &"/usr/bin",
        &"--ro-bind",
        &"/usr/lib",
        &"/usr/lib",
        &"--ro-bind-try",
        &"/usr/lib64",
        &"/usr/lib64",
        &"--ro-bind-try",
        &"/usr/libexec",
        &"/usr/libexec",
        &"--ro-bind",
        &"/usr/share",
        &"/usr/share",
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
    for etc in [
        "/etc/resolv.conf",
        "/etc/hosts",
        "/etc/nsswitch.conf",
        "/etc/gai.conf",
        "/etc/ssl",
        "/etc/ca-certificates",
        "/etc/pki",
        "/etc/ld.so.cache",
        "/etc/ld.so.conf",
        "/etc/ld.so.conf.d",
        "/etc/localtime",
        "/etc/passwd",
        "/etc/group",
        "/etc/alternatives",
    ] {
        push(&[&"--ro-bind-try", &etc, &etc]);
    }
    push(&[&"--proc", &"/proc", &"--dev", &"/dev", &"--tmpfs", &"/tmp"]);
    let resolve = Path::new("/run/systemd/resolve");
    if resolve.is_dir() {
        push(&[&"--ro-bind", &resolve, &resolve]);
    }
    push(&[&"--tmpfs", &spec.home]);
    push(&[&"--ro-bind", &spec.agent_dir, &spec.agent_dir]);
    // A system Node is in /usr/bin with its libraries in /usr/lib, both bound above. A
    // missing executable is left out, and the run then fails when it starts Node.
    match node_reach(spec) {
        NodeReach::Folder(dir) => push(&[&"--ro-bind", &dir, &dir]),
        NodeReach::Executable(node) => push(&[&"--ro-bind-try", &node, &node]),
    }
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
    for path in &spec.extra_read {
        push(&[&"--ro-bind", path, path]);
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
