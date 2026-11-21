//! Expectations from `WordStyleDlg.cpp` (`setVisualFromStyleList` :1198-1354, the `update*`
//! functions :806-912) and `fontSizeStrs` (`NppConstants.h:300`), written by hand.

use super::*;
use crate::formats::langs::LangsFile;
use crate::formats::stylers::{COLORSTYLE_ALL, STYLE_NOT_USED, StylersFile};

fn style(fg: &str, bg: &str, colour_style: i32) -> Style {
    Style {
        id: 5,
        name: "INSTRUCTION WORD".to_owned(),
        fg: Colour::from_attribute(fg),
        bg: Colour::from_attribute(bg),
        colour_style,
        font_name: Some("Monaco".to_owned()),
        font_style: 3,
        font_size: 10,
        nesting: 0,
        keyword_class: Some(0),
        keywords: "mine".to_owned(),
    }
}

fn langs() -> Langs {
    LangsFile::parse(
        b"<NotepadPlus><Languages><Language name=\"cpp\" ext=\"cpp\">\
          <Keywords name=\"instre1\">int char</Keywords><Keywords name=\"type1\">long</Keywords>\
          </Language></Languages></NotepadPlus>",
    )
    .expect("langs parse")
    .langs
}

fn lexer(name: &str) -> LexerStyler {
    StylersFile::parse(
        format!(
            "<NotepadPlus><LexerStyles><LexerType name=\"{name}\" desc=\"\" ext=\"\" />\
             </LexerStyles></NotepadPlus>"
        )
        .as_bytes(),
    )
    .expect("styles parse")
    .stylers
    .lexers
    .remove(0)
}

// STYLE-CONF-1: a colour well shows a colour whose high byte is not 0xFF, its check follows
// colorStyle, and it is enabled only then; the font controls follow the fontName attribute
// (_isFontEnabled); a keyword class shows the language's list and the style's own words.
#[test]
fn the_panel_shows_what_the_style_names() {
    let cpp = lexer("cpp");
    let shown = panel(&style("FF0000", "FFFFFF", 1), Some(&cpp), &langs(), false);
    assert_eq!(
        shown,
        Panel {
            fg: Well {
                colour: Some([0xFF, 0, 0]),
                on: true,
                enabled: true,
            },
            bg: Well {
                colour: Some([0xFF, 0xFF, 0xFF]),
                on: false,
                enabled: true,
            },
            font_enabled: true,
            size: Some(6),
            bold: true,
            italic: true,
            underline: false,
            keywords: Some(Keywords {
                default: "int char".to_owned(),
                user: "mine".to_owned(),
            }),
            global_override: false,
        }
    );
}

// :1260-1271, :1290-1291, :1306-1319, :1323-1342.
#[test]
fn unset_values_disable_their_controls() {
    let mut unset = style("", "", COLORSTYLE_ALL);
    unset.fg = Colour::NOT_SET;
    unset.bg = Colour::NOT_SET;
    unset.font_name = None;
    unset.font_style = STYLE_NOT_USED;
    unset.keyword_class = None;
    let shown = panel(&unset, None, &langs(), false);
    let off = Well {
        colour: None,
        on: false,
        enabled: false,
    };
    assert_eq!((shown.fg, shown.bg), (off.clone(), off));
    assert!(!shown.font_enabled);
    assert_eq!(
        (shown.bold, shown.italic, shown.underline),
        (false, false, false)
    );
    assert_eq!(shown.keywords, None);

    // The list of the style's own class: type1 is slot 2 (LANG-KW-1).
    let mut types = style("000000", "FFFFFF", 3);
    types.keyword_class = Some(2);
    let cpp = lexer("cpp");
    assert_eq!(
        panel(&types, Some(&cpp), &langs(), false)
            .keywords
            .map(|k| k.default),
        Some("long".to_owned())
    );

    // A keyword class of a language langs.xml lacks: getWordList is null, shown as "".
    let html = lexer("html");
    let shown = panel(&style("000000", "FFFFFF", 3), Some(&html), &langs(), false);
    assert_eq!(
        shown.keywords,
        Some(Keywords {
            default: String::new(),
            user: "mine".to_owned(),
        })
    );
}

