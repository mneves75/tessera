//! The Preferences dialog's pages and controls as data (`IDM_SETTING_PREFERENCE`; chapter
//! `docs/spec/08-preferences.md`, PREF-*). The page list is `PreferenceDlg::run_dlgProc`'s
//! (`WinControls/Preference/preferenceDlg.cpp:313-336`); each control's label and resource ID are
//! `preference.rc`'s and `preference_rc.h`'s, so nativeLang can name it (`<Item id=…>`).

use crate::formats::config;
use crate::formats::native_lang::plain;
use crate::theme::Appearance;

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

impl Control {
    /// The field it reads and writes in dark mode when `dark`: the Toolbar page's icon sets are
    /// `DarkMode`'s field for the mode (`NppDarkMode::setToolbarIconSet(n,
    /// NppDarkMode::isEnabled())`, `preferenceDlg.cpp:1181-1216`; VIEW-TOOLBAR-1).
    pub fn field(&self, dark: bool) -> (&'static str, Option<&'static str>) {
        match (self.entry, self.attr) {
            ("DarkMode", Some("lightToolBarIconSet")) if dark => {
                ("DarkMode", Some("darkToolBarIconSet"))
            }
            field => field,
        }
    }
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
const AI: &str = "auto-insert";
const SPV: &str = "ScintillaPrimaryView";
const SE: &str = "searchEngine";
/// The light mode's toolbar icon set; [`Control::field`] gives the dark one in dark mode.
const TB_SET: &str = "lightToolBarIconSet";

/// The pages, in Notepad++'s order.
pub const PAGES: &[Page] = &[
    // `preference.rc:49`: the status bar's Hide (`preferenceDlg.cpp:875-880`).
    page(
        "General",
        "Global",
        &[check(6134, "Hi&de", "StatusBar", None, "hide", "show")],
    ),
    // `preference.rc:62-67`, `ToolbarSubDlg::run_dlgProc` (`preferenceDlg.cpp:1174-1216`):
    // Hide, and the icon set (VIEW-TOOLBAR-1).
    page(
        "Toolbar",
        "Toolbar",
        &[
            check(6102, "Hide", "ToolBar", Some("visible"), "no", "yes"),
            radio(6103, "Fluent UI: small", "DarkMode", Some(TB_SET), "0"),
            radio(6104, "Fluent UI: large", "DarkMode", Some(TB_SET), "1"),
            radio(
                6129,
                "Filled Fluent UI: small",
                "DarkMode",
                Some(TB_SET),
                "2",
            ),
            radio(
                6130,
                "Filled Fluent UI: large",
                "DarkMode",
                Some(TB_SET),
                "3",
            ),
            radio(6105, "Standard icons: small", "DarkMode", Some(TB_SET), "4"),
        ],
    ),
    // `preference.rc:92-112`: the controls Zed's tab bar settings perform.
    page(
        "Tab Bar",
        "Tabbar",
        &[
            check(6118, "Hide", "TabBar", Some("hide"), "yes", "no"),
            check(
                6112,
                "Show close button",
                "TabBar",
                Some("closeButton"),
                "yes",
                "no",
            ),
            check(
                6111,
                "Show buttons on inactive tabs",
                "TabBar",
                Some("buttonsOninactiveTabs"),
                "yes",
                "no",
            ),
            // VIEW-TABBAR-1 (`preferenceDlg.cpp:1397-1428`, `:1659-1760`); Lock is drag and
            // drop's inverse.
            // `preference.rc:95-96`, `preferenceDlg.cpp:1598-1620` (VIEW-TABBAR-1).
            check(6120, "Vertical", "TabBar", Some("vertical"), "yes", "no"),
            check(6119, "Multi-line", "TabBar", Some("multiLine"), "yes", "no"),
            check(6107, "Reduce", "TabBar", Some("reduce"), "yes", "no"),
            check(6108, "Lock", "TabBar", Some("dragAndDrop"), "no", "yes"),
            check(
                6109,
                "Change inactive tab color",
                "TabBar",
                Some("drawInactiveTab"),
                "yes",
                "no",
            ),
            check(
                6110,
                "Draw a colored bar",
                "TabBar",
                Some("drawTopBar"),
                "yes",
                "no",
            ),
            check(
                6113,
                "Double click to close",
                "TabBar",
                Some("doubleClick2Close"),
                "yes",
                "no",
            ),
            check(
                6115,
                "Enable pin tab",
                "TabBar",
                Some("pinButton"),
                "yes",
                "no",
            ),
            check(
                6135,
                "Show only pinned button",
                "TabBar",
                Some("showOnlyPinnedButton"),
                "yes",
                "no",
            ),
            check(
                6121,
                "Exit on close the last tab",
                "TabBar",
                Some("quitOnEmpty"),
                "yes",
                "no",
            ),
            number(6137, "", "TabBar", Some("tabCompactLabelLen"), 0, 257),
        ],
    ),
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
            // `preference.rc:145`, EDIT-LINECOPY-1.
            check(
                6214,
                "Enable Copy/Cut Line without selection",
                "ScintillaPrimaryView",
                Some("lineCopyCutWithoutSelection"),
                "yes",
                "no",
            ),
            // `preference.rc:143`, VIEW-FOLD-1.
            check(
                6246,
                "Make current level folding/unfolding commands toggleable",
                "MISC",
                Some("enableFoldCmdToggable"),
                "yes",
                "no",
            ),
        ],
    ),
    // `preference.rc:157-158` (EDIT-SEL-2, EDIT-COLSEL-1).
    page(
        "Editing 2",
        "Scintillas2",
        &[
            check(
                6522,
                "Enable Multi-Editing (Ctrl+Mouse click/selection)",
                "ScintillaPrimaryView",
                Some("multiSelection"),
                "yes",
                "no",
            ),
            check(
                6523,
                "Enable Column Selection to Multi-Editing",
                "ScintillaPrimaryView",
                Some("columnSel2MultiEdit"),
                "yes",
                "no",
            ),
        ],
    ),
    page("Dark Mode", "DarkMode", &[]),
    // `preference.rc:237`: Line Number, Display; `:222-224`, the Border Width slider
    // (`preferenceDlg.cpp:3157-3162`, VIEW-TABBAR-1).
    page(
        "Margins/Border/Edge",
        "MarginsBorderEdge",
        &[
            check(
                6206,
                "Display",
                SPV,
                Some("lineNumberMargin"),
                "show",
                "hide",
            ),
            number(6233, "Border Width", SPV, Some("borderWidth"), 0, 30),
        ],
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
    page(
        "Language",
        "Language",
        &[
            // `preference.rc:321`, LANG-MENU-5.
            check(
                6507,
                "Make language menu compact",
                "langsExcluded",
                Some("langMenuCompact"),
                "yes",
                "no",
            ),
        ],
    ),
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
            // `preference.rc:344`, the [Default] row's (EDIT-BKSP-1).
            check(
                6512,
                "Backspace key unindents instead of removing single space",
                "TabSetting",
                Some("backspaceUnindent"),
                "yes",
                "no",
            ),
        ],
    ),
    page("Highlighting", "Highlighting", &[]),
    page("Print", "Print", &[]),
    // `preference.rc:432-453`; `SearchingSubDlg::run_dlgProc` (`preferenceDlg.cpp:7238-7400`).
    page(
        "Searching",
        "Searching",
        &[
            number(
                6911,
                "Minimum Size for Auto-Checking \"In selection\":",
                "Searching",
                Some("inSelectionAutocheckThreshold"),
                0,
                1024,
            ),
            check(
                6913,
                "Fill Find in Files Directory Field Based On Active Document",
                "Searching",
                Some("fillDirFieldFromActiveDoc"),
                "yes",
                "no",
            ),
            check(
                6908,
                "Fill Find Field with Selected Text",
                "Searching",
                Some("fillFindFieldWithSelected"),
                "yes",
                "no",
            ),
            number(
                6915,
                ": Max Characters to Auto-Fill Find Field from Selection",
                "Searching",
                Some("fillFindWhatThreshold"),
                1,
                16383,
            ),
            check(
                6909,
                "Select Word Under Caret when Nothing Selected",
                "Searching",
                Some("fillFindFieldSelectCaret"),
                "yes",
                "no",
            ),
            check(
                6902,
                "Use Monospaced font in Find dialog (Need to restart Notepad++)",
                "Searching",
                Some("monospacedFontFindDlg"),
                "yes",
                "no",
            ),
            check(
                6903,
                "Find dialog remains open after search that outputs to results window",
                "Searching",
                Some("findDlgAlwaysVisible"),
                "yes",
                "no",
            ),
            check(
                6906,
                "Search Result window: show only one entry per found line if possible",
                "FinderConfig",
                Some("showOnlyOneEntryPerFoundLine"),
                "yes",
                "no",
            ),
            check(
                6917,
                "Find in Files: Prefer on‑disk file content over open buffers",
                "FinderConfig",
                Some("FiF_ignoreunsavedChangesInOpenedFiles"),
                "yes",
                "no",
            ),
        ],
    ),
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
            // Insert Selection and the hint (`preference.rc:492`, `:500-501`).
            check(
                6870,
                "TAB",
                AC,
                Some("insertSelectedItemUseTAB"),
                "yes",
                "no",
            ),
            check(
                6871,
                "ENTER",
                AC,
                Some("insertSelectedItemUseENTER"),
                "yes",
                "no",
            ),
            check(
                6815,
                "Function parameters hint on input",
                AC,
                Some("funcParams"),
                "yes",
                "no",
            ),
            // Auto-Insert (`preference.rc:503-509`, EDIT-PAIR-1).
            check(6852, " (", AI, Some("parentheses"), "yes", "no"),
            check(6853, " [", AI, Some("brackets"), "yes", "no"),
            check(6854, " {", AI, Some("curlyBrackets"), "yes", "no"),
            check(6855, " \"", AI, Some("doubleQuotes"), "yes", "no"),
            check(6856, " '", AI, Some("quotes"), "yes", "no"),
            check(
                6857,
                " html/xml close tag",
                AI,
                Some("htmlXmlTag"),
                "yes",
                "no",
            ),
        ],
    ),
    page(
        "Multi-Instance & Date",
        "MultiInstance",
        &[
            // `preference.rc:535`, EDIT-DATE-2.
            check(
                6175,
                "Reverse default date time order (short && long formats)",
                "insertDateTime",
                Some("reverseDefaultOrder"),
                "yes",
                "no",
            ),
        ],
    ),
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
    page(
        "MISC.",
        "MISC",
        &[
            check(
                6360,
                "Mute all sounds",
                "MISC",
                Some("muteSounds"),
                "yes",
                "no",
            ),
            // `preference.rc:646` (VIEW-PEEK-1).
            check(
                6345,
                "Peek on tab",
                "MISC",
                Some("docPeekOnTab"),
                "yes",
                "no",
            ),
            check(
                6346,
                "Peek on document map",
                "MISC",
                Some("docPeekOnMap"),
                "yes",
                "no",
            ),
            // `preference.rc:661` (VIEW-TITLE-1).
            check(
                6331,
                "Show only filename in title bar",
                "titleBar",
                Some("short"),
                "yes",
                "no",
            ),
            // `preference.rc:662`.
            check(
                6361,
                "Enable Save All confirm dialog",
                "SaveAllConfirm",
                None,
                "yes",
                "no",
            ),
        ],
    ),
];

