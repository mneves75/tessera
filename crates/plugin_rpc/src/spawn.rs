//! Starting a plugin's process with `posix_spawn` and `POSIX_SPAWN_CLOEXEC_DEFAULT`: the child
//! gets its three pipes as stdin, stdout and stderr and no other descriptor of Tessera's, whether
//! or not that descriptor was opened close-on-exec (red team P2). `std::process::Command` passes
//! on every descriptor without close-on-exec.

use std::ffi::{CString, OsStr, OsString, c_char, c_int};
use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd as _, OwnedFd};
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::process::ExitStatusExt as _;
use std::path::Path;
use std::process::ExitStatus;

unsafe extern "C" {
    /// `spawn.h` (macOS 10.15+); the `libc` crate in this lock lacks it.
    fn posix_spawn_file_actions_addchdir_np(
        actions: *mut libc::posix_spawn_file_actions_t,
        path: *const c_char,
    ) -> c_int;
}

/// A spawned process and the identity of its process group, held until the leader is reaped.
#[derive(Debug)]
pub(crate) struct Child {
    pid: libc::pid_t,
    status: Option<ExitStatus>,
}

impl Child {
    pub(crate) fn id(&self) -> u32 {
        self.pid.unsigned_abs()
    }

    pub(crate) fn is_reaped(&self) -> bool {
        self.status.is_some()
    }

    /// Reaps the leader only after its group has no other members. A member forked during
    /// SIGKILL may miss it, so callers poll until this returns the exit status.
    pub(crate) fn finish(&mut self, killed: bool) -> io::Result<Option<ExitStatus>> {
        if let Some(status) = self.status {
            return Ok(Some(status));
        }
        let exited = self.has_exited()?;
        if exited || killed {
            self.kill_group();
        }
        if !exited || !self.only_leader_remains() {
            return Ok(None);
        }
        self.reap()
    }

    fn has_exited(&self) -> io::Result<bool> {
        // SAFETY: a zeroed siginfo_t is valid and gives si_pid == 0 before waitid fills it.
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        loop {
            // SAFETY: info is writable and the pid belongs to our unreaped child.
            let result = unsafe {
                libc::waitid(
                    libc::P_PID,
                    self.id(),
                    &mut info,
                    libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
                )
            };
            if result == 0 {
                // SAFETY: si_pid is available for the child status returned by waitid.
                return Ok(unsafe { info.si_pid() } != 0);
            }
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(error);
            }
        }
    }

    fn only_leader_remains(&self) -> bool {
        const PROC_PGRP_ONLY: u32 = 2; // macOS <sys/proc_info.h>
        let mut members = [0 as libc::pid_t; 2];
        // SAFETY: members is writable for the supplied byte count. proc_listpids takes its
        // snapshot under the kernel's process-list lock and includes zombies.
        let bytes = unsafe {
            libc::proc_listpids(
                PROC_PGRP_ONLY,
                self.id(),
                members.as_mut_ptr().cast(),
                size_of_val(&members) as c_int,
            )
        };
        bytes as usize == size_of::<libc::pid_t>() && members[0] == self.pid
    }

    fn reap(&mut self) -> io::Result<Option<ExitStatus>> {
        let mut status: c_int = 0;
        loop {
            // SAFETY: waitpid on our own unreaped child with a valid status pointer.
            let reaped = unsafe { libc::waitpid(self.pid, &mut status, libc::WNOHANG) };
            match reaped {
                0 => return Ok(None),
                -1 => {
                    let error = io::Error::last_os_error();
                    if error.kind() != io::ErrorKind::Interrupted {
                        return Err(error);
                    }
                }
                _ => {
                    let status = ExitStatus::from_raw(status);
                    self.status = Some(status);
                    return Ok(Some(status));
                }
            }
        }
    }

    /// SIGKILL to its whole process group, unless it was already reaped: the group's id is its
    /// pid, which another process or group may take once it is reaped (the reap is recorded in
    /// `status`, under the caller's lock on this child). Returns whether kill(2) succeeded;
    /// `false` also when the group has no member left (ESRCH).
    pub(crate) fn kill_group(&self) -> bool {
        if self.is_reaped() {
            return false;
        }
        // SAFETY: kill(2) takes plain integers; the group is our unreaped child's.
        unsafe { libc::kill(-self.pid, libc::SIGKILL) == 0 }
    }

    /// Starts group teardown, falling back to the leader if the group signal fails.
    pub(crate) fn kill(&self) -> io::Result<()> {
        if self.is_reaped() {
            return Ok(());
        }
        let exited = self.has_exited()?;
        if self.kill_group() || exited {
            return Ok(());
        }
        // SAFETY: kill(2) takes plain integers; the pid is our unreaped child's.
        if unsafe { libc::kill(self.pid, libc::SIGKILL) } == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
}

