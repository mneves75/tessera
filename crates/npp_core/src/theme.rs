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

/// A face descriptor from the host font catalog (CoreText on macOS).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FontFace {
    pub family: String,
    pub postscript_name: String,
    pub display_name: String,
    pub style_name: String,
    /// CSS weight in 100..=900 (400 Normal, 600 SemiBold, 700 Bold).
    pub weight: u16,
    pub italic: bool,
}

/// A resolved `fontName` attribute (STYLE-FONT-1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedFont {
    pub family: String,
    /// Face-implied CSS weight when `fontName` named a specific face; `None` for a family match.
    pub weight: Option<u16>,
    /// Face-implied italic when `fontName` named a specific face; `None` for a family match.
    pub italic: Option<bool>,
    /// Display name for UI controls (`"Geist Mono SemiBold"`, `"Lilex"`, `"Menlo"`).
    pub display_name: String,
    /// PostScript name when matched to a catalog face.
    pub postscript_name: Option<String>,
    /// False only when no installed family or face matched and `"Menlo"` fallback was used.
    pub matched: bool,
}

/// Strips outer whitespace and matching outer `'...'` or `"..."` quotes from a `fontName`.
pub fn normalize_font_name(raw: &str) -> &str {
    let mut name = raw.trim();
    loop {
        let stripped = name
            .strip_prefix('\'')
            .and_then(|inner| inner.strip_suffix('\''))
            .or_else(|| {
                name.strip_prefix('"')
                    .and_then(|inner| inner.strip_suffix('"'))
            });
        match stripped {
            Some(inner) => name = inner.trim(),
            None => return name,
        }
    }
}

/// CoreText `kCTFontWeightTrait` stops matching `font-kit` / GPUI's CoreText weight table.
const CORE_TEXT_WEIGHT_STOPS: [f32; 9] = [-0.7, -0.5, -0.23, 0.0, 0.2, 0.3, 0.4, 0.6, 0.8];

/// Maps CoreText's normalized weight trait (`-1.0..=1.0`) to a CSS weight (`100..=900`).
pub fn core_text_weight_to_css(weight: f32) -> u16 {
    if !weight.is_finite() {
        return 400;
    }
    let stops = CORE_TEXT_WEIGHT_STOPS;
    if weight <= stops[0] {
        return 100;
    }
    if weight >= stops[stops.len() - 1] {
        return 900;
    }
    let upper = stops
        .iter()
        .position(|&stop| stop >= weight)
        .unwrap_or(stops.len() - 1);
    let index = if upper == 0 {
        0.0
    } else {
        let lo = stops[upper - 1];
        let hi = stops[upper];
        (upper - 1) as f32 + (weight - lo) / (hi - lo)
    };
    let css = ((index + 1.0) * 100.0 / 100.0).round() as u16 * 100;
    css.clamp(100, 900)
}

/// Maps AppKit `NSFontManager` weights (`0..=15`) to CSS weights (`100..=900`).
pub fn appkit_weight_to_css(weight: isize) -> u16 {
    match weight {
        ..=1 => 100,
        2 => 200,
        3..=4 => 300,
        5 => 400,
        6..=7 => 500,
        8 => 600,
        9 => 700,
        10 => 800,
        11.. => 900,
    }
}

/// Maps CSS weights (`100..=900`) to AppKit `NSFontManager` weights (`0..=15`).
pub fn css_weight_to_appkit(css: u16) -> isize {
    match css {
        ..=149 => 1,
        150..=249 => 2,
        250..=349 => 3,
        350..=449 => 5,
        450..=549 => 6,
        550..=649 => 8,
        650..=749 => 9,
        750..=849 => 10,
        850.. => 11,
    }
}

/// Standard English weight name for a CSS weight (`100..=900`).
pub fn css_weight_label(css: u16) -> &'static str {
    match css {
        ..=149 => "Thin",
        150..=249 => "ExtraLight",
        250..=349 => "Light",
        350..=449 => "Regular",
        450..=549 => "Medium",
        550..=649 => "SemiBold",
        650..=749 => "Bold",
        750..=849 => "ExtraBold",
        850.. => "Black",
    }
}

/// Parses a CSS weight from an English style or face suffix (case-insensitive).
pub fn style_name_weight(style: &str) -> Option<u16> {
    let compact: String = style
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    const WEIGHTS: &[(&str, u16)] = &[
        ("extralight", 200),
        ("ultralight", 200),
        ("semibold", 600),
        ("demibold", 600),
        ("extrabold", 800),
        ("ultrabold", 800),
        ("extrablack", 900),
        ("ultrablack", 900),
        ("hairline", 100),
        ("thin", 100),
        ("light", 300),
        ("regular", 400),
        ("normal", 400),
        ("book", 400),
        ("roman", 400),
        ("medium", 500),
        ("demi", 600),
        ("heavy", 800),
        ("black", 900),
        ("bold", 700),
    ];
    WEIGHTS
        .iter()
        .find(|(token, _)| compact.contains(token))
        .map(|(_, weight)| *weight)
}

fn eq_case_insensitive(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b) || a.to_lowercase() == b.to_lowercase()
}

fn find_installed_family<'a>(installed: &'a [&str], target: &str) -> Option<&'a str> {
    installed
        .iter()
        .copied()
        .find(|&family| family == target)
        .or_else(|| {
            installed
                .iter()
                .copied()
                .find(|&family| eq_case_insensitive(family, target))
        })
}

fn face_display_name(face: &FontFace, canonical_family: &str) -> String {
    if !face.display_name.is_empty() {
        return face.display_name.clone();
    }
    if face.style_name.is_empty() {
        canonical_family.to_owned()
    } else {
        format!("{canonical_family} {}", face.style_name)
    }
}

