//! Run commands as child processes (docs/spec/09-macros-run-tools.md, RUN-EXEC-1; ADR 0019).
//! `npp_core::run` decides what a command line means; this module reads the variables from the
//! active editor and carries the command out through a [`Host`]. No shell is involved: the
//! program gets its arguments as an argv, so a value can move argument boundaries, as in
//! Notepad++, but never runs anything.

use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use gpui::{App, Context, TaskExt as _};
use npp_core::run::{self as rules, Launch};
use workspace::Workspace;

/// The `IDM_*` names this module performs that act only on the editor and its open documents
/// (ADR 0021; `tessera-cli run` performs them).
pub(crate) const STAYS_IN: &[&str] = &[];

/// The commands here whose handler reaches past the editor: another program, `shortcuts.xml` and
/// `config.xml` (ADR 0021; `tessera-cli run` refuses them).
pub(crate) const REACHES_OUT: &[&str] = &["IDM_EXECUTE", "IDM_EXECUTE_VALIDATE_SHORTCUTSXML"];

pub(crate) fn run(
    name: &str,
    workspace: &mut Workspace,
    window: &mut gpui::Window,
    cx: &mut Context<Workspace>,
) -> super::Done {
    match name {
        // `NppCommands.cpp:2958-2971`.
        "IDM_EXECUTE_VALIDATE_SHORTCUTSXML" => crate::user_shortcuts::validate(window, cx),
        // `NppCommands.cpp:2948-2956`: the Run dialog; nothing runs until its Run.
        "IDM_EXECUTE" => {
            let weak = cx.entity().downgrade();
            crate::dialog::open(workspace, window, cx, move |window, cx| {
                RunDialog::new(weak, window, cx)
            });
            super::done()
        }
        _ => super::done(),
    }
}

/// What a Run command's outcome shows: nothing for one that ran or opened, and Notepad++'s
/// failure text (`RunDlg.cpp:244-257`) for a Windows-only program or a refused document.
fn failure(line: &str, outcome: &Outcome) -> Option<String> {
    let rule = "----------------------------------------------------------";
    match outcome {
        Outcome::WindowsOnly(program) => Some(format!(
            "{program} is a Windows program, so it was not run.\n{rule}\nCommand: {line}\n{rule}"
        )),
        Outcome::Refused(target, what) => Some(format!(
            "{target} was not opened: it is {what}.\n{rule}\nCommand: {line}\n{rule}"
        )),
        Outcome::Opened(_) | Outcome::Ran => None,
    }
}

fn show_failure(message: &str, window: &mut gpui::Window, cx: &mut App) {
    let answer = window.prompt(
        gpui::PromptLevel::Info,
        "Run - ERROR",
        Some(message),
        &["OK"],
        cx,
    );
    cx.background_executor().spawn(answer).detach();
}

/// A saved Run command (`ID_USER_CMD + index`, `NppCommands.cpp:4387-4396`), once
/// `shortcuts.xml` is trusted (SHORT-TRUST-1). It runs only when the user chooses it.
pub(crate) fn run_saved_command(
    index: usize,
    window: &mut gpui::Window,
    cx: &mut Context<Workspace>,
) -> super::Done {
    crate::user_shortcuts::guarded(window, cx, move |trusted, workspace, window, cx| {
        let Some(saved) = trusted.user_commands.into_iter().nth(index) else {
            return super::done();
        };
        let host = host(cx);
        let outcome = run_line(&saved.command, workspace, cx, &*host);
        if let Some(message) = failure(&saved.command, &outcome) {
            show_failure(&message, window, cx);
        }
        super::done()
    })
}

/// Run › Run... (`RunDlg`, `WinControls/StaticDialog/RunDlg/RunDlg.cpp:313-500`): the program and
/// its arguments, with Notepad++'s `$(NAME)` variables (each button appends one, as
/// `insertVariable` does, 264-311), "..." to pick a program (quoted when its path has a space,
/// 459-476), Run, Save... and Cancel. Only Run starts anything (`IDOK`, 394-411): the line is
/// read as a `MAX_PATH` buffer reads it, at most 259 UTF-16 units, and run by [`run_line`]. A
/// Windows-only program is reported and the dialog stays; otherwise it closes. Save... names the
/// line and gives it a key, then appends it to `shortcuts.xml`'s Run commands, listed in the Run
/// menu (422-457). The combo's list of earlier lines and the box's text live in [`RunMemory`].
pub(crate) struct RunDialog {
    command: gpui::Entity<editor::Editor>,
    workspace: gpui::WeakEntity<Workspace>,
    error: Option<gpui::SharedString>,
    /// The combo's list is dropped down.
    listing: bool,
}

/// What the Run dialog keeps while Tessera runs (RUN-HIST-1): Notepad++ creates `RunDlg` once and
/// only hides it (`doDialog`, `RunDlg.cpp:524-530`), so its combo's list (`rules::History`) and
/// the box's text outlive a close; nothing is saved to disk.
#[derive(Default)]
struct RunMemory {
    history: rules::History,
    line: String,
}

impl gpui::Global for RunMemory {}

impl RunDialog {
    fn new(
        workspace: gpui::WeakEntity<Workspace>,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let line = cx
            .try_global::<RunMemory>()
            .map(|memory| memory.line.clone())
            .unwrap_or_default();
        let command = crate::dialog::field(&line, window, cx);
        Self {
            command,
            workspace,
            error: None,
            listing: false,
        }
    }

    /// The box's text as `GetDlgItemText` into `wchar_t[MAX_PATH]` reads it (`RunDlg.cpp:397`).
    fn line(&self, cx: &App) -> String {
        let text = crate::dialog::text(&self.command, cx);
        let mut units = 0;
        text.chars()
            .take_while(|c| {
                units += c.len_utf16();
                units < rules::MAX_PATH
            })
            .collect()
    }

