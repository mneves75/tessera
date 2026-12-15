//! One plugin process (10-plugins.md, PLUG-PROC-1, PLUG-RPC-1): started under Seatbelt, records
//! queued to a writer thread, read on a reader thread, deadlines kept by a watchdog thread that
//! kills a plugin that does not answer in time.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::thread;
use std::time::{Duration, Instant};

use futures::channel::oneshot;
use serde_json::{Value, json};

use crate::spawn::Child;
use crate::{Error, Hello, HostCall, MAX_CALLS, MAX_RECORD, Notification, PROTOCOL};

/// The sandbox every plugin runs under (ADR 0020).
pub const SANDBOX_EXEC: &str = "/usr/bin/sandbox-exec";
const POLL: Duration = Duration::from_millis(10);
/// The most records queued for a plugin's stdin; a plugin that lets more pile up is not reading
/// and is stopped (red team P2).
const QUEUE_MAX: usize = 256;
/// The most bytes queued for a plugin's stdin, by [`weight`]; past it the plugin is stopped as a
/// full queue stops it (audit 0.6.0).
const QUEUE_BYTES_MAX: usize = 64 << 20;

/// The system folders a plugin may read and run programs from (main session decision 2,
/// 2026-11-19); a script's interpreter must be inside one ([`crate::folder::approve`]). `/usr`
/// by its system folders only: `/usr/local` is Homebrew's and the user's (audit 0.6.0).
pub const SYSTEM_ROOTS: &[&str] = &[
    "/System",
    "/usr/bin",
    "/usr/lib",
    "/usr/libexec",
    "/usr/sbin",
    "/usr/share",
    "/bin",
    "/sbin",
    "/Library/Frameworks",
    "/Library/Apple",
];

/// Deny-default, reads by allowlist: the [`SYSTEM_ROOTS`], `/private/etc`, `/dev/null`,
/// `/dev/random`, `/dev/urandom`, the plugin's private copy and `plugins/Config`, plus the two
/// entries the `upper` sample and a `/bin/sh` plugin were found to need: the root folder itself
/// (dyld reads it at start) and `/private/var/select/sh` (the link `/bin/sh` reads to pick its
/// shell). Everything else is denied, `/private/tmp`, `/private/var/folders`, `/Users` and
/// `/Volumes` included. Programs start only from the same folders and inherit the profile;
/// writes only to `/dev/null`; no network, no Mach services, so no Launch Services, Apple Events
/// or XPC to act outside the sandbox. The dyld shared cache is under `/System`.
fn profile() -> String {
    let roots: String = SYSTEM_ROOTS
        .iter()
        .map(|root| format!(" (subpath \"{root}\")"))
        .collect();
    format!(
        r#"(version 1)
(deny default)
(allow process-fork)
(allow process-exec{roots} (subpath (param "PLUGIN_DIR")))
(allow file-read*{roots}
  (literal "/") (subpath "/private/etc") (literal "/private/var/select/sh")
  (literal "/dev/null") (literal "/dev/random") (literal "/dev/urandom")
  (subpath (param "PLUGIN_DIR")) (subpath (param "CONFIG_DIR")))
(allow file-write-data (literal "/dev/null"))
(allow sysctl-read
  (sysctl-name-prefix "hw.")
  (sysctl-name-prefix "vm.")
  (sysctl-name-prefix "machdep.cpu.")
  (sysctl-name-prefix "security.mac.sandbox")
  (sysctl-name "sysctl.proc_translated")
  (sysctl-name "kern.argmax")
  (sysctl-name "kern.boottime")
  (sysctl-name "kern.clockrate")
  (sysctl-name "kern.development")
  (sysctl-name "kern.hostname")
  (sysctl-name "kern.maxproc")
  (sysctl-name "kern.ngroups")
  (sysctl-name "kern.osproductversion")
  (sysctl-name "kern.osrelease")
  (sysctl-name "kern.ostype")
  (sysctl-name "kern.osvariant_status")
  (sysctl-name "kern.osversion")
  (sysctl-name "kern.safeboot")
  (sysctl-name "kern.secure_kernel")
  (sysctl-name "kern.singleuser")
  (sysctl-name "kern.usrstack")
  (sysctl-name "kern.usrstack64")
  (sysctl-name "kern.version")
  (sysctl-name "kern.waketime")
  (sysctl-name "kern.willshutdown"))
(allow signal (target self))
"#
    )
}

