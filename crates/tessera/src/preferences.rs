//! The user's preferences, `config.xml` (M7; chapter `docs/spec/02-formats/config.md`,
//! CFG-LOAD-1, CFG-DEV-3): read and written only through the settings door, from this one place,
//! so a dialog change and the exit write never interleave.

use std::collections::HashMap;
use std::num::NonZeroU32;
use std::path::Path;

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
    /// Committed values for global overrides currently being previewed by the Style Configurator.
    style_override_before: HashMap<&'static str, String>,
    /// Whether the file may be written. False while the file on disk is one Tessera could not
    /// read, until the user changes a preference: Notepad++ keeps its defaults and its exit write
    /// replaces the file (`Parameters.cpp:1508-1513`, `NppBigSwitch.cpp:3019-3026`); Tessera
    /// never destroys it silently (CFG-DEV-3).
    writable: bool,
}

impl gpui::Global for Preferences {}

impl Preferences {
    /// Reads `config.xml` through `root`, to at most `MAX_FILE_BYTES` (CFG-LOAD-1). A missing file
    /// gives the defaults (`NppGUI`'s members: v8.9.9 ships no `config.model.xml`), with system
    /// appearance (STYLE-APPEAR-2). A refused or unreadable file uses the same defaults and a notice.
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
                style_override_before: HashMap::new(),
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
        let mut config = Config::default();
        config.set("DarkMode", Some("enableWindowsMode"), "yes");
        Preferences {
            config,
            style_override_before: HashMap::new(),
            writable: true,
        }
    }

    fn unreadable() -> Preferences {
        Preferences {
            writable: false,
            ..Preferences::fresh()
        }
    }

    /// A preference the user changed, as the reader would read `raw` from the file. From then on
    /// the file may be written. Returns whether the field exists.
    pub fn change(&mut self, entry: &str, attr: Option<&str>, raw: &str) -> bool {
        let known = self.config.set(entry, attr, raw);
        self.writable |= known;
        known
    }

    /// A value Tessera keeps for itself. It is no change by the user, so a file Tessera could not
    /// read stays as it is (CFG-DEV-3).
    pub(crate) fn record(&mut self, entry: &str, attr: Option<&str>, raw: &str) {
        self.config.set(entry, attr, raw);
    }

    /// The style engine reads the live overrides. Ordinary preference saves retain the values
    /// from before this preview until the Style Configurator's Save & Close commits them.
    pub(crate) fn preview_style_override(&mut self, attr: &'static str, raw: &str) -> bool {
        let before = self
            .config
            .value("globalOverride", Some(attr))
            .unwrap_or("no");
        if before == raw {
            return false;
        }
        let before = before.to_owned();
        if !self.config.set("globalOverride", Some(attr), raw) {
            return false;
        }
        let original = self.style_override_before.entry(attr).or_insert(before);
        if original == raw {
            self.style_override_before.remove(attr);
        }
        true
    }

    pub(crate) fn style_override_pending(&self) -> bool {
        !self.style_override_before.is_empty()
    }

    pub(crate) fn cancel_style_preview(&mut self) -> bool {
        if !self.style_override_pending() {
            return false;
        }
        restore_overrides(&mut self.config, &self.style_override_before);
        self.style_override_before.clear();
        true
    }

    /// Writes the selected theme and the live overrides together. Both stay pending if the
    /// settings door refuses the write.
    pub(crate) fn commit_style_preview(
        &mut self,
        root: &Root,
        theme: Option<(&str, &str)>,
    ) -> door::Result<()> {
        let mut config = self.config.clone();
        if let Some((attr, name)) = theme {
            config.set("DarkMode", Some(attr), name);
        }
        root.write_private(Path::new(CONFIG), &config.to_bytes())?;
        self.config = config;
        self.writable = true;
        self.style_override_before.clear();
        Ok(())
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
        let bytes = if self.style_override_pending() {
            let mut config = self.config.clone();
            restore_overrides(&mut config, &self.style_override_before);
            config.to_bytes()
        } else {
            self.config.to_bytes()
        };
        root.write_private(Path::new(CONFIG), &bytes)?;
        Ok(true)
    }
}

