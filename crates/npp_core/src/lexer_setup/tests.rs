//! Paths the goldens cannot reach, derived by hand from upstream: `setUserLexer`
//! (`ScintillaEditView.cpp:1096-1208`; the extract leaves out `L_USER`, ADR 0017), `setJsLexer`
//! without a `javascript.js` styler and word lists `langs.xml` lacks (both shipped files have them).

use super::*;
use crate::formats::stylers::StylersFile;
use crate::udl::{KEYWORD_GROUPS, LISTS, Style as UdlStyle};

fn property(key: &str, value: &str) -> Call {
    Call::Property {
        key: key.to_owned(),
        value: value.to_owned(),
    }
}

fn keywords(set: usize, words: &str) -> Call {
    Call::Keywords {
        set,
        words: Some(words.to_owned()),
    }
}

fn udl() -> UserLang {
    let mut prefix = [false; KEYWORD_GROUPS];
    prefix[0] = true;
    prefix[7] = true;
    UserLang {
        name: "Mine".to_owned(),
        ext: String::new(),
        udl_version: "2.1".to_owned(),
        dark_mode_theme: false,
        case_ignored: true,
        allow_fold_of_comments: false,
        fold_compact: true,
        force_pure_lc: 2,
        decimal_separator: 1,
        prefix,
        lists: std::array::from_fn(|i| format!("l{i}")),
        styles: vec![
            UdlStyle {
                id: 0,
                fg: 0x11_2233,
                bg: 0xFFFF_FFFF,
                color_style: 1,
                font_name: String::new(),
                font_style: 2,
                font_size: -1,
                nesting: 5,
            },
            UdlStyle {
                id: 13,
                fg: 0x00_0000,
                bg: 0x0A_0B0C,
                color_style: 3,
                font_name: "Monaco".to_owned(),
                font_style: -1,
                font_size: 12,
                nesting: 0,
            },
        ],
        unset: false,
    }
}

// :1099-1104 and :1880-1886: the `user` lexer is created even when the buffer's UDL is not
// found; nothing else is sent.
#[test]
fn user_without_a_udl_creates_only_the_lexer() {
    let calls = define_doc_type(
        LangType::User,
        &Langs::default(),
        &Stylers::default(),
        None,
        Default::default(),
    );
    assert_eq!(calls, [Call::ClearAll, Call::Lexer("user")]);
}

// :1106-1207. Lists with a setLexerMapper name (UserDefineDialog.h:227-239: 0-8, 10-12, 27) go
// raw to that property; the 15 others go to keyword sets 0, 1, 2… in list order. The pointer
// properties udlName and currentBufferID (:1185-1189) are the lexilla crate's.
#[test]
fn a_udl_sends_flags_lists_and_styles_in_order() {
    let lang = udl();
    let calls = define_doc_type(
        LangType::User,
        &Langs::default(),
        &Stylers::default(),
        Some(&lang),
        Default::default(),
    );
    let style = |id: i32, fg: u32, bg: u32, colour_style, font: Option<&str>, font_style, size| {
        Call::Style(Style {
            id,
            name: crate::udl::STYLE_NAMES[id as usize].to_owned(),
            fg: Colour(fg),
            bg: Colour(bg),
            colour_style,
            font_name: font.map(str::to_owned),
            font_style,
            font_size: size,
            nesting: 0,
            keyword_class: None,
            keywords: String::new(),
        })
    };
    let expected = vec![
        Call::ClearAll,
        Call::Lexer("user"),
        property("fold", "1"),
        property("userDefine.isCaseIgnored", "1"),
        property("userDefine.allowFoldOfComments", "0"),
        property("userDefine.foldCompact", "1"),
        property("userDefine.prefixKeywords1", "1"),
        property("userDefine.prefixKeywords2", "0"),
        property("userDefine.prefixKeywords3", "0"),
        property("userDefine.prefixKeywords4", "0"),
        property("userDefine.prefixKeywords5", "0"),
        property("userDefine.prefixKeywords6", "0"),
        property("userDefine.prefixKeywords7", "0"),
        property("userDefine.prefixKeywords8", "1"),
        property("userDefine.comments", "l0"),
        property("userDefine.numberPrefix1", "l1"),
        property("userDefine.numberPrefix2", "l2"),
        property("userDefine.numberExtras1", "l3"),
        property("userDefine.numberExtras2", "l4"),
        property("userDefine.numberSuffix1", "l5"),
        property("userDefine.numberSuffix2", "l6"),
        property("userDefine.numberRange", "l7"),
        property("userDefine.operators1", "l8"),
        keywords(0, "l9"),
        property("userDefine.foldersInCode1Open", "l10"),
        property("userDefine.foldersInCode1Middle", "l11"),
        property("userDefine.foldersInCode1Close", "l12"),
        keywords(1, "l13"),
        keywords(2, "l14"),
        keywords(3, "l15"),
        keywords(4, "l16"),
        keywords(5, "l17"),
        keywords(6, "l18"),
        keywords(7, "l19"),
        keywords(8, "l20"),
        keywords(9, "l21"),
        keywords(10, "l22"),
        keywords(11, "l23"),
        keywords(12, "l24"),
        keywords(13, "l25"),
        keywords(14, "l26"),
        property("userDefine.delimiters", "l27"),
        property("userDefine.forcePureLC", "2"),
        property("userDefine.decimalSeparator", "1"),
        property("userDefine.nesting.00", "5"),
        // The UDL's 0xRRGGBB as a COLORREF (StyleArray::addStyler, Parameters.cpp:5463-5525).
        style(0, 0x33_2211, 0xFFFF_FFFF, 1, None, 2, -1),
        property("userDefine.nesting.13", "0"),
        style(13, 0x00_0000, 0x0C_0B0A, 3, Some("Monaco"), -1, 12),
    ];
    assert_eq!(calls, expected);
    assert_eq!(LISTS, 28);
}

