//! Run commands as child processes (docs/spec/09-macros-run-tools.md, RUN-EXEC-1; ADR 0018).
//! `npp_core::run` decides what a command line means; this module reads the variables from the
//! active editor and carries the command out through a [`Host`], so tests record launches and no
//! test starts a process or opens a page.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use gpui::{App, Context};
use npp_core::run::{self as rules, Launch};
use workspace::Workspace;

/// How much of a child's stdout and stderr, together, reaches Tessera's log (ADR 0018).
pub(crate) const LOG_CAP: usize = 1 << 20;

/// A Run command the shell carries out: `/bin/zsh -f -c <script>` with `env` added.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Child {
    pub script: String,
    pub env: Vec<(String, String)>,
    pub cwd: PathBuf,
}

/// What a Run command touches outside Tessera.
pub(crate) trait Host {
    /// An environment variable, for `%NAME%`.
    fn env(&self, name: &str) -> Option<String>;
    /// An existing document (a folder, such as an app bundle, or a file without execute
    /// permission): opened, where a program is run.
    fn document(&self, path: &Path) -> bool;
    /// `NPP_FULL_FILE_PATH`: the app bundle.
    fn app_path(&self) -> String;
    fn home(&self) -> PathBuf;
    /// Opens a URL or a path, never runs it.
    fn open(&self, target: &str, cx: &App);
    fn spawn(&self, child: Child, cx: &App);
    /// Opens Terminal at `dir`.
    fn terminal(&self, dir: &Path, cx: &App);
}

