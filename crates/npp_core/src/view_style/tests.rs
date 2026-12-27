use super::*;
use crate::formats::langs::{LangType, Langs};
use crate::formats::stylers::{Stylers, StylersFile};
use crate::lexer_setup::{Call, define_doc_type};

const BLACK: [u8; 3] = [0, 0, 0];
const WHITE: [u8; 3] = [0xFF, 0xFF, 0xFF];

fn stylers(xml: &str) -> Stylers {
    StylersFile::parse(xml.as_bytes())
        .expect("the test file parses")
        .stylers
}

/// A styles file with one `cpp` lexer and the given widget styles.
fn file(words: &str, widgets: &str) -> Stylers {
    stylers(&format!(
        "<NotepadPlus><LexerStyles><LexerType name=\"cpp\" desc=\"C++\" ext=\"\">{words}\
         </LexerType></LexerStyles><GlobalStyles>{widgets}</GlobalStyles></NotepadPlus>"
    ))
}

const DEFAULT: &str = "<WidgetStyle name=\"Default Style\" styleID=\"32\" fgColor=\"112233\" \
                       bgColor=\"445566\" fontName=\"Courier New\" fontStyle=\"1\" fontSize=\"10\" />";

/// `defineDocType(lang)` with no `langs.xml`.
fn define(stylers: &Stylers, lang: LangType) -> ViewStyles {
    ViewStyles::from_calls(&define_doc_type(
        lang,
        &Langs::default(),
        stylers,
        None,
        Default::default(),
    ))
}

fn fixture(name: &str) -> Stylers {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/npp")
        .join(name);
    let bytes = std::fs::read(&path).expect("the shipped styles file is a fixture");
    StylersFile::parse(&bytes)
        .expect("the shipped styles file parses")
        .stylers
}

// STYLE-VIEW-1: with no styles, Scintilla's own default (Style.h:48-49) everywhere but the two
// styles ClearStyles sets: 33, the line number (ViewStyle.cxx:474, PlatCocoa.mm:2288-2290), and
// 38, the call tip (Scintilla.h:222, ViewStyle.cxx:477-478). IDs are literals, not the module's
// constants, so a wrong constant fails here.
#[test]
fn blank_file_leaves_scintilla_defaults() {
    let view = define(&Stylers::default(), LangType::Cpp);
    for id in 0..=255u8 {
        let style = view.style(id);
        let (fg, bg) = match id {
            33 => (BLACK, [0xE0, 0xE0, 0xE0]),
            38 => ([0x80, 0x80, 0x80], WHITE),
            _ => (BLACK, WHITE),
        };
        assert_eq!((style.fg, style.bg), (fg, bg), "style {id}");
        assert!(
            !style.bold && !style.italic && !style.underline,
            "style {id}"
        );
        assert_eq!((&style.font, style.size), (&None, None), "style {id}");
    }
}

// STYLE-VIEW-1: Default Style is applied with both colours forced on (ScintillaEditView.cpp:
// 1752-1757), then SCI_STYLECLEARALL copies it to every other style (:1759).
#[test]
fn default_style_is_copied_to_every_style() {
    let forced = DEFAULT.replace("fontSize=", "colorStyle=\"0\" fontSize=");
    let view = define(&file("", &forced), LangType::Cpp);
    let expected = ViewStyle {
        fg: [0x11, 0x22, 0x33],
        bg: [0x44, 0x55, 0x66],
        bold: true,
        italic: false,
        underline: false,
        font: Some("Courier New".to_owned()),
        size: Some(10),
    };
    for id in [0u8, 5, 31, 32, 34, 39, 40, 200, 255] {
        assert_eq!(view.style(id), &expected, "style {id}");
    }
    assert_eq!(view.style(33).bg, [0xE0, 0xE0, 0xE0]);
    assert_eq!(view.style(33).fg, [0x11, 0x22, 0x33]);
    assert_eq!(
        (view.style(38).fg, view.style(38).bg),
        ([0x80, 0x80, 0x80], WHITE)
    );
}

