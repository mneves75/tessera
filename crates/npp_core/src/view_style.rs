//! What a view's 256 Scintilla styles hold once `ScintillaEditView::defineDocType` has applied a
//! language's styles, and the overlay Tessera paints from them (chapter
//! `docs/spec/02-formats/stylers.md`, STYLE-VIEW-1..8). Which styles a language's setup applies,
//! and in which order, is the lexer setup's (STYLE-LEX-2); it drives a [`Definition`].

use std::ops::Range;

use crate::formats::langs::LangType;
use crate::formats::stylers::{COLORSTYLE_ALL, Colour, STYLE_NOT_USED, Style, Stylers};

pub const STYLE_DEFAULT: u8 = 32;
pub const STYLE_LINE_NUMBER: u8 = 33;
pub const STYLE_BRACE_LIGHT: u8 = 34;
pub const STYLE_BRACE_BAD: u8 = 35;
pub const STYLE_INDENT_GUIDE: u8 = 37;
pub const STYLE_CALL_TIP: u8 = 38;

// `Parameters.h`: `COLORSTYLE_FOREGROUND`, `COLORSTYLE_BACKGROUND`, `FONTSTYLE_*`.
const COLORSTYLE_FOREGROUND: i32 = 1;
const COLORSTYLE_BACKGROUND: i32 = 2;
const FONTSTYLE_BOLD: i32 = 1;
const FONTSTYLE_ITALIC: i32 = 2;
const FONTSTYLE_UNDERLINE: i32 = 4;

/// One Scintilla style as a lexer's style byte selects it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewStyle {
    pub fg: [u8; 3],
    pub bg: [u8; 3],
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    /// The face as the file names it (STYLE-FONT-1 maps it); `None` is Scintilla's own default.
    pub font: Option<String>,
    /// Windows points as the file gives them (STYLE-FONT-2 scales them); `None` is Scintilla's
    /// own default.
    pub size: Option<i32>,
}

/// Scintilla's `Style` before anything is set: black on white (`Style.h:48-49`).
const SCINTILLA_STYLE: ViewStyle = ViewStyle {
    fg: [0, 0, 0],
    bg: [0xFF, 0xFF, 0xFF],
    bold: false,
    italic: false,
    underline: false,
    font: None,
    size: None,
};

/// What the overlay paints for one style byte (STYLE-VIEW-7).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Highlight {
    pub fg: [u8; 3],
    /// `None` where the style's background is Default Style's.
    pub bg: Option<[u8; 3]>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
}

/// The 256 styles of a view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewStyles {
    styles: Vec<ViewStyle>,
}

/// `defineDocType`'s style steps, driven by the lexer setup in upstream order: [`Definition::new`],
/// the language's [`Definition::make_style`] and [`Definition::set_style`] calls, then
/// [`Definition::finish`] (STYLE-VIEW-1, -3, -4).
#[derive(Clone, Debug)]
pub struct Definition {
    view: ViewStyles,
}

impl Definition {
    /// Default Style with both colours forced on, then `SCI_STYLECLEARALL`
    /// (`ScintillaEditView.cpp:1752-1759`).
    pub fn new(stylers: &Stylers) -> Definition {
        let mut view = ViewStyles {
            styles: vec![SCINTILLA_STYLE; 256],
        };
        if let Some(default) = find_by_id(stylers, STYLE_DEFAULT) {
            let mut default = default.clone();
            default.colour_style = COLORSTYLE_ALL;
            view.set_style(&default);
        }
        view.clear_all();
        Definition { view }
    }

    /// `makeStyle` (`ScintillaEditView.cpp:1587-1602`): every style of `lang`'s `<LexerType>`,
    /// none when the file has no such lexer.
    pub fn make_style(&mut self, stylers: &Stylers, lang: LangType) {
        if let Some(lexer) = stylers.lexer(lang.lang_name()) {
            for style in &lexer.styles {
                self.view.set_style(style);
            }
        }
    }

    /// `setStyle` with a style the setup built: `setJsLexer`'s remapped IDs (`:1335-1351`), a
    /// UDL's styles (`setUserLexer`, `:1196-1207`).
    pub fn set_style(&mut self, style: &Style) {
        self.view.set_style(style);
    }

    /// The `L_ASCII` case (`ScintillaEditView.cpp:1888-1922`, STYLE-VIEW-5).
    pub fn nfo(&mut self, stylers: &Stylers) {
        let mut nfo = Style {
            id: i32::from(STYLE_DEFAULT),
            name: String::new(),
            fg: Colour::NOT_SET,
            bg: Colour::NOT_SET,
            colour_style: COLORSTYLE_ALL,
            font_name: Some("Lucida Console".to_owned()),
            font_style: STYLE_NOT_USED,
            font_size: 10,
            nesting: 0,
            keyword_class: None,
            keywords: String::new(),
        };
        if let Some(default) = stylers.lexer("nfo").and_then(|l| l.style("DEFAULT")) {
            nfo.fg = default.fg;
            nfo.bg = default.bg;
            if let Some(face) = default.font_name.as_deref().filter(|f| !f.is_empty()) {
                nfo.font_name = Some(face.to_owned());
                if default.font_size != STYLE_NOT_USED {
                    nfo.font_size = default.font_size;
                }
                if default.font_style != STYLE_NOT_USED {
                    nfo.font_style = default.font_style;
                }
            }
            nfo.colour_style = default.colour_style;
        }
        self.view.set_special(&nfo);
        self.view.clear_all();
    }