/// Whether `path` is inside one of the [`SYSTEM_ROOTS`].
pub fn in_system_roots(path: &Path) -> bool {
    SYSTEM_ROOTS.iter().any(|root| path.starts_with(root))
}

#[derive(Clone, Debug)]
pub struct Config {
    pub executable: PathBuf,
    /// The plugin's folder: its working folder, readable.
    pub dir: PathBuf,
    /// `plugins/Config`, readable for the plugin's settings; refused when it is a link.
    pub config_dir: PathBuf,
    pub home: PathBuf,
    /// The login shell's `PATH` (ADR 0012); only its folders inside the [`SYSTEM_ROOTS`], the
    /// ones the plugin may read, are kept.
    pub path: Option<String>,
    /// `SANDBOX_EXEC`, or another path in tests that check the refusal.
    pub sandbox: PathBuf,
    /// The longest a [`Hold`] pauses a deadline ([`HOLD_MAX`] outside tests).
    pub hold_max: Duration,
}

/// The longest a prompt holds a plugin's deadline (main session decision 6, 2026-11-19).
pub const HOLD_MAX: Duration = Duration::from_secs(10 * 60);

/// How the process ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Exit {
    /// It exited by itself, with its code when it had one.
    Ended(Option<i32>),
    /// Tessera killed it, and why.
    Killed(String),
}

type Pending = HashMap<u64, (Instant, String, oneshot::Sender<Result<Value, Error>>)>;

/// A record on its way to the plugin's stdin. A reply is serialized by the writer thread, off
/// the caller's (Tessera's UI) thread, and counts as an unanswered call until it is written.
enum Out {
    Line(Vec<u8>),
    Reply(Value, Result<Value, (i64, String)>),
}

/// The bytes `out` holds until it is written: a line's, or a reply's strings and values.
fn weight(out: &Out) -> usize {
    match out {
        Out::Line(line) => line.len(),
        Out::Reply(id, answer) => weight_reply(id, answer),
    }
}

fn weight_reply(id: &Value, answer: &Result<Value, (i64, String)>) -> usize {
    fn value(held: &Value) -> usize {
        size_of::<Value>()
            + match held {
                Value::String(text) => text.len(),
                Value::Array(items) => items.iter().map(value).sum(),
                Value::Object(map) => map.iter().map(|(key, item)| key.len() + value(item)).sum(),
                Value::Null | Value::Bool(_) | Value::Number(_) => 0,
            }
    }
    value(id)
        + match answer {
            Ok(result) => value(result),
            Err((_, message)) => message.len(),
        }
}

struct Shared {
    stdin: Mutex<Option<mpsc::SyncSender<Out>>>,
    child: Mutex<Child>,
    pending: Mutex<Pending>,
    killed: Mutex<Option<String>>,
    calls: AtomicUsize,
    /// The [`weight`] of every record queued and not yet written.
    queued: AtomicUsize,
    done: AtomicBool,
    /// The open [`Hold`], if any: since when, and the requests it pauses.
    held: Mutex<Option<(Instant, HashSet<u64>)>>,
    hold_max: Duration,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    fn send(&self, record: &Value) -> Result<(), Error> {
        let mut line = serde_json::to_vec(record).map_err(|e| Error::Protocol(e.to_string()))?;
        if line.len() > MAX_RECORD {
            return Err(Error::TooBig);
        }
        line.push(b'\n');
        self.queue(Out::Line(line))
    }

