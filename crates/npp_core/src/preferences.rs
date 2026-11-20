//! The Preferences dialog's pages and controls as data (`IDM_SETTING_PREFERENCE`; chapter
//! `docs/spec/08-preferences.md`, PREF-*). The page list is `PreferenceDlg::run_dlgProc`'s
//! (`WinControls/Preference/preferenceDlg.cpp:313-336`); each control's label and resource ID are
//! `preference.rc`'s and `preference_rc.h`'s, so nativeLang can name it (`<Item id=…>`).

use crate::formats::config;
use crate::formats::native_lang::plain;

/// What a control does to its field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A check box: `on` when checked, `off` when not.
    Check { on: &'static str, off: &'static str },
    /// One radio button, or one item of a drop-down list: the field takes `value`.
    Radio { value: &'static str },
    /// A number, stepped within `min..=max`.
    Number { min: i64, max: i64 },
    /// A text box: the field takes what is typed, at most `max` characters (the `WM_GETTEXT`
    /// buffer less its NUL).
    Text { max: usize },
    /// A radio button picked while the number in the field is above 0; a click sets `default`
    /// when it is not ("Customize Maximum Length", `preferenceDlg.cpp:4296-4309`).
    Custom { default: i64 },
    /// A one-character box whose field keeps the character's number (`EM_LIMITTEXT` 1 and
    /// `static_cast<char>`, `preferenceDlg.cpp:6547-6552`, `:6640-6653`).
    Char,
}

/// A control Tessera performs: it changes one `config.xml` field.
#[derive(Clone, Copy, Debug)]
pub struct Control {
    /// The resource ID nativeLang names it by; 0 for a list item, which nativeLang does not name.
    pub id: u32,
    pub label: &'static str,
    pub entry: &'static str,
    pub attr: Option<&'static str>,
    pub kind: Kind,
}

/// One page of the list.
#[derive(Clone, Copy, Debug)]
pub struct Page {
    /// The English title (`preferenceDlg.cpp:313-336`).
    pub title: &'static str,
    /// The nativeLang element under `<Preference>` that renames it.
    pub key: &'static str,
    pub controls: &'static [Control],
}

const fn check(
    id: u32,
    label: &'static str,
    entry: &'static str,
    attr: Option<&'static str>,
    on: &'static str,
    off: &'static str,
) -> Control {
    Control {
        id,
        label,
        entry,
        attr,
        kind: Kind::Check { on, off },
    }
}

const fn radio(
    id: u32,
    label: &'static str,
    entry: &'static str,
    attr: Option<&'static str>,
    value: &'static str,
) -> Control {
    Control {
        id,
        label,
        entry,
        attr,
        kind: Kind::Radio { value },
    }
}

const fn number(
    id: u32,
    label: &'static str,
    entry: &'static str,
    attr: Option<&'static str>,
    min: i64,
    max: i64,
) -> Control {
    Control {
        id,
        label,
        entry,
        attr,
        kind: Kind::Number { min, max },
    }
}

const fn page(title: &'static str, key: &'static str, controls: &'static [Control]) -> Page {
    Page {
        title,
        key,
        controls,
    }
}

const NDDS: &str = "NewDocDefaultSettings";
const AC: &str = "auto-completion";
const SPV: &str = "ScintillaPrimaryView";
const SE: &str = "searchEngine";

