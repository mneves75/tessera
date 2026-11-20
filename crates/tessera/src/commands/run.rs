//! Run commands as child processes (docs/spec/09-macros-run-tools.md, RUN-EXEC-1; ADR 0019).
//! `npp_core::run` decides what a command line means; this module reads the variables from the
//! active editor and carries the command out through a [`Host`]. No shell is involved: the
//! program gets its arguments as an argv, so a value can move argument boundaries, as in
//! Notepad++, but never runs anything.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use gpui::{App, Context};
use npp_core::run::{self as rules, Launch};
use workspace::Workspace;

/// How much of a child's stdout and stderr, together, reaches Tessera's log (ADR 0019).
pub(crate) const LOG_CAP: usize = 1 << 20;

/// The `IDM_*` names this module performs that act only on the editor and its open documents
/// (ADR 0021; `tessera-cli run` performs them).
pub(crate) const STAYS_IN: &[&str] = &[];

/// The commands here whose handler reaches past the editor: another program, `shortcuts.xml` and
/// `config.xml` (ADR 0021; `tessera-cli run` refuses them).
pub(crate) const REACHES_OUT: &[&str] = &["IDM_EXECUTE_VALIDATE_SHORTCUTSXML"];

pub(crate) fn run(
    name: &str,
    _: &mut Workspace,
    window: &mut gpui::Window,
    cx: &mut Context<Workspace>,
) -> super::Done {
    match name {
        // `NppCommands.cpp:2958-2971`.
        "IDM_EXECUTE_VALIDATE_SHORTCUTSXML" => crate::user_shortcuts::validate(window, cx),
        _ => super::done(),
    }
}

/// The [`Host`] Run commands go through: the system's, or a test's recorder.
pub(crate) struct RunHost(pub std::rc::Rc<dyn Host>);

impl gpui::Global for RunHost {}

pub(crate) fn host(cx: &App) -> std::rc::Rc<dyn Host> {
    cx.try_global::<RunHost>().map_or_else(
        || std::rc::Rc::new(System) as std::rc::Rc<dyn Host>,
        |host| host.0.clone(),
    )
}

/// A Run command's process: `program` with `args` as its argv, in `cwd`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Child {
    pub program: String,
    pub args: Vec<String>,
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
    /// The installed application with this bundle identifier.
    fn find_app(&self, bundle_id: &str) -> Option<PathBuf>;
    /// Opens `file` in the application at `app`.
    fn view_in(&self, app: &Path, file: &Path, cx: &App);
}

/// View › View Current File in, by command: the macOS browser and its bundle identifier, where
/// Notepad++ looks up `firefox.exe`, `chrome.exe` and `msedge.exe` under the registry's App Paths
/// (`NppCommands.cpp:2499-2520`). Internet Explorer has no macOS build (windows-mapping.md).
pub(crate) const BROWSERS: &[(&str, &str)] = &[
    ("IDM_VIEW_IN_FIREFOX", "org.mozilla.firefox"),
    ("IDM_VIEW_IN_CHROME", "com.google.Chrome"),
    ("IDM_VIEW_IN_EDGE", "com.microsoft.edgemac"),
];

/// View Current File in a browser (`NppCommands.cpp:2499-2560`): the saved file on disk, opened
/// by that browser only on this command; nothing for an untitled tab, and Notepad++'s "cannot be
/// found" message when the browser is not installed. Notepad++'s legacy Edge fallback (2540-2548)
/// has no macOS counterpart.
pub(crate) fn view_in_browser(
    name: &str,
    workspace: &Workspace,
    window: &mut gpui::Window,
    cx: &mut Context<Workspace>,
    host: &dyn Host,
) {
    let Some(&(_, bundle_id)) = BROWSERS.iter().find(|(id, _)| *id == name) else {
        return;
    };
    // An untitled tab has no file to show (2506).
    let path = workspace
        .active_item_as::<editor::Editor>(cx)
        .and_then(|editor| {
            let buffer = editor.read(cx).buffer().read(cx).as_singleton()?;
            let file = buffer.read(cx).file()?.as_local()?;
            Some(file.abs_path(cx))
        });
    let Some(path) = path else {
        return;
    };
    match host.find_app(bundle_id) {
        Some(app) => host.view_in(&app, &path, cx),
        // 2550-2556: the browser is not installed.
        None => {
            let answer = window.prompt(
                gpui::PromptLevel::Info,
                "View Current File in Browser",
                Some("Application cannot be found in your system."),
                &["OK"],
                cx,
            );
            cx.background_executor().spawn(answer).detach();
        }
    }
}