    /// Queues `out` for stdin; a full queue, by records or by bytes, stops the plugin, which is
    /// not reading. A single reply over `MAX_RECORD` becomes its RPC error before the byte bound
    /// runs, so one huge answer never kills a reading plugin.
    fn queue(&self, mut out: Out) -> Result<(), Error> {
        if let Out::Reply(id, answer) = &mut out
            && weight_reply(id, answer) > MAX_RECORD
            && reply_exceeds_max(id, answer)
        {
            *answer = Err(oversized_reply_error());
        }
        let weight = weight(&out);
        let full = {
            let guard = lock(&self.stdin);
            let queue = guard.as_ref().ok_or(Error::Closed)?;
            if self.queued.fetch_add(weight, Ordering::SeqCst) + weight > QUEUE_BYTES_MAX {
                Some(format!(
                    "it stopped reading its input (over {} MiB were waiting)",
                    QUEUE_BYTES_MAX >> 20
                ))
            } else {
                match queue.try_send(out) {
                    Ok(()) => return Ok(()),
                    Err(mpsc::TrySendError::Full(_)) => Some(format!(
                        "it stopped reading its input ({QUEUE_MAX} records were waiting)"
                    )),
                    Err(mpsc::TrySendError::Disconnected(_)) => None,
                }
            }
        };
        self.queued.fetch_sub(weight, Ordering::SeqCst);
        if let Some(why) = full {
            self.kill(why);
        }
        Err(Error::Closed)
    }

    /// Kills the process, once, and fails every pending request with `why`.
    fn kill(&self, why: String) {
        self.stop(why, false);
    }

    fn kill_if_leader_running(&self, why: String) {
        self.stop(why, true);
    }

    fn stop(&self, why: String, only_if_running: bool) {
        {
            let mut killed = lock(&self.killed);
            if killed.is_some() {
                return;
            }
            let child = lock(&self.child);
            if only_if_running && matches!(child.has_exited(), Ok(true)) {
                return;
            }
            *killed = Some(why.clone());
            if let Err(e) = child.kill() {
                log::debug!("plugin_rpc: kill failed: {e}");
            }
        }
        drop(lock(&self.stdin).take());
        for (_, (_, _, answer)) in lock(&self.pending).drain() {
            answer.send(Err(Error::Killed(why.clone()))).ok();
        }
    }

    fn finish(&self) -> io::Result<Option<ExitStatus>> {
        let killed = lock(&self.killed).is_some();
        lock(&self.child).finish(killed)
    }
}

/// A running plugin. Dropping it stops the process.
pub struct Plugin {
    shared: Arc<Shared>,
    next_id: AtomicU64,
    pid: u32,
}

/// Replies to a host call from its originating process, including during the handshake.
#[derive(Clone)]
pub struct Responder(Weak<Shared>);

impl Responder {
    pub fn respond(&self, id: Value, answer: Result<Value, String>) {
        if let Some(shared) = self.0.upgrade() {
            respond(&shared, id, answer);
        }
    }
}