pub(crate) struct Spawned {
    pub(crate) child: Child,
    pub(crate) stdin: File,
    pub(crate) stdout: File,
    pub(crate) stderr: File,
}

fn c_string(text: &OsStr) -> io::Result<CString> {
    CString::new(text.as_bytes()).map_err(|_| io::Error::from_raw_os_error(libc::EINVAL))
}

/// A pipe whose two ends are close-on-exec in Tessera: (read, write). On macOS `std::io::pipe`
/// is `pipe(2)` and then `FD_CLOEXEC` on each end.
fn pipe() -> io::Result<(OwnedFd, OwnedFd)> {
    let (read, write) = io::pipe()?;
    Ok((read.into(), write.into()))
}

/// Maps posix_spawn's style (0 or an errno) to `io::Result`.
fn check(code: c_int) -> io::Result<()> {
    if code == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(code))
    }
}

/// Starts `program` with `args` and exactly `env`, in `dir`, in a process group of its own, with
/// default signal handling and an empty signal mask, and no descriptor but its three pipes.
pub(crate) fn spawn(
    program: &Path,
    args: &[OsString],
    env: &[(&str, OsString)],
    dir: &Path,
) -> io::Result<Spawned> {
    let program_c = c_string(program.as_os_str())?;
    let mut argv_c = vec![program_c.clone()];
    for arg in args {
        argv_c.push(c_string(arg)?);
    }
    let mut env_c = Vec::new();
    for (name, value) in env {
        let mut pair = OsString::from(format!("{name}="));
        pair.push(value);
        env_c.push(c_string(&pair)?);
    }
    let dir_c = c_string(dir.as_os_str())?;
    let mut argv: Vec<*mut c_char> = argv_c.iter().map(|s| s.as_ptr().cast_mut()).collect();
    argv.push(std::ptr::null_mut());
    let mut envp: Vec<*mut c_char> = env_c.iter().map(|s| s.as_ptr().cast_mut()).collect();
    envp.push(std::ptr::null_mut());

    let (stdin_read, stdin_write) = pipe()?;
    let (stdout_read, stdout_write) = pipe()?;
    let (stderr_read, stderr_write) = pipe()?;

    // SAFETY: both objects are initialized by their init calls before any other use and
    // destroyed once below; every pointer passed lives until posix_spawn returns.
    unsafe {
        let mut actions: libc::posix_spawn_file_actions_t = std::ptr::null_mut();
        let mut attr: libc::posix_spawnattr_t = std::ptr::null_mut();
        check(libc::posix_spawn_file_actions_init(&mut actions))?;
        if let Err(e) = check(libc::posix_spawnattr_init(&mut attr)) {
            libc::posix_spawn_file_actions_destroy(&mut actions);
            return Err(e);
        }
        let result = (|| -> io::Result<libc::pid_t> {
            for (from, to) in [
                (stdin_read.as_raw_fd(), 0),
                (stdout_write.as_raw_fd(), 1),
                (stderr_write.as_raw_fd(), 2),
            ] {
                check(libc::posix_spawn_file_actions_adddup2(
                    &mut actions,
                    from,
                    to,
                ))?;
            }
            check(posix_spawn_file_actions_addchdir_np(
                &mut actions,
                dir_c.as_ptr(),
            ))?;
            let mut all: libc::sigset_t = std::mem::zeroed();
            libc::sigfillset(&mut all);
            let mut none: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut none);
            check(libc::posix_spawnattr_setsigdefault(&mut attr, &all))?;
            check(libc::posix_spawnattr_setsigmask(&mut attr, &none))?;
            check(libc::posix_spawnattr_setpgroup(&mut attr, 0))?;
            let flags = libc::POSIX_SPAWN_CLOEXEC_DEFAULT
                | libc::POSIX_SPAWN_SETPGROUP
                | libc::POSIX_SPAWN_SETSIGDEF
                | libc::POSIX_SPAWN_SETSIGMASK;
            let flags = libc::c_short::try_from(flags)
                .map_err(|_| io::Error::from_raw_os_error(libc::EINVAL))?;
            check(libc::posix_spawnattr_setflags(&mut attr, flags))?;
            let mut pid: libc::pid_t = 0;
            check(libc::posix_spawn(
                &mut pid,
                program_c.as_ptr(),
                &actions,
                &attr,
                argv.as_ptr(),
                envp.as_ptr(),
            ))?;
            Ok(pid)
        })();
        libc::posix_spawnattr_destroy(&mut attr);
        libc::posix_spawn_file_actions_destroy(&mut actions);
        let pid = result?;
        Ok(Spawned {
            child: Child { pid, status: None },
            stdin: File::from(stdin_write),
            stdout: File::from(stdout_read),
            stderr: File::from(stderr_read),
        })
    }
}