/// General's Localization group (`IDC_LOCALIZATION_GB_STATIC`, `preference_rc.h:68`), which
/// Tessera performs as the language list (L10N-SWITCH-1).
pub const LOCALIZATION: u32 = 6123;

/// Dark Mode's appearance radios (`preference.rc:183-185`), which set two fields together.
pub const APPEARANCE_CHOICES: [(u32, &str, Appearance); 3] = [
    (7131, "Light mode", Appearance::Light),
    (7132, "Dark mode", Appearance::Dark),
    (7133, "Follow macOS", Appearance::System),
];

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
        .filter(|(id, _)| {
            page.key != "DarkMode" || !APPEARANCE_CHOICES.iter().any(|(radio, _, _)| radio == id)
        })
        .map(|(id, name)| {
            let label = plain(name);
            let page_label = PAGE_LABELS
                .iter()
                .any(|(key, ids)| *key == page.key && ids.contains(id));
            if (LABEL_IDS.contains(id) && *id != AUTO_UPDATER) || page_label {
                Row::Heading(label)
            } else {
                Row::Disabled {
                    label,
                    tooltip: reason(page.key, *id),
                }
            }
        })
        .collect()
}

/// MISC.'s "Auto-updater:" (`IDC_AUTOUPDATE_STATIC`, `preference_rc.h:293`), the label of the
/// drop-down the file names only by its elements: shown as the disabled control.
const AUTO_UPDATER: u32 = 6365;