impl Plugin {
    /// Starts the plugin under the sandbox; `on_call` gets each host call with its responder
    /// and `on_exit` the end of the process, both on the reader thread.
    pub fn start(
        config: &Config,
        mut on_call: impl FnMut(Value, HostCall, Responder) + Send + 'static,
        on_exit: impl FnOnce(Exit) + Send + 'static,
    ) -> Result<Plugin, Error> {
        if !config.sandbox.is_file() {
            return Err(Error::NoSandbox);
        }
        if std::fs::symlink_metadata(&config.config_dir)
            .is_ok_and(|meta| meta.file_type().is_symlink())
        {
            return Err(Error::Spawn(format!(
                "{} is a link",
                config.config_dir.display()
            )));
        }
        let real = |path: &Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
        // A login-PATH folder the plugin may not read (the home folder's nvm or pyenv, Homebrew)
        // is not searched either (red team P2).
        let path = config.path.as_deref().map(|path| {
            let kept: Vec<PathBuf> = std::env::split_paths(path)
                .filter(|dir| in_system_roots(&real(dir)))
                .collect();
            std::env::join_paths(kept).unwrap_or_default()
        });
        let args = [
            "-D".into(),
            param("PLUGIN_DIR", &real(&config.dir)),
            "-D".into(),
            param("CONFIG_DIR", &real(&config.config_dir)),
            "-p".into(),
            profile().into(),
            config.executable.clone().into_os_string(),
        ];
        let env = [
            (
                "PATH",
                path.unwrap_or_else(|| "/usr/bin:/bin:/usr/sbin:/sbin".into()),
            ),
            ("HOME", config.home.clone().into_os_string()),
            ("LANG", "en_US.UTF-8".into()),
            ("TESSERA_PLUGIN_DIR", config.dir.clone().into_os_string()),
        ];
        let spawned = crate::spawn::spawn(&config.sandbox, &args, &env, &config.dir)
            .map_err(|e| Error::Spawn(e.to_string()))?;
        let (child, stdin, stdout, stderr) =
            (spawned.child, spawned.stdin, spawned.stdout, spawned.stderr);
        let pid = child.id();
        let (queue, queued) = mpsc::sync_channel(QUEUE_MAX);
        let shared = Arc::new(Shared {
            stdin: Mutex::new(Some(queue)),
            child: Mutex::new(child),
            pending: Mutex::new(HashMap::new()),
            killed: Mutex::new(None),
            calls: AtomicUsize::new(0),
            queued: AtomicUsize::new(0),
            done: AtomicBool::new(false),
            held: Mutex::new(None),
            hold_max: config.hold_max,
        });
        let spawn = |name: &str, f: Box<dyn FnOnce() + Send>| {
            thread::Builder::new()
                .name(name.into())
                .spawn(f)
                .map(drop)
                .map_err(|e| Error::Spawn(e.to_string()))
        };
        let writer = Arc::clone(&shared);
        spawn(
            "plugin-writer",
            Box::new(move || write_stdin(stdin, queued, &writer)),
        )?;
        spawn("plugin-stderr", Box::new(move || drain_stderr(stderr)))?;
        let reader = Arc::clone(&shared);
        let responder = Responder(Arc::downgrade(&shared));
        spawn(
            "plugin-reader",
            Box::new(move || {
                read_stdout(
                    stdout,
                    &reader,
                    |id, call| on_call(id, call, responder.clone()),
                    on_exit,
                )
            }),
        )?;
        let watchdog = Arc::clone(&shared);
        spawn("plugin-watchdog", Box::new(move || watch(&watchdog)))?;
        Ok(Plugin {
            shared,
            next_id: AtomicU64::new(1),
            pid,
        })
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// Whether the process has ended.
    pub fn is_done(&self) -> bool {
        self.shared.done.load(Ordering::SeqCst)
    }

    /// Sends a request; its answer must come within `timeout` or the plugin is killed.
    pub fn request(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> impl Future<Output = Result<Value, Error>> + use<> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (answer, answered) = oneshot::channel();
        let record = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        lock(&self.shared.pending)
            .insert(id, (Instant::now() + timeout, method.to_owned(), answer));
        let sent = self.shared.send(&record);
        if let Err(e) = &sent {
            lock(&self.shared.pending).remove(&id);
            log::debug!("plugin_rpc: {method} not sent: {e}");
        }
        async move {
            sent?;
            answered.await.unwrap_or(Err(Error::Closed))
        }
    }

    /// The handshake and the two declarations: `initialize`, `getName`, `getFuncsArray`.
    pub async fn hello(&self, timeout: Duration) -> Result<Hello, Error> {
        let answer = self
            .request(
                "initialize",
                json!({"protocol": PROTOCOL, "host": "Tessera", "hostVersion": env!("CARGO_PKG_VERSION")}),
                timeout,
            )
            .await?;
        if answer.get("protocol").and_then(Value::as_str) != Some(PROTOCOL) {
            let error = Error::Protocol(format!(
                "it speaks {:?}, not {PROTOCOL:?}",
                answer.get("protocol")
            ));
            self.shared.kill(error.to_string());
            return Err(error);
        }
        let name = self.request("getName", json!({}), timeout).await?;
        let name = name
            .get("name")
            .and_then(Value::as_str)
            .map(crate::label)
            .filter(|name| !name.trim().is_empty())
            .ok_or_else(|| Error::Protocol("getName did not answer a name".into()))?;
        let items = self.request("getFuncsArray", json!({}), timeout).await?;
        Ok(Hello {
            name,
            items: crate::parse_items(&items)?,
        })
    }

    /// Runs the menu item at `index` (`PluginsManager::runPluginCommand`).
    pub fn run_command(
        &self,
        index: usize,
        timeout: Duration,
    ) -> impl Future<Output = Result<Value, Error>> + use<> {
        self.request("runCommand", json!({"index": index}), timeout)
    }

    /// `messageProc`: a message the plugin answers.
    pub fn message(
        &self,
        message: Value,
        timeout: Duration,
    ) -> impl Future<Output = Result<Value, Error>> + use<> {
        self.request("messageProc", json!({"message": message}), timeout)
    }

    /// `beNotified`, a JSON-RPC notification: no answer.
    pub fn notify(&self, notification: &Notification) -> Result<(), Error> {
        self.shared.send(&json!({
            "jsonrpc": "2.0",
            "method": "beNotified",
            "params": notification.params(),
        }))
    }

    /// Answers host call `id`: a result, or an error message.
    pub fn respond(&self, id: Value, answer: Result<Value, String>) {
        respond(&self.shared, id, answer);
    }

    /// Pauses the deadlines of the requests pending now, the one the plugin is serving while it
    /// waits on a Tessera prompt it caused, until the returned [`Hold`] is dropped or
    /// [`Config::hold_max`] passes; a request sent later keeps its own deadline. Each paused
    /// deadline then moves later by the time held, at most `hold_max` (main session decision 6,
    /// 2026-11-19). One hold at a time: `None` while another is open.
    pub fn hold(&self) -> Option<Hold> {
        let mut held = lock(&self.shared.held);
        if held.is_some() {
            return None;
        }
        let paused = lock(&self.shared.pending).keys().copied().collect();
        *held = Some((Instant::now(), paused));
        Some(Hold {
            shared: Arc::clone(&self.shared),
        })
    }

    /// Kills the process now; pending requests fail with `why`.
    pub fn kill(&self, why: &str) {
        self.shared.kill(why.to_owned());
    }

    /// Closes stdin and waits up to `grace` for the plugin to exit, then kills it.
    pub fn shutdown(&self, grace: Duration) {
        Self::shutdown_all([self], grace);
    }

    /// Closes every stdin before giving the plugins one shared grace period. Forces the remaining
    /// groups to stop, then polls briefly for their reaps while the caller is still alive.
    pub fn shutdown_all<'a>(plugins: impl IntoIterator<Item = &'a Self>, grace: Duration) {
        let mut plugins: Vec<_> = plugins.into_iter().collect();
        for plugin in &plugins {
            drop(lock(&plugin.shared.stdin).take());
        }
        Self::wait_for_groups(&mut plugins, grace);
        for plugin in &plugins {
            plugin
                .shared
                .kill_if_leader_running(format!("it did not exit within {grace:?} of shutdown"));
        }
        // Leave room in Tessera's 200 ms quit budget after its 100 ms grace.
        Self::wait_for_groups(&mut plugins, Duration::from_millis(50));
    }

