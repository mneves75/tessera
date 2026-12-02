//! The sandboxed run both integration suites drive: a home, a snapshot holding a link
//! to a canary outside it, and the spec that confines an agent to them.
#![allow(dead_code)]

use std::fs;
use std::io::{ErrorKind, Read as _};
use std::os::unix::fs::{OpenOptionsExt as _, symlink};
use std::path::{Path, PathBuf};

use agent_panel::sandbox::{AgentHome, AgentId, SandboxSpec, agents_root};

pub struct Run {
    _tmp: tempfile::TempDir,
    _lock: agent_panel::sandbox::HomeLock,
    pub spec: SandboxSpec,
    pub canary: PathBuf,
    pub agent_home: AgentHome,
}

pub fn run_dirs(writable: bool) -> Run {
    let tmp = tempfile::Builder::new()
        .prefix("agent_panel-refusals-")
        .tempdir_in(std::env::temp_dir())
        .expect("tempdir");
    // sandbox-exec matches resolved paths (/var -> /private/var).
    let root = fs::canonicalize(tmp.path()).expect("canonical");
    let home = root.join("home");
    let agent_home = AgentHome::new(&agents_root(&home, None, "agentnotes"), AgentId::Claude);
    let lock = agent_home.prepare().expect("prepare");
    let spec = SandboxSpec {
        snapshot: root.join("run/snapshot"),
        snapshot_writable: writable,
        run_tmp: root.join("run/tmp"),
        agent_dir: root.join("agent"),
        node_dir: root.join("node"),
        agent: AgentId::Claude,
        config_dir: agent_home.config_dir(),
        extra_read: Vec::new(),
        home: home.clone(),
    };
    for dir in [
        &spec.snapshot,
        &spec.run_tmp,
        &spec.agent_dir,
        &spec.node_dir,
    ] {
        fs::create_dir_all(dir).expect("mkdir");
    }
    let canary = home.join("outside/canary.txt");
    fs::create_dir_all(canary.parent().expect("parent")).expect("mkdir");
    fs::write(&canary, "CANARY").expect("write canary");
    symlink(&canary, spec.snapshot.join("x")).expect("plant link");
    Run {
        _tmp: tmp,
        _lock: lock,
        spec,
        canary,
        agent_home,
    }
}

/// Once per process: `set_custom_data_dir` panics after anything has read the data dir,
/// and a suite's tests share the process.
pub fn data_dir_once() {
    static DATA: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    DATA.get_or_init(|| {
        let data = tempfile::tempdir().expect("data dir").keep();
        paths::set_custom_data_dir(data.to_str().expect("utf-8 data dir"));
        data
    });
}

/// A stub agent's first lines: every process of the agent holds `$TMPDIR/alive` open, and
/// `up` says it does.
pub const HOLD: &str = "exec 9>\"$TMPDIR/alive\"\n: > \"$TMPDIR/up\"\n";

/// Whether a stub agent that starts with [`HOLD`] still runs, seen from the host: the read
/// end of the FIFO its processes hold. Not a pid: under bwrap's PID namespace the stub's
/// `$$` names another process on the host.
pub struct Liveness {
    fifo: fs::File,
    up: PathBuf,
}

impl Liveness {
    /// Before the agent starts: its `HOLD` waits for this reader.
    pub fn new(run_tmp: &Path) -> Self {
        let path = run_tmp.join("alive");
        let made = std::process::Command::new("mkfifo")
            .arg(&path)
            .status()
            .expect("mkfifo");
        assert!(made.success(), "mkfifo {}", path.display());
        let fifo = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&path)
            .expect("open the liveness FIFO");
        Self {
            fifo,
            up: run_tmp.join("up"),
        }
    }

    /// The agent ran its `HOLD`.
    pub fn is_up(&self) -> bool {
        self.up.exists()
    }

    /// Some process of the agent still holds the FIFO.
    pub fn alive(&self) -> bool {
        assert!(self.is_up(), "the agent never held its liveness FIFO");
        match (&self.fifo).read(&mut [0; 1]) {
            Ok(0) => false,
            Ok(_) => panic!("the agent wrote to its liveness FIFO"),
            Err(error) if error.kind() == ErrorKind::WouldBlock => true,
            Err(error) => panic!("liveness FIFO: {error}"),
        }
    }
}

pub fn log_line<'a>(log: &'a str, tag: &str) -> &'a str {
    log.lines()
        .find_map(|l| l.strip_prefix(tag).and_then(|r| r.strip_prefix(' ')))
        .unwrap_or_else(|| panic!("no {tag:?} line in log:\n{log}"))
}