fn restore_overrides(config: &mut Config, before: &HashMap<&'static str, String>) {
    for (&attr, raw) in before {
        config.set("globalOverride", Some(attr), raw);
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
    apply_zoom(cx);
    crate::recent::init(cx);
    cx.on_app_quit(|cx| {
        crate::find_window::before_quit(cx);
        crate::app_position::before_quit(cx);
        record_zoom(cx);
        save(cx);
        async {}
    })
    .detach();
}

/// Writes the preferences through the themes' settings door; returns whether the write succeeded.
pub fn try_save(cx: &App) -> bool {
    let Some(root) = &cx.global::<Themes>().root else {
        return false;
    };
    match cx.global::<Preferences>().save(root) {
        Ok(written) => written,
        Err(error) => {
            log::error!("{error}");
            false
        }
    }
}

/// Writes the preferences through the themes' settings door; a failure is logged.
pub fn save(cx: &App) {
    let _ = try_save(cx);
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
    current_line_frame(&config, cx);
    multiple_selection(&config, cx);
    crate::panels::folder_workspace::apply_links(&config, cx);
    crate::themes::choose(&config, cx);
    crate::highlight::set_lexer_params(npp_core::lexer_setup::Params::from_config(&config), cx);
    // `paddingLeft`, `paddingRight` (`Parameters.cpp:7340-7341`, `Notepad_plus.cpp:444-448`).
    let pixels = |attr| {
        gpui::px(
            field(&config, "ScintillaPrimaryView", Some(attr))
                .parse::<f32>()
                .unwrap_or(0.),
        )
    };
    cx.set_global(editor::TextPadding {
        left: pixels("paddingLeft"),
        right: pixels("paddingRight"),
    });
    cx.refresh_windows();
    crate::edge::refresh_all(cx);
    crate::matching::refresh_all(cx);
    crate::commands::apply_view_state(cx);
}

/// `TabSetting replaceBySpace="yes"` applied, for the editing tests whose cases are written in
/// spaces; Notepad++'s default is a tab character (CFG-APPLY-1).
#[cfg(test)]
pub(crate) fn replace_tabs_by_spaces(cx: &mut App) {
    cx.global_mut::<Preferences>()
        .change("TabSetting", Some("replaceBySpace"), "yes");
    apply(cx);
}

/// A View menu state kept in `ScintillaPrimaryView` (`feedScintillaParam`, `Parameters.cpp:7151`).
pub(crate) fn view_field(attr: &str, cx: &App) -> String {
    cx.try_global::<Preferences>()
        .map(|preferences| {
            field(&preferences.config, "ScintillaPrimaryView", Some(attr)).to_owned()
        })
        .unwrap_or_default()
}

/// Keeps a View menu state for the exit write (`writeScintillaParams`, `Parameters.cpp:7484-7622`)
/// and applies it.
pub(crate) fn set_view_field(attr: &str, raw: &str, cx: &mut App) {
    if !cx.has_global::<Preferences>() {
        return;
    }
    cx.global_mut::<Preferences>()
        .change("ScintillaPrimaryView", Some(attr), raw);
    apply(cx);
}

/// Points of `SCI_SETZOOM` to Zed's pixels: Notepad++'s font sizes are points, Zed's 4/3 as many
/// pixels (STYLE-FONT-1's 10 pt is 13 px).
const PIXELS_PER_POINT: f32 = 4. / 3.;

/// `SCI_SETZOOM(svp._zoom)` at launch (`Notepad_plus.cpp:411-413`): the buffer font grows by
/// `zoom` points; `zoom2` is the same size, since Zed has one (VIEW-SYNC-1).
pub(crate) fn apply_zoom(cx: &mut App) {
    let zoom = cx
        .try_global::<Preferences>()
        .and_then(|p| {
            field(&p.config, "ScintillaPrimaryView", Some("zoom"))
                .parse::<i64>()
                .ok()
        })
        .unwrap_or(0)
        .clamp(-10, 60);
    let steps = (zoom as f32 * PIXELS_PER_POINT).round() as i64;
    set_zoom_steps(steps, cx);
}

/// Zed's public buffer zoom actions move by one pixel.
pub(crate) fn set_zoom_steps(steps: i64, cx: &mut App) {
    theme_settings::reset_buffer_font_size(cx);
    for _ in 0..steps.abs() {
        if steps > 0 {
            theme_settings::increase_buffer_font_size(cx);
        } else {
            theme_settings::decrease_buffer_font_size(cx);
        }
    }
}

/// `svp._zoom = SCI_GETZOOM` at exit (`Notepad_plus.cpp:5934-5935`): the buffer font's change
/// from its styles' size, in whole points, kept in `zoom` and `zoom2`.
pub(crate) fn record_zoom(cx: &mut App) {
    if !cx.has_global::<Preferences>() {
        return;
    }
    let settings = <theme_settings::ThemeSettings as settings::Settings>::get_global(cx);
    let delta = f32::from(settings.buffer_font_size(cx) - settings.buffer_font_size_settings());
    let zoom = (delta / PIXELS_PER_POINT).round() as i64;
    let raw = zoom.to_string();
    let preferences = cx.global_mut::<Preferences>();
    if preferences
        .config
        .value("ScintillaPrimaryView", Some("zoom"))
        != Some(raw.as_str())
    {
        preferences.change("ScintillaPrimaryView", Some("zoom"), &raw);
        preferences.change("ScintillaPrimaryView", Some("zoom2"), &raw);
    }
}

fn field<'a>(config: &'a Config, entry: &str, attr: Option<&str>) -> &'a str {
    config.value(entry, attr).unwrap_or_default()
}

/// Tessera hardening (08-preferences): no tab width above 256 reaches the editor. Notepad++ only
/// maps a width of 0 or -1 to 4 (`Parameters.cpp:6428-6430`) and draws any other width below 1 at
/// 4 (`ScintillaEditView.cpp:4447`); a langs.xml width is 1…127 by construction
/// (`TabSettings::from_info`).
const MAX_TAB_WIDTH: u32 = 256;

pub(crate) fn tab_settings(config: &Config, tab: Option<TabSettings>) -> npp_core::indent::Tabs {
    let clamp = |width: u32| NonZeroU32::new(width.min(MAX_TAB_WIDTH));
    if let Some(tab) = tab
        && let Some(width) = clamp(u32::from(tab.size))
    {
        return npp_core::indent::Tabs {
            width,
            hard: !tab.replace_by_spaces,
        };
    }
    // Parsed wide so a width past `u32::MAX` clamps instead of falling back to 4.
    let width = field(config, "TabSetting", Some("size"))
        .parse::<i64>()
        .ok()
        .and_then(|width| u32::try_from(width.clamp(0, MAX_TAB_WIDTH.into())).ok())
        .and_then(clamp)
        .unwrap_or(NonZeroU32::new(4).expect("4"));
    let hard = field(config, "TabSetting", Some("replaceBySpace")) != "yes";
    npp_core::indent::Tabs { width, hard }
}

