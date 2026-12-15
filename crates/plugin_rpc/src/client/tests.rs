use super::*;
use crate::FuncItem;
use futures::executor::block_on;
use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::process::CommandExt as _;
use std::process::{Command, Stdio};
use std::sync::mpsc::Receiver;

const LONG: Duration = Duration::from_secs(20);

/// A fake home with `plugins/<name>/run` holding `script`, and `secret.txt` in the home.
struct Rig {
    _tmp: tempfile::TempDir,
    home: PathBuf,
    config: Config,
}

fn rig(script: &str) -> Rig {
    let tmp = tempfile::tempdir().expect("tmp");
    let home = fs::canonicalize(tmp.path()).expect("real").join("home");
    let dir = home.join("plugins").join("p");
    let config_dir = home.join("plugins").join("Config");
    fs::create_dir_all(&dir).expect("dir");
    fs::create_dir_all(&config_dir).expect("dir");
    fs::write(home.join("secret.txt"), "secret").expect("secret");
    let executable = dir.join("run");
    fs::write(&executable, script).expect("script");
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o755)).expect("chmod");
    let config = Config {
        executable,
        dir,
        config_dir,
        home: home.clone(),
        path: None,
        sandbox: PathBuf::from(SANDBOX_EXEC),
        hold_max: HOLD_MAX,
    };
    Rig {
        _tmp: tmp,
        home,
        config,
    }
}

type Calls = Receiver<(Value, HostCall)>;

fn start(config: &Config) -> (Plugin, Calls, Receiver<Exit>) {
    let (call_tx, calls) = mpsc::channel();
    let (exit_tx, exits) = mpsc::channel();
    let plugin = Plugin::start(
        config,
        move |id, call, _| {
            call_tx.send((id, call)).ok();
        },
        move |exit| {
            exit_tx.send(exit).ok();
        },
    )
    .expect("started");
    (plugin, calls, exits)
}

const HELLO: &str = r#"#!/bin/sh
read l; echo '{"jsonrpc":"2.0","id":1,"result":{"protocol":"tessera-plugin/1"}}'
read l; echo '{"jsonrpc":"2.0","id":2,"result":{"name":"Shell"}}'
read l; echo '{"jsonrpc":"2.0","id":3,"result":{"items":[{"name":"Go","shortcut":{"alt":true,"key":"g"}},{"separator":true}]}}'
while read l; do :; done
"#;

/// PLUG-RPC-1: the handshake names the protocol, then the name and the items.
#[test]
fn hello_reads_the_name_and_items_and_shutdown_ends_it() {
    let rig = rig(HELLO);
    let (plugin, _, exits) = start(&rig.config);
    let hello = block_on(plugin.hello(LONG)).expect("hello");
    assert_eq!(hello.name, "Shell");
    assert_eq!(hello.items.len(), 2);
    assert_eq!(hello.items[1], FuncItem::Separator);
    plugin.notify(&Notification::Ready).expect("notified");
    plugin.shutdown(LONG);
    assert_eq!(exits.recv_timeout(LONG), Ok(Exit::Ended(Some(0))));
    assert!(plugin.is_done());
}

#[test]
fn another_protocol_is_refused_and_killed() {
    let rig = rig(
        "#!/bin/sh\nread l; echo '{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"protocol\":\"tessera-plugin/2\"}}'\nwhile read l; do :; done\n",
    );
    let (plugin, _, exits) = start(&rig.config);
    assert!(matches!(
        block_on(plugin.hello(LONG)),
        Err(Error::Protocol(_))
    ));
    assert!(matches!(exits.recv_timeout(LONG), Ok(Exit::Killed(_))));
}

/// PLUG-RPC-2, red team R5 and R6: a plugin past its deadline is killed with its children, and
/// the request fails instead of waiting.
#[test]
fn a_stuck_plugin_is_killed_at_its_deadline() {
    let rig = rig("#!/bin/sh\nread l\nsleep 60\n");
    let (plugin, _, exits) = start(&rig.config);
    let started = Instant::now();
    let answer = block_on(plugin.run_command(0, Duration::from_millis(300)));
    assert!(
        matches!(answer, Err(Error::Killed(ref why)) if why.contains("runCommand")),
        "{answer:?}"
    );
    assert!(matches!(exits.recv_timeout(LONG), Ok(Exit::Killed(_))));
    // The sleeping child went with the group: the exit came well before LONG.
    assert!(started.elapsed() < Duration::from_secs(10));
    assert!(matches!(
        block_on(plugin.run_command(0, LONG)),
        Err(Error::Closed)
    ));
}