// STYLE-VIEW-2: setSpecialStyle (ScintillaEditView.cpp:863-894), field by field.
#[test]
fn a_style_sets_only_what_it_names() {
    let words = "\
        <WordsStyle name=\"A\" styleID=\"1\" fgColor=\"FF0000\" bgColor=\"00FF00\" />\
        <WordsStyle name=\"B\" styleID=\"2\" fgColor=\"FF0000\" bgColor=\"00FF00\" colorStyle=\"1\" />\
        <WordsStyle name=\"C\" styleID=\"3\" fgColor=\"FF0000\" bgColor=\"00FF00\" colorStyle=\"2\" />\
        <WordsStyle name=\"D\" styleID=\"4\" fgColor=\"FF0000\" bgColor=\"00FF00\" colorStyle=\"0\" />\
        <WordsStyle name=\"E\" styleID=\"5\" fontStyle=\"6\" fontName=\"\" fontSize=\"\" />\
        <WordsStyle name=\"F\" styleID=\"6\" fontStyle=\"0\" fontName=\"Menlo\" fontSize=\"14\" />\
        <WordsStyle name=\"G\" styleID=\"7\" fontSize=\"-3\" colorStyle=\"0\" />";
    let view = define(&file(words, DEFAULT), LangType::Cpp);
    let (dfg, dbg) = ([0x11, 0x22, 0x33], [0x44, 0x55, 0x66]);
    let (red, green) = ([0xFF, 0, 0], [0, 0xFF, 0]);
    let colours = |id: u8| (view.style(id).fg, view.style(id).bg);
    assert_eq!(colours(1), (red, green));
    assert_eq!(colours(2), (red, dbg));
    assert_eq!(colours(3), (dfg, green));
    assert_eq!(colours(4), (dfg, dbg));
    // E: fontStyle 6 is italic and underline, and clears the bold the default gave; an empty
    // face and size leave the default's.
    let e = view.style(5);
    assert_eq!((e.bold, e.italic, e.underline), (false, true, true));
    assert_eq!((e.font.as_deref(), e.size), (Some("Courier New"), Some(10)));
    let f = view.style(6);
    assert_eq!((f.bold, f.italic, f.underline), (false, false, false));
    assert_eq!((f.font.as_deref(), f.size), (Some("Menlo"), Some(14)));
    // G: no fontStyle leaves the default's bold; a size not above 0 is not applied.
    let g = view.style(7);
    assert_eq!((g.bold, g.size), (true, Some(10)));
}

// STYLE-VIEW-2: a colour that is not set is sent as COLORREF 0xFFFFFFFF, and Scintilla keeps its
// low 24 bits (ColourRGBA::FromIpRGB, Geometry.h:222-225): white.
#[test]
fn an_unset_colour_that_is_applied_is_white() {
    let words = "\
        <WordsStyle name=\"A\" styleID=\"1\" />\
        <WordsStyle name=\"B\" styleID=\"2\" fgColor=\"GGGGGG\" bgColor=\"\" />\
        <WordsStyle name=\"C\" styleID=\"3\" fgColor=\"7F102030\" />";
    let view = define(&file(words, DEFAULT), LangType::Cpp);
    assert_eq!((view.style(1).fg, view.style(1).bg), (WHITE, WHITE));
    // "GGGGGG" is −1 (not set, white); "" is 0 (black).
    assert_eq!((view.style(2).fg, view.style(2).bg), (WHITE, BLACK));
    // The high byte is dropped: 0x7F102030 is red 10, green 20, blue 30.
    assert_eq!(view.style(3).fg, [0x10, 0x20, 0x30]);
}

