//! Agent Notes: Markdown notes on Tessera's engine, for macOS and Linux.
//!
//! The S1 skeleton (`docs/specs/agentnotes/plan.md`, U2): one window with Zed's editor over a note
//! the user picks. It writes nothing; notes are saved through `safe_save` once its Linux backend
//! lands (U5).

use std::{
    io::Read as _,
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::Context as _;
use assets::Assets;
use editor::Editor;
use gpui::{
    App, Bounds, Context, Entity, FocusHandle, Focusable, KeyBinding, PathPromptOptions,
    SharedString, TitlebarOptions, Window, WindowBounds, WindowOptions, actions, px, size,
};
use http_client::BlockedHttpClient;
use language::Buffer;
use settings::{KeymapFile, SettingsStore};
use theme::ActiveTheme as _;
use ui::{Button, Label, prelude::*};

actions!(agentnotes, [AbrirNota, AbrirPasta, Sair]);

/// The Wayland app id and, later, the macOS bundle id.
const APP_ID: &str = "dev.mneves.agentnotes";
/// A note larger than this is refused instead of read into memory.
const MAX_NOTE_BYTES: u64 = 16 * 1024 * 1024;

/// Defaults on top of Zed's: nothing reaches the network, and no language server, formatter, git
/// or AI feature starts.
const SETTINGS: &str = r#"{
  "telemetry": { "diagnostics": false, "metrics": false },
  "auto_update": false,
  "disable_ai": true,
  "enable_language_server": false,
  "show_edit_predictions": false,
  "edit_predictions": { "provider": "none" },
  "git": { "disable_git": true },
  "load_direnv": "disabled",
  "prettier": { "allowed": false },
  "format_on_save": "off",
  "soft_wrap": "editor_width"
}"#;

fn main() -> anyhow::Result<()> {
    env_logger::builder()
        .filter_level(log::LevelFilter::Info)
        .parse_default_env()
        .init();
    // Before anything reads a Zed path, so Zed's own folders are never touched.
    let data = data_dir(
        std::env::var_os("AGENTNOTES_DATA_DIR").map(PathBuf::from),
        std::env::var_os("XDG_DATA_HOME").map(PathBuf::from),
        paths::home_dir(),
    );
    std::fs::create_dir_all(&data)
        .with_context(|| format!("creating the data folder {}", data.display()))?;
    paths::set_custom_data_dir(&data.to_string_lossy());
    let note = std::env::args_os().nth(1).map(PathBuf::from);

    gpui_platform::application()
        .with_assets(Assets)
        .run(move |cx| {
            let version = release_channel::AppVersion::load(env!("CARGO_PKG_VERSION"), None, None);
            release_channel::init(version, cx);
            if let Err(error) = Assets.load_fonts(cx) {
                log::error!("fonts: {error:#}");
            }
            cx.set_http_client(Arc::new(BlockedHttpClient::new()));
            settings::init(cx);
            cx.update_global::<SettingsStore, _>(|store, cx| {
                if let Some(error) = store.set_global_settings(SETTINGS, cx).parse_error() {
                    log::error!("Agent Notes default settings: {error}");
                }
            });
            theme_settings::init(theme::LoadThemes::All(Box::new(Assets)), cx);
            editor::init(cx);
            bind_keys(cx);
            cx.on_action(|_: &Sair, cx| cx.quit());
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            if let Err(error) = open_window(note.clone(), cx) {
                // `cx.quit()` would be lost on Linux: GPUI calls this before its event loop
                // starts, and calloop clears the stop signal when the loop starts. With no
                // window, nothing is open to save.
                log::error!("opening the window: {error:#}");
                std::process::exit(1);
            }
            cx.activate(true);
        });
    Ok(())
}

/// `AGENTNOTES_DATA_DIR` when it is absolute; else the platform's application-data folder.
fn data_dir(custom: Option<PathBuf>, xdg_data: Option<PathBuf>, home: &Path) -> PathBuf {
    if let Some(dir) = custom.filter(|dir| dir.is_absolute()) {
        return dir;
    }
    if cfg!(target_os = "macos") {
        home.join("Library/Application Support/AgentNotes")
    } else {
        xdg_data
            .filter(|dir| dir.is_absolute())
            .unwrap_or_else(|| home.join(".local/share"))
            .join("agentnotes")
    }
}

fn bind_keys(cx: &mut App) {
    // Bindings for actions this binary does not link are skipped.
    match KeymapFile::load_asset_allow_partial_failure(settings::DEFAULT_KEYMAP_PATH, cx) {
        Ok(bindings) => cx.bind_keys(bindings),
        Err(error) => log::error!("keymap: {error:#}"),
    }
    let [nota, pasta, sair] = if cfg!(target_os = "macos") {
        ["cmd-o", "cmd-shift-o", "cmd-q"]
    } else {
        ["ctrl-o", "ctrl-shift-o", "ctrl-q"]
    };
    cx.bind_keys([
        KeyBinding::new(nota, AbrirNota, None),
        KeyBinding::new(pasta, AbrirPasta, None),
        KeyBinding::new(sair, Sair, None),
    ]);
}