/// PLUG-HOST-1 and red team R5: host calls reach the caller and are answered; an unknown method
/// is refused by the client itself.
#[test]
fn host_calls_are_answered_and_unknown_ones_refused() {
    let rig = rig(r#"#!/bin/sh
echo '{"jsonrpc":"2.0","id":"c2","method":"deleteFile","params":{}}'
read -r refusal
echo '{"jsonrpc":"2.0","id":"c1","method":"getText"}'
read -r answer
read request
printf '{"jsonrpc":"2.0","id":1,"result":[%s,%s]}\n' "$answer" "$refusal"
while read l; do :; done
"#);
    let (plugin, calls, _) = start(&rig.config);
    let (id, call) = calls.recv_timeout(LONG).expect("a call");
    assert_eq!(call, HostCall::GetText);
    plugin.respond(id, Ok(json!("hello")));
    let echoed = block_on(plugin.message(json!("echo"), LONG)).expect("answer");
    assert_eq!(
        echoed[0],
        json!({"jsonrpc": "2.0", "id": "c1", "result": "hello"})
    );
    assert_eq!(echoed[1]["error"]["code"], json!(-32601));
    assert!(
        calls.try_recv().is_err(),
        "the unknown method never reached the host"
    );
}

/// Red team R5: a record past the cap kills the plugin.
#[test]
fn an_oversized_record_kills_the_plugin() {
    // /dev/zero is not on the read allowlist; `yes` makes the bytes.
    let rig = rig("#!/bin/sh\nyes a | tr -d '\\n' | head -c 5000000\nwhile :; do sleep 1; done\n");
    let (_plugin, _, exits) = start(&rig.config);
    let exit = exits.recv_timeout(LONG).expect("exit");
    assert!(
        matches!(exit, Exit::Killed(ref why) if why.contains("over")),
        "{exit:?}"
    );
}

#[test]
fn no_sandbox_no_start() {
    let mut rig = rig(HELLO);
    rig.config.sandbox = rig.home.join("no-sandbox-exec");
    let started = Plugin::start(&rig.config, |_, _, _| {}, |_| {});
    assert!(matches!(started, Err(Error::NoSandbox)));
}

/// Red team R1 and R2, ADR 0020: sandboxed, the plugin cannot write a file, read the home folder
/// beyond its own folders, or connect; the same script unsandboxed does all three (positive
/// control).
#[test]
fn the_sandbox_denies_writes_home_reads_and_network() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("listen");
    listener.set_nonblocking(true).expect("nonblocking");
    let port = listener.local_addr().expect("addr").port();
    let script = format!(
        r#"#!/bin/sh
w=no; touch "$HOME/written" 2>/dev/null && w=yes
r=no; cat "$HOME/secret.txt" >/dev/null 2>&1 && r=yes
o=no; cat "$TESSERA_PLUGIN_DIR/run" >/dev/null 2>&1 && o=yes
n=no; /usr/bin/nc -z -G 2 127.0.0.1 {port} 2>/dev/null && n=yes
read l; echo '{{"jsonrpc":"2.0","id":1,"result":{{"protocol":"tessera-plugin/1"}}}}'
read l; echo "{{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{{\"name\":\"w=$w r=$r o=$o n=$n\"}}}}"
read l; echo '{{"jsonrpc":"2.0","id":3,"result":{{"items":[]}}}}'
while read l; do :; done
"#
    );
    let rig = rig(&script);
    let (plugin, _, _) = start(&rig.config);
    let hello = block_on(plugin.hello(LONG)).expect("hello");
    assert_eq!(hello.name, "w=no r=no o=yes n=no");
    assert!(!rig.home.join("written").exists());
    assert!(
        listener.accept().is_err(),
        "no connection reached the listener"
    );

    let control = Command::new(&rig.config.executable)
        .env_clear()
        .env("HOME", &rig.home)
        .env("PATH", "/usr/bin:/bin")
        .env("TESSERA_PLUGIN_DIR", &rig.config.dir)
        .stdin(Stdio::null())
        .output()
        .expect("control");
    assert!(control.status.success());
    let out = String::from_utf8_lossy(&control.stdout);
    assert!(out.contains("w=yes r=yes o=yes n=yes"), "{out}");
    assert!(rig.home.join("written").exists());
}