    pub(crate) fn confirm(
        &mut self,
        _: &menu::Confirm,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        let line = self.line(cx);
        let host = host(cx);
        let Ok(outcome) = self
            .workspace
            .update(cx, |workspace, cx| run_line(&line, workspace, cx, &*host))
        else {
            return;
        };
        // `IDOK` (`RunDlg.cpp:400-410`): a started command joins the combo and the dialog
        // hides; a failed one leaves the combo and the dialog stays.
        let history = &mut cx.default_global::<RunMemory>().history;
        match failure(&line, &outcome) {
            Some(message) => {
                history.remove(&line);
                self.error = Some(message.into());
                cx.notify();
            }
            None => {
                history.add(&line);
                cx.emit(gpui::DismissEvent);
            }
        }
        let _ = window;
    }

    /// Save... (`RunDlg.cpp:413-457`).
    pub(crate) fn save(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let line = self.line(cx);
        let workspace = self.workspace.clone();
        window.defer(cx, move |window, cx| {
            let _ = workspace.update(cx, |workspace, cx| {
                crate::shortcut_mapper::ShortcutDialog::open(
                    workspace,
                    window,
                    cx,
                    crate::shortcut_mapper::Edit {
                        title: "Save command".to_string(),
                        name: Some(String::new()),
                        keys: vec![npp_core::shortcut_mapper::NO_KEY],
                        tab: npp_core::keys::Tab::RunCommands,
                        index: None,
                    },
                    Box::new(move |name, keys, _, window, cx| {
                        crate::user_shortcuts::change(
                            move |file| {
                                file.user_commands
                                    .push(npp_core::formats::shortcuts::UserCommand {
                                        name: name.unwrap_or_default(),
                                        key: keys[0],
                                        folder: String::new(),
                                        command: line,
                                    })
                            },
                            |_, _, _| {},
                            window,
                            cx,
                        )
                    }),
                );
            });
        });
    }

    fn insert(&mut self, var: rules::Var, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let text = format!("{}$({})", self.line(cx), var.name());
        self.command
            .update(cx, |field, cx| field.set_text(text, window, cx));
    }

    /// The browse button's open panel starts in the open and save folder (FILE-DIR-1,
    /// `RunDlg.cpp:461-465`, a `CustomFileDialog` with no folder of its own).
    pub(crate) fn browse(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let options = gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        };
        let paths = crate::commands::file::open_panel_on(window, None, options, cx);
        cx.spawn_in(window, async move |this, cx| {
            let Some(path) = paths
                .await
                .ok()
                .and_then(Result::ok)
                .flatten()
                .and_then(|p| p.into_iter().next())
            else {
                return anyhow::Ok(());
            };
            let path = path.to_string_lossy().into_owned();
            this.update_in(cx, |this, window, cx| this.picked(&path, window, cx))
        })
        .detach_and_log_err(cx);
    }

    /// A file the browse button picked joins the combo, quoted when it holds a space, and is
    /// selected (`RunDlg.cpp:459-478`, `addTextToCombo` 506-513).
    pub(crate) fn picked(&mut self, path: &str, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let text = if path.contains(' ') {
            format!("\"{path}\"")
        } else {
            path.to_owned()
        };
        cx.default_global::<RunMemory>().history.add(&text);
        self.command
            .update(cx, |field, cx| field.set_text(text, window, cx));
    }

    /// The combo's entries, in its order.
    pub(crate) fn history(&self, cx: &App) -> Vec<String> {
        cx.try_global::<RunMemory>()
            .map(|memory| memory.history.items().to_vec())
            .unwrap_or_default()
    }

    /// An entry chosen from the combo's list goes into the box.
    pub(crate) fn choose(
        &mut self,
        index: usize,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        let Some(text) = self.history(cx).into_iter().nth(index) else {
            return;
        };
        self.listing = false;
        self.command
            .update(cx, |field, cx| field.set_text(text, window, cx));
        cx.notify();
    }

    fn cancel(&mut self, _: &menu::Cancel, _: &mut gpui::Window, cx: &mut Context<Self>) {
        cx.emit(gpui::DismissEvent);
    }

    #[cfg(test)]
    pub(crate) fn set_line(&self, text: &str, window: &mut gpui::Window, cx: &mut App) {
        self.command
            .update(cx, |field, cx| field.set_text(text, window, cx));
    }

    #[cfg(test)]
    pub(crate) fn line_for_test(&self, cx: &App) -> String {
        self.line(cx)
    }
}

impl gpui::EventEmitter<gpui::DismissEvent> for RunDialog {}

impl workspace::ModalView for RunDialog {
    /// Every close only hides Notepad++'s dialog, so the box keeps its text (RUN-HIST-1).
    fn on_before_dismiss(
        &mut self,
        _: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) -> workspace::DismissDecision {
        let line = self.line(cx);
        cx.default_global::<RunMemory>().line = line;
        workspace::DismissDecision::Dismiss(true)
    }
}

impl gpui::Focusable for RunDialog {
    fn focus_handle(&self, cx: &App) -> gpui::FocusHandle {
        self.command.focus_handle(cx)
    }
}