// STYLE-VIEW-3: the styles apply in the order of the calls, a later one replacing an earlier one
// of the same ID; a language with no <LexerType> applies nothing (STYLE-LEX-2). HTML's setup
// applies html's styles, then the embedded JavaScript's (setXmlLexer, :985-991).
#[test]
fn styles_apply_in_order_and_a_missing_lexer_applies_nothing() {
    let xml = format!(
        "<NotepadPlus><LexerStyles>\
         <LexerType name=\"html\" desc=\"HTML\" ext=\"\">\
           <WordsStyle name=\"TAG\" styleID=\"1\" fgColor=\"0000FF\" />\
           <WordsStyle name=\"SHARED\" styleID=\"40\" fgColor=\"0000FF\" />\
         </LexerType>\
         <LexerType name=\"javascript\" desc=\"Embedded JS\" ext=\"\">\
           <WordsStyle name=\"SHARED\" styleID=\"40\" fgColor=\"00FF00\" />\
         </LexerType>\
         </LexerStyles><GlobalStyles>{DEFAULT}</GlobalStyles></NotepadPlus>"
    );
    let stylers = stylers(&xml);
    let view = define(&stylers, LangType::Html);
    assert_eq!(view.style(1).fg, [0, 0, 0xFF]);
    assert_eq!(view.style(40).fg, [0, 0xFF, 0]);
    let shared = |lexer: &str| {
        Call::Style(
            stylers
                .lexer(lexer)
                .and_then(|l| l.style("SHARED"))
                .expect("SHARED")
                .clone(),
        )
    };
    let reversed = ViewStyles::from_calls(&[shared("javascript"), shared("html")]);
    assert_eq!(reversed.style(40).fg, [0, 0, 0xFF]);
    let python = define(&stylers, LangType::Python);
    assert_eq!(python, define(&stylers, LangType::Text));
    assert_eq!(python.style(1).fg, [0x11, 0x22, 0x33]);
}

// STYLE-VIEW-3: a style a setup built applies under its own ID, as setJsLexer's fallback applies
// the embedded JavaScript styles under C++ IDs (ScintillaEditView.cpp:1335-1351, SCE_HJ_DEFAULT 41
// to SCE_C_DEFAULT 0).
#[test]
fn a_built_style_applies_under_its_own_id() {
    let xml = format!(
        "<NotepadPlus><LexerStyles>\
         <LexerType name=\"javascript\" desc=\"Embedded JS\" ext=\"\">\
           <WordsStyle name=\"DEFAULT\" styleID=\"41\" fgColor=\"0000FF\" />\
         </LexerType>\
         </LexerStyles><GlobalStyles>{DEFAULT}</GlobalStyles></NotepadPlus>"
    );
    let stylers = stylers(&xml);
    let mut remapped = stylers
        .lexer("javascript")
        .and_then(|l| l.style("DEFAULT"))
        .expect("the lexer has DEFAULT")
        .clone();
    remapped.id = 0;
    let mut calls = define_doc_type(
        LangType::Text,
        &Langs::default(),
        &stylers,
        None,
        Default::default(),
    );
    calls.push(Call::Style(remapped));
    let view = ViewStyles::from_calls(&calls);
    assert_eq!(view.style(0).fg, [0, 0, 0xFF]);
    assert_eq!(view.style(41).fg, [0x11, 0x22, 0x33]);
}

// STYLE-VIEW-4: after the language, the widgets found by ID (StyleArray::findByID,
// Parameters.h:392-397): indent guide, brace highlight and bad brace through setStyle, the line
// number margin through setSpecialStyle (ScintillaEditView.cpp:2153-2172).
#[test]
fn widgets_by_id_come_after_the_language() {
    let words = "\
        <WordsStyle name=\"X\" styleID=\"34\" fgColor=\"000001\" />\
        <WordsStyle name=\"Y\" styleID=\"36\" fgColor=\"000001\" />";
    let widgets = format!(
        "{DEFAULT}\
         <WidgetStyle name=\"Current line background colour\" styleID=\"0\" bgColor=\"E8E8FF\" />\
         <WidgetStyle name=\"Brace highlight style\" styleID=\"34\" fgColor=\"FF0000\" />\
         <WidgetStyle name=\"Second brace\" styleID=\"34\" fgColor=\"00FF00\" />\
         <WidgetStyle name=\"Bad brace colour\" styleID=\"35\" fgColor=\"800000\" fontStyle=\"2\" />\
         <WidgetStyle name=\"Control\" styleID=\"36\" fgColor=\"0000FF\" />\
         <WidgetStyle name=\"Indent guideline style\" styleID=\"37\" fgColor=\"C0C0C0\" />\
         <WidgetStyle name=\"Line number margin\" styleID=\"33\" fgColor=\"808080\" bgColor=\"E4E4E4\" />"
    );
    let view = define(&file(words, &widgets), LangType::Cpp);
    // The first widget of an ID wins over the lexer's style of that ID.
    assert_eq!(view.style(34).fg, [0xFF, 0, 0]);
    assert_eq!(view.style(35).fg, [0x80, 0, 0]);
    assert!(view.style(35).italic);
    assert_eq!(view.style(37).fg, [0xC0, 0xC0, 0xC0]);
    assert_eq!(
        (view.style(33).fg, view.style(33).bg),
        ([0x80, 0x80, 0x80], [0xE4, 0xE4, 0xE4])
    );
    // Style 36 is not among them: the lexer's value stays. Style 0's widget is a line colour,
    // not a style: style 0 keeps the default.
    assert_eq!(view.style(36).fg, [0, 0, 1]);
    assert_eq!(view.style(0).bg, [0x44, 0x55, 0x66]);
}