/// Audit 0.5.1 (confirmed finding `plugin_rpc:client:profile-unfiltered-sysctl-read`): the
/// narrowed Seatbelt `sysctl-read` allowlist refuses `KERN_PROC_ALL` host process-table
/// enumeration with `EPERM`, while the same binary succeeds unsandboxed (positive control).
#[test]
fn the_sandbox_denies_kern_proc_all_enumeration() {
    let dir = tempfile::tempdir().expect("tmp");
    let real = std::fs::canonicalize(dir.path()).expect("real");
    let src = real.join("probe.c");
    let exe = real.join("probe");
    std::fs::write(
        &src,
        r#"
#include <errno.h>
#include <stdio.h>
#include <sys/sysctl.h>
int main(void) {
    int mib[3] = { CTL_KERN, KERN_PROC, KERN_PROC_ALL };
    size_t len = 0;
    if (sysctl(mib, 3, NULL, &len, NULL, 0) == 0) {
        printf("ALLOWED\n");
        return 0;
    }
    printf("DENIED %d\n", errno);
    return 1;
}
"#,
    )
    .expect("write probe");
    let compiled = Command::new("/usr/bin/cc")
        .args(["-O2", "-o"])
        .arg(&exe)
        .arg(&src)
        .status()
        .expect("cc");
    assert!(compiled.success(), "compile probe");

    let control = Command::new(&exe).output().expect("control");
    assert!(
        control.status.success() && String::from_utf8_lossy(&control.stdout).contains("ALLOWED"),
        "unsandboxed positive control failed: {:?}",
        control
    );

    let sandboxed = Command::new(SANDBOX_EXEC)
        .arg("-D")
        .arg(format!("PLUGIN_DIR={}", real.display()))
        .arg("-D")
        .arg(format!("CONFIG_DIR={}", real.display()))
        .arg("-p")
        .arg(super::profile())
        .arg(&exe)
        .output()
        .expect("sandbox-exec");
    let out = String::from_utf8_lossy(&sandboxed.stdout);
    assert!(
        !sandboxed.status.success() && out.contains(&format!("DENIED {}", libc::EPERM)),
        "expected EPERM under plugin Seatbelt profile, got status={:?} stdout={out:?} stderr={:?}",
        sandboxed.status,
        String::from_utf8_lossy(&sandboxed.stderr),
    );
}

/// Red team P2 (resources): a plugin that never reads its input is stopped once Tessera's queue
/// to it is full, instead of the queue growing without limit. (Calls it makes are bounded by
/// the cap of 64 unanswered, `a_call_past_the_cap_stops_the_plugin`; notifications fill the
/// queue here.)
#[test]
fn a_plugin_that_does_not_read_is_stopped() {
    let rig = rig("#!/bin/sh\nsleep 60\n");
    let (plugin, _, exits) = start(&rig.config);
    let mut sent = 0;
    while sent < 100_000 && plugin.notify(&Notification::Ready).is_ok() {
        sent += 1;
    }
    let exit = exits
        .recv_timeout(LONG)
        .expect("stopped before its sleep ends");
    assert!(
        matches!(exit, Exit::Killed(ref why) if why.contains("read")),
        "{exit:?}"
    );
}

