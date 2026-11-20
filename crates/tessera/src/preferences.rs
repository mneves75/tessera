//! The user's preferences, `config.xml` (M7; chapter `docs/spec/02-formats/config.md`,
//! CFG-LOAD-1, CFG-DEV-3): read and written only through the settings door, from this one place,
//! so a dialog change and the exit write never interleave.

use std::path::Path;

use std::num::NonZeroU32;

use gpui::{App, BorrowAppContext as _};
use npp_core::api::Source;
use npp_core::doc::{Eol, UniMode};
use npp_core::formats::{
    MAX_FILE_BYTES,
    config::Config,
    langs::{LangType, Langs, TabSettings},
};
use safe_save::settings::{self as door, Root};

use crate::themes::{Notices, Themes};

/// The file's name in the settings folder (`Parameters.cpp:1497-1498`).
pub const CONFIG: &str = "config.xml";

/// `config.xml` as Tessera holds it.
pub struct Preferences {
    pub config: Config,
    /// Whether the file may be written. False while the file on disk is one Tessera could not
    /// read, until the user changes a preference: Notepad++ keeps its defaults and its exit write
    /// replaces the file (`Parameters.cpp:1508-1513`, `NppBigSwitch.cpp:3019-3026`); Tessera
    /// never destroys it silently (CFG-DEV-3).
    writable: bool,
}

impl gpui::Global for Preferences {}

impl Preferences {
    /// Reads `config.xml` through `root`, to at most `MAX_FILE_BYTES` (CFG-LOAD-1). A missing file
    /// gives the defaults (`NppGUI`'s members: v8.9.9 ships no `config.model.xml`). A file the
    /// door refuses or that does not parse gives the defaults and a notice naming it.
    pub fn load(root: &Root, notices: &mut Notices) -> Preferences {
        let rel = Path::new(CONFIG);
        let bytes = match root.read(rel, MAX_FILE_BYTES) {
            Ok(bytes) => bytes,
            Err(error) if error.is_not_found() => return Preferences::fresh(),
            Err(error) => {
                notices.refused(&error);
                return Preferences::unreadable();
            }
        };
        match Config::parse(&bytes) {
            Ok(config) => Preferences {
                config,
                writable: true,
            },
            Err(error) => {
                notices.push(format!(
                    "“{}” could not be read ({error}); the default preferences are used, and the file is kept until a preference changes.",
                    root.path().join(rel).display()
                ));
                Preferences::unreadable()
            }
        }
    }

    fn fresh() -> Preferences {
        Preferences {
            config: Config::default(),
            writable: true,
        }
    }

    fn unreadable() -> Preferences {
        Preferences {
            config: Config::default(),
            writable: false,
        }
    }

    /// A preference the user changed, as the reader would read `raw` from the file. From then on
    /// the file may be written. Returns whether the field exists.
    pub fn change(&mut self, entry: &str, attr: Option<&str>, raw: &str) -> bool {
        let known = self.config.set(entry, attr, raw);
        self.writable |= known;
        known
    }

    /// The Column Editor's fields, kept in `<ColumnEditor>` (EDIT-COLED-2). From then on the file
    /// may be written.
    pub fn set_column_editor(&mut self, params: npp_core::column_editor::Params) {
        self.config.column_editor = Some(params);
        self.writable = true;
    }

    /// Writes `config.xml` through `root`, as Notepad++'s exit write does (`saveConfig_xml`,
    /// `Parameters.cpp:1973`). Returns false, writing nothing, while the file on disk is one
    /// Tessera could not read and no preference has changed.
    pub fn save(&self, root: &Root) -> door::Result<bool> {
        if !self.writable {
            return Ok(false);
        }
        root.write(Path::new(CONFIG), &self.config.to_bytes())?;
        Ok(true)
    }
}

/// Reads the preferences from the settings folder the themes opened, its notices joining theirs
/// for the first window, and writes them back at quit (`NppBigSwitch.cpp:3019-3026`). With no
/// folder, the defaults are used and nothing is written.
pub fn init(cx: &mut App) {
    let preferences = cx.update_global::<Themes, _>(|themes, _| match &themes.root {
        Some(root) => Preferences::load(root, &mut themes.notices),
        None => Preferences::unreadable(),
    });
    cx.set_global(preferences);
    apply(cx);
    crate::recent::init(cx);
    cx.on_app_quit(|cx| {
        crate::recent::before_quit(cx);
        crate::find_window::before_quit(cx);
        save(cx);
        async {}
    })
    .detach();
}

