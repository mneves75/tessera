//! L10N-*: Notepad++'s shipped localization files (`PowerEditor/installer/nativeLang/` at v8.9.9).

use npp_core::formats::FormatError;
use npp_core::formats::native_lang::{
    LOCALIZATIONS, MENU_POSITIONS, NativeLang, language_of, plain, sub_menu_id,
};
use npp_core::menu::{MAIN_MENU, MenuEntry};

const ENGLISH: &[u8] = include_bytes!("fixtures/nativeLang/english.xml");
const FRENCH: &[u8] = include_bytes!("fixtures/nativeLang/french.xml");
const BRAZILIAN: &[u8] = include_bytes!("fixtures/nativeLang/brazilian_portuguese.xml");

fn parse(bytes: &[u8]) -> NativeLang {
    NativeLang::parse(bytes).expect("the shipped file parses")
}

#[test]
fn shipped_files_name_their_language() {
    let english = parse(ENGLISH);
    assert!(english.is_english());
    assert_eq!(english.language(), Some("English"));
    let french = parse(FRENCH);
    assert!(!french.is_english());
    assert_eq!(french.language(), Some("Français"));
    let brazilian = parse(BRAZILIAN);
    assert_eq!(brazilian.language(), Some("Português (Brasil)"));
    assert_eq!(language_of("FRENCH.XML"), Some("Français"), "ignores case");
    assert_eq!(language_of("klingon.xml"), None);
    assert_eq!(LOCALIZATIONS.len(), 95);
}

/// L10N-LOAD-2: an RTL language defaults its edit zone to RTL unless explicitly overridden.
#[test]
fn the_edit_zone_direction_defaults_from_the_language() {
    for (attributes, rtl, edit_zone_rtl) in [
        ("", false, false),
        (r#"RTL="yes""#, true, true),
        (r#"RTL="yes" editZoneRTL="no""#, true, false),
        (r#"RTL="no" editZoneRTL="yes""#, false, false),
    ] {
        let xml = format!("<NotepadPlus><Native-Langue {attributes}/></NotepadPlus>");
        let language = parse(xml.as_bytes());
        assert_eq!(
            (language.rtl, language.edit_zone_rtl),
            (rtl, edit_zone_rtl),
            "{attributes}"
        );
    }
}

/// L10N-MENU-1: entries by `menuId`, sub-menus by `subMenuId`, commands by id.
#[test]
fn menus_are_read_by_id() {
    let french = parse(FRENCH);
    assert_eq!(french.entry("file").map(plain).as_deref(), Some("Fichier"));
    assert_eq!(french.command(41001).map(plain).as_deref(), Some("Nouveau"));
    assert_eq!(
        french.sub_entry("file-recentFiles").map(plain).as_deref(),
        Some("Fichiers récents")
    );
    let brazilian = parse(BRAZILIAN);
    assert_eq!(
        brazilian.entry("edit").map(plain).as_deref(),
        Some("Editar")
    );
    assert_eq!(brazilian.command(41001).map(plain).as_deref(), Some("Novo"));
}

/// L10N-DLG-1: Preferences pages by element name, items in file order, and message boxes.
#[test]
fn dialogs_and_messages_are_read() {
    let english = parse(ENGLISH);
    assert_eq!(english.preference_title(), Some("Preferences"));
    let editing = english.page("Scintillas").expect("Editing 1");
    assert_eq!(editing.title.as_deref(), Some("Editing 1"));
    assert!(editing.items.contains(&(6219, "Blink rate:".to_owned())));
    let misc = english.page("MISC").expect("MISC.");
    assert!(misc.items.contains(&(6365, "Auto-updater:".to_owned())));
    assert_eq!(
        english.message("DocReloadWarning").map(|(title, _)| title),
        Some("Reload")
    );
    let brazilian = parse(BRAZILIAN);
    let general = brazilian.page("Global").expect("General");
    assert!(general.items.iter().any(|(id, _)| *id == 6123));
}

/// L10N-MENU-2: every sub-menu position lands on the sub-menu the English file names there in
/// Tessera's menu bar, or on nothing (the Language menu Notepad++ builds at run time).
#[test]
fn menu_positions_match_the_menu_bar() {
    fn at(entries: &[MenuEntry], index: i32) -> Option<&MenuEntry> {
        entries.get(usize::try_from(index).ok()?)
    }
    let english = parse(ENGLISH);
    let mut landed = 0;
    let mut odd = Vec::new();
    for &(x, y, z, id) in MENU_POSITIONS {
        assert_eq!(sub_menu_id(x, y, z), Some(id));
        if y < 0 {
            let Some(MenuEntry::Popup(label, _)) = at(MAIN_MENU, x) else {
                panic!("{id}: no top-level menu {x}");
            };
            assert_eq!(plain(english.entry(id).expect(id)), *label, "{id}");
            continue;
        }
        let Some(MenuEntry::Popup(_, items)) = at(MAIN_MENU, x) else {
            panic!("{id}: no top-level menu {x}");
        };
        let Some(mut entry) = at(items, y) else {
            continue;
        };
        if z >= 0 {
            let MenuEntry::Popup(_, inner) = entry else {
                continue;
            };
            let Some(inner) = at(inner, z) else { continue };
            entry = inner;
        }
        if let MenuEntry::Popup(label, _) = entry {
            let name = plain(english.sub_entry(id).expect(id));
            if !name.eq_ignore_ascii_case(label) {
                odd.push(format!("{id}: {name} at {label}"));
            }
            landed += 1;
        }
    }
    assert!(landed > 50, "{landed} sub-menus landed");
    // The file words two sub-menus differently from the resource, at the right positions.
    assert_eq!(
        odd,
        [
            "view-project: Project at Project Panels",
            "encoding-characterSets: Character Set at Character sets",
        ]
    );
}

#[test]
fn plain_drops_mnemonics() {
    assert_eq!(plain("&File"), "File");
    assert_eq!(plain("Hi&de"), "Hide");
    assert_eq!(plain("Folder &&& Default"), "Folder & Default");
    assert_eq!(plain("文件(&F)"), "文件");
    assert_eq!(plain("A (&Long)"), "A (Long)");
    assert_eq!(plain(""), "");
}

/// Bad input: not XML is an error; a file of another kind gives no strings; reads are bounded.
#[test]
fn bad_files_give_no_strings() {
    assert!(NativeLang::parse(b"<NotepadPlus><Native-Langue>").is_err());
    assert!(NativeLang::parse(b"").is_err());
    let other = parse(b"<NotepadPlus><GUIConfigs/></NotepadPlus>");
    assert_eq!(other.filename, "");
    assert!(other.command(41001).is_none());
    let odd = parse(
        br#"<NotepadPlus><Native-Langue filename="x.xml"><Menu><Main><Commands>
        <Item id="nope" name="Zero"/><Item id="41001"/><Item id="41002" name="Ouvrir"/>
        </Commands></Main></Menu></Native-Langue></NotepadPlus>"#,
    );
    assert_eq!(
        odd.command(41001),
        None,
        "an item without a name is skipped"
    );
    assert_eq!(odd.command(41002), Some("Ouvrir"));
    let long = format!(
        "<NotepadPlus><Native-Langue>{}</Native-Langue></NotepadPlus>",
        "<Item/>".repeat(200_000)
    );
    assert!(matches!(
        NativeLang::parse(long.as_bytes()),
        Err(FormatError::TooManyNodes)
    ));
}
