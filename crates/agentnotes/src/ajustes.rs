//! Ajustes (plan U18, Appendix A): the font, its size and the theme. They are kept in
//! `ajustes.json` in the app's data folder, written through `safe_save`, and reach Zed as its
//! user settings layer, built with `serde_json` so a value never becomes JSON syntax.
//! The vault folder and the agents have their own flows (`AbrirPasta`, the Agente setup).

use std::path::{Path, PathBuf};

use editor::Editor;
use gpui::{
    App, AppContext as _, BorrowAppContext as _, Context, DismissEvent, Entity, EventEmitter,
    FocusHandle, Focusable, WeakEntity, Window, px,
};
use serde::{Deserialize, Serialize};
use settings::SettingsStore;
use theme::ActiveTheme as _;
use ui::{Button, ButtonStyle, Color, Label, LabelSize, h_flex, prelude::*, v_flex};
use workspace::{ModalView, Workspace};

pub const FILE: &str = "ajustes.json";
pub const MIN_SIZE: f32 = 10.0;
pub const MAX_SIZE: f32 = 32.0;
const DEFAULT_SIZE: f32 = 15.0;
const MAX_FONT_NAME: usize = 100;
const READ_LIMIT: u64 = 64 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tema {
    #[default]
    Sistema,
    Claro,
    Escuro,
}