/// Writes the preferences through the themes' settings door; a failure is logged.
pub fn save(cx: &App) {
    let Some(root) = &cx.global::<Themes>().root else {
        return;
    };
    if let Err(error) = cx.global::<Preferences>().save(root) {
        log::error!("{error}");
    }
}

/// Puts the honored fields into Zed's user settings (CFG-APPLY-1), over the languages of
/// `langs.xml` the highlighter loaded.
pub fn apply(cx: &mut App) {
    let langs = crate::highlight::langs(cx);
    let config = cx.global::<Preferences>().config.clone();
    cx.update_global::<settings::SettingsStore, _>(|store, cx| {
        crate::themes::update_user_settings(store, cx, |content| {
            zed_settings(&config, &langs, content)
        });
    });
    crate::recent::apply(cx);
    // The Language menu follows `langsExcluded` (LANG-MENU-5).
    crate::menus::refresh(cx);
}

/// `TabSetting replaceBySpace="yes"` applied, for the editing tests whose cases are written in
/// spaces; Notepad++'s default is a tab character (CFG-APPLY-1).
#[cfg(test)]
pub(crate) fn replace_tabs_by_spaces(cx: &mut App) {
    cx.global_mut::<Preferences>()
        .change("TabSetting", Some("replaceBySpace"), "yes");
    apply(cx);
}

fn field<'a>(config: &'a Config, entry: &str, attr: Option<&str>) -> &'a str {
    config.value(entry, attr).unwrap_or_default()
}

/// CFG-APPLY-1, the mapping in `docs/spec/02-formats/config.md`: each honored field to the Zed
/// setting with that knob. Every Zed language Tessera maps a Notepad++ language to gets the
/// values too, so Zed's own per-language defaults (Go's hard tabs) never stand in for Notepad++'s
/// global ones; a `langs.xml` `tabSettings` there wins, as `setTabSettings` does
/// (`ScintillaEditView.cpp:4436-4451`).
fn zed_settings(config: &Config, langs: &Langs, content: &mut settings::SettingsContent) {
    let size = field(config, "TabSetting", Some("size"))
        .parse::<u32>()
        .ok()
        .and_then(NonZeroU32::new)
        .unwrap_or(NonZeroU32::new(4).expect("4"));
    let replace = field(config, "TabSetting", Some("replaceBySpace")) == "yes";
    // `Notepad_plus.cpp:3837-3886`: 0 none, 1 basic, 2 advanced.
    let indent = match field(config, "MaintainIndent", None) {
        "0" => settings::AutoIndentMode::None,
        "2" => settings::AutoIndentMode::SyntaxAware,
        _ => settings::AutoIndentMode::PreserveIndent,
    };
    // `Notepad_plus.cpp:394-395`.
    let wrap = if field(config, "ScintillaPrimaryView", Some("Wrap")) == "yes" {
        settings::SoftWrap::EditorWidth
    } else {
        settings::SoftWrap::None
    };
    let fill = |language: &mut settings::LanguageSettingsContent, tab: Option<TabSettings>| {
        let (size, replace) = tab.map_or((size, replace), |tab| {
            (
                NonZeroU32::new(u32::from(tab.size)).unwrap_or(size),
                tab.replace_by_spaces,
            )
        });
        language.tab_size = Some(size);
        language.hard_tabs = Some(!replace);
        language.auto_indent = Some(indent);
        language.soft_wrap = Some(wrap);
    };
    let all = &mut content.project.all_languages;
    fill(&mut all.defaults, None);
    for &lang in LangType::ALL {
        let name = crate::highlight::zed_language(lang);
        if name == crate::highlight::zed_language(LangType::Text) {
            continue;
        }
        let tab = langs
            .languages
            .iter()
            .find(|language| language.lang == lang)
            .and_then(|language| language.tab);
        fill(all.languages.0.entry(name.to_owned()).or_default(), tab);
    }
    // `Notepad_plus.cpp:354-355`.
    content.editor.gutter.get_or_insert_default().line_numbers =
        Some(field(config, "ScintillaPrimaryView", Some("lineNumberMargin")) == "show");
    // `NppBigSwitch.cpp:1981-2000`: below 4 a line, 4 and 5 a block.
    content.editor.cursor_shape = Some(match field(config, "Caret", Some("width")) {
        "4" | "5" => settings::CursorShape::Block,
        _ => settings::CursorShape::Bar,
    });
    // `SCI_SETCARETPERIOD` 0 stops the blink (`NppBigSwitch.cpp:2130-2131`).
    content.editor.cursor_blink = Some(field(config, "Caret", Some("blinkRate")) != "0");
    tab_and_status_bars(config, content);
}