    fn wait_for_groups(plugins: &mut Vec<&Self>, grace: Duration) {
        let deadline = Instant::now() + grace;
        loop {
            plugins.retain(|plugin| matches!(plugin.shared.finish(), Ok(None)));
            let left = deadline.saturating_duration_since(Instant::now());
            if plugins.is_empty() || left.is_zero() {
                return;
            }
            thread::sleep(POLL.min(left));
        }
    }
}

/// Paused deadlines ([`Plugin::hold`]); dropping it resumes them.
pub struct Hold {
    shared: Arc<Shared>,
}

impl Drop for Hold {
    fn drop(&mut self) {
        let mut held = lock(&self.shared.held);
        if let Some((since, paused)) = held.take() {
            let shift = since.elapsed().min(self.shared.hold_max);
            for (id, (deadline, _, _)) in lock(&self.shared.pending).iter_mut() {
                if paused.contains(id) {
                    *deadline += shift;
                }
            }
        }
    }
}

impl Drop for Plugin {
    fn drop(&mut self) {
        if lock(&self.shared.killed).is_none() {
            self.shutdown(Duration::from_millis(200));
        }
    }
}

fn param(name: &str, path: &Path) -> std::ffi::OsString {
    let mut arg = std::ffi::OsString::from(format!("{name}="));
    arg.push(path.as_os_str());
    arg
}