/// Audit 0.6.0: replies queued for a plugin that does not read are bounded by bytes as well as
/// by count. Each 3 MiB reply is under the record cap, so it is queued whole; the first one
/// fills the pipe and blocks the writer. The plugin is stopped once 64 MiB wait, so what is held
/// stays under that bound plus one reply; unbounded, all 63 replies (189 MiB) were held.
#[test]
fn replies_a_plugin_does_not_read_are_bounded_by_bytes() {
    const REPLY: usize = 3 * 1024 * 1024;
    let rig = rig(r#"#!/bin/sh
i=0
while [ $i -lt 63 ]; do
  echo "{\"jsonrpc\":\"2.0\",\"id\":$i,\"method\":\"getText\"}"
  i=$((i+1))
done
sleep 60
"#);
    let (plugin, calls, exits) = start(&rig.config);
    let mut queued = 0;
    while lock(&plugin.shared.killed).is_none() && queued < 63 {
        let (id, _) = calls.recv_timeout(LONG).expect("a call");
        plugin.respond(id, Ok(Value::String("a".repeat(REPLY))));
        queued += 1;
    }
    assert!(
        lock(&plugin.shared.killed).is_some(),
        "not stopped with {queued} replies ({} MiB) queued",
        (queued * REPLY) >> 20
    );
    assert!(
        (queued - 1) * REPLY <= 64 << 20,
        "{queued} replies were queued"
    );
    let exit = exits.recv_timeout(LONG).expect("exit");
    assert!(
        matches!(exit, Exit::Killed(ref why) if why.contains("MiB")),
        "{exit:?}"
    );
}

/// Review fix: one oversized reply (> MAX_RECORD, even > 64 MiB) returns the RPC error to a
/// reading plugin instead of tripping the accumulated-queue kill.
#[test]
fn an_oversized_single_reply_returns_an_rpc_error_without_killing() {
    let rig = rig(r#"#!/bin/sh
echo '{"jsonrpc":"2.0","id":1,"method":"getText"}'
IFS= read -r reply
case "$reply" in
  *'"error"'*'the answer is over 4194304 bytes'*) status="error-received" ;;
  *) status="unexpected" ;;
esac
echo "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"showMessage\",\"params\":{\"title\":\"seen\",\"text\":\"$status\"}}"
IFS= read -r _
"#);
    let (plugin, calls, exits) = start(&rig.config);
    let (id1, _) = calls.recv_timeout(LONG).expect("first call");
    plugin.respond(id1, Ok(Value::String("a".repeat(65 << 20))));
    let (id2, call2) = calls
        .recv_timeout(LONG)
        .expect("second call after oversized reply");
    let HostCall::ShowMessage { text, .. } = call2 else {
        panic!("expected showMessage, got {call2:?}");
    };
    assert_eq!(text, "error-received");
    plugin.respond(id2, Ok(Value::Null));
    let exit = exits.recv_timeout(LONG).expect("exit");
    assert_eq!(exit, Exit::Ended(Some(0)));
}

/// A script that reports `$1`-style checks as its name: each check is `label=command`, run in
/// the sandbox, answering `label=yes` or `label=no`.
fn reporter(checks: &[(&str, &str)]) -> String {
    let mut script = String::from("#!/bin/sh\n");
    let mut name = Vec::new();
    for (label, command) in checks {
        script.push_str(&format!(
            "{label}=no; {command} >/dev/null 2>&1 && {label}=yes\n"
        ));
        name.push(format!("{label}=${label}"));
    }
    script.push_str(&format!(
        r#"read l; echo '{{"jsonrpc":"2.0","id":1,"result":{{"protocol":"tessera-plugin/1"}}}}'
read l; echo "{{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{{\"name\":\"{}\"}}}}"
read l; echo '{{"jsonrpc":"2.0","id":3,"result":{{"items":[]}}}}'
while read l; do :; done
"#,
        name.join(" ")
    ));
    script
}

/// Red team P2 (sandbox reads): a login-PATH folder inside the home folder is not readable, and
/// is not on the plugin's PATH; folders outside the home folder stay readable.
#[test]
fn a_home_path_folder_is_not_readable() {
    let mut rig = rig(&reporter(&[
        ("h", "cat \"$HOME/bin/tool\""),
        ("p", "echo \"$PATH\" | grep -q \"$HOME\""),
        ("s", "cat /usr/bin/true"),
    ]));
    let bin = rig.home.join("bin");
    fs::create_dir_all(&bin).expect("bin");
    fs::write(bin.join("tool"), "a tool").expect("tool");
    rig.config.path = Some(format!("{}:/usr/bin:/bin", bin.display()));
    let (plugin, _, _) = start(&rig.config);
    assert_eq!(
        block_on(plugin.hello(LONG)).expect("hello").name,
        "h=no p=no s=yes"
    );
}