/// File › Open Containing Folder › cmd and PowerShell (`NppCommands.cpp:241-272`): Notepad++
/// runs `%COMSPEC%` or PowerShell with `$(CURRENT_DIRECTORY)` as the working folder; Tessera
/// opens Terminal there, or in the home folder for an untitled tab (windows-mapping.md).
pub(crate) fn open_terminal(workspace: &Workspace, cx: &mut Context<Workspace>, host: &dyn Host) {
    let values = super::edit::run_values(workspace, cx);
    let dir = npp_core::run::Values {
        path: values.path,
        ..Default::default()
    }
    .get(npp_core::run::Var::CurrentDirectory);
    let dir = Some(PathBuf::from(dir))
        .filter(|dir| dir.is_absolute())
        .unwrap_or_else(|| host.home());
    host.terminal(&dir, cx);
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Outcome {
    Opened(String),
    /// A Windows-only program, reported and not run.
    WindowsOnly(String),
    Ran,
}

/// `Command::run` (`RunDlg.cpp:207-260`) as Tessera performs it.
pub(crate) fn run_line(
    line: &str,
    workspace: &Workspace,
    cx: &mut Context<Workspace>,
    host: &dyn Host,
) -> Outcome {
    let mut values = super::edit::run_values(workspace, cx);
    values.app_path = host.app_path();
    let env = |name: &str| host.env(name);
    let program = rules::expand_command(line, env, &values).program;
    // The active document's folder, else the home folder (ADR 0018); a relative program is
    // looked for there.
    let cwd = Path::new(&values.path)
        .parent()
        .filter(|dir| dir.is_absolute())
        .map_or_else(|| host.home(), Path::to_path_buf);
    match rules::launch(&program, |path| host.document(&cwd.join(path))) {
        Launch::Open(target) => {
            let path = cwd.join(&target);
            let target = if host.document(&path) {
                path.to_string_lossy().into_owned()
            } else {
                target
            };
            host.open(&target, cx);
            Outcome::Opened(target)
        }
        Launch::WindowsOnly(program) => {
            log::warn!("Run: {program} is a Windows program and was not run");
            Outcome::WindowsOnly(program)
        }
        Launch::Shell => {
            let rules::Script { text, env } = rules::shell_script(line, env, &values);
            host.spawn(
                Child {
                    script: text,
                    env,
                    cwd,
                },
                cx,
            );
            Outcome::Ran
        }
    }
}

/// The process for `child`: no start files (`-f`), the login shell's `PATH` when known, stdin
/// from `/dev/null`, stdout and stderr piped to the log. Rust opens its own descriptors
/// close-on-exec, so the child inherits only these three.
fn command(child: &Child, path: Option<&str>) -> Command {
    let mut command = Command::new("/bin/zsh");
    command
        .arg("-f")
        .arg("-c")
        .arg(&child.script)
        .current_dir(&child.cwd)
        .envs(child.env.iter().map(|(name, value)| (name, value)))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(path) = path {
        command.env("PATH", path);
    }
    command
}

/// Copies `reader` to `sink` until `used`, shared by a child's two streams, reaches `cap`, then
/// keeps reading so the child never blocks on a full pipe, and says once what it dropped.
fn forward_capped(
    mut reader: impl Read,
    used: &AtomicUsize,
    cap: usize,
    mut sink: impl FnMut(&str),
) {
    let mut buf = [0u8; 8192];
    loop {
        let n = match reader.read(&mut buf) {
            Ok(0) | Err(_) => return,
            Ok(n) => n,
        };
        let before = used.fetch_add(n, Ordering::Relaxed);
        if before < cap {
            let keep = n.min(cap - before);
            sink(&String::from_utf8_lossy(&buf[..keep]));
            if before + n > cap {
                sink("[Run output past 1 MiB dropped]");
            }
        }
    }
}

/// The real host: this process's environment, `NSWorkspace` through GPUI, and `zsh`.
pub(crate) struct System;

impl Host for System {
    fn env(&self, name: &str) -> Option<String> {
        std::env::var(name).ok()
    }

    fn document(&self, path: &Path) -> bool {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::metadata(path)
            .is_ok_and(|meta| meta.is_dir() || meta.permissions().mode() & 0o111 == 0)
    }

    fn app_path(&self) -> String {
        let exe = std::env::current_exe().unwrap_or_default();
        exe.ancestors()
            .find(|dir| dir.extension().is_some_and(|ext| ext == "app"))
            .unwrap_or(&exe)
            .to_string_lossy()
            .into_owned()
    }

    fn home(&self) -> PathBuf {
        paths::home_dir().clone()
    }

    fn open(&self, target: &str, cx: &App) {
        if Path::new(target).exists() {
            cx.open_with_system(Path::new(target));
        } else {
            cx.open_url(target);
        }
    }

    fn spawn(&self, child: Child, cx: &App) {
        let login = cx
            .background_executor()
            .spawn(crate::ai_panel::login_path());
        let limit = cx
            .background_executor()
            .timer(crate::ai_panel::LOGIN_SHELL_LIMIT);
        cx.background_executor()
            .spawn(async move {
                let path = smol::future::or(login, async {
                    limit.await;
                    None
                })
                .await;
                let mut process = match command(&child, path.as_deref()).spawn() {
                    Ok(process) => process,
                    Err(error) => {
                        log::error!("Run: starting {:?}: {error}", child.script);
                        return;
                    }
                };
                let used = Arc::new(AtomicUsize::new(0));
                let streams: [Option<Box<dyn Read + Send>>; 2] = [
                    process
                        .stdout
                        .take()
                        .map(|s| Box::new(s) as Box<dyn Read + Send>),
                    process
                        .stderr
                        .take()
                        .map(|s| Box::new(s) as Box<dyn Read + Send>),
                ];
                for stream in streams.into_iter().flatten() {
                    let used = used.clone();
                    std::thread::spawn(move || {
                        forward_capped(stream, &used, LOG_CAP, |text| log::info!("Run: {text}"));
                    });
                }
                // Reaped on its own thread: Tessera does not wait for a Run command.
                std::thread::spawn(move || process.wait());
            })
            .detach();
    }

    fn terminal(&self, dir: &Path, _: &App) {
        let opened = Command::new("/usr/bin/open")
            .args(["-a", "Terminal"])
            .arg(dir)
            .stdin(Stdio::null())
            .spawn();
        match opened {
            Ok(mut process) => {
                std::thread::spawn(move || process.wait());
            }
            Err(error) => log::error!("opening Terminal at {}: {error}", dir.display()),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::ffi::OsStr;

    use editor::MultiBufferOffset;
    use gpui::{Entity, TestAppContext, VisualTestContext};

    use super::super::file::tests::{active_editor, window_with_files};
    use super::*;

    #[derive(Default)]
    struct Recorder {
        opened: RefCell<Vec<String>>,
        spawned: RefCell<Vec<Child>>,
        terminals: RefCell<Vec<PathBuf>>,
    }

    impl Host for Recorder {
        fn env(&self, name: &str) -> Option<String> {
            (name == "HOME").then(|| "/Users/me".into())
        }
        fn document(&self, path: &Path) -> bool {
            path == Path::new("/Applications/Tessera.app") || path == Path::new("/root/notes.txt")
        }
        fn app_path(&self) -> String {
            "/Applications/Tessera.app".into()
        }
        fn home(&self) -> PathBuf {
            "/Users/me".into()
        }
        fn open(&self, target: &str, _: &App) {
            self.opened.borrow_mut().push(target.into());
        }
        fn spawn(&self, child: Child, _: &App) {
            self.spawned.borrow_mut().push(child);
        }
        fn terminal(&self, dir: &Path, _: &App) {
            self.terminals.borrow_mut().push(dir.into());
        }
    }

    const HOSTILE: &str = "a;touch pwned $(id) `id` \"q'.txt";

    /// A window on `HOSTILE` holding "one\r\n\tword two\r\n", the caret after "w".
    async fn setup(cx: &mut TestAppContext) -> (VisualTestContext, Entity<Workspace>) {
        let (window, workspace) =
            window_with_files(cx, &[(HOSTILE, "one\r\n\tword two\r\n")]).await;
        let editor = active_editor(cx, &workspace);
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        editor.update_in(&mut cx, |editor, window, cx| {
            editor.change_selections(Default::default(), window, cx, |s| {
                s.select_ranges([MultiBufferOffset(6)..MultiBufferOffset(6)])
            });
        });
        (cx, workspace)
    }

    fn run(
        cx: &mut VisualTestContext,
        workspace: &Entity<Workspace>,
        line: &str,
        host: &Recorder,
    ) -> Outcome {
        workspace.update(cx, |workspace, cx| run_line(line, workspace, cx, host))
    }

    #[gpui::test]
    async fn hostile_file_name_runs_nothing_extra(cx: &mut TestAppContext) {
        let (mut cx, workspace) = setup(cx).await;
        let host = Recorder::default();
        let line = "wc -c \"$(FULL_CURRENT_PATH)\" $(FILE_NAME) $(CURRENT_LINE):$(CURRENT_COLUMN) $(CURRENT_WORD) %HOME% $(CURRENT_LINESTR)";
        assert_eq!(run(&mut cx, &workspace, line, &host), Outcome::Ran);
        assert!(host.opened.borrow().is_empty());
        let child = host.spawned.borrow()[0].clone();
        let path = format!("/root/{HOSTILE}");
        assert_eq!(
            child.script,
            "wc -c \"\"${NPP_FULL_CURRENT_PATH}\"\" \"${NPP_FILE_NAME}\" \
             \"${NPP_CURRENT_LINE}\":\"${NPP_CURRENT_COLUMN}\" \"${NPP_CURRENT_WORD}\" \"${HOME}\" \"${NPP_CURRENT_LINESTR}\""
        );
        let env = |name: &str| {
            child
                .env
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, v)| v.as_str())
        };
        assert_eq!(env("NPP_FULL_CURRENT_PATH"), Some(path.as_str()));
        assert_eq!(env("NPP_FILE_NAME"), Some(HOSTILE));
        // Line 1 from 0; the tab counts to the next stop (4), then "w".
        assert_eq!(env("NPP_CURRENT_LINE"), Some("1"));
        assert_eq!(env("NPP_CURRENT_COLUMN"), Some("5"));
        assert_eq!(env("NPP_CURRENT_WORD"), Some("word"));
        // The line keeps the document's CR LF.
        assert_eq!(env("NPP_CURRENT_LINESTR"), Some("\tword two\r\n"));
        assert!(!child.script.contains("pwned"));
        assert_eq!(child.cwd, PathBuf::from("/root"));
        // The process: exactly /bin/zsh -f -c <script>, the values in its environment.
        let process = command(&child, Some("/usr/bin:/bin"));
        assert_eq!(process.get_program(), "/bin/zsh");
        let args: Vec<&OsStr> = process.get_args().collect();
        assert_eq!(
            args,
            [
                OsStr::new("-f"),
                OsStr::new("-c"),
                OsStr::new(&child.script)
            ]
        );
        let envs: Vec<_> = process.get_envs().collect();
        assert!(envs.contains(&(OsStr::new("NPP_FILE_NAME"), Some(OsStr::new(HOSTILE)))));
        assert!(envs.contains(&(OsStr::new("PATH"), Some(OsStr::new("/usr/bin:/bin")))));
    }

    #[gpui::test]
    async fn url_opens_not_executes(cx: &mut TestAppContext) {
        let (mut cx, workspace) = setup(cx).await;
        let host = Recorder::default();
        let mut run = |line: &str| run(&mut cx, &workspace, line, &host);
        // The shipped commands (NppConstants.h:447-449).
        let php = "https://www.php.net/$(CURRENT_WORD)";
        assert_eq!(run(php), Outcome::Opened("https://www.php.net/word".into()));
        let multi = "$(NPP_FULL_FILE_PATH) $(CURRENT_WORD) -nosession -multiInst";
        assert_eq!(
            run(multi),
            Outcome::Opened("/Applications/Tessera.app".into())
        );
        assert_eq!(run("cmd /c dir"), Outcome::WindowsOnly("cmd".into()));
        // A relative document is found in the folder the child would get.
        assert_eq!(run("notes.txt"), Outcome::Opened("/root/notes.txt".into()));
        // An existing program is run, not opened.
        assert_eq!(run("/usr/bin/wc -l \"$(FULL_CURRENT_PATH)\""), Outcome::Ran);
        assert_eq!(
            *host.opened.borrow(),
            [
                "https://www.php.net/word",
                "/Applications/Tessera.app",
                "/root/notes.txt"
            ]
        );
        assert_eq!(host.spawned.borrow().len(), 1);
    }

    #[gpui::test]
    async fn untitled_tab_runs_at_home(cx: &mut TestAppContext) {
        let (mut cx, workspace) = setup(cx).await;
        workspace.update_in(&mut cx, |workspace, window, cx| {
            editor::Editor::new_file(workspace, &Default::default(), window, cx)
        });
        cx.run_until_parked();
        let title = workspace.update(&mut cx, |workspace, cx| {
            workspace
                .active_item(cx)
                .expect("a tab")
                .tab_content_text(0, cx)
                .to_string()
        });
        let host = Recorder::default();
        let line = "echo $(FILE_NAME) $(CURRENT_DIRECTORY)";
        assert_eq!(run(&mut cx, &workspace, line, &host), Outcome::Ran);
        let child = host.spawned.borrow()[0].clone();
        let env = |name: &str| {
            child
                .env
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, v)| v.clone())
        };
        assert_eq!(env("NPP_FILE_NAME"), Some(title));
        assert_eq!(env("NPP_CURRENT_DIRECTORY").as_deref(), Some(""));
        assert_eq!(child.cwd, PathBuf::from("/Users/me"));
    }

    #[gpui::test]
    async fn terminal_opens_at_the_document_folder(cx: &mut TestAppContext) {
        let (mut cx, workspace) = setup(cx).await;
        let host = Recorder::default();
        workspace.update(&mut cx, |workspace, cx| open_terminal(workspace, cx, &host));
        workspace.update_in(&mut cx, |workspace, window, cx| {
            workspace.close_all_items_and_panes(&Default::default(), window, cx)
        });
        cx.run_until_parked();
        workspace.update(&mut cx, |workspace, cx| open_terminal(workspace, cx, &host));
        let home = PathBuf::from("/Users/me");
        assert_eq!(*host.terminals.borrow(), [PathBuf::from("/root"), home]);
        assert!(host.spawned.borrow().is_empty());
    }

    /// Reads metadata only: a folder and a plain file are documents, an executable is not.
    #[test]
    fn system_documents_are_not_programs() {
        assert!(System.document(Path::new("/bin")));
        assert!(System.document(Path::new("/etc/hosts")));
        assert!(!System.document(Path::new("/bin/zsh")));
        assert!(!System.document(Path::new("/nonexistent/x")));
    }

    #[test]
    fn run_log_stops_at_one_mib() {
        let used = AtomicUsize::new(0);
        let mut logged = String::new();
        let mut out = std::io::Cursor::new(vec![b'o'; 700 << 10]);
        let mut err = std::io::Cursor::new(vec![b'e'; 700 << 10]);
        forward_capped(&mut out, &used, LOG_CAP, |text| logged.push_str(text));
        forward_capped(&mut err, &used, LOG_CAP, |text| logged.push_str(text));
        let notice = "[Run output past 1 MiB dropped]";
        assert_eq!(logged.len(), LOG_CAP + notice.len());
        assert!(logged.ends_with(notice));
        // Both streams were read to the end, so the child never blocks.
        assert_eq!(out.position(), 700 << 10);
        assert_eq!(err.position(), 700 << 10);
    }
}
