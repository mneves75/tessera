//! File › Print... and Print Now (docs/spec/06-commands.md, FILE-PRINT-1): the text
//! `Notepad_plus::filePrint` and `Printer::doPrint` print and the settings `doPrint` reads
//! (`Notepad_plus.cpp:2574-2583`, `ScintillaComponent/Printer.cpp` at v8.9.9).

use std::ops::Range;

use crate::formats::config::Config;

/// What one print job prints, as built by [`printed`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Printed {
    /// The printed text, `\n` breaks.
    pub text: String,
    /// Where a page must start: byte offsets into `text`, each at a line start, ascending.
    pub breaks: Vec<usize>,
    /// The pieces of `text` copied from the document: the piece's range in `text` and where it
    /// starts in the document, for its styles.
    pub pieces: Vec<(Range<usize>, usize)>,
    /// The line numbers' ranges in `text`, printed in the line-number style (`STYLE_LINENUMBER`).
    pub numbers: Vec<Range<usize>>,
    /// The `␌` that stand for form feeds when they break no page: three bytes in `text` for
    /// the document's one, so no piece holds them.
    pub symbols: Vec<Range<usize>>,
}

/// What one print job prints: `text` is the document with `\n` breaks, `selection` its main
/// selection as byte offsets in either order.
///
/// Print... with a non-empty selection prints only the selection (`PD_SELECTION`,
/// `Printer.cpp:59`, 200-219); Print Now takes the printer's defaults (`PD_RETURNDEFAULT`, 64) and
/// prints the whole document. With `line_numbers`, each printed line starts with its document line
/// number, right-aligned to the widest one printed, as the line-number margin prints when it is
/// shown and `lineNumber` is set (325-328).
///
/// With `form_feed` (`formFeedPageBreak`, 410-435) each form feed ends its page and is not
/// printed: what follows it starts the next page, on a line of its own, with no number of its
/// own. A form feed at the start of what is printed, or right after another, starts no page.
/// Without it a form feed prints as Scintilla shows the control character, here `␌`.
pub fn printed(
    text: &str,
    selection: (usize, usize),
    show_dialog: bool,
    line_numbers: bool,
    form_feed: bool,
) -> Printed {
    let floor = |at: usize| {
        let mut at = at.min(text.len());
        while !text.is_char_boundary(at) {
            at -= 1;
        }
        at
    };
    let (start, end) = (
        floor(selection.0.min(selection.1)),
        floor(selection.0.max(selection.1)),
    );
    let (start, end) = if show_dialog && start != end {
        (start, end)
    } else {
        (0, text.len())
    };
    let body = &text[start..end];
    let first = text[..start].matches('\n').count() + 1;
    let width = (first + body.matches('\n').count()).to_string().len();
    let mut out = Printed::default();
    let mut at = start;
    for (index, line) in body.split('\n').enumerate() {
        if index > 0 {
            out.text.push('\n');
        }
        let pieces: Vec<&str> = if form_feed {
            line.split('\u{c}').collect()
        } else {
            vec![line]
        };
        for (part, piece) in pieces.iter().enumerate() {
            if part > 0 {
                // The form feed ends the page: a piece after text on its line goes on a line of
                // its own, and the next page starts with it.
                if !out.text.is_empty() && !out.text.ends_with('\n') {
                    out.text.push('\n');
                }
                at += 1;
                if !out.text.is_empty() && out.breaks.last() != Some(&out.text.len()) {
                    out.breaks.push(out.text.len());
                }
            }
            if line_numbers {
                let number = if part == 0 {
                    format!("{:>width$}", first + index)
                } else {
                    " ".repeat(width)
                };
                let from = out.text.len();
                out.text.push_str(&number);
                out.numbers.push(from..out.text.len());
                out.text.push_str("  ");
            }
            // Each piece is the document's bytes as they are, so a style's offsets map through it
            // one to one; a form feed's symbol sits between pieces.
            for (index, segment) in piece.split('\u{c}').enumerate() {
                if index > 0 {
                    let from = out.text.len();
                    out.text.push('\u{240c}');
                    out.symbols.push(from..out.text.len());
                    at += 1;
                }
                if !segment.is_empty() {
                    let from = out.text.len();
                    out.text.push_str(segment);
                    out.pieces.push((from..out.text.len(), at));
                }
                at += segment.len();
            }
        }
        at += 1;
    }
    out
}