/// T3's tab bar and status bar fields (CFG-APPLY-1). `TabBar hide` hides each view's tab bar
/// (`TAB_HIDE`, `Notepad_plus_Window.cpp:165-172`); `closeButton` and `buttonsOninactiveTabs` say where the
/// close button shows (`TabBar.cpp:520-570`: off on inactive tabs, it shows on the hovered tab);
/// `StatusBar` shows or hides the status bar (`Parameters.cpp:6097-6100`).
fn tab_and_status_bars(config: &Config, content: &mut settings::SettingsContent) {
    let tab_bar = |attr| field(config, "TabBar", Some(attr)) == "yes";
    content.tab_bar.get_or_insert_default().show = Some(!tab_bar("hide"));
    content.tabs.get_or_insert_default().show_close_button = Some(if !tab_bar("closeButton") {
        settings::ShowCloseButton::Hidden
    } else if tab_bar("buttonsOninactiveTabs") {
        settings::ShowCloseButton::Always
    } else {
        settings::ShowCloseButton::Hover
    });
    content.status_bar.get_or_insert_default().show =
        Some(field(config, "StatusBar", None) != "hide");
}

/// Whether `config.xml`'s `StatusBar` shows the status bar; leaving Post-It gives it back only then.
pub fn status_bar_shown(cx: &App) -> bool {
    cx.try_global::<Preferences>()
        .is_none_or(|preferences| field(&preferences.config, "StatusBar", None) != "hide")
}

/// A new document's format (`Buffer.cpp:107-114`): `NewDocDefaultSettings`' EOL and encoding.
/// `None` for the EOL is Unix, the macOS default, as ENC-EOL-1 writes a document with no break.
pub fn new_document(cx: &App) -> (UniMode, Option<Eol>) {
    let Some(preferences) = cx.try_global::<Preferences>() else {
        return (UniMode::Utf8NoBom, None);
    };
    let config = &preferences.config;
    let eol = match field(config, "NewDocDefaultSettings", Some("format")) {
        "0" => Some(Eol::Windows),
        "1" => Some(Eol::Mac),
        _ => None,
    };
    // `UniMode` (`Parameters.h`): 0 ANSI, which the reader made 1, 1 UTF-8 with BOM, 2 and 3
    // UTF-16 BE and LE, 4 UTF-8, 5 ASCII (`uni7Bit`, UTF-8 after load), 6 and 7 UTF-16 without BOM.
    let mode = match field(config, "NewDocDefaultSettings", Some("encoding")) {
        "1" => UniMode::Utf8,
        "2" => UniMode::Utf16Be,
        "3" => UniMode::Utf16Le,
        "6" => UniMode::Utf16BeNoBom,
        "7" => UniMode::Utf16LeNoBom,
        _ => UniMode::Utf8NoBom,
    };
    (mode, eol)
}

/// EDIT-AC-1's settings from `auto-completion` (`AutoCompletion.cpp:474`, `:1047-1084`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AutoCompletion {
    /// What typing lists, by `autoCAction` (`:1074-1082`): 0 nothing, 1 the keywords (only
    /// those the word starts with `autoCBrief`), 2 the document's words, 3 both.
    pub typing: Option<Source>,
    /// `triggerFromNbChar`: the word's length that opens it.
    pub from_len: usize,
    pub ignore_numbers: bool,
    /// `insertSelectedItemUseENTER` and `_TAB`: the key inserts the list's selection
    /// (`NppNotification.cpp:630-646`).
    pub enter_inserts: bool,
    pub tab_inserts: bool,
    /// `funcParams`: typing `(` or a separator shows the call tip (`AutoCompletion.cpp:1056`).
    pub func_params: bool,
}

