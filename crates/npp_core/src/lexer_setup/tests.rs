//! `setUserLexer` (`ScintillaEditView.cpp:1096-1208`): the goldens hold no `L_USER` (the extract
//! leaves it out, ADR 0017), so these expectations are derived by hand from upstream.

use super::*;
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
    }
}

// :1099-1104 and :1880-1886: the `user` lexer is created even when the buffer's UDL is not
// found; nothing else is sent.
#[test]
fn user_without_a_udl_creates_only_the_lexer() {
    let calls = define_doc_type(LangType::User, &Langs::default(), &Stylers::default(), None);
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
        );
        let words = calls.iter().find_map(|call| match call {
            Call::Keywords { set: 0, words } => words.clone(),
            _ => None,
        });
        assert_eq!(words.as_deref(), Some(sent), "{list:?}");
    }
}