// STYLE-VIEW-5: Normal text's ASCII-art language (L_ASCII, ScintillaEditView.cpp:1888-1922).
#[test]
fn nfo_takes_its_default_from_the_nfo_lexer() {
    let nfo = |default: &str| {
        stylers(&format!(
            "<NotepadPlus><LexerStyles><LexerType name=\"nfo\" desc=\"NFO\" ext=\"\">{default}\
             </LexerType></LexerStyles><GlobalStyles>{DEFAULT}</GlobalStyles></NotepadPlus>"
        ))
    };
    // A DEFAULT with no face: Lucida Console at 10, its colours, and the bold of Default Style
    // kept because the font style is not set.
    let view = define(
        &nfo(
            "<WordsStyle name=\"DEFAULT\" styleID=\"0\" fgColor=\"AABBCC\" bgColor=\"010203\" fontName=\"\" \
         fontStyle=\"2\" fontSize=\"20\" />",
        ),
        LangType::Ascii,
    );
    for id in [0u8, 32, 100] {
        let style = view.style(id);
        assert_eq!(
            (style.fg, style.bg),
            ([0xAA, 0xBB, 0xCC], [1, 2, 3]),
            "{id}"
        );
        assert_eq!(
            (style.font.as_deref(), style.size),
            (Some("Lucida Console"), Some(10))
        );
        assert_eq!((style.bold, style.italic), (true, false), "{id}");
    }
    // A DEFAULT with a face brings its size and font style, and its colorStyle.
    let view = define(
        &nfo(
            "<WordsStyle name=\"DEFAULT\" styleID=\"0\" fgColor=\"AABBCC\" bgColor=\"010203\" \
         colorStyle=\"1\" fontName=\"Monaco\" fontStyle=\"2\" fontSize=\"20\" />",
        ),
        LangType::Ascii,
    );
    let style = view.style(7);
    assert_eq!(
        (style.fg, style.bg),
        ([0xAA, 0xBB, 0xCC], [0x44, 0x55, 0x66])
    );
    assert_eq!(
        (style.font.as_deref(), style.size),
        (Some("Monaco"), Some(20))
    );
    assert_eq!((style.bold, style.italic), (false, true));
    // No nfo lexer: the style is all unset colours, sent anyway: white on white.
    let view = define(&file("", DEFAULT), LangType::Ascii);
    assert_eq!((view.style(3).fg, view.style(3).bg), (WHITE, WHITE));
    assert_eq!(view.style(3).font.as_deref(), Some("Lucida Console"));
}

// STYLE-VIEW-6 (Tessera deviation): an ID outside 0-255 is not a Lexilla style byte; it changes
// nothing, where Scintilla would grow its style table (ViewStyle.cxx:457-461).
#[test]
fn ids_outside_a_byte_change_nothing() {
    let words = "\
        <WordsStyle name=\"A\" styleID=\"256\" fgColor=\"FF0000\" />\
        <WordsStyle name=\"B\" styleID=\"-2\" fgColor=\"FF0000\" />\
        <WordsStyle name=\"C\" styleID=\"2147483647\" fgColor=\"FF0000\" />";
    let with = define(&file(words, DEFAULT), LangType::Cpp);
    let without = define(&file("", DEFAULT), LangType::Cpp);
    assert_eq!(with, without);
}