/// The `IDD_*STATIC*` texts a page's localization lists (`preference_rc.h`), headings like the
/// `IDC_` statics of [`LABEL_IDS`]; their ids name controls on other pages, so they are per page.
const PAGE_LABELS: &[(&str, &[u32])] = &[
    // "Please exit Notepad++…", "Supported extensions:", "Registered extensions:"
    // (`RegExtDlg.rc`).
    ("FileAssoc", &[4008, 4009, 4010]),
    // `IDD_STATIC_RESTARTNOTE`, `IDD_DATETIMEFORMAT_STATIC`.
    ("MultiInstance", &[6155, 6172]),
    // `IDD_BACKUPDIR_STATIC`, `IDD_BACKUPDIR_RESTORESESSION_STATIC2`, `…_PATHLABEL_STATIC`.
    ("Backup", &[6803, 6821, 6822]),
    // `IDD_AUTOC_GRPSTATIC`, `IDD_AUTOC_STATIC_CHAR`, `IDD_AUTOCINSERT_GRPSTATIC`.
    ("AutoCompletion", &[6807, 6813, 6851]),
    // `IDD_SEARCHENGINE_NOTE_STATIC`, the example URL.
    ("SearchEngine", &[6278]),
];

/// The reason a control Tessera has no answer for would get; [`reason`] gives every control of
/// Notepad++'s pages its own (PREF-CTRL-2).
const UNREASONED: &str = "Tessera does not perform this control; config.xml keeps its field as Notepad++ wrote it (docs/spec/02-formats/config.md).";