fn respond(shared: &Shared, id: Value, answer: Result<Value, String>) {
    let answer = answer.map_err(|message| (-32000, message));
    if let Err(e) = shared.queue(Out::Reply(id, answer)) {
        log::debug!("plugin_rpc: answer not sent: {e}");
    }
}

fn oversized_reply_error() -> (i64, String) {
    (-32000, format!("the answer is over {MAX_RECORD} bytes"))
}

fn reply_record(id: &Value, answer: Result<&Value, (i64, &str)>) -> Value {
    match answer {
        Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
        Err((code, message)) => {
            json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
        }
    }
}

/// Measures whether the serialized reply exceeds `MAX_RECORD`, stopping as soon as it does.
fn reply_exceeds_max(id: &Value, answer: &Result<Value, (i64, String)>) -> bool {
    struct BoundedCount(usize);
    impl Write for BoundedCount {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0 = self.0.saturating_add(buf.len());
            if self.0 > MAX_RECORD {
                return Err(io::Error::other("too big"));
            }
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let view = match answer {
        Ok(result) => Ok(result),
        Err((code, message)) => Err((*code, message.as_str())),
    };
    serde_json::to_writer(BoundedCount(0), &reply_record(id, view)).is_err()
}

/// A reply's line: an answer over `MAX_RECORD` becomes an error saying so.
fn reply_line(id: &Value, answer: Result<Value, (i64, String)>) -> Vec<u8> {
    let view = match &answer {
        Ok(result) => Ok(result),
        Err((code, message)) => Err((*code, message.as_str())),
    };
    let mut line = serde_json::to_vec(&reply_record(id, view)).unwrap_or_default();
    if line.is_empty() || line.len() > MAX_RECORD {
        let (code, message) = oversized_reply_error();
        line = serde_json::to_vec(&reply_record(id, Err((code, &message)))).unwrap_or_default();
    }
    line.push(b'\n');
    line
}

fn write_stdin(mut pipe: File, queue: mpsc::Receiver<Out>, shared: &Shared) {
    for out in queue {
        let weight = weight(&out);
        let (line, reply) = match out {
            Out::Line(line) => (line, false),
            Out::Reply(id, answer) => (reply_line(&id, answer), true),
        };
        let written = pipe.write_all(&line).and_then(|()| pipe.flush());
        shared.queued.fetch_sub(weight, Ordering::SeqCst);
        if reply {
            // Written, or never will be: either way no longer unanswered.
            shared
                .calls
                .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
                .ok();
        }
        if written.is_err() {
            return;
        }
    }
}

fn drain_stderr(mut stderr: impl Read) {
    if let Ok(bytes) = io::copy(&mut stderr, &mut io::sink())
        && bytes > 0
    {
        log::debug!("plugin stderr: {bytes} bytes");
    }
}

fn watch(shared: &Shared) {
    while !shared.done.load(Ordering::SeqCst) {
        // The leader may exit while a descendant still has stdout open.
        let _ = shared.finish();
        let now = Instant::now();
        let late = {
            let held = lock(&shared.held);
            // A held request's deadline is later by the time held so far, at most `hold_max`.
            let shift = |id: &u64| match &*held {
                Some((since, paused)) if paused.contains(id) => {
                    since.elapsed().min(shared.hold_max)
                }
                _ => Duration::ZERO,
            };
            lock(&shared.pending)
                .iter()
                .find(|(id, (deadline, _, _))| *deadline + shift(id) <= now)
                .map(|(_, (_, method, _))| method.clone())
        };
        if let Some(method) = late {
            shared.kill(format!("it did not answer {method} in time"));
        }
        thread::sleep(POLL);
    }
}

fn read_stdout(
    stdout: impl Read,
    shared: &Shared,
    mut on_call: impl FnMut(Value, HostCall),
    on_exit: impl FnOnce(Exit),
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
            Err(_) => break,
        }
        // At most `MAX_RECORD` bytes and its LF were read: more, and no LF yet, is too long.
        let record = line.strip_suffix(b"\n").unwrap_or(&line);
        if record.len() > MAX_RECORD {
            shared.kill(format!("it sent a record over {MAX_RECORD} bytes"));
            break;
        }
        if !record.iter().all(u8::is_ascii_whitespace) {
            handle(record, shared, &mut on_call);
        }
    }
    // Its output is closed: a plugin still running after that cannot be talked to.
    let deadline = Instant::now() + Duration::from_secs(2);
    let code = loop {
        match shared.finish() {
            Ok(Some(status)) => break status.code(),
            Ok(None) if Instant::now() >= deadline => {
                shared.kill_if_leader_running("it closed its output but kept running".into());
            }
            Ok(None) => {}
            Err(_) => break None,
        }
        thread::sleep(POLL);
    };
    drop(lock(&shared.stdin).take());
    for (_, (_, _, answer)) in lock(&shared.pending).drain() {
        answer.send(Err(Error::Closed)).ok();
    }
    shared.done.store(true, Ordering::SeqCst);
    on_exit(match lock(&shared.killed).clone() {
        Some(why) => Exit::Killed(why),
        None => Exit::Ended(code),
    });
}

