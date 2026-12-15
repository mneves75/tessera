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
    /// A number stepped in display units within `min..=max`, stored multiplied by `scale`
    /// (e.g. `scale = 1000` for `snapshotBackupTiming`, shown in seconds and stored in ms).
    Number { min: i64, max: i64, scale: i64 },
    /// A text box: the field takes what is typed, at most `max` characters (the `WM_GETTEXT`
    /// buffer less its NUL).
    Text { max: usize },
    /// A radio button picked while the number in the field is above 0; a click sets `default`
    /// when it is not ("Customize Maximum Length", `preferenceDlg.cpp:4296-4309`).
    Custom { default: i64 },
    /// A one-character box whose field keeps the character's number (`EM_LIMITTEXT` 1 and
    /// `static_cast<char>`, `preferenceDlg.cpp:6547-6552`, `:6640-6653`).
    Char,
    /// A check box toggling one bit (`mask`) of an integer field (e.g. `isChangeHistoryEnabled`,
    /// `headerFontStyle`).
    Bit { mask: u8 },
    /// Clickable-link modifier checkbox on `URL` (`0`=disabled, `1`=no-underline, `2`=underline,
    /// `3`=no-underline+fullbox, `4`=underline+fullbox): no-op while `URL` is `0`.
    UrlOption { no_underline: bool },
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
    number_scaled(id, label, entry, attr, min, max, 1)
}

const fn number_scaled(
    id: u32,
    label: &'static str,
    entry: &'static str,
    attr: Option<&'static str>,
    min: i64,
    max: i64,
    scale: i64,
) -> Control {
    Control {
        id,
        label,
        entry,
        attr,
        kind: Kind::Number { min, max, scale },
    }
}

const fn text(
    id: u32,
    label: &'static str,
    entry: &'static str,
    attr: Option<&'static str>,
    max: usize,
) -> Control {
    Control {
        id,
        label,
        entry,
        attr,
        kind: Kind::Text { max },
    }
}