fn match_catalog_face(name: &str, installed: &[&str], faces: &[FontFace]) -> Option<ResolvedFont> {
    let find_by = |predicate: &dyn Fn(&FontFace) -> bool| {
        faces.iter().find_map(|face| {
            let family = find_installed_family(installed, &face.family)?;
            predicate(face).then(|| ResolvedFont {
                family: family.to_owned(),
                weight: Some(face.weight),
                italic: Some(face.italic),
                display_name: face_display_name(face, family),
                postscript_name: (!face.postscript_name.is_empty())
                    .then(|| face.postscript_name.clone()),
                matched: true,
            })
        })
    };
    find_by(&|face| eq_case_insensitive(&face.postscript_name, name))
        .or_else(|| find_by(&|face| eq_case_insensitive(&face.display_name, name)))
        .or_else(|| {
            find_by(&|face| {
                !face.style_name.is_empty()
                    && eq_case_insensitive(&format!("{} {}", face.family, face.style_name), name)
            })
        })
}

fn parse_style_suffix(suffix: &str) -> Option<(Option<u16>, Option<bool>)> {
    let mut weight = None;
    let mut italic = false;
    let mut words = suffix.split_whitespace().peekable();
    let mut matched_any = false;
    while let Some(word) = words.next() {
        if word.eq_ignore_ascii_case("italic") || word.eq_ignore_ascii_case("oblique") {
            italic = true;
            matched_any = true;
            continue;
        }
        let next_is_slant = words.peek().is_some_and(|next| {
            next.eq_ignore_ascii_case("italic") || next.eq_ignore_ascii_case("oblique")
        });
        let pair = (!next_is_slant)
            .then(|| words.peek().map(|next| format!("{word}{next}")))
            .flatten();
        if let Some(w) = pair.as_deref().and_then(style_name_weight) {
            words.next();
            weight = Some(w);
            matched_any = true;
        } else {
            let w = style_name_weight(word)?;
            weight = Some(w);
            matched_any = true;
        }
    }
    matched_any.then_some((weight, italic.then_some(true)))
}

fn match_family_with_suffix(name: &str, installed: &[&str]) -> Option<ResolvedFont> {
    let lower = name.to_lowercase();
    installed.iter().copied().find_map(|family| {
        let prefix = format!("{} ", family.to_lowercase());
        let suffix = lower.strip_prefix(&prefix)?;
        let (weight, italic) = parse_style_suffix(suffix)?;
        let suffix_len = name.len().saturating_sub(suffix.len());
        let display_suffix = name.get(suffix_len..).unwrap_or(suffix).trim();
        Some(ResolvedFont {
            family: family.to_owned(),
            weight,
            italic,
            display_name: format!("{family} {display_suffix}"),
            postscript_name: None,
            matched: true,
        })
    })
}

/// Resolves a `fontName` attribute against GPUI's installed families and CoreText's face catalog.
/// Strips matching outer quotes, matches family names first, then PostScript/display/`family style`
/// faces case-insensitively, falling back to `"Menlo"` only when nothing matches. `faces` is
/// called only when no family matches: the host catalog costs seconds to build.
pub fn resolve_font<'a>(
    raw: Option<&str>,
    installed: &[&str],
    faces: impl FnOnce() -> &'a [FontFace],
) -> ResolvedFont {
    let fallback = || ResolvedFont {
        family: "Menlo".to_owned(),
        weight: None,
        italic: None,
        display_name: "Menlo".to_owned(),
        postscript_name: None,
        matched: false,
    };
    let Some(name) = raw.map(normalize_font_name).filter(|name| !name.is_empty()) else {
        return fallback();
    };
    if let Some(family) = find_installed_family(installed, name) {
        return ResolvedFont {
            family: family.to_owned(),
            weight: None,
            italic: None,
            display_name: family.to_owned(),
            postscript_name: None,
            matched: true,
        };
    }
    match_catalog_face(name, installed, faces())
        .or_else(|| match_family_with_suffix(name, installed))
        .unwrap_or_else(fallback)
}

/// Finds the best-matching catalog face for `(family, weight, italic)`.
pub fn find_face<'a>(
    faces: &'a [FontFace],
    family: &str,
    weight: u16,
    italic: bool,
) -> Option<&'a FontFace> {
    faces
        .iter()
        .filter(|face| eq_case_insensitive(&face.family, family) && face.italic == italic)
        .min_by_key(|face| face.weight.abs_diff(weight))
}

/// Computes the `(fontName, bold)` pair stored in Notepad++ XML for a picked font face.
/// Normal (400) and Bold (700) store the family name with `bold = false/true`; intermediate weights
/// (such as SemiBold 600) store the clean upright display name with `bold = false` so XML
/// round-trips without non-standard attributes.
pub fn face_name_for_storage(
    family: &str,
    weight: u16,
    display_name: Option<&str>,
    faces: &[FontFace],
) -> (String, bool) {
    match weight {
        400 => (family.to_owned(), false),
        700 => (family.to_owned(), true),
        _ => {
            let upright = find_face(faces, family, weight, false)
                .filter(|face| face.weight == weight)
                .map(|face| face_display_name(face, family));
            let name = upright
                .or_else(|| {
                    display_name
                        .filter(|name| !name.is_empty())
                        .map(str::to_owned)
                })
                .unwrap_or_else(|| format!("{family} {}", css_weight_label(weight)));
            (name, false)
        }
    }
}

#[cfg(test)]
mod tests;