// :1129-1177: quotes group words, a space inside a group becomes \v (double) or \b (single)
// between two non-space characters, and a backslash escapes ", ' and itself.
#[test]
fn keyword_lists_lose_their_quotes() {
    for (list, sent) in [
        ("a b", "a b"),
        ("\"a b\" c", "a\u{b}b c"),
        ("'x  y'", "x\u{8}y"),
        ("\" a\"", "a"),
        ("\"a  \"", "a"),
        ("\"a\" \"b c\"", "a b\u{b}c"),
        ("\"a\" \" b\"", "a b"),
        ("\"x'y\"", "x'y"),
        ("'a\"b'", "a\"b"),
        ("\\\"q", "\"q"),
        ("a\\\\b", "a\\b"),
        ("a\\", "a\\"),
        // MSVC's signed char: inside quotes UTF-8 bytes are below ' ' and dropped; outside they
        // are copied.
        ("\"é x\"", "x"),
        ("\"a é\"", "a"),
        ("é \"b\"", "é b"),
    ] {
        let mut lang = udl();
        lang.lists[9] = list.to_owned();
        let calls = define_doc_type(
            LangType::User,
            &Langs::default(),
            &Stylers::default(),
            Some(&lang),
            Default::default(),
        );
        let words = calls.iter().find_map(|call| match call {
            Call::Keywords { set: 0, words } => words.clone(),
            _ => None,
        });
        assert_eq!(words.as_deref(), Some(sent), "{list:?}");
    }
}

fn cpp_folds(calls: &mut Vec<Call>) {
    for (key, value) in [
        ("fold", "1"),
        ("fold.compact", "0"),
        ("fold.comment", "1"),
        ("fold.cpp.comment.explicit", "0"),
        ("fold.preprocessor", "1"),
    ] {
        calls.push(property(key, value));
    }
}

fn blank(lang: LangType) -> Vec<Call> {
    define_doc_type(
        lang,
        &Langs::default(),
        &Stylers::default(),
        None,
        Default::default(),
    )
}