impl Tema {
    pub fn label(self) -> &'static str {
        match self {
            Tema::Sistema => "Sistema",
            Tema::Claro => "Claro",
            Tema::Escuro => "Escuro",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Tema::Sistema => Tema::Claro,
            Tema::Claro => Tema::Escuro,
            Tema::Escuro => Tema::Sistema,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Ajustes {
    /// The editor's font; `None` keeps Zed's.
    pub fonte: Option<String>,
    pub tamanho: f32,
    pub tema: Tema,
}

impl Default for Ajustes {
    fn default() -> Self {
        Self {
            fonte: None,
            tamanho: DEFAULT_SIZE,
            tema: Tema::Sistema,
        }
    }
}

impl Ajustes {
    /// The settings in `folder`, or the defaults when there are none. A file that does not
    /// parse or holds bad values is an error: the caller says so and keeps the defaults,
    /// leaving the file for the owner to fix.
    pub fn load(folder: &Path) -> Result<Self, String> {
        let path = folder.join(FILE);
        let bytes = match safe_save::read_bound_at_most(&path, READ_LIMIT) {
            Ok((bytes, _)) => bytes,
            Err(error) if is_missing(&path) => {
                let _ = error;
                return Ok(Self::default());
            }
            Err(error) => return Err(format!("Os ajustes não puderam ser lidos: {error}")),
        };
        let ajustes: Self = serde_json::from_slice(&bytes)
            .map_err(|error| format!("Os ajustes estão inválidos: {error}"))?;
        ajustes.checked()
    }

    /// Writes the settings to `folder`, atomically.
    pub fn save(&self, folder: &Path) -> Result<PathBuf, String> {
        let ajustes = self.clone().checked()?;
        let path = folder.join(FILE);
        let mut bytes = serde_json::to_vec_pretty(&ajustes).map_err(|e| e.to_string())?;
        bytes.push(b'\n');
        let fail = |error: safe_save::SaveError| format!("Os ajustes não foram salvos: {error}");
        let binding = safe_save::FileBinding::destination(&path).map_err(fail)?;
        safe_save::write_atomically(&path, &bytes, &binding).map_err(fail)?;
        Ok(path)
    }

    /// The same settings with the size moved by `steps` points, kept in range.
    pub fn resized(&self, steps: f32) -> Self {
        Self {
            tamanho: (self.tamanho + steps).clamp(MIN_SIZE, MAX_SIZE),
            ..self.clone()
        }
    }

    fn checked(self) -> Result<Self, String> {
        if !self.tamanho.is_finite() || !(MIN_SIZE..=MAX_SIZE).contains(&self.tamanho) {
            return Err(format!(
                "O tamanho da fonte tem de ficar entre {MIN_SIZE} e {MAX_SIZE}."
            ));
        }
        if let Some(fonte) = &self.fonte {
            let fonte = fonte.trim();
            if fonte.is_empty() || fonte.chars().count() > MAX_FONT_NAME {
                return Err("O nome da fonte está vazio ou longo demais.".to_owned());
            }
            if fonte.chars().any(char::is_control) {
                return Err("O nome da fonte tem caracteres de controle.".to_owned());
            }
        }
        Ok(Self {
            fonte: self.fonte.map(|f| f.trim().to_owned()),
            ..self
        })
    }

    /// The user settings layer these settings make.
    pub fn layer(&self) -> serde_json::Value {
        let mode = match self.tema {
            Tema::Sistema => "system",
            Tema::Claro => "light",
            Tema::Escuro => "dark",
        };
        let mut layer = serde_json::json!({
            "buffer_font_size": self.tamanho,
            "theme": { "mode": mode, "light": "One Light", "dark": "One Dark" },
        });
        if let Some(fonte) = &self.fonte {
            layer["buffer_font_family"] = serde_json::Value::String(fonte.clone());
        }
        layer
    }

    /// Saves these settings to `folder`, then applies them: a save that fails leaves the running
    /// app on `previous`, and a layer Zed refuses puts `previous` back on disk.
    pub fn commit(self, previous: &Ajustes, folder: &Path, cx: &mut App) -> Result<Self, String> {
        let checked = self.checked()?;
        checked.save(folder)?;
        if let Err(error) = checked.apply(cx) {
            return match previous.save(folder) {
                Ok(_) => Err(error),
                Err(undo) => Err(format!("{error} {undo}")),
            };
        }
        Ok(checked)
    }

    /// Hands the layer to Zed; a layer Zed refuses is an error, and nothing changes.
    pub fn apply(&self, cx: &mut App) -> Result<(), String> {
        let layer = self.layer().to_string();
        cx.update_global::<SettingsStore, _>(|store, cx| {
            match store.set_user_settings(&layer, cx).parse_error() {
                Some(error) => Err(format!("O Zed recusou os ajustes: {error}")),
                None => Ok(()),
            }
        })
    }
}

fn is_missing(path: &Path) -> bool {
    matches!(path.symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
}

/// The modal pane for editing font, size and theme (plan U18).
pub struct AjustesView {
    data_dir: PathBuf,
    ajustes: Ajustes,
    font_input: Entity<Editor>,
    vault: Option<String>,
    error: Option<String>,
    focus: FocusHandle,
    workspace: WeakEntity<Workspace>,
}

impl EventEmitter<DismissEvent> for AjustesView {}

impl Focusable for AjustesView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ModalView for AjustesView {}

impl AjustesView {
    pub fn toggle(
        workspace: &mut Workspace,
        data_dir: PathBuf,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let vault = workspace
            .panel::<crate::library::Library>(cx)
            .and_then(|lib| lib.read(cx).vault().map(|p| p.display().to_string()));
        let weak = cx.entity().downgrade();
        workspace.toggle_modal(window, cx, |window, cx| {
            Self::new(data_dir, vault, weak, window, cx)
        });
    }

    pub fn new(
        data_dir: PathBuf,
        vault: Option<String>,
        workspace: WeakEntity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (ajustes, error) = match Ajustes::load(&data_dir) {
            Ok(a) => (a, None),
            Err(e) => (Ajustes::default(), Some(e)),
        };
        let initial_font = ajustes.fonte.clone().unwrap_or_default();
        let font_input = cx.new(|cx| {
            let mut editor = Editor::single_line(window, cx);
            editor.set_placeholder_text("Padrão do sistema", window, cx);
            if !initial_font.is_empty() {
                editor.set_text(initial_font, window, cx);
            }
            editor
        });
        Self {
            data_dir,
            ajustes,
            font_input,
            vault,
            error,
            focus: cx.focus_handle(),
            workspace,
        }
    }

    pub fn cycle_theme(&mut self, cx: &mut Context<Self>) {
        let next = Ajustes {
            tema: self.ajustes.tema.next(),
            ..self.ajustes.clone()
        };
        self.commit(next, cx);
    }

    pub fn bump_size(&mut self, delta: f32, cx: &mut Context<Self>) {
        let next = self.ajustes.resized(delta);
        self.commit(next, cx);
    }

    pub fn apply_font(&mut self, cx: &mut Context<Self>) {
        let raw = self.font_input.read(cx).text(cx);
        let trimmed = raw.trim();
        let next = Ajustes {
            fonte: (!trimmed.is_empty()).then(|| trimmed.to_owned()),
            ..self.ajustes.clone()
        };
        self.commit(next, cx);
    }

    fn commit(&mut self, next: Ajustes, cx: &mut Context<Self>) {
        match next.commit(&self.ajustes, &self.data_dir, cx) {
            Ok(saved) => {
                self.ajustes = saved;
                self.error = None;
            }
            Err(error) => {
                self.error = Some(error);
            }
        }
        cx.notify();
    }
}

impl Render for AjustesView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors();
        let tamanho = format!("{:.0} pt", self.ajustes.tamanho);
        let tema = self.ajustes.tema.label();
        let vault_label = self
            .vault
            .clone()
            .unwrap_or_else(|| "Nenhum cofre aberto".to_owned());

        v_flex()
            .id("ajustes-modal")
            .key_context("AjustesModal")
            .track_focus(&self.focus)
            .on_action(cx.listener(|_, _: &menu::Cancel, _, cx| cx.emit(DismissEvent)))
            .on_action(cx.listener(|this, _: &menu::Confirm, _, cx| this.apply_font(cx)))
            .w(px(460.0))
            .p_4()
            .gap_3()
            .bg(colors.elevated_surface_background)
            .border_1()
            .border_color(colors.border)
            .rounded_md()
            .child(
                h_flex()
                    .justify_between()
                    .child(Label::new("Ajustes").size(LabelSize::Large))
                    .child(
                        Button::new("fechar-ajustes", "Fechar")
                            .style(ButtonStyle::Subtle)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                    ),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        Label::new("Fonte do editor")
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .px_2()
                                    .py_1()
                                    .border_1()
                                    .border_color(colors.border)
                                    .rounded_sm()
                                    .child(self.font_input.clone()),
                            )
                            .child(
                                Button::new("aplicar-fonte", "Aplicar")
                                    .on_click(cx.listener(|this, _, _, cx| this.apply_font(cx))),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .justify_between()
                    .child(
                        Label::new("Tamanho da fonte")
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                Button::new("tamanho-menor", "−").on_click(
                                    cx.listener(|this, _, _, cx| this.bump_size(-1.0, cx)),
                                ),
                            )
                            .child(Label::new(tamanho))
                            .child(
                                Button::new("tamanho-maior", "+").on_click(
                                    cx.listener(|this, _, _, cx| this.bump_size(1.0, cx)),
                                ),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .justify_between()
                    .child(
                        Label::new("Tema")
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                    )
                    .child(
                        Button::new("alternar-tema", tema)
                            .on_click(cx.listener(|this, _, _, cx| this.cycle_theme(cx))),
                    ),
            )
            .child(
                h_flex()
                    .justify_between()
                    .gap_2()
                    .child(
                        v_flex()
                            .flex_1()
                            .overflow_hidden()
                            .child(
                                Label::new("Cofre atual")
                                    .size(LabelSize::Small)
                                    .color(Color::Muted),
                            )
                            .child(Label::new(vault_label).truncate()),
                    )
                    .child(
                        Button::new("trocar-cofre", "Abrir pasta…").on_click(cx.listener(
                            |_, _, window, cx| {
                                cx.emit(DismissEvent);
                                window.dispatch_action(Box::new(crate::app::AbrirPasta), cx);
                            },
                        )),
                    ),
            )
            .child(
                h_flex()
                    .justify_between()
                    .child(
                        Label::new("Agentes ACP")
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                    )
                    .child(
                        Button::new("abrir-agentes", "Abrir painel Agente").on_click(cx.listener(
                            |this, _, window, cx| {
                                cx.emit(DismissEvent);
                                if let Some(ws) = this.workspace.upgrade() {
                                    ws.update(cx, |ws, cx| {
                                        ws.toggle_panel_focus::<crate::agent::AgentDock>(
                                            window, cx,
                                        );
                                    });
                                }
                            },
                        )),
                    ),
            )
            .children(
                self.error
                    .as_ref()
                    .map(|e| Label::new(e.clone()).color(Color::Error)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip_and_default_when_missing() {
        let dir = tempfile::tempdir().expect("dir");
        assert_eq!(Ajustes::load(dir.path()), Ok(Ajustes::default()));
        let ajustes = Ajustes {
            fonte: Some("  Menlo ".into()),
            tamanho: 18.0,
            tema: Tema::Escuro,
        };
        ajustes.save(dir.path()).expect("save");
        let loaded = Ajustes::load(dir.path()).expect("load");
        assert_eq!(
            loaded.fonte.as_deref(),
            Some("Menlo"),
            "trimmed once, where it comes in"
        );
        assert_eq!((loaded.tamanho, loaded.tema), (18.0, Tema::Escuro));
    }

    #[test]
    fn bad_files_and_values_are_refused() {
        let dir = tempfile::tempdir().expect("dir");
        for bad in [
            "não é json",
            r#"{"tamanho": 4}"#,
            r#"{"tamanho": 400}"#,
            r#"{"fonte": ""}"#,
            r#"{"fonte": "a\u0007b"}"#,
            r#"{"tema": "roxo"}"#,
            r#"{"extra": 1}"#,
        ] {
            std::fs::write(dir.path().join(FILE), bad).expect("write");
            assert!(Ajustes::load(dir.path()).is_err(), "{bad} must be refused");
        }
        let long = Ajustes {
            fonte: Some("x".repeat(MAX_FONT_NAME + 1)),
            ..Ajustes::default()
        };
        assert!(long.save(dir.path()).is_err());
        let nan = Ajustes {
            tamanho: f32::NAN,
            ..Ajustes::default()
        };
        assert!(nan.save(dir.path()).is_err());
    }

    #[test]
    fn the_size_stays_in_range_and_the_theme_cycles() {
        let base = Ajustes::default();
        assert_eq!(base.resized(1.0).tamanho, DEFAULT_SIZE + 1.0);
        assert_eq!(base.resized(-100.0).tamanho, MIN_SIZE);
        assert_eq!(base.resized(100.0).tamanho, MAX_SIZE);
        assert_eq!(Tema::Sistema.next().next().next(), Tema::Sistema);
    }

    #[test]
    fn a_font_name_stays_a_string_in_the_layer() {
        let ajustes = Ajustes {
            fonte: Some(r#"Evil", "theme": "x"#.into()),
            ..Ajustes::default()
        };
        let layer = ajustes.layer();
        assert_eq!(layer["buffer_font_family"], r#"Evil", "theme": "x"#);
        assert_eq!(layer["theme"]["mode"], "system");
    }

    #[gpui::test]
    fn the_layer_reaches_zed(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let store = SettingsStore::test(cx);
            cx.set_global(store);
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            let ajustes = Ajustes::default().resized(5.0);
            ajustes.apply(cx).expect("applied");
            use settings::Settings as _;
            let size = theme_settings::ThemeSettings::get_global(cx).buffer_font_size(cx);
            assert_eq!(f32::from(size), DEFAULT_SIZE + 5.0);
        });
    }

    #[gpui::test]
    fn settings_that_fail_to_save_never_reach_the_app(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let store = SettingsStore::test(cx);
            cx.set_global(store);
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            use settings::Settings as _;
            let size = |cx: &App| {
                f32::from(theme_settings::ThemeSettings::get_global(cx).buffer_font_size(cx))
            };
            let dir = tempfile::tempdir().expect("dir");
            let not_a_folder = dir.path().join("arquivo");
            std::fs::write(&not_a_folder, "x").expect("file");
            let before = size(cx);

            let previous = Ajustes::default();
            let failed = previous.resized(5.0).commit(&previous, &not_a_folder, cx);
            assert!(failed.is_err(), "the save must fail");
            assert_eq!(size(cx), before, "an unsaved change is not applied");

            let saved = previous
                .resized(3.0)
                .commit(&previous, dir.path(), cx)
                .expect("saved and applied");
            assert_eq!(size(cx), DEFAULT_SIZE + 3.0);
            assert_eq!(Ajustes::load(dir.path()), Ok(saved));
        });
    }
}