/// `printOption` (`SCI_SETPRINTCOLOURMODE`, `Printer.cpp:333`; `EditView.cxx:2736-2753`): how the
/// document's style colours print. config.xml holds 0 to 3 (`Parameters.cpp:6721`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColourMode {
    /// `SC_PRINT_NORMAL`: the screen's colours.
    Normal,
    /// `SC_PRINT_INVERTLIGHT`: each colour's lightness inverted.
    InvertLight,
    /// `SC_PRINT_BLACKONWHITE`.
    BlackOnWhite,
    /// `SC_PRINT_COLOURONWHITE`, the default: the screen's text colours on white.
    ColourOnWhite,
}

/// Scintilla's `InvertedLight` (`EditView.cxx:2114-2126`).
pub fn inverted_light([r, g, b]: [u8; 3]) -> [u8; 3] {
    let (r, g, b) = (u32::from(r), u32::from(g), u32::from(b));
    let light = (r + g + b) / 3;
    if light == 0 {
        return [0xff; 3];
    }
    let inverse = 0xff - light;
    let channel = |c: u32| u8::try_from((c * inverse / light).min(0xff)).unwrap_or(0xff);
    [channel(r), channel(g), channel(b)]
}

impl ColourMode {
    /// A style's foreground and background on paper (`EditView.cxx:2736-2749`). The line-number
    /// style's background is always white in these modes (2750-2753): pass `line_number`.
    pub fn paint(self, fore: [u8; 3], back: [u8; 3], line_number: bool) -> ([u8; 3], [u8; 3]) {
        const WHITE: [u8; 3] = [0xff; 3];
        let (fore, back) = match self {
            ColourMode::Normal => (fore, back),
            ColourMode::InvertLight => (inverted_light(fore), inverted_light(back)),
            ColourMode::BlackOnWhite => ([0; 3], WHITE),
            ColourMode::ColourOnWhite => (fore, WHITE),
        };
        (fore, if line_number { WHITE } else { back })
    }
}

/// The header's or the footer's font (`Printer.cpp:131-168`): Arial unless named, 9 points
/// unless sized, bold and italic from the style bits (`FONTSTYLE_BOLD` 1, `FONTSTYLE_ITALIC` 2,
/// `NppConstants.h:305-306`).
#[derive(Debug, Clone, PartialEq)]
pub struct PartFont {
    pub name: String,
    pub size: f64,
    pub bold: bool,
    pub italic: bool,
}

impl PartFont {
    fn new(name: &str, style: i64, size: i64) -> PartFont {
        PartFont {
            name: if name.is_empty() { "Arial" } else { name }.to_owned(),
            size: if size == 0 { 9.0 } else { size as f64 },
            bold: style & 1 != 0,
            italic: style & 2 != 0,
        }
    }
}

/// config.xml's `<GUIConfig name="Print">` options other than the header and footer texts
/// (`Parameters.cpp:6714-6743`).
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    /// `lineNumber`: line numbers print while the line-number margin shows.
    pub line_numbers: bool,
    /// `formFeedPageBreak`.
    pub form_feed: bool,
    /// `printOption`.
    pub colour: ColourMode,
    pub header_font: PartFont,
    pub footer_font: PartFont,
    /// `margeLeft`, `margeTop`, `margeRight`, `margeBottom` in millimetres.
    pub margins: [i64; 4],
}

/// `strtol`'s reading of `raw`: optional spaces and sign, then digits; 0 without any.
fn leading_int(raw: &str) -> i64 {
    let raw = raw.trim_start();
    let (sign, digits) = match raw.as_bytes().first() {
        Some(b'-') => (-1, &raw[1..]),
        Some(b'+') => (1, &raw[1..]),
        _ => (1, raw),
    };
    let end = digits
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(digits.len());
    digits[..end].parse::<i64>().map_or(0, |value| sign * value)
}

