//! pi over its RPC mode (ADR 0012).
//!
//! One `pi --mode rpc` child, JSONL on stdin and stdout (pi `docs/rpc.md`). Records are split on LF
//! only: U+2028 and U+2029 are valid inside JSON strings and are not record boundaries. Events are
//! delivered to a callback on a reader thread, so the crate needs no async runtime.

use std::ffi::OsString;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, SyncSender, TrySendError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle, ThreadId};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// Flags every Tessera child gets, before `Config::extra_args` (ADR 0012).
pub const TESSERA_FLAGS: &[&str] = &[
    "--mode",
    "rpc",
    "--no-tools",
    "--no-mcp",
    "--no-skills",
    "--no-prompt-templates",
    "--no-context-files",
    "--no-approve",
    "--no-session",
];

/// The only tools agent mode's child has, all defined by Tessera's pi extension (ADR 0021). The
/// prefix keeps them apart from pi's built-in `find`, which an allowlist naming `find` would enable.
pub const AGENT_TOOLS: [&str; 4] = [
    "tessera_list_open_documents",
    "tessera_read_document",
    "tessera_propose_edit",
    "tessera_find",
];

/// The `input` dialog title by which Tessera's extension hands a tool call to Tessera.
pub const TOOL_CALL_TITLE: &str = "tessera-tool";

/// Agent mode's flags (ADR 0021): `TESSERA_FLAGS` with `--no-tools` replaced by
/// `--no-builtin-tools` ("Disable built-in tools by default but keep extension/custom tools
/// enabled", `pi --help`, 1.5.2) and the allowlist `--tools` of [`AGENT_TOOLS`], so no built-in,
/// MCP or other extension's tool is active; `--no-extensions` ("Disable extension discovery and
/// built-in extensions (explicit -e paths still work)"), so no other extension's code runs at all;
/// and `-e` loading Tessera's extension.
pub fn agent_flags(extension: &std::path::Path) -> Vec<String> {
    let mut flags = Vec::new();
    for flag in TESSERA_FLAGS {
        if *flag == "--no-tools" {
            flags.push("--no-builtin-tools".to_owned());
            flags.push("--no-extensions".to_owned());
            flags.push("--tools".to_owned());
            flags.push(AGENT_TOOLS.join(","));
            flags.push("-e".to_owned());
            flags.push(extension.to_string_lossy().into_owned());
        } else {
            flags.push((*flag).to_owned());
        }
    }
    flags
}

/// The largest record pi may send, LF excluded: a longer line ends the session with
/// [`Event::Failed`]. It holds a whole-document prompt pi echoes back (`agent_end` carries every
/// message of the run), so it is far above `plugin_rpc::MAX_RECORD`.
pub const MAX_RECORD: usize = 64 * 1024 * 1024;
/// The most bytes of one pi stderr line Tessera keeps (it logs only their shape): the rest of a
/// longer line is read and dropped, so pi never blocks on a full pipe and the drain never grows.
const STDERR_LINE_MAX: usize = 64 * 1024;
/// The most records that may wait for pi's stdin: more, and pi is not reading, so the session
/// ends with [`Error::Stalled`] (as `plugin_rpc` stops a plugin that stopped reading).
pub const QUEUE_MAX: usize = 256;

/// Grace used by `Drop` when `shutdown` was not called.
const DROP_GRACE: Duration = Duration::from_millis(500);
const POLL: Duration = Duration::from_millis(10);
/// How long the reader waits for an exit status after stdout closes.
const EXIT_STATUS_WAIT: Duration = Duration::from_secs(2);

#[derive(Clone, Debug)]
pub struct Config {
    /// `pi`, or a path to it; a bare name is looked up on `PATH`.
    pub program: PathBuf,
    pub cwd: PathBuf,
    /// Added to the inherited environment (pi needs `HOME` and `PATH`); in agent mode, to the
    /// part of it [`child_env`] keeps.
    pub env: Vec<(OsString, OsString)>,
    pub extra_args: Vec<String>,
    /// Agent mode (ADR 0021): the child gets [`agent_flags`] instead of `TESSERA_FLAGS` and only
    /// [`child_env`]. Chat mode keeps the user's pi setup, extensions included (ADR 0012).
    pub agent: Option<Agent>,
}

