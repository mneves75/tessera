//! A styles file's global colours and the theme list (chapter `docs/spec/02-formats/stylers.md`,
//! STYLE-GLOBAL-4 and STYLE-THEME-1..3). The app turns these into its Zed theme and its theme
//! picker; which colours reach Zed is ADR 0017's.

use std::path::{Path, PathBuf};

use crate::formats::langs::{extension, file_name};
use crate::formats::stylers::{Colour, Stylers};

/// `colors.h:35-39`.
const BLACK: [u8; 3] = [0, 0, 0];
const GREY: [u8; 3] = [0x80, 0x80, 0x80];
const LITE_GREY: [u8; 3] = [0xC0, 0xC0, 0xC0];

/// `ScintillaViewParams::_currentLineHiliteMode` is `LINEHILITE_HILITE` and
/// `_selectedTextForegroundSingleColor` is false (`Parameters.h:917`, `:943`); `config.xml`'s
/// values are not applied.
const CURRENT_LINE_HILITE: bool = true;
const SELECTED_TEXT_FOREGROUND_SINGLE_COLOR: bool = false;

/// The colours `performGlobalStyles` (`ScintillaEditView.cpp:3173-3381`) sets that ADR 0017
/// renders (STYLE-GLOBAL-4).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GlobalColours {
    /// `SC_ELEMENT_CARET_LINE_BACK`: only from its widget, and only while the current line is
    /// highlighted.
    pub caret_line: Option<[u8; 3]>,
    /// `SC_ELEMENT_SELECTION_BACK` and `_INACTIVE_BACK`.
    pub selection_back: [u8; 3],
    /// `SC_ELEMENT_SELECTION_TEXT` and its kin: only with the single-colour setting.
    pub selection_fore: Option<[u8; 3]>,
    /// `SC_ELEMENT_CARET`.
    pub caret: [u8; 3],
    /// `SCI_SETEDGECOLOUR`.
    pub edge: [u8; 3],
    /// `SCI_SETWHITESPACEFORE`.
    pub whitespace: [u8; 3],
}

/// What Scintilla keeps of a sent colour: the low 24 bits, as `setElementColour`'s
/// `| 0xFF000000` (`ScintillaEditView.h:696`) and `ColourRGBA::FromIpRGB` (`Geometry.h:222-225`)
/// both do. An unset colour is white.
fn rgb(colour: Colour) -> [u8; 3] {
    let [r, g, b, _] = colour.0.to_le_bytes();
    [r, g, b]
}

/// STYLE-GLOBAL-1 and -4: each widget by name (the first of that name), or the initial colour.
pub fn global_colours(stylers: &Stylers) -> GlobalColours {
    let widget = |name| stylers.widget(name);
    let selection = widget("Selected text colour");
    GlobalColours {
        caret_line: widget("Current line background colour")
            .filter(|_| CURRENT_LINE_HILITE)
            .map(|s| rgb(s.bg)),
        selection_back: selection.map_or(GREY, |s| rgb(s.bg)),
        selection_fore: SELECTED_TEXT_FOREGROUND_SINGLE_COLOR
            .then(|| selection.map_or(BLACK, |s| rgb(s.fg))),
        caret: widget("Caret colour").map_or(BLACK, |s| rgb(s.fg)),
        edge: widget("Edge colour").map_or(LITE_GREY, |s| rgb(s.fg)),
        whitespace: widget("White space symbol").map_or(BLACK, |s| rgb(s.fg)),
    }
}

/// A colour as Windows' `ColorRGBToHLS` holds it: hue, lightness and saturation, each 0 to 240
/// (`HLSColour`, `Parameters.h:1331-1350`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hls {
    pub hue: u16,
    pub lightness: u16,
    pub saturation: u16,
}

const HLS_MAX: i32 = 240;
const RGB_MAX: i32 = 255;

impl Hls {
    /// `ColorRGBToHLS`, the shell's integer conversion (hue undefined for a grey: 160).
    pub fn from_rgb([r, g, b]: [u8; 3]) -> Hls {
        let (r, g, b) = (i32::from(r), i32::from(g), i32::from(b));
        let (max, min) = (r.max(g).max(b), r.min(g).min(b));
        let lightness = ((max + min) * HLS_MAX + RGB_MAX) / (2 * RGB_MAX);
        if max == min {
            return Hls {
                hue: (HLS_MAX * 2 / 3) as u16,
                lightness: lightness as u16,
                saturation: 0,
            };
        }
        let saturation = if lightness <= HLS_MAX / 2 {
            ((max - min) * HLS_MAX + (max + min) / 2) / (max + min)
        } else {
            ((max - min) * HLS_MAX + (2 * RGB_MAX - max - min) / 2) / (2 * RGB_MAX - max - min)
        };
        let delta = |c: i32| ((max - c) * (HLS_MAX / 6) + (max - min) / 2) / (max - min);
        let mut hue = if r == max {
            delta(b) - delta(g)
        } else if g == max {
            HLS_MAX / 3 + delta(r) - delta(b)
        } else {
            2 * HLS_MAX / 3 + delta(g) - delta(r)
        };
        if hue < 0 {
            hue += HLS_MAX;
        }
        if hue > HLS_MAX {
            hue -= HLS_MAX;
        }
        Hls {
            hue: hue as u16,
            lightness: lightness as u16,
            saturation: saturation as u16,
        }
    }