// getWordList is null with no such language (Parameters.h:1445-1450): concatToBuildKeywordList
// sends the own keywords and a space (:3614-3621), the C family skips the doxygen set when it is
// null (:1250-1257, :1478-1483), and setObjCLexer sends it null anyway (:1448-1462).
#[test]
fn missing_word_lists_send_a_space_and_no_doxygen() {
    let spaces = || vec![" ".to_owned(); 8];
    let mut cpp = vec![
        Call::ClearAll,
        Call::Lexer("cpp"),
        keywords(0, " "),
        keywords(1, " "),
        keywords(3, " "),
        Call::SubStyles {
            base: 11,
            identifiers: spaces(),
        },
    ];
    cpp_folds(&mut cpp);
    cpp.push(property("lexer.cpp.track.preprocessor", "0"));
    assert_eq!(blank(LangType::Cpp), cpp);

    let mut objc = vec![
        Call::ClearAll,
        Call::Lexer("objc"),
        keywords(0, " "),
        keywords(1, " "),
        Call::Keywords {
            set: 2,
            words: None,
        },
        keywords(3, " "),
        keywords(4, " "),
    ];
    cpp_folds(&mut objc);
    assert_eq!(blank(LangType::Objc), objc);

    let mut typescript = vec![
        Call::ClearAll,
        Call::Lexer("cpp"),
        keywords(0, " "),
        keywords(1, " "),
        Call::SubStyles {
            base: 11,
            identifiers: spaces(),
        },
    ];
    cpp_folds(&mut typescript);
    typescript.push(property("lexer.cpp.track.preprocessor", "0"));
    typescript.push(property("lexer.cpp.backquoted.strings", "1"));
    assert_eq!(blank(LangType::Typescript), typescript);
}

// setJsLexer without a `javascript.js` styler (:1326-1362): the `javascript` styles under C++ IDs
// (SCE_HJ_* to SCE_C_*, SciLexer.h), four EOL-filled styles, then makeStyle(L_JS_EMBEDDED) applies
// them again under their own IDs and gives set 0 its own keywords.
#[test]
fn javascript_without_its_styler_borrows_the_embedded_styles() {
    let ids = [41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 52, 99];
    let words: String = ids
        .iter()
        .map(|id| {
            let class = if *id == 46 {
                " keywordClass=\"instre1\">w</WordsStyle>"
            } else {
                " />"
            };
            format!("<WordsStyle name=\"S{id}\" styleID=\"{id}\" fgColor=\"0000FF\"{class}")
        })
        .collect();
    let xml = format!(
        "<NotepadPlus><LexerStyles><LexerType name=\"javascript\" desc=\"\" ext=\"\">{words}\
         </LexerType></LexerStyles><GlobalStyles /></NotepadPlus>"
    );
    let stylers = StylersFile::parse(xml.as_bytes())
        .expect("the styles parse")
        .stylers;
    let embedded = &stylers.lexer("javascript").expect("javascript").styles;
    let calls = define_doc_type(
        LangType::Javascript,
        &Langs::default(),
        &stylers,
        None,
        Default::default(),
    );

    let mut expected = vec![Call::ClearAll, Call::Lexer("cpp")];
    let cpp_ids = [0, 1, 2, 3, 4, 11, 5, 6, 7, 10, 14, 99];
    for (style, id) in embedded.iter().zip(cpp_ids) {
        let mut style = style.clone();
        style.id = id;
        expected.push(Call::Style(style));
    }
    for id in [0, 2, 1, 3] {
        expected.push(Call::EolFilled(id));
    }
    expected.extend(embedded.iter().cloned().map(Call::Style));
    expected.push(keywords(0, "w "));
    cpp_folds(&mut expected);
    expected.push(property("lexer.cpp.track.preprocessor", "0"));
    expected.push(property("lexer.cpp.backquoted.strings", "1"));
    expected.push(property("lexer.cpp.backquoted.strings", "2"));
    assert_eq!(embedded.len(), 12);
    assert_eq!(calls, expected);
}

fn plain(id: i32) -> Style {
    Style {
        id,
        name: String::new(),
        fg: Colour::from_attribute("112233"),
        bg: Colour::from_attribute("445566"),
        colour_style: COLORSTYLE_ALL,
        font_name: Some("Menlo".to_owned()),
        font_style: 1,
        font_size: 9,
        nesting: 0,
        keyword_class: None,
        keywords: String::new(),
    }
}

