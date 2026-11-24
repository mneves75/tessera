//! The Style Configurator's model (chapter `docs/spec/02-formats/stylers.md`, STYLE-CONF-1..3):
//! what its controls show for a style, and how each edit changes the style
//! (`WinControls/ColourPicker/WordStyleDlg.cpp`). The dialog itself is the app's (M4 ticket 6);
//! saving is the styles writer's (STYLE-WRITE).

use crate::formats::langs::{LangType, Langs};
use crate::formats::stylers::{Colour, LexerStyler, STYLE_NOT_USED, Style};

/// `fontSizeStrs` (`MISC/Common/NppConstants.h:300`), the size list in its (unsorted) order.
pub const FONT_SIZES: [&str; 17] = [
    "", "5", "6", "7", "8", "9", "10", "11", "12", "14", "16", "18", "20", "22", "24", "26", "28",
];

// `Parameters.h`: `COLORSTYLE_*`, `FONTSTYLE_*`.
const COLORSTYLE_FOREGROUND: i32 = 1;
const COLORSTYLE_BACKGROUND: i32 = 2;
const FONTSTYLE_NONE: i32 = 0;

/// A colour well.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Well {
    /// The colour, when its high byte is not `0xFF`.
    pub colour: Option<[u8; 3]>,
    /// Its check: the style's `colorStyle` bit, while a colour is shown.
    pub on: bool,
    pub enabled: bool,
}

/// The keyword boxes of a style with a keyword class.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Keywords {
    /// The language's list for that class, read-only.
    pub default: String,
    /// The style's own keywords.
    pub user: String,
}

/// What the controls show for one style (STYLE-CONF-1, -2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Panel {
    pub fg: Well,
    pub bg: Well,
    /// Font name, size, bold, italic and underline.
    pub font_enabled: bool,
    /// The selected item of [`FONT_SIZES`]; `None` selects nothing.
    pub size: Option<usize>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub keywords: Option<Keywords>,
    /// The *Global override* style's own controls.
    pub global_override: bool,
}

/// Which font-style box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontStyle {
    Bold,
    Italic,
    Underline,
}

impl FontStyle {
    /// `FONTSTYLE_BOLD`, `_ITALIC`, `_UNDERLINE`.
    fn bit(self) -> i32 {
        match self {
            FontStyle::Bold => 1,
            FontStyle::Italic => 2,
            FontStyle::Underline => 4,
        }
    }
}

/// `setVisualFromStyleList` (`WordStyleDlg.cpp:1198-1354`) for `style`, of `lexer` or of the
/// global styles (`None`). A well whose colour is unset is shown off (Tessera: upstream keeps the
/// previous style's check and colour in it). `selected_fg_single` is config.xml's
/// `selectedTextForegroundSingleColor` (`ScintillaViewParams`, `Parameters.cpp:7282`).
pub fn panel(
    style: &Style,
    lexer: Option<&LexerStyler>,
    langs: &Langs,
    selected_fg_single: bool,
) -> Panel {
    let well = |colour: Colour, bit: i32| {
        let colour = colour.rgb();
        Well {
            colour,
            on: colour.is_some() && style.colour_style & bit != 0,
            enabled: colour.is_some(),
        }
    };
    let mut fg = well(style.fg, COLORSTYLE_FOREGROUND);
    // :1243-1251, and its label :211-215: "Selected text colour"'s foreground is greyed unless
    // selected text takes it.
    if style.name == "Selected text colour" {
        fg.enabled = selected_fg_single;
    }
    let font_style = |bit: i32| style.font_style != STYLE_NOT_USED && style.font_style & bit != 0;
    // :1323-1342: the language's list by the lexer's name (getLangIDFromStr, getWordList).
    let keywords = style.keyword_class.map(|class| Keywords {
        default: lexer
            .map(|lexer| LangType::from_lang_name(&lexer.name))
            .and_then(|lang| langs.languages.iter().find(|l| l.lang == lang))
            .map(|l| l.keywords[class].clone())
            .unwrap_or_default(),
        user: style.keywords.clone(),
    });
    Panel {
        fg,
        bg: well(style.bg, COLORSTYLE_BACKGROUND),
        font_enabled: style.font_name.is_some(),
        size: shown_size(style.font_size),
        bold: font_style(FontStyle::Bold.bit()),
        italic: font_style(FontStyle::Italic.bit()),
        underline: font_style(FontStyle::Underline.bit()),
        keywords,
        global_override: style.name == "Global override",
    }
}

/// The size item shown (`:1278-1289`, STYLE-CONF-2): the blank item for an unset size or one of
/// 100 or more; otherwise `CB_FINDSTRING` from item 1, the first item after it, wrapping, that
/// starts with the size's digits. With this list the start does not matter (item 0 is blank and
/// no later item starts with item 1's "5"), so a scan from item 0 finds the same item.
pub fn shown_size(size: i32) -> Option<usize> {
    if size == STYLE_NOT_USED || size >= 100 {
        return Some(0);
    }
    let digits = size.to_string();
    FONT_SIZES.iter().position(|item| item.starts_with(&digits))
}

/// `updateColour` (`:806-825`): the colour, and its `colorStyle` bit from the well's check.
pub fn set_colour(style: &mut Style, fore: bool, colour: Colour, on: bool) {
    let bit = if fore {
        style.fg = colour;
        COLORSTYLE_FOREGROUND
    } else {
        style.bg = colour;
        COLORSTYLE_BACKGROUND
    };
    if on {
        style.colour_style |= bit;
    } else {
        style.colour_style &= !bit;
    }
}

/// The point size stored for item `index` of [`FONT_SIZES`]: the blank item is 0.
pub fn font_size_for_index(index: usize) -> i32 {
    match FONT_SIZES.get(index) {
        Some(text) if index != 0 => text.parse().unwrap_or(STYLE_NOT_USED),
        _ => 0,
    }
}

/// `updateFontSize` (`:827-855`) with item `index` of [`FONT_SIZES`] picked: the blank item is 0.
pub fn set_font_size(style: &mut Style, index: usize) {
    style.font_size = font_size_for_index(index);
}

/// `updateFontName` (`:876-882`).
pub fn set_font_name(style: &mut Style, name: &str) {
    style.font_name = Some(name.to_owned());
}

/// `updateFontStyleStatus` (`:884-912`): `checked` is `None` for an indeterminate box, which
/// changes nothing but an unset font style, which becomes `FONTSTYLE_NONE` first.
pub fn set_font_style(style: &mut Style, which: FontStyle, checked: Option<bool>) {
    if style.font_style == STYLE_NOT_USED {
        style.font_style = FONTSTYLE_NONE;
    }
    match checked {
        Some(true) => style.font_style |= which.bit(),
        Some(false) => style.font_style &= !which.bit(),
        None => {}
    }
}

/// `updateExtension` (`:857-863`): `WM_GETTEXT` into 256 wide characters keeps at most 255 UTF-16
/// units. A character cut in two is dropped whole (Tessera: no lone surrogate).
pub fn set_user_ext(lexer: &mut LexerStyler, text: &str) {
    let mut units = 0;
    lexer.user_ext = text
        .chars()
        .take_while(|c| {
            units += c.len_utf16();
            units <= 255
        })
        .collect();
}

/// `updateUserKeywords` (`:865-874`).
pub fn set_user_keywords(style: &mut Style, text: &str) {
    style.keywords = text.to_owned();
}

#[cfg(test)]
mod tests;
