//! Notepad++'s localization files, `nativeLang.xml` and `localization/*.xml` (chapter
//! `docs/spec/13-a11y-l10n.md`, L10N-*). Notepad++ v8.9.9 loads one file at start-up
//! (`Parameters.cpp:1622-1655`) and reads its strings where it builds each menu and dialog
//! (`localization.cpp`); this module keeps the strings Tessera shows: the main menu's entries,
//! sub-menus and commands (`changeMenuLang`, `localization.cpp:378-468`), the Preferences pages
//! and their items (`<Dialog><Preference>`, `changePrefereceDlgLang`), and the message boxes
//! (`<MessageBox>`, `messageBox`).

use std::collections::HashMap;

use super::FormatError;
use super::xml::{Limits, Tree};

/// A loaded localization file.
#[derive(Clone, Debug, Default)]
pub struct NativeLang {
    /// `<Native-Langue filename=…>`, the name Notepad++ gave the file (`localization.cpp:171`).
    pub filename: String,
    /// `<Native-Langue RTL="yes">` (`localization.cpp:149-152`).
    pub rtl: bool,
    /// The edit zone starts RTL when the language is RTL and `editZoneRTL` is not `no`
    /// (`localization.cpp:149-162`).
    pub edit_zone_rtl: bool,
    entries: HashMap<String, String>,
    sub_entries: HashMap<String, String>,
    commands: HashMap<u32, String>,
    preference_title: Option<String>,
    pages: HashMap<String, Page>,
    /// `<Dialog>`'s other boxes (`DoSaveOrNot`, …), by element name, read as `changeDlgLang`
    /// reads them (`localization.cpp:1228`).
    dialogs: HashMap<String, Page>,
    messages: HashMap<String, (String, String)>,
    misc: HashMap<String, Option<String>>,
}

/// One Preferences page's strings: its `title` and its `<Item id name>`s, in file order.
#[derive(Clone, Debug, Default)]
pub struct Page {
    pub title: Option<String>,
    pub items: Vec<(u32, String)>,
}

/// The shipped files are about 2,000 lines with fewer than 5,000 attributes.
const LIMITS: Limits = Limits {
    attributes: 100_000,
    nodes: 100_000,
};

impl NativeLang {
    /// Parses a localization file. A file with no `<NotepadPlus><Native-Langue>` gives no strings,
    /// as `init` leaves `_nativeLang` empty (`localization.cpp:139-178`); a file that does not
    /// parse is an error, which the caller treats as no file (`Parameters.cpp:1651-1657`).
    pub fn parse(bytes: &[u8]) -> Result<NativeLang, FormatError> {
        let tree = Tree::parse_with(bytes, LIMITS)?;
        let mut lang = NativeLang::default();
        let Some(root) = tree
            .root_element("NotepadPlus")
            .and_then(|n| tree.first_child_named(n, "Native-Langue"))
        else {
            return Ok(lang);
        };
        lang.filename = tree.attribute(root, "filename").unwrap_or("").to_owned();
        lang.rtl = tree.attribute(root, "RTL") == Some("yes");
        lang.edit_zone_rtl = lang.rtl && tree.attribute(root, "editZoneRTL") != Some("no");
        let child = |parent: Option<usize>, name: &str| {
            parent.and_then(|p| tree.first_child_named(p, name))
        };
        let items = |parent: Option<usize>| {
            parent
                .into_iter()
                .flat_map(|p| tree.children_named(p, "Item"))
                .collect::<Vec<_>>()
        };
        let main = child(child(Some(root), "Menu"), "Main");
        for item in items(child(main, "Entries")) {
            if let (Some(id), Some(name)) =
                (tree.attribute(item, "menuId"), tree.attribute(item, "name"))
            {
                lang.entries.insert(id.to_owned(), name.to_owned());
            }
        }
        for item in items(child(main, "SubEntries")) {
            if let (Some(id), Some(name)) = (
                tree.attribute(item, "subMenuId"),
                tree.attribute(item, "name"),
            ) {
                lang.sub_entries.insert(id.to_owned(), name.to_owned());
            }
        }
        // `intAttribute(childNode, "id", 0)` (`localization.cpp:440`).
        for item in items(child(main, "Commands")) {
            let id = tree.int_attribute(item, "id", 0);
            if let (Ok(id), Some(name)) = (u32::try_from(id), tree.attribute(item, "name")) {
                lang.commands.insert(id, name.to_owned());
            }
        }
        let dialog = child(Some(root), "Dialog");
        let page_of = |node: usize| Page {
            title: tree.attribute(node, "title").map(str::to_owned),
            items: items(Some(node))
                .into_iter()
                .filter_map(|item| {
                    let id = u32::try_from(tree.int_attribute(item, "id", 0)).ok()?;
                    Some((id, tree.attribute(item, "name")?.to_owned()))
                })
                .collect(),
        };
        // `searchDlgNode` takes the first box of a name (`localization.cpp:1177-1190`).
        for &node in dialog.map(|d| tree.children(d)).unwrap_or_default() {
            match tree.element_name(node) {
                Some("Preference") | None => {}
                Some(key) => {
                    lang.dialogs
                        .entry(key.to_owned())
                        .or_insert_with(|| page_of(node));
                }
            }
        }
        if let Some(preference) = child(dialog, "Preference") {
            lang.preference_title = tree.attribute(preference, "title").map(str::to_owned);
            for &page in tree.children(preference) {
                let Some(key) = tree.element_name(page) else {
                    continue;
                };
                if key == "Item" {
                    continue;
                }
                lang.pages.insert(key.to_owned(), page_of(page));
            }
        }
        if let Some(boxes) = child(Some(root), "MessageBox") {
            for &message in tree.children(boxes) {
                let Some(key) = tree.element_name(message) else {
                    continue;
                };
                let title = tree.attribute(message, "title").unwrap_or("").to_owned();
                let text = tree.attribute(message, "message").unwrap_or("").to_owned();
                lang.messages.insert(key.to_owned(), (title, text));
            }
        }
        // `getLocalizedStrFromID` (`localization.cpp:314-332`): `<MiscStrings><id value=…/>`.
        if let Some(misc) = child(Some(root), "MiscStrings") {
            for &string in tree.children(misc) {
                if let Some(key) = tree.element_name(string) {
                    let value = tree.attribute(string, "value").map(str::to_owned);
                    lang.misc.entry(key.to_owned()).or_insert(value);
                }
            }
        }
        Ok(lang)
    }