    /// `ColorHLSToRGB`.
    pub fn to_rgb(self) -> [u8; 3] {
        let (h, l, s) = (
            i32::from(self.hue),
            i32::from(self.lightness),
            i32::from(self.saturation),
        );
        if s == 0 {
            let grey = (l * RGB_MAX / HLS_MAX).clamp(0, 255) as u8;
            return [grey; 3];
        }
        let m2 = if l <= HLS_MAX / 2 {
            (l * (HLS_MAX + s) + HLS_MAX / 2) / HLS_MAX
        } else {
            l + s - (l * s + HLS_MAX / 2) / HLS_MAX
        };
        let m1 = 2 * l - m2;
        let hue = |mut h: i32| {
            if h < 0 {
                h += HLS_MAX;
            }
            if h > HLS_MAX {
                h -= HLS_MAX;
            }
            if h < HLS_MAX / 6 {
                m1 + ((m2 - m1) * h + HLS_MAX / 12) / (HLS_MAX / 6)
            } else if h < HLS_MAX / 2 {
                m2
            } else if h < HLS_MAX * 2 / 3 {
                m1 + ((m2 - m1) * (HLS_MAX * 2 / 3 - h) + HLS_MAX / 12) / (HLS_MAX / 6)
            } else {
                m1
            }
        };
        let channel = |h: i32| ((hue(h) * RGB_MAX + HLS_MAX / 2) / HLS_MAX).clamp(0, 255) as u8;
        [
            channel(h + HLS_MAX / 3),
            channel(h),
            channel(h - HLS_MAX / 3),
        ]
    }
}

/// Notepad++'s individual tab colours (`TAB_COLORS_COUNT`, View > Tab > Apply Color 1-5).
pub const TAB_COLOURS: usize = 5;

/// `initTabCustomColors` (`Parameters.cpp:9361-9426`): the five tab hues, from the `bgColor` of
/// "Tab color 1" to "5", or "Tab color dark mode 1" to "5" for the dark styles, each kept at
/// `individualTabHues` / `individualTabHuesFor_Dark` (`Parameters.h:1864-1865`) when its widget
/// is missing.
pub fn tab_hues(stylers: Option<&Stylers>, dark: bool) -> [Hls; TAB_COLOURS] {
    let defaults: [(u16, u16, u16); TAB_COLOURS] = if dark {
        [
            (37, 60, 60),
            (70, 60, 60),
            (144, 70, 60),
            (255, 60, 60),
            (195, 60, 60),
        ]
    } else {
        [
            (37, 210, 150),
            (70, 210, 150),
            (144, 210, 150),
            (255, 210, 150),
            (195, 210, 150),
        ]
    };
    std::array::from_fn(|index| {
        let name = if dark {
            format!("Tab color dark mode {}", index + 1)
        } else {
            format!("Tab color {}", index + 1)
        };
        match stylers.and_then(|stylers| stylers.widget(&name)) {
            Some(style) => Hls::from_rgb(rgb(style.bg)),
            None => {
                let (hue, lightness, saturation) = defaults[index];
                Hls {
                    hue,
                    lightness,
                    saturation,
                }
            }
        }
    })
}

/// `getIndividualTabColor` (`Parameters.cpp:9440-9466`): the hue as it is, or saturated (the
/// active tab's top bar, `TabBar.cpp:1562-1566`): lightness 140 and saturation +30 in light mode,
/// lightness 146 and saturation +100 in dark mode, at most 240.
pub fn tab_colour(hue: Hls, dark: bool, saturated: bool) -> [u8; 3] {
    let mut result = hue;
    if saturated {
        let (lightness, more) = if dark { (146, 100) } else { (140, 30) };
        result.lightness = lightness;
        result.saturation = (result.saturation + more).min(240);
    }
    result.to_rgb()
}

/// One entry of the theme list (`ThemeSwitcher::_themeList`, `Parameters.h:1322`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Theme {
    pub name: String,
    pub path: PathBuf,
    /// Where an edit is saved instead of `path` (`addThemeStylerSavePath`): an installed theme's
    /// copy in the user folder.
    pub save_path: Option<PathBuf>,
}

/// `ThemeSwitcher::_defaultThemeLabel` (`Parameters.h:1327`).
pub const DEFAULT_THEME: &str = "Default (stylers.xml)";

