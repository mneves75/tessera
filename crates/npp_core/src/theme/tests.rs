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

// VIEW-TABCOL-1: the tab hues come from "Tab color N" (or "Tab color dark mode N" for the dark
// styles, stylers.model.xml:2019-2028); an inactive tab is filled with the hue as it is
// (`getIndividualTabColor(.., false)`), which gives the style's colour back.
#[test]
fn tab_colours_come_from_the_styles() {
    let light = fixture("stylers.model.xml");
    let hues = tab_hues(Some(&light), false);
    for (hue, expected) in hues.iter().zip([
        [0xF3, 0xF0, 0xCB],
        [0xDB, 0xF3, 0xCB],
        [0xCB, 0xDB, 0xF3],
        [0xF3, 0xDB, 0xCB],
        [0xF3, 0xCB, 0xEE],
    ]) {
        let got = tab_colour(*hue, false, false);
        for (g, e) in got.iter().zip(expected) {
            assert!(g.abs_diff(e) <= 1, "{got:02X?} for {expected:02X?}");
        }
    }
    let dark = fixture("themes/DarkModeDefault.xml");
    let got = tab_colour(tab_hues(Some(&dark), true)[0], true, false);
    for (g, e) in got.iter().zip([0x80u8, 0x78, 0x48]) {
        assert!(g.abs_diff(e) <= 1, "{got:02X?}");
    }
}

// Parameters.cpp:9440-9466: the active tab's bar is the hue at lightness 140 (146 dark) with
// more saturation; with no widgets the hues are Parameters.h:1864-1865's.
#[test]
fn a_saturated_tab_colour_and_the_default_hues() {
    let hues = tab_hues(Some(&stylers("")), false);
    assert_eq!(
        hues[0],
        Hls {
            hue: 37,
            lightness: 210,
            saturation: 150
        }
    );
    let bar = Hls::from_rgb(tab_colour(hues[0], false, true));
    assert!(bar.lightness.abs_diff(140) <= 1, "{bar:?}");
    assert!(bar.saturation.abs_diff(180) <= 2, "{bar:?}");
    assert!(bar.hue.abs_diff(37) <= 2, "{bar:?}");
    let dark = tab_hues(None, true);
    assert_eq!(dark[3].hue, 255);
    let bar = Hls::from_rgb(tab_colour(dark[2], true, true));
    assert!(bar.lightness.abs_diff(146) <= 1, "{bar:?}");
    assert!(bar.saturation.abs_diff(160) <= 2, "{bar:?}");
    // Grey: no saturation, hue undefined.
    assert_eq!(Hls::from_rgb([0x80; 3]).saturation, 0);
    assert!(
        Hls::from_rgb([0x80; 3])
            .to_rgb()
            .iter()
            .all(|c| c.abs_diff(0x80) <= 1)
    );
}

/// STYLE-APPEAR-1 (`Parameters.cpp:7040-7100`, `NppDarkMode.cpp:576-580`): the system's mode
/// wins over `enable`; the theme names pick `themes` files, with their defaults for blanks, a
/// path or `stylers.xml`.
#[test]
fn the_dark_mode_fields_choose_the_appearance_and_files() {
    use crate::formats::config::Config;
    let mut config = Config::default();
    assert_eq!(Choice::from_config(&config), Choice::default());
    assert!(config.set("DarkMode", Some("enable"), "yes"));
    assert_eq!(Choice::from_config(&config).appearance, Appearance::Dark);
    assert!(config.set("DarkMode", Some("enableWindowsMode"), "yes"));
    let choice = Choice::from_config(&config);
    assert_eq!(choice.appearance, Appearance::System);
    assert!(choice.is_dark(true) && !choice.is_dark(false));
    for (raw, light) in [
        ("Solarized.xml", Some("Solarized.xml")),
        ("", None),
        ("stylers.xml", None),
        ("../x.xml", None),
        ("..", None),
    ] {
        assert!(config.set("DarkMode", Some("lightThemeName"), raw), "{raw}");
        assert_eq!(
            Choice::from_config(&config).light.as_deref(),
            light,
            "{raw:?}"
        );
    }
    for (raw, dark) in [
        ("Obsidian.xml", "Obsidian.xml"),
        ("", DARK_THEME),
        ("a/b.xml", DARK_THEME),
    ] {
        assert!(config.set("DarkMode", Some("darkThemeName"), raw), "{raw}");
        assert_eq!(Choice::from_config(&config).dark, dark, "{raw:?}");
    }
}

