//! What a view's 256 Scintilla styles hold once `ScintillaEditView::defineDocType` has applied a
//! language's styles, and the overlay Tessera paints from them (chapter
//! `docs/spec/02-formats/stylers.md`, STYLE-VIEW-1..8). Which styles a language's setup applies,
//! and in which order, is [`crate::lexer_setup`]'s.

use std::ops::Range;

use crate::formats::stylers::{Colour, STYLE_NOT_USED, Style};
use crate::lexer_setup::Call;

pub const STYLE_DEFAULT: u8 = 32;
pub const STYLE_LINE_NUMBER: u8 = 33;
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

impl ViewStyles {
    /// The styles a view holds after the `Style` and `ClearAll` calls of a setup
    /// ([`crate::lexer_setup::define_doc_type`]), from Scintilla's own (STYLE-VIEW-1..5). The other
    /// calls are the lexer's.
    pub fn from_calls(calls: &[Call]) -> ViewStyles {
        let mut view = ViewStyles {
            styles: vec![SCINTILLA_STYLE; 256],
        };
        for call in calls {
            match call {
                Call::Style(style) => view.set_special(style),
                Call::ClearAll => view.clear_all(),
                _ => {}
            }
        }
        view
    }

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

/// `EDGE_BACKGROUND` (`NppBigSwitch.cpp:3919-3926`): where on `line` (no line break) Scintilla
/// starts the edge colour, `Document::FindColumn` (`scintilla/src/Document.cxx:1886-1906`): the
/// character at `column`, or a tab that crosses it, each character one column and a tab reaching
/// the next multiple of `tab`. None when the line ends first.
pub fn edge_start(line: &str, column: usize, tab: usize) -> Option<usize> {
    let tab = tab.max(1);
    let mut at = 0;
    for (offset, c) in line.char_indices() {
        if at >= column {
            return Some(offset);
        }
        if c == '\t' {
            at = (at / tab + 1) * tab;
            if at > column {
                return Some(offset);
            }
        } else {
            at += 1;
        }
    }
    None
}

#[cfg(test)]
mod tests;