/// `getThemeFromXmlFileName` (`Parameters.cpp:902-909`, STYLE-THEME-1): the file name without the
/// extension `PathFindExtension` finds.
pub fn theme_name(path: &Path) -> String {
    let path = path.to_string_lossy();
    let name = file_name(&path);
    match extension(name) {
        Some(ext) => name[..name.len() - ext.len() - 1].to_owned(),
        None => name.to_owned(),
    }
}

/// The theme list at start-up (STYLE-THEME-2; `Parameters.cpp:1563-1565`,
/// `Notepad_plus_Window.cpp:229-275`): `stylers` as [`DEFAULT_THEME`], then every file of the user
/// themes folder, then each installed theme whose name is new. `user` is that folder and its
/// files, `None` when it is the install folder. File lists come in the caller's order: upstream
/// takes the directory's.
pub fn theme_list(
    stylers: &Path,
    user: Option<(&Path, &[PathBuf])>,
    installed: &[PathBuf],
) -> Vec<Theme> {
    let mut themes = vec![Theme {
        name: DEFAULT_THEME.to_owned(),
        path: stylers.to_owned(),
        save_path: None,
    }];
    if let Some((_, files)) = user {
        themes.extend(files.iter().map(|path| Theme {
            name: theme_name(path),
            path: path.clone(),
            save_path: None,
        }));
    }
    for path in installed {
        let name = theme_name(path);
        if !exists(&themes, &name) {
            let save_path =
                user.and_then(|(folder, _)| path.file_name().map(|file| folder.join(file)));
            themes.push(Theme {
                name,
                path: path.clone(),
                save_path,
            });
        }
    }
    themes
}

/// `themeNameExists` (`Parameters.h:1284-1293`): `lstrcmp`, so case matters.
fn exists(themes: &[Theme], name: &str) -> bool {
    themes.iter().any(|theme| theme.name == name)
}

/// `IDM_SETTING_IMPORTSTYLETHEMES` (`NppCommands.cpp:3449-3472`, STYLE-THEME-3): a copied file
/// joins the list when its name is new. Returns whether it was added.
pub fn import(themes: &mut Vec<Theme>, copied: &Path) -> bool {
    let name = theme_name(copied);
    if exists(themes, &name) {
        return false;
    }
    themes.push(Theme {
        name,
        path: copied.to_owned(),
        save_path: None,
    });
    true
}

/// Which styles the app paints: light, dark, or the system's (STYLE-APPEAR-1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Appearance {
    Light,
    Dark,
    /// `enableWindowsMode`: follow the system's light or dark mode (`NppDarkMode.cpp:482-497`).
    System,
}

impl Appearance {
    /// Whether this choice paints dark styles for the given system appearance.
    pub fn is_dark(self, system_dark: bool) -> bool {
        match self {
            Self::Light => false,
            Self::Dark => true,
            Self::System => system_dark,
        }
    }
}

/// `config.xml`'s `DarkMode` choice of appearance and theme files (`Parameters.cpp:7040-7100`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub appearance: Appearance,
    /// `lightThemeName`: a file of the `themes` folder, or `None` for `stylers.xml` (empty or
    /// `stylers.xml`, `NppDarkMode::getThemeName`, `NppDarkMode.cpp:576-580`).
    pub light: Option<String>,
    /// `darkThemeName`: a file of the `themes` folder, `DarkModeDefault.xml` when empty
    /// (`Parameters.cpp:7082-7084`).
    pub dark: String,
}

impl Default for Choice {
    /// `config.xml`'s defaults: dark mode and the system's mode off (`Parameters.h:686-690`).
    fn default() -> Choice {
        Choice {
            appearance: Appearance::Light,
            light: None,
            dark: DARK_THEME.to_owned(),
        }
    }
}

/// `Parameters.h:687`.
pub const DARK_THEME: &str = "DarkModeDefault.xml";

impl Choice {
    /// `enableWindowsMode` on follows the system; otherwise `enable` picks dark or light. A theme
    /// name that is not one plain file name (a path, `..`) is the default, as no file of the
    /// `themes` folder has it.
    pub fn from_config(config: &crate::formats::config::Config) -> Choice {
        let value = |attr| config.value("DarkMode", Some(attr)).unwrap_or_default();
        let plain = |name: &str| {
            let name = name.trim();
            (!name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\\', '\0']))
                .then(|| name.to_owned())
        };
        let appearance = if value("enableWindowsMode") == "yes" {
            Appearance::System
        } else if value("enable") == "yes" {
            Appearance::Dark
        } else {
            Appearance::Light
        };
        Choice {
            appearance,
            light: plain(value("lightThemeName"))
                .filter(|name| !name.eq_ignore_ascii_case("stylers.xml")),
            dark: plain(value("darkThemeName")).unwrap_or_else(|| DARK_THEME.to_owned()),
        }
    }

    /// Whether the dark styles paint, given the system's mode.
    pub fn is_dark(&self, system_dark: bool) -> bool {
        self.appearance.is_dark(system_dark)
    }
}

#[cfg(test)]
mod tests;