const fn bit(
    id: u32,
    label: &'static str,
    entry: &'static str,
    attr: Option<&'static str>,
    mask: u8,
) -> Control {
    Control {
        id,
        label,
        entry,
        attr,
        kind: Kind::Bit { mask },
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
            // `preference.rc:138-140`, EDIT-WRAP-1.
            radio(6228, "Default", SPV, Some("lineWrapMethod"), "default"),
            radio(6229, "Aligned", SPV, Some("lineWrapMethod"), "aligned"),
            radio(6230, "Indent", SPV, Some("lineWrapMethod"), "indent"),
            check(
                6236,
                "Enable scrolling beyond last line",
                SPV,
                Some("scrollBeyondLastLine"),
                "yes",
                "no",
            ),
            check(
                6239,
                "Keep selection when right-click outside of selection",
                SPV,
                Some("rightClickKeepsSelection"),
                "yes",
                "no",
            ),
            check(
                6266,
                "Disable selected text drag-and-drop",
                SPV,
                Some("disableSelectedTextDragDrop"),
                "yes",
                "no",
            ),
            check(
                6225,
                "Apply custom color to selected text foreground",
                SPV,
                Some("selectedTextForegroundSingleColor"),
                "yes",
                "no",
            ),
            radio(6652, "None", SPV, Some("currentLineIndicator"), "0"),
            radio(
                6653,
                "Highlight Background",
                SPV,
                Some("currentLineIndicator"),
                "1",
            ),
            radio(6654, "Frame", SPV, Some("currentLineIndicator"), "2"),
            number(6655, "Width:", SPV, Some("currentLineFrameWidth"), 1, 6),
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
    // (`preferenceDlg.cpp:3157-3162`, VIEW-TABBAR-1), Fold Margin, Change History, Edge, Padding.
    page(
        "Margins/Border/Edge",
        "MarginsBorderEdge",
        &[
            radio(6202, "Simple", SPV, Some("folderMarkStyle"), "simple"),
            radio(6203, "Arrow", SPV, Some("folderMarkStyle"), "arrow"),
            radio(6204, "Circle tree", SPV, Some("folderMarkStyle"), "circle"),
            radio(6205, "Box tree", SPV, Some("folderMarkStyle"), "box"),
            radio(6226, "None", SPV, Some("folderMarkStyle"), "none"),
            check(
                6206,
                "Display",
                SPV,
                Some("lineNumberMargin"),
                "show",
                "hide",
            ),
            radio(
                6292,
                "Dynamic width",
                SPV,
                Some("lineNumberDynamicWidth"),
                "yes",
            ),
            radio(
                6293,
                "Constant width",
                SPV,
                Some("lineNumberDynamicWidth"),
                "no",
            ),
            check(
                6207,
                "Display bookmark",
                SPV,
                Some("bookMarkMargin"),
                "show",
                "hide",
            ),
            bit(
                6223,
                "Show in the margin",
                SPV,
                Some("isChangeHistoryEnabled"),
                1,
            ),
            check(
                6213,
                "Background mode",
                SPV,
                Some("isEdgeBgMode"),
                "yes",
                "no",
            ),
            text(
                0,
                "Vertical Edge Columns:",
                SPV,
                Some("edgeMultiColumnPos"),
                256,
            ),
            number(6233, "Border Width", SPV, Some("borderWidth"), 0, 30),
            number(6209, "Left", SPV, Some("paddingLeft"), 0, 30),
            number(6210, "Right", SPV, Some("paddingRight"), 0, 30),
            number(
                6212,
                "Distraction Free",
                SPV,
                Some("distractionFreeDivPart"),
                3,
                9,
            ),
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
            check(
                6432,
                "Always open a new document in addition at startup",
                NDDS,
                Some("addNewDocumentOnStartup"),
                "yes",
                "no",
            ),
            check(
                6433,
                "Use the first line of document as untitled tab name",
                NDDS,
                Some("useContentAsTabName"),
                "yes",
                "no",
            ),
        ],
    ),
    page(
        "Default Directory",
        "DefaultDir",
        &[
            radio(
                6414,
                "Follow current document",
                "openSaveDir",
                Some("value"),
                "0",
            ),
            radio(
                6415,
                "Remember last used directory",
                "openSaveDir",
                Some("value"),
                "1",
            ),
            radio(0, "Custom directory:", "openSaveDir", Some("value"), "2"),
            text(0, "", "openSaveDir", Some("defaultDirPath"), 259),
            check(
                6431,
                "Open all files of folder instead of launching Folder as Workspace on folder dropping",
                "MISC",
                Some("isFolderDroppedOpenFiles"),
                "yes",
                "no",
            ),
        ],
    ),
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
            check(
                6335,
                "Treat backslash as escape character for SQL",
                "MISC",
                Some("backSlashIsEscapeCharacterForSql"),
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
    page(
        "Highlighting",
        "Highlighting",
        &[
            check(
                6352,
                "Match case",
                "MarkAll",
                Some("matchCase"),
                "yes",
                "no",
            ),
            check(
                6353,
                "Match whole word only",
                "MarkAll",
                Some("wholeWordOnly"),
                "yes",
                "no",
            ),
            check(6326, "Enable", "SmartHighLight", None, "yes", "no"),
            check(
                6332,
                "Match case",
                "SmartHighLight",
                Some("matchCase"),
                "yes",
                "no",
            ),
            check(
                6338,
                "Match whole word only",
                "SmartHighLight",
                Some("wholeWordOnly"),
                "yes",
                "no",
            ),
            check(
                6339,
                "Use Find dialog settings",
                "SmartHighLight",
                Some("useFindSettings"),
                "yes",
                "no",
            ),
            check(
                6340,
                "Highlight another view",
                "SmartHighLight",
                Some("onAnotherView"),
                "yes",
                "no",
            ),
            check(6327, "Enable", "TagsMatchHighLight", None, "yes", "no"),
            check(
                6328,
                "Highlight tag attributes",
                "TagsMatchHighLight",
                Some("TagAttrHighLight"),
                "yes",
                "no",
            ),
        ],
    ),
    page(
        "Print",
        "Print",
        &[
            check(
                6601,
                "Print line number",
                "Print",
                Some("lineNumber"),
                "yes",
                "no",
            ),
            check(
                6616,
                "Print formfeed as page break",
                "Print",
                Some("formFeedPageBreak"),
                "yes",
                "no",
            ),
            radio(6603, "WYSIWYG", "Print", Some("printOption"), "0"),
            radio(6604, "Invert", "Print", Some("printOption"), "1"),
            radio(6605, "Black on white", "Print", Some("printOption"), "2"),
            radio(
                6606,
                "No background color",
                "Print",
                Some("printOption"),
                "3",
            ),
            number(6612, "Left", "Print", Some("margeLeft"), 0, 100),
            number(6613, "Top", "Print", Some("margeTop"), 0, 100),
            number(6614, "Right", "Print", Some("margeRight"), 0, 100),
            number(6615, "Bottom", "Print", Some("margeBottom"), 0, 100),
            text(6709, "Left part", "Print", Some("headerLeft"), 256),
            text(6710, "Middle part", "Print", Some("headerMiddle"), 256),
            text(6711, "Right part", "Print", Some("headerRight"), 256),
            text(0, "Header Font:", "Print", Some("headerFontName"), 128),
            number(0, "Header Size:", "Print", Some("headerFontSize"), 0, 72),
            bit(6706, "Bold", "Print", Some("headerFontStyle"), 1),
            bit(6707, "Italic", "Print", Some("headerFontStyle"), 2),
            text(6720, "Left part", "Print", Some("footerLeft"), 256),
            text(6721, "Middle part", "Print", Some("footerMiddle"), 256),
            text(6722, "Right part", "Print", Some("footerRight"), 256),
            text(0, "Footer Font:", "Print", Some("footerFontName"), 128),
            number(0, "Footer Size:", "Print", Some("footerFontSize"), 0, 72),
            bit(6717, "Bold", "Print", Some("footerFontStyle"), 1),
            bit(6718, "Italic", "Print", Some("footerFontStyle"), 2),
        ],
    ),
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
    page(
        "Backup",
        "Backup",
        &[
            check(
                6818,
                "Enable session snapshot and periodic backup",
                "Backup",
                Some("isSnapshotMode"),
                "yes",
                "no",
            ),
            number_scaled(
                6819,
                "Trigger backup on modification in every",
                "Backup",
                Some("snapshotBackupTiming"),
                1,
                3_600,
                1_000,
            ),
            check(
                6309,
                "Remember current session for next launch",
                "RememberLastSession",
                None,
                "yes",
                "no",
            ),
            check(
                6825,
                "Remember inaccessible files from past session",
                "KeepSessionAbsentFileEntries",
                None,
                "yes",
                "no",
            ),
            radio(6315, "None", "Backup", Some("action"), "0"),
            radio(6316, "Simple backup", "Backup", Some("action"), "1"),
            radio(6317, "Verbose backup", "Backup", Some("action"), "2"),
            check(
                6804,
                "Custom Backup Directory",
                "Backup",
                Some("useCustumDir"),
                "yes",
                "no",
            ),
            text(6803, "Directory:", "Backup", Some("dir"), 259),
        ],
    ),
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
            check(
                6872,
                "Make auto-completion list brief",
                AC,
                Some("autoCBrief"),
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
            radio(
                6152,
                "Open session in a new instance (and save session automatically on exit)",
                "multiInst",
                Some("setting"),
                "1",
            ),
            radio(
                6153,
                "Always in multi-instance mode",
                "multiInst",
                Some("setting"),
                "2",
            ),
            radio(
                6154,
                "Default (mono-instance)",
                "multiInst",
                Some("setting"),
                "0",
            ),
            // `preference.rc:535`, EDIT-DATE-2.
            check(
                6175,
                "Reverse default date time order (short && long formats)",
                "insertDateTime",
                Some("reverseDefaultOrder"),
                "yes",
                "no",
            ),
            text(
                0,
                "Custom format:",
                "insertDateTime",
                Some("customizedFormat"),
                128,
            ),
            check(
                6183,
                "Clipboard History",
                "multiInst",
                Some("clipboardHistory"),
                "yes",
                "no",
            ),
            check(
                6184,
                "Document List",
                "multiInst",
                Some("documentList"),
                "yes",
                "no",
            ),
            check(
                6185,
                "Character Panel",
                "multiInst",
                Some("characterPanel"),
                "yes",
                "no",
            ),
            check(
                6186,
                "Folder as Workspace",
                "multiInst",
                Some("folderAsWorkspace"),
                "yes",
                "no",
            ),
            check(
                6187,
                "Project Panels",
                "multiInst",
                Some("projectPanels"),
                "yes",
                "no",
            ),
            check(
                6188,
                "Document Map",
                "multiInst",
                Some("documentMap"),
                "yes",
                "no",
            ),
            check(
                6189,
                "Function List",
                "multiInst",
                Some("fuctionList"),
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
    page(
        "Performance",
        "Performance",
        &[
            check(
                7143,
                "Enable Large File Restriction (no syntax highlighting)",
                "largeFileRestriction",
                Some("isEnabled"),
                "yes",
                "no",
            ),
            number(
                0,
                "Define Large File Size (MB):",
                "largeFileRestriction",
                Some("fileSizeMB"),
                1,
                2046,
            ),
            check(
                7147,
                "Allow Brace Match",
                "largeFileRestriction",
                Some("allowBraceMatch"),
                "yes",
                "no",
            ),
            check(
                7148,
                "Allow Auto-Completion",
                "largeFileRestriction",
                Some("allowAutoCompletion"),
                "yes",
                "no",
            ),
            check(
                7149,
                "Allow Smart Highlighting",
                "largeFileRestriction",
                Some("allowSmartHilite"),
                "yes",
                "no",
            ),
            check(
                7150,
                "Deactivate Word Wrap globally",
                "largeFileRestriction",
                Some("deactivateWordWrap"),
                "yes",
                "no",
            ),
            check(
                7151,
                "Allow URL Clickable Link",
                "largeFileRestriction",
                Some("allowClickableLink"),
                "yes",
                "no",
            ),
            check(
                7152,
                "Suppress warning when opening ≥2GB files",
                "largeFileRestriction",
                Some("suppress2GBWarning"),
                "yes",
                "no",
            ),
        ],
    ),
    page(
        "Cloud & Link",
        "Cloud",
        &[
            check(6319, "Enable", "URL", None, "2", "0"),
            Control {
                id: 6320,
                label: "No underline",
                entry: "URL",
                attr: None,
                kind: Kind::UrlOption { no_underline: true },
            },
            Control {
                id: 6350,
                label: "Enable fullbox mode",
                entry: "URL",
                attr: None,
                kind: Kind::UrlOption {
                    no_underline: false,
                },
            },
            text(
                0,
                "URI customized schemes:",
                "uriCustomizedSchemes",
                None,
                512,
            ),
        ],
    ),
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
                6334,
                "Autodetect character encoding",
                "DetectEncoding",
                None,
                "yes",
                "no",
            ),
            check(6114, "Enable", "TaskList", None, "yes", "no"),
            check(6117, "Enable MRU behaviour", "MRU", None, "yes", "no"),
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
            check(
                6366,
                "Allow loading symlinks in Folder as Workspace panel",
                "MISC",
                Some("isFawSymlinkAllowed"),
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
        ("Scintillas", 6234) => "Windows only: works around Windows touchpad drivers.",
        ("Scintillas", 6215) => "Windows only: ClearType; macOS always smooths fonts.",
        ("Scintillas", 6245) => "Not performed: Zed has no virtual space.",
        ("Scintillas2", 6259) => config::effect("ScintillaPrimaryView", Some("npcNoInputC0")),
        ("Scintillas2", 6248..=6258) => {
            "Not performed: Zed draws control and invisible characters its own way."
        }
        ("DarkMode", _) => config::effect("DarkMode", None),
        ("MarginsBorderEdge", 6235) => "Clear the Vertical Edge Columns field to disable the edge.",
        ("MarginsBorderEdge", 6296) => {
            "Not performed yet: Change History is shown in the margin only (02-formats/config.md)."
        }
        ("NewDoc", 6406) => {
            "Not offered: on the UTF-8 code page ANSI reads as UTF-8 with BOM (Parameters.cpp:6540-6547)."
        }
        ("NewDoc", 6420) => "Not performed: needs ANSI, which this code page does not have.",
        ("FileAssoc", _) => {
            "Windows only: macOS sets file associations in the Finder (Get Info > Open with)."
        }
        ("Indentation", 6510) => {
            "Not performed: a language's indent comes from langs.xml only (CFG-APPLY-1)."
        }
        ("Highlighting", 6330) => {
            config::effect("TagsMatchHighLight", Some("HighLightNonHtmlZone"))
        }
        ("Print", _) => {
            "Type $(FULL_CURRENT_PATH), $(FILE_NAME), $(CURRENT_DIRECTORY), $(CURRENT_PRINTING_PAGE), $(SHORT_DATE), $(LONG_DATE), or $(TIME) in the Header/Footer fields."
        }
        ("Searching", _) => {
            "Not performed: the Find window keeps Notepad++'s default here (chapter 04)."
        }
        ("AutoCompletion", 6869) => "The group of the TAB and ENTER boxes, which set the keys.",
        ("MultiInstance", 6182) => {
            "Tessera applies the panel flags below in any instance or -nosession launch."
        }
        ("MultiInstance", 6190) => "Not performed: Tessera has no plugin panels to restore.",
        ("Cloud", 6263 | 6267) => {
            "Not performed: settings stay in Tessera's own folder; nothing reaches the network (00-overview)."
        }
        ("SearchEngine", 6274) => {
            "Retired: Notepad++ shows Bing as DuckDuckGo (preferenceDlg.cpp:7138-7149)."
        }
        ("MISC", AUTO_UPDATER) => config::effect("noUpdate", None),
        ("MISC", 6313 | 6325) => config::effect("Auto-detection", None),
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
        Kind::Bit { mask } => value.trim().parse::<u8>().is_ok_and(|v| v & mask != 0),
        Kind::UrlOption { no_underline } => {
            let v = value.trim();
            if no_underline {
                matches!(v, "1" | "3")
            } else {
                matches!(v, "3" | "4")
            }
        }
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

/// What a box or number control shows for the field's `value`: a [`Kind::Char`] box shows its
/// character, and a scaled [`Kind::Number`] shows display units.
pub fn shown(control: &Control, value: &str) -> String {
    match control.kind {
        Kind::Char => value
            .trim()
            .parse::<u8>()
            .ok()
            .filter(|&b| b != 0)
            .map(|b| char::from(b).to_string())
            .unwrap_or_default(),
        Kind::Number { min, max, scale } if scale > 1 => {
            let raw: i64 = value.trim().parse().unwrap_or(min * scale);
            (raw / scale).clamp(min, max).to_string()
        }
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
        Kind::Number { min, max, scale } => {
            let now: i64 = value.trim().parse().unwrap_or(min * scale) / scale;
            ((now + step).clamp(min, max) * scale).to_string()
        }
        Kind::Text { .. } | Kind::Char => value.to_owned(),
        Kind::Custom { default } => {
            if is_set(control, value) {
                value.to_owned()
            } else {
                default.to_string()
            }
        }
        Kind::Bit { mask } => {
            let now = value.trim().parse::<u8>().unwrap_or(0);
            (now ^ mask).to_string()
        }
        Kind::UrlOption { no_underline } => match (no_underline, value.trim()) {
            (_, "0") => "0".to_owned(),
            (true, "1") => "2".to_owned(),
            (true, "3") => "4".to_owned(),
            (true, "4") => "3".to_owned(),
            (true, _) => "1".to_owned(),
            (false, "1") => "3".to_owned(),
            (false, "3") => "1".to_owned(),
            (false, "4") => "2".to_owned(),
            (false, _) => "4".to_owned(),
        },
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

    #[test]
    fn url_link_controls_support_all_five_modes_and_respect_disable() {
        let cloud = PAGES.iter().find(|p| p.key == "Cloud").expect("Cloud");
        let enable = cloud
            .controls
            .iter()
            .find(|c| c.id == 6319)
            .expect("enable");
        let no_under = cloud
            .controls
            .iter()
            .find(|c| c.id == 6320)
            .expect("no underline");
        let fullbox = cloud
            .controls
            .iter()
            .find(|c| c.id == 6350)
            .expect("fullbox");
        assert!(!is_set(enable, "0"));
        assert_eq!(clicked(no_under, "0", 0), "0");
        assert_eq!(clicked(fullbox, "0", 0), "0");
        assert_eq!(clicked(enable, "0", 0), "2");
        // Combine No underline + Fullbox => mode 3, and toggle back independently.
        let v = clicked(no_under, "2", 0);
        assert_eq!(v, "1");
        let v = clicked(fullbox, &v, 0);
        assert_eq!(v, "3");
        assert!(is_set(enable, &v) && is_set(no_under, &v) && is_set(fullbox, &v));
        assert_eq!(clicked(no_under, &v, 0), "4");
        assert_eq!(clicked(fullbox, "4", 0), "2");
    }
}