/// Red team P2 (sandbox reads): a `Config` folder that is a link is refused; the plugin does not
/// start.
#[test]
fn a_linked_config_folder_is_refused() {
    let mut rig = rig(HELLO);
    let linked = rig.home.join("plugins").join("Config-link");
    std::os::unix::fs::symlink(&rig.home, &linked).expect("link");
    rig.config.config_dir = linked;
    let started = Plugin::start(&rig.config, |_, _, _| {}, |_| {});
    assert!(
        matches!(started, Err(Error::Spawn(ref why)) if why.contains("link")),
        "{:?}",
        started.err()
    );
}

/// Red team P2 (descriptors): a descriptor Tessera holds open without close-on-exec does not
/// reach the plugin; only stdin, stdout and stderr do.
#[test]
fn a_plugin_inherits_only_its_three_pipes() {
    let file = tempfile::tempfile().expect("tmp");
    let fd = std::os::fd::AsRawFd::as_raw_fd(&file);
    // SAFETY: `fd` is `file`'s, open until `file` drops at the end of the test; `F_SETFD` takes
    // the flags as a plain int.
    unsafe { libc::fcntl(fd, libc::F_SETFD, 0) };
    // A redirection from the descriptor, so the check needs no read of /dev/fd.
    let rig = rig(&reporter(&[("i", &format!(": <&{fd}")), ("o", ": >&2")]));
    let (plugin, _, _) = start(&rig.config);
    assert_eq!(
        block_on(plugin.hello(LONG)).expect("hello").name,
        "i=no o=yes"
    );
    drop(file);
}

/// Main session decision (2026-11-19): a hold pauses the deadlines and dropping it resumes them,
/// moved later by the time it was held.
#[test]
fn a_hold_pauses_the_deadline() {
    let rig = rig("#!/bin/sh\nread l\nsleep 60\n");
    let (plugin, _, exits) = start(&rig.config);
    let answer = plugin.run_command(0, Duration::from_millis(300));
    let hold = plugin.hold().expect("the only hold");
    assert!(plugin.hold().is_none(), "one hold at a time");
    thread::sleep(Duration::from_millis(900));
    assert!(!plugin.is_done(), "killed while held");
    let released = Instant::now();
    drop(hold);
    assert!(matches!(block_on(answer), Err(Error::Killed(_))));
    assert!(
        released.elapsed() >= Duration::from_millis(200),
        "resumed, not restarted from zero or skipped"
    );
    assert!(matches!(exits.recv_timeout(LONG), Ok(Exit::Killed(_))));
}

/// Main session decision 2 (2026-11-19): reads follow an allowlist. Files in /tmp, in the
/// per-user temporary folder outside the plugin's own, in /Users/Shared and in /Volumes are not
/// readable; system files are. The same script unsandboxed reads all of them (positive control).
#[test]
fn reads_outside_the_allowlist_are_denied() {
    let mut in_tmp = tempfile::NamedTempFile::new_in("/private/tmp").expect("tmp");
    in_tmp.write_all(b"tmp").expect("write");
    let mut in_folders = tempfile::NamedTempFile::new().expect("temporary folder");
    in_folders.write_all(b"folders").expect("write");
    let rig = rig(&reporter(&[
        ("t", &format!("cat '{}'", in_tmp.path().display())),
        ("f", &format!("cat '{}'", in_folders.path().display())),
        ("u", "ls /Users/Shared"),
        ("v", "ls /Volumes"),
        ("s", "cat /usr/bin/true"),
    ]));
    let (plugin, _, _) = start(&rig.config);
    assert_eq!(
        block_on(plugin.hello(LONG)).expect("hello").name,
        "t=no f=no u=no v=no s=yes"
    );
    let control = Command::new(&rig.config.executable)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .stdin(Stdio::null())
        .output()
        .expect("control");
    let out = String::from_utf8_lossy(&control.stdout);
    assert!(out.contains("t=yes f=yes u=yes v=yes s=yes"), "{out}");
}