impl gpui::Render for RunDialog {
    fn render(&mut self, _: &mut gpui::Window, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        use ui::prelude::*;
        let variables = ui::h_flex()
            .flex_wrap()
            .gap_1()
            .children(rules::Var::ALL.iter().map(|&var| {
                ui::Button::new(
                    gpui::SharedString::from(format!("run-var-{}", var.name())),
                    format!("$({})", var.name()),
                )
                .label_size(ui::LabelSize::Small)
                .on_click(cx.listener(move |this, _, window, cx| this.insert(var, window, cx)))
            }));
        let history = self.history(cx);
        crate::dialog::frame("RunDialog", "Run...", cx)
            .w(rems(36.))
            .on_action(cx.listener(Self::confirm))
            .on_action(cx.listener(Self::cancel))
            .child(ui::Label::new("The Program to Run"))
            .child(
                ui::h_flex()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .child(crate::dialog::boxed(&self.command, cx)),
                    )
                    .child(
                        ui::IconButton::new("run-history", ui::IconName::ChevronDown)
                            .disabled(history.is_empty())
                            .toggle_state(self.listing)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.listing = !this.listing;
                                cx.notify();
                            })),
                    )
                    .child(
                        ui::Button::new("run-browse", "...")
                            .on_click(cx.listener(|this, _, window, cx| this.browse(window, cx))),
                    ),
            )
            .when(self.listing && !history.is_empty(), |dialog| {
                dialog.child(ui::v_flex().children(history.into_iter().enumerate().map(
                    |(index, entry)| {
                        ui::Button::new(
                            gpui::SharedString::from(format!("run-history-{index}")),
                            entry,
                        )
                        .full_width()
                        .on_click(
                            cx.listener(move |this, _, window, cx| this.choose(index, window, cx)),
                        )
                    },
                )))
            })
            .child(variables)
            .children(crate::dialog::error(self.error.as_ref()))
            .child(
                ui::h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        ui::Button::new("run-cancel", "Cancel")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(gpui::DismissEvent))),
                    )
                    .child(
                        ui::Button::new("run-save", "Save...")
                            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                    )
                    .child(ui::Button::new("run-run", "Run").on_click(
                        cx.listener(|this, _, window, cx| this.confirm(&menu::Confirm, window, cx)),
                    )),
            )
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
    /// The document `path` resolves to, or why it is not opened: CFG-DEV-8's file-link check
    /// (`links::checked_file_target`), which refuses a folder, an application, a program and a
    /// file macOS runs or follows when it is opened.
    fn checked_document(&self, path: &Path) -> Result<PathBuf, &'static str>;
    /// `NPP_FULL_FILE_PATH`: the app bundle.
    fn app_path(&self) -> String;
    fn home(&self) -> PathBuf;
    /// Opens a URL or a path, never runs it.
    fn open(&self, target: &str, is_file: bool, cx: &App);
    fn spawn(&self, child: Child, cx: &App);
    /// Opens Terminal at `dir`.
    fn terminal(&self, dir: &Path, cx: &App);
    /// The installed application with this bundle identifier.
    fn find_app(&self, bundle_id: &str) -> Option<PathBuf>;
    /// The user's default web browser (Launch Services' handler for `https:`).
    fn default_browser(&self) -> Option<PathBuf>;
    /// Opens `file` in the application at `app`.
    fn view_in(&self, app: &Path, file: &Path, cx: &App);
    /// Selects `path` in its parent's Finder window (`open -R`); launches nothing, a bundle
    /// folder included.
    fn reveal(&self, path: &Path, cx: &App);
}

/// View › View Current File in, by command: the macOS browser and its bundle identifier, where
/// Notepad++ looks up `firefox.exe`, `chrome.exe` and `msedge.exe` under the registry's App Paths
/// (`NppCommands.cpp:2499-2520`). `IDM_VIEW_IN_IE` is adapted on macOS as "Browser" and opens the
/// user's default web browser via Launch Services (windows-mapping.md).
pub(crate) const BROWSERS: &[(&str, &str)] = &[
    ("IDM_VIEW_IN_FIREFOX", "org.mozilla.firefox"),
    ("IDM_VIEW_IN_CHROME", "com.google.Chrome"),
    ("IDM_VIEW_IN_EDGE", "com.microsoft.edgemac"),
];