    /// The widgets applied after the language (`ScintillaEditView.cpp:2153-2172`).
    pub fn finish(mut self, stylers: &Stylers) -> ViewStyles {
        for id in [STYLE_INDENT_GUIDE, STYLE_BRACE_LIGHT, STYLE_BRACE_BAD] {
            if let Some(style) = find_by_id(stylers, id) {
                self.view.set_style(style);
            }
        }
        if let Some(style) = find_by_id(stylers, STYLE_LINE_NUMBER) {
            self.view.set_special(style);
        }
        self.view
    }
}

impl ViewStyles {
    pub fn style(&self, id: u8) -> &ViewStyle {
        &self.styles[usize::from(id)]
    }

    /// The overlay for style `id` (STYLE-VIEW-7).
    pub fn highlight(&self, id: u8) -> Highlight {
        let style = self.style(id);
        let default_bg = self.style(STYLE_DEFAULT).bg;
        Highlight {
            fg: style.fg,
            bg: (style.bg != default_bg).then_some(style.bg),
            bold: style.bold,
            italic: style.italic,
            underline: style.underline,
        }
    }

    /// `ViewStyle::ClearStyles` (`ViewStyle.cxx:467-479`; `Platform::Chrome`,
    /// `PlatCocoa.mm:2288-2290`).
    fn clear_all(&mut self) {
        let default = self.styles[usize::from(STYLE_DEFAULT)].clone();
        for (id, style) in self.styles.iter_mut().enumerate() {
            if id != usize::from(STYLE_DEFAULT) {
                *style = default.clone();
            }
        }
        self.styles[usize::from(STYLE_LINE_NUMBER)].bg = [0xE0, 0xE0, 0xE0];
        let call_tip = &mut self.styles[usize::from(STYLE_CALL_TIP)];
        call_tip.bg = [0xFF, 0xFF, 0xFF];
        call_tip.fg = [0x80, 0x80, 0x80];
    }

    /// `setStyle` (`ScintillaEditView.cpp:896-969`): the global override is off until
    /// `config.xml` is read (STYLE-OVR-1), so it is `setSpecialStyle`.
    fn set_style(&mut self, style: &Style) {
        self.set_special(style);
    }

    /// `setSpecialStyle` (`ScintillaEditView.cpp:863-894`). An ID outside 0-255 changes nothing
    /// (STYLE-VIEW-6).
    fn set_special(&mut self, style: &Style) {
        let Some(target) = u8::try_from(style.id)
            .ok()
            .map(|id| &mut self.styles[usize::from(id)])
        else {
            return;
        };
        if style.colour_style & COLORSTYLE_FOREGROUND != 0 {
            target.fg = scintilla_rgb(style.fg);
        }
        if style.colour_style & COLORSTYLE_BACKGROUND != 0 {
            target.bg = scintilla_rgb(style.bg);
        }
        if let Some(face) = style.font_name.as_deref().filter(|f| !f.is_empty()) {
            target.font = Some(face.to_owned());
        }
        if style.font_style != STYLE_NOT_USED {
            target.bold = style.font_style & FONTSTYLE_BOLD != 0;
            target.italic = style.font_style & FONTSTYLE_ITALIC != 0;
            target.underline = style.font_style & FONTSTYLE_UNDERLINE != 0;
        }
        if style.font_size > 0 {
            target.size = Some(style.font_size);
        }
    }
}

/// `StyleArray::findByID` (`Parameters.h:392-397`) on the widget styles.
fn find_by_id(stylers: &Stylers, id: u8) -> Option<&Style> {
    stylers.widgets.iter().find(|s| s.id == i32::from(id))
}

/// `ColourRGBA::FromIpRGB` (`Geometry.h:222-225`): the low 24 bits of the `COLORREF`, so an
/// unset colour (`0xFFFFFFFF`) is white.
fn scintilla_rgb(colour: Colour) -> [u8; 3] {
    let [r, g, b, _] = colour.0.to_le_bytes();
    [r, g, b]
}

/// The style bytes of `start..start + styles.len()` as runs of one style (STYLE-VIEW-8).
pub fn runs(styles: &[u8], start: usize) -> Vec<(Range<usize>, u8)> {
    let mut runs: Vec<(Range<usize>, u8)> = Vec::new();
    for (offset, &style) in styles.iter().enumerate() {
        let at = start + offset;
        match runs.last_mut() {
            Some((range, last)) if *last == style => range.end = at + 1,
            _ => runs.push((at..at + 1, style)),
        }
    }
    runs
}

#[cfg(test)]
mod tests;