impl Default for Settings {
    fn default() -> Self {
        Settings::from_config(&Config::default())
    }
}

impl Settings {
    pub fn from_config(config: &Config) -> Settings {
        let attr = |name: &str| config.value("Print", Some(name));
        // `getBoolAttribute`: only "yes" and "no" change the default.
        let flag = |name: &str, default: bool| match attr(name) {
            Some("yes") => true,
            Some("no") => false,
            _ => default,
        };
        // `NppXml::intAttribute` (pugixml's `as_int`): an absent value is `default`, any other
        // its leading integer, 0 when it has none.
        let int = |name: &str, default: i64| attr(name).map_or(default, leading_int);
        // `getRangeDefaultAttribute` between SC_PRINT_NORMAL and SC_PRINT_COLOURONWHITE.
        let colour = match int("printOption", 3) {
            0 => ColourMode::Normal,
            1 => ColourMode::InvertLight,
            2 => ColourMode::BlackOnWhite,
            _ => ColourMode::ColourOnWhite,
        };
        let int = |name: &str| int(name, 0);
        Settings {
            line_numbers: flag("lineNumber", true),
            form_feed: flag("formFeedPageBreak", false),
            colour,
            header_font: PartFont::new(
                attr("headerFontName").unwrap_or_default(),
                int("headerFontStyle"),
                int("headerFontSize"),
            ),
            footer_font: PartFont::new(
                attr("footerFontName").unwrap_or_default(),
                int("footerFontStyle"),
                int("footerFontSize"),
            ),
            margins: [
                int("margeLeft"),
                int("margeTop"),
                int("margeRight"),
                int("margeBottom"),
            ],
        }
    }

    /// The text's margins in points, left, top, right, bottom (`Printer.cpp:105-122`, 170-174,
    /// 231-234): the printer's unprintable `physical` margins, or the user's margins where any is
    /// set and wider, then `band` (one and a half lines of the footer's font) in from each side,
    /// where the header and footer print.
    pub fn text_margins(&self, physical: [f64; 4], band: f64) -> [f64; 4] {
        let user = self.margins.iter().any(|&mm| mm != 0);
        let mut margins = physical;
        if user {
            for (margin, &mm) in margins.iter_mut().zip(&self.margins) {
                *margin = margin.max(mm as f64 * 72.0 / 25.4);
            }
        }
        margins.map(|margin| margin + band)
    }
}

/// The page variable, replaced on each page (`Printer.cpp:330`).
pub const PAGE_VAR: &str = "$(CURRENT_PRINTING_PAGE)";

/// Each header or footer part holds at most 255 UTF-16 units (`headerSize`, `Printer.cpp:236`).
const PART_UNITS: usize = 256;

/// The local time's texts the date variables stand for: `GetDateFormat` short and long, and
/// `GetTimeFormat` without seconds (`Printer.cpp:254-258`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Moment {
    pub short_date: String,
    pub long_date: String,
    pub time: String,
}

/// A header or footer part from `config.xml`'s `<GUIConfig name="Print">` as the page shows it,
/// before the page number (`Printer.cpp:260-320`): empty stays empty; the first `$(SHORT_DATE)`,
/// `$(LONG_DATE)` and `$(TIME)` are replaced once each (`replaceStr`, 24-30), then the Run
/// dialog's variables are expanded into 256 units (`expandNppEnvironmentStrs`).
pub fn expand_part(
    part: &str,
    moment: &Moment,
    value: impl FnMut(crate::run::Var) -> String,
) -> String {
    if part.is_empty() {
        return String::new();
    }
    let mut part = part.to_owned();
    for (var, text) in [
        ("$(SHORT_DATE)", &moment.short_date),
        ("$(LONG_DATE)", &moment.long_date),
        ("$(TIME)", &moment.time),
    ] {
        part = part.replacen(var, text, 1);
    }
    crate::run::expand_vars(&part, PART_UNITS, value)
}