#[derive(Clone, Debug)]
pub struct Agent {
    /// Tessera's tool extension, its source: written on every start to [`extension_path`],
    /// inside the agent folder, and loaded from there with `-e`.
    pub extension: &'static str,
    /// pi's agent folder (`PI_CODING_AGENT_DIR`): a Tessera-owned folder, so no user setting,
    /// package or extension list reaches the child.
    pub dir: PathBuf,
    /// The user's pi login file ([`user_login`]), linked as `dir/auth.json` so agent mode keeps
    /// the user's logins; `None` leaves the folder without one.
    pub login: Option<PathBuf>,
}

/// Agent mode's `settings.json`, written over whatever is there on every start. pi 1.5.2
/// installs every package `packages` declares in the agent folder's `settings.json` and in the
/// project's `.pi/settings.json` (`core/package-manager.js:732-746`, installs at `1113-1176`),
/// from `ResourceLoader::reload` before `--no-extensions` filters what loads
/// (`core/resource-loader.js:383,424`). This file declares none; the project's is not read under
/// `--no-approve` (`cli/args.js:232`, `main.js:651-655`, `core/settings-manager.js:258`), and
/// `PI_CODING_AGENT_DIR` is the only way pi finds its agent folder (`config.js:510-516`).
pub const AGENT_SETTINGS: &str = "{\n  \"packages\": []\n}\n";

/// Its name in the agent folder (`core/settings-manager.js:123`).
const SETTINGS_FILE: &str = "settings.json";

/// The folder in the agent folder that holds only Tessera's extension, and the extension's name.
const EXTENSION_FOLDER: &str = "extension";
const EXTENSION_FILE: &str = "tessera-tools.js";

/// Where agent mode's pi loads Tessera's extension from: inside the agent folder, in a 0700 folder
/// that holds only it (final review 9).
pub fn extension_path(agent: &Agent) -> PathBuf {
    agent.dir.join(EXTENSION_FOLDER).join(EXTENSION_FILE)
}

type Identity = (u64, u64);

fn identity(meta: &std::fs::Metadata) -> Identity {
    use std::os::unix::fs::MetadataExt as _;
    (meta.dev(), meta.ino())
}

/// What agent mode's setup made, by identity: the agent folder, the extension's folder and the
/// extension file. [`AgentFiles::still_there`] checks them again right before pi starts.
struct AgentFiles {
    folder: Identity,
    settings: Identity,
    extension_folder: Identity,
    extension: Identity,
}

impl AgentFiles {
    /// Each path still names the entry setup made, none of them a link: the check right before
    /// spawn. pi then opens the extension by its path, so a process of the same user that swaps
    /// it after this check and before pi reads it is not caught (ADR 0012, residual risk).
    fn still_there(&self, agent: &Agent) -> io::Result<()> {
        let extension_folder = agent.dir.join(EXTENSION_FOLDER);
        let extension = extension_folder.join(EXTENSION_FILE);
        let settings = agent.dir.join(SETTINGS_FILE);
        let checks = [
            (&agent.dir, self.folder, true),
            (&settings, self.settings, false),
            (&extension_folder, self.extension_folder, true),
            (&extension, self.extension, false),
        ];
        for (path, made, folder) in checks {
            let found = std::fs::symlink_metadata(path)?;
            let kind = if folder {
                found.file_type().is_dir()
            } else {
                found.file_type().is_file()
            };
            if !kind || identity(&found) != made {
                return Err(io::Error::other(format!(
                    "{} changed after Tessera made it; agent mode does not start",
                    path.display()
                )));
            }
        }
        Ok(())
    }
}

/// A settings door refusal as an I/O error, its message kept.
fn door(error: safe_save::settings::Error) -> io::Error {
    io::Error::other(error.to_string())
}

/// Writes `bytes` as the owner-only file `name` in `folder`: whatever entry is there goes first,
/// a link never followed, and the new file is staged in a private room of the folder and made
/// `0600` with an empty ACL before its first byte (the settings door's
/// [`safe_save::settings::Root::write_private`]), so no other user can read it at any point, an
/// inheritable ACL above included (Codex review 4, P1).
fn write_private(
    folder: &safe_save::settings::Root,
    name: &str,
    bytes: &[u8],
) -> io::Result<Identity> {
    let name = std::path::Path::new(name);
    folder.remove(name).map_err(door)?;
    folder.write_private(name, bytes).map_err(door)?;
    folder.identity_of(name).map_err(door)
}