/// The views' word characters: `wordCharList useDefault` and `charsAdded`
/// (`ScintillaEditView::setWordChars`, `ScintillaEditView.cpp:1646-1654`), applied at once as
/// `NPPM_INTERNAL_SETWORDCHARS` applies them (`NppBigSwitch.cpp:2088-2095`).
pub fn word_chars(cx: &App) -> npp_core::char_class::WordChars {
    let Some(config) = cx.try_global::<Preferences>().map(|p| &p.config) else {
        return npp_core::char_class::WordChars::default();
    };
    npp_core::char_class::WordChars::from_config(
        field(config, "wordCharList", Some("useDefault")) != "no",
        field(config, "wordCharList", Some("charsAdded")),
    )
}

/// Ctrl+double-click's delimiters and whether they may span lines (`delimiterSelection`,
/// `Parameters.cpp:6907-6922`), `(` and `)` when absent.
pub fn delimiters(cx: &App) -> (u8, u8, bool) {
    let Some(config) = cx.try_global::<Preferences>().map(|p| &p.config) else {
        return (b'(', b')', false);
    };
    let byte = |attr, default: u8| {
        field(config, "delimiterSelection", Some(attr))
            .parse::<u8>()
            .unwrap_or(default)
    };
    (
        byte("leftmostDelimiter", b'('),
        byte("rightmostDelimiter", b')'),
        field(
            config,
            "delimiterSelection",
            Some("delimiterSelectionOnEntireDocument"),
        ) == "yes",
    )
}