/// `part` on page `page`: its first [`PAGE_VAR`] is the page number (`Printer.cpp:352-356`).
pub fn on_page(part: &str, page: usize) -> String {
    part.replacen(PAGE_VAR, &page.to_string(), 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_of(text: &str, selection: (usize, usize), dialog: bool, numbers: bool) -> String {
        printed(text, selection, dialog, numbers, false).text
    }

    #[test]
    fn print_now_prints_the_whole_document() {
        assert_eq!(text_of("a\nb", (0, 1), false, false), "a\nb");
        assert_eq!(text_of("a\nb", (2, 2), true, false), "a\nb");
    }

    #[test]
    fn print_dialog_prints_the_selection() {
        assert_eq!(text_of("abc\ndef", (5, 1), true, false), "bc\nd");
        // Offsets past the end stop at it (Printer.cpp:215-216).
        assert_eq!(text_of("abc", (1, 99), true, false), "bc");
    }

    #[test]
    fn line_numbers_are_the_documents() {
        let text = (1..=10)
            .map(|n| format!("l{n}"))
            .collect::<Vec<_>>()
            .join("\n");
        let all = text_of(&text, (0, 0), false, true);
        assert!(all.starts_with(" 1  l1\n 2  l2\n"), "{all}");
        assert!(all.ends_with("\n10  l10"), "{all}");
        // A selection from line 9 numbers from 9.
        let from = text.find("l9").expect("l9") + 1;
        assert_eq!(
            text_of(&text, (from, text.len()), true, true),
            " 9  9\n10  l10"
        );
        assert_eq!(text_of("", (0, 0), false, true), "1  ");
    }

    /// Each piece keeps where it came from, so its styles print with it; numbers are their own.
    #[test]
    fn pieces_and_numbers_map_back_to_the_document() {
        let out = printed("ab\ncd", (0, 0), false, true, false);
        assert_eq!(out.text, "1  ab\n2  cd");
        assert_eq!(out.pieces, [(3..5, 0), (9..11, 3)]);
        assert_eq!(out.numbers, [0..1, 6..7]);
        assert!(out.breaks.is_empty());
    }

    /// `formFeedPageBreak` (Printer.cpp:410-435): each form feed ends its page and is not
    /// printed; off, it prints as its symbol.
    #[test]
    fn form_feeds_break_pages_when_asked() {
        let out = printed("a\n\u{c}b\nc\u{c}d\u{c}\u{c}e", (0, 0), false, false, true);
        assert_eq!(out.text, "a\nb\nc\nd\ne");
        assert_eq!(out.breaks, [2, 6, 8]);
        assert_eq!(
            out.pieces,
            [(0..1, 0), (2..3, 3), (4..5, 5), (6..7, 7), (8..9, 10)]
        );
        let numbered = printed("a\u{c}b\nc", (0, 0), false, true, true);
        assert_eq!(numbered.text, "1  a\n   b\n2  c");
        assert_eq!(numbered.breaks, [5]);
        assert_eq!(numbered.pieces, [(3..4, 0), (8..9, 2), (13..14, 4)]);
        assert_eq!(
            printed("\u{c}a", (0, 0), false, false, true).breaks,
            Vec::<usize>::new()
        );
        let off = printed("a\u{c}éb", (0, 0), false, false, false);
        assert_eq!(off.text, "a\u{240c}éb");
        assert!(off.breaks.is_empty());
        // The symbol is no piece: each piece's bytes are the document's at its source.
        assert_eq!(off.pieces, [(0..1, 0), (4..7, 2)]);
        assert_eq!(off.symbols, vec![1..4]);
    }

    /// `printOption` (EditView.cxx:2114-2126, 2736-2753).
    #[test]
    fn colour_modes_paint_as_scintilla_prints() {
        let (fore, back) = ([0x80, 0x00, 0x40], [0x10, 0x20, 0x30]);
        assert_eq!(ColourMode::Normal.paint(fore, back, false), (fore, back));
        assert_eq!(
            ColourMode::Normal.paint(fore, back, true),
            (fore, [0xff; 3])
        );
        assert_eq!(
            ColourMode::BlackOnWhite.paint(fore, back, false),
            ([0; 3], [0xff; 3])
        );
        assert_eq!(
            ColourMode::ColourOnWhite.paint(fore, back, false),
            (fore, [0xff; 3])
        );
        assert_eq!(inverted_light([0, 0, 0]), [0xff; 3]);
        assert_eq!(inverted_light([0xff; 3]), [0; 3]);
        // l = 64, il = 191: each channel times 191/64, at most 255.
        assert_eq!(inverted_light([0x80, 0x00, 0x40]), [0xff, 0x00, 0xbf]);
        assert_eq!(
            ColourMode::InvertLight.paint(fore, back, false),
            (inverted_light(fore), inverted_light(back))
        );
    }

    /// Parameters.cpp:6714-6743 and Printer.cpp:105-174.
    #[test]
    fn settings_read_config_xml_as_notepad_plus_plus_does() {
        let defaults = Settings::default();
        assert!(defaults.line_numbers && !defaults.form_feed);
        assert_eq!(defaults.colour, ColourMode::ColourOnWhite);
        assert_eq!(
            defaults.header_font,
            PartFont {
                name: "Arial".into(),
                size: 9.0,
                bold: false,
                italic: false
            }
        );
        assert_eq!(
            defaults.text_margins([10.0, 20.0, 30.0, 40.0], 5.0),
            [15.0, 25.0, 35.0, 45.0]
        );
        let mut config = Config::default();
        for (attr, raw) in [
            ("lineNumber", "no"),
            ("formFeedPageBreak", "yes"),
            ("printOption", "2"),
            ("headerFontName", "Menlo"),
            ("headerFontStyle", "3"),
            ("headerFontSize", "14"),
            ("footerFontStyle", "2"),
            ("margeLeft", "25"),
        ] {
            config.set("Print", Some(attr), raw);
        }
        let settings = Settings::from_config(&config);
        assert!(!settings.line_numbers && settings.form_feed);
        assert_eq!(settings.colour, ColourMode::BlackOnWhite);
        assert_eq!(
            settings.header_font,
            PartFont {
                name: "Menlo".into(),
                size: 14.0,
                bold: true,
                italic: true
            }
        );
        assert_eq!(
            settings.footer_font,
            PartFont {
                name: "Arial".into(),
                size: 9.0,
                bold: false,
                italic: true
            }
        );
        assert_eq!(settings.margins, [25, 0, 0, 0]);
        // 25 mm is 70.87 points; the other sides keep the printer's.
        let margins = settings.text_margins([10.0, 20.0, 30.0, 40.0], 0.0);
        assert!((margins[0] - 25.0 * 72.0 / 25.4).abs() < 1e-9);
        assert_eq!(margins[1..], [20.0, 30.0, 40.0]);
        assert_eq!(leading_int(" 12mm"), 12);
        assert_eq!(leading_int("-3"), -3);
    }

    /// Header and footer parts expand the date variables once each, then the Run variables, and
    /// the page variable once per page (`Printer.cpp:24-30`, 260-320, 352-356).
    #[test]
    fn parts_expand_as_do_print_does() {
        let moment = Moment {
            short_date: "1/2/26".into(),
            long_date: "Friday".into(),
            time: "10:30".into(),
        };
        let value = |var: crate::run::Var| match var {
            crate::run::Var::FileName => "a.txt".to_owned(),
            _ => String::new(),
        };
        assert_eq!(expand_part("", &moment, value), "");
        assert_eq!(
            expand_part("$(FILE_NAME) $(SHORT_DATE) $(TIME) $(TIME)", &moment, value),
            "a.txt 1/2/26 10:30 $(TIME)"
        );
        assert_eq!(
            expand_part("$(LONG_DATE) p. $(CURRENT_PRINTING_PAGE)", &moment, value),
            "Friday p. $(CURRENT_PRINTING_PAGE)"
        );
        assert_eq!(
            on_page("p. $(CURRENT_PRINTING_PAGE) $(CURRENT_PRINTING_PAGE)", 3),
            "p. 3 $(CURRENT_PRINTING_PAGE)"
        );
        assert_eq!(expand_part(&"x".repeat(300), &moment, value).len(), 255);
    }
}
