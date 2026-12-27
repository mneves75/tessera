//! Expectations from `menuCmdID.h` (`IDM_LANG` is `IDM + 6000`, 46000), `Notepad_plus.cpp` and
//! `_langNameInfoArray`, written by hand.

use super::*;
use crate::menu::commands;

// Every row names a command the generated menu bar has, with the same value: the table and
// `Notepad_plus.rc` agree.
#[test]
fn every_row_is_a_language_menu_command() {
    let menu = commands();
    for (name, value, _) in TABLE {
        assert!(
            menu.iter()
                .any(|(path, _, id)| path.first() == Some(&"Language")
                    && id.name == name
                    && id.value == value),
            "{name} {value}"
        );
    }
}

// LANG-MENU-1: menuID2LangType (Notepad_plus.cpp:4153-4352).
#[test]
fn a_command_sets_its_language() {
    assert_eq!(pick(46002), Some(Pick::Lang(LangType::C)));
    assert_eq!(pick(46016), Some(Pick::Lang(LangType::Text)));
    assert_eq!(pick(46015), Some(Pick::Lang(LangType::Ascii)));
    // IDM_LANG_JS (IDM_LANG + 7) is L_JAVASCRIPT, never L_JS_EMBEDDED (:4169-4170).
    assert_eq!(pick(46007), Some(Pick::Lang(LangType::Javascript)));
    // "User-Defined" itself: L_USER with no UDL name (:4344-4345).
    assert_eq!(pick(46180), Some(Pick::Lang(LangType::User)));
    // External lexers (IDM_LANG_EXTERNAL, 46165) are not supported; other commands set nothing.
    assert_eq!(pick(46165), None);
    assert_eq!(pick(41001), None);
}

// LANG-MENU-2: the dynamic UDL items are IDM_LANG_USER + 1 + i (Notepad_plus.cpp:674), and the
// handler takes id < IDM_LANG_USER_LIMIT (NppCommands.cpp:4312): the 30th UDL's item, 46210,
// sets nothing.
#[test]
fn a_udl_item_sets_that_udl_but_the_thirtieth_does_nothing() {
    assert_eq!(pick(46181), Some(Pick::User(0)));
    assert_eq!(pick(46209), Some(Pick::User(28)));
    assert_eq!(pick(46210), None);
}

// LANG-MENU-3: langTypeToCommandID (Parameters.cpp:8548-8760).
#[test]
fn each_language_has_its_item() {
    assert_eq!(command_for(LangType::Cpp), Some(46003));
    assert_eq!(command_for(LangType::Javascript), Some(46007));
    assert_eq!(command_for(LangType::JsEmbedded), Some(46007));
    assert_eq!(command_for(LangType::Text), Some(46016));
    assert_eq!(command_for(LangType::User), Some(46180));
    // L_SEARCHRESULT is -1: no item.
    assert_eq!(command_for(LangType::SearchResult), None);
    let mut covered = 0;
    for lang in LangType::ALL {
        if let Some(command) = command_for(*lang) {
            let expected = if *lang == LangType::JsEmbedded {
                LangType::Javascript
            } else {
                *lang
            };
            assert_eq!(pick(command), Some(Pick::Lang(expected)), "{lang:?}");
            covered += 1;
        }
    }
    assert_eq!((LangType::ALL.len(), covered), (97, 96));
}

// LANG-MENU-3: checkLangsMenu (Notepad_plus.cpp:2978-3009) checks the UDL item whose label equals
// the buffer's UDL name (lstrcmp: case matters), searching to IDM_LANG_USER_LIMIT inclusive, and
// otherwise "User-Defined".
#[test]
fn the_checked_item_is_the_buffers_udl() {
    let udls = ["Markdown", "Mine"];
    assert_eq!(checked(LangType::User, "Mine", &udls), Some(46182));
    assert_eq!(checked(LangType::User, "mine", &udls), Some(46180));
    assert_eq!(checked(LangType::User, "", &udls), Some(46180));
    assert_eq!(checked(LangType::Cpp, "Mine", &udls), Some(46003));
    assert_eq!(checked(LangType::SearchResult, "", &udls), None);
    let thirty: Vec<String> = (0..30).map(|i| format!("u{i}")).collect();
    let thirty: Vec<&str> = thirty.iter().map(String::as_str).collect();
    assert_eq!(checked(LangType::User, "u29", &thirty), Some(46210));
}

// LANG-MENU-4: getLangDesc (Notepad_plus.cpp:3010-3036) with getName false, as setLangStatus
// calls it (:3255): the long name, and for a UDL " - " and its name.
#[test]
fn the_status_names_the_language() {
    assert_eq!(status_text(LangType::Cpp, ""), "C++ source file");
    assert_eq!(status_text(LangType::Text, "x"), "Normal text file");
    assert_eq!(
        status_text(LangType::User, "Markdown"),
        "User Defined language file - Markdown"
    );
    assert_eq!(
        status_text(LangType::User, ""),
        "User Defined language file"
    );
}

// Each row's language follows from its name (menuID2LangType returns L_X for IDM_LANG_X), with one
// exception, IDM_LANG_JS: L_JAVASCRIPT (Notepad_plus.cpp:4169-4170).
#[test]
fn each_row_names_its_language() {
    for (name, _, lang) in TABLE {
        let expected = match name {
            "IDM_LANG_JS" => "javascript".to_owned(),
            _ => name["IDM_LANG_".len()..].replace('_', "").to_lowercase(),
        };
        assert_eq!(format!("{lang:?}").to_lowercase(), expected, "{name}");
    }
}

// LANG-SESSION-1: a session stores the Language menu's text (`getLangFromMenu`,
// Notepad_plus.cpp:7387-7404), the UDL name for a UDL, and reads it back through the menu.
#[test]
fn session_text_is_the_menu_text_and_reads_back() {
    assert_eq!(session_text(LangType::Cpp, ""), "C++");
    assert_eq!(session_text(LangType::Bash, ""), "Shell");
    assert_eq!(session_text(LangType::Text, ""), "None (Normal Text)");
    assert_eq!(
        session_text(LangType::User, "Markdown (preinstalled)"),
        "Markdown (preinstalled)"
    );
    assert_eq!(from_session_text("C++"), Some(LangType::Cpp));
    assert_eq!(from_session_text("Shell"), Some(LangType::Bash));
    assert_eq!(
        from_session_text("None (Normal Text)"),
        Some(LangType::Text)
    );
    assert_eq!(from_session_text("No such language"), None);
    assert_eq!(from_session_text(""), None);
}

/// `langsExcluded`'s groups name `LangType`s by bit, eight per group, in `LangType` order
/// (`Parameters.cpp:6608-6710`): `gr0="2"` is `L_PHP`, `gr1="1"` `L_HTML` (8).
#[test]
fn excluded_groups_name_languages_by_bit() {
    let mut groups = [0u8; 13];
    groups[0] = 0b10;
    groups[1] = 0b1;
    let shape = Shape::new(groups, false);
    assert_eq!(LangType::ALL[1], LangType::Php);
    assert_eq!(LangType::ALL[8], LangType::Html);
    assert!(shape.excludes(46008), "PHP");
    assert!(shape.excludes(46005), "HTML");
    assert!(!shape.excludes(46002), "C stays");
    assert!(!shape.compact);
    assert_eq!(Shape::default(), Shape::new([0; 13], true));
}
