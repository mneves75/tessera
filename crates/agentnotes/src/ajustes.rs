//! Ajustes (plan U18, Appendix A): the font, its size and the theme. They are kept in
//! `ajustes.json` in the app's data folder, written through `safe_save`, and reach Zed as its
//! user settings layer, built with `serde_json` so a value never becomes JSON syntax.
//! The vault folder and the agents have their own flows (`AbrirPasta`, the Agente setup).

use std::path::{Path, PathBuf};

use gpui::{App, BorrowAppContext as _};
use serde::{Deserialize, Serialize};
use settings::SettingsStore;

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
        assert_eq!(loaded.fonte.as_deref(), Some("Menlo"), "trimmed once, where it comes in");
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
}