/// The pages, in Notepad++'s order.
pub const PAGES: &[Page] = &[
    page("General", "Global", &[]),
    page("Toolbar", "Toolbar", &[]),
    page("Tab Bar", "Tabbar", &[]),
    // `preference.rc:125-133`: Caret Settings, Width (`IDC_WIDTH_COMBO` items 0–3, Block, Block
    // After, `preferenceDlg.cpp`) and Blink rate, whose only honored value is off (0).
    page(
        "Editing 1",
        "Scintillas",
        &[
            radio(0, "0", "Caret", Some("width"), "0"),
            radio(0, "1", "Caret", Some("width"), "1"),
            radio(0, "2", "Caret", Some("width"), "2"),
            radio(0, "3", "Caret", Some("width"), "3"),
            radio(0, "Block", "Caret", Some("width"), "4"),
            radio(0, "Block After", "Caret", Some("width"), "5"),
            check(6219, "Blink rate:", "Caret", Some("blinkRate"), "600", "0"),
        ],
    ),
    page("Editing 2", "Scintillas2", &[]),
    page("Dark Mode", "DarkMode", &[]),
    // `preference.rc:237`: Line Number, Display.
    page(
        "Margins/Border/Edge",
        "MarginsBorderEdge",
        &[check(
            6206,
            "Display",
            SPV,
            Some("lineNumberMargin"),
            "show",
            "hide",
        )],
    ),
    // `preference.rc:262-271`. ANSI is not offered: on the UTF-8 code page the reader makes it
    // UTF-8 with BOM (CFG-READ, `Parameters.cpp:6540-6547`).
    page(
        "New Document",
        "NewDoc",
        &[
            radio(6402, "Windows (CR LF)", NDDS, Some("format"), "0"),
            radio(6403, "Unix (LF)", NDDS, Some("format"), "2"),
            radio(6404, "Macintosh (CR)", NDDS, Some("format"), "1"),
            radio(6407, "UTF-8", NDDS, Some("encoding"), "4"),
            radio(6408, "UTF-8 with BOM", NDDS, Some("encoding"), "1"),
            radio(
                6409,
                "UTF-16 Big Endian with BOM",
                NDDS,
                Some("encoding"),
                "2",
            ),
            radio(
                6410,
                "UTF-16 Little Endian with BOM",
                NDDS,
                Some("encoding"),
                "3",
            ),
        ],
    ),
    page("Default Directory", "DefaultDir", &[]),
    // `preference.rc` Recent Files History, `RecentFilesHistorySubDlg::run_dlgProc`
    // (`preferenceDlg.cpp:4085-4313`): the max at most 30 (`NB_MAX_LRF_FILE`), "Don't check"
    // the opposite of `CheckHistoryFiles`, the length -1 (full path), 0 (file name) or 1–259.
    page(
        "Recent Files History",
        "RecentFilesHistory",
        &[
            number(
                6306,
                "Max. number of entries:",
                "History",
                Some("nbMaxFile"),
                0,
                30,
            ),
            check(
                6305,
                "Don't check at launch time",
                "CheckHistoryFiles",
                None,
                "no",
                "yes",
            ),
            check(
                6424,
                "In Submenu",
                "History",
                Some("inSubMenu"),
                "yes",
                "no",
            ),
            radio(6425, "Only File Name", "History", Some("customLength"), "0"),
            radio(
                6426,
                "Full File Name Path",
                "History",
                Some("customLength"),
                "-1",
            ),
            Control {
                id: 6427,
                label: "Customize Maximum Length:",
                entry: "History",
                attr: Some("customLength"),
                kind: Kind::Custom {
                    default: crate::recent_files::DEFAULT_CUSTOM_LENGTH,
                },
            },
            number(6463, "", "History", Some("customLength"), 1, 259),
        ],
    ),
    page("File Association", "FileAssoc", &[]),
    page("Language", "Language", &[]),
    // `preference.rc:339-349`: Indent size, Indent using, Auto-indent.
    page(
        "Indentation",
        "Indentation",
        &[
            number(6303, "Indent size:", "TabSetting", Some("size"), 1, 127),
            radio(
                6311,
                "Tab character",
                "TabSetting",
                Some("replaceBySpace"),
                "no",
            ),
            radio(
                6302,
                "Space character(s)",
                "TabSetting",
                Some("replaceBySpace"),
                "yes",
            ),
            radio(7162, "None", "MaintainIndent", None, "0"),
            radio(7163, "Basic", "MaintainIndent", None, "1"),
            radio(7164, "Advanced", "MaintainIndent", None, "2"),
        ],
    ),
    page("Highlighting", "Highlighting", &[]),
    page("Print", "Print", &[]),
    page("Searching", "Searching", &[]),
    page("Backup", "Backup", &[]),
    // `preference.rc:485-502`. The check turns typing's list off (0) or on as both (3).
    page(
        "Auto-Completion",
        "AutoCompletion",
        &[
            check(
                6808,
                "Enable auto-completion on each input",
                AC,
                Some("autoCAction"),
                "3",
                "0",
            ),
            radio(6809, "Function completion", AC, Some("autoCAction"), "1"),
            radio(6810, "Word completion", AC, Some("autoCAction"), "2"),
            radio(
                6816,
                "Function and word completion",
                AC,
                Some("autoCAction"),
                "3",
            ),
            number(6811, "From", AC, Some("triggerFromNbChar"), 1, 9),
            check(
                6824,
                "Ignore numbers",
                AC,
                Some("autoCIgnoreNumbers"),
                "yes",
                "no",
            ),
        ],
    ),
    page("Multi-Instance & Date", "MultiInstance", &[]),
    // `preference.rc:557-576`, `DelimiterSubDlg::run_dlgProc` (`preferenceDlg.cpp:6529-6705`):
    // the word characters (EDIT-WORD-1) and Ctrl+double-click's delimiters. The two delimiter
    // boxes take the ids of their labels, "Open" and "Close", which name them.
    page(
        "Delimiter",
        "Delimiter",
        &[
            radio(
                6162,
                "Use default Word character list as it is",
                "wordCharList",
                Some("useDefault"),
                "yes",
            ),
            radio(
                6163,
                "Add your character as part of word",
                "wordCharList",
                Some("useDefault"),
                "no",
            ),
            Control {
                id: 6164,
                label: "",
                entry: "wordCharList",
                attr: Some("charsAdded"),
                // `GetDlgItemTextA(…, MAX_PATH-1)`: at most 258 characters.
                kind: Kind::Text { max: 258 },
            },
            Control {
                id: 6252,
                label: "Open",
                entry: "delimiterSelection",
                attr: Some("leftmostDelimiter"),
                kind: Kind::Char,
            },
            Control {
                id: 6255,
                label: "Close",
                entry: "delimiterSelection",
                attr: Some("rightmostDelimiter"),
                kind: Kind::Char,
            },
            check(
                6256,
                "Allow on several lines",
                "delimiterSelection",
                Some("delimiterSelectionOnEntireDocument"),
                "yes",
                "no",
            ),
        ],
    ),
    page("Performance", "Performance", &[]),
    page("Cloud & Link", "Cloud", &[]),
    // `preference.rc:603-609`, `SearchEngineSubDlg::run_dlgProc` (`preferenceDlg.cpp:7131-7232`):
    // the choice is `SearchEngineChoice` (`Parameters.h:877`); the text box sets the custom URL
    // on each change (`EN_CHANGE`, `:7183-7189`) into a `MAX_PATH` buffer.
    page(
        "Search Engine",
        "SearchEngine",
        &[
            radio(6272, "DuckDuckGo", SE, Some("searchEngineChoice"), "1"),
            radio(6273, "Google", SE, Some("searchEngineChoice"), "2"),
            radio(6275, "Yahoo!", SE, Some("searchEngineChoice"), "4"),
            radio(6279, "Stack Overflow", SE, Some("searchEngineChoice"), "5"),
            radio(
                6276,
                "Set your search engine here:",
                SE,
                Some("searchEngineChoice"),
                "0",
            ),
            Control {
                id: 6277,
                label: "",
                entry: SE,
                attr: Some("searchEngineCustom"),
                kind: Kind::Text { max: 259 },
            },
        ],
    ),
    page("MISC.", "MISC", &[]),
];