#[test]
fn normalize_font_name_strips_matching_quotes_and_trims() {
    assert_eq!(
        normalize_font_name("'Geist Mono Semibold'"),
        "Geist Mono Semibold"
    );
    assert_eq!(normalize_font_name("  \"Geist Mono\"  "), "Geist Mono");
    assert_eq!(normalize_font_name("'  Lilex  '"), "Lilex");
    assert_eq!(normalize_font_name("'"), "'");
    assert_eq!(normalize_font_name("Geist's Mono"), "Geist's Mono");
    assert_eq!(normalize_font_name("   "), "");
}

#[test]
fn resolve_font_matches_families_postscript_display_and_style_names() {
    let installed = ["Geist Mono", "Lilex", "Menlo"];
    let faces = vec![
        FontFace {
            family: "Geist Mono".to_owned(),
            postscript_name: "GeistMono-Regular".to_owned(),
            display_name: "Geist Mono Regular".to_owned(),
            style_name: "Regular".to_owned(),
            weight: 400,
            italic: false,
        },
        FontFace {
            family: "Geist Mono".to_owned(),
            postscript_name: "GeistMono-SemiBold".to_owned(),
            display_name: "Geist Mono SemiBold".to_owned(),
            style_name: "SemiBold".to_owned(),
            weight: 600,
            italic: false,
        },
        FontFace {
            family: "Geist Mono".to_owned(),
            postscript_name: "GeistMono-SemiBoldItalic".to_owned(),
            display_name: "Geist Mono SemiBold Italic".to_owned(),
            style_name: "SemiBold Italic".to_owned(),
            weight: 600,
            italic: true,
        },
    ];

    let exact = resolve_font(Some("geist mono"), &installed, &faces);
    assert_eq!(exact.family, "Geist Mono");
    assert_eq!(exact.weight, None);
    assert_eq!(exact.italic, None);
    assert!(exact.matched);

    for raw in [
        "'Geist Mono Semibold'",
        "Geist Mono Semibold",
        "GeistMono-SemiBold",
        "\"GEIST MONO SEMIBOLD\"",
    ] {
        let resolved = resolve_font(Some(raw), &installed, &faces);
        assert_eq!(resolved.family, "Geist Mono", "raw={raw}");
        assert_eq!(resolved.weight, Some(600), "raw={raw}");
        assert_eq!(resolved.italic, Some(false), "raw={raw}");
        assert_eq!(resolved.display_name, "Geist Mono SemiBold", "raw={raw}");
        assert_eq!(
            resolved.postscript_name.as_deref(),
            Some("GeistMono-SemiBold"),
            "raw={raw}"
        );
        assert!(resolved.matched);
    }

    let italic = resolve_font(Some("GeistMono-SemiBoldItalic"), &installed, &faces);
    assert_eq!(italic.weight, Some(600));
    assert_eq!(italic.italic, Some(true));

    // Bundled font not in CoreText catalog still resolves with style suffix.
    let bundled = resolve_font(Some("Lilex SemiBold"), &installed, &faces);
    assert_eq!(bundled.family, "Lilex");
    assert_eq!(bundled.weight, Some(600));
    assert!(bundled.matched);

    let missing = resolve_font(Some("NoSuchFont"), &installed, &faces);
    assert_eq!(missing.family, "Menlo");
    assert!(!missing.matched);

    assert_eq!(
        face_name_for_storage("Geist Mono", 400, Some("Geist Mono Regular"), &faces),
        ("Geist Mono".to_owned(), false)
    );
    assert_eq!(
        face_name_for_storage("Geist Mono", 700, Some("Geist Mono Bold"), &faces),
        ("Geist Mono".to_owned(), true)
    );
    assert_eq!(
        face_name_for_storage(
            "Geist Mono",
            600,
            Some("Geist Mono SemiBold Italic"),
            &faces
        ),
        ("Geist Mono SemiBold".to_owned(), false)
    );
}

#[test]
fn core_text_and_appkit_weight_conversions_cover_standard_stops() {
    assert_eq!(core_text_weight_to_css(-0.7), 100);
    assert_eq!(core_text_weight_to_css(-0.5), 200);
    assert_eq!(core_text_weight_to_css(-0.23), 300);
    assert_eq!(core_text_weight_to_css(0.0), 400);
    assert_eq!(core_text_weight_to_css(0.2), 500);
    assert_eq!(core_text_weight_to_css(0.3), 600);
    assert_eq!(core_text_weight_to_css(0.4), 700);
    assert_eq!(core_text_weight_to_css(0.6), 800);
    assert_eq!(core_text_weight_to_css(0.8), 900);
    assert_eq!(core_text_weight_to_css(f32::NAN), 400);

    for css in [100, 200, 300, 400, 500, 600, 700, 800, 900] {
        assert_eq!(appkit_weight_to_css(css_weight_to_appkit(css)), css);
    }
}