/// View Current File in a browser (`NppCommands.cpp:2499-2560`): the saved file on disk, opened
/// by that browser only on this command; nothing for an untitled tab, and Notepad++'s "cannot be
/// found" message when the browser is not installed. Notepad++'s legacy Edge fallback (2540-2548)
/// has no macOS counterpart; `IDM_VIEW_IN_IE` opens the user's default web browser.
pub(crate) fn view_in_browser(
    name: &str,
    workspace: &Workspace,
    window: &mut gpui::Window,
    cx: &mut Context<Workspace>,
    host: &dyn Host,
) {
    let bundle_id = if name == "IDM_VIEW_IN_IE" {
        None
    } else {
        let Some(&(_, bundle_id)) = BROWSERS.iter().find(|(id, _)| *id == name) else {
            return;
        };
        Some(bundle_id)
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
    let app = match bundle_id {
        Some(bundle_id) => host.find_app(bundle_id),
        None => host.default_browser(),
    };
    match app {
        Some(app) => host.view_in(&app, &path, cx),
        // 2550-2556: the browser is not installed.
        None => {
            // `ViewInBrowser` (2557-2562).
            let (title, text) = crate::localization::message(
                cx,
                "ViewInBrowser",
                "View Current File in Browser",
                "Application cannot be found in your system.",
                0,
                None,
            );
            let answer = window.prompt(gpui::PromptLevel::Info, &title, Some(&text), &["OK"], cx);
            cx.background_executor().spawn(answer).detach();
        }
    }
}

/// `open -a <app> <file>`: the file is its own argv element and an absolute path, so neither a
/// shell nor `open`'s option parser reads it.
fn browser_command(app: &Path, file: &Path) -> Command {
    let mut command = Command::new("/usr/bin/open");
    command
        .arg("-a")
        .arg(app)
        .arg(file)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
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
    /// A document path the file-link check refused, and why (ADR 0019).
    Refused(String, &'static str),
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
    // The active document's folder, else the home folder (ADR 0019); a relative path with a `/`
    // is looked for there, a bare name only on `PATH`.
    let cwd = Path::new(&values.path)
        .parent()
        .filter(|dir| dir.is_absolute())
        .map_or_else(|| host.home(), Path::to_path_buf);
    let open_document =
        |target: PathBuf, cx: &mut Context<Workspace>| match host.checked_document(&target) {
            Ok(document) => {
                let document = document.to_string_lossy().into_owned();
                host.open(&document, true, cx);
                Outcome::Opened(document)
            }
            Err(what) => Outcome::Refused(target.to_string_lossy().into_owned(), what),
        };
    match rules::launch(&program, |path| host.document(&cwd.join(path))) {
        // A `file:` URL names a path: it passes the same check, and one naming no local path is
        // refused rather than handed to Launch Services.
        Launch::Url(target) if crate::links::is_file_link(&target) => {
            match ::url::Url::parse(&target)
                .ok()
                .and_then(|url| url.to_file_path().ok())
            {
                Some(path) => open_document(path, cx),
                None => Outcome::Refused(target, crate::links::UNVERIFIED),
            }
        }
        Launch::Url(target) => {
            host.open(&target, false, cx);
            Outcome::Opened(target)
        }
        Launch::Open(target) => open_document(cwd.join(target), cx),
        Launch::WindowsOnly(program) => {
            log::warn!("Run: Windows-only program was not started");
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
/// stderr are drained for byte counts; Rust opens its own descriptors close-on-exec, so the child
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

/// `open -a Terminal <dir>`, the folder one argv element.
fn terminal_command(dir: &Path) -> Command {
    let mut command = Command::new("/usr/bin/open");
    command
        .args(["-a", "Terminal"])
        .arg(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
}

fn open_target(target: &str, is_file: bool) {
    use core_foundation::base::TCFType;
    use core_foundation::string::CFString;
    use objc2::rc::{Retained, autoreleasepool};
    use objc2::runtime::{AnyObject, Bool};
    use objc2::{class, msg_send};

    let target = CFString::new(target);
    // SAFETY: CFString is toll-free bridged to NSString and outlives all messages here.
    // The URL and workspace objects are retained. Selectors use their declared types.
    autoreleasepool(|_| unsafe {
        let text = &*target.as_concrete_TypeRef().cast::<AnyObject>();
        let url: Option<Retained<AnyObject>> = if is_file {
            msg_send![class!(NSURL), fileURLWithPath: text]
        } else {
            msg_send![class!(NSURL), URLWithString: text]
        };
        if let Some(url) = url {
            let workspace: Retained<AnyObject> = msg_send![class!(NSWorkspace), sharedWorkspace];
            let opened: Bool = msg_send![&*workspace, openURL: &*url];
            if opened.as_bool() {
                return;
            }
        }
        log::warn!("Run: could not open the target in its default application");
    });
}

/// The real host: this process's environment, Launch Services, and `zsh`.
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

    fn checked_document(&self, path: &Path) -> Result<PathBuf, &'static str> {
        let unverified = "a file whose location could not be verified";
        // Canonicalize the filesystem path first so `link/../target` resolves through the OS link
        // rather than URL lexical dot-dot normalization.
        let resolved = std::fs::canonicalize(path).map_err(|_| unverified)?;
        let link = ::url::Url::from_file_path(&resolved).map_err(|()| unverified)?;
        crate::links::checked_file_target(link.as_str())?.ok_or(unverified)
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

    fn open(&self, target: &str, is_file: bool, cx: &App) {
        if is_file {
            let target = target.to_owned();
            cx.background_executor()
                .spawn(async move { open_target(&target, true) })
                .detach();
        } else {
            open_target(target, false);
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
                        log::error!("Run: starting child: {error}");
                        return;
                    }
                };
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
                for (name, stream) in ["stdout", "stderr"].into_iter().zip(streams) {
                    if let Some(mut stream) = stream {
                        std::thread::spawn(move || {
                            if let Ok(bytes) = io::copy(&mut stream, &mut io::sink()) {
                                log::info!("Run: {name} wrote {bytes} bytes");
                            }
                        });
                    }
                }
                // Reaped on its own thread: Tessera does not wait for a Run command.
                std::thread::spawn(move || match process.wait() {
                    Ok(status) => log::info!("Run: {status}"),
                    Err(error) => log::warn!("Run: waiting for child: {error}"),
                });
            })
            .detach();
    }

    fn terminal(&self, dir: &Path, _: &App) {
        let opened = terminal_command(dir).spawn();
        match opened {
            Ok(mut process) => {
                std::thread::spawn(move || process.wait());
            }
            Err(error) => log::error!("opening Terminal: {error}"),
        }
    }

    /// `-[NSWorkspace URLForApplicationWithBundleIdentifier:]`, Launch Services' answer.
    fn find_app(&self, bundle_id: &str) -> Option<PathBuf> {
        use objc2::rc::{Retained, autoreleasepool};
        use objc2::runtime::AnyObject;
        use objc2::{class, msg_send};
        // SAFETY: `text` is NUL-terminated and outlives `stringWithUTF8String:`, which copies it;
        // each message goes to a live, retained object with the argument and return types its
        // selector declares, a nil result is `None`, and `UTF8String` is checked for null and
        // copied before the pool, which owns it, drains.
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

    /// `-[NSWorkspace URLForApplicationToOpenURL:]` for `https:`, Launch Services' default browser.
    fn default_browser(&self) -> Option<PathBuf> {
        use objc2::rc::{Retained, autoreleasepool};
        use objc2::runtime::AnyObject;
        use objc2::{class, msg_send};
        // SAFETY: static C string is NUL-terminated; each message goes to a live, retained object
        // with the declared selector signature; nil results return `None`; `UTF8String` is checked
        // for null and copied before the autorelease pool drains.
        autoreleasepool(|_| unsafe {
            let text: Retained<AnyObject> =
                msg_send![class!(NSString), stringWithUTF8String: c"https://example.com".as_ptr()];
            let probe: Option<Retained<AnyObject>> =
                msg_send![class!(NSURL), URLWithString: &*text];
            let workspace: Retained<AnyObject> = msg_send![class!(NSWorkspace), sharedWorkspace];
            let url: Option<Retained<AnyObject>> =
                msg_send![&*workspace, URLForApplicationToOpenURL: &*probe?];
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

    fn reveal(&self, path: &Path, cx: &App) {
        cx.reveal_path(path);
    }

    fn view_in(&self, app: &Path, file: &Path, _: &App) {
        match browser_command(app, file).spawn() {
            Ok(mut process) => {
                std::thread::spawn(move || process.wait());
            }
            Err(error) => log::error!("opening external viewer: {error}"),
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

    struct Recorder {
        opened: RefCell<Vec<(String, bool)>>,
        spawned: RefCell<Vec<Child>>,
        terminals: RefCell<Vec<PathBuf>>,
        viewed: RefCell<Vec<(PathBuf, PathBuf)>>,
        default_browser: RefCell<Option<PathBuf>>,
    }

    impl Default for Recorder {
        fn default() -> Self {
            Self {
                opened: Default::default(),
                spawned: Default::default(),
                terminals: Default::default(),
                viewed: Default::default(),
                default_browser: RefCell::new(Some("/Applications/Safari.app".into())),
            }
        }
    }

    impl Host for Recorder {
        fn env(&self, name: &str) -> Option<String> {
            (name == "HOME").then(|| "/Users/me".into())
        }
        fn document(&self, path: &Path) -> bool {
            [
                "/Applications/Tessera.app",
                "/root/notes.txt",
                "/root/https:/www.php.net/word",
            ]
            .iter()
            .any(|document| path == Path::new(document))
        }
        fn checked_document(&self, path: &Path) -> Result<PathBuf, &'static str> {
            if path.extension().is_some_and(|extension| extension == "app") {
                Err("an application")
            } else {
                Ok(path.into())
            }
        }
        fn app_path(&self) -> String {
            "/Applications/Tessera.app".into()
        }
        fn home(&self) -> PathBuf {
            "/Users/me".into()
        }
        fn open(&self, target: &str, is_file: bool, _: &App) {
            self.opened.borrow_mut().push((target.into(), is_file));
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
        fn default_browser(&self) -> Option<PathBuf> {
            self.default_browser.borrow().clone()
        }
        fn view_in(&self, app: &Path, file: &Path, _: &App) {
            self.viewed.borrow_mut().push((app.into(), file.into()));
        }
        fn reveal(&self, _: &Path, _: &App) {
            panic!("a Run command reveals nothing");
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
        // A document path passes the file-link check first: an application is not opened.
        let multi = "$(NPP_FULL_FILE_PATH) $(CURRENT_WORD) -nosession -multiInst";
        assert_eq!(
            run(multi),
            Outcome::Refused("/Applications/Tessera.app".into(), "an application")
        );
        assert_eq!(run("cmd /c dir"), Outcome::WindowsOnly("cmd".into()));
        // A relative path is found in the folder the child would get; a bare name is a program
        // on `PATH`, even when the document's folder holds a document of that name.
        assert_eq!(
            run("./notes.txt"),
            Outcome::Opened("/root/./notes.txt".into())
        );
        assert_eq!(run("notes.txt"), Outcome::Ran);
        // An existing program is run, not opened.
        assert_eq!(run("/usr/bin/wc -l \"$(FULL_CURRENT_PATH)\""), Outcome::Ran);
        assert_eq!(
            *host.opened.borrow(),
            [
                ("https://www.php.net/word".into(), false),
                ("/root/./notes.txt".into(), true)
            ]
        );
        assert_eq!(host.spawned.borrow()[0].program, "notes.txt");
        let child = host.spawned.borrow()[1].clone();
        assert_eq!(child.program, "/usr/bin/wc");
        assert_eq!(
            child.args,
            [
                "-l".to_string(),
                // The value's own quotes close and reopen the user's: as Notepad++, a value can
                // move argument boundaries.
                "/root/path[$(printf INJECTED >&2)0] a;b `id` q 'x'.txt".to_string()
            ]
        );
    }

    /// A `file:` URL names a path as much as the path itself does: it passes the same file-link
    /// check before Launch Services gets it (`$(CURRENT_WORD)` can put one on the line).
    #[gpui::test]
    async fn a_file_url_passes_the_file_link_check(cx: &mut TestAppContext) {
        let (mut cx, workspace) = setup(cx).await;
        let host = Recorder::default();
        let mut run = |line: &str| run(&mut cx, &workspace, line, &host);
        assert_eq!(
            run("FILE:///Applications/Tessera.app"),
            Outcome::Refused("/Applications/Tessera.app".into(), "an application")
        );
        assert_eq!(
            run("file:///root/notes.txt"),
            Outcome::Opened("/root/notes.txt".into())
        );
        // RFC 8089 §2: `localhost` names this machine, as a document's link reads it.
        assert_eq!(
            run("file://localhost/root/notes.txt"),
            Outcome::Opened("/root/notes.txt".into())
        );
        // A file URL that names no local path is refused, never handed over as a URL.
        assert_eq!(
            run("file://server/share/x.app"),
            Outcome::Refused("file://server/share/x.app".into(), crate::links::UNVERIFIED)
        );
        assert_eq!(
            *host.opened.borrow(),
            [
                ("/root/notes.txt".into(), true),
                ("/root/notes.txt".into(), true)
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
        view("IDM_VIEW_IN_IE", &mut cx);
        assert_eq!(
            *host.viewed.borrow(),
            [
                (
                    PathBuf::from("/Applications/Firefox.app"),
                    Path::new("/root").join(HOSTILE)
                ),
                (
                    PathBuf::from("/Applications/Safari.app"),
                    Path::new("/root").join(HOSTILE)
                ),
            ]
        );
        *host.default_browser.borrow_mut() = None;
        view("IDM_VIEW_IN_IE", &mut cx);
        let (message, detail) = cx
            .pending_prompt()
            .expect("a prompt for missing default browser");
        assert_eq!(message, "View Current File in Browser");
        assert_eq!(detail, "Application cannot be found in your system.");
        cx.simulate_prompt_answer("OK");
        *host.default_browser.borrow_mut() = Some("/Applications/Safari.app".into());
        workspace.update_in(&mut cx, |workspace, window, cx| {
            editor::Editor::new_file(workspace, &Default::default(), window, cx)
        });
        cx.run_until_parked();
        view("IDM_VIEW_IN_FIREFOX", &mut cx);
        view("IDM_VIEW_IN_IE", &mut cx);
        assert_eq!(
            host.viewed.borrow().len(),
            2,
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
        assert!(!cx.has_pending_prompt(), "silent on success");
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

    /// SHORT-TRUST-1: a file Tessera could not sign is reported, by a write and by Validate, and a
    /// refused key trusts nothing. Notepad++'s key, the `MachineGuid`, is never refused.
    #[gpui::test]
    async fn a_file_that_could_not_be_signed_is_reported(cx: &mut TestAppContext) {
        use crate::user_shortcuts::Trust;
        use gpui::AppContext as _;
        let (window, workspace, _) = super::super::edit::tests::editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        cx.update(|_, cx| crate::user_shortcuts::refuse_key(cx));
        let folder = cx.update(|_, cx| cx.global::<crate::themes::Themes>().folder.clone());
        let reported = |why: &str, cx: &mut VisualTestContext| {
            cx.run_until_parked();
            let (_, detail) = cx.pending_prompt().expect("a report");
            assert!(detail.contains(why), "{detail}");
            cx.simulate_prompt_answer("OK");
            cx.run_until_parked();
            assert!(!cx.has_pending_prompt(), "one report");
        };
        let config = folder.join("config.xml");
        let unsigned = || {
            let kept = std::fs::read_to_string(&config).unwrap_or_default();
            assert!(!kept.contains("shortcutsXmlHMAC"), "{kept}");
        };
        let validate = |cx: &mut VisualTestContext| {
            super::super::edit::tests::send("IDM_EXECUTE_VALIDATE_SHORTCUTSXML", &workspace, cx)
        };

        // The shipped file runs without a signature, so there is nothing to report.
        validate(cx);
        assert!(!cx.has_pending_prompt(), "nothing is blocked");
        assert_eq!(trust(cx), Trust::Trusted);

        // For the same reason the first write gets as far as signing.
        workspace.update_in(cx, |_, window, cx| {
            crate::user_shortcuts::change(
                |shortcuts| shortcuts.macros.clear(),
                |_, _, _| {},
                window,
                cx,
            )
        });
        reported("access refused", cx);
        let kept = std::fs::read_to_string(folder.join("shortcuts.xml")).expect("kept");
        assert!(
            kept.contains("<Macros") && !kept.contains("<Macro "),
            "{kept}"
        );
        assert_eq!(trust(cx), Trust::Missing);
        unsigned();

        validate(cx);
        reported("access refused", cx);
        assert_eq!(trust(cx), Trust::Missing);
        unsigned();

        // Its window closes while the Keychain decides: another editor window says it, and a
        // window of any other kind does not.
        cx.add_empty_window();
        let (project, app_state) = workspace.read_with(cx, |workspace, _| {
            (workspace.project().clone(), workspace.app_state().clone())
        });
        let second = cx.add_window(|window, cx| {
            let workspace = cx.new(|cx| Workspace::new(None, project, app_state, window, cx));
            workspace::MultiWorkspace::new(workspace, window, cx)
        });
        for (window, reports) in [(window, true), (second, false)] {
            window
                .update(cx, |multi, window, cx| {
                    multi.workspace().clone().update(cx, |_, cx| {
                        crate::user_shortcuts::validate(window, cx).detach_and_log_err(cx)
                    });
                    window.remove_window();
                })
                .expect("open");
            if reports {
                reported("access refused", cx);
            }
        }
        cx.run_until_parked();
        assert!(!cx.has_pending_prompt(), "no editor window is left");
    }

    /// CFG-DEV-3: signing is no change by the user, so a `config.xml` Tessera could not read is
    /// kept, and the signature it could not take is reported.
    #[gpui::test]
    async fn signing_keeps_an_unreadable_config(cx: &mut TestAppContext) {
        let (window, workspace, _) = super::super::edit::tests::editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        let folder = cx.update(|_, cx| cx.global::<crate::themes::Themes>().folder.clone());
        let broken = "<NotepadPlus><GUIConfigs>";
        std::fs::write(folder.join("config.xml"), broken).expect("write");
        std::fs::write(folder.join("shortcuts.xml"), with_command("/usr/bin/true")).expect("write");
        cx.update(|_, cx| {
            crate::preferences::init(cx);
            crate::user_shortcuts::set_key(&[4u8; 32], cx);
        });
        super::super::edit::tests::send("IDM_EXECUTE_VALIDATE_SHORTCUTSXML", &workspace, cx);
        let (_, detail) = cx.pending_prompt().expect("a report");
        assert!(detail.contains("config.xml"), "{detail}");
        cx.simulate_prompt_answer("OK");
        assert_eq!(trust(cx), crate::user_shortcuts::Trust::Trusted);
        assert_eq!(
            std::fs::read_to_string(folder.join("config.xml")).expect("config.xml"),
            broken
        );
    }

    /// SHORT-TRUST-1: a signing that ends after a later one began does not replace its signature.
    #[gpui::test]
    async fn the_last_signing_counts(cx: &mut TestAppContext) {
        let (window, workspace, _) = super::super::edit::tests::editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        cx.update(|_, cx| crate::user_shortcuts::set_key(&[4u8; 32], cx));
        let file = cx.update(|_, cx| {
            cx.global::<crate::themes::Themes>()
                .folder
                .join("shortcuts.xml")
        });
        let mut validate = |command: &str| {
            let (open, gate) = futures::channel::oneshot::channel();
            std::fs::write(&file, with_command(command)).expect("write");
            cx.update(|_, cx| crate::user_shortcuts::gate_key(gate, cx));
            super::super::edit::tests::send("IDM_EXECUTE_VALIDATE_SHORTCUTSXML", &workspace, cx);
            open
        };
        let first = validate("/usr/bin/true");
        let second = validate("/usr/bin/false");
        for open in [second, first] {
            open.send(()).ok();
            cx.run_until_parked();
        }
        assert_eq!(trust(cx), crate::user_shortcuts::Trust::Trusted);
    }

    /// Run › Run... (`RunDlg.cpp:394-457`): typing and Save... run nothing; Save... appends the
    /// line to `shortcuts.xml`'s Run commands and the Run menu; only Run, and the saved command
    /// from its menu item once the file is trusted, start the program. A file edited outside
    /// Tessera blocks the saved command with Notepad++'s warning (`NppCommands.cpp:4330-4375`).
    #[gpui::test]
    async fn run_dialog_runs_only_on_run_and_saves_commands(cx: &mut TestAppContext) {
        use crate::shortcut_mapper::ShortcutDialog;
        let (window, workspace, _) = super::super::edit::tests::editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        let host = std::rc::Rc::new(Recorder::default());
        cx.update(|_, cx| {
            cx.set_global(RunHost(host.clone()));
            crate::user_shortcuts::set_key(&[9u8; 32], cx);
        });
        let line = "/usr/bin/true \"$(FILE_NAME)\"";
        let dialog = |cx: &mut VisualTestContext| {
            super::super::edit::tests::send("IDM_EXECUTE", &workspace, cx);
            workspace
                .read_with(cx, |w, cx| w.active_modal::<RunDialog>(cx))
                .expect("the Run dialog")
        };
        let run_dialog = dialog(cx);
        run_dialog.update_in(cx, |dialog, window, cx| dialog.set_line(line, window, cx));
        run_dialog.update_in(cx, |dialog, window, cx| dialog.save(window, cx));
        cx.run_until_parked();
        let save = workspace
            .read_with(cx, |w, cx| w.active_modal::<ShortcutDialog>(cx))
            .expect("the Shortcut dialog");
        save.update_in(cx, |save, window, cx| {
            save.set_fields(Some("True"), "", window, cx);
            save.confirm(&menu::Confirm, window, cx);
        });
        cx.run_until_parked();
        assert!(
            host.spawned.borrow().is_empty(),
            "typing and Save... run nothing"
        );
        let file = cx.update(|_, cx| {
            cx.global::<crate::themes::Themes>()
                .folder
                .join("shortcuts.xml")
        });
        let text = std::fs::read_to_string(&file).expect("shortcuts.xml");
        assert!(
            text.contains(r#"<Command name="True" Ctrl="no" Alt="no" Shift="no" Key="0">/usr/bin/true &quot;$(FILE_NAME)&quot;</Command>"#)
                || text.contains(r#"<Command name="True" Ctrl="no" Alt="no" Shift="no" Key="0">/usr/bin/true "$(FILE_NAME)"</Command>"#),
            "{text}"
        );
        let index = cx.update(|_, cx| crate::user_shortcuts::shortcuts(cx).user_commands.len()) - 1;
        let listed = cx.update(|_, cx| crate::menus::shown(cx).map(|s| s.run_commands.clone()));
        assert!(listed.is_some_and(|commands| commands.iter().any(|(_, name)| name == "True")));

        let run_dialog = dialog(cx);
        run_dialog.update_in(cx, |dialog, window, cx| {
            dialog.set_line(line, window, cx);
            dialog.confirm(&menu::Confirm, window, cx);
        });
        cx.run_until_parked();
        assert_eq!(host.spawned.borrow().len(), 1);
        assert_eq!(host.spawned.borrow()[0].program, "/usr/bin/true");
        assert!(
            workspace
                .read_with(cx, |w, cx| w.active_modal::<RunDialog>(cx))
                .is_none(),
            "Run closes the dialog"
        );

        let saved = crate::menus::NppCommand {
            id: npp_core::shortcuts::user_command(index),
        };
        cx.dispatch_action(saved.clone());
        cx.run_until_parked();
        assert_eq!(host.spawned.borrow().len(), 2);

        // Edited outside Tessera: the saved command is blocked and warned about.
        std::fs::write(&file, text.replace("/usr/bin/true", "/usr/bin/false")).expect("write");
        cx.update(|_, cx| crate::user_shortcuts::init(cx));
        cx.dispatch_action(saved);
        cx.run_until_parked();
        let (message, _) = cx.pending_prompt().expect("the warning");
        assert_eq!(message, "Security Warning");
        cx.simulate_prompt_answer("OK");
        cx.run_until_parked();
        assert_eq!(host.spawned.borrow().len(), 2, "nothing ran");
    }

    /// Final review, finding 8: `shortcuts.xml` edited outside Tessera during the session (no
    /// relaunch) blocks the cached Run command with the Security Warning, and a Mapper write is
    /// refused rather than replacing the edit and signing the result; Validate trusts it again.
    #[gpui::test]
    async fn an_edit_outside_tessera_mid_session_blocks_runs_and_writes(cx: &mut TestAppContext) {
        let (window, workspace, _) = super::super::edit::tests::editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        let host = std::rc::Rc::new(Recorder::default());
        let key = [5u8; 32];
        cx.update(|_, cx| {
            cx.set_global(RunHost(host.clone()));
            crate::user_shortcuts::set_key(&key, cx);
        });
        let file = cx.update(|_, cx| {
            cx.global::<crate::themes::Themes>()
                .folder
                .join("shortcuts.xml")
        });
        // A Tessera write: the Run command is trusted and runs.
        let add = |name: &'static str, cx: &mut VisualTestContext| {
            workspace.update_in(cx, |_, window, cx| {
                crate::user_shortcuts::change(
                    move |shortcuts| {
                        shortcuts
                            .user_commands
                            .push(npp_core::formats::shortcuts::UserCommand {
                                name: name.into(),
                                key: npp_core::shortcuts::KeyCombo {
                                    ctrl: false,
                                    alt: false,
                                    shift: false,
                                    key: 0,
                                },
                                folder: String::new(),
                                command: "/usr/bin/true".into(),
                            })
                    },
                    |_, _, _| {},
                    window,
                    cx,
                )
            });
            cx.run_until_parked();
        };
        add("True", cx);
        let written = std::fs::read_to_string(&file).expect("shortcuts.xml");
        assert!(written.contains("/usr/bin/true"), "{written}");
        let index = cx.update(|_, cx| crate::user_shortcuts::shortcuts(cx).user_commands.len()) - 1;
        let saved = crate::menus::NppCommand {
            id: npp_core::shortcuts::user_command(index),
        };
        cx.dispatch_action(saved.clone());
        cx.run_until_parked();
        assert_eq!(host.spawned.borrow().len(), 1);

        // Edited outside Tessera, no relaunch.
        let theirs = written.replace("/usr/bin/true", "/usr/bin/false");
        std::fs::write(&file, &theirs).expect("write");
        cx.dispatch_action(saved);
        cx.run_until_parked();
        let (message, _) = cx.pending_prompt().expect("the warning");
        assert_eq!(message, "Security Warning");
        cx.simulate_prompt_answer("OK");
        cx.run_until_parked();
        assert_eq!(
            host.spawned.borrow().len(),
            1,
            "the cached command did not run"
        );

        // A Mapper write neither replaces their edit nor signs it.
        add("Other", cx);
        let (message, _) = cx.pending_prompt().expect("the warning");
        assert_eq!(message, "Security Warning");
        cx.simulate_prompt_answer("OK");
        cx.run_until_parked();
        assert_eq!(std::fs::read_to_string(&file).expect("kept"), theirs);
        let stored = cx.update(|_, cx| {
            cx.global::<crate::preferences::Preferences>()
                .config
                .value("shortcutsXmlHMAC", Some("value"))
                .map(str::to_string)
        });
        assert_ne!(
            stored.as_deref(),
            Some(npp_core::formats::shortcuts::hmac(&key, theirs.as_bytes()).as_str()),
            "their edit is not signed"
        );
        assert_eq!(trust(cx), crate::user_shortcuts::Trust::Tampered);

        // Validate, the user's review, trusts it.
        super::super::edit::tests::send("IDM_EXECUTE_VALIDATE_SHORTCUTSXML", &workspace, cx);
        assert_eq!(trust(cx), crate::user_shortcuts::Trust::Trusted);
    }

    /// Final review 2, shortcuts (main-session decision 3): an edit made while the trust check
    /// waits for the Keychain is caught by the read right before the run, and neither the edit
    /// nor the cached command runs.
    #[gpui::test]
    async fn an_edit_during_the_keychain_wait_runs_nothing(cx: &mut TestAppContext) {
        let (window, workspace, _) = super::super::edit::tests::editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        let host = std::rc::Rc::new(Recorder::default());
        cx.update(|_, cx| {
            cx.set_global(RunHost(host.clone()));
            crate::user_shortcuts::set_key(&[6u8; 32], cx);
        });
        let file = cx.update(|_, cx| {
            cx.global::<crate::themes::Themes>()
                .folder
                .join("shortcuts.xml")
        });
        workspace.update_in(cx, |_, window, cx| {
            crate::user_shortcuts::change(
                |shortcuts| {
                    shortcuts
                        .user_commands
                        .push(npp_core::formats::shortcuts::UserCommand {
                            name: "True".into(),
                            key: npp_core::shortcuts::KeyCombo {
                                ctrl: false,
                                alt: false,
                                shift: false,
                                key: 0,
                            },
                            folder: String::new(),
                            command: "/usr/bin/true".into(),
                        })
                },
                |_, _, _| {},
                window,
                cx,
            )
        });
        cx.run_until_parked();
        let written = std::fs::read_to_string(&file).expect("shortcuts.xml");
        let index = cx.update(|_, cx| crate::user_shortcuts::shortcuts(cx).user_commands.len()) - 1;
        let saved = crate::menus::NppCommand {
            id: npp_core::shortcuts::user_command(index),
        };

        // The check is waiting for the key when the file is edited outside Tessera.
        let (open, gate) = futures::channel::oneshot::channel();
        cx.update(|_, cx| crate::user_shortcuts::gate_key(gate, cx));
        cx.dispatch_action(saved);
        cx.run_until_parked();
        assert!(host.spawned.borrow().is_empty(), "waiting for the key");
        let theirs = written.replace("/usr/bin/true", "/usr/bin/false");
        std::fs::write(&file, &theirs).expect("write");
        open.send(()).expect("the check waits");
        cx.run_until_parked();
        let (message, _) = cx.pending_prompt().expect("the warning");
        assert_eq!(message, "Security Warning");
        cx.simulate_prompt_answer("OK");
        cx.run_until_parked();
        assert!(
            host.spawned.borrow().is_empty(),
            "nothing ran: {:?}",
            host.spawned.borrow()
        );
    }

    /// RUN-HIST-1: the combo lists the earlier commands that started, sorted without case and
    /// each once (`addTextToCombo`, `RunDlg.cpp:394-406`, `:506-513`); a failed one leaves the
    /// list (`removeTextFromCombo`, `:407-409`, `:514-521`); a browsed file joins it, quoted with
    /// a space (`:459-478`); choosing an entry puts it in the box. The dialog is created once and
    /// only hidden (`doDialog`, `:524-530`), so the list and the box's text outlive a close.
    #[gpui::test]
    async fn run_history_lists_earlier_commands(cx: &mut TestAppContext) {
        let (window, workspace, _) = super::super::edit::tests::editor_window(cx).await;
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        let host = std::rc::Rc::new(Recorder::default());
        cx.update(|_, cx| cx.set_global(RunHost(host.clone())));
        let dialog = |cx: &mut VisualTestContext| {
            super::super::edit::tests::send("IDM_EXECUTE", &workspace, cx);
            workspace
                .read_with(cx, |w, cx| w.active_modal::<RunDialog>(cx))
                .expect("the Run dialog")
        };
        let run = |line: &str, cx: &mut VisualTestContext| {
            let run_dialog = dialog(cx);
            run_dialog.update_in(cx, |dialog, window, cx| {
                dialog.set_line(line, window, cx);
                dialog.confirm(&menu::Confirm, window, cx);
            });
            cx.run_until_parked();
        };
        run("/usr/bin/true b", cx);
        run("/usr/bin/TRUE a", cx);
        run("/usr/bin/true B", cx);
        assert_eq!(host.spawned.borrow().len(), 3);
        let run_dialog = dialog(cx);
        run_dialog.read_with(cx, |dialog, cx| {
            assert_eq!(dialog.history(cx), ["/usr/bin/TRUE a", "/usr/bin/true b"]);
            assert_eq!(
                dialog.line_for_test(cx),
                "/usr/bin/true B",
                "the last box text"
            );
        });

        run_dialog.update_in(cx, |dialog, window, cx| {
            dialog.picked("/Volumes/My Tools/tool.exe", window, cx)
        });
        run_dialog.read_with(cx, |dialog, cx| {
            assert_eq!(
                dialog.history(cx),
                [
                    "\"/Volumes/My Tools/tool.exe\"",
                    "/usr/bin/TRUE a",
                    "/usr/bin/true b"
                ]
            );
            assert_eq!(dialog.line_for_test(cx), "\"/Volumes/My Tools/tool.exe\"");
        });
        run_dialog.update_in(cx, |dialog, window, cx| {
            dialog.confirm(&menu::Confirm, window, cx)
        });
        cx.run_until_parked();
        run_dialog.update_in(cx, |dialog, window, cx| {
            assert_eq!(
                dialog.history(cx),
                ["/usr/bin/TRUE a", "/usr/bin/true b"],
                "a failed run leaves the list"
            );
            dialog.choose(1, window, cx);
            assert_eq!(dialog.line_for_test(cx), "/usr/bin/true b");
        });
        assert_eq!(
            host.spawned.borrow().len(),
            3,
            "the Windows program did not run"
        );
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
}
