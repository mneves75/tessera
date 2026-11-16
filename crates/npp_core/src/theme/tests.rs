//! Expectations from `performGlobalStyles` (`ScintillaEditView.cpp:3173-3381`), `colors.h`,
//! `ThemeSwitcher` (`Parameters.h:1262-1329`) and the start-up scan (`Notepad_plus_Window.cpp:
//! 229-275`), and from the shipped files, written by hand.

use super::*;
use crate::formats::stylers::StylersFile;

fn stylers(widgets: &str) -> Stylers {
    StylersFile::parse(
        format!("<NotepadPlus><LexerStyles /><GlobalStyles>{widgets}</GlobalStyles></NotepadPlus>")
            .as_bytes(),
    )
    .expect("the styles parse")
    .stylers
}

fn fixture(name: &str) -> Stylers {
    let path = format!("{}/tests/fixtures/npp/{name}", env!("CARGO_MANIFEST_DIR"));
    StylersFile::parse(&std::fs::read(&path).expect("fixture"))
        .expect("fixture parses")
        .stylers
}

fn paths(names: &[&str]) -> Vec<PathBuf> {
    names.iter().map(PathBuf::from).collect()
}

// STYLE-GLOBAL-1: no widget leaves performGlobalStyles' initial colours (colors.h:35-39: grey
// 808080, black, liteGrey C0C0C0). The caret line is set only from its widget.
#[test]
fn missing_widgets_keep_the_initial_colours() {
    assert_eq!(
        global_colours(&Stylers::default()),
        GlobalColours {
            caret_line: None,
            selection_back: [0x80, 0x80, 0x80],
            selection_fore: None,
            caret: [0, 0, 0],
            edge: [0xC0, 0xC0, 0xC0],
            whitespace: [0, 0, 0],
        }
    );
}

// STYLE-GLOBAL-4: the current line and the selection take the widget's background; the caret, the
// edge and white space take its foreground. The selection foreground is sent only with
// _selectedTextForegroundSingleColor, off by default (Parameters.h:943). The first widget of a
// name wins (StyleArray::findByName, Parameters.h:399-404).
#[test]
fn widgets_give_background_or_foreground() {
    let view = global_colours(&stylers(
        "<WidgetStyle name=\"Current line background colour\" styleID=\"0\" fgColor=\"010101\" bgColor=\"E8E8FF\" />\
         <WidgetStyle name=\"Current line background colour\" styleID=\"0\" bgColor=\"000000\" />\
         <WidgetStyle name=\"Selected text colour\" styleID=\"0\" fgColor=\"123456\" bgColor=\"ABCDEF\" />\
         <WidgetStyle name=\"Caret colour\" styleID=\"0\" fgColor=\"8000FF\" bgColor=\"020202\" />\
         <WidgetStyle name=\"Edge colour\" styleID=\"0\" fgColor=\"80FFFF\" bgColor=\"030303\" />\
         <WidgetStyle name=\"White space symbol\" styleID=\"0\" fgColor=\"FFB56A\" bgColor=\"040404\" />",
    ));
    assert_eq!(
        view,
        GlobalColours {
            caret_line: Some([0xE8, 0xE8, 0xFF]),
            selection_back: [0xAB, 0xCD, 0xEF],
            selection_fore: None,
            caret: [0x80, 0x00, 0xFF],
            edge: [0x80, 0xFF, 0xFF],
            whitespace: [0xFF, 0xB5, 0x6A],
        }
    );
}

// A widget that omits the attribute sends STYLE_NOT_USED as its colour: an element colour is sent
// `| 0xFF000000` (ScintillaEditView.h:696) and the edge and white-space colours through
// ColourRGBA::FromIpRGB (Geometry.h:222-225); both keep the low 24 bits, so it is white.
#[test]
fn an_omitted_colour_is_white() {
    let view = global_colours(&stylers(
        "<WidgetStyle name=\"Current line background colour\" styleID=\"0\" fgColor=\"010101\" />\
         <WidgetStyle name=\"Caret colour\" styleID=\"0\" bgColor=\"020202\" />\
         <WidgetStyle name=\"Edge colour\" styleID=\"0\" />",
    ));
    assert_eq!(view.caret_line, Some([0xFF, 0xFF, 0xFF]));
    assert_eq!(view.caret, [0xFF, 0xFF, 0xFF]);
    assert_eq!(view.edge, [0xFF, 0xFF, 0xFF]);
}