/// CFG-APPLY-1, the mapping in `docs/spec/02-formats/config.md`: each honored field to the Zed
/// setting with that knob. Every Zed language Tessera maps a Notepad++ language to gets the
/// values too, so Zed's own per-language defaults (Go's hard tabs) never stand in for Notepad++'s
/// global ones; a `langs.xml` `tabSettings` there wins, as `setTabSettings` does
/// (`ScintillaEditView.cpp:4436-4451`).
fn zed_settings(config: &Config, langs: &Langs, content: &mut settings::SettingsContent) {
    // `Notepad_plus.cpp:3837-3886`: 0 none, 1 basic, 2 advanced.
    let indent = match field(config, "MaintainIndent", None) {
        "0" | "2" => settings::AutoIndentMode::None,
        _ => settings::AutoIndentMode::PreserveIndent,
    };
    // `Notepad_plus.cpp:394-395`.
    let wrap = if field(config, "ScintillaPrimaryView", Some("Wrap")) == "yes" {
        settings::SoftWrap::EditorWidth
    } else {
        settings::SoftWrap::None
    };
    // `lineWrapMethod` (`Parameters.cpp:7236-7247`, `setWrapMode`, `ScintillaEditView.h:411-415`):
    // `default` is `SC_WRAPINDENT_FIXED`, rows from the left edge; `indent` is
    // `SC_WRAPINDENT_INDENT`, the line's indent and one level more; anything else `aligned`,
    // `SC_WRAPINDENT_SAME`, the line's indent (EDIT-WRAP-1).
    let wrap_indent = match field(config, "ScintillaPrimaryView", Some("lineWrapMethod")) {
        "default" => settings::SoftWrapIndent::None,
        "indent" => settings::SoftWrapIndent::ExtraOne,
        _ => settings::SoftWrapIndent::Same,
    };
    // `whiteSpaceShow` and `indentGuideLine` (`Parameters.cpp:7310`, `:7214`): off hides
    // whitespace entirely, as `showWSAndTab(false)` sets `SCWS_INVISIBLE` (ScintillaEditView.h:420).
    let view = |attr| field(config, "ScintillaPrimaryView", Some(attr)) == "show";
    let whitespace = if view("whiteSpaceShow") {
        settings::ShowWhitespaceSetting::All
    } else {
        settings::ShowWhitespaceSetting::None
    };
    let guides = view("indentGuideLine");
    // `edgeMultiColumnPos` (`Parameters.cpp:7299-7303`, `NppBigSwitch.cpp:3911-3938`): no column
    // is `EDGE_NONE`, one column with `isEdgeBgMode` is `EDGE_BACKGROUND` (painted by
    // `highlight`'s edge layer), any other a line at each column, Zed's wrap guides.
    let columns = edge_columns(config);
    let lines = !columns.is_empty() && !edge_background(config);
    // Notepad++ reads no modeline. Zed reads `modeline_lines` from the user settings only
    // (`lsp_store.rs:5623-5626`), so it is set here rather than in `TESSERA_SETTINGS`.
    content.modeline_lines = Some(0);
    let fill = |language: &mut settings::LanguageSettingsContent, tab: Option<TabSettings>| {
        let tabs = tab_settings(config, tab);
        language.tab_size = Some(tabs.width);
        language.hard_tabs = Some(tabs.hard);
        language.auto_indent = Some(indent);
        language.soft_wrap = Some(wrap);
        language.soft_wrap_indent = Some(wrap_indent);
        language.show_whitespaces = Some(whitespace);
        language.indent_guides.get_or_insert_default().enabled = Some(guides);
        language.wrap_guides = Some(columns.clone());
        language.show_wrap_guides = Some(lines);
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
    // `updateLineNumberWidth` (`ScintillaEditView.cpp:3581-3611`): at least 3 digits when
    // dynamic, else 4. Zed counts the document's lines either way.
    let gutter = content.editor.gutter.get_or_insert_default();
    gutter.min_line_number_digits = Some(
        if field(
            config,
            "ScintillaPrimaryView",
            Some("lineNumberDynamicWidth"),
        ) == "yes"
        {
            3
        } else {
            4
        },
    );
    // `bookMarkMargin` (`Parameters.cpp:7158`): the symbol margin, where bookmarks are drawn.
    gutter.bookmarks = Some(view("bookMarkMargin"));
    // `folderMarkStyle` none hides the fold margin (`Parameters.cpp:7217-7240`); every other
    // style draws as Zed's chevrons.
    gutter.folds = Some(field(config, "ScintillaPrimaryView", Some("folderMarkStyle")) != "none");
    // `currentLineIndicator` (`Parameters.cpp:7263-7271`, `NppBigSwitch.cpp:4142-4160`): 0 none,
    // 1 the line's background, 2 a frame (`CurrentLineFrame`, set by `apply`).
    content.editor.current_line_highlight = Some(
        if field(config, "ScintillaPrimaryView", Some("currentLineIndicator")) == "0" {
            settings::CurrentLineHighlight::None
        } else {
            settings::CurrentLineHighlight::Line
        },
    );
    // `scrollBeyondLastLine` (`Parameters.cpp:7276`): `SCI_SETENDATLASTLINE(false)` scrolls a
    // page past the end.
    content.editor.scroll_beyond_last_line = Some(
        if field(config, "ScintillaPrimaryView", Some("scrollBeyondLastLine")) == "yes" {
            settings::ScrollBeyondLastLine::OnePage
        } else {
            settings::ScrollBeyondLastLine::Off
        },
    );
    // `distractionFreeDivPart` (`Parameters.cpp:7343`, `Parameters.h:954-961`): Distraction
    // Free pads each side by the view's width over it, Zed's centered layout.
    let part = field(
        config,
        "ScintillaPrimaryView",
        Some("distractionFreeDivPart"),
    )
    .parse::<f32>()
    .ok()
    .filter(|part| *part > 2.)
    .unwrap_or(4.);
    let padding = Some(settings::CenteredPaddingSettings(1. / part));
    content.workspace.centered_layout = Some(settings::CenteredLayoutSettings {
        left_padding: padding,
        right_padding: padding,
    });
    // `NppBigSwitch.cpp:1981-2000`: below 4 a line, 4 and 5 a block.
    content.editor.cursor_shape = Some(match field(config, "Caret", Some("width")) {
        "4" | "5" => settings::CursorShape::Block,
        _ => settings::CursorShape::Bar,
    });
    // `disableSelectedTextDragDrop` (`Parameters.cpp:7346`, `NppBigSwitch.cpp:2765-2766`):
    // `SCI_SETDRAGDROPENABLED(false)` (EDIT-SEL-1).
    content
        .editor
        .drag_and_drop_selection
        .get_or_insert_default()
        .enabled = Some(
        field(
            config,
            "ScintillaPrimaryView",
            Some("disableSelectedTextDragDrop"),
        ) != "yes",
    );
    // Tessera paints Notepad++'s smart highlighting itself (EDIT-SMART-1).
    content.editor.selection_highlight = Some(false);
    // `SCI_SETCARETPERIOD` 0 stops the blink (`NppBigSwitch.cpp:2130-2131`).
    content.editor.cursor_blink = Some(field(config, "Caret", Some("blinkRate")) != "0");
    tab_and_status_bars(config, content);
    dark_chrome(config, content);
}

/// `DarkMode colorTone` and `customColor*` (`npp_core::dark_mode`) on Tessera's dark Zed theme,
/// which only dark mode shows, as Notepad++ paints them only in dark mode. Only the colours of
/// chrome Tessera has: the tab bar's background is `pureBackground` (`TabBar.cpp:1258`), as the
/// panels' is (`DockingCont.cpp:289`, `:743`); the active tab `softerBackground` and an inactive
/// one `background` (`TabBar.cpp:1452-1453`), the status bar `background` (`StatusBar.cpp:70`);
/// text `text` and inactive tab text `darkerText` (`TabBar.cpp:1462-1463`, `StatusBar.cpp:125`);
/// tab and status bar edges `edge` (`TabBar.cpp:1605`, `StatusBar.cpp:98`). The dialogs' and
/// lists' controls, as Notepad++'s dark mode paints them: a disabled label `disabledText`
/// (`NppDarkMode.cpp:1180`, `:1481`, `:2099`), a hovered item or control `hotBackground`
/// (`:2075`, `:3326`, `:3388`), a hot or focused frame `hotEdge` and a disabled one
/// `disabledEdge` (`:1932-1934`, `:2127`).
fn dark_chrome(config: &Config, content: &mut settings::SettingsContent) {
    let colors = npp_core::dark_mode::colors(config);
    let hex = |[r, g, b]: [u8; 3]| format!("#{r:02x}{g:02x}{b:02x}ff");
    let style = serde_json::json!({
        "tab_bar.background": hex(colors.pure_background),
        "panel.background": hex(colors.pure_background),
        "tab.active_background": hex(colors.softer_background),
        "tab.inactive_background": hex(colors.background),
        "status_bar.background": hex(colors.background),
        "text": hex(colors.text),
        "text.muted": hex(colors.darker_text),
        "text.disabled": hex(colors.disabled_text),
        "border": hex(colors.edge),
        "border.focused": hex(colors.hot_edge),
        "border.disabled": hex(colors.disabled_edge),
        "element.hover": hex(colors.hot_background),
        "ghost_element.hover": hex(colors.hot_background),
    });
    match serde_json::from_value::<settings::ThemeStyleContent>(style) {
        Ok(style) => {
            content
                .theme
                .theme_overrides
                .insert(crate::themes::DARK.to_owned(), style);
        }
        Err(error) => log::error!("dark-mode colours: {error}"),
    }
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
    // `MRU`: closing the active tab activates the view's most recently used other tab, else
    // its neighbour (`Notepad_plus.cpp:4995-5020`; VIEW-SWITCH-1).
    content.tabs.get_or_insert_default().activate_on_close =
        Some(if field(config, "MRU", None) == "no" {
            settings::ActivateOnClose::Neighbour
        } else {
            settings::ActivateOnClose::History
        });
}

/// Whether `config.xml`'s `StatusBar` shows the status bar; leaving Post-It gives it back only then.
pub fn status_bar_shown(cx: &App) -> bool {
    cx.try_global::<Preferences>()
        .is_none_or(|preferences| field(&preferences.config, "StatusBar", None) != "hide")
}

/// `edgeMultiColumnPos`'s columns, in order (`str2numberVector`, `Common.cpp:851-880`).
pub(crate) fn edge_columns(config: &Config) -> Vec<usize> {
    field(config, "ScintillaPrimaryView", Some("edgeMultiColumnPos"))
        .split(' ')
        .filter_map(|n| n.parse().ok())
        .collect()
}

/// `EDGE_BACKGROUND`: one column and `isEdgeBgMode` (`NppBigSwitch.cpp:3919-3926`).
pub(crate) fn edge_background(config: &Config) -> bool {
    edge_columns(config).len() == 1
        && field(config, "ScintillaPrimaryView", Some("isEdgeBgMode")) == "yes"
}

/// `multiSelection` (`Parameters.cpp:7347`, `NppBigSwitch.cpp:2122-2123`): off, a click never
/// adds a caret (EDIT-SEL-2).
fn multiple_selection(config: &Config, cx: &mut App) {
    if field(config, "ScintillaPrimaryView", Some("multiSelection")) == "no" {
        cx.set_global(editor::NoMultipleSelection);
    } else if cx.has_global::<editor::NoMultipleSelection>() {
        cx.remove_global::<editor::NoMultipleSelection>();
    }
}

/// `rightClickKeepsSelection` (`Parameters.cpp:7279`, `ScintillaEditView.cpp:839-856`): a right
/// click in the text keeps the selection and caret where they are (EDIT-SEL-3).
pub(crate) fn right_click_keeps_selection(cx: &App) -> bool {
    view_field("rightClickKeepsSelection", cx) == "yes"
}

/// `currentLineIndicator` 2's frame, `currentLineFrameWidth` pixels wide (1 to 6,
/// `NppBigSwitch.cpp:4147`).
fn current_line_frame(config: &Config, cx: &mut App) {
    if field(config, "ScintillaPrimaryView", Some("currentLineIndicator")) == "2" {
        let width = field(
            config,
            "ScintillaPrimaryView",
            Some("currentLineFrameWidth"),
        )
        .parse::<f32>()
        .unwrap_or(1.);
        cx.set_global(editor::CurrentLineFrame(gpui::px(width)));
    } else if cx.has_global::<editor::CurrentLineFrame>() {
        cx.remove_global::<editor::CurrentLineFrame>();
    }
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

    /// `Notepad_plus.cpp:4995-5020`: `MRU` on, closing the active tab goes to the most recently
    /// used one; off, to the tab now at its index.
    #[test]
    fn mru_chooses_the_tab_a_close_activates() {
        let read = |raw: Option<&str>| {
            let mut config = Config::default();
            if let Some(raw) = raw {
                config.set("MRU", None, raw);
            }
            let mut content = settings::SettingsContent::default();
            tab_and_status_bars(&config, &mut content);
            content.tabs.and_then(|tabs| tabs.activate_on_close)
        };
        use settings::ActivateOnClose::{History, Neighbour};
        assert_eq!(read(None), Some(History));
        assert_eq!(read(Some("no")), Some(Neighbour));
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
        let mut expected = Config::default();
        expected.set("DarkMode", Some("enableWindowsMode"), "yes");
        assert_eq!(written, expected.to_bytes());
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
            assert_eq!(
                language.show_whitespaces,
                Some(settings::ShowWhitespaceSetting::None)
            );
            let guides = language.indent_guides.as_ref().expect("guides");
            assert_eq!(guides.enabled, Some(true));
        }
        assert!(!all.languages.0.contains_key("Plain Text"));
        let gutter = content.editor.gutter.as_ref().expect("gutter");
        assert_eq!(gutter.line_numbers, Some(true));
        assert_eq!(
            content.editor.cursor_shape,
            Some(settings::CursorShape::Bar)
        );
        assert_eq!(content.editor.cursor_blink, Some(true));
        assert_eq!(gutter.min_line_number_digits, Some(3));
        assert_eq!(gutter.bookmarks, Some(true));
        assert_eq!(gutter.folds, Some(true));
        assert_eq!(
            content.editor.current_line_highlight,
            Some(settings::CurrentLineHighlight::Line)
        );
        assert_eq!(
            content.editor.scroll_beyond_last_line,
            Some(settings::ScrollBeyondLastLine::OnePage)
        );
        let centered = content.workspace.centered_layout.expect("centered layout");
        assert_eq!(
            centered.left_padding,
            Some(settings::CenteredPaddingSettings(0.25))
        );
        assert_eq!(all.defaults.wrap_guides, Some(Vec::new()));
        assert_eq!(all.defaults.show_wrap_guides, Some(false));
    }

    /// The margins, current line, edge, scrolling and Distraction Free fields map to their Zed
    /// settings (`feedScintillaParam`, `Parameters.cpp:7151-7355`).
    #[test]
    fn view_fields_map_to_zed() {
        let mut config = Config::default();
        for (attr, raw) in [
            ("lineNumberDynamicWidth", "no"),
            ("bookMarkMargin", "hide"),
            ("folderMarkStyle", "none"),
            ("currentLineIndicator", "0"),
            ("scrollBeyondLastLine", "no"),
            ("distractionFreeDivPart", "5"),
            ("edgeMultiColumnPos", "80 120"),
        ] {
            assert!(
                config.set("ScintillaPrimaryView", Some(attr), raw),
                "{attr}"
            );
        }
        let content = mapped(&config, &shipped_langs());
        let gutter = content.editor.gutter.as_ref().expect("gutter");
        assert_eq!(gutter.min_line_number_digits, Some(4));
        assert_eq!(gutter.bookmarks, Some(false));
        assert_eq!(gutter.folds, Some(false));
        assert_eq!(
            content.editor.current_line_highlight,
            Some(settings::CurrentLineHighlight::None)
        );
        assert_eq!(
            content.editor.scroll_beyond_last_line,
            Some(settings::ScrollBeyondLastLine::Off)
        );
        let centered = content.workspace.centered_layout.expect("centered layout");
        assert_eq!(
            centered.right_padding,
            Some(settings::CenteredPaddingSettings(0.2))
        );
        let defaults = &content.project.all_languages.defaults;
        assert_eq!(defaults.wrap_guides, Some(vec![80, 120]));
        assert_eq!(defaults.show_wrap_guides, Some(true));
        // One column in background mode is no line (`EDGE_BACKGROUND`).
        assert!(config.set("ScintillaPrimaryView", Some("edgeMultiColumnPos"), "80"));
        assert!(config.set("ScintillaPrimaryView", Some("isEdgeBgMode"), "yes"));
        let content = mapped(&config, &shipped_langs());
        assert_eq!(
            content.project.all_languages.defaults.show_wrap_guides,
            Some(false)
        );
        assert!(edge_background(&config));
    }

    /// `currentLineIndicator` 2 draws a frame `currentLineFrameWidth` wide; 1 fills the line.
    #[gpui::test]
    fn current_line_frame_follows_config(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let mut config = Config::default();
            current_line_frame(&config, cx);
            assert!(!cx.has_global::<editor::CurrentLineFrame>());
            assert!(config.set("ScintillaPrimaryView", Some("currentLineIndicator"), "2"));
            assert!(config.set("ScintillaPrimaryView", Some("currentLineFrameWidth"), "3"));
            current_line_frame(&config, cx);
            assert_eq!(cx.global::<editor::CurrentLineFrame>().0, gpui::px(3.));
            assert!(config.set("ScintillaPrimaryView", Some("currentLineIndicator"), "1"));
            current_line_frame(&config, cx);
            assert!(!cx.has_global::<editor::CurrentLineFrame>());
        });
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
            ("ScintillaPrimaryView", Some("whiteSpaceShow"), "show"),
            ("ScintillaPrimaryView", Some("indentGuideLine"), "hide"),
        ] {
            assert!(config.set(entry, attr, raw), "{entry} {attr:?}");
        }
        let content = mapped(&config, &shipped_langs());
        let defaults = &content.project.all_languages.defaults;
        assert_eq!(defaults.tab_size, NonZeroU32::new(3));
        assert_eq!(defaults.hard_tabs, Some(false));
        assert_eq!(defaults.auto_indent, Some(settings::AutoIndentMode::None));
        assert_eq!(defaults.soft_wrap, Some(settings::SoftWrap::EditorWidth));
        assert_eq!(
            defaults.show_whitespaces,
            Some(settings::ShowWhitespaceSetting::All)
        );
        let guides = defaults.indent_guides.as_ref().expect("guides");
        assert_eq!(guides.enabled, Some(false));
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

    /// `auto-completion autoCBrief`: with `autoCAction` 1, `yes` lists the API's brief form and
    /// `no` the plain one (`AutoCompletion.cpp:1074-1082`).
    #[gpui::test]
    fn auto_c_brief_lists_the_brief_api(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            cx.set_global(Preferences::fresh());
            let preferences = cx.global_mut::<Preferences>();
            assert!(preferences.change("auto-completion", Some("autoCAction"), "1"));
            assert!(matches!(auto_completion(cx).typing, Some(Source::Api)));
            let preferences = cx.global_mut::<Preferences>();
            assert!(preferences.change("auto-completion", Some("autoCBrief"), "yes"));
            assert!(matches!(auto_completion(cx).typing, Some(Source::ApiBrief)));
        });
    }

    /// The module reaches `config.xml` only through the door: no direct file calls.
    #[test]
    fn config_is_reached_only_through_the_door() {
        let source = include_str!("preferences.rs");
        let (code, _) = source
            .split_once("\n#[cfg(test)]\nmod tests {")
            .expect("production section before mod tests");
        assert!(
            code.contains("pub fn auto_completion"),
            "must scan all production code, not stop at inline #[cfg(test)] helpers"
        );
        for call in ["std::fs", "File::", "OpenOptions", "::fs::Fs"] {
            assert!(!code.contains(call), "preferences.rs calls {call}");
        }
    }

    /// EDIT-SEL-1: `disableSelectedTextDragDrop` turns Zed's selection drag off
    /// (`SCI_SETDRAGDROPENABLED`, `NppBigSwitch.cpp:2765-2766`); on by default.
    #[test]
    fn drag_and_drop_follows_config() {
        let mut config = Config::default();
        let enabled = |config: &Config| {
            mapped(config, &shipped_langs())
                .editor
                .drag_and_drop_selection
                .and_then(|drag| drag.enabled)
        };
        assert_eq!(enabled(&config), Some(true));
        assert!(config.set(
            "ScintillaPrimaryView",
            Some("disableSelectedTextDragDrop"),
            "yes"
        ));
        assert_eq!(enabled(&config), Some(false));
    }

    /// A long first line in a laid-out window, and a point on that line at a part of its width.
    async fn clickable(
        cx: &mut gpui::TestAppContext,
    ) -> (
        tempfile::TempDir,
        gpui::Entity<editor::Editor>,
        gpui::VisualTestContext,
        impl Fn(f32) -> gpui::Point<gpui::Pixels>,
    ) {
        crate::tests::isolate_zed_folders();
        let text = format!("{}\nsecond\n", "word ".repeat(80));
        let (folder, _path, window, _) =
            crate::tests::one_document("sel.txt", text.as_bytes(), cx).await;
        let editor = window
            .read_with(cx, |multi, cx| {
                multi
                    .workspace()
                    .read(cx)
                    .active_item_as::<editor::Editor>(cx)
            })
            .expect("window")
            .expect("an editor");
        let cx = gpui::VisualTestContext::from_window(window.into(), cx);
        cx.run_until_parked();
        let bounds = editor
            .read_with(&cx, |editor, _| editor.last_bounds().copied())
            .expect("the editor is laid out");
        let at = move |part: f32| {
            gpui::point(
                bounds.origin.x + bounds.size.width * part,
                bounds.origin.y + gpui::px(4.),
            )
        };
        (folder, editor, cx, at)
    }

    fn set_view(attr: &str, raw: &str, cx: &mut gpui::VisualTestContext) {
        cx.update(|_, cx| set_view_field(attr, raw, cx));
        cx.run_until_parked();
    }

    /// EDIT-SEL-2: with `multiSelection` on (the default) a click with the multi-cursor modifier
    /// adds a caret; off, it places the only one (`SCI_SETMULTIPLESELECTION`,
    /// `NppBigSwitch.cpp:2122-2123`).
    #[gpui::test]
    async fn multi_selection_off_keeps_one_caret(cx: &mut gpui::TestAppContext) {
        let (_folder, editor, mut cx, at) = clickable(cx).await;
        let carets = |cx: &mut gpui::VisualTestContext| {
            editor.update(cx, |editor, _| editor.selections.count())
        };
        cx.simulate_click(at(0.4), gpui::Modifiers::none());
        cx.simulate_click(at(0.7), gpui::Modifiers::alt());
        assert_eq!(carets(&mut cx), 2);
        set_view("multiSelection", "no", &mut cx);
        cx.simulate_click(at(0.4), gpui::Modifiers::none());
        cx.simulate_click(at(0.7), gpui::Modifiers::alt());
        assert_eq!(carets(&mut cx), 1);
    }

    /// EDIT-SEL-3: a right click outside the selection moves the caret there, as Scintilla does;
    /// with `rightClickKeepsSelection` the selection stays (`ScintillaEditView.cpp:839-856`).
    #[gpui::test]
    async fn right_click_keeps_the_selection_when_asked(cx: &mut gpui::TestAppContext) {
        let (_folder, editor, mut cx, at) = clickable(cx).await;
        let select = |cx: &mut gpui::VisualTestContext| {
            cx.update(|window, cx| {
                editor.update(cx, |editor, cx| {
                    editor.change_selections(Default::default(), window, cx, |s| {
                        s.select_ranges(
                            [editor::MultiBufferOffset(0)..editor::MultiBufferOffset(4)],
                        )
                    })
                })
            });
        };
        let right_click = |cx: &mut gpui::VisualTestContext| {
            cx.simulate_event(gpui::MouseDownEvent {
                button: gpui::MouseButton::Right,
                position: at(0.7),
                modifiers: gpui::Modifiers::none(),
                click_count: 1,
                first_mouse: false,
            });
            cx.simulate_event(gpui::MouseUpEvent {
                button: gpui::MouseButton::Right,
                position: at(0.7),
                modifiers: gpui::Modifiers::none(),
                click_count: 1,
            });
            cx.run_until_parked();
            cx.simulate_keystrokes("escape");
        };
        let selected = |cx: &mut gpui::VisualTestContext| {
            editor.update(cx, |editor, cx| {
                let display = editor.display_snapshot(cx);
                let range = editor
                    .selections
                    .newest::<editor::MultiBufferOffset>(&display)
                    .range();
                range.start.0..range.end.0
            })
        };
        select(&mut cx);
        right_click(&mut cx);
        let moved = selected(&mut cx);
        assert!(moved.is_empty() && moved.start > 4, "{moved:?}");
        set_view("rightClickKeepsSelection", "yes", &mut cx);
        select(&mut cx);
        right_click(&mut cx);
        assert_eq!(selected(&mut cx), 0..4);
    }

    /// EDIT-SEL-4: with `selectedTextForegroundSingleColor` every selection's text takes
    /// *Selected text colour*'s `fgColor` (`ScintillaEditView.cpp:3213-3218`); off, none.
    #[gpui::test]
    async fn selected_text_takes_one_colour_when_asked(cx: &mut gpui::TestAppContext) {
        use editor::ToOffset as _;
        let (_folder, editor, mut cx, _) = clickable(cx).await;
        let painted = |cx: &mut gpui::VisualTestContext| {
            cx.update(|window, cx| {
                editor.update(cx, |editor, cx| {
                    editor.change_selections(Default::default(), window, cx, |s| {
                        s.select_ranges([
                            editor::MultiBufferOffset(0)..editor::MultiBufferOffset(4),
                            editor::MultiBufferOffset(10)..editor::MultiBufferOffset(14),
                        ])
                    })
                })
            });
            cx.run_until_parked();
            editor.update(cx, |editor, cx| {
                let snapshot = editor.buffer().read(cx).snapshot(cx);
                editor
                    .text_highlights(editor::HighlightKey::SyntaxTreeView(0), cx)
                    .map(|(style, ranges)| {
                        let ranges: Vec<_> = ranges
                            .iter()
                            .map(|range| {
                                let start: editor::MultiBufferOffset =
                                    range.start.to_offset(&snapshot);
                                let end: editor::MultiBufferOffset = range.end.to_offset(&snapshot);
                                start.0..end.0
                            })
                            .collect();
                        (style.color, ranges)
                    })
            })
        };
        assert_eq!(painted(&mut cx), None);
        set_view("selectedTextForegroundSingleColor", "yes", &mut cx);
        let [r, g, b] = cx
            .read(|cx| crate::highlight::widget("Selected text colour", cx))
            .and_then(|style| style.fg.rgb())
            .unwrap_or([0, 0, 0]);
        let colour: gpui::Hsla = gpui::rgb(u32::from_be_bytes([0, r, g, b])).into();
        assert_eq!(painted(&mut cx), Some((Some(colour), vec![0..4, 10..14])));
    }

    /// EDIT-WRAP-1: `lineWrapMethod` sets how a wrapped line's rows indent (`setWrapMode`,
    /// `ScintillaEditView.h:411-415`): `aligned` (the default, and anything unknown) like the
    /// line, `default` from the left edge, `indent` one level past the line.
    #[test]
    fn line_wrap_method_maps_to_zed() {
        let mut config = Config::default();
        let indent = |config: &Config| {
            mapped(config, &shipped_langs())
                .project
                .all_languages
                .defaults
                .soft_wrap_indent
        };
        assert_eq!(indent(&config), Some(settings::SoftWrapIndent::Same));
        for (raw, expected) in [
            ("default", settings::SoftWrapIndent::None),
            ("indent", settings::SoftWrapIndent::ExtraOne),
            ("aligned", settings::SoftWrapIndent::Same),
        ] {
            assert!(config.set("ScintillaPrimaryView", Some("lineWrapMethod"), raw));
            assert_eq!(indent(&config), Some(expected), "{raw}");
        }
    }

    #[test]
    fn config_xml_is_written_private_0600() {
        use std::os::unix::fs::PermissionsExt as _;
        let (_dir, root) = settings_root();
        let mut preferences = Preferences::fresh();
        assert!(preferences.save(&root).expect("saved"));
        let mode = std::fs::metadata(root.path().join(CONFIG))
            .expect("stat")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600, "config.xml must be written 0600");

        preferences.preview_style_override("fg", "yes");
        preferences
            .commit_style_preview(&root, None)
            .expect("committed");
        let mode = std::fs::metadata(root.path().join(CONFIG))
            .expect("stat")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(
            mode, 0o600,
            "commit_style_preview must keep config.xml 0600"
        );
    }

    /// 08-preferences, tab width hardening: config.xml `TabSetting`, a langs.xml `tabSettings`
    /// and the `tab_size` written to Zed each stay within 1…256.
    #[test]
    fn tab_width_is_clamped_at_every_entry_point() {
        let with_size = |raw: &str| {
            let xml = format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\" ?>\n<NotepadPlus><GUIConfigs>\
                 <GUIConfig name=\"TabSetting\" size=\"{raw}\" replaceBySpace=\"yes\" />\
                 </GUIConfigs></NotepadPlus>\n"
            );
            Config::parse(xml.as_bytes()).expect("parses")
        };
        let width = |raw: &str, tab| tab_settings(&with_size(raw), tab).width.get();
        // config.xml: past the range clamps; 0, -1 and below stay Notepad++'s 4.
        for (raw, expected) in [
            ("2147483647", 256),
            ("99999999999", 256),
            ("257", 256),
            ("256", 256),
            ("1", 1),
            ("0", 4),
            ("-1", 4),
            ("-5", 4),
        ] {
            assert_eq!(width(raw, None), expected, "TabSetting size {raw}");
        }
        // langs.xml: `tabSettings` keeps 7 bits, so the widest is 127; 0 falls back.
        let widest = TabSettings::from_info(i32::MAX);
        assert_eq!(width("8", widest), 127);
        let empty = Some(TabSettings {
            size: 0,
            replace_by_spaces: true,
        });
        assert_eq!(width("8", empty), 8);
        // Zed's `tab_size`, the default and every mapped language.
        let mut langs = shipped_langs();
        langs
            .languages
            .iter_mut()
            .find(|language| language.lang == LangType::Python)
            .expect("python")
            .tab = widest;
        let zed = mapped(&with_size("2147483647"), &langs);
        let languages = &zed.project.all_languages.languages.0;
        assert_eq!(
            zed.project.all_languages.defaults.tab_size,
            NonZeroU32::new(256)
        );
        assert_eq!(languages["Rust"].tab_size, NonZeroU32::new(256));
        assert_eq!(languages["Python"].tab_size, NonZeroU32::new(127));
        assert!(
            languages
                .values()
                .all(|language| language.tab_size.is_some_and(|size| size.get() <= 256))
        );
    }
}