/// Writes Tessera's extension into its own private folder in the agent folder `folder`, by
/// descriptor: the folder made or opened without following a link and made `0700` with an empty
/// ACL, the file written as [`write_private`] writes, so a link planted at either name is never
/// followed. The folder must then hold no link at all.
fn write_extension(
    folder: &safe_save::settings::Root,
    agent: &Agent,
) -> io::Result<(Identity, Identity)> {
    let extension_folder = folder
        .open_private_dir(std::path::Path::new(EXTENSION_FOLDER))
        .map_err(door)?;
    let written = write_private(
        &extension_folder,
        EXTENSION_FILE,
        agent.extension.as_bytes(),
    )?;
    let made = extension_folder.identity().map_err(door)?;
    // The folder holds no link: listed by its path, each entry checked by the descriptor.
    let listed = agent.dir.join(EXTENSION_FOLDER);
    if identity(&std::fs::metadata(&listed)?) != made {
        return Err(io::Error::other(format!(
            "{} changed while Tessera wrote its extension",
            listed.display()
        )));
    }
    for entry in std::fs::read_dir(&listed)? {
        let entry = entry?;
        if entry.file_type()?.is_symlink() {
            return Err(io::Error::other(format!(
                "{} holds a link; agent mode does not start",
                listed.display()
            )));
        }
    }
    Ok((made, written))
}

/// Makes agent mode's folder owner-only (`0700`, an empty ACL), a folder that already existed
/// included, through the settings door: no link on its path, and a new one made private before
/// it appears. It writes its `settings.json` ([`AGENT_SETTINGS`]) and points its
/// `auth.json` at the user's login file: a link, never a copy, so pi keeps one login (it locks and
/// updates the resolved file, pi `core/auth-storage.js`, #11655). Whatever stood there before, in
/// Tessera's own folder, goes, unless it is the user's login itself: when the user's pi folder is
/// Tessera's agent folder, or Tessera's `auth.json` is the user's file (same device and inode),
/// setup refuses and says why, and the user's file stays as it was.
fn prepare_agent_dir(agent: &Agent) -> io::Result<AgentFiles> {
    let (Some(parent), Some(name)) = (agent.dir.parent(), agent.dir.file_name()) else {
        return Err(io::Error::other(format!(
            "{} cannot be pi's agent folder",
            agent.dir.display()
        )));
    };
    let folder = safe_save::settings::Root::open(parent)
        .and_then(|above| above.open_private_dir(std::path::Path::new(name)))
        .map_err(door)?;
    let ours = folder.identity().map_err(door)?;
    let link = agent.dir.join("auth.json");
    let existing = match std::fs::symlink_metadata(&link) {
        Ok(meta) => Some(meta),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    if let Some(login) = &agent.login {
        let refuse = |why: String| Err(io::Error::other(why));
        let user_folder = login.parent().and_then(|dir| std::fs::metadata(dir).ok());
        if user_folder.is_some_and(|meta| identity(&meta) == ours) {
            return refuse(format!(
                "pi's agent folder ({}) is Tessera's own agent folder ({}); Tessera leaves its \
                 auth.json as it is and starts no agent",
                login.parent().unwrap_or(login).display(),
                agent.dir.display()
            ));
        }
        let user_login = std::fs::metadata(login).ok();
        if let (Some(existing), Some(user_login)) = (&existing, &user_login)
            && !existing.file_type().is_symlink()
            && identity(existing) == identity(user_login)
        {
            return refuse(format!(
                "{} is the user's pi login file {}; Tessera leaves it as it is and starts no agent",
                link.display(),
                login.display()
            ));
        }
    }
    if existing.is_some() {
        std::fs::remove_file(&link)?;
    }
    if let Some(login) = &agent.login {
        std::os::unix::fs::symlink(login, &link)?;
    }
    // pi's settings for this folder: no package to install (final review 2).
    let settings = write_private(&folder, SETTINGS_FILE, AGENT_SETTINGS.as_bytes())?;
    let (extension_folder, extension) = write_extension(&folder, agent)?;
    Ok(AgentFiles {
        folder: ours,
        settings,
        extension_folder,
        extension,
    })
}

/// The user's pi login file, `auth.json` in pi's agent folder (pi `config.js` `getAuthPath`,
/// 1.5.2: `PI_CODING_AGENT_DIR`, `~` expanded, else `~/.pi/agent`), when it exists. pi has no
/// option or variable naming the file itself.
pub fn user_login() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let dir = match std::env::var_os("PI_CODING_AGENT_DIR") {
        Some(dir) => {
            let dir = PathBuf::from(dir);
            match dir.strip_prefix("~") {
                Ok(rest) => home?.join(rest),
                Err(_) => dir,
            }
        }
        None => home?.join(".pi").join("agent"),
    };
    let path = dir.join("auth.json");
    path.is_file().then_some(path)
}