/// Why a control on the page `key` is disabled (PREF-CTRL-2): its field's effect
/// (`config::effect`) when that says why, else the reason written here.
fn reason(key: &str, id: u32) -> &'static str {
    const WINDOWS: &str = "Windows only: macOS has no counterpart.";
    match (key, id) {
        ("Global", 6122) => config::effect("MenuBar", None),
        ("Global", 6132) => config::effect("MISC", Some("hideMenuRightShortcuts")),
        ("Toolbar", _) => config::effect("ToolBar", Some("fluentColor")),
        ("Tabbar", _) => config::effect("TabBar", None),
        ("Scintillas", 6228..=6230) => {
            "Not performed: Zed's soft wrap has no indent for wrapped lines."
        }
        ("Scintillas", 6234) => "Windows only: works around Windows touchpad drivers.",
        ("Scintillas", 6215) => "Windows only: ClearType; macOS always smooths fonts.",
        ("Scintillas", 6236) => "Not performed: Zed's own scrolling past the last line is kept.",
        ("Scintillas", 6239) => "Not performed: Zed's context menu decides the selection.",
        ("Scintillas", 6245) => "Not performed: Zed has no virtual space.",
        ("Scintillas", 6266) => "Not performed: Zed's selection drag stays on.",
        ("Scintillas", 6225 | 6652..=6654) => {
            "Not performed: the theme colours the selection and the current line (STYLE-PAINT)."
        }
        ("Scintillas2", 6259) => config::effect("ScintillaPrimaryView", Some("npcNoInputC0")),
        ("Scintillas2", 6248..=6258) => {
            "Not performed: Zed draws control and invisible characters its own way."
        }
        ("DarkMode", _) => config::effect("DarkMode", None),
        ("MarginsBorderEdge", 6202..=6205 | 6226) => {
            "Not performed: Zed draws its own fold markers."
        }
        ("MarginsBorderEdge", 6292 | 6293) => {
            "Not performed: Zed sizes the line-number gutter itself."
        }
        ("MarginsBorderEdge", 6207) => "Not performed: Zed has no bookmark margin to hide.",
        ("MarginsBorderEdge", 6223 | 6296) => {
            "Not performed: Zed shows changes in its git gutter only."
        }
        ("MarginsBorderEdge", 6213 | 6235) => {
            "Not performed: the vertical edge is not mapped to Zed's wrap guides."
        }
        ("NewDoc", 6406) => {
            "Not offered: on the UTF-8 code page ANSI reads as UTF-8 with BOM (Parameters.cpp:6540-6547)."
        }
        ("NewDoc", 6420) => "Not performed: needs ANSI, which this code page does not have.",
        ("NewDoc", 6432) => "Not performed: Tessera opens no extra document at launch.",
        ("NewDoc", 6433) => "Not performed: an untitled tab keeps its \"new N\" name.",
        ("DefaultDir", 6414 | 6415) => config::effect("openSaveDir", None),
        ("DefaultDir", 6431) => {
            "Not performed: a dropped folder opens in Folder as Workspace (FAW)."
        }
        ("FileAssoc", _) => {
            "Windows only: macOS sets file associations in the Finder (Get Info > Open with)."
        }
        ("Language", 6335) => "Not performed: the SQL lexer's backslash option is not set.",
        ("Indentation", 6510) => {
            "Not performed: a language's indent comes from langs.xml only (CFG-APPLY-1)."
        }
        ("Highlighting", 6352 | 6353) => config::effect("MarkAll", None),
        ("Highlighting", 6326 | 6332 | 6338 | 6339 | 6340) => {
            config::effect("SmartHighLight", None)
        }
        ("Highlighting", 6327 | 6328 | 6330) => config::effect("TagsMatchHighLight", None),
        ("Print", _) => {
            "Not performed: macOS's print panel sets these; the header and footer apply (FILE-PRINT-2)."
        }
        ("Searching", _) => {
            "Not performed: the Find window keeps Notepad++'s default here (chapter 04)."
        }
        ("Backup", 6309) => config::effect("RememberLastSession", None),
        ("Backup", 6825) => config::effect("KeepSessionAbsentFileEntries", None),
        ("Backup", _) => config::effect("Backup", None),
        ("AutoCompletion", 6869) => "The group of the TAB and ENTER boxes, which set the keys.",
        ("AutoCompletion", 6872) => "Not performed: the brief list is not wired (EDIT-AC-1).",
        ("MultiInstance", 6152..=6154) => config::effect("multiInst", None),
        ("MultiInstance", 6182..=6190) => {
            "Not performed: one instance, and panels do not reopen at launch."
        }
        ("Performance", _) => config::effect("largeFileRestriction", None),
        ("Cloud", 6263 | 6267) => {
            "Not performed: settings stay in Tessera's own folder; nothing reaches the network (00-overview)."
        }
        ("Cloud", 6319 | 6320 | 6350) => config::effect("URL", None),
        ("SearchEngine", 6274) => {
            "Retired: Notepad++ shows Bing as DuckDuckGo (preferenceDlg.cpp:7138-7149)."
        }
        ("MISC", AUTO_UPDATER | 6313 | 6325) => config::effect("noUpdate", None),
        ("MISC", 6334) => config::effect("DetectEncoding", None),
        ("MISC", 6114 | 6117) => config::effect("TaskList", None),
        ("MISC", 6366) => {
            "Not performed: Folder as Workspace follows Zed's project panel for links."
        }
        _ if key == "MISC" => WINDOWS,
        _ => UNREASONED,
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

    /// VIEW-TOOLBAR-1: the icon sets write the light mode's field, or the dark one in dark mode.
    #[test]
    fn the_toolbar_icon_sets_write_the_mode_s_field() {
        let page = PAGES
            .iter()
            .find(|page| page.key == "Toolbar")
            .expect("page");
        let large = page.controls.iter().find(|c| c.id == 6104).expect("large");
        assert_eq!(
            large.field(false),
            ("DarkMode", Some("lightToolBarIconSet"))
        );
        assert_eq!(large.field(true), ("DarkMode", Some("darkToolBarIconSet")));
        let hide = page.controls.iter().find(|c| c.id == 6102).expect("Hide");
        assert_eq!(hide.field(true), ("ToolBar", Some("visible")));
        assert_eq!(clicked(hide, "yes", 0), "no");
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
            label: "Use default value".to_owned(),
            tooltip: reason("Indentation", 6510),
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

    /// PREF-CTRL-2: every control Tessera leaves disabled, on every page, says why; none has
    /// the reason a control nobody looked at would get.
    #[test]
    fn every_disabled_control_has_its_own_reason() {
        let lang = NativeLang::parse(ENGLISH).expect("parses");
        let mut unreasoned = Vec::new();
        for page in PAGES {
            let items = &lang.page(page.key).expect("strings").items;
            for row in rows(page, items) {
                if let Row::Disabled { label, tooltip } = row
                    && (tooltip == UNREASONED || tooltip.ends_with("no effect yet"))
                {
                    unreasoned.push(format!("{}: {label}", page.title));
                }
            }
        }
        assert!(unreasoned.is_empty(), "{unreasoned:#?}");
    }

    /// "Hide right shortcuts ＋ ▼ ✕ from the menu bar" (`IDC_CHECK_HIDERIGHTSHORTCUTSOFMENUBAR`,
    /// 6132) says its own field's reason, not the menu bar's.
    #[test]
    fn the_menu_bar_s_right_items_say_their_own_reason() {
        let own = config::effect("MISC", Some("hideMenuRightShortcuts"));
        assert_eq!(reason("Global", 6132), own);
        assert!(own.contains("＋ ▼ ✕"), "{own}");
        assert_eq!(reason("Global", 6122), config::effect("MenuBar", None));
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