/// Main session decision 6 (2026-11-19): a hold covers only the requests pending when it began;
/// a request sent while it is open keeps its own deadline.
#[test]
fn a_hold_covers_only_the_requests_pending_when_it_began() {
    let rig = rig("#!/bin/sh\nread l\nsleep 60\n");
    let (plugin, _, exits) = start(&rig.config);
    let first = plugin.run_command(0, LONG);
    thread::sleep(Duration::from_millis(100));
    let hold = plugin.hold();
    let later = plugin.message(json!("later"), Duration::from_millis(300));
    let exit = exits.recv_timeout(Duration::from_secs(5));
    assert!(
        matches!(exit, Ok(Exit::Killed(ref why)) if why.contains("messageProc")),
        "{exit:?}"
    );
    assert!(matches!(block_on(later), Err(Error::Killed(_))));
    assert!(block_on(first).is_err());
    drop(hold);
}

/// Main session decision 6 (2026-11-19): a hold has its own maximum; past it the deadline runs
/// again from where it paused.
#[test]
fn a_hold_ends_at_its_maximum() {
    let mut rig = rig("#!/bin/sh\nread l\nsleep 60\n");
    rig.config.hold_max = Duration::from_millis(300);
    let (plugin, _, exits) = start(&rig.config);
    let answer = plugin.run_command(0, Duration::from_millis(400));
    thread::sleep(Duration::from_millis(50));
    let hold = plugin.hold();
    let started = Instant::now();
    let exit = exits.recv_timeout(Duration::from_secs(5));
    assert!(
        matches!(exit, Ok(Exit::Killed(_))),
        "held past its maximum: {exit:?}"
    );
    assert!(
        started.elapsed() >= Duration::from_millis(300),
        "the hold paused nothing"
    );
    assert!(block_on(answer).is_err());
    drop(hold);
}