// :1243-1251: "Selected text colour" keeps its foreground well disabled while
// _selectedTextForegroundSingleColor is off (the default, Parameters.h:943), enabled while on; :1202-1206: the
// "Global override" style shows its own controls.
#[test]
fn two_widgets_have_their_own_rules() {
    let mut selected = style("000000", "C0C0C0", 3);
    selected.name = "Selected text colour".to_owned();
    let shown = panel(&selected, None, &langs(), false);
    assert_eq!(
        shown.fg,
        Well {
            colour: Some([0, 0, 0]),
            on: true,
            enabled: false,
        }
    );
    assert!(shown.bg.enabled);
    assert!(!shown.global_override);
    // With `selectedTextForegroundSingleColor` on, the well is enabled (:214, :1247-1248).
    assert!(panel(&selected, None, &langs(), true).fg.enabled);
    let mut global = style("000000", "FFFFFF", 3);
    global.name = "Global override".to_owned();
    assert!(panel(&global, None, &langs(), false).global_override);
}

// STYLE-CONF-2: the size shown is CB_FINDSTRING from item 1 (a prefix match, case-insensitive,
// that starts after item 1 and wraps) for a size below 100; otherwise the blank item 0.
#[test]
fn the_size_shown_is_the_first_item_it_prefixes() {
    let shown_size = |size: i32| {
        let mut s = style("000000", "FFFFFF", 3);
        s.font_size = size;
        panel(&s, None, &langs(), false).size
    };
    assert_eq!(shown_size(STYLE_NOT_USED), Some(0));
    assert_eq!(shown_size(100), Some(0));
    assert_eq!(shown_size(28), Some(16));
    assert_eq!(shown_size(6), Some(2));
    // "5" is item 1: found only after the search wraps.
    assert_eq!(shown_size(5), Some(1));
    // Prefixes: 1 shows "10", 2 shows "20".
    assert_eq!(shown_size(1), Some(6));
    assert_eq!(shown_size(2), Some(12));
    // Not in the list: nothing selected.
    assert_eq!(shown_size(13), None);
    assert_eq!(shown_size(0), None);
}

// STYLE-CONF-3: updateColour, updateFontSize, updateFontName, updateFontStyleStatus,
// updateExtension and updateUserKeywords (:806-912).
#[test]
fn edits_change_only_what_they_name() {
    let mut s = style("000000", "FFFFFF", 3);
    set_colour(&mut s, true, Colour::from_attribute("FF0000"), false);
    assert_eq!(
        (s.fg, s.colour_style),
        (Colour::from_attribute("FF0000"), 2)
    );
    set_colour(&mut s, false, Colour::from_attribute("00FF00"), true);
    assert_eq!(
        (s.bg, s.colour_style),
        (Colour::from_attribute("00FF00"), 2)
    );
    set_colour(&mut s, true, Colour::from_attribute("FF0000"), true);
    assert_eq!(s.colour_style, 3);

    // Item 0, the blank one, is size 0 (applied as nothing, STYLE-VIEW-2), not STYLE_NOT_USED.
    for (index, size) in [(0, 0), (6, 10), (16, 28)] {
        set_font_size(&mut s, index);
        assert_eq!(s.font_size, size, "{index}");
    }

    set_font_name(&mut s, "Menlo");
    assert_eq!(s.font_name.as_deref(), Some("Menlo"));

    // An unset font style becomes FONTSTYLE_NONE first, even when the box is indeterminate.
    s.font_style = STYLE_NOT_USED;
    set_font_style(&mut s, FontStyle::Underline, None);
    assert_eq!(s.font_style, 0);
    set_font_style(&mut s, FontStyle::Bold, Some(true));
    set_font_style(&mut s, FontStyle::Underline, Some(true));
    assert_eq!(s.font_style, 5);
    set_font_style(&mut s, FontStyle::Bold, Some(false));
    set_font_style(&mut s, FontStyle::Italic, None);
    assert_eq!(s.font_style, 4);

    set_user_keywords(&mut s, "a b\r\nc");
    assert_eq!(s.keywords, "a b\r\nc");

    // WM_GETTEXT into 256 wide characters: at most 255 UTF-16 units are kept.
    let mut cpp = lexer("cpp");
    set_user_ext(&mut cpp, "foo bar");
    assert_eq!(cpp.user_ext, "foo bar");
    set_user_ext(&mut cpp, &"a".repeat(300));
    assert_eq!(cpp.user_ext, "a".repeat(255));
    // A character that would be cut in two is dropped whole (Tessera: no lone surrogate).
    set_user_ext(&mut cpp, &format!("{}\u{1F600}", "a".repeat(254)));
    assert_eq!(cpp.user_ext, "a".repeat(254));
    set_user_ext(&mut cpp, &format!("{}\u{e9}b", "a".repeat(254)));
    assert_eq!(cpp.user_ext, format!("{}\u{e9}", "a".repeat(254)));
}