/// STYLE-OVR-1 (`setStyle`, `ScintillaEditView.cpp:896-968`): each enabled part of the global
/// widget replaces the style's; with all seven off nothing changes.
#[test]
fn the_global_override_lays_its_enabled_parts() {
    let mut global = plain(0);
    global.fg = Colour::from_attribute("FFFF80");
    global.font_name = Some("Courier New".to_owned());
    global.font_size = 14;
    global.font_style = 2;
    let style = plain(5);
    assert_eq!(
        GlobalOverride::default().apply(style.clone(), &global),
        style
    );
    let all = GlobalOverride {
        fg: true,
        bg: false,
        font: true,
        font_size: true,
        bold: true,
        italic: true,
        underline: false,
    };
    let laid = all.apply(style.clone(), &global);
    assert_eq!(laid.fg, global.fg);
    assert_eq!(laid.bg, style.bg, "bg is off");
    assert_eq!(laid.font_name.as_deref(), Some("Courier New"));
    assert_eq!(laid.font_size, 14);
    assert_eq!(laid.font_style, 2, "bold cleared, italic set");
}

/// `:908-917`, `:937-940`, `:942`: a transparent global colour drops the style's own except on
/// `STYLE_DEFAULT`; an empty face, a size of 0 and an unset font style change nothing.
#[test]
fn the_global_override_skips_what_the_widget_lacks() {
    let mut global = plain(0);
    global.colour_style = 0;
    global.font_name = Some(String::new());
    global.font_size = 0;
    global.font_style = STYLE_NOT_USED;
    let all = GlobalOverride {
        fg: true,
        bg: true,
        font: true,
        font_size: true,
        bold: true,
        italic: true,
        underline: true,
    };
    let laid = all.apply(plain(5), &global);
    assert_eq!(laid.colour_style, 0, "both colours dropped");
    assert_eq!(laid.font_name.as_deref(), Some("Menlo"));
    assert_eq!(laid.font_size, 9);
    assert_eq!(laid.font_style, 1);
    let default = all.apply(plain(STYLE_DEFAULT), &global);
    assert_eq!(
        default.colour_style, COLORSTYLE_ALL,
        "the default keeps its colours"
    );
}

/// The setup sends its styles through `setStyle`, the line number style through
/// `setSpecialStyle` (`:2169-2173`), past the override.
#[test]
fn the_setup_overrides_all_but_the_line_numbers() {
    let stylers = StylersFile::parse(include_bytes!("../../tests/fixtures/npp/stylers.model.xml"))
        .expect("parses")
        .stylers;
    let fg = GlobalOverride {
        fg: true,
        ..GlobalOverride::default()
    };
    let params = Params {
        over: fg,
        ..Params::default()
    };
    let calls = define_doc_type(LangType::Cpp, &Langs::default(), &stylers, None, params);
    let global = Colour::from_attribute("FFFF80");
    let styles: Vec<&Style> = calls
        .iter()
        .filter_map(|call| match call {
            Call::Style(style) => Some(style),
            _ => None,
        })
        .collect();
    assert!(styles.len() > 10);
    for style in styles {
        if style.id == i32::from(crate::view_style::STYLE_LINE_NUMBER) {
            assert_ne!(style.fg, global, "line numbers keep theirs");
        } else {
            assert_eq!(style.fg, global, "style {} {}", style.id, style.name);
        }
    }
}

/// `setSqlLexer` (`ScintillaEditView.h:775-779`): `sql.backslash.escapes` follows `MISC`'s
/// `backSlashIsEscapeCharacterForSql`, on by default (`Parameters.h:786`).
#[test]
fn the_sql_lexer_takes_the_backslash_option() {
    let escapes = |config: &crate::formats::config::Config| {
        define_doc_type(
            LangType::Sql,
            &Langs::default(),
            &Stylers::default(),
            None,
            Params::from_config(config),
        )
        .into_iter()
        .find_map(|call| match call {
            Call::Property { key, value } if key == "sql.backslash.escapes" => Some(value),
            _ => None,
        })
    };
    let mut config = crate::formats::config::Config::default();
    assert_eq!(escapes(&config).as_deref(), Some("1"));
    assert!(config.set("MISC", Some("backSlashIsEscapeCharacterForSql"), "no"));
    assert_eq!(escapes(&config).as_deref(), Some("0"));
}
