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
/// 220-227`): its 95 files, by name, in file-name order (L10N-SHIP-1).
pub const SHIPPED: &[(&str, &[u8])] = include!("localization_files.rs");

/// The shipped file named `name`.
pub fn shipped(name: &str) -> Option<&'static [u8]> {
    SHIPPED
        .iter()
        .find(|(file, _)| *file == name)
        .map(|(_, bytes)| *bytes)
}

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
            english: shipped("english.xml")
                .and_then(|bytes| NativeLang::parse(bytes).ok())
                .unwrap_or_default(),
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

/// A message box's title and text as `NativeLangSpeaker::messageBox` shows it
/// (`localization.cpp:1493-1523`, L10N-MSG-1): the translation's `<MessageBox><key>` when it has
/// both a title and a message (`getMsgBoxLang`, `:1313-1338`), else the English defaults;
/// `$INT_REPLACE$` and `$STR_REPLACE$` filled in; an empty or `0` title is `common-error`'s.
pub fn message(
    cx: &App,
    key: &str,
    title: &str,
    text: &str,
    int_info: i64,
    str_info: Option<&str>,
) -> (String, String) {
    let translation = cx
        .try_global::<Localization>()
        .and_then(Localization::translation);
    let (mut title, mut text) = translation
        .and_then(|lang| lang.message(key))
        .filter(|(title, text)| !title.is_empty() && !text.is_empty())
        .map_or_else(
            || (title.to_owned(), text.to_owned()),
            |(title, text)| (title.to_owned(), text.to_owned()),
        );
    for part in [&mut title, &mut text] {
        *part = part.replace("$INT_REPLACE$", &int_info.to_string());
        if let Some(info) = str_info {
            *part = part.replace("$STR_REPLACE$", info);
        }
    }
    if title.is_empty() || title == "0" {
        title = translation
            .and_then(|lang| lang.misc("common-error"))
            .unwrap_or("Error")
            .to_owned();
    }
    (title, text)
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
        root.write(
            Path::new(NATIVE_LANG),
            shipped("english.xml").expect("english"),
        )
        .expect("write");
        let english = Localization::load(Some(&root));
        assert!(english.translation().is_none(), "English is not applied");
        assert_eq!(english.strings().preference_title(), Some("Preferences"));
        root.write(
            Path::new(NATIVE_LANG),
            shipped("french.xml").expect("french"),
        )
        .expect("write");
        let french = Localization::load(Some(&root));
        assert_eq!(french.language(), "Français");
        assert_ne!(french.strings().preference_title(), Some("Preferences"));
    }

    /// L10N-SHIP-1: the Localization list names every shipped file, in file-name order, as
    /// Notepad++ lists its `localization\` folder (`Notepad_plus_Window.cpp:220-227`).
    #[test]
    fn shipped_languages_are_listed() {
        let listed: Vec<_> = languages().collect();
        assert_eq!(listed.len(), 95);
        assert_eq!(
            listed.len(),
            npp_core::formats::native_lang::LOCALIZATIONS.len()
        );
        for language in ["English", "Français", "Português (Brasil)", "日本語"] {
            assert!(listed.contains(&language), "{language} is listed");
        }
    }

    /// L10N-SHIP-1: the shipped list is the folder's files, so a file added there is shipped.
    #[test]
    fn the_shipped_list_is_the_folder() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("localization");
        let mut names: Vec<String> = std::fs::read_dir(folder)
            .expect("folder")
            .map(|entry| {
                entry
                    .expect("entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        names.sort();
        let shipped: Vec<&str> = SHIPPED.iter().map(|(name, _)| *name).collect();
        assert_eq!(shipped, names);
    }

    /// L10N-SHIP-1: every shipped file parses, is the language its name says, and relabels the
    /// menu bar: each top-level menu takes the file's name for it (L10N-MENU-1).
    #[test]
    fn every_shipped_file_parses_and_relabels_the_menus() {
        let state = crate::menus::MenuState::default();
        let english: Vec<String> = crate::menus::app_menus(&state, None)
            .iter()
            .map(|menu| menu.name.to_string())
            .collect();
        for (file, bytes) in SHIPPED {
            let lang = NativeLang::parse(bytes).unwrap_or_else(|error| panic!("{file}: {error}"));
            assert!(
                npp_core::formats::native_lang::language_of(file).is_some(),
                "{file} is listed"
            );
            // v8.9.9's azerbaijani.xml names itself `azerbaijan.xml`, a name the list does not
            // know: loaded, it selects English there, in Notepad++ too.
            if *file != "azerbaijani.xml" {
                assert_eq!(
                    lang.language(),
                    npp_core::formats::native_lang::language_of(file),
                    "{file}"
                );
            }
            let names: Vec<String> = crate::menus::app_menus(&state, Some(&lang))
                .iter()
                .map(|menu| menu.name.to_string())
                .collect();
            assert_eq!(names.len(), english.len(), "{file}");
            for menu_id in ["file", "edit", "search", "view", "settings"] {
                let expected = lang.entry(menu_id).map(|name| {
                    crate::menus::rename_app(&npp_core::formats::native_lang::plain(name))
                });
                if let Some(expected) = expected {
                    assert!(names.contains(&expected), "{file}: {expected} in {names:?}");
                }
            }
            if !lang.is_english() && file.contains("french") {
                assert_ne!(names, english, "{file} relabels");
            }
        }
    }
}

#[cfg(test)]
mod message_tests {
    use super::*;

    /// L10N-MSG-1: a message box takes the translation's title and text, else English's, with
    /// `$STR_REPLACE$` filled in and an empty title read as `common-error`'s.
    #[gpui::test]
    fn message_boxes_take_the_translation(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let english = message(cx, "ContextMenuXmlEditWarning", "T", "M", 0, None);
            assert_eq!(english, ("T".to_owned(), "M".to_owned()), "no localization");
            cx.set_global(Localization {
                english: NativeLang::parse(shipped("english.xml").expect("english"))
                    .expect("english"),
                current: NativeLang::parse(shipped("french.xml").expect("french")).ok(),
            });
            let (title, _) = message(cx, "ContextMenuXmlEditWarning", "T", "M", 0, None);
            assert_eq!(title, "Édition du Menu Contextuel");
            let missing = message(cx, "NoSuchBox", "", "$STR_REPLACE$ x", 0, Some("a"));
            assert_eq!(missing, ("Erreur".to_owned(), "a x".to_owned()));
        });
    }
}