// The shipped files (stylers.model.xml:1984-2001, DarkModeDefault.xml:1989-2006).
#[test]
fn shipped_light_and_dark() {
    let light = global_colours(&fixture("stylers.model.xml"));
    assert_eq!(
        light,
        GlobalColours {
            caret_line: Some([0xE8, 0xE8, 0xFF]),
            selection_back: [0xC0, 0xC0, 0xC0],
            selection_fore: None,
            caret: [0x80, 0x00, 0xFF],
            edge: [0x80, 0xFF, 0xFF],
            whitespace: [0xFF, 0xB5, 0x6A],
        }
    );
    let dark = global_colours(&fixture("themes/DarkModeDefault.xml"));
    assert_eq!(
        dark,
        GlobalColours {
            caret_line: Some([0x10, 0x10, 0x10]),
            selection_back: [0x58, 0x58, 0x58],
            selection_fore: None,
            caret: [0x8F, 0xAF, 0x9F],
            edge: [0x4F, 0x5F, 0x5F],
            whitespace: [0x5F, 0x5F, 0x5F],
        }
    );
}

// STYLE-THEME-1: getThemeFromXmlFileName (Parameters.cpp:902-909) is the file name without the
// extension PathFindExtension finds (LANG-EXT-1).
#[test]
fn a_theme_is_named_by_its_file() {
    assert_eq!(theme_name(Path::new("/a/themes/Bespin.xml")), "Bespin");
    assert_eq!(
        theme_name(Path::new("/a/themes/Deep Black.xml")),
        "Deep Black"
    );
    assert_eq!(theme_name(Path::new("/a/themes/my.theme.xml")), "my.theme");
    // A space after the last dot: no extension.
    assert_eq!(theme_name(Path::new("/a/themes/v1.0 dark")), "v1.0 dark");
    assert_eq!(theme_name(Path::new("/a/themes/noext")), "noext");
    assert_eq!(theme_name(Path::new("")), "");
}

// STYLE-THEME-2: the default first, every user theme (no check for a repeated name), then each
// installed theme whose name is new, with its save path in the user folder; a user theme of the
// same name hides the installed one. With no separate user folder (user path = install path),
// only the installed themes, with no save path.
#[test]
fn the_list_puts_user_themes_before_installed_ones() {
    let user = paths(&[
        "/u/themes/Bespin.xml",
        "/u/themes/Mine.xml",
        "/u/themes/Mine.XML",
    ]);
    let installed = paths(&["/app/themes/Bespin.xml", "/app/themes/Zenburn.xml"]);
    let list = theme_list(
        Path::new("/u/stylers.xml"),
        Some((Path::new("/u/themes"), &user)),
        &installed,
    );
    let theme = |name: &str, path: &str, save: Option<&str>| Theme {
        name: name.to_owned(),
        path: PathBuf::from(path),
        save_path: save.map(PathBuf::from),
    };
    assert_eq!(
        list,
        [
            theme("Default (stylers.xml)", "/u/stylers.xml", None),
            theme("Bespin", "/u/themes/Bespin.xml", None),
            theme("Mine", "/u/themes/Mine.xml", None),
            theme("Mine", "/u/themes/Mine.XML", None),
            theme(
                "Zenburn",
                "/app/themes/Zenburn.xml",
                Some("/u/themes/Zenburn.xml")
            ),
        ]
    );
    let portable = theme_list(Path::new("/app/stylers.xml"), None, &installed);
    assert_eq!(
        portable,
        [
            theme("Default (stylers.xml)", "/app/stylers.xml", None),
            theme("Bespin", "/app/themes/Bespin.xml", None),
            theme("Zenburn", "/app/themes/Zenburn.xml", None),
        ]
    );
}

// STYLE-THEME-3: an imported file joins the list only when its name is new, compared with lstrcmp
// (case matters) (NppCommands.cpp:3449-3472).
#[test]
fn an_import_adds_only_a_new_name() {
    let installed = paths(&["/app/themes/Bespin.xml"]);
    let mut list = theme_list(Path::new("/app/stylers.xml"), None, &installed);
    assert!(!import(&mut list, Path::new("/app/themes/Bespin.xml")));
    assert!(import(&mut list, Path::new("/app/themes/bespin.xml")));
    assert!(import(&mut list, Path::new("/app/themes/New.xml")));
    let names: Vec<&str> = list.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["Default (stylers.xml)", "Bespin", "bespin", "New"]);
    assert_eq!(list[3].save_path, None);
}