/// `open -a <app> <file>`: the file is its own argv element and an absolute path, so neither a
/// shell nor `open`'s option parser reads it.
fn browser_command(app: &Path, file: &Path) -> Command {
    let mut command = Command::new("/usr/bin/open");
    command.arg("-a").arg(app).arg(file).stdin(Stdio::null());
    command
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
    // Expanded as text in Notepad++'s order: split, `%NAME%`, then `$(NAME)` (RunDlg.cpp:219-233).
    let rules::Split { program, arguments } = rules::expand_command(line, env, &values);
    // The active document's folder, else the home folder (ADR 0019); a relative program is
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
        Launch::Run(program) => {
            host.spawn(
                Child {
                    program,
                    args: rules::split_args(&arguments),
                    cwd,
                },
                cx,
            );
            Outcome::Ran
        }
    }
}

/// The process for `child`, started directly with `execvp` semantics and no shell: a bare program
/// name is looked up in the login shell's `PATH` when known. stdin is `/dev/null`, stdout and
/// stderr are piped to the log; Rust opens its own descriptors close-on-exec, so the child
/// inherits only these three.
fn command(child: &Child, path: Option<&str>) -> Command {
    let mut command = Command::new(&child.program);
    command
        .args(&child.args)
        .current_dir(&child.cwd)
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

/// `open -a Terminal <dir>`, the folder one argv element.
fn terminal_command(dir: &Path) -> Command {
    let mut command = Command::new("/usr/bin/open");
    command
        .args(["-a", "Terminal"])
        .arg(dir)
        .stdin(Stdio::null());
    command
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
                        log::error!("Run: starting {:?}: {error}", child.program);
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
        let opened = terminal_command(dir).spawn();
        match opened {
            Ok(mut process) => {
                std::thread::spawn(move || process.wait());
            }
            Err(error) => log::error!("opening Terminal at {}: {error}", dir.display()),
        }
    }

    /// `-[NSWorkspace URLForApplicationWithBundleIdentifier:]`, Launch Services' answer.
    fn find_app(&self, bundle_id: &str) -> Option<PathBuf> {
        use objc2::rc::{Retained, autoreleasepool};
        use objc2::runtime::AnyObject;
        use objc2::{class, msg_send};
        autoreleasepool(|_| unsafe {
            let id: Retained<AnyObject> = {
                let text = std::ffi::CString::new(bundle_id).ok()?;
                msg_send![class!(NSString), stringWithUTF8String: text.as_ptr()]
            };
            let workspace: Retained<AnyObject> = msg_send![class!(NSWorkspace), sharedWorkspace];
            let url: Option<Retained<AnyObject>> =
                msg_send![&*workspace, URLForApplicationWithBundleIdentifier: &*id];
            let path: Option<Retained<AnyObject>> = msg_send![&*url?, path];
            let utf8: *const std::ffi::c_char = msg_send![&*path?, UTF8String];
            (!utf8.is_null()).then(|| {
                PathBuf::from(
                    std::ffi::CStr::from_ptr(utf8)
                        .to_string_lossy()
                        .into_owned(),
                )
            })
        })
    }

    fn view_in(&self, app: &Path, file: &Path, _: &App) {
        match browser_command(app, file).spawn() {
            Ok(mut process) => {
                std::thread::spawn(move || process.wait());
            }
            Err(error) => log::error!("opening {} in {}: {error}", file.display(), app.display()),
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
        viewed: RefCell<Vec<(PathBuf, PathBuf)>>,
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
        fn find_app(&self, bundle_id: &str) -> Option<PathBuf> {
            (bundle_id == "org.mozilla.firefox").then(|| "/Applications/Firefox.app".into())
        }
        fn view_in(&self, app: &Path, file: &Path, _: &App) {
            self.viewed.borrow_mut().push((app.into(), file.into()));
        }
    }

    /// The payload Codex found: inside `$(( ))`, zsh runs a subscript's command substitution.
    const HOSTILE: &str = "path[$(printf INJECTED >&2)0] a;b `id` \"q\" 'x'.txt";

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

    /// A program that writes its working folder and argv to `<itself>.out`, NUL-separated.
    fn dumper(dir: &Path) -> PathBuf {
        use std::os::unix::fs::PermissionsExt as _;
        let path = dir.join("dump");
        std::fs::write(
            &path,
            "#!/bin/sh\nprintf '%s\\0' \"$(pwd -P)\" > \"$0.out\"\nfor a do printf '%s\\0' \"$a\" >> \"$0.out\"; done\n",
        )
        .expect("write the dumper");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        path
    }

    /// Starts `child` in `cwd` through `System`'s process builder and returns what the dumper
    /// saw: its working folder, then its argv.
    fn dumped(mut child: Child, cwd: &Path, dumper: &Path) -> (String, Vec<String>) {
        child.cwd = cwd.into();
        let output = command(&child, None).output().expect("the dumper runs");
        assert!(output.status.success(), "{output:?}");
        assert!(
            output.stderr.is_empty(),
            "the child wrote {:?}",
            output.stderr
        );
        let text = std::fs::read_to_string(dumper.with_extension("out")).expect("dump");
        let mut parts: Vec<String> = text.split('\0').map(str::to_string).collect();
        parts.pop();
        let cwd = parts.remove(0);
        (cwd, parts)
    }

    #[gpui::test]
    async fn values_reach_the_program_as_literal_argv(cx: &mut TestAppContext) {
        let (mut cx, workspace) = setup(cx).await;
        let dir = tempfile::tempdir().expect("tempdir");
        let dump = dumper(dir.path());
        let host = Recorder::default();
        let line = format!(
            "{} $(( $(FILE_NAME) )) \"$(FILE_NAME)\" $(CURRENT_LINESTR) %HOME% $(CURRENT_WORD)",
            dump.display()
        );
        assert_eq!(run(&mut cx, &workspace, &line, &host), Outcome::Ran);
        let child = host.spawned.borrow()[0].clone();
        assert_eq!(child.program, dump.to_string_lossy());
        // Split as the Microsoft C runtime splits: the value's spaces separate, its quotes group.
        let expected = [
            "$((",
            "path[$(printf",
            "INJECTED",
            ">&2)0]",
            "a;b",
            "`id`",
            "q",
            "'x'.txt",
            "))",
            "path[$(printf INJECTED >&2)0] a;b `id` q 'x'.txt",
            "word",
            "two\r\n",
            "/Users/me",
            "word",
        ];
        assert_eq!(child.args, expected);
        let (cwd, argv) = dumped(child, dir.path(), &dump);
        // Exactly these bytes reached the program, and nothing ran: no stderr, no extra output.
        assert_eq!(argv, expected);
        assert_eq!(
            Path::new(&cwd),
            dir.path().canonicalize().expect("canonical")
        );
    }

    #[gpui::test]
    async fn quoted_program_path_runs_with_its_arguments(cx: &mut TestAppContext) {
        let (mut cx, workspace) = setup(cx).await;
        let dir = tempfile::tempdir().expect("tempdir");
        let tools = dir.path().join("my tools");
        std::fs::create_dir(&tools).expect("mkdir");
        let dump = dumper(&tools);
        let host = Recorder::default();
        let line = format!("\"{}\" one \"two three\" $(FILE_NAME)", dump.display());
        assert_eq!(run(&mut cx, &workspace, &line, &host), Outcome::Ran);
        let child = host.spawned.borrow()[0].clone();
        assert_eq!(child.program, dump.to_string_lossy());
        let (_, argv) = dumped(child, dir.path(), &dump);
        let expected = [
            "one",
            "two three",
            "path[$(printf",
            "INJECTED",
            ">&2)0]",
            "a;b",
            "`id`",
            "q",
            "'x'.txt",
        ];
        assert_eq!(argv, expected);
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
        let child = host.spawned.borrow()[0].clone();
        assert_eq!(child.program, "/usr/bin/wc");
        assert_eq!(
            child.args,
            [
                "-l".to_string(), // The value's own quotes close and reopen the user's: as Notepad++, a value can move
                // argument boundaries.
                "/root/path[$(printf INJECTED >&2)0] a;b `id` q 'x'.txt".to_string()
            ]
        );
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
        let line = "echo [$(FILE_NAME)] [$(CURRENT_DIRECTORY)]";
        assert_eq!(run(&mut cx, &workspace, line, &host), Outcome::Ran);
        let child = host.spawned.borrow()[0].clone();
        assert_eq!(
            child.args,
            npp_core::run::split_args(&format!("[{title}] []"))
        );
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

    /// View in Firefox opens the saved file in the installed browser; a browser that is not
    /// installed shows Notepad++'s message instead (NppCommands.cpp:2499-2560); an untitled tab
    /// opens nothing.
    #[gpui::test]
    async fn view_in_browser_opens_the_saved_file_only(cx: &mut TestAppContext) {
        let (mut cx, workspace) = setup(cx).await;
        let host = Recorder::default();
        let view = |name: &'static str, cx: &mut VisualTestContext| {
            workspace.update_in(cx, |workspace, window, cx| {
                view_in_browser(name, workspace, window, cx, &host)
            });
            cx.run_until_parked();
        };
        view("IDM_VIEW_IN_FIREFOX", &mut cx);
        assert_eq!(
            *host.viewed.borrow(),
            [(
                PathBuf::from("/Applications/Firefox.app"),
                Path::new("/root").join(HOSTILE)
            )]
        );
        view("IDM_VIEW_IN_CHROME", &mut cx);
        let (message, detail) = cx.pending_prompt().expect("a prompt");
        assert_eq!(message, "View Current File in Browser");
        assert_eq!(detail, "Application cannot be found in your system.");
        cx.simulate_prompt_answer("OK");
        workspace.update_in(&mut cx, |workspace, window, cx| {
            editor::Editor::new_file(workspace, &Default::default(), window, cx)
        });
        cx.run_until_parked();
        view("IDM_VIEW_IN_FIREFOX", &mut cx);
        assert_eq!(
            host.viewed.borrow().len(),
            1,
            "an untitled tab opens nothing"
        );
        assert!(host.spawned.borrow().is_empty() && host.opened.borrow().is_empty());
    }

    /// A file with a Run command added outside Tessera, as `shortcuts.xml` text.
    fn with_command(command: &str) -> String {
        npp_core::formats::shortcuts::SHIPPED_FILE.replace(
            "<UserDefinedCommands>",
            &format!(
                "<UserDefinedCommands>\r\n        <Command name=\"Dump\" Ctrl=\"no\" Alt=\"no\" Shift=\"no\" Key=\"0\">{command}</Command>"
            ),
        )
    }

    fn trust(cx: &mut VisualTestContext) -> crate::user_shortcuts::Trust {
        let check = cx.update(|_, cx| crate::user_shortcuts::check(cx));
        cx.run_until_parked();
        cx.foreground_executor().block_on(check)
    }

    /// SHORT-TRUST-1 and Run › Validate shortcuts.xml (`NppCommands.cpp:2958-2971`, 4330-4375):
    /// a file read with no HMAC in config.xml is blocked, Validate stores its HMAC and runs
    /// nothing, an edit outside Tessera blocks it again at the next launch, and a file Tessera
    /// cannot read is reported and not validated.
    #[gpui::test]
    async fn validate_trusts_the_file_and_runs_nothing(cx: &mut TestAppContext) {
        use crate::user_shortcuts::Trust;
        let (window, workspace, _) = super::super::edit::tests::editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        let host = std::rc::Rc::new(Recorder::default());
        let key = [7u8; 32];
        cx.update(|_, cx| {
            cx.set_global(RunHost(host.clone()));
            crate::user_shortcuts::set_key(&key, cx);
        });
        let file = cx.update(|_, cx| {
            cx.global::<crate::themes::Themes>()
                .folder
                .join("shortcuts.xml")
        });
        // The first launch seeded Notepad++'s own file, trusted as shipped.
        assert_eq!(
            std::fs::read_to_string(&file).expect("seeded"),
            npp_core::formats::shortcuts::SHIPPED_FILE
        );
        assert_eq!(trust(cx), Trust::Trusted);
        let edited = with_command("/usr/bin/true $(FILE_NAME)");
        std::fs::write(&file, &edited).expect("write");
        cx.update(|_, cx| crate::user_shortcuts::init(cx));
        assert_eq!(trust(cx), Trust::Missing);

        super::super::edit::tests::send("IDM_EXECUTE_VALIDATE_SHORTCUTSXML", &workspace, cx);
        assert_eq!(trust(cx), Trust::Trusted);
        let stored = cx.update(|_, cx| {
            cx.global::<crate::preferences::Preferences>()
                .config
                .value("shortcutsXmlHMAC", Some("value"))
                .map(str::to_string)
        });
        assert_eq!(
            stored.as_deref(),
            Some(npp_core::formats::shortcuts::hmac(&key, edited.as_bytes()).as_str())
        );
        let commands = cx.update(|_, cx| crate::user_shortcuts::shortcuts(cx).user_commands);
        assert_eq!(commands[0].command, "/usr/bin/true $(FILE_NAME)");
        assert!(host.spawned.borrow().is_empty() && host.opened.borrow().is_empty());

        // Edited outside Tessera: the next launch finds the HMAC is not the file's.
        std::fs::write(&file, with_command("/usr/bin/false")).expect("write");
        cx.update(|_, cx| crate::user_shortcuts::init(cx));
        assert_eq!(trust(cx), Trust::Tampered);

        // A file Tessera cannot read is reported, not validated, and the model stays.
        std::fs::write(&file, "<NotepadPlus>").expect("write");
        super::super::edit::tests::send("IDM_EXECUTE_VALIDATE_SHORTCUTSXML", &workspace, cx);
        let (message, _) = cx.pending_prompt().expect("a report");
        assert_eq!(message, "Validate shortcuts.xml");
        cx.simulate_prompt_answer("OK");
        assert_eq!(trust(cx), Trust::Tampered);
        assert!(host.spawned.borrow().is_empty() && host.opened.borrow().is_empty());
    }

    /// Launch Services finds an installed app by bundle identifier and nothing for an unknown
    /// one; only a lookup, nothing is launched.
    #[test]
    fn launch_services_finds_installed_apps_only() {
        let finder = System.find_app("com.apple.finder").expect("Finder");
        assert!(finder.ends_with("Finder.app"), "{}", finder.display());
        assert_eq!(System.find_app("org.tessera.no-such-app"), None);
    }

    /// The browser's file is one argv element of `open`; no browser is launched.
    #[test]
    fn hostile_file_reaches_the_browser_as_one_argument() {
        let app = Path::new("/Applications/Firefox.app");
        let file = Path::new("/tmp/x;$(id) `id` \"q\"\nz.html");
        let command = browser_command(app, file);
        assert_eq!(command.get_program(), "/usr/bin/open");
        let args: Vec<&OsStr> = command.get_args().collect();
        assert_eq!(args, [OsStr::new("-a"), app.as_os_str(), file.as_os_str()]);
    }

    /// The folder is one argv element of `open`; Terminal is not launched.
    #[test]
    fn hostile_folder_reaches_terminal_as_one_argument() {
        let dir = Path::new("/tmp/x;$(id) `id` \"q\"\nz");
        let command = terminal_command(dir);
        assert_eq!(command.get_program(), "/usr/bin/open");
        let args: Vec<&OsStr> = command.get_args().collect();
        assert_eq!(
            args,
            [OsStr::new("-a"), OsStr::new("Terminal"), dir.as_os_str()]
        );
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