fn open_window(note: Option<PathBuf>, cx: &mut App) -> anyhow::Result<()> {
    let bounds = Bounds::centered(None, size(px(960.), px(720.)), cx);
    let options = WindowOptions {
        titlebar: Some(TitlebarOptions {
            title: Some("Agent Notes".into()),
            ..Default::default()
        }),
        app_id: Some(APP_ID.to_owned()),
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(size(px(360.), px(240.))),
        ..Default::default()
    };
    cx.open_window(options, |window, cx| {
        cx.new(|cx| {
            let mut view = NoteWindow::new(window, cx);
            if let Some(path) = note {
                view.load(path, window, cx);
            }
            view
        })
    })?;
    Ok(())
}

struct NoteWindow {
    focus: FocusHandle,
    editor: Entity<Editor>,
    note: Option<PathBuf>,
    folder: Option<PathBuf>,
    problem: Option<SharedString>,
}

impl NoteWindow {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let editor = new_editor(String::new(), window, cx);
        window.focus(&editor.focus_handle(cx), cx);
        Self {
            focus: cx.focus_handle(),
            editor,
            note: None,
            folder: None,
            problem: None,
        }
    }

    fn abrir_nota(&mut self, _: &AbrirNota, window: &mut Window, cx: &mut Context<Self>) {
        self.pick(false, window, cx);
    }

    fn abrir_pasta(&mut self, _: &AbrirPasta, window: &mut Window, cx: &mut Context<Self>) {
        self.pick(true, window, cx);
    }

    /// Asks the platform's picker (an open panel on macOS, xdg-desktop-portal on Linux) for one
    /// note, or one folder.
    fn pick(&mut self, folder: bool, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: !folder,
            directories: folder,
            multiple: false,
            prompt: Some("Abrir".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let path = match picked.await {
                Ok(Ok(Some(mut paths))) if !paths.is_empty() => paths.swap_remove(0),
                // Cancelled, or the picker went away with the window.
                Ok(Ok(_)) | Err(_) => return,
                Ok(Err(error)) => {
                    let message = format!("O seletor de arquivos falhou: {error:#}");
                    this.update(cx, |this, cx| this.show_problem(message, cx)).ok();
                    return;
                }
            };
            this.update_in(cx, |this, window, cx| {
                if folder {
                    this.folder = Some(path);
                    this.problem = None;
                    cx.notify();
                } else {
                    this.load(path, window, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn load(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let reading = cx.background_spawn({
            let path = path.clone();
            async move { read_note(&path) }
        });
        cx.spawn_in(window, async move |this, cx| {
            let text = reading.await;
            this.update_in(cx, |this, window, cx| match text {
                Ok(text) => {
                    this.editor = new_editor(text, window, cx);
                    window.focus(&this.editor.focus_handle(cx), cx);
                    this.note = Some(path);
                    this.problem = None;
                    cx.notify();
                }
                Err(error) => {
                    let message = format!("Não foi possível abrir {}: {error:#}", path.display());
                    this.show_problem(message, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn show_problem(&mut self, message: String, cx: &mut Context<Self>) {
        self.problem = Some(message.into());
        cx.notify();
    }

    fn caption(&self) -> SharedString {
        if let Some(problem) = &self.problem {
            return problem.clone();
        }
        let note = self.note.as_deref().map(Path::display);
        match (note, self.folder.as_deref().map(Path::display)) {
            (Some(note), Some(folder)) => format!("{note} · pasta {folder}").into(),
            (Some(note), None) => note.to_string().into(),
            (None, Some(folder)) => format!("Pasta {folder}").into(),
            (None, None) => "Nenhuma nota aberta".into(),
        }
    }
}

impl Focusable for NoteWindow {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for NoteWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors();
        let caption = Label::new(self.caption())
            .color(if self.problem.is_some() {
                Color::Error
            } else {
                Color::Muted
            })
            .truncate();
        v_flex()
            .key_context("AgentNotes")
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::abrir_nota))
            .on_action(cx.listener(Self::abrir_pasta))
            .size_full()
            .bg(colors.editor_background)
            .text_color(colors.text)
            .child(
                h_flex()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .border_b_1()
                    .border_color(colors.border)
                    .child(
                        Button::new("abrir-nota", "Abrir nota…").on_click(cx.listener(
                            |this, _, window, cx| this.abrir_nota(&AbrirNota, window, cx),
                        )),
                    )
                    .child(
                        Button::new("abrir-pasta", "Abrir pasta…").on_click(cx.listener(
                            |this, _, window, cx| this.abrir_pasta(&AbrirPasta, window, cx),
                        )),
                    )
                    .child(div().min_w_0().child(caption)),
            )
            .child(div().flex_1().min_h_0().child(self.editor.clone()))
    }
}

fn new_editor(text: String, window: &mut Window, cx: &mut App) -> Entity<Editor> {
    let buffer = cx.new(|cx| Buffer::local(text, cx));
    cx.new(|cx| Editor::for_buffer(buffer, None, window, cx))
}

/// Reads a note of at most [`MAX_NOTE_BYTES`] as UTF-8. The read itself is bounded, so a file
/// that grows after the size check is still refused.
fn read_note(path: &Path) -> anyhow::Result<String> {
    let metadata = std::fs::metadata(path)?;
    anyhow::ensure!(metadata.is_file(), "não é um arquivo comum");
    anyhow::ensure!(metadata.len() <= MAX_NOTE_BYTES, "a nota passa de 16 MB");
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(MAX_NOTE_BYTES + 1)
        .read_to_end(&mut bytes)?;
    anyhow::ensure!(bytes.len() as u64 <= MAX_NOTE_BYTES, "a nota passa de 16 MB");
    String::from_utf8(bytes).context("a nota não é UTF-8 válido")
}