/// Inherited variables the child keeps: what pi and its runtime need to run, locale, proxies and
/// certificates, provider credentials (pi-ai `env-api-keys.js`, 1.5.2), and the pi variables that
/// only take network or behavior away: `PI_OFFLINE` (any value; `main.js:494`,
/// `core/model-runtime.js:97`, `core/package-manager.js:40`, `utils/version-check.js:37`) and
/// `PI_SKIP_VERSION_CHECK` (`utils/version-check.js:66`). Everything else is dropped, notably every
/// other `PI_*` (agent folder, package folder, `PI_TELEMETRY`, which can also turn telemetry on),
/// `NODE_OPTIONS`, `NODE_PATH`, `BUN_*` and `DYLD_*`, which can point pi at other code.
fn keeps(name: &str) -> bool {
    const NAMES: &[&str] = &[
        "HOME",
        "PATH",
        "USER",
        "LOGNAME",
        "SHELL",
        "TMPDIR",
        "LANG",
        "TZ",
        "TERM",
        "HTTPS_PROXY",
        "HTTP_PROXY",
        "NO_PROXY",
        "ALL_PROXY",
        "https_proxy",
        "http_proxy",
        "no_proxy",
        "all_proxy",
        "SSL_CERT_FILE",
        "SSL_CERT_DIR",
        "NODE_EXTRA_CA_CERTS",
        "HF_TOKEN",
        "COPILOT_GITHUB_TOKEN",
        "PI_OFFLINE",
        "PI_SKIP_VERSION_CHECK",
    ];
    const PREFIXES: &[&str] = &["LC_", "ANTHROPIC_", "AWS_", "AZURE_", "GOOGLE_", "GCLOUD_"];
    NAMES.contains(&name)
        || PREFIXES.iter().any(|p| name.starts_with(p))
        || name.ends_with("_API_KEY")
}

/// Agent mode's whole environment: the kept part of `inherited`, then `config.env`, then the
/// agent folder. `Client::spawn` clears the inherited environment and sets exactly this.
pub fn child_env(
    inherited: impl IntoIterator<Item = (OsString, OsString)>,
    config: &Config,
    agent: &Agent,
) -> Vec<(OsString, OsString)> {
    let mut env: Vec<_> = inherited
        .into_iter()
        .filter(|(name, _)| name.to_str().is_some_and(keeps))
        .collect();
    env.extend(config.env.iter().cloned());
    env.push((
        "PI_CODING_AGENT_DIR".into(),
        agent.dir.clone().into_os_string(),
    ));
    env
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    TextDelta(String),
    /// Tessera's extension asks Tessera to perform a tool call; answer it with
    /// [`Client::answer_tool`]. Any process extension can send this, so the app decides each one.
    ToolCall {
        id: Value,
        name: String,
        arguments: Value,
    },
    /// Must not happen with `TESSERA_FLAGS`; surfaced so the app can flag it.
    ToolStarted {
        name: String,
    },
    /// The prompt was consumed by an extension command or input handler: no run, no `Settled`.
    PromptHandled,
    /// An assistant message ended with `stopReason: "error"` (provider failure after acceptance).
    AssistantError(String),
    AgentEnd,
    Settled,
    /// `notify` message or `setStatus` text (empty when a status is cleared).
    Status(String),
    CommandFailed {
        command: String,
        error: String,
    },
    /// A line that is not a JSON object, as [`redact`] shows it; the client keeps reading.
    Malformed(String),
    /// Tessera ended the session and stopped pi, saying why (a record over [`MAX_RECORD`]);
    /// `Exited` follows.
    Failed(String),
    /// Child stdout closed; the exit code when the child ended normally within a short wait.
    Exited(Option<i32>),
}