pub fn auto_completion(cx: &App) -> AutoCompletion {
    let config = cx
        .try_global::<Preferences>()
        .map(|preferences| &preferences.config);
    let get = |attr, default| config.map_or(default, |c| field(c, "auto-completion", Some(attr)));
    AutoCompletion {
        typing: match get("autoCAction", "3") {
            "0" => None,
            "1" if get("autoCBrief", "no") == "yes" => Some(Source::ApiBrief),
            "1" => Some(Source::Api),
            "2" => Some(Source::Words),
            _ => Some(Source::ApiAndWords),
        },
        from_len: get("triggerFromNbChar", "1").parse().unwrap_or(1),
        ignore_numbers: get("autoCIgnoreNumbers", "yes") == "yes",
        enter_inserts: get("insertSelectedItemUseENTER", "yes") == "yes",
        tab_inserts: get("insertSelectedItemUseTAB", "yes") == "yes",
        func_params: get("funcParams", "yes") == "yes",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings_root() -> (tempfile::TempDir, Root) {
        let dir = tempfile::tempdir().expect("temp dir");
        let real = std::fs::canonicalize(dir.path()).expect("real path");
        let root = Root::open(&real).expect("opened");
        (dir, root)
    }

    const MINIMAL: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" ?>\n<NotepadPlus>\n    <GUIConfigs>\n        <GUIConfig name=\"TabSetting\" replaceBySpace=\"yes\" size=\"2\" />\n    </GUIConfigs>\n</NotepadPlus>\n";

    /// `TabBar hide`, `closeButton`, `buttonsOninactiveTabs` and `StatusBar` set Zed's tab bar,
    /// close button and status bar settings; Notepad++'s defaults show both bars and the close
    /// button on the active and hovered tab.
    #[test]
    fn tab_and_status_bar_fields_set_zeds_settings() {
        let read = |changes: &[(&str, Option<&str>, &str)]| {
            let mut config = Config::default();
            for (entry, attr, raw) in changes {
                assert!(config.set(entry, *attr, raw), "{entry} {attr:?}");
            }
            let mut content = settings::SettingsContent::default();
            tab_and_status_bars(&config, &mut content);
            (
                content.tab_bar.and_then(|bar| bar.show),
                content.tabs.and_then(|tabs| tabs.show_close_button),
                content.status_bar.and_then(|bar| bar.show),
            )
        };
        use settings::ShowCloseButton::{Always, Hidden, Hover};
        assert_eq!(read(&[]), (Some(true), Some(Hover), Some(true)));
        assert_eq!(
            read(&[
                ("TabBar", Some("hide"), "yes"),
                ("TabBar", Some("buttonsOninactiveTabs"), "yes"),
                ("StatusBar", None, "hide"),
            ]),
            (Some(false), Some(Always), Some(false))
        );
        assert_eq!(
            read(&[
                ("TabBar", Some("closeButton"), "no"),
                ("TabBar", Some("buttonsOninactiveTabs"), "yes"),
            ])
            .1,
            Some(Hidden)
        );
    }

    #[test]
    fn a_missing_file_gives_the_defaults_and_is_written() {
        let (_dir, root) = settings_root();
        let mut notices = Notices::default();
        let preferences = Preferences::load(&root, &mut notices);
        assert!(notices.0.is_empty());
        assert_eq!(
            preferences.config.value("TabSetting", Some("size")),
            Some("4")
        );
        assert!(preferences.save(&root).expect("saved"));
        let written = root.read(Path::new(CONFIG), MAX_FILE_BYTES).expect("read");
        assert_eq!(written, Config::default().to_bytes());
    }

    #[test]
    fn a_file_is_read_through_the_door() {
        let (_dir, root) = settings_root();
        root.write(Path::new(CONFIG), MINIMAL.as_bytes())
            .expect("seeded");
        let mut notices = Notices::default();
        let preferences = Preferences::load(&root, &mut notices);
        assert!(notices.0.is_empty());
        assert_eq!(
            preferences.config.value("TabSetting", Some("size")),
            Some("2")
        );
        assert_eq!(
            preferences
                .config
                .value("TabSetting", Some("replaceBySpace")),
            Some("yes")
        );
    }

    /// CFG-DEV-3: a malformed file gives the defaults and a notice naming it, and the exit write
    /// leaves it until a preference changes.
    #[test]
    fn a_broken_file_is_noticed_and_kept_until_a_change() {
        let (_dir, root) = settings_root();
        let broken = b"<NotepadPlus><GUIConfigs><GUIConfig name=\"TabSetting\" size=\"2\"";
        root.write(Path::new(CONFIG), broken).expect("seeded");
        let mut notices = Notices::default();
        let mut preferences = Preferences::load(&root, &mut notices);
        assert_eq!(notices.0.len(), 1, "{:?}", notices.0);
        assert!(notices.0[0].contains(CONFIG), "{}", notices.0[0]);
        assert_eq!(
            preferences.config.value("TabSetting", Some("size")),
            Some("4")
        );
        assert!(!preferences.save(&root).expect("save"));
        assert_eq!(
            root.read(Path::new(CONFIG), MAX_FILE_BYTES).expect("read"),
            broken
        );

        assert!(!preferences.change("NoSuchEntry", Some("x"), "1"));
        assert!(!preferences.save(&root).expect("save"));

        assert!(preferences.change("TabSetting", Some("size"), "8"));
        assert!(preferences.save(&root).expect("save"));
        let written = root.read(Path::new(CONFIG), MAX_FILE_BYTES).expect("read");
        let reread = Config::parse(&written).expect("parses");
        assert_eq!(reread.value("TabSetting", Some("size")), Some("8"));
    }

    /// A `config.xml` that is a link is refused by the door, noticed, and never written over.
    #[test]
    fn a_linked_file_is_refused_and_kept() {
        let (dir, root) = settings_root();
        let outside = dir.path().join("outside.xml");
        std::fs::write(&outside, MINIMAL).expect("outside");
        std::os::unix::fs::symlink(&outside, root.path().join(CONFIG)).expect("link");
        let mut notices = Notices::default();
        let preferences = Preferences::load(&root, &mut notices);
        assert_eq!(notices.0.len(), 1, "{:?}", notices.0);
        assert_eq!(
            preferences.config.value("TabSetting", Some("size")),
            Some("4")
        );
        assert!(!preferences.save(&root).expect("save"));
        assert!(
            std::fs::symlink_metadata(root.path().join(CONFIG))
                .expect("still there")
                .file_type()
                .is_symlink()
        );
        assert_eq!(std::fs::read_to_string(&outside).expect("outside"), MINIMAL);
    }

    /// A file over the bound is refused before it is parsed.
    #[test]
    fn reads_are_bounded() {
        let (_dir, root) = settings_root();
        let mut big = MINIMAL.as_bytes().to_vec();
        big.resize(MAX_FILE_BYTES + 1, b' ');
        root.write(Path::new(CONFIG), &big).expect("seeded");
        let mut notices = Notices::default();
        let preferences = Preferences::load(&root, &mut notices);
        assert_eq!(notices.0.len(), 1, "{:?}", notices.0);
        assert!(!preferences.save(&root).expect("save"));
    }

    fn mapped(config: &Config, langs: &Langs) -> settings::SettingsContent {
        let mut content = settings::SettingsContent::default();
        zed_settings(config, langs, &mut content);
        content
    }

    fn shipped_langs() -> Langs {
        crate::highlight::Defaults::shipped().langs
    }

    /// CFG-APPLY-1: Notepad++'s defaults reach Zed: tabs of 4, inserted as tabs, basic indent,
    /// no wrap, line numbers, a blinking bar; and every mapped language gets them, so Zed's own
    /// language defaults never stand in.
    #[test]
    fn defaults_map_to_zed() {
        let content = mapped(&Config::default(), &shipped_langs());
        let all = &content.project.all_languages;
        let four = NonZeroU32::new(4);
        // Go and Rust carry no `tabSettings` in the shipped langs.xml; Zed's own Go default is
        // hard tabs.
        for language in [
            &all.defaults,
            &all.languages.0["Go"],
            &all.languages.0["Rust"],
        ] {
            assert_eq!(language.tab_size, four);
            assert_eq!(language.hard_tabs, Some(true));
            assert_eq!(
                language.auto_indent,
                Some(settings::AutoIndentMode::PreserveIndent)
            );
            assert_eq!(language.soft_wrap, Some(settings::SoftWrap::None));
        }
        assert!(!all.languages.0.contains_key("Plain Text"));
        let gutter = content.editor.gutter.as_ref().expect("gutter");
        assert_eq!(gutter.line_numbers, Some(true));
        assert_eq!(
            content.editor.cursor_shape,
            Some(settings::CursorShape::Bar)
        );
        assert_eq!(content.editor.cursor_blink, Some(true));
    }

    /// Each honored field changes its Zed setting.
    #[test]
    fn each_field_maps_to_its_zed_setting() {
        let mut config = Config::default();
        for (entry, attr, raw) in [
            ("TabSetting", Some("size"), "3"),
            ("TabSetting", Some("replaceBySpace"), "yes"),
            ("MaintainIndent", None, "2"),
            ("ScintillaPrimaryView", Some("Wrap"), "yes"),
            ("ScintillaPrimaryView", Some("lineNumberMargin"), "hide"),
            ("Caret", Some("width"), "4"),
            ("Caret", Some("blinkRate"), "0"),
        ] {
            assert!(config.set(entry, attr, raw), "{entry} {attr:?}");
        }
        let content = mapped(&config, &shipped_langs());
        let defaults = &content.project.all_languages.defaults;
        assert_eq!(defaults.tab_size, NonZeroU32::new(3));
        assert_eq!(defaults.hard_tabs, Some(false));
        assert_eq!(
            defaults.auto_indent,
            Some(settings::AutoIndentMode::SyntaxAware)
        );
        assert_eq!(defaults.soft_wrap, Some(settings::SoftWrap::EditorWidth));
        let gutter = content.editor.gutter.as_ref().expect("gutter");
        assert_eq!(gutter.line_numbers, Some(false));
        assert_eq!(
            content.editor.cursor_shape,
            Some(settings::CursorShape::Block)
        );
        assert_eq!(content.editor.cursor_blink, Some(false));

        assert!(config.set("MaintainIndent", None, "0"));
        let content = mapped(&config, &shipped_langs());
        assert_eq!(
            content.project.all_languages.defaults.auto_indent,
            Some(settings::AutoIndentMode::None)
        );
    }

    /// A language's `tabSettings` in langs.xml wins over the global tab settings for that
    /// language only (`ScintillaEditView.cpp:4436-4451`).
    #[test]
    fn a_language_tab_override_wins_for_that_language() {
        let mut langs = shipped_langs();
        let python = langs
            .languages
            .iter_mut()
            .find(|language| language.lang == LangType::Python)
            .expect("python");
        python.tab = TabSettings::from_info(0x80 | 2);
        let content = mapped(&Config::default(), &langs);
        let languages = &content.project.all_languages.languages.0;
        assert_eq!(languages["Python"].tab_size, NonZeroU32::new(2));
        assert_eq!(languages["Python"].hard_tabs, Some(false));
        assert_eq!(languages["Rust"].tab_size, NonZeroU32::new(4));
        assert_eq!(languages["Rust"].hard_tabs, Some(true));
    }

    /// The module reaches `config.xml` only through the door: no direct file calls.
    #[test]
    fn config_is_reached_only_through_the_door() {
        let source = include_str!("preferences.rs");
        let code = source.split("#[cfg(test)]").next().expect("code");
        for call in ["std::fs", "File::", "OpenOptions", "::fs::Fs"] {
            assert!(!code.contains(call), "preferences.rs calls {call}");
        }
    }
}