    /// Whether the file is Notepad++'s English one, which it does not apply: the resource
    /// strings are already English (`init`'s `loadIfEnglish`, `localization.cpp:173-176`).
    pub fn is_english(&self) -> bool {
        self.filename.eq_ignore_ascii_case("english.xml")
    }

    /// The language's name in the Localization list, from its file name
    /// (`getLangFromXmlFileName`, `Parameters.cpp:856-864`); `None` for a file Notepad++ does not
    /// list.
    pub fn language(&self) -> Option<&'static str> {
        language_of(&self.filename)
    }

    /// A main-menu entry's name, by its `menuId` (`file`, `edit`, …).
    pub fn entry(&self, menu_id: &str) -> Option<&str> {
        self.entries.get(menu_id).map(String::as_str)
    }

    /// A sub-menu's name, by its `subMenuId` (`file-recentFiles`, …).
    pub fn sub_entry(&self, sub_menu_id: &str) -> Option<&str> {
        self.sub_entries.get(sub_menu_id).map(String::as_str)
    }

    /// A command's name, by its `IDM_*` value.
    pub fn command(&self, id: u32) -> Option<&str> {
        self.commands.get(&id).map(String::as_str)
    }

    /// The Preferences dialog's title.
    pub fn preference_title(&self) -> Option<&str> {
        self.preference_title.as_deref()
    }

    /// A Preferences page's strings, by its element name (`Global`, `Scintillas`, …).
    pub fn page(&self, key: &str) -> Option<&Page> {
        self.pages.get(key)
    }

    /// A `<Dialog>` box's strings other than the Preferences', by its element name
    /// (`DoSaveOrNot`, …).
    pub fn dialog(&self, key: &str) -> Option<&Page> {
        self.dialogs.get(key)
    }

    /// A `<MiscStrings>` value by its element name, the first one in the file
    /// (`firstChildElement`), as `getLocalizedStrFromID` reads it.
    pub fn misc(&self, id: &str) -> Option<&str> {
        self.misc.get(id)?.as_deref()
    }

    /// A message box's title and message, by its element name (`DocReloadWarning`, …).
    pub fn message(&self, key: &str) -> Option<(&str, &str)> {
        self.messages
            .get(key)
            .map(|(title, message)| (title.as_str(), message.as_str()))
    }
}

/// The Localization list's name for a file name, ignoring case (`Parameters.cpp:856-864`).
pub fn language_of(filename: &str) -> Option<&'static str> {
    LOCALIZATIONS
        .iter()
        .find(|(_, file)| file.eq_ignore_ascii_case(filename))
        .map(|(lang, _)| *lang)
}

/// The sub-menu id at a menu position (`MenuPosition::getMenuPosition`, `localization.cpp:122-133`):
/// `x` the top-level menu, `y` the item in it, `z` the item in that, or -1.
pub fn sub_menu_id(x: i32, y: i32, z: i32) -> Option<&'static str> {
    MENU_POSITIONS
        .iter()
        .find(|(px, py, pz, _)| (*px, *py, *pz) == (x, y, z))
        .map(|(.., id)| *id)
}