// STYLE-VIEW-7: the overlay carries a background only where it differs from Default Style's
// (plan decision, 2026-11-16).
#[test]
fn highlight_has_a_background_only_where_it_differs() {
    let words = "\
        <WordsStyle name=\"A\" styleID=\"1\" fgColor=\"FF0000\" bgColor=\"445566\" fontStyle=\"5\" />\
        <WordsStyle name=\"B\" styleID=\"2\" fgColor=\"FF0000\" bgColor=\"FFFF00\" />";
    let view = define(&file(words, DEFAULT), LangType::Cpp);
    assert_eq!(
        view.highlight(1),
        Highlight {
            fg: [0xFF, 0, 0],
            bg: None,
            bold: true,
            italic: false,
            underline: true,
        }
    );
    assert_eq!(view.highlight(2).bg, Some([0xFF, 0xFF, 0]));
    assert!(view.highlight(2).bold);
}

// STYLE-VIEW-8: style bytes become runs of one style.
#[test]
fn runs_join_equal_neighbours() {
    assert_eq!(runs(&[], 7), vec![]);
    assert_eq!(runs(&[3], 7), vec![(7..8, 3)]);
    assert_eq!(
        runs(&[0, 0, 5, 5, 5, 0, 9], 100),
        vec![(100..102, 0), (102..105, 5), (105..106, 0), (106..107, 9)]
    );
}

// The shipped files, values read by hand from stylers.model.xml:1980-1991 and the cpp lexer, and
// from themes/DarkModeDefault.xml:1985-1996.
#[test]
fn shipped_cpp_light_and_dark() {
    let light = define(&fixture("stylers.model.xml"), LangType::Cpp);
    let word = light.style(5);
    assert_eq!((word.fg, word.bg, word.bold), ([0, 0, 0xFF], WHITE, true));
    assert_eq!(light.style(4).fg, [0xFF, 0x80, 0]);
    assert_eq!(light.style(9).fg, [0x80, 0x40, 0]);
    assert_eq!(
        (light.style(32).font.as_deref(), light.style(32).size),
        (Some("Courier New"), Some(10))
    );
    assert_eq!(light.style(34).fg, [0xFF, 0, 0]);
    assert_eq!(light.style(33).bg, [0xE4, 0xE4, 0xE4]);
    assert_eq!(light.highlight(5).bg, None);

    let dark = define(&fixture("themes/DarkModeDefault.xml"), LangType::Cpp);
    let word = dark.style(5);
    assert_eq!(
        (word.fg, word.bg, word.bold),
        ([0xDF, 0xC4, 0x7D], [0x3F, 0x3F, 0x3F], true)
    );
    assert!(dark.style(16).bold);
    assert_eq!(dark.style(32).font.as_deref(), Some("Consolas"));
    assert_eq!(dark.style(34).fg, [0xF0, 0xF9, 0xF9]);
    assert_eq!(dark.style(33).bg, [0x0C, 0x0C, 0x0C]);
    assert_eq!(dark.highlight(5).bg, None);
}

/// `EDGE_BACKGROUND`: the text from the edge column on, tabs reaching their stops.
#[test]
fn edge_start_counts_columns_and_tab_stops() {
    assert_eq!(edge_start("abcdef", 4, 4), Some(4));
    assert_eq!(edge_start("abcd", 4, 4), None, "ends at the edge");
    assert_eq!(
        edge_start("a\tbc", 4, 4),
        Some(2),
        "the tab reaches column 4"
    );
    assert_eq!(
        edge_start("a\tbc", 3, 4),
        Some(1),
        "a tab across the edge takes it"
    );
    assert_eq!(
        edge_start("éé xyz", 2, 4),
        Some(4),
        "columns are characters"
    );
}