/// General's Localization group (`IDC_LOCALIZATION_GB_STATIC`, `preference_rc.h:68`), which
/// Tessera performs as the language list (L10N-SWITCH-1).
pub const LOCALIZATION: u32 = 6123;

/// One of the page's items Tessera does not perform, in the order of the localization file's
/// `<Dialog><Preference><key>` (PREF-CTRL-2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    /// A group box or static text: a heading.
    Heading(String),
    /// A control: shown disabled, its tooltip the reason.
    Disabled {
        label: String,
        tooltip: &'static str,
    },
}

/// The rows of `page` for its localization `items` (`<Item id name>`): every item but the
/// page's own controls and the Localization group, a static as a heading and any other control
/// disabled.
pub fn rows(page: &Page, items: &[(u32, String)]) -> Vec<Row> {
    items
        .iter()
        .filter(|(id, _)| *id != LOCALIZATION && !page.controls.iter().any(|c| c.id == *id))
        .map(|(id, name)| {
            let label = plain(name);
            if LABEL_IDS.contains(id) && *id != AUTO_UPDATER {
                Row::Heading(label)
            } else {
                Row::Disabled {
                    label,
                    tooltip: reason(*id),
                }
            }
        })
        .collect()
}

/// MISC.'s "Auto-updater:" (`IDC_AUTOUPDATE_STATIC`, `preference_rc.h:293`), the label of the
/// drop-down the file names only by its elements: shown as the disabled control.
const AUTO_UPDATER: u32 = 6365;