/// A menu or dialog string as a macOS label: Windows' mnemonic markers removed, `&&` kept as one
/// `&`, and a trailing `(&X)` (the form CJK files use) dropped.
pub fn plain(name: &str) -> String {
    let name = match name.rfind("(&") {
        Some(at) if name[at..].chars().count() == 4 && name.ends_with(')') => name[..at].trim_end(),
        _ => name,
    };
    let mut out = String::with_capacity(name.len());
    let mut chars = name.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '&' {
            if chars.peek() == Some(&'&') {
                chars.next();
                out.push('&');
            }
            continue;
        }
        out.push(c);
    }
    out
}

/// The languages Notepad++ lists, with their file names (`localizationString.h:18-115`).
pub const LOCALIZATIONS: &[(&str, &str)] = &[
    ("English", "english.xml"),
    ("English (customizable)", "english_customizable.xml"),
    ("Français", "french.xml"),
    ("台灣繁體", "taiwaneseMandarin.xml"),
    ("中文简体", "chineseSimplified.xml"),
    ("한국어", "korean.xml"),
    ("日本語", "japanese.xml"),
    ("Deutsch", "german.xml"),
    ("Español", "spanish.xml"),
    ("Italiano", "italian.xml"),
    ("Português", "portuguese.xml"),
    ("Português (Brasil)", "brazilian_portuguese.xml"),
    ("Nederlands", "dutch.xml"),
    ("Русский", "russian.xml"),
    ("Polski", "polish.xml"),
    ("Català", "catalan.xml"),
    ("Česky", "czech.xml"),
    ("Magyar", "hungarian.xml"),
    ("Română", "romanian.xml"),
    ("Türkçe", "turkish.xml"),
    ("فارسی", "farsi.xml"),
    ("Українська", "ukrainian.xml"),
    ("עברית", "hebrew.xml"),
    ("Nynorsk", "nynorsk.xml"),
    ("Norsk", "norwegian.xml"),
    ("Occitan", "occitan.xml"),
    ("ไทย", "thai.xml"),
    ("Furlan", "friulian.xml"),
    ("العربية", "arabic.xml"),
    ("Suomi", "finnish.xml"),
    ("Lietuvių", "lithuanian.xml"),
    ("Ελληνικά", "greek.xml"),
    ("Svenska", "swedish.xml"),
    ("Galego", "galician.xml"),
    ("Slovenščina", "slovenian.xml"),
    ("Slovenčina", "slovak.xml"),
    ("Dansk", "danish.xml"),
    ("Estremeñu", "extremaduran.xml"),
    ("Žemaitiu ruoda", "samogitian.xml"),
    ("Български", "bulgarian.xml"),
    ("Bahasa Indonesia", "indonesian.xml"),
    ("Gjuha shqipe", "albanian.xml"),
    ("Hrvatski", "croatian.xml"),
    ("ქართული ენა", "georgian.xml"),
    ("Euskara", "basque.xml"),
    ("Español (Argentina)", "spanish_ar.xml"),
    ("Беларуская мова", "belarusian.xml"),
    ("Srpski", "serbian.xml"),
    ("Cрпски", "serbianCyrillic.xml"),
    ("Bahasa Melayu", "malay.xml"),
    ("മലയാളം", "malayalam.xml"),
    ("Lëtzebuergesch", "luxembourgish.xml"),
    ("Tagalog", "tagalog.xml"),
    ("Afrikaans", "afrikaans.xml"),
    ("Қазақша", "kazakh.xml"),
    ("O‘zbekcha", "uzbek.xml"),
    ("Ўзбекча", "uzbekCyrillic.xml"),
    ("Кыргыз тили", "kyrgyz.xml"),
    ("Македонски јазик", "macedonian.xml"),
    ("latviešu valoda", "latvian.xml"),
    ("தமிழ்", "tamil.xml"),
    ("Azərbaycan dili", "azerbaijani.xml"),
    ("Bosanski", "bosnian.xml"),
    ("Esperanto", "esperanto.xml"),
    ("Zeneize", "ligurian.xml"),
    ("हिन्दी", "hindi.xml"),
    ("Sardu", "sardinian.xml"),
    ("ئۇيغۇرچە", "uyghur.xml"),
    ("తెలుగు", "telugu.xml"),
    ("aragonés", "aragonese.xml"),
    ("বাংলা", "bengali.xml"),
    ("සිංහල", "sinhala.xml"),
    ("Taqbaylit", "kabyle.xml"),
    ("मराठी", "marathi.xml"),
    ("tiếng Việt", "vietnamese.xml"),
    ("Aranés", "aranese.xml"),
    ("ગુજરાતી", "gujarati.xml"),
    ("Монгол хэл", "mongolian.xml"),
    ("اُردُو\u{200e}", "urdu.xml"),
    ("ಕನ್ನಡ\u{200e}", "kannada.xml"),
    ("Cymraeg", "welsh.xml"),
    ("eesti keel", "estonian.xml"),
    ("Тоҷик", "tajikCyrillic.xml"),
    ("татарча", "tatar.xml"),
    ("ਪੰਜਾਬੀ", "punjabi.xml"),
    ("Corsu", "corsican.xml"),
    ("Brezhoneg", "breton.xml"),
    ("کوردی\u{202c}", "kurdish.xml"),
    ("Pig Latin", "piglatin.xml"),
    ("Zulu", "zulu.xml"),
    ("Vèneto", "venetian.xml"),
    ("Gaeilge", "irish.xml"),
    ("नेपाली", "nepali.xml"),
    ("香港繁體", "hongKongCantonese.xml"),
    ("Аԥсуа бызшәа", "abkhazian.xml"),
];
/// The menu positions a `menuId` or `subMenuId` names (`g_menuFolderPositions`,
/// `localization.cpp:41-119`); positions count separators, as Windows menus do.
pub const MENU_POSITIONS: &[(i32, i32, i32, &str)] = &[
    (0, -1, -1, "file"),
    (1, -1, -1, "edit"),
    (2, -1, -1, "search"),
    (3, -1, -1, "view"),
    (4, -1, -1, "encoding"),
    (5, -1, -1, "language"),
    (6, -1, -1, "settings"),
    (7, -1, -1, "tools"),
    (8, -1, -1, "macro"),
    (9, -1, -1, "run"),
    (10, -1, -1, "Plugins"),
    (11, -1, -1, "Window"),
    (0, 2, -1, "file-openFolder"),
    (0, 13, -1, "file-closeMore"),
    (0, 22, -1, "file-recentFiles"),
    (1, 11, -1, "edit-insert"),
    (1, 12, -1, "edit-copyToClipboard"),
    (1, 13, -1, "edit-indent"),
    (1, 14, -1, "edit-convertCaseTo"),
    (1, 15, -1, "edit-lineOperations"),
    (1, 16, -1, "edit-comment"),
    (1, 17, -1, "edit-autoCompletion"),
    (1, 18, -1, "edit-eolConversion"),
    (1, 19, -1, "edit-blankOperations"),
    (1, 20, -1, "edit-pasteSpecial"),
    (1, 21, -1, "edit-onSelection"),
    (1, 23, -1, "edit-multiSelectALL"),
    (1, 24, -1, "edit-multiSelectNext"),
    (1, 33, -1, "edit-readonlyInNotepad++"),
    (2, 18, -1, "search-changeHistory"),
    (2, 20, -1, "search-markAll"),
    (2, 21, -1, "search-markOne"),
    (2, 22, -1, "search-unmarkAll"),
    (2, 23, -1, "search-jumpUp"),
    (2, 24, -1, "search-jumpDown"),
    (2, 25, -1, "search-copyStyledText"),
    (2, 27, -1, "search-bookmark"),
    (3, 5, -1, "view-currentFileIn"),
    (3, 7, -1, "view-showSymbol"),
    (3, 8, -1, "view-zoom"),
    (3, 9, -1, "view-moveCloneDocument"),
    (3, 10, -1, "view-tab"),
    (3, 19, -1, "view-collapseLevel"),
    (3, 20, -1, "view-uncollapseLevel"),
    (3, 24, -1, "view-project"),
    (4, 5, -1, "encoding-characterSets"),
    (4, 5, 0, "encoding-arabic"),
    (4, 5, 1, "encoding-baltic"),
    (4, 5, 2, "encoding-celtic"),
    (4, 5, 3, "encoding-cyrillic"),
    (4, 5, 4, "encoding-centralEuropean"),
    (4, 5, 5, "encoding-chinese"),
    (4, 5, 6, "encoding-easternEuropean"),
    (4, 5, 7, "encoding-greek"),
    (4, 5, 8, "encoding-hebrew"),
    (4, 5, 9, "encoding-japanese"),
    (4, 5, 10, "encoding-korean"),
    (4, 5, 11, "encoding-northEuropean"),
    (4, 5, 12, "encoding-thai"),
    (4, 5, 13, "encoding-turkish"),
    (4, 5, 14, "encoding-westernEuropean"),
    (4, 5, 15, "encoding-vietnamese"),
    (5, 25, -1, "language-userDefinedLanguage"),
    (6, 4, -1, "settings-import"),
    (7, 0, -1, "tools-md5"),
    (7, 1, -1, "tools-sha1"),
    (7, 2, -1, "tools-sha256"),
    (7, 3, -1, "tools-sha512"),
    (11, 0, -1, "window-sortby"),
];
