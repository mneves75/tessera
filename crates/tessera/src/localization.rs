//! Localization (M7; chapter `docs/spec/13-a11y-l10n.md`, L10N-*): the user's `nativeLang.xml`,
//! read through the settings door at start-up (`Parameters.cpp:1622-1657`), relabels the menu bar
//! and the Preferences dialog. Preferences > General > Localization switches the language at
//! once, as Notepad++ does: it copies the chosen file over `nativeLang.xml` and reloads
//! (`preferenceDlg.cpp:919-945`, `Parameters.cpp:892-899`, `NppBigSwitch.cpp:1025-1039`).

use std::path::Path;

use gpui::App;
use npp_core::formats::{MAX_FILE_BYTES, native_lang::NativeLang};
use safe_save::settings::{self as door, Root};

use crate::themes::Themes;

/// The user's file in the settings folder (`Parameters.cpp:1628-1630`).
pub const NATIVE_LANG: &str = "nativeLang.xml";

/// The localization folder Tessera ships, Notepad++'s `localization\` (`Notepad_plus_Window.cpp:
/// 220-227`): three of its files, by name.
pub const SHIPPED: &[(&str, &[u8])] = &[
    (
        "english.xml",
        include_bytes!("../../npp_core/tests/fixtures/nativeLang/english.xml"),
    ),
    (
        "french.xml",
        include_bytes!("../../npp_core/tests/fixtures/nativeLang/french.xml"),
    ),
    (
        "brazilian_portuguese.xml",
        include_bytes!("../../npp_core/tests/fixtures/nativeLang/brazilian_portuguese.xml"),
    ),
];

pub struct Localization {
    english: NativeLang,
    current: Option<NativeLang>,
}

impl gpui::Global for Localization {}

impl Localization {
    /// Reads `nativeLang.xml` through `root`. A missing, refused or broken file gives English
    /// with no notice, as Notepad++ falls back to its resources (`Parameters.cpp:1651-1657`).
    pub fn load(root: Option<&Root>) -> Localization {
        let current = root
            .and_then(|root| root.read(Path::new(NATIVE_LANG), MAX_FILE_BYTES).ok())
            .and_then(|bytes| NativeLang::parse(&bytes).ok());
        Localization {
            english: NativeLang::parse(SHIPPED[0].1).unwrap_or_default(),
            current,
        }
    }

    /// The file the menus are relabeled with: none for English (`localization.cpp:173-176`).
    pub fn translation(&self) -> Option<&NativeLang> {
        self.current.as_ref().filter(|lang| !lang.is_english())
    }

    /// The dialog strings: the translation's, else English's.
    pub fn strings(&self) -> &NativeLang {
        self.translation().unwrap_or(&self.english)
    }

    /// The Localization list's selection: English unless a listed file is loaded
    /// (`preferenceDlg.cpp:791-800`).
    pub fn language(&self) -> &'static str {
        self.translation()
            .and_then(NativeLang::language)
            .unwrap_or("English")
    }
}

/// The languages of [`SHIPPED`], as the Localization list names them.
pub fn languages() -> impl Iterator<Item = &'static str> {
    SHIPPED
        .iter()
        .filter_map(|(file, _)| npp_core::formats::native_lang::language_of(file))
}

/// Loads the user's localization from the themes' settings folder.
pub fn init(cx: &mut App) {
    let localization = Localization::load(cx.global::<Themes>().root.as_ref());
    cx.set_global(localization);
}

/// Switches to `language`: its shipped file is written over `nativeLang.xml` through the door
/// and applied at once. Returns false for a language Tessera does not ship. With no settings
/// folder the switch lasts until quit.
pub fn switch(language: &str, cx: &mut App) -> door::Result<bool> {
    let Some((_, bytes)) = SHIPPED
        .iter()
        .find(|(file, _)| npp_core::formats::native_lang::language_of(file) == Some(language))
    else {
        return Ok(false);
    };
    if let Some(root) = &cx.global::<Themes>().root {
        root.write(Path::new(NATIVE_LANG), bytes)?;
    }
    cx.global_mut::<Localization>().current = NativeLang::parse(bytes).ok();
    crate::menus::refresh(cx);
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings_root() -> (tempfile::TempDir, Root) {
        let folder = tempfile::tempdir().expect("folder");
        let root = Root::open(&folder.path().canonicalize().expect("real")).expect("root");
        (folder, root)
    }

    /// L10N-LOAD-1: no file, a broken file or the English file is English; a translation is
    /// read through the door.
    #[test]
    fn native_lang_is_read_through_the_door() {
        let (_folder, root) = settings_root();
        assert_eq!(Localization::load(Some(&root)).language(), "English");
        assert!(Localization::load(None).translation().is_none());
        root.write(Path::new(NATIVE_LANG), b"<NotepadPlus><Native")
            .expect("write");
        assert_eq!(Localization::load(Some(&root)).language(), "English");
        root.write(Path::new(NATIVE_LANG), SHIPPED[0].1)
            .expect("write");
        let english = Localization::load(Some(&root));
        assert!(english.translation().is_none(), "English is not applied");
        assert_eq!(english.strings().preference_title(), Some("Preferences"));
        root.write(Path::new(NATIVE_LANG), SHIPPED[1].1)
            .expect("write");
        let french = Localization::load(Some(&root));
        assert_eq!(french.language(), "Français");
        assert_ne!(french.strings().preference_title(), Some("Preferences"));
    }

    #[test]
    fn shipped_languages_are_listed() {
        assert_eq!(
            languages().collect::<Vec<_>>(),
            ["English", "Français", "Português (Brasil)"]
        );
    }
}