fn handle(record: &[u8], shared: &Shared, on_call: &mut impl FnMut(Value, HostCall)) {
    let Ok(value) = serde_json::from_slice::<Value>(record) else {
        log::debug!("plugin_rpc: invalid JSON record ({} bytes)", record.len());
        return;
    };
    let id = value.get("id").cloned().unwrap_or(Value::Null);
    if let Some(method) = value.get("method").and_then(Value::as_str) {
        if id.is_null() {
            // A notification from the plugin: none is defined.
            return;
        }
        // Every call counts until its reply, error or not, is written (red team P2). With the cap
        // reached even a refusal would be one reply too many, so the plugin is stopped (main
        // session decision 6, 2026-11-19).
        if shared.calls.fetch_add(1, Ordering::SeqCst) >= MAX_CALLS {
            shared.calls.fetch_sub(1, Ordering::SeqCst);
            shared.kill(format!(
                "it made another call with {MAX_CALLS} calls unanswered"
            ));
            return;
        }
        match HostCall::parse(method, value.get("params").unwrap_or(&Value::Null)) {
            Ok(call) => on_call(id, call),
            Err(refusal) => {
                shared.queue(Out::Reply(id, Err(refusal))).ok();
            }
        }
        return;
    }
    let Some(id) = id.as_u64() else { return };
    let Some((_, _, answer)) = lock(&shared.pending).remove(&id) else {
        return;
    };
    let result = match (value.get("result"), value.get("error")) {
        (_, Some(error)) => Err(Error::Remote {
            code: error.get("code").and_then(Value::as_i64).unwrap_or(0),
            message: error
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
        }),
        (Some(result), None) => Ok(result.clone()),
        (None, None) => Err(Error::Protocol("an answer with no result".into())),
    };
    answer.send(result).ok();
}

#[cfg(test)]
mod tests;