#[derive(thiserror::Error, Debug)]
pub enum Error {
    #[error("{} not found", program.display())]
    NotFound { program: PathBuf },
    #[error("could not start pi: {0}")]
    Spawn(#[source] io::Error),
    #[error("pi I/O: {0}")]
    Io(#[from] io::Error),
    #[error("pi's stdin is closed")]
    Closed,
    #[error(
        "pi stopped reading its input ({QUEUE_MAX} records were waiting), so Tessera stopped it"
    )]
    Stalled,
}

/// The way to pi's stdin: records queue here and the writer thread writes them in order, so a
/// caller never blocks on a pipe pi is not reading yet (a whole document can exceed its buffer).
/// `None` once stdin is closed. At most [`QUEUE_MAX`] records wait.
type SharedStdin = Arc<Mutex<Option<SyncSender<Vec<u8>>>>>;

pub struct Client {
    stdin: SharedStdin,
    child: Arc<Mutex<Child>>,
    reader: Option<JoinHandle<()>>,
    writer: Option<JoinHandle<()>>,
    stderr: Option<JoinHandle<()>>,
    reader_id: ThreadId,
    next_id: AtomicU64,
    stopped: bool,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Queues one record plus LF for the writer thread. `Closed` once stdin is closed or the writer
/// has stopped because the child is gone. A full queue means pi stopped reading: stdin closes,
/// pi is stopped, and the record is refused with `Stalled`.
fn write_record(stdin: &SharedStdin, child: &Mutex<Child>, record: &Value) -> Result<(), Error> {
    let mut line = serde_json::to_vec(record).map_err(io::Error::other)?;
    line.push(b'\n');
    let mut guard = lock(stdin);
    let queue = guard.as_ref().ok_or(Error::Closed)?;
    match queue.try_send(line) {
        Ok(()) => Ok(()),
        Err(TrySendError::Disconnected(_)) => Err(Error::Closed),
        Err(TrySendError::Full(_)) => {
            guard.take();
            drop(guard);
            stop_child(child);
            Err(Error::Stalled)
        }
    }
}

/// Kills the child unless it already ended. Under the lock, right after `try_wait` saw it
/// running: a reaped pid could be reused.
fn stop_child(child: &Mutex<Child>) {
    let mut child = lock(child);
    if matches!(child.try_wait(), Ok(None))
        && let Err(e) = child.kill()
    {
        log::debug!("pi_rpc: could not stop pi: {e}");
    }
}

/// Writes queued records in order, one `write_all` each; stdin closes when the queue does. A
/// write error means the child is gone: the rest of the queue is dropped.
fn write_stdin(mut pipe: ChildStdin, queue: mpsc::Receiver<Vec<u8>>) {
    for line in queue {
        if let Err(e) = pipe.write_all(&line).and_then(|()| pipe.flush()) {
            if e.kind() != io::ErrorKind::BrokenPipe {
                log::debug!("pi_rpc: writing to pi: {e}");
            }
            return;
        }
    }
}

impl Client {
    /// Spawns `program` with `TESSERA_FLAGS` + `extra_args`; `on_event` is called from a reader
    /// thread.
    pub fn spawn(
        config: Config,
        on_event: impl FnMut(Event) + Send + 'static,
    ) -> Result<Client, Error> {
        let made = match &config.agent {
            Some(agent) => Some(prepare_agent_dir(agent).map_err(Error::Spawn)?),
            None => None,
        };
        let mut command = Command::new(&config.program);
        match &config.agent {
            Some(agent) => command
                .args(agent_flags(&extension_path(agent)))
                .env_clear()
                .envs(child_env(std::env::vars_os(), &config, agent)),
            None => command
                .args(TESSERA_FLAGS)
                .envs(config.env.iter().map(|(k, v)| (k, v))),
        };
        command
            .args(&config.extra_args)
            .current_dir(&config.cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let (Some(agent), Some(made)) = (&config.agent, &made) {
            made.still_there(agent).map_err(Error::Spawn)?;
        }
        let mut child = command.spawn().map_err(|e| match e.kind() {
            // spawn also says NotFound for a missing working folder; that is not "pi not found".
            io::ErrorKind::NotFound if config.cwd.is_dir() => Error::NotFound {
                program: config.program.clone(),
            },
            _ => Error::Spawn(e),
        })?;
        let missing = || Error::Spawn(io::Error::other("child pipe missing"));
        let stdin = child.stdin.take().ok_or_else(missing)?;
        let stdout = child.stdout.take().ok_or_else(missing)?;
        let stderr = child.stderr.take().ok_or_else(missing)?;

        let (queue, queued) = mpsc::sync_channel(QUEUE_MAX);
        let writer = thread::Builder::new()
            .name("pi-rpc-writer".into())
            .spawn(move || write_stdin(stdin, queued))
            .map_err(Error::Spawn)?;
        let stdin: SharedStdin = Arc::new(Mutex::new(Some(queue)));
        let child = Arc::new(Mutex::new(child));

        let stderr = thread::Builder::new()
            .name("pi-rpc-stderr".into())
            .spawn(move || drain_stderr(stderr))
            .map_err(Error::Spawn)?;
        let reader = {
            let stdin = Arc::clone(&stdin);
            let child = Arc::clone(&child);
            thread::Builder::new()
                .name("pi-rpc-reader".into())
                .spawn(move || read_stdout(stdout, &stdin, &child, on_event))
                .map_err(Error::Spawn)?
        };
        Ok(Client {
            stdin,
            child,
            reader_id: reader.thread().id(),
            reader: Some(reader),
            writer: Some(writer),
            stderr: Some(stderr),
            next_id: AtomicU64::new(1),
            stopped: false,
        })
    }

    pub fn prompt(&self, message: &str) -> Result<(), Error> {
        let id = format!("tessera-{}", self.next_id.fetch_add(1, Ordering::Relaxed));
        write_record(
            &self.stdin,
            &self.child,
            &json!({"id": id, "type": "prompt", "message": message}),
        )
    }

    /// Answers a [`Event::ToolCall`] with the tool's result text.
    pub fn answer_tool(&self, id: &Value, result: &str) -> Result<(), Error> {
        write_record(
            &self.stdin,
            &self.child,
            &json!({"type": "extension_ui_response", "id": id, "value": result}),
        )
    }

    pub fn abort(&self) -> Result<(), Error> {
        write_record(&self.stdin, &self.child, &json!({"type": "abort"}))
    }

    /// Stops pi within `grace` in all: close stdin and wait a third of it, then SIGTERM and wait
    /// another third, then SIGKILL; the helper threads get what is left. The app's quit handler
    /// has a fixed budget, so no step may add its own. The `Exited` event can still arrive after
    /// this returns if a grandchild holds the child's stdout open.
    pub fn shutdown(mut self, grace: Duration) -> Result<(), Error> {
        self.stop(grace)
    }

    fn stop(&mut self, grace: Duration) -> Result<(), Error> {
        if self.stopped {
            return Ok(());
        }
        self.stopped = true;
        let start = Instant::now();
        let deadline = start + grace;
        let step = grace / 3;
        drop(lock(&self.stdin).take());

        // A late wakeup in the first phase must come out of the same quit budget.
        if !self.wait_exit(start + step)? {
            {
                // Signal under the lock, right after `try_wait` saw it running: a reaped pid
                // could be reused.
                let mut child = lock(&self.child);
                if child.try_wait()?.is_none() {
                    let pid = libc::pid_t::try_from(child.id()).map_err(io::Error::other)?;
                    // SAFETY: kill(2) takes plain integers; the pid is our unreaped child.
                    if unsafe { libc::kill(pid, libc::SIGTERM) } != 0 {
                        log::debug!("pi_rpc: SIGTERM failed: {}", io::Error::last_os_error());
                    }
                }
            }
            if !self.wait_exit(start + step * 2)? {
                let mut child = lock(&self.child);
                if child.try_wait()?.is_none() {
                    log::debug!("pi_rpc: child ignored SIGTERM; killing");
                    child.kill()?;
                    child.wait()?;
                }
            }
        }

        // Join helper threads only when they are done and we are not one of them: a grandchild
        // can keep the pipes open after the child died.
        if thread::current().id() == self.reader_id {
            return Ok(());
        }
        for slot in [&mut self.reader, &mut self.writer, &mut self.stderr] {
            if let Some(handle) = slot.take() {
                while !handle.is_finished() && Instant::now() < deadline {
                    thread::sleep(POLL.min(deadline.saturating_duration_since(Instant::now())));
                }
                if handle.is_finished() && handle.join().is_err() {
                    log::debug!("pi_rpc: helper thread panicked");
                }
            }
        }
        Ok(())
    }

    /// Polls for exit until the deadline, never holding the lock across a sleep.
    fn wait_exit(&self, deadline: Instant) -> Result<bool, Error> {
        loop {
            if lock(&self.child).try_wait()?.is_some() {
                return Ok(true);
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Ok(false);
            }
            thread::sleep(POLL.min(remaining));
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        if let Err(e) = self.stop(DROP_GRACE) {
            log::debug!("pi_rpc: shutdown on drop failed: {e}");
        }
    }
}

/// How many leading characters [`redact`] shows.
const REDACTED_PREFIX: usize = 24;

/// What pi writes outside a record, for a log: its length and the shape of its first
/// [`REDACTED_PREFIX`] characters as character classes only: every letter `x`, every digit `0`,
/// every whitespace character `_` and every other character `.`, so no text, punctuation or
/// spacing from a document (or a secret) survives.
pub fn redact(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let mut shape: String = text
        .chars()
        .take(REDACTED_PREFIX)
        .map(|c| match c {
            c if c.is_alphabetic() => 'x',
            c if c.is_numeric() => '0',
            c if c.is_whitespace() => '_',
            _ => '.',
        })
        .collect();
    if text.chars().nth(REDACTED_PREFIX).is_some() {
        shape.push('…');
    }
    format!("{} bytes: \"{shape}\"", bytes.len())
}

fn drain_stderr(stderr: impl Read) {
    drain_lines(stderr, |line, cut| {
        let cut = if cut { ", the rest dropped" } else { "" };
        log::debug!("pi stderr: {}{cut}", redact(line));
    });
}

/// Reads `reader` to its end, handing each line, LF removed, to `each`: at most
/// [`STDERR_LINE_MAX`] bytes of it, with `true` when the rest was read and dropped.
fn drain_lines(reader: impl Read, mut each: impl FnMut(&[u8], bool)) {
    let mut reader = BufReader::new(reader);
    let mut line = Vec::new();
    loop {
        line.clear();
        let limit = STDERR_LINE_MAX as u64 + 1;
        match (&mut reader).take(limit).read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        if let Some(whole) = line.strip_suffix(b"\n") {
            each(whole, false);
            continue;
        }
        if line.len() <= STDERR_LINE_MAX {
            // The stream ended without a final LF.
            each(&line, false);
            return;
        }
        each(&line[..STDERR_LINE_MAX], true);
        // The rest of the line, up to its LF, is read and dropped without being kept.
        loop {
            let (used, ended) = match reader.fill_buf() {
                Ok([]) | Err(_) => return,
                Ok(buffer) => match buffer.iter().position(|&byte| byte == b'\n') {
                    Some(at) => (at + 1, true),
                    None => (buffer.len(), false),
                },
            };
            reader.consume(used);
            if ended {
                break;
            }
        }
    }
}

fn read_stdout(
    stdout: impl Read,
    stdin: &SharedStdin,
    child: &Mutex<Child>,
    mut on_event: impl FnMut(Event),
) {
    let mut reader = BufReader::new(stdout);
    let mut line = Vec::new();
    loop {
        line.clear();
        match (&mut reader)
            .take(MAX_RECORD as u64 + 1)
            .read_until(b'\n', &mut line)
        {
            Ok(0) => break,
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => {
                log::debug!("pi_rpc: stdout read failed: {e}");
                break;
            }
        }
        let record = line.strip_suffix(b"\n").unwrap_or(&line);
        // At most `MAX_RECORD` bytes and its LF were read: more, and no LF yet, is too long.
        if record.len() > MAX_RECORD {
            drop(lock(stdin).take());
            stop_child(child);
            on_event(Event::Failed(format!(
                "pi sent a record over {MAX_RECORD} bytes"
            )));
            break;
        }
        let record = record.strip_suffix(b"\r").unwrap_or(record);
        if record.is_empty() {
            continue;
        }
        for event in handle_record(record, stdin, child) {
            on_event(event);
        }
    }

    let deadline = Instant::now() + EXIT_STATUS_WAIT;
    let code = loop {
        match lock(child).try_wait() {
            Ok(Some(status)) => break status.code(),
            Ok(None) if Instant::now() < deadline => {}
            Ok(None) | Err(_) => break None,
        }
        thread::sleep(POLL);
    };
    // pi's stdout is closed: nothing sent from now on can be answered, so later records are
    // refused (`Closed`) instead of queued, and the writer thread ends.
    drop(lock(stdin).take());
    on_event(Event::Exited(code));
}

fn str_field(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// Turns one record into events; answers dialog requests with a cancellation.
fn handle_record(record: &[u8], stdin: &SharedStdin, child: &Mutex<Child>) -> Vec<Event> {
    let value = match serde_json::from_slice::<Value>(record) {
        Ok(value) if value.is_object() => value,
        _ => {
            return vec![Event::Malformed(redact(record))];
        }
    };
    match value
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or_default()
    {
        "message_update" => {
            let update = &value["assistantMessageEvent"];
            if update["type"] == "text_delta" {
                return vec![Event::TextDelta(str_field(update, "delta"))];
            }
        }
        "message_end" => {
            let message = &value["message"];
            if message["role"] == "assistant" && message["stopReason"] == "error" {
                return vec![Event::AssistantError(str_field(message, "errorMessage"))];
            }
        }
        "tool_execution_start" => {
            return vec![Event::ToolStarted {
                name: str_field(&value, "toolName"),
            }];
        }
        "agent_end" => return vec![Event::AgentEnd],
        "agent_settled" => return vec![Event::Settled],
        "response" => {
            let command = str_field(&value, "command");
            if value["success"] != true {
                return vec![Event::CommandFailed {
                    command,
                    error: str_field(&value, "error"),
                }];
            }
            if command == "prompt" && value["data"]["disposition"] == "handled" {
                return vec![Event::PromptHandled];
            }
        }
        "extension_ui_request" => return handle_ui_request(&value, stdin, child),
        _ => {}
    }
    Vec::new()
}

fn handle_ui_request(request: &Value, stdin: &SharedStdin, child: &Mutex<Child>) -> Vec<Event> {
    match request
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or_default()
    {
        "input" if request["title"] == TOOL_CALL_TITLE => {
            let call = request
                .get("placeholder")
                .and_then(Value::as_str)
                .and_then(|text| serde_json::from_str::<Value>(text).ok());
            match call {
                Some(call) if call["tool"].is_string() => vec![Event::ToolCall {
                    id: request.get("id").cloned().unwrap_or(Value::Null),
                    name: str_field(&call, "tool"),
                    arguments: call.get("arguments").cloned().unwrap_or(Value::Null),
                }],
                _ => cancel(request, stdin, child),
            }
        }
        // Dialogs block pi until answered (pi `docs/rpc-extension-ui.md`).
        "select" | "confirm" | "input" | "editor" => cancel(request, stdin, child),
        "notify" => vec![Event::Status(str_field(request, "message"))],
        "setStatus" => vec![Event::Status(str_field(request, "statusText"))],
        // setWidget, setTitle, set_editor_text and anything newer: no response.
        _ => Vec::new(),
    }
}

fn cancel(request: &Value, stdin: &SharedStdin, child: &Mutex<Child>) -> Vec<Event> {
    let id = request.get("id").cloned().unwrap_or(Value::Null);
    let response = json!({"type": "extension_ui_response", "id": id, "cancelled": true});
    if let Err(e) = write_record(stdin, child, &response) {
        log::debug!("pi_rpc: could not cancel dialog: {e}");
    }
    Vec::new()
}

#[cfg(test)]
mod properties;

#[cfg(test)]
mod tests {
    /// Codex review 4: pi's stderr is read a bounded line at a time. A line with no end keeps
    /// at most [`super::STDERR_LINE_MAX`] bytes, the rest is read and dropped, and the lines after
    /// it still come.
    #[test]
    fn a_stderr_line_with_no_end_is_cut_and_the_drain_goes_on() {
        let long = vec![b'a'; 4 * super::STDERR_LINE_MAX];
        let input = [long.as_slice(), b"\nnext\n"].concat();
        let mut seen = Vec::new();
        super::drain_lines(input.as_slice(), |line, cut| seen.push((line.len(), cut)));
        assert_eq!(seen, vec![(super::STDERR_LINE_MAX, true), (4, false)]);
    }
}
