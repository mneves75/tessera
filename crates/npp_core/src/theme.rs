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
/// `_selectedTextForegroundSingleColor` is false (`Parameters.h:917`, `:943`) until `config.xml`
/// is read (M7).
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

#[cfg(test)]
mod tests;