/// Why a control is disabled: the auto-updater gives its field's reason, every other control
/// the general one.
fn reason(id: u32) -> &'static str {
    match id {
        AUTO_UPDATER => config::effect("noUpdate", None),
        _ => {
            "Tessera does not perform this control; config.xml keeps its field as Notepad++ wrote it (docs/spec/02-formats/config.md)."
        }
    }
}

/// The label of `control` in the localization file's page `items`, else its English label.
pub fn label(control: &Control, items: &[(u32, String)]) -> String {
    items
        .iter()
        .find(|(id, _)| control.id != 0 && *id == control.id)
        .map(|(_, name)| plain(name))
        .unwrap_or_else(|| control.label.to_owned())
}

/// The group boxes and static texts of `preference_rc.h`: the `IDC_*` names with `STATIC` or
/// `GB` in them.
pub const LABEL_IDS: &[u32] = &[
    6011, 6014, 6123, 6125, 6126, 6131, 6133, 6136, 6138, 6151, 6161, 6171, 6181, 6201, 6208, 6209,
    6210, 6211, 6212, 6216, 6217, 6219, 6221, 6222, 6227, 6231, 6232, 6237, 6242, 6243, 6244, 6247,
    6251, 6252, 6260, 6261, 6262, 6264, 6271, 6291, 6295, 6301, 6303, 6304, 6306, 6308, 6310, 6312,
    6318, 6322, 6324, 6329, 6333, 6337, 6344, 6351, 6354, 6363, 6365, 6401, 6405, 6411, 6413, 6419,
    6423, 6429, 6462, 6464, 6505, 6506, 6508, 6511, 6521, 6602, 6607, 6612, 6613, 6614, 6615, 6651,
    6655, 6708, 6709, 6710, 6711, 6719, 6720, 6721, 6722, 6725, 6727, 6728, 6801, 6802, 6817, 6858,
    6859, 6860, 6863, 6866, 6910, 6916, 7135, 7141, 7144, 7146, 7161, 7165, 7166, 7168,
];

/// Whether `control` shows as set (checked, or the radio picked) for the field's `value`.
pub fn is_set(control: &Control, value: &str) -> bool {
    match control.kind {
        // Any value but `off` is checked: a blink rate of 250 is on, as `autoCAction` 2 is.
        Kind::Check { off, .. } => value != off,
        Kind::Radio { value: v } => value == v,
        Kind::Custom { .. } => value.trim().parse::<i64>().is_ok_and(|n| n > 0),
        Kind::Number { .. } | Kind::Text { .. } | Kind::Char => false,
    }
}