/// Main session decision 6 (2026-11-19): a refusal of a call over the cap would itself be one
/// more unanswered reply, so a plugin that makes a 65th call with 64 unanswered is stopped
/// instead of having refusals queued past the cap.
#[test]
fn a_call_past_the_cap_stops_the_plugin() {
    let rig = rig(r#"#!/bin/sh
i=0
while [ $i -lt 200 ]; do
  echo "{\"jsonrpc\":\"2.0\",\"id\":$i,\"method\":\"getText\"}"
  i=$((i+1))
done
sleep 60
"#);
    let (_plugin, calls, exits) = start(&rig.config);
    let exit = exits.recv_timeout(LONG);
    assert!(
        matches!(exit, Ok(Exit::Killed(ref why)) if why.contains("64")),
        "{exit:?}"
    );
    assert_eq!(
        calls.try_iter().count(),
        MAX_CALLS,
        "the host saw only the first 64"
    );
}

/// Main session decision 8 (2026-11-19): a plugin that closes its output but keeps running is
/// killed after two seconds. The reader called `kill` while it held the child lock `kill` takes,
/// and hung (as did dropping the plugin after).
#[test]
fn a_plugin_that_closes_its_output_is_killed() {
    let rig = rig("#!/bin/sh\nexec 1>&-\nsleep 30\n");
    let (plugin, _, exits) = start(&rig.config);
    let exit = exits.recv_timeout(Duration::from_secs(10));
    assert!(
        matches!(exit, Ok(Exit::Killed(ref why)) if why.contains("closed its output")),
        "{exit:?}"
    );
    assert!(plugin.is_done());
}

#[test]
fn shutdown_removes_the_group_when_the_leader_exits_on_eof() {
    let rig = rig(r#"#!/bin/sh
sleep 5 >/dev/null &
echo '{"jsonrpc":"2.0","id":1,"method":"getText"}'
while read -r line; do :; done
"#);
    let (plugin, calls, exits) = start(&rig.config);
    calls.recv_timeout(LONG).expect("the plugin forked a child");
    let pgid = libc::pid_t::try_from(plugin.pid()).expect("pid");
    plugin.shutdown(Duration::from_millis(100));
    assert_eq!(exits.recv_timeout(LONG), Ok(Exit::Ended(Some(0))));
    let deadline = Instant::now() + Duration::from_secs(1);
    loop {
        // SAFETY: signal zero only probes the group and does not deliver a signal.
        if unsafe { libc::kill(-pgid, 0) } == -1
            && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
        {
            break;
        }
        assert!(Instant::now() < deadline, "plugin group {pgid} survived");
        thread::sleep(POLL);
    }
}

#[test]
fn a_reaped_leader_does_not_stop_request_deadlines() {
    let mut spawned =
        crate::spawn::spawn(Path::new("/usr/bin/true"), &[], &[], Path::new("/")).expect("child");
    let limit = Instant::now() + Duration::from_secs(5);
    while spawned.child.finish(false).expect("child status").is_none() {
        assert!(Instant::now() < limit, "the leader did not exit");
        thread::sleep(POLL);
    }
    let (answer, mut reply) = oneshot::channel();
    let timeout = Instant::now() + Duration::from_millis(100);
    let shared = Shared {
        stdin: Mutex::new(None),
        child: Mutex::new(spawned.child),
        pending: Mutex::new(HashMap::from([(1, (timeout, "initialize".into(), answer))])),
        killed: Mutex::new(None),
        calls: AtomicUsize::new(0),
        queued: AtomicUsize::new(0),
        // The reader is still waiting for EOF.
        done: AtomicBool::new(false),
        held: Mutex::new(None),
        hold_max: HOLD_MAX,
    };
    let result = thread::scope(|scope| {
        let watchdog = scope.spawn(|| watch(&shared));
        let limit = timeout + Duration::from_secs(1);
        let result = loop {
            let answer = reply.try_recv();
            if !matches!(answer, Ok(None)) || Instant::now() >= limit {
                break answer;
            }
            thread::sleep(POLL);
        };
        shared.done.store(true, Ordering::SeqCst);
        watchdog.join().expect("watchdog finished");
        result
    });
    assert!(
        matches!(result, Ok(Some(Err(Error::Killed(ref why)))) if why.contains("initialize")),
        "the request did not time out after the leader was reaped: {result:?}"
    );
}

fn observe_own_child_exit(pid: u32) {
    // SAFETY: the zeroed fields are valid and give si_pid == 0 before waitid fills them.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    let limit = Instant::now() + Duration::from_secs(5);
    loop {
        // SAFETY: the caller owns this child, and info is writable for waitid.
        let result = unsafe {
            libc::waitid(
                libc::P_PID,
                pid,
                &mut info,
                libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
            )
        };
        assert_eq!(result, 0, "{}", io::Error::last_os_error());
        if info.si_pid != 0 {
            return;
        }
        assert!(Instant::now() < limit, "child {pid} did not exit");
        thread::sleep(POLL);
    }
}

fn group_with_zombie() -> (Rig, Plugin, Receiver<Exit>, std::process::Child) {
    let rig = rig(r#"#!/bin/sh
echo '{"jsonrpc":"2.0","id":1,"method":"getText"}'
while read -r line; do :; done
"#);
    let (plugin, calls, exits) = start(&rig.config);
    calls.recv_timeout(LONG).expect("plugin ready");
    let pgid = libc::pid_t::try_from(plugin.pid()).expect("pid");
    // The test process is the member's parent, so its zombie remains until this test waits.
    let mut member = Command::new("/usr/bin/true")
        .process_group(pgid)
        .spawn()
        .expect("test child in the plugin group");
    observe_own_child_exit(member.id());
    let first = {
        let mut child = lock(&plugin.shared.child);
        drop(lock(&plugin.shared.stdin).take());
        observe_own_child_exit(plugin.pid());
        child.finish(false).expect("start group cleanup")
    };
    if let Some(status) = first {
        member.wait().expect("reap the test member");
        panic!("reaped the leader while the group still had a member: {status}");
    }
    (rig, plugin, exits, member)
}

#[test]
fn an_unreapable_member_only_delays_exit_for_the_group_grace() {
    let (_rig, plugin, exits, mut member) = group_with_zombie();
    let early = exits.recv_timeout(Duration::from_millis(100));
    let exit = exits.recv_timeout(Duration::from_secs(5));
    member.wait().expect("reap the test member");
    assert_eq!(early, Err(mpsc::RecvTimeoutError::Timeout));
    assert_eq!(exit, Ok(Exit::Ended(Some(0))));
    assert!(lock(&plugin.shared.child).is_reaped());
}

#[test]
fn shutdown_preserves_a_clean_exit_while_the_group_drains() {
    let (_rig, plugin, exits, mut member) = group_with_zombie();
    plugin.shutdown(Duration::ZERO);
    let reaped_while_member_remained = lock(&plugin.shared.child).is_reaped();
    member.wait().expect("reap the test member");
    assert!(!reaped_while_member_remained);
    assert_eq!(exits.recv_timeout(LONG), Ok(Exit::Ended(Some(0))));
}

/// Coordinator review of 1fee6ad: once the leader is reaped its pid, the group's id, may name
/// another process group, so the repeated group kill is never sent after the reap.
#[test]
fn no_group_kill_follows_the_reap() {
    let rig = rig("#!/bin/sh\nsleep 60\n");
    let (plugin, _, exits) = start(&rig.config);
    plugin.kill("test");
    assert!(matches!(exits.recv_timeout(LONG), Ok(Exit::Killed(_))));
    let child = lock(&plugin.shared.child);
    assert!(child.is_reaped(), "the leader is reaped");
    assert!(!child.kill_group(), "a group kill was sent after the reap");
}

/// Every debug line the client and the hello parser log about plugin output.
struct Captured(Mutex<Vec<String>>);

impl log::Log for Captured {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }
    fn log(&self, record: &log::Record<'_>) {
        lock(&self.0).push(record.args().to_string());
    }
    fn flush(&self) {}
}

static CAPTURED: Captured = Captured(Mutex::new(Vec::new()));

/// 7b91c655, PLUG-RPC (10-plugins.md): the bytes a plugin writes reach the debug log only as a
/// count, whether they come on stderr, as a record that is not JSON, or as a rejected shortcut
/// key. The byte counts are the positive control: they prove each path ran and was captured.
#[test]
fn plugin_bytes_reach_the_log_only_as_counts() {
    const MARK: &str = "ZQ7RAWPLUGINBYTES";
    log::set_logger(&CAPTURED).expect("no other test installs a logger");
    log::set_max_level(log::LevelFilter::Debug);
    let not_json = format!("not json {MARK}");
    let rig = rig(&format!(
        r#"#!/bin/sh
yes {MARK} | head -c 70001 >&2
read l; echo '{{"jsonrpc":"2.0","id":1,"result":{{"protocol":"tessera-plugin/1"}}}}'
echo '{not_json}'
read l; echo '{{"jsonrpc":"2.0","id":2,"result":{{"name":"Shell"}}}}'
read l; echo '{{"jsonrpc":"2.0","id":3,"result":{{"items":[{{"name":"Go","shortcut":{{"alt":true,"key":"{MARK}"}}}}]}}}}'
while read l; do :; done
"#
    ));
    let (plugin, _, exits) = start(&rig.config);
    let hello = block_on(plugin.hello(LONG)).expect("hello");
    assert_eq!(hello.items.len(), 1);
    plugin.shutdown(LONG);
    assert_eq!(exits.recv_timeout(LONG), Ok(Exit::Ended(Some(0))));
    let counts = [
        "plugin stderr: 70001 bytes".to_owned(),
        format!("plugin_rpc: invalid JSON record ({} bytes)", not_json.len()),
        "plugin_rpc: ignoring an invalid shortcut key".to_owned(),
    ];
    let started = Instant::now();
    // The stderr count is logged when the drain thread reaches end of file, after the exit.
    while !counts.iter().all(|c| lock(&CAPTURED.0).contains(c)) {
        assert!(
            started.elapsed() < LONG,
            "missing a count: {:?}",
            lock(&CAPTURED.0)
        );
        thread::sleep(Duration::from_millis(20));
    }
    let leaked: Vec<String> = lock(&CAPTURED.0)
        .iter()
        .filter(|line| line.to_ascii_uppercase().contains(MARK))
        .cloned()
        .collect();
    assert!(leaked.is_empty(), "plugin bytes in the log: {leaked:?}");
}