/// The raw value typed text gives a text box's field: at most `max` characters.
pub fn typed(control: &Control, text: &str) -> String {
    match control.kind {
        Kind::Text { max } => text.chars().take(max).collect(),
        // The first character's low byte, as `static_cast<char>` keeps it; none is NUL, which
        // the next read drops for the default (`Parameters.cpp:6909-6914`).
        Kind::Char => text
            .chars()
            .next()
            .map_or(0, |c| (c as u32) & 0xFF)
            .to_string(),
        _ => text.to_owned(),
    }
}

/// What a box shows for the field's `value`: a [`Kind::Char`] box its character.
pub fn shown(control: &Control, value: &str) -> String {
    match control.kind {
        Kind::Char => value
            .trim()
            .parse::<u8>()
            .ok()
            .filter(|&b| b != 0)
            .map(|b| char::from(b).to_string())
            .unwrap_or_default(),
        _ => value.to_owned(),
    }
}

/// `IDM_EDIT_SEARCHONINTERNET`'s URL (`NppCommands.cpp:845-885`) for config.xml's
/// `searchEngineChoice` and `searchEngineCustom`, with `$(CURRENT_WORD)` and the other Run
/// variables still in it. A custom URL loses its white space and must start with `http://` or
/// `https://`, else Google's is used; Bing, retired, is DuckDuckGo.
pub fn search_engine_url(choice: &str, custom: &str) -> String {
    const GOOGLE: &str = "https://www.google.com/search?q=$(CURRENT_WORD)";
    match choice.trim().parse::<i32>().unwrap_or(2) {
        0 => {
            let url: String = custom.chars().filter(|c| !c.is_whitespace()).collect();
            if url.starts_with("http://") || url.starts_with("https://") {
                url
            } else {
                GOOGLE.to_owned()
            }
        }
        1 | 3 => "https://duckduckgo.com/?q=$(CURRENT_WORD)".to_owned(),
        4 => "https://search.yahoo.com/search?q=$(CURRENT_WORD)".to_owned(),
        5 => "https://stackoverflow.com/search?q=$(CURRENT_WORD)".to_owned(),
        _ => GOOGLE.to_owned(),
    }
}

/// `SearchEngineSubDlg`'s `WM_INITDIALOG` (`preferenceDlg.cpp:7138-7149`): a custom choice with
/// no URL becomes Google, and Bing becomes DuckDuckGo; None when the choice stays.
pub fn search_engine_on_open(choice: &str, custom: &str) -> Option<&'static str> {
    match choice.trim() {
        "0" if custom.is_empty() => Some("2"),
        "3" => Some("1"),
        _ => None,
    }
}

/// The raw value a click on `control` gives the field, now `value`; `step` for a number (-1 or 1).
pub fn clicked(control: &Control, value: &str, step: i64) -> String {
    match control.kind {
        Kind::Check { on, off } => if is_set(control, value) { off } else { on }.to_owned(),
        Kind::Radio { value } => value.to_owned(),
        Kind::Number { min, max } => {
            let now: i64 = value.parse().unwrap_or(min);
            (now + step).clamp(min, max).to_string()
        }
        Kind::Text { .. } | Kind::Char => value.to_owned(),
        Kind::Custom { default } => {
            if is_set(control, value) {
                value.to_owned()
            } else {
                default.to_string()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formats::config::{Config, field_index};
    use crate::formats::native_lang::NativeLang;

    /// The delimiter boxes keep a character's number, as `static_cast<char>` does; an empty box
    /// is NUL.
    #[test]
    fn delimiter_boxes_keep_numbers() {
        let page = PAGES
            .iter()
            .find(|page| page.key == "Delimiter")
            .expect("page");
        let open = page.controls.iter().find(|c| c.id == 6252).expect("open");
        assert_eq!(typed(open, "["), "91");
        assert_eq!(typed(open, ""), "0");
        assert_eq!(shown(open, "40"), "(");
        assert_eq!(shown(open, "0"), "");
    }

    /// "Customize Maximum Length" is picked while the length is above 0, and a click from the
    /// full path or the file name sets 100 (`preferenceDlg.cpp:4296-4309`), keeping a length
    /// already set.
    #[test]
    fn custom_length_radio() {
        let page = PAGES
            .iter()
            .find(|page| page.key == "RecentFilesHistory")
            .expect("page");
        let custom = page.controls.iter().find(|c| c.id == 6427).expect("radio");
        assert!(!is_set(custom, "-1") && !is_set(custom, "0") && is_set(custom, "40"));
        assert_eq!(clicked(custom, "-1", 0), "100");
        assert_eq!(clicked(custom, "40", 0), "40");
        let dont_check = page.controls.iter().find(|c| c.id == 6305).expect("check");
        assert!(
            is_set(dont_check, "no"),
            "Don't check is CheckHistoryFiles off"
        );
        assert_eq!(clicked(dont_check, "no", 0), "yes");
    }

    /// PREF-PAGE-1: Notepad++'s 24 pages, in its order (`preferenceDlg.cpp:313-336`).
    #[test]
    fn pages_are_notepad_plus_plus_list() {
        let titles: Vec<_> = PAGES.iter().map(|page| page.title).collect();
        assert_eq!(
            titles,
            [
                "General",
                "Toolbar",
                "Tab Bar",
                "Editing 1",
                "Editing 2",
                "Dark Mode",
                "Margins/Border/Edge",
                "New Document",
                "Default Directory",
                "Recent Files History",
                "File Association",
                "Language",
                "Indentation",
                "Highlighting",
                "Print",
                "Searching",
                "Backup",
                "Auto-Completion",
                "Multi-Instance & Date",
                "Delimiter",
                "Performance",
                "Cloud & Link",
                "Search Engine",
                "MISC.",
            ]
        );
    }

    /// Every control names a field, and every value it gives is one the reader takes.
    #[test]
    fn controls_set_real_fields() {
        for page in PAGES {
            for control in page.controls {
                assert!(
                    field_index(control.entry, control.attr).is_some(),
                    "{control:?}"
                );
                let mut config = Config::default();
                let value = config
                    .value(control.entry, control.attr)
                    .expect("value")
                    .to_owned();
                let raw = clicked(control, &value, 1);
                config.set(control.entry, control.attr, &raw);
                assert_eq!(
                    config.value(control.entry, control.attr),
                    Some(raw.as_str()),
                    "{control:?}"
                );
            }
        }
    }

    const ENGLISH: &[u8] = include_bytes!("../tests/fixtures/nativeLang/english.xml");
    const FRENCH: &[u8] = include_bytes!("../tests/fixtures/nativeLang/french.xml");

    fn page_rows(lang: &[u8], title: &str) -> Vec<Row> {
        let lang = NativeLang::parse(lang).expect("parses");
        let page = PAGES.iter().find(|p| p.title == title).expect("page");
        rows(page, &lang.page(page.key).expect("strings").items)
    }

    /// PREF-CTRL-2: the controls Tessera does not perform carry Notepad++'s own label, disabled
    /// with a reason; statics are headings; performed controls are not listed.
    #[test]
    fn unperformed_controls_carry_notepad_plus_plus_labels() {
        let rows = page_rows(ENGLISH, "Indentation");
        assert!(rows.contains(&Row::Disabled {
            label: "Backspace key unindents instead of removing single space".to_owned(),
            tooltip: reason(6512),
        }));
        assert!(rows.contains(&Row::Heading("Indent Settings".to_owned())));
        assert!(
            !rows.iter().any(|row| matches!(row, Row::Disabled { label, .. } | Row::Heading(label) if label == "Indent size:")),
            "a performed control is not listed"
        );
        let update = page_rows(ENGLISH, "MISC.")
            .into_iter()
            .find_map(|row| match row {
                Row::Disabled { label, tooltip } if label == "Auto-updater:" => Some(tooltip),
                _ => None,
            })
            .expect("the auto-updater is disabled");
        assert!(update.contains("no network"), "{update}");
        let general = page_rows(ENGLISH, "General");
        assert!(general.contains(&Row::Heading("Menu".to_owned())));
        assert!(
            !general
                .iter()
                .any(|row| row == &Row::Heading("Localization".to_owned())),
            "Localization is performed"
        );
    }

    /// L10N-DLG-1: a translated file names the controls and the disabled rows.
    #[test]
    fn labels_follow_the_localization_file() {
        let french = NativeLang::parse(FRENCH).expect("parses");
        let indentation = PAGES
            .iter()
            .find(|p| p.title == "Indentation")
            .expect("page");
        let items = &french.page(indentation.key).expect("strings").items;
        let size = &indentation.controls[0];
        assert_ne!(label(size, items), "Indent size:");
        assert_eq!(label(size, &[]), "Indent size:", "English without a file");
        let caret = &PAGES[3].controls[0];
        assert_eq!(label(caret, items), "0", "a list item keeps its label");
        assert!(
            page_rows(FRENCH, "Indentation")
                .iter()
                .all(|row| match row {
                    Row::Heading(label) | Row::Disabled { label, .. } => !label.contains('&'),
                })
        );
    }

    #[test]
    fn clicks_toggle_pick_and_step() {
        let blink = &PAGES[3].controls[6];
        assert_eq!(clicked(blink, "600", 0), "0");
        assert_eq!(clicked(blink, "0", 0), "600");
        assert_eq!(clicked(blink, "250", 0), "0", "any non-zero rate is on");
        let size = PAGES
            .iter()
            .flat_map(|p| p.controls)
            .find(|c| c.attr == Some("size"))
            .expect("size");
        assert_eq!(clicked(size, "4", 1), "5");
        assert_eq!(clicked(size, "1", -1), "1");
        assert_eq!(clicked(size, "127", 1), "127");
        let enable = PAGES
            .iter()
            .flat_map(|p| p.controls)
            .find(|c| c.id == 6808)
            .expect("enable");
        assert!(is_set(enable, "2"), "word completion is enabled");
        assert_eq!(clicked(enable, "2", 0), "0");
        assert_eq!(clicked(enable, "0", 0), "3");
    }

    #[test]
    fn search_engine_urls() {
        let word = "$(CURRENT_WORD)";
        assert_eq!(
            search_engine_url("2", ""),
            format!("https://www.google.com/search?q={word}")
        );
        assert_eq!(
            search_engine_url("1", ""),
            format!("https://duckduckgo.com/?q={word}")
        );
        assert_eq!(search_engine_url("3", ""), search_engine_url("1", ""));
        assert_eq!(
            search_engine_url("4", ""),
            format!("https://search.yahoo.com/search?q={word}")
        );
        assert_eq!(
            search_engine_url("5", ""),
            format!("https://stackoverflow.com/search?q={word}")
        );
        assert_eq!(
            search_engine_url("0", " https://ex ample.org/?s=$(CURRENT_WORD) "),
            "https://example.org/?s=$(CURRENT_WORD)"
        );
        assert_eq!(
            search_engine_url("0", "ftp://x"),
            search_engine_url("2", "")
        );
        assert_eq!(search_engine_url("0", ""), search_engine_url("2", ""));
        assert_eq!(search_engine_on_open("0", ""), Some("2"));
        assert_eq!(search_engine_on_open("0", "https://x"), None);
        assert_eq!(search_engine_on_open("3", ""), Some("1"));
        let custom = PAGES
            .iter()
            .flat_map(|p| p.controls)
            .find(|c| c.id == 6277)
            .expect("the URL box");
        assert_eq!(typed(custom, &"x".repeat(300)).len(), 259);
    }
}
