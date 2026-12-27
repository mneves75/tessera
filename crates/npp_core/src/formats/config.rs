//! Notepad++ v8.9.9's `config.xml` (chapter `docs/spec/02-formats/config.md`, CFG-*).
//!
//! The reader is `feedGUIParameters` (`Parameters.cpp:6036-7149`), `feedScintillaParam`
//! (`:7151-7355`), `feedFindHistoryParameters` (`:3927-4040`), `feedFileListParameters`
//! (`:3757-3777`) and `feedProjectPanelsParameters` (`:3834-3851`). The writer is
//! `createXmlTreeFromGUIParams` (`:7624-8298`), `writeScintillaParams` (`:7484-7622`),
//! `writeFindHistory` (`:8306-8382`), `writeRecentFileHistorySettings` with `writeHistory`
//! (`:5532-5550`, `:5729-5745`) and `writeProjectPanelsSettings` (`:5646-5672`).
//!
//! Every field is one row of [`FIELDS`]: where it lives, the reader's rule, and the value
//! `NppGUI` starts with (`Parameters.h:719-971`, `:1155-1199`, `:1829-1831`). The model is the
//! rows' values in the form the writer writes them, so reading a value and writing it back is the
//! identity, and a value Notepad++'s reader would not take never enters the model.
//!
//! Notepad++ deletes `<GUIConfigs>` and writes it anew (`:7660-7666`), so it drops what it does
//! not know. Tessera writes the same entries in the same order, then each entry's unknown
//! attributes and children, then the unknown entries, so a later Notepad++'s fields survive
//! (CFG-WRITE-2).

use std::collections::BTreeMap;

use super::FormatError;
use super::langs::LangType;
use super::xml::{Tree, pugi_int, pugi_llong, pugi_uint, pugi_ullong};

/// How the reader turns an attribute (or the entry's text) into the model's value. `None` from a
/// rule keeps the value the model had, as Notepad++'s readers keep the member's value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rule {
    /// `getBoolAttribute` / `getBoolChildTextNode` (`Parameters.cpp:719-730`, `:772-787`): exactly
    /// `yes` (or `show`, `docked`), exactly `no` (or `hide`, `undocked`); anything else, or no
    /// value, keeps the model's value when `keep`, otherwise gives `no`.
    Bool {
        yes: &'static str,
        no: &'static str,
        keep: bool,
    },
    /// `NppXml::intAttribute(elem, name, default)` (`NppXml.h:185-187`): pugixml's integer
    /// parse; when absent, `absent` or (`None`) the model's value.
    Int { absent: Option<&'static str> },
    /// `static_cast<WORD>(uintAttribute(…))`: unsigned, cut to 16 bits.
    Word,
    /// `int64Attribute` (pugixml `as_llong`).
    I64,
    /// `uint64Attribute` (pugixml `as_ullong`).
    U64,
    /// `getRangeDefaultAttribute` (`Parameters.cpp:756-765`): outside `min..=max` keeps the value.
    Range { min: i64, max: i64 },
    /// `getRangeClampAttribute` (`Parameters.cpp:745-754`): a value other than the model's is
    /// clamped to `min..=max`.
    Clamp { min: i64, max: i64 },
    /// `NppXml::attribute(elem, name, absent)`: taken as written; when absent, `absent` or (`None`)
    /// the model's value.
    Str { absent: Option<&'static str> },
    /// Taken only when present and not empty (`if (val && val[0])`).
    NonEmpty,
    /// The first child's value, taken as written, when there is a first child.
    Text,
    /// An exact match in `map` gives its value; any other value gives `other` (`None`: keeps).
    /// No value keeps.
    Choice {
        map: &'static [(&'static str, &'static str)],
        other: Option<&'static str>,
    },
    /// `std::stoi`, in an all-or-nothing group (AppPosition, FindWindowPosition).
    Stoi,
    /// A rule of its own, in [`special`]; the row's citation names it.
    Special,
}

/// One `config.xml` field.
#[derive(Clone, Copy, Debug)]
pub struct Field {
    /// The `GUIConfig` name, or `FindHistory` / `History` for those elements' own attributes.
    pub entry: &'static str,
    /// The attribute, or `None` for the entry's text.
    pub attr: Option<&'static str>,
    pub rule: Rule,
    /// The value `NppGUI` starts with, as the writer writes it.
    pub default: &'static str,
    /// Read all-or-nothing with the entry's other group fields (`TabBar`, `UserDefineDlg`, the
    /// window rectangles): one bad value keeps them all.
    pub group: bool,
}

/// One element the reader and writer know.
#[derive(Clone, Copy, Debug)]
pub struct Entry {
    pub name: &'static str,
    /// `<FindHistory>` or `<History>`, not a `<GUIConfig>`.
    pub root: bool,
    /// The reader's and the writer's `Parameters.cpp` lines.
    pub read: u32,
    pub write: u32,
    /// The reader takes nothing unless the entry has a first child (`if (n)`).
    pub needs_child: bool,
}

const fn entry(name: &'static str, read: u32, write: u32) -> Entry {
    Entry {
        name,
        root: false,
        read,
        write,
        needs_child: false,
    }
}

const YN: (&str, &str) = ("yes", "no");
const SH: (&str, &str) = ("show", "hide");

const fn b(entry: &'static str, attr: &'static str, keep: bool, default: &'static str) -> Field {
    Field {
        entry,
        attr: Some(attr),
        rule: Rule::Bool {
            yes: YN.0,
            no: YN.1,
            keep,
        },
        default,
        group: false,
    }
}

const fn sh(entry: &'static str, attr: &'static str, default: &'static str) -> Field {
    Field {
        entry,
        attr: Some(attr),
        rule: Rule::Bool {
            yes: SH.0,
            no: SH.1,
            keep: true,
        },
        default,
        group: false,
    }
}

const fn f(entry: &'static str, attr: &'static str, rule: Rule, default: &'static str) -> Field {
    Field {
        entry,
        attr: Some(attr),
        rule,
        default,
        group: false,
    }
}

const fn text(entry: &'static str, rule: Rule, default: &'static str) -> Field {
    Field {
        entry,
        attr: None,
        rule,
        default,
        group: false,
    }
}

const fn grouped(field: Field) -> Field {
    Field {
        group: true,
        ..field
    }
}

const fn int(absent: Option<&'static str>) -> Rule {
    Rule::Int { absent }
}

const KEEP_INT: Rule = Rule::Int { absent: None };
const fn range(min: i64, max: i64) -> Rule {
    Rule::Range { min, max }
}
const fn clamp(min: i64, max: i64) -> Rule {
    Rule::Clamp { min, max }
}
const fn s(absent: Option<&'static str>) -> Rule {
    Rule::Str { absent }
}
const TEXT_YN_KEEP: Rule = Rule::Bool {
    yes: "yes",
    no: "no",
    keep: true,
};
const TEXT_YN: Rule = Rule::Bool {
    yes: "yes",
    no: "no",
    keep: false,
};
const TEXT_SH: Rule = Rule::Bool {
    yes: "show",
    no: "hide",
    keep: true,
};

/// The URI schemes `NppGUI::_uriSchemes` starts with (`Parameters.h:804`).
pub const DEFAULT_URI_SCHEMES: &str = "svn:// cvs:// git:// imap:// irc:// irc6:// ircs:// ldap:// ldaps:// news: telnet:// gopher:// ssh:// sftp:// smb:// skype: snmp:// spotify: steam:// sms: slack:// chrome:// bitcoin:";

/// `NPP_INTERNAL_FUNCTION_STR` (`NppConstants.h:43`): the `pluginName` of Notepad++'s own
/// docking panels in `DockingManager`, whose `id` is the command that opens them.
pub const INTERNAL_PANEL: &str = "Notepad++::InternalFunction";

/// `NB_MAX_LRF_FILE` (`NppConstants.h:337`): recent files read and kept.
pub const MAX_RECENT_FILES: usize = 30;
/// `NB_MAX_FINDHISTORY_*` (`Parameters.cpp:78-81`).
pub const MAX_FIND_PATHS: usize = 30;
pub const MAX_FIND_FILTERS: usize = 20;
pub const MAX_FIND_FINDS: usize = 30;
pub const MAX_FIND_REPLACES: usize = 30;
/// `NB_MAX_LRF_CUSTOMLENGTH` (`NppConstants.h:343`, `MAX_PATH - 1`).
const MAX_CUSTOM_LENGTH: i64 = 259;

/// The entries, in the writer's order (`Parameters.cpp:7670-8291`), then the three root elements.
/// `DockingManager` is not one: Tessera keeps it as written (CFG-WRITE-2), where Notepad++
/// rewrites it from its model (`:8386-8420`), except the `isVisible` of an internal panel set
/// through [`Config::set_internal_panel_shown`].
pub const ENTRIES: &[Entry] = &[
    entry("ToolBar", 6061, 7670),
    entry("StatusBar", 6097, 7720),
    entry("TabBar", 6115, 7729),
    entry("ScintillaViewsSplitter", 6354, 7751),
    entry("UserDefineDlg", 6370, 7758),
    entry("TabSetting", 6426, 7766),
    entry("AppPosition", 6442, 7775),
    entry("FindWindowPosition", 6473, 7786),
    entry("FinderConfig", 6506, 7797),
    Entry {
        needs_child: true,
        ..entry("noUpdate", 6845, 7806)
    },
    entry("Auto-detection", 6170, 7860),
    entry("CheckHistoryFiles", 6349, 7866),
    entry("TrayIcon", 6200, 7872),
    entry("MaintainIndent", 6242, 7880),
    Entry {
        needs_child: true,
        ..entry("TagsMatchHighLight", 6290, 7886)
    },
    entry("RememberLastSession", 6222, 7893),
    entry("KeepSessionAbsentFileEntries", 6227, 7898),
    entry("DetectEncoding", 6232, 7903),
    entry("SaveAllConfirm", 6237, 7908),
    entry("NewDocDefaultSettings", 6515, 7914),
    entry("langsExcluded", 6577, 7928),
    entry("Print", 6717, 7938),
    entry("Backup", 6751, 7945),
    entry("TaskList", 6301, 7956),
    entry("MRU", 6306, 7961),
    entry("URL", 6311, 7967),
    entry("uriCustomizedSchemes", 6338, 7975),
    entry("globalOverride", 6771, 7982),
    entry("auto-completion", 6783, 7996),
    entry("auto-insert", 6802, 8010),
    entry("sessionExt", 6823, 8031),
    entry("workspaceExt", 6834, 8038),
    entry("MenuBar", 6102, 8045),
    entry("DialogFont", 6107, 8052),
    entry("Caret", 6436, 8060),
    entry("openSaveDir", 6871, 8068),
    entry("titleBar", 6890, 8077),
    entry("insertDateTime", 6895, 8084),
    entry("wordCharList", 6901, 8092),
    entry("delimiterSelection", 6907, 8100),
    entry("largeFileRestriction", 6921, 8110),
    entry("multiInst", 6948, 8125),
    entry("MISC", 7002, 8143),
    entry("Searching", 6975, 8168),
    entry("searchEngine", 6963, 8185),
    entry("shortcutsXmlHMAC", 6937, 8194),
    entry("MarkAll", 6270, 8202),
    Entry {
        needs_child: true,
        ..entry("SmartHighLight", 6276, 8209)
    },
    entry("DarkMode", 7040, 8224),
    entry("ColorPickerCustomColors", 6051, 8274),
    entry("ScintillaPrimaryView", 7151, 7484),
    Entry {
        root: true,
        ..entry("FindHistory", 3927, 8306)
    },
    Entry {
        root: true,
        ..entry("History", 3757, 5532)
    },
];

const FOLDER_STYLES: &[(&str, &str)] = &[
    ("box", "box"),
    ("circle", "circle"),
    ("arrow", "arrow"),
    ("simple", "simple"),
    ("none", "none"),
];
const WRAP_METHODS: &[(&str, &str)] = &[
    ("default", "default"),
    ("aligned", "aligned"),
    ("indent", "indent"),
];
const TOOLBAR_SETS: &[(&str, &str)] = &[
    ("small", "small"),
    ("large", "large"),
    ("small2", "small2"),
    ("large2", "large2"),
    ("standard", "standard"),
];
const AUTO_DETECTION: &[(&str, &str)] = &[
    ("yesOld", "yesOld"),
    ("autoOld", "autoOld"),
    ("Update2EndOld", "Update2EndOld"),
    ("autoUpdate2EndOld", "autoUpdate2EndOld"),
    ("yes", "yes"),
    ("auto", "auto"),
    ("Update2End", "Update2End"),
    ("autoUpdate2End", "autoUpdate2End"),
];
const TRAY: &[(&str, &str)] = &[
    ("no", "0"),
    ("0", "0"),
    ("yes", "1"),
    ("1", "1"),
    ("2", "2"),
    ("3", "3"),
];
const MAINTAIN_INDENT: &[(&str, &str)] = &[
    ("yes", "1"),
    ("no", "0"),
    ("0", "0"),
    ("1", "1"),
    ("2", "2"),
];
const SPLITTER: &[(&str, &str)] = &[("vertical", "vertical"), ("horizontal", "horizontal")];

/// Every field, entry by entry in [`ENTRIES`] order, each entry's in the writer's order.
pub const FIELDS: &[Field] = &[
    // ToolBar (`:6061-6095`, `:7670-7715`)
    b("ToolBar", "visible", true, "yes"),
    f("ToolBar", "fluentColor", range(0, 9), "0"),
    f("ToolBar", "fluentCustomColor", KEEP_INT, "0"),
    b("ToolBar", "fluentMono", true, "no"),
    text(
        "ToolBar",
        Rule::Choice {
            map: TOOLBAR_SETS,
            other: Some("standard"),
        },
        "standard",
    ),
    text("StatusBar", TEXT_SH, "show"),
    // TabBar: all thirteen flags or none (`:6118-6166`).
    grouped(b("TabBar", "dragAndDrop", true, "yes")),
    grouped(b("TabBar", "drawTopBar", true, "yes")),
    grouped(b("TabBar", "drawInactiveTab", true, "yes")),
    grouped(b("TabBar", "reduce", true, "yes")),
    grouped(b("TabBar", "closeButton", true, "yes")),
    grouped(b("TabBar", "pinButton", true, "yes")),
    grouped(b("TabBar", "showOnlyPinnedButton", true, "no")),
    grouped(b("TabBar", "buttonsOninactiveTabs", true, "no")),
    grouped(b("TabBar", "doubleClick2Close", true, "no")),
    grouped(b("TabBar", "vertical", true, "no")),
    grouped(b("TabBar", "multiLine", true, "no")),
    grouped(b("TabBar", "hide", true, "no")),
    grouped(b("TabBar", "quitOnEmpty", true, "no")),
    f("TabBar", "tabCompactLabelLen", clamp(0, 257), "0"),
    text(
        "ScintillaViewsSplitter",
        Rule::Choice {
            map: SPLITTER,
            other: None,
        },
        "vertical",
    ),
    grouped(f(
        "UserDefineDlg",
        "position",
        Rule::Bool {
            yes: "docked",
            no: "undocked",
            keep: true,
        },
        "docked",
    )),
    grouped(text("UserDefineDlg", TEXT_SH, "hide")),
    b("TabSetting", "replaceBySpace", false, "no"),
    f("TabSetting", "size", Rule::Special, "4"),
    b("TabSetting", "backspaceUnindent", false, "no"),
    grouped(f("AppPosition", "x", Rule::Stoi, "0")),
    grouped(f("AppPosition", "y", Rule::Stoi, "0")),
    grouped(f("AppPosition", "width", Rule::Stoi, "1024")),
    grouped(f("AppPosition", "height", Rule::Stoi, "700")),
    b("AppPosition", "isMaximized", false, "no"),
    grouped(f("FindWindowPosition", "left", Rule::Stoi, "0")),
    grouped(f("FindWindowPosition", "top", Rule::Stoi, "0")),
    grouped(f("FindWindowPosition", "right", Rule::Stoi, "0")),
    grouped(f("FindWindowPosition", "bottom", Rule::Stoi, "0")),
    b("FindWindowPosition", "isLessModeOn", false, "no"),
    b("FinderConfig", "wrappedLines", false, "no"),
    b("FinderConfig", "purgeBeforeEverySearch", false, "no"),
    b("FinderConfig", "showOnlyOneEntryPerFoundLine", true, "yes"),
    b(
        "FinderConfig",
        "FiF_ignoreunsavedChangesInOpenedFiles",
        true,
        "no",
    ),
    // noUpdate: the text and autoUpdateMode are one value, `_doAutoUpdate` (`:6845-6869`).
    text("noUpdate", Rule::Special, "no"),
    f("noUpdate", "intervalDays", KEEP_INT, "15"),
    f("noUpdate", "nextUpdateDate", s(None), "20080426"),
    f("noUpdate", "autoUpdateMode", Rule::Special, "1"),
    text(
        "Auto-detection",
        Rule::Choice {
            map: AUTO_DETECTION,
            other: Some("no"),
        },
        "yes",
    ),
    text("CheckHistoryFiles", TEXT_YN, "no"),
    text(
        "TrayIcon",
        Rule::Choice {
            map: TRAY,
            other: Some("0"),
        },
        "0",
    ),
    text(
        "MaintainIndent",
        Rule::Choice {
            map: MAINTAIN_INDENT,
            other: Some("1"),
        },
        "1",
    ),
    text("TagsMatchHighLight", TEXT_YN_KEEP, "yes"),
    b("TagsMatchHighLight", "TagAttrHighLight", true, "yes"),
    b("TagsMatchHighLight", "HighLightNonHtmlZone", false, "no"),
    text("RememberLastSession", TEXT_YN_KEEP, "yes"),
    text("KeepSessionAbsentFileEntries", TEXT_YN, "no"),
    text("DetectEncoding", TEXT_YN_KEEP, "yes"),
    text("SaveAllConfirm", TEXT_YN_KEEP, "yes"),
    f("NewDocDefaultSettings", "format", Rule::Special, "2"),
    f("NewDocDefaultSettings", "encoding", Rule::Special, "4"),
    f("NewDocDefaultSettings", "lang", int(Some("0")), "0"),
    f("NewDocDefaultSettings", "udl", s(Some("")), ""),
    f("NewDocDefaultSettings", "codepage", KEEP_INT, "-1"),
    // `_openAnsiAsUtf8` starts true (`Parameters.h:500`), but on the UTF-8 system code page the
    // reader always sets it off (`:6567-6571`), so Notepad++'s first "yes" never takes effect;
    // Tessera starts from the value every later read gives (CFG-DEV-1).
    f(
        "NewDocDefaultSettings",
        "openAnsiAsUTF8",
        Rule::Special,
        "no",
    ),
    b(
        "NewDocDefaultSettings",
        "addNewDocumentOnStartup",
        false,
        "no",
    ),
    b("NewDocDefaultSettings", "useContentAsTabName", false, "no"),
    f("langsExcluded", "gr0", Rule::Special, "0"),
    f("langsExcluded", "gr1", Rule::Special, "0"),
    f("langsExcluded", "gr2", Rule::Special, "0"),
    f("langsExcluded", "gr3", Rule::Special, "0"),
    f("langsExcluded", "gr4", Rule::Special, "0"),
    f("langsExcluded", "gr5", Rule::Special, "0"),
    f("langsExcluded", "gr6", Rule::Special, "0"),
    f("langsExcluded", "gr7", Rule::Special, "0"),
    f("langsExcluded", "gr8", Rule::Special, "0"),
    f("langsExcluded", "gr9", Rule::Special, "0"),
    f("langsExcluded", "gr10", Rule::Special, "0"),
    f("langsExcluded", "gr11", Rule::Special, "0"),
    f("langsExcluded", "gr12", Rule::Special, "0"),
    b("langsExcluded", "langMenuCompact", true, "yes"),
    // Print (`:6717-6744`, `writePrintSetting` `:8425-8452`).
    b("Print", "lineNumber", true, "yes"),
    b("Print", "formFeedPageBreak", true, "no"),
    f("Print", "printOption", range(0, 3), "3"),
    f("Print", "headerLeft", s(Some("")), ""),
    f("Print", "headerMiddle", s(Some("")), ""),
    f("Print", "headerRight", s(Some("")), ""),
    f("Print", "footerLeft", s(Some("")), ""),
    f("Print", "footerMiddle", s(Some("")), ""),
    f("Print", "footerRight", s(Some("")), ""),
    f("Print", "headerFontName", s(Some("")), ""),
    f("Print", "headerFontStyle", int(Some("0")), "0"),
    f("Print", "headerFontSize", int(Some("0")), "0"),
    f("Print", "footerFontName", s(Some("")), ""),
    f("Print", "footerFontStyle", int(Some("0")), "0"),
    f("Print", "footerFontSize", int(Some("0")), "0"),
    f("Print", "margeLeft", int(Some("0")), "0"),
    f("Print", "margeRight", int(Some("0")), "0"),
    f("Print", "margeTop", int(Some("0")), "0"),
    f("Print", "margeBottom", int(Some("0")), "0"),
    f("Backup", "action", range(0, 2), "0"),
    b("Backup", "useCustumDir", false, "no"),
    f("Backup", "dir", s(Some("")), ""),
    b("Backup", "isSnapshotMode", true, "no"),
    f("Backup", "snapshotBackupTiming", Rule::U64, "7000"),
    text("TaskList", TEXT_YN_KEEP, "yes"),
    text("MRU", TEXT_YN_KEEP, "yes"),
    text("URL", Rule::Special, "2"),
    text("uriCustomizedSchemes", Rule::Text, DEFAULT_URI_SCHEMES),
    b("globalOverride", "fg", false, "no"),
    b("globalOverride", "bg", false, "no"),
    b("globalOverride", "font", false, "no"),
    b("globalOverride", "fontSize", false, "no"),
    b("globalOverride", "bold", false, "no"),
    b("globalOverride", "italic", false, "no"),
    b("globalOverride", "underline", false, "no"),
    f("auto-completion", "autoCAction", range(0, 3), "3"),
    f("auto-completion", "triggerFromNbChar", clamp(1, 9), "1"),
    b("auto-completion", "autoCIgnoreNumbers", true, "yes"),
    b("auto-completion", "insertSelectedItemUseENTER", true, "yes"),
    b("auto-completion", "insertSelectedItemUseTAB", true, "yes"),
    b("auto-completion", "autoCBrief", false, "no"),
    b("auto-completion", "funcParams", true, "yes"),
    b("auto-insert", "parentheses", false, "no"),
    b("auto-insert", "brackets", false, "no"),
    b("auto-insert", "curlyBrackets", false, "no"),
    b("auto-insert", "quotes", false, "no"),
    b("auto-insert", "doubleQuotes", false, "no"),
    b("auto-insert", "htmlXmlTag", false, "no"),
    text("sessionExt", Rule::Text, ""),
    text("workspaceExt", Rule::Text, ""),
    text("MenuBar", TEXT_SH, "show"),
    f("DialogFont", "size", Rule::Word, "8"),
    f(
        "DialogFont",
        "fontName",
        s(Some("MS Shell Dlg")),
        "MS Shell Dlg",
    ),
    f("Caret", "width", KEEP_INT, "1"),
    f("Caret", "blinkRate", KEEP_INT, "600"),
    f("openSaveDir", "value", range(0, 2), "0"),
    f("openSaveDir", "defaultDirPath", Rule::NonEmpty, ""),
    f("openSaveDir", "lastUsedDirPath", Rule::NonEmpty, ""),
    b("titleBar", "short", false, "no"),
    f(
        "insertDateTime",
        "customizedFormat",
        s(Some("")),
        "yyyy-MM-dd HH:mm:ss",
    ),
    b("insertDateTime", "reverseDefaultOrder", false, "no"),
    b("wordCharList", "useDefault", true, "yes"),
    f("wordCharList", "charsAdded", s(Some("")), ""),
    f(
        "delimiterSelection",
        "leftmostDelimiter",
        Rule::Special,
        "40",
    ),
    f(
        "delimiterSelection",
        "rightmostDelimiter",
        Rule::Special,
        "41",
    ),
    b(
        "delimiterSelection",
        "delimiterSelectionOnEntireDocument",
        false,
        "no",
    ),
    f("largeFileRestriction", "fileSizeMB", range(1, 4096), "200"),
    b("largeFileRestriction", "isEnabled", true, "yes"),
    b("largeFileRestriction", "allowAutoCompletion", false, "no"),
    b("largeFileRestriction", "allowBraceMatch", false, "no"),
    b("largeFileRestriction", "allowSmartHilite", false, "no"),
    b("largeFileRestriction", "allowClickableLink", false, "no"),
    b("largeFileRestriction", "deactivateWordWrap", true, "yes"),
    b("largeFileRestriction", "suppress2GBWarning", false, "no"),
    f("multiInst", "setting", range(0, 2), "0"),
    b("multiInst", "clipboardHistory", false, "no"),
    b("multiInst", "documentList", false, "no"),
    b("multiInst", "characterPanel", false, "no"),
    b("multiInst", "folderAsWorkspace", false, "no"),
    b("multiInst", "projectPanels", false, "no"),
    b("multiInst", "documentMap", false, "no"),
    b("multiInst", "fuctionList", false, "no"),
    b("multiInst", "pluginPanels", false, "no"),
    b("MISC", "fileSwitcherWithoutExtColumn", false, "no"),
    f("MISC", "fileSwitcherExtWidth", KEEP_INT, "50"),
    b("MISC", "fileSwitcherWithoutPathColumn", false, "yes"),
    f("MISC", "fileSwitcherPathWidth", KEEP_INT, "50"),
    b("MISC", "fileSwitcherNoGroups", false, "no"),
    b("MISC", "backSlashIsEscapeCharacterForSql", true, "yes"),
    f("MISC", "writeTechnologyEngine", range(0, 5), "1"),
    b("MISC", "isFolderDroppedOpenFiles", false, "no"),
    b("MISC", "docPeekOnTab", false, "no"),
    b("MISC", "docPeekOnMap", false, "no"),
    b("MISC", "sortFunctionList", false, "no"),
    b("MISC", "saveDlgExtFilterToAllTypes", false, "no"),
    b("MISC", "muteSounds", false, "no"),
    b("MISC", "enableFoldCmdToggable", false, "no"),
    b("MISC", "hideMenuRightShortcuts", false, "no"),
    b("MISC", "isFawSymlinkAllowed", true, "no"),
    b("Searching", "monospacedFontFindDlg", false, "no"),
    b("Searching", "fillFindFieldWithSelected", true, "yes"),
    b("Searching", "fillFindFieldSelectCaret", true, "yes"),
    b("Searching", "findDlgAlwaysVisible", false, "no"),
    b("Searching", "confirmReplaceInAllOpenDocs", true, "yes"),
    b("Searching", "replaceStopsWithoutFindingNext", false, "no"),
    f(
        "Searching",
        "inSelectionAutocheckThreshold",
        range(0, 1024),
        "1024",
    ),
    f(
        "Searching",
        "fillFindWhatThreshold",
        range(1, 16383),
        "1024",
    ),
    b("Searching", "fillDirFieldFromActiveDoc", false, "no"),
    b("Searching", "incrementalSearchBarAtTop", false, "no"),
    f("searchEngine", "searchEngineChoice", range(0, 5), "2"),
    f("searchEngine", "searchEngineCustom", Rule::NonEmpty, ""),
    f("shortcutsXmlHMAC", "value", Rule::NonEmpty, ""),
    b("MarkAll", "matchCase", false, "no"),
    b("MarkAll", "wholeWordOnly", true, "yes"),
    text("SmartHighLight", TEXT_YN_KEEP, "yes"),
    b("SmartHighLight", "matchCase", false, "no"),
    b("SmartHighLight", "wholeWordOnly", true, "yes"),
    b("SmartHighLight", "useFindSettings", false, "no"),
    b("SmartHighLight", "onAnotherView", false, "no"),
    b("DarkMode", "enable", false, "no"),
    f("DarkMode", "colorTone", Rule::Special, "0"),
    f(
        "DarkMode",
        "customColorTop",
        int(Some("2105376")),
        "2105376",
    ),
    f(
        "DarkMode",
        "customColorMenuHotTrack",
        int(Some("4539717")),
        "4539717",
    ),
    f(
        "DarkMode",
        "customColorActive",
        int(Some("3684408")),
        "3684408",
    ),
    f(
        "DarkMode",
        "customColorMain",
        int(Some("2105376")),
        "2105376",
    ),
    f("DarkMode", "customColorError", int(Some("176")), "176"),
    f(
        "DarkMode",
        "customColorText",
        int(Some("14737632")),
        "14737632",
    ),
    f(
        "DarkMode",
        "customColorDarkText",
        int(Some("12632256")),
        "12632256",
    ),
    f(
        "DarkMode",
        "customColorDisabledText",
        int(Some("8421504")),
        "8421504",
    ),
    f(
        "DarkMode",
        "customColorLinkText",
        int(Some("65535")),
        "65535",
    ),
    f(
        "DarkMode",
        "customColorEdge",
        int(Some("6579300")),
        "6579300",
    ),
    f(
        "DarkMode",
        "customColorHotEdge",
        int(Some("10197915")),
        "10197915",
    ),
    f(
        "DarkMode",
        "customColorDisabledEdge",
        int(Some("4737096")),
        "4737096",
    ),
    b("DarkMode", "enableWindowsMode", false, "no"),
    f(
        "DarkMode",
        "darkThemeName",
        Rule::Special,
        "DarkModeDefault.xml",
    ),
    f("DarkMode", "darkToolBarIconSet", range(0, 4), "0"),
    f("DarkMode", "darkTbFluentColor", range(0, 9), "0"),
    f("DarkMode", "darkTbFluentCustomColor", KEEP_INT, "0"),
    b("DarkMode", "darkTbFluentMono", false, "no"),
    f("DarkMode", "darkTabIconSet", range(0, 2), "2"),
    b("DarkMode", "darkTabUseTheme", false, "no"),
    f("DarkMode", "lightThemeName", s(Some("")), ""),
    f("DarkMode", "lightToolBarIconSet", range(0, 4), "4"),
    f("DarkMode", "lightTbFluentColor", range(0, 9), "0"),
    f("DarkMode", "lightTbFluentCustomColor", KEEP_INT, "0"),
    b("DarkMode", "lightTbFluentMono", false, "no"),
    f("DarkMode", "lightTabIconSet", range(0, 2), "0"),
    b("DarkMode", "lightTabUseTheme", true, "yes"),
    f("ColorPickerCustomColors", "color0", KEEP_INT, "16777215"),
    f("ColorPickerCustomColors", "color1", KEEP_INT, "16777215"),
    f("ColorPickerCustomColors", "color2", KEEP_INT, "16777215"),
    f("ColorPickerCustomColors", "color3", KEEP_INT, "16777215"),
    f("ColorPickerCustomColors", "color4", KEEP_INT, "16777215"),
    f("ColorPickerCustomColors", "color5", KEEP_INT, "16777215"),
    f("ColorPickerCustomColors", "color6", KEEP_INT, "16777215"),
    f("ColorPickerCustomColors", "color7", KEEP_INT, "16777215"),
    f("ColorPickerCustomColors", "color8", KEEP_INT, "16777215"),
    f("ColorPickerCustomColors", "color9", KEEP_INT, "16777215"),
    f("ColorPickerCustomColors", "color10", KEEP_INT, "16777215"),
    f("ColorPickerCustomColors", "color11", KEEP_INT, "16777215"),
    f("ColorPickerCustomColors", "color12", KEEP_INT, "16777215"),
    f("ColorPickerCustomColors", "color13", KEEP_INT, "16777215"),
    f("ColorPickerCustomColors", "color14", KEEP_INT, "16777215"),
    f("ColorPickerCustomColors", "color15", KEEP_INT, "16777215"),
    // ScintillaPrimaryView (`feedScintillaParam` `:7151-7355`, `writeScintillaParams` `:7484-7622`).
    sh("ScintillaPrimaryView", "lineNumberMargin", "show"),
    b(
        "ScintillaPrimaryView",
        "lineNumberDynamicWidth",
        true,
        "yes",
    ),
    sh("ScintillaPrimaryView", "bookMarkMargin", "show"),
    sh("ScintillaPrimaryView", "indentGuideLine", "show"),
    f(
        "ScintillaPrimaryView",
        "folderMarkStyle",
        Rule::Choice {
            map: FOLDER_STYLES,
            other: Some("box"),
        },
        "box",
    ),
    f(
        "ScintillaPrimaryView",
        "isChangeHistoryEnabled",
        Rule::Special,
        "1",
    ),
    f(
        "ScintillaPrimaryView",
        "lineWrapMethod",
        Rule::Choice {
            map: WRAP_METHODS,
            other: Some("aligned"),
        },
        "aligned",
    ),
    f(
        "ScintillaPrimaryView",
        "currentLineIndicator",
        Rule::Special,
        "1",
    ),
    f(
        "ScintillaPrimaryView",
        "currentLineFrameWidth",
        clamp(1, 6),
        "1",
    ),
    b("ScintillaPrimaryView", "virtualSpace", false, "no"),
    b("ScintillaPrimaryView", "scrollBeyondLastLine", true, "yes"),
    b(
        "ScintillaPrimaryView",
        "rightClickKeepsSelection",
        false,
        "no",
    ),
    b(
        "ScintillaPrimaryView",
        "selectedTextForegroundSingleColor",
        false,
        "no",
    ),
    b(
        "ScintillaPrimaryView",
        "disableAdvancedScrolling",
        false,
        "no",
    ),
    sh("ScintillaPrimaryView", "wrapSymbolShow", "hide"),
    b("ScintillaPrimaryView", "Wrap", false, "no"),
    b("ScintillaPrimaryView", "borderEdge", true, "yes"),
    b("ScintillaPrimaryView", "isEdgeBgMode", false, "no"),
    f(
        "ScintillaPrimaryView",
        "edgeMultiColumnPos",
        Rule::Special,
        "",
    ),
    f("ScintillaPrimaryView", "zoom", Rule::I64, "0"),
    f("ScintillaPrimaryView", "zoom2", Rule::I64, "0"),
    b("ScintillaPrimaryView", "zoomSync", true, "no"),
    sh("ScintillaPrimaryView", "whiteSpaceShow", "hide"),
    sh("ScintillaPrimaryView", "eolShow", "hide"),
    f("ScintillaPrimaryView", "eolMode", range(0, 3), "1"),
    sh("ScintillaPrimaryView", "npcShow", "hide"),
    f("ScintillaPrimaryView", "npcMode", range(0, 2), "1"),
    b("ScintillaPrimaryView", "npcCustomColor", false, "no"),
    b("ScintillaPrimaryView", "npcIncludeCcUniEOL", false, "no"),
    b("ScintillaPrimaryView", "npcNoInputC0", true, "yes"),
    b("ScintillaPrimaryView", "ccShow", true, "yes"),
    f("ScintillaPrimaryView", "borderWidth", clamp(0, 30), "2"),
    b("ScintillaPrimaryView", "smoothFont", false, "no"),
    f("ScintillaPrimaryView", "paddingLeft", clamp(0, 30), "0"),
    f("ScintillaPrimaryView", "paddingRight", clamp(0, 30), "0"),
    f(
        "ScintillaPrimaryView",
        "distractionFreeDivPart",
        clamp(3, 9),
        "4",
    ),
    b(
        "ScintillaPrimaryView",
        "lineCopyCutWithoutSelection",
        true,
        "yes",
    ),
    b(
        "ScintillaPrimaryView",
        "disableSelectedTextDragDrop",
        true,
        "no",
    ),
    b("ScintillaPrimaryView", "multiSelection", true, "yes"),
    f(
        "ScintillaPrimaryView",
        "columnSel2MultiEdit",
        Rule::Special,
        "yes",
    ),
    // FindHistory (`:3927-4040`, `:8306-8382`).
    f("FindHistory", "nbMaxFindHistoryPath", Rule::Special, "10"),
    f("FindHistory", "nbMaxFindHistoryFilter", Rule::Special, "10"),
    f("FindHistory", "nbMaxFindHistoryFind", Rule::Special, "10"),
    f(
        "FindHistory",
        "nbMaxFindHistoryReplace",
        Rule::Special,
        "10",
    ),
    b("FindHistory", "matchWord", false, "no"),
    b("FindHistory", "matchCase", false, "no"),
    b("FindHistory", "wrap", true, "yes"),
    b("FindHistory", "directionDown", true, "yes"),
    b("FindHistory", "fifRecuisive", true, "yes"),
    b("FindHistory", "fifInHiddenFolder", false, "no"),
    b("FindHistory", "fifProjectPanel1", false, "no"),
    b("FindHistory", "fifProjectPanel2", false, "no"),
    b("FindHistory", "fifProjectPanel3", false, "no"),
    b("FindHistory", "fifFilterFollowsDoc", false, "no"),
    f("FindHistory", "searchMode", range(0, 2), "0"),
    f("FindHistory", "transparencyMode", range(0, 2), "1"),
    f("FindHistory", "transparency", range(1, 200), "150"),
    b("FindHistory", "dotMatchesNewline", false, "no"),
    b("FindHistory", "isSearch2ButtonsMode", false, "no"),
    b("FindHistory", "regexBackward4PowerUser", false, "no"),
    b("FindHistory", "bookmarkLine", false, "no"),
    b("FindHistory", "purge", false, "no"),
    b("FindHistory", "incrementalMatchCase", true, "no"),
    b("FindHistory", "incrementalHighlightAll", true, "no"),
    b("FindHistory", "incrementalCount", true, "yes"),
    // History (`:3757-3777`, `:5532-5550`).
    f(
        "History",
        "nbMaxFile",
        clamp(0, MAX_RECENT_FILES as i64),
        "10",
    ),
    b("History", "inSubMenu", false, "no"),
    f("History", "customLength", Rule::Special, "-1"),
];

/// Attributes the reader takes from older files and the writer never writes; consumed, so they
/// cannot override a later change (`Parameters.cpp:6980-6987`, `:7252-7262`), and the later
/// layout's `FindHistory incrementalSearchBarAtTop` (00-overview, writer rule).
const CONSUMED: &[(&str, &str)] = &[
    ("Searching", "stopFillingFindField"),
    ("ScintillaPrimaryView", "currentLineHilitingShow"),
    ("FindHistory", "incrementalSearchBarAtTop"),
];

/// A field's index in [`FIELDS`].
pub fn field_index(entry: &str, attr: Option<&str>) -> Option<usize> {
    FIELDS
        .iter()
        .position(|f| f.entry == entry && f.attr == attr)
}

/// What a known element carries that the model does not: kept and written after the model's.
#[derive(Clone, Debug, Default)]
struct Extra {
    attributes: Vec<(String, String)>,
    /// Nodes of the source tree.
    children: Vec<usize>,
}

/// A child of `<NotepadPlus>`, in the file's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Top {
    GuiConfigs,
    FindHistory,
    History,
    ProjectPanels,
    FileBrowser,
    ColumnEditor,
    /// A node of the source tree, kept as written.
    Other(usize),
}

/// The four lists of `<FindHistory>`, most recent first, as read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FindLists {
    pub paths: Vec<String>,
    pub filters: Vec<String>,
    pub finds: Vec<String>,
    pub replaces: Vec<String>,
}

/// `config.xml`: the model, and what of the file it came from the model does not hold.
#[derive(Clone, Debug)]
pub struct Config {
    values: Vec<String>,
    pub find_lists: FindLists,
    /// `<History><File filename>` in the file's order: oldest first, as `saveLRFL` writes them
    /// (`lastRecentFileList.cpp:269-279`).
    pub recent_files: Vec<String>,
    /// `<ProjectPanels>`: the three panels' workspace files, `""` when none. Applied: a panel
    /// loads its file when first shown in a run and reopens it when shown again, and quit, or a
    /// window's close, records each launched panel's (07-panels, PRJ-CONFIG-1..4,
    /// `a_launched_project_panel_loads_config_xmls_workspace`,
    /// `quit_writes_the_project_panels_workspaces_to_config_xml`,
    /// `a_project_panel_shown_again_reopens_config_xmls_workspace`).
    pub workspace_files: [String; 3],
    /// `<ColumnEditor>`: the Column Editor's fields; `None` while the file has none and the
    /// dialog has not been used, so the section is not added.
    pub column_editor: Option<crate::column_editor::Params>,
    /// `<FileBrowser>`: Folder as Workspace's roots for the next launch (`feedFileBrowserParameters`,
    /// `writeFileBrowserSettings`); `None` while the file has none and the panel was not used.
    pub file_browser: Option<super::session::FileBrowser>,
    /// `auto-insert`'s `<UserDefinePair open close>`, as characters 0–127.
    pub matched_pairs: Vec<(u8, u8)>,
    /// Internal panels shown or hidden this run, by command id (`saveDockingParams`,
    /// `Notepad_plus.cpp:1061-1150`); the rest of `DockingManager` is kept as written.
    panels_shown: BTreeMap<i32, bool>,
    source: Tree,
    layout: Vec<Top>,
    extra: BTreeMap<&'static str, Extra>,
    /// The children of `<GUIConfigs>` the model does not hold, in order.
    unknown_entries: Vec<usize>,
    root_attributes: Vec<(String, String)>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            values: FIELDS.iter().map(|f| f.default.to_owned()).collect(),
            find_lists: FindLists::default(),
            recent_files: Vec::new(),
            workspace_files: Default::default(),
            column_editor: None,
            file_browser: None,
            matched_pairs: Vec::new(),
            panels_shown: BTreeMap::new(),
            source: Tree::with_declaration(),
            layout: Vec::new(),
            extra: BTreeMap::new(),
            unknown_entries: Vec::new(),
            root_attributes: Vec::new(),
        }
    }
}

impl PartialEq for Config {
    /// Equal models write the same file.
    fn eq(&self, other: &Self) -> bool {
        self.to_bytes() == other.to_bytes()
    }
}

impl Config {
    /// Reads `config.xml` as `getUserParametersFromXmlTree` does. A file Notepad++ could not load
    /// is an error (its `load()` then keeps the defaults, `Parameters.cpp:1508-1513`); so is one
    /// with no `<NotepadPlus>`, whose fields Notepad++ would not read either.
    pub fn parse(bytes: &[u8]) -> Result<Self, FormatError> {
        let source = Tree::parse(bytes)?;
        let root = source
            .root_element("NotepadPlus")
            .ok_or(FormatError::WrongRoot)?;
        let mut config = Config {
            root_attributes: source.attributes(root).to_vec(),
            ..Config::default()
        };
        let mut seen = [false; 6];
        for &child in source.children(root) {
            let name = source.element_name(child);
            let top = match name {
                Some("GUIConfigs") if !seen[0] => Top::GuiConfigs,
                Some("FindHistory") if !seen[1] => Top::FindHistory,
                Some("History") if !seen[2] => Top::History,
                Some("ProjectPanels") if !seen[3] => Top::ProjectPanels,
                Some("ColumnEditor") if !seen[4] => Top::ColumnEditor,
                Some("FileBrowser") if !seen[5] => Top::FileBrowser,
                _ => Top::Other(child),
            };
            match top {
                Top::GuiConfigs => {
                    seen[0] = true;
                    config.read_gui_configs(&source, child);
                }
                Top::FindHistory => {
                    seen[1] = true;
                    config.read_find_history(&source, child);
                }
                Top::History => {
                    seen[2] = true;
                    config.read_history(&source, child);
                }
                Top::ProjectPanels => {
                    seen[3] = true;
                    config.read_project_panels(&source, child);
                }
                Top::ColumnEditor => {
                    seen[4] = true;
                    config.read_column_editor(&source, child);
                }
                Top::FileBrowser => {
                    seen[5] = true;
                    config.read_file_browser(&source, child);
                }
                Top::Other(_) => {}
            }
            config.layout.push(top);
        }
        config.source = source;
        config.derive();
        Ok(config)
    }

    /// The field's value, as the writer writes it.
    pub fn value(&self, entry: &str, attr: Option<&str>) -> Option<&str> {
        field_index(entry, attr).map(|i| self.values[i].as_str())
    }

    /// Sets a field from `raw` as the reader would read it from the file; a value the reader would
    /// not take leaves the field as it was. Returns whether the field exists.
    pub fn set(&mut self, entry: &str, attr: Option<&str>, raw: &str) -> bool {
        let Some(index) = field_index(entry, attr) else {
            return false;
        };
        if let Some(value) = self.read_field(index, Some(raw), None) {
            self.values[index] = value;
        }
        self.derive();
        true
    }

    fn read_gui_configs(&mut self, tree: &Tree, element: usize) {
        self.extra.entry("GUIConfigs").or_default().attributes = tree.attributes(element).to_vec();
        for &child in tree.children(element) {
            let known = (tree.element_name(child) == Some("GUIConfig"))
                .then(|| tree.attribute(child, "name"))
                .flatten()
                .map(|name| {
                    if name == "MaitainIndent" {
                        "MaintainIndent"
                    } else {
                        name
                    }
                })
                .and_then(|name| ENTRIES.iter().find(|e| !e.root && e.name == name));
            match known {
                Some(entry) => self.read_entry(entry, tree, child),
                None => self.unknown_entries.push(child),
            }
        }
    }

    fn read_entry(&mut self, entry: &Entry, tree: &Tree, element: usize) {
        let has_text_field = FIELDS
            .iter()
            .any(|f| f.entry == entry.name && f.attr.is_none());
        let children = tree.children(element);
        // The text is the first child's value; an element there is kept, not read as text.
        let text_child = children.first().copied().filter(|&c| !tree.is_element(c));
        let extra = self.extra.entry(entry.name).or_default();
        for (name, value) in tree.attributes(element) {
            let known = (!entry.root && name == "name")
                || FIELDS
                    .iter()
                    .any(|f| f.entry == entry.name && f.attr == Some(name.as_str()))
                || CONSUMED.contains(&(entry.name, name.as_str()));
            if !known {
                match extra.attributes.iter_mut().find(|(n, _)| n == name) {
                    Some(slot) => slot.1.clone_from(value),
                    None => extra.attributes.push((name.clone(), value.clone())),
                }
            }
        }
        for &child in children {
            let owned = (has_text_field && Some(child) == text_child)
                || (entry.name == "auto-insert"
                    && tree.element_name(child) == Some("UserDefinePair"))
                || (entry.name == "FindHistory"
                    && matches!(
                        tree.element_name(child),
                        Some("Path" | "Filter" | "Find" | "Replace")
                    ))
                || (entry.name == "History" && tree.element_name(child) == Some("File"));
            if !owned {
                extra.children.push(child);
            }
        }
        if entry.needs_child && children.is_empty() {
            return;
        }
        if entry.name == "Searching" {
            // `stopFillingFindField`, an option of earlier versions (`:6980-6987`).
            if let Some(old) = tree.attribute(element, "stopFillingFindField") {
                let fill = if old == "no" { "yes" } else { "no" };
                for attr in ["fillFindFieldWithSelected", "fillFindFieldSelectCaret"] {
                    if let Some(i) = field_index("Searching", Some(attr)) {
                        fill.clone_into(&mut self.values[i]);
                    }
                }
            }
        }
        // `firstChild` of any type: an element there reads as "".
        let text = tree.first_child_value(element);
        let mut group: Vec<(usize, Option<String>)> = Vec::new();
        for index in (0..FIELDS.len()).filter(|&i| FIELDS[i].entry == entry.name) {
            let field = &FIELDS[index];
            let raw = match field.attr {
                Some(attr) => tree.attribute(element, attr),
                None => text,
            };
            let value = self.read_field(index, raw, Some((tree, element)));
            if field.group {
                group.push((index, value));
            } else if let Some(value) = value {
                self.values[index] = value;
            }
        }
        if group.iter().all(|(_, v)| v.is_some()) {
            for (index, value) in group {
                if let Some(value) = value {
                    self.values[index] = value;
                }
            }
        }
        if entry.name == "auto-insert" {
            for pair in tree.children_named(element, "UserDefinePair") {
                let char_of = |name| {
                    let v = tree.attribute(pair, name).map_or(-1, pugi_int);
                    u8::try_from(v).ok().filter(|v| *v <= 127)
                };
                if let (Some(open), Some(close)) = (char_of("open"), char_of("close")) {
                    self.matched_pairs.push((open, close));
                }
            }
        }
    }

    /// One field's new value, or `None` to keep the model's.
    fn read_field(
        &mut self,
        index: usize,
        raw: Option<&str>,
        element: Option<(&Tree, usize)>,
    ) -> Option<String> {
        let field = &FIELDS[index];
        let current = self.values[index].as_str();
        let current_int = || current.parse::<i64>().unwrap_or(0);
        match field.rule {
            Rule::Bool { yes, no, keep } => match raw {
                Some(v) if v == yes => Some(yes.to_owned()),
                Some(v) if v == no => Some(no.to_owned()),
                _ if keep => None,
                _ => Some(no.to_owned()),
            },
            Rule::Int { absent } => match raw {
                Some(v) => Some(pugi_int(v).to_string()),
                None => absent.map(str::to_owned),
            },
            Rule::Word => raw.map(|v| (pugi_uint(v) as u16).to_string()),
            Rule::I64 => raw.map(|v| pugi_llong(v).to_string()),
            Rule::U64 => raw.map(|v| pugi_ullong(v).to_string()),
            Rule::Range { min, max } => {
                let v = raw.map_or(current_int(), |v| i64::from(pugi_int(v)));
                (min..=max).contains(&v).then(|| v.to_string())
            }
            Rule::Clamp { min, max } => {
                let v = raw.map_or(current_int(), |v| i64::from(pugi_int(v)));
                Some(
                    if v == current_int() {
                        v
                    } else {
                        v.clamp(min, max)
                    }
                    .to_string(),
                )
            }
            Rule::Str { absent } => raw.or(absent).map(str::to_owned),
            Rule::NonEmpty => raw.filter(|v| !v.is_empty()).map(str::to_owned),
            Rule::Text => raw.map(str::to_owned),
            Rule::Choice { map, other } => {
                let raw = raw?;
                map.iter()
                    .find(|(from, _)| *from == raw)
                    .map(|(_, to)| *to)
                    .or(other)
                    .map(str::to_owned)
            }
            Rule::Stoi => raw.and_then(stoi).map(|v| v.to_string()),
            Rule::Special => self.special(index, raw, element),
        }
    }

    /// The rows whose rule is [`Rule::Special`].
    fn special(
        &mut self,
        index: usize,
        raw: Option<&str>,
        element: Option<(&Tree, usize)>,
    ) -> Option<String> {
        let field = &FIELDS[index];
        let int_or = |absent: i32| raw.map_or(absent, pugi_int);
        match (field.entry, field.attr) {
            // `:6429-6431`: 0 and -1 become 4.
            ("TabSetting", Some("size")) => {
                let v = raw.map(pugi_int)?;
                Some(if v == 0 || v == -1 { 4 } else { v }.to_string())
            }
            // `:6311-6336`: `std::stoi`; not a number gives 2, a number outside 0–4 keeps.
            ("URL", None) => match stoi(raw?) {
                Some(v) if (0..=4).contains(&v) => Some(v.to_string()),
                Some(_) => None,
                None => Some("2".to_owned()),
            },
            // `:6851-6856`: the text sets `_doAutoUpdate`; the writer derives it back (`:7806`).
            ("noUpdate", None) => {
                let mode = if raw? == "yes" { "0" } else { "1" };
                if let Some(i) = field_index("noUpdate", Some("autoUpdateMode")) {
                    mode.clone_into(&mut self.values[i]);
                }
                None
            }
            ("noUpdate", Some("autoUpdateMode")) => {
                let v = int_or(-1);
                (v != -1).then(|| v.clamp(0, 2).to_string())
            }
            // `:6519-6537`: 0, 1 and 2 are kept; anything else, or none, is `osdefault`, which is
            // Unix (2) on macOS where Notepad++'s is Windows (0) (CFG-DEV-5, ENC-EOL-1).
            ("NewDocDefaultSettings", Some("format")) => {
                let v = int_or(2);
                Some(if (0..=2).contains(&v) { v } else { 2 }.to_string())
            }
            // `:6540-6547`: ANSI becomes UTF-8 with BOM (1) on the UTF-8 system code page,
            // which Tessera runs (ADR 0006).
            ("NewDocDefaultSettings", Some("encoding")) => {
                let v = int_or(4);
                Some(if v == 0 { 1 } else { v }.to_string())
            }
            // `:6567-6571`: always off on the UTF-8 system code page.
            ("NewDocDefaultSettings", Some("openAnsiAsUTF8")) => Some("no".to_owned()),
            // `:6585-6714`: values above 255 and -1 give 0; the low eight bits name languages,
            // added to those already excluded; the writer drops `L_EXTERNAL` and after
            // (`:8473-8476`).
            ("langsExcluded", Some(attr)) => {
                let group: usize = attr.trim_start_matches("gr").parse().ok()?;
                let v = int_or(-1);
                let bits = if v != -1 && v <= 255 { v as u8 } else { 0 };
                let mut mask = 0u8;
                for bit in 0..8 {
                    if group * 8 + bit < LangType::ALL.len() {
                        mask |= 1 << bit;
                    }
                }
                let current: u8 = self.values[index].parse().unwrap_or(0);
                Some(((current | bits) & mask).to_string())
            }
            // `:6909-6914`: 1–255. Notepad++ stores it in a signed `char` and writes that
            // `char`'s number (`:8101-8102`), so 128–255 come out negative and its next read
            // drops them; Tessera writes the number read, which Notepad++ reads as the same
            // character (CFG-DEV-2).
            ("delimiterSelection", Some(_)) => {
                let v = int_or(-1);
                (1..=255).contains(&v).then(|| v.to_string())
            }
            // `:7043-7049`: 0–6 and 32 are tones; anything else, or no value, is 0.
            ("DarkMode", Some("colorTone")) => {
                let v = int_or(0);
                Some(
                    if v == 32 || (0..=6).contains(&v) {
                        v
                    } else {
                        0
                    }
                    .to_string(),
                )
            }
            // `:7068-7070`.
            ("DarkMode", Some("darkThemeName")) => Some(
                match raw.unwrap_or("DarkModeDefault.xml") {
                    "" => "DarkModeDefault.xml",
                    v => v,
                }
                .to_owned(),
            ),
            // `:7163-7170`: `yes`, from earlier versions, is 1 (margin).
            ("ScintillaPrimaryView", Some("isChangeHistoryEnabled")) => {
                if raw == Some("yes") {
                    return Some("1".to_owned());
                }
                let v = raw.map_or(self.values[index].parse().unwrap_or(1), pugi_int);
                (0..=3).contains(&v).then(|| v.to_string())
            }
            // `:7252-7262`: `currentLineHilitingShow`, from earlier versions, wins.
            ("ScintillaPrimaryView", Some("currentLineIndicator")) => {
                if let Some(old) =
                    element.and_then(|(t, e)| t.attribute(e, "currentLineHilitingShow"))
                {
                    return Some(if old == "show" { "1" } else { "0" }.to_owned());
                }
                let v = raw.map_or(self.values[index].parse().unwrap_or(1), pugi_int);
                (0..=2).contains(&v).then(|| v.to_string())
            }
            // `str2numberVector` (`Common.cpp:851-880`): only spaces and digits, else none;
            // numbers of one to four digits; written each followed by a space (`:7590-7594`).
            ("ScintillaPrimaryView", Some("edgeMultiColumnPos")) => {
                let raw = raw?;
                if !raw.bytes().all(|c| c == b' ' || c.is_ascii_digit()) {
                    return Some(String::new());
                }
                Some(
                    raw.split(' ')
                        .filter(|n| !n.is_empty() && n.len() < 5)
                        .filter_map(|n| n.parse::<u32>().ok())
                        .map(|n| format!("{n} "))
                        .collect(),
                )
            }
            ("ScintillaPrimaryView", Some("columnSel2MultiEdit")) => match raw {
                Some("yes") => Some("yes".to_owned()),
                Some("no") => Some("no".to_owned()),
                _ => None,
            },
            // `:3931-3933` and the three like it: above the bound is the bound.
            ("FindHistory", Some(attr)) => {
                let max = match attr {
                    "nbMaxFindHistoryPath" => MAX_FIND_PATHS,
                    "nbMaxFindHistoryFilter" => MAX_FIND_FILTERS,
                    "nbMaxFindHistoryFind" => MAX_FIND_FINDS,
                    _ => MAX_FIND_REPLACES,
                } as i32;
                let v = raw.map(pugi_int)?;
                Some(v.min(max).to_string())
            }
            // `:3765-3766`.
            ("History", Some("customLength")) => {
                Some(i64::from(int_or(-1)).min(MAX_CUSTOM_LENGTH).to_string())
            }
            _ => None,
        }
    }

    fn read_find_history(&mut self, tree: &Tree, element: usize) {
        let Some(entry) = ENTRIES.iter().find(|e| e.name == "FindHistory") else {
            return;
        };
        self.read_entry(entry, tree, element);
        // The later layout's `incrementalSearchBarAtTop` (00-overview, writer rule).
        if let Some(v @ ("yes" | "no")) = tree.attribute(element, "incrementalSearchBarAtTop") {
            self.set("Searching", Some("incrementalSearchBarAtTop"), v);
        }
        let lists: [(&str, &str, usize); 4] = [
            ("nbMaxFindHistoryPath", "Path", MAX_FIND_PATHS),
            ("nbMaxFindHistoryFilter", "Filter", MAX_FIND_FILTERS),
            ("nbMaxFindHistoryFind", "Find", MAX_FIND_FINDS),
            ("nbMaxFindHistoryReplace", "Replace", MAX_FIND_REPLACES),
        ];
        for (attr, name, max) in lists {
            let bound: i64 = self
                .value("FindHistory", Some(attr))
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            if bound <= 0 {
                continue;
            }
            let read: Vec<String> = tree
                .children_named(element, name)
                .filter_map(|c| tree.attribute(c, "name").map(str::to_owned))
                .take(max)
                .collect();
            let list = match name {
                "Path" => &mut self.find_lists.paths,
                "Filter" => &mut self.find_lists.filters,
                "Find" => &mut self.find_lists.finds,
                _ => &mut self.find_lists.replaces,
            };
            *list = read;
        }
    }

    fn read_history(&mut self, tree: &Tree, element: usize) {
        let Some(entry) = ENTRIES.iter().find(|e| e.name == "History") else {
            return;
        };
        self.read_entry(entry, tree, element);
        // `:3769-3776`: up to 30 non-empty names.
        self.recent_files = tree
            .children_named(element, "File")
            .filter_map(|c| tree.attribute(c, "filename").filter(|v| !v.is_empty()))
            .take(MAX_RECENT_FILES)
            .map(str::to_owned)
            .collect();
    }

    fn read_project_panels(&mut self, tree: &Tree, element: usize) {
        let extra = self.extra.entry("ProjectPanels").or_default();
        extra.attributes = tree.attributes(element).to_vec();
        for &child in tree.children(element) {
            if tree.element_name(child) != Some("ProjectPanel") {
                extra.children.push(child);
                continue;
            }
            // `:3840-3849`: `id` 0–2 (0 when absent), a non-empty `workSpaceFile`.
            let id = tree.attribute(child, "id").map_or(0, pugi_int);
            if let (Ok(id @ 0..=2), Some(file)) = (
                usize::try_from(id),
                tree.attribute(child, "workSpaceFile")
                    .filter(|f| !f.is_empty()),
            ) {
                self.workspace_files[id] = file.to_owned();
            }
        }
    }

    /// `feedColumnEditorParameters` (`Parameters.cpp:3855-3925`): `choice` is text only as
    /// `text`; with no `<text>` nothing after it is read, with no `<number>` no number; a number
    /// below 0 is not taken; an unknown `formatChoice` is decimal and an unknown `leadingChoice`
    /// none.
    fn read_column_editor(&mut self, tree: &Tree, element: usize) {
        use crate::column_editor::{Base, Leading, Params};
        let extra = self.extra.entry("ColumnEditor").or_default();
        let mut params = Params::default();
        let mut text = None;
        let mut number = None;
        for &child in tree.children(element) {
            match tree.element_name(child) {
                Some("text") if text.is_none() => text = Some(child),
                Some("number") if number.is_none() => number = Some(child),
                _ => extra.children.push(child),
            }
        }
        extra.attributes = tree
            .attributes(element)
            .iter()
            .filter(|(name, _)| name != "choice")
            .cloned()
            .collect();
        if let Some(choice) = tree.attribute(element, "choice") {
            params.text_mode = choice == "text";
        }
        if let Some(text) = text {
            if let Some(content) = tree.attribute(text, "content").filter(|c| !c.is_empty()) {
                params.text = content.to_owned();
            }
            if let Some(number) = number {
                let int = |name| {
                    tree.attribute(number, name)
                        .map(pugi_int)
                        .filter(|value| *value > -1)
                };
                params.initial = int("initial");
                params.increase = int("increase");
                params.repeat = int("repeat");
                if let Some(format) = tree.attribute(number, "formatChoice") {
                    params.base = match format {
                        "hex" => Base::Hex,
                        "hexuc" => Base::HexUppercase,
                        "oct" => Base::Octal,
                        "bin" => Base::Binary,
                        _ => Base::Decimal,
                    };
                }
                if let Some(leading) = tree.attribute(number, "leadingChoice") {
                    params.leading = match leading {
                        "zeros" => Leading::Zeros,
                        "spaces" => Leading::Spaces,
                        _ => Leading::None,
                    };
                }
            }
        }
        self.column_editor = Some(params);
    }

    /// `feedFileBrowserParameters` (`Parameters.cpp:3785-3830`): a non-empty
    /// `latestSelectedItem`; each `<root>` with a non-empty `foldername`, its `<expanded path>`s
    /// kept as the session reader keeps them (non-empty, under the root, once, ignoring case).
    fn read_file_browser(&mut self, tree: &Tree, element: usize) {
        use super::session::{BrowserRoot, FileBrowser, kept_paths};
        let extra = self.extra.entry("FileBrowser").or_default();
        extra.attributes = tree
            .attributes(element)
            .iter()
            .filter(|(name, _)| name != "latestSelectedItem")
            .cloned()
            .collect();
        let mut browser = FileBrowser {
            selected_item: tree
                .attribute(element, "latestSelectedItem")
                .unwrap_or("")
                .to_owned(),
            roots: Vec::new(),
        };
        for &child in tree.children(element) {
            if tree.element_name(child) != Some("root") {
                extra.children.push(child);
                continue;
            }
            let folder = tree.attribute(child, "foldername").unwrap_or("");
            if folder.is_empty() {
                continue;
            }
            let paths: Vec<&str> = tree
                .children_named(child, "expanded")
                .map(|e| tree.attribute(e, "path").unwrap_or(""))
                .collect();
            let expanded = kept_paths(folder, &paths)
                .into_iter()
                .zip(paths)
                .filter(|&(kept, _)| kept)
                .map(|(_, path)| path.to_owned())
                .collect();
            browser.roots.push(BrowserRoot {
                folder: folder.to_owned(),
                expanded,
                ..BrowserRoot::default()
            });
        }
        self.file_browser = Some(browser);
    }

    /// `writeFileBrowserSettings` (`Parameters.cpp:5677-5720`): with roots, `latestSelectedItem`
    /// and each root with its expanded paths sorted; with none, an empty element. Upstream sorts
    /// UTF-16 strings, Tessera UTF-8 ones: the orders differ only between characters past
    /// U+FFFF and U+E000-U+FFFF, and the reader takes any order.
    fn write_file_browser(&self, out: &mut Tree, root: usize) {
        let Some(browser) = &self.file_browser else {
            return;
        };
        let element = out.append_element(Some(root), "FileBrowser");
        if !browser.roots.is_empty() {
            out.set_attribute(element, "latestSelectedItem", &browser.selected_item);
        }
        self.write_extra_attributes(out, element, "FileBrowser");
        for entry in &browser.roots {
            let child = out.append_element(Some(element), "root");
            out.set_attribute(child, "foldername", &entry.folder);
            let mut expanded: Vec<&String> = entry.expanded.iter().collect();
            expanded.sort();
            for path in expanded {
                let node = out.append_element(Some(child), "expanded");
                out.set_attribute(node, "path", path);
            }
        }
        self.write_extra_children(out, element, "FileBrowser");
    }

    /// Whether the internal panel of command `id` was open at the last exit: its
    /// `<GUIConfig name="DockingManager">` `PluginDlg`, `pluginName` [`INTERNAL_PANEL`], has
    /// `isVisible="yes"` (`feedDockingManager`, `Parameters.cpp:7454-7468`, `getBoolAttribute`
    /// :719-729), or this run set it.
    pub fn internal_panel_shown(&self, id: i32) -> bool {
        if let Some(&shown) = self.panels_shown.get(&id) {
            return shown;
        }
        self.docking_manager().is_some_and(|docking| {
            self.source
                .children_named(docking, "PluginDlg")
                .find(|&dlg| self.is_internal_panel(dlg, id))
                .is_some_and(|dlg| self.source.attribute(dlg, "isVisible") == Some("yes"))
        })
    }

    /// Records whether the internal panel of command `id` is open, for the exit write
    /// (`saveDockingParams`, `Notepad_plus.cpp:1061-1150`; `insertDockingParamNode`,
    /// `Parameters.cpp:8384-8420`).
    pub fn set_internal_panel_shown(&mut self, id: i32, shown: bool) {
        self.panels_shown.insert(id, shown);
    }

    /// The first `<GUIConfig name="DockingManager">`, the one `feedDockingManager` reads.
    fn docking_manager(&self) -> Option<usize> {
        self.unknown_entries.iter().copied().find(|&node| {
            self.source.element_name(node) == Some("GUIConfig")
                && self.source.attribute(node, "name") == Some("DockingManager")
        })
    }

    /// `PluginDlg` `dlg` of the source is the internal panel of command `id`.
    fn is_internal_panel(&self, dlg: usize, id: i32) -> bool {
        self.source.element_name(dlg) == Some("PluginDlg")
            && self.source.attribute(dlg, "pluginName") == Some(INTERNAL_PANEL)
            && self.source.int_attribute(dlg, "id", -1) == id
    }

    /// `DockingManager` as written, each set panel's `isVisible` changed; a set panel it does not
    /// list is added before `ActiveTabs`, docked left (`curr="0"`, `DWS_DF_CONT_LEFT`,
    /// `prev="-1"`). With no element to keep, one with `DockingManagerData`'s sizes
    /// (`DMD_PANEL_WH_DEFAULT`, `Parameters.h:262, 304-307`).
    fn write_docking_manager(&self, out: &mut Tree, parent: usize, source: Option<usize>) {
        let yes_no = |shown: bool| if shown { "yes" } else { "no" };
        let element = out.append_element(Some(parent), "GUIConfig");
        let children: &[usize] = match source {
            Some(node) => {
                for (name, value) in self.source.attributes(node) {
                    out.set_attribute(element, name, value);
                }
                self.source.children(node)
            }
            None => {
                out.set_attribute(element, "name", "DockingManager");
                for size in ["leftWidth", "rightWidth", "topHeight", "bottomHeight"] {
                    out.set_attribute(element, size, "200");
                }
                &[]
            }
        };
        let mut missing: Vec<(i32, bool)> = self
            .panels_shown
            .iter()
            .filter(|&(&id, _)| {
                !children
                    .iter()
                    .any(|&child| self.is_internal_panel(child, id))
            })
            .map(|(&id, &shown)| (id, shown))
            .collect();
        let mut add_missing = |out: &mut Tree| {
            for (id, shown) in missing.drain(..) {
                let dlg = out.append_element(Some(element), "PluginDlg");
                out.set_attribute(dlg, "pluginName", INTERNAL_PANEL);
                out.set_attribute(dlg, "id", &id.to_string());
                out.set_attribute(dlg, "curr", "0");
                out.set_attribute(dlg, "prev", "-1");
                out.set_attribute(dlg, "isVisible", yes_no(shown));
            }
        };
        for &child in children {
            if self.source.element_name(child) == Some("ActiveTabs") {
                add_missing(out);
            }
            let copy = out.append_copy(element, &self.source, child);
            let set = self
                .panels_shown
                .iter()
                .find(|&(&id, _)| self.is_internal_panel(child, id));
            if let Some((_, &shown)) = set {
                out.set_attribute(copy, "isVisible", yes_no(shown));
            }
        }
        add_missing(out);
    }

    /// `writeColumnEditorSettings` (`Parameters.cpp:5554-5644`).
    fn write_column_editor(&self, out: &mut Tree, root: usize) {
        use crate::column_editor::{Base, Leading};
        let Some(params) = &self.column_editor else {
            return;
        };
        let element = out.append_element(Some(root), "ColumnEditor");
        out.set_attribute(
            element,
            "choice",
            if params.text_mode { "text" } else { "number" },
        );
        self.write_extra_attributes(out, element, "ColumnEditor");
        let text = out.append_element(Some(element), "text");
        out.set_attribute(text, "content", &params.text);
        let number = out.append_element(Some(element), "number");
        for (name, value) in [
            ("initial", params.initial),
            ("increase", params.increase),
            ("repeat", params.repeat),
        ] {
            out.set_attribute(number, name, &value.unwrap_or(-1).to_string());
        }
        let format = match params.base {
            Base::Decimal => "dec",
            Base::Hex => "hex",
            Base::Octal => "oct",
            Base::Binary => "bin",
            Base::HexUppercase => "hexuc",
        };
        out.set_attribute(number, "formatChoice", format);
        let leading = match params.leading {
            Leading::None => "none",
            Leading::Zeros => "zeros",
            Leading::Spaces => "spaces",
        };
        out.set_attribute(number, "leadingChoice", leading);
        self.write_extra_children(out, element, "ColumnEditor");
    }

    /// The file, as v8.9.9 lays it out (CFG-WRITE-1) with what it does not know kept
    /// (CFG-WRITE-2), in the bytes `Tree::to_bytes` writes.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Tree::with_declaration();
        let mut wrote_root = false;
        let source_root = self.source.root_element("NotepadPlus");
        for &node in self.source.top() {
            if self.source.is_declaration(node) {
                continue;
            }
            if Some(node) == source_root {
                self.write_root(&mut out);
                wrote_root = true;
            } else {
                out.append_top_copy(&self.source, node);
            }
        }
        if !wrote_root {
            self.write_root(&mut out);
        }
        out.to_bytes()
    }

    fn write_root(&self, out: &mut Tree) {
        let root = out.append_element(None, "NotepadPlus");
        for (name, value) in &self.root_attributes {
            out.set_attribute(root, name, value);
        }
        let mut written = Vec::new();
        for &top in &self.layout {
            self.write_top(out, root, top);
            written.push(top);
        }
        for top in [
            Top::FindHistory,
            Top::History,
            Top::ProjectPanels,
            Top::FileBrowser,
            Top::GuiConfigs,
            Top::ColumnEditor,
        ] {
            if !written.contains(&top) {
                self.write_top(out, root, top);
            }
        }
    }

    fn write_top(&self, out: &mut Tree, root: usize, top: Top) {
        match top {
            Top::Other(node) => {
                out.append_copy(root, &self.source, node);
            }
            Top::ColumnEditor => self.write_column_editor(out, root),
            Top::FileBrowser => self.write_file_browser(out, root),
            Top::FindHistory => {
                let element = self.write_entry(out, root, "FindHistory");
                let lists = [
                    ("Path", &self.find_lists.paths),
                    ("Filter", &self.find_lists.filters),
                    ("Find", &self.find_lists.finds),
                    ("Replace", &self.find_lists.replaces),
                ];
                for (name, list) in lists {
                    for item in list {
                        let child = out.append_element(Some(element), name);
                        out.set_attribute(child, "name", item);
                    }
                }
                self.write_extra_children(out, element, "FindHistory");
            }
            Top::History => {
                let element = self.write_entry(out, root, "History");
                for file in &self.recent_files {
                    let child = out.append_element(Some(element), "File");
                    out.set_attribute(child, "filename", file);
                }
                self.write_extra_children(out, element, "History");
            }
            Top::ProjectPanels => {
                let element = out.append_element(Some(root), "ProjectPanels");
                self.write_extra_attributes(out, element, "ProjectPanels");
                for (id, file) in self.workspace_files.iter().enumerate() {
                    let child = out.append_element(Some(element), "ProjectPanel");
                    out.set_attribute(child, "id", &id.to_string());
                    out.set_attribute(child, "workSpaceFile", file);
                }
                self.write_extra_children(out, element, "ProjectPanels");
            }
            Top::GuiConfigs => {
                let element = out.append_element(Some(root), "GUIConfigs");
                self.write_extra_attributes(out, element, "GUIConfigs");
                for entry in ENTRIES.iter().filter(|e| !e.root) {
                    // `:8191-8196`: only a stored HMAC is written.
                    if entry.name == "shortcutsXmlHMAC"
                        && self.value("shortcutsXmlHMAC", Some("value")) == Some("")
                    {
                        continue;
                    }
                    let gui = self.write_entry(out, element, entry.name);
                    if entry.name == "auto-insert" {
                        for &(open, close) in &self.matched_pairs {
                            let pair = out.append_element(Some(gui), "UserDefinePair");
                            out.set_attribute(pair, "open", &open.to_string());
                            out.set_attribute(pair, "close", &close.to_string());
                        }
                    }
                    self.write_extra_children(out, gui, entry.name);
                }
                let docking = self.docking_manager();
                for &node in &self.unknown_entries {
                    if Some(node) == docking && !self.panels_shown.is_empty() {
                        self.write_docking_manager(out, element, Some(node));
                    } else {
                        out.append_copy(element, &self.source, node);
                    }
                }
                if docking.is_none() && !self.panels_shown.is_empty() {
                    self.write_docking_manager(out, element, None);
                }
            }
        }
    }

    /// The entry's element with its fields' attributes in the writer's order, its unknown
    /// attributes, and its text.
    fn write_entry(&self, out: &mut Tree, parent: usize, name: &'static str) -> usize {
        let root = ENTRIES.iter().any(|e| e.root && e.name == name);
        let element = if root {
            out.append_element(Some(parent), name)
        } else {
            let element = out.append_element(Some(parent), "GUIConfig");
            out.set_attribute(element, "name", name);
            element
        };
        let mut text = None;
        for (index, field) in FIELDS.iter().enumerate().filter(|(_, f)| f.entry == name) {
            let value = self.values[index].as_str();
            match field.attr {
                Some(attr) => out.set_attribute(element, attr, value),
                None => text = Some(value),
            }
        }
        self.write_extra_attributes(out, element, name);
        if let Some(text) = text {
            out.set_last_child_value(element, text);
        }
        element
    }

    /// Two rows are written from others; the model holds them as written, so that a value read
    /// back is the value set.
    fn derive(&mut self) {
        let get = |config: &Self, entry, attr| config.value(entry, attr) == Some("yes");
        // `:7806`: `yes` when updates are off.
        let off = self.value("noUpdate", Some("autoUpdateMode")) == Some("0");
        // `:7618-7619`: column selection to multi-edit needs multi-selection.
        let column = get(self, "ScintillaPrimaryView", Some("multiSelection"))
            && get(self, "ScintillaPrimaryView", Some("columnSel2MultiEdit"));
        for (entry, attr, on) in [
            ("noUpdate", None, off),
            ("ScintillaPrimaryView", Some("columnSel2MultiEdit"), column),
        ] {
            if let Some(i) = field_index(entry, attr) {
                if on { "yes" } else { "no" }.clone_into(&mut self.values[i]);
            }
        }
    }

    fn write_extra_attributes(&self, out: &mut Tree, element: usize, name: &str) {
        if let Some(extra) = self.extra.get(name) {
            for (attr, value) in &extra.attributes {
                out.set_attribute(element, attr, value);
            }
        }
    }

    fn write_extra_children(&self, out: &mut Tree, element: usize, name: &str) {
        if let Some(extra) = self.extra.get(name) {
            for &child in &extra.children {
                out.append_copy(element, &self.source, child);
            }
        }
    }
}

/// What Tessera does with an entry's fields on macOS, for the field table of
/// `docs/spec/02-formats/config.md` (CFG-EFFECT-1). An entry missing here is kept with no effect.
const EFFECTS: &[(&str, &str)] = &[
    (
        "ToolBar",
        "kept, no effect on macOS: `fluentColor`, `fluentCustomColor` and `fluentMono` recolour Notepad++'s own Fluent icon images, and Notepad++ itself replaces them at launch with `DarkMode`'s fields for its mode (`Notepad_plus.cpp:783`, `NppDarkMode.cpp:582-596`); Tessera's toolbar draws Zed's one-colour icons in the theme's colours (VIEW-TOOLBAR-1)",
    ),
    (
        "StatusBar",
        "applied: Zed's `status_bar.show`, hidden too while a window is in Post-It (test `tab_and_status_bar_fields_set_zeds_settings`)",
    ),
    ("TabBar", "per field (VIEW-TABBAR-1)"),
    (
        "ScintillaViewsSplitter",
        "applied: Move and Clone open the sub view beside the main view (`vertical`) or below it (`horizontal`); Zed's split cannot be rotated, so the value is written back as read (test `the_sub_view_opens_where_the_splitter_says`)",
    ),
    (
        "UserDefineDlg",
        "kept, no effect on macOS: the UDL editor is a window, not a docked panel",
    ),
    (
        "AppPosition",
        "applied: the first window opens at the frame, maximized when `isMaximized`, moved onto the nearest screen only when off every one, and the exit write takes the front window's normal frame, in macOS points on its display (VIEW-POS-1, `Notepad_plus_Window.cpp:129-153`, `Notepad_plus.cpp:995-1003`; `app_position::tests::the_first_window_opens_at_app_position_and_quit_writes_it`, `a_frame_off_every_screen_moves_to_the_nearest`)",
    ),
    (
        "FindWindowPosition",
        "applied: the Find window opens at the saved left, top and width when the height is not 0, else centred, kept on a screen, and in less mode; the exit write saves its frame in macOS points and the mode (SRCH-MAC-1; `find_window::tests::the_window_opens_where_it_was_and_in_its_mode`, `find_window::tests::a_zero_height_position_opens_centred`)",
    ),
    (
        "FinderConfig",
        "applied: the results panel starts wrapped and purging from it and its menu writes them, the one-entry rule is read at each search, and Find and Replace in Files read open files from disk with `FiF_ignoreunsavedChangesInOpenedFiles` (SRCH-FINDER-1; `results::tests::finder_config_applies_and_is_written`, `find_in_files::tests::ignoring_unsaved_changes_reads_open_files_from_disk`)",
    ),
    (
        "noUpdate",
        "kept, never acted on: Tessera has no updater and reaches no network (00-overview)",
    ),
    (
        "Auto-detection",
        "applied: window and tab activation check the files it names and ask, reload or go to the end by its value (VIEW-EXT-1, `Parameters.cpp:6169-6196`; `every_auto_detection_value`, `documents::external_change::tests`)",
    ),
    (
        "CheckHistoryFiles",
        "applied: `yes` drops a recent file that is gone at launch (FILE-RECENT-1, `Notepad_plus.cpp:684-691`)",
    ),
    (
        "TrayIcon",
        "kept, no effect on macOS: no tray (windows-mapping)",
    ),
    (
        "MaintainIndent",
        "applied: Zed's `auto_indent`, 0 `none`, 1 `preserve_indent`, 2 `none` plus [Tessera advanced indentation](../03-editing.md#maintain-indent-edit-indent-1) (`Notepad_plus.cpp:3837-4082`)",
    ),
    (
        "TagsMatchHighLight",
        "applied: the tag at the caret and its match light in XML, HTML, PHP, ASP and JSP, and with `TagAttrHighLight` its attributes (EDIT-TAG-1, `matching::tests::the_tag_at_the_caret_lights_with_its_match`)",
    ),
    (
        "RememberLastSession",
        "applied: quit writes `session.xml` and launch restores it (VIEW-QUIT-1, VIEW-LAUNCH-1)",
    ),
    (
        "KeepSessionAbsentFileEntries",
        "applied: `yes` asks once per session load and keeps each missing file as an empty read-only placeholder the session writes back (VIEW-LAUNCH-2, `missing_session_files_become_placeholders_when_kept`)",
    ),
    (
        "DetectEncoding",
        "applied: `no` turns uchardet off for a document's load (ENC-LOAD-3, `Buffer.cpp:2258-2262`; `detect_encoding_no_skips_uchardet`)",
    ),
    (
        "SaveAllConfirm",
        "applied: Save All of more than the active document asks first; \"Always yes\" turns it off (FILE-SAVEALL-1, test `save_all_asks_first`)",
    ),
    (
        "NewDocDefaultSettings",
        "applied: each attribute's row says how (CFG-APPLY-1)",
    ),
    (
        "langsExcluded",
        "applied: excluded languages leave the Language menu, and `langMenuCompact` picks the menu with letter submenus or the flat one (LANG-MENU-5, test `language_menu_follows_langs_excluded`)",
    ),
    (
        "Print",
        "applied: File > Print... and Print Now (FILE-PRINT-1, FILE-PRINT-2)",
    ),
    (
        "Backup",
        "applied: `action` 1 copies the file a Save replaces to `<name>.bak` beside it, 2 to `nppBackup/<name>.<time>.bak`, into `dir` when `useCustumDir` (FILE-BACKUP-1, `NppIO.cpp:1794-1877`; `names_and_folders`, `a_save_backs_up_the_file_it_replaces`, `a_failed_backup_asks_before_saving`)",
    ),
    (
        "TaskList",
        "applied: Ctrl+Tab and Ctrl+Shift+Tab (⌃Tab on macOS) open the document switcher of both views when `yes`, else activate the next or previous tab (VIEW-SWITCH-1, `NppCommands.cpp:4037-4068`; `the_task_list_opens_in_mru_order_and_picks`, `without_the_task_list_ctrl_tab_goes_to_the_next_tab`)",
    ),
    (
        "MRU",
        "applied: the document switcher lists by last use, opening on the document used before, and a close activates the view's most recently used tab; `no` lists in tab order and a close activates the neighbour (VIEW-SWITCH-1, `NppBigSwitch.cpp:1344-1362`, `Notepad_plus.cpp:4995-5020`; `the_task_list_opens_in_mru_order_and_picks`, `mru_chooses_the_tab_a_close_activates`)",
    ),
    (
        "URL",
        "applied: links are marked and a double click opens them unless 0; 2 and 4 underline (03-editing, EDIT-URL-1)",
    ),
    (
        "uriCustomizedSchemes",
        "applied: the link schemes after the built-in five (03-editing, EDIT-URL-1)",
    ),
    (
        "globalOverride",
        "applied: each flag lays that part of the Global override style over every style, set by the Style Configurator's checks (STYLE-OVR-1, `highlight::tests::the_global_override_restyles_open_documents`, `configurator::tests::the_global_override_checks_set_the_flags`)",
    ),
    ("auto-completion", "kept, no effect yet"),
    (
        "auto-insert",
        "applied: typing closes each pair that is `yes`, and `UserDefinePair`, as `insertMatchedChars` does; Zed's own closing is off (EDIT-PAIR-1, test `auto_insert_follows_config_xml`)",
    ),
    (
        "sessionExt",
        "applied: a file with this extension, however opened, loads as a session and is skipped inside one (FILE-OPEN-EXT-1, `a_session_extension_file_loads_as_a_session`)",
    ),
    (
        "workspaceExt",
        "applied: a file with this extension, however opened, opens in Project Panel 1 and is skipped inside a session (FILE-OPEN-EXT-1, `a_workspace_extension_file_opens_in_project_panel_1`)",
    ),
    (
        "MenuBar",
        "kept, no effect on macOS: the menu bar is the system's",
    ),
    (
        "DialogFont",
        "kept, no effect on macOS: dialogs use the system font",
    ),
    (
        "openSaveDir",
        "applied: the folder every open and save panel starts in, Open, Save, sessions, Run, the hash tools, the imports, Folder as Workspace and Projects 1–3 included (FILE-DIR-1, `panels_start_in_the_open_save_dir_folder`, `every_panel_starts_in_the_open_save_dir_folder`, `the_project_panels_start_in_the_open_save_dir_folder`)",
    ),
    (
        "titleBar",
        "applied: `short` shows the active document's file name in the window title, else its full path, after `*` while unsaved (VIEW-TITLE-1, `Notepad_plus.cpp:4360-4394`; `the_title_follows_title_bar_short`)",
    ),
    (
        "insertDateTime",
        "applied: the customized format (EDIT-DATE-1) and the short and long order (EDIT-DATE-2)",
    ),
    (
        "wordCharList",
        "applied: the word keys, double-click and word commands (EDIT-WORD-1)",
    ),
    (
        "delimiterSelection",
        "applied: ⌘+double-click selects between the delimiters (EDIT-WORD-1)",
    ),
    (
        "largeFileRestriction",
        "applied: a file of `fileSizeMB` or more opens in large-file mode when `isEnabled`: no styling, no snapshot, no backup on save, no language from its content, word wrap off with `deactivateWordWrap`; past 2 GB it asks first unless `suppress2GBWarning` (VIEW-LARGE-1; `a_large_file_turns_its_features_off`, `a_2gb_file_asks_first`)",
    ),
    ("multiInst", "per field (VIEW-INST-2, PANEL-KEEP-1)"),
    (
        "MISC",
        "kept, no effect yet, or none on macOS (Windows rendering and dialogs)",
    ),
    (
        "Searching",
        "applied: the Find window reads it at each use, the Replace tab's two boxes and Preferences > Searching write it (SRCH-CFG-1; `find_window::tests::searching_options_apply`, `replace_boxes_write_and_apply`); `incrementalSearchBarAtTop` puts the incremental bar above the document, else below, and the bar's ˄/˅ button flips it (SRCH-INC-1, `Notepad_plus.cpp:807`; `incremental::tests::the_bar_follows_config_xml`)",
    ),
    (
        "searchEngine",
        "kept; used only when the user runs Search on Internet, never on its own",
    ),
    (
        "shortcutsXmlHMAC",
        "kept byte for byte: M5's `shortcuts.xml` check reads it",
    ),
    (
        "MarkAll",
        "applied: Style all occurrences of token matches case and whole words as these say (`marks::tests::style_all_token_follows_the_mark_all_options`)",
    ),
    (
        "SmartHighLight",
        "applied: smart highlighting with its match case, whole word, Find-settings and other-view rules (EDIT-SMART-1, `smart_highlight::tests`)",
    ),
    ("DarkMode", "kept; each field's row says what it does"),
    (
        "ColorPickerCustomColors",
        "kept, no effect on macOS: the system colour panel keeps its own",
    ),
    ("ScintillaPrimaryView", "kept, no effect yet"),
    (
        "FindHistory",
        "applied: the Find window starts from it and the exit write saves it back, the four lists capped and long entries skipped (SRCH-HIST-1, SRCH-CFG-1; `find_window::tests::find_history_is_read_at_creation_and_written_at_quit`, `transparency_follows_focus_and_the_controls`)",
    ),
    (
        "History",
        "applied: File > Recent Files, its length, submenu and labels (FILE-RECENT-1)",
    ),
];

/// Effects of single fields, before their entry's: the fields Tessera applies, and how
/// (`crates/tessera/src/preferences.rs`, CFG-APPLY-1).
const FIELD_EFFECTS: &[(&str, Option<&str>, &str)] = &[
    (
        "ToolBar",
        Some("visible"),
        "applied: `no` hides Notepad++'s toolbar along the top of the window, under the menu bar (VIEW-TOOLBAR-1, `Parameters.cpp:6063`, `Notepad_plus.cpp:785`, `:799`; `the_toolbar_follows_config_xml`)",
    ),
    (
        "ToolBar",
        None,
        "kept, no effect: Notepad++ draws the icon set of `DarkMode`'s `lightToolBarIconSet` or `darkToolBarIconSet` for its mode and only writes it here at exit (`Notepad_plus.cpp:783-784`, `Parameters.cpp:7670-7715`), so Tessera reads those fields and writes this one as read (VIEW-TOOLBAR-1)",
    ),
    (
        "ScintillaPrimaryView",
        Some("disableAdvancedScrolling"),
        "kept, no effect on macOS: `yes` makes the editor keep a mouse-wheel message instead of passing it to the window under the pointer (`ScintillaEditView.cpp:562-576`), a workaround for Windows touchpad drivers (Synaptics); macOS sends each scroll event to the view under the pointer, and Zed scrolls the view it reaches",
    ),
    (
        "ScintillaPrimaryView",
        Some("borderEdge"),
        "kept, no effect on macOS: it sets the editor window's Win32 frame style, `WS_EX_CLIENTEDGE` (a sunken 3D edge), or `WS_BORDER` in dark mode (`ScintillaEditView::setBorderEdge`, `ScintillaEditView.cpp:4616-4640`; `Notepad_plus.cpp:388-389`); a macOS view has no client edge, and Zed's pane draws none",
    ),
    (
        "ScintillaPrimaryView",
        Some("borderWidth"),
        "applied: the pixels between the tab bar and the editor and around the editor on its other sides, none while the tab bar is hidden (VIEW-TABBAR-1, `DocTabView::reSizeTo`, `DocTabView.cpp:263-284`; `the_editor_keeps_border_width_from_the_tab_bar`)",
    ),
    (
        "ScintillaPrimaryView",
        Some("smoothFont"),
        "kept, no effect on macOS: `yes` sets `SCI_SETFONTQUALITY(SC_EFF_QUALITY_LCD_OPTIMIZED)`, Windows' ClearType (`Notepad_plus.cpp:382-386`); macOS has had no subpixel antialiasing since 10.14, and Zed antialiases every font the same way",
    ),
    (
        "MISC",
        Some("saveDlgExtFilterToAllTypes"),
        "kept, no effect on macOS: the state of the Windows Save As dialog's \"Append extension\" check box (`CustomFileDialog`, `NppIO.cpp:2010`, `:2029`, `:2041`); Tessera's Save As is Zed's path prompt, with no file-type list, so no extension is appended either way",
    ),
    (
        "MISC",
        Some("writeTechnologyEngine"),
        "kept, no effect on macOS: picks GDI or a DirectWrite mode for Scintilla's drawing (`SCI_SETTECHNOLOGY`, `ScintillaEditView.cpp:480-500`), Windows' text renderers; Zed draws text with Core Text and Metal",
    ),
    (
        "DarkMode",
        Some("colorTone"),
        "applied: in dark mode, the tone (0 black, 1–6 red, green, blue, purple, cyan, olive, 32 the `customColor*` fields) colours Tessera's dark Zed theme's tab bar, tabs, status bar, panels, text, borders and hovered and disabled controls, as Notepad++ paints its chrome (`NppDarkMode.cpp:214-418`; `themes::tests::the_dark_tone_colours_the_dark_chrome`, `npp_core::dark_mode::tests`)",
    ),
    (
        "DarkMode",
        Some("customColorTop"),
        "applied: in dark mode, the tone's or (tone 32) this field's colour on Tessera's dark Zed theme: the tab bar's and panels' background, `pureBackground` (`TabBar.cpp:1258`, `DockingCont.cpp:289`; `themes::tests::the_dark_tone_colours_the_dark_chrome`, `npp_core::dark_mode::tests`)",
    ),
    (
        "DarkMode",
        Some("customColorMain"),
        "applied: in dark mode, the tone's or (tone 32) this field's colour on Tessera's dark Zed theme: an inactive tab's and the status bar's background, `background` (`TabBar.cpp:1453`, `StatusBar.cpp:70`; `themes::tests::the_dark_tone_colours_the_dark_chrome`, `npp_core::dark_mode::tests`)",
    ),
    (
        "DarkMode",
        Some("customColorActive"),
        "applied: in dark mode, the tone's or (tone 32) this field's colour on Tessera's dark Zed theme: the active tab's background, `softerBackground` (`TabBar.cpp:1452`; `themes::tests::the_dark_tone_colours_the_dark_chrome`, `npp_core::dark_mode::tests`)",
    ),
    (
        "DarkMode",
        Some("customColorText"),
        "applied: in dark mode, the tone's or (tone 32) this field's colour on Tessera's dark Zed theme: text, `text` (`TabBar.cpp:1462`, `StatusBar.cpp:125`; `themes::tests::the_dark_tone_colours_the_dark_chrome`, `npp_core::dark_mode::tests`)",
    ),
    (
        "DarkMode",
        Some("customColorDarkText"),
        "applied: in dark mode, the tone's or (tone 32) this field's colour on Tessera's dark Zed theme: muted text such as an inactive tab's, `darkerText` (`TabBar.cpp:1463`; `themes::tests::the_dark_tone_colours_the_dark_chrome`, `npp_core::dark_mode::tests`)",
    ),
    (
        "DarkMode",
        Some("customColorDisabledText"),
        "applied: in dark mode, the tone's or (tone 32) this field's colour on Tessera's dark Zed theme: a disabled control's label, `disabledText` (`NppDarkMode.cpp:1180`, `:1481`, `:2099`; `themes::tests::the_dark_tone_colours_the_dark_chrome`, `npp_core::dark_mode::tests`)",
    ),
    (
        "DarkMode",
        Some("customColorEdge"),
        "applied: in dark mode, the tone's or (tone 32) this field's colour on Tessera's dark Zed theme: borders, `edge` (`TabBar.cpp:1605`, `StatusBar.cpp:98`; `themes::tests::the_dark_tone_colours_the_dark_chrome`, `npp_core::dark_mode::tests`)",
    ),
    (
        "DarkMode",
        Some("customColorHotEdge"),
        "applied: in dark mode, the tone's or (tone 32) this field's colour on Tessera's dark Zed theme: a hot or focused control's frame, `hotEdge` (`NppDarkMode.cpp:1932`, `:2127`; `themes::tests::the_dark_tone_colours_the_dark_chrome`, `npp_core::dark_mode::tests`)",
    ),
    (
        "DarkMode",
        Some("customColorDisabledEdge"),
        "applied: in dark mode, the tone's or (tone 32) this field's colour on Tessera's dark Zed theme: a disabled control's frame, `disabledEdge` (`NppDarkMode.cpp:1934`, `:2127`; `themes::tests::the_dark_tone_colours_the_dark_chrome`, `npp_core::dark_mode::tests`)",
    ),
    (
        "DarkMode",
        Some("customColorMenuHotTrack"),
        "applied: in dark mode, the tone's or (tone 32) this field's colour on Tessera's dark Zed theme: a hovered list item or control, `hotBackground` (`NppDarkMode.cpp:2075`, `:3326`, `:3388`; `themes::tests::the_dark_tone_colours_the_dark_chrome`, `npp_core::dark_mode::tests`); its menu-bar and toolbar hot track has no counterpart, the menu bar being the system's and Tessera's toolbar using Zed's button hover",
    ),
    (
        "DarkMode",
        Some("customColorError"),
        "kept, no effect on macOS: `errorBackground` colours only the Shortcut Mapper grid's protected cells (`ShortcutMapper.cpp:188`) and is handed to Win32 plugins (`NPPM_GETDARKMODECOLORS`, `NppBigSwitch.cpp:3780`); Tessera's Shortcut Mapper is a list with no such cells, and Tessera loads no Win32 plugins",
    ),
    (
        "DarkMode",
        Some("customColorLinkText"),
        "kept, no effect on macOS: `linkText` colours only a highlighted button-style tab's label (`TCS_BUTTONS`, `NppDarkMode.cpp:1627-1632`) and is handed to Win32 plugins (`NppBigSwitch.cpp:3784`); Tessera has no button-style tab control",
    ),
    (
        "DarkMode",
        Some("darkToolBarIconSet"),
        "applied: in dark mode, the toolbar's icon set: 1 and 3 (the large sets) draw 32-point buttons, 0, 2 and 4 16-point ones, each with Zed's icon or a text label (VIEW-TOOLBAR-1, `NppDarkMode::getToolbarIconInfo`, `NppDarkMode.cpp:582-596`, `Notepad_plus.cpp:783-784`, `ToolBar.cpp:267`; `the_toolbar_follows_config_xml`, `npp_core::toolbar::tests`); the Find results panel's tab icon it also picks (`FindReplaceDlg.cpp:3876`) has no counterpart, Tessera's panels drawing no tab icons",
    ),
    (
        "DarkMode",
        Some("darkTbFluentColor"),
        "kept, no effect on macOS: part of the toolbar's icon look in dark mode (`NppDarkMode::getToolbarIconInfo`, `NppDarkMode.cpp:582-645`; `Notepad_plus.cpp:783-790`, `ImageListSet.cpp:236-301`), also choosing the Find results panel's tab icon (`FindReplaceDlg.cpp:3876`); Tessera's toolbar draws Zed's one-colour icons in the theme's colours, and its panels draw no tab icons",
    ),
    (
        "DarkMode",
        Some("darkTbFluentCustomColor"),
        "kept, no effect on macOS: part of the toolbar's icon look in dark mode (`NppDarkMode::getToolbarIconInfo`, `NppDarkMode.cpp:582-645`; `Notepad_plus.cpp:783-790`, `ImageListSet.cpp:236-301`), also choosing the Find results panel's tab icon (`FindReplaceDlg.cpp:3876`); Tessera's toolbar draws Zed's one-colour icons in the theme's colours, and its panels draw no tab icons",
    ),
    (
        "DarkMode",
        Some("darkTbFluentMono"),
        "kept, no effect on macOS: part of the toolbar's icon look in dark mode (`NppDarkMode::getToolbarIconInfo`, `NppDarkMode.cpp:582-645`; `Notepad_plus.cpp:783-790`, `ImageListSet.cpp:236-301`), also choosing the Find results panel's tab icon (`FindReplaceDlg.cpp:3876`); Tessera's toolbar draws Zed's one-colour icons in the theme's colours, and its panels draw no tab icons",
    ),
    (
        "DarkMode",
        Some("darkTabIconSet"),
        "kept, no effect on macOS: picks the image list of document status icons (saved, unsaved, read-only, monitored) on the tabs in dark mode (`NppDarkMode::getTabIconSet`, `NppDarkMode.cpp:658-661`; `Notepad_plus.cpp:307-330`, `TAB_ALTICONS`); Tessera's tabs are Zed's, which draw no such icons and show an unsaved document with Zed's dot",
    ),
    (
        "DarkMode",
        Some("lightToolBarIconSet"),
        "applied: in light mode, the toolbar's icon set: 1 and 3 (the large sets) draw 32-point buttons, 0, 2 and 4 16-point ones, each with Zed's icon or a text label (VIEW-TOOLBAR-1, `NppDarkMode::getToolbarIconInfo`, `NppDarkMode.cpp:582-596`, `Notepad_plus.cpp:783-784`, `ToolBar.cpp:267`; `the_toolbar_follows_config_xml`, `npp_core::toolbar::tests`); the Find results panel's tab icon it also picks (`FindReplaceDlg.cpp:3876`) has no counterpart, Tessera's panels drawing no tab icons",
    ),
    (
        "DarkMode",
        Some("lightTbFluentColor"),
        "kept, no effect on macOS: part of the toolbar's icon look in light mode (`NppDarkMode::getToolbarIconInfo`, `NppDarkMode.cpp:582-645`; `Notepad_plus.cpp:783-790`, `ImageListSet.cpp:236-301`), also choosing the Find results panel's tab icon (`FindReplaceDlg.cpp:3876`); Tessera's toolbar draws Zed's one-colour icons in the theme's colours, and its panels draw no tab icons",
    ),
    (
        "DarkMode",
        Some("lightTbFluentCustomColor"),
        "kept, no effect on macOS: part of the toolbar's icon look in light mode (`NppDarkMode::getToolbarIconInfo`, `NppDarkMode.cpp:582-645`; `Notepad_plus.cpp:783-790`, `ImageListSet.cpp:236-301`), also choosing the Find results panel's tab icon (`FindReplaceDlg.cpp:3876`); Tessera's toolbar draws Zed's one-colour icons in the theme's colours, and its panels draw no tab icons",
    ),
    (
        "DarkMode",
        Some("lightTbFluentMono"),
        "kept, no effect on macOS: part of the toolbar's icon look in light mode (`NppDarkMode::getToolbarIconInfo`, `NppDarkMode.cpp:582-645`; `Notepad_plus.cpp:783-790`, `ImageListSet.cpp:236-301`), also choosing the Find results panel's tab icon (`FindReplaceDlg.cpp:3876`); Tessera's toolbar draws Zed's one-colour icons in the theme's colours, and its panels draw no tab icons",
    ),
    (
        "DarkMode",
        Some("lightTabIconSet"),
        "kept, no effect on macOS: picks the image list of document status icons (saved, unsaved, read-only, monitored) on the tabs in light mode (`NppDarkMode::getTabIconSet`, `NppDarkMode.cpp:658-661`; `Notepad_plus.cpp:307-330`, `TAB_ALTICONS`); Tessera's tabs are Zed's, which draw no such icons and show an unsaved document with Zed's dot",
    ),
    (
        "MISC",
        Some("hideMenuRightShortcuts"),
        "kept, no effect on macOS: it removes the ＋ ▼ ✕ items Notepad++ puts at the right end of its Win32 menu bar (`Notepad_plus.rc:1366-1371`, `NppBigSwitch.cpp:4438-4459`, at launch `Notepad_plus.cpp:874-878`), not the shortcut text of menu items; the macOS menu bar has no such items (`tools/gen_menu.py` leaves them out), New and Close being in the File menu and the documents in the Window menu",
    ),
    (
        "MISC",
        Some("muteSounds"),
        "applied: `yes` silences the Find window's Not found beep, Tessera's only sound (`FindReplaceDlg.cpp:4445-4446`; SRCH-MAC-1; `find_window::tests::not_found_beeps_unless_sounds_are_muted`)",
    ),
    (
        "FindHistory",
        Some("fifProjectPanel1"),
        "applied: the Find in Projects tab's Project Panel 1 box, cleared at activation while that panel is hidden (SRCH-FIP-1, `find_in_files::tests::find_in_projects_searches_the_checked_panels`)",
    ),
    (
        "FindHistory",
        Some("fifProjectPanel2"),
        "applied: the Find in Projects tab's Project Panel 2 box, cleared at activation while that panel is hidden (SRCH-FIP-1, `find_in_files::tests::find_in_projects_searches_the_checked_panels`)",
    ),
    (
        "FindHistory",
        Some("fifProjectPanel3"),
        "applied: the Find in Projects tab's Project Panel 3 box, cleared at activation while that panel is hidden (SRCH-FIP-1, `find_in_files::tests::find_in_projects_searches_the_checked_panels`)",
    ),
    (
        "FindHistory",
        Some("incrementalMatchCase"),
        "applied: the incremental bar's box starts from it each time the bar shows and a click on the box writes it (SRCH-INC-1, `FindReplaceDlg.cpp:6507-6509`, `:6566-6579`; `incremental::tests::the_bar_follows_config_xml`, `find_window::tests::find_history_is_read_at_creation_and_written_at_quit`)",
    ),
    (
        "FindHistory",
        Some("incrementalHighlightAll"),
        "applied: the incremental bar's box starts from it each time the bar shows and a click on the box writes it (SRCH-INC-1, `FindReplaceDlg.cpp:6507-6509`, `:6566-6579`; `incremental::tests::the_bar_follows_config_xml`, `find_window::tests::find_history_is_read_at_creation_and_written_at_quit`)",
    ),
    (
        "FindHistory",
        Some("incrementalCount"),
        "applied: the incremental bar's box starts from it each time the bar shows and a click on the box writes it (SRCH-INC-1, `FindReplaceDlg.cpp:6507-6509`, `:6566-6579`; `incremental::tests::the_bar_follows_config_xml`, `find_window::tests::find_history_is_read_at_creation_and_written_at_quit`)",
    ),
    (
        "MISC",
        Some("fileSwitcherWithoutExtColumn"),
        "applied: `yes` hides the Document List's Ext. column (DL-PANEL-2, `VerticalFileSwitcherListView.cpp:99-129`; `the_misc_options_set_the_columns_and_groups`)",
    ),
    (
        "MISC",
        Some("fileSwitcherExtWidth"),
        "applied: the Document List's Ext. column width in points (DL-PANEL-2, `VerticalFileSwitcherListView.cpp:99-129`; `the_misc_options_set_the_columns_and_groups`)",
    ),
    (
        "MISC",
        Some("fileSwitcherWithoutPathColumn"),
        "applied: `no` shows the Document List's Path column (DL-PANEL-2, `VerticalFileSwitcherListView.cpp:99-129`; `the_misc_options_set_the_columns_and_groups`)",
    ),
    (
        "MISC",
        Some("fileSwitcherPathWidth"),
        "applied: the Document List's Path column width in points (DL-PANEL-2, `VerticalFileSwitcherListView.cpp:99-129`; `the_misc_options_set_the_columns_and_groups`)",
    ),
    (
        "MISC",
        Some("fileSwitcherNoGroups"),
        "applied: `yes` lists the Document List flat, the active view first; else the main view's group leads (DL-PANEL-2, `VerticalFileSwitcherListView.cpp:99-129`; `the_misc_options_set_the_columns_and_groups`)",
    ),
    (
        "MISC",
        Some("docPeekOnTab"),
        "applied: hovering a tab whose document no view shows peeks at it (VIEW-PEEK-1, `NppNotification.cpp:684-716`; `a_hovered_tab_peeks_at_its_document`)",
    ),
    (
        "MISC",
        Some("docPeekOnMap"),
        "applied: the visible Document Map temporarily shows an inactive document while its tab is hovered (DM-PEEK-1, `NppNotification.cpp:718-763`; `document_map_peeks_without_activating_the_tab`)",
    ),
    (
        "MISC",
        Some("isFawSymlinkAllowed"),
        "applied: `no` lists no symbolic link in Folder as Workspace, read when a folder is added (FAW-LINK-1, `fileBrowser.cpp:1009`; `links_are_listed_only_when_allowed`)",
    ),
    (
        "MISC",
        Some("sortFunctionList"),
        "applied: `yes` sorts the Function List of a document it has not shown yet (FL-PANEL-5, `functionListPanel.cpp:317-322`; `sort_function_list_sorts_a_new_document`)",
    ),
    (
        "openSaveDir",
        Some("value"),
        "applied: 0 the active document's folder, 1 the last used folder, 2 `defaultDirPath` (FILE-DIR-1, `Notepad_plus.cpp:7345-7358`; `panels_start_in_the_open_save_dir_folder`)",
    ),
    (
        "openSaveDir",
        Some("defaultDirPath"),
        "applied: with `value` 2, the panels' folder, `%NAME%` expanded, while it exists (FILE-DIR-1, `Parameters.cpp:3184-3196`; `panels_start_in_the_open_save_dir_folder`)",
    ),
    (
        "openSaveDir",
        Some("lastUsedDirPath"),
        "applied: with `value` 1, the panels' folder, set to the folder each panel returns in (FILE-DIR-1, `CustomFileDialog.cpp:875-881`; `panels_start_in_the_open_save_dir_folder`)",
    ),
    (
        "NewDocDefaultSettings",
        Some("addNewDocumentOnStartup"),
        "applied: with `RememberLastSession`, a new document opens in front after the session at launch (CFG-APPLY-1, `Notepad_plus_Window.cpp:349-352`; `a_new_document_opens_after_the_session_when_asked`)",
    ),
    (
        "NewDocDefaultSettings",
        Some("useContentAsTabName"),
        "applied: an untitled tab File > Rename did not name takes its first line as its name (CFG-APPLY-1, `NppIO.cpp:2213-2262`; `an_untitled_tab_takes_its_first_line_as_its_name`)",
    ),
    (
        "NewDocDefaultSettings",
        Some("lang"),
        "applied: a new document's language, by `LangType` index; the user language with no `udl` is Normal Text (CFG-APPLY-1, `Buffer.cpp:1812-1849`; `new_documents_take_the_preferred_language_and_code_page`)",
    ),
    (
        "NewDocDefaultSettings",
        Some("udl"),
        "applied: the user-defined language a new document takes when `lang` is the user language; one no longer installed is Normal Text (CFG-APPLY-1, `Buffer.cpp:1816-1847`; `new_documents_take_the_preferred_language_and_code_page`)",
    ),
    (
        "NewDocDefaultSettings",
        Some("codepage"),
        "applied: a code page other than -1 makes a new document ANSI in it (CFG-APPLY-1, `Buffer.cpp:111-113`; `new_documents_take_the_preferred_language_and_code_page`)",
    ),
    (
        "largeFileRestriction",
        Some("allowAutoCompletion"),
        "applied: in a large document, typing neither auto-inserts, opens the list nor shows a call tip unless `yes` (VIEW-LARGE-1, `NppNotification.cpp:213`; `a_large_document_completes_nothing_while_typing`)",
    ),
    (
        "largeFileRestriction",
        Some("allowBraceMatch"),
        "applied: in a large document, brace matching lights nothing unless `yes` (VIEW-LARGE-1, `Notepad_plus.cpp:3222`; `a_large_document_lights_no_brace`)",
    ),
    (
        "largeFileRestriction",
        Some("allowSmartHilite"),
        "applied: in a large document, smart highlighting lights nothing unless `yes` (VIEW-LARGE-1, `NppNotification.cpp:458,477`; `a_large_document_lights_no_occurrence`)",
    ),
    (
        "largeFileRestriction",
        Some("allowClickableLink"),
        "applied: in a large document, links are neither underlined nor opened by a double click unless `yes` (VIEW-LARGE-1, `Notepad_plus.cpp:3722`; `a_large_document_has_no_clickable_link`)",
    ),
    (
        "multiInst",
        Some("clipboardHistory"),
        "applied: under `-nosession`, Clipboard History reopens at launch only when `yes` (PANEL-KEEP-1, `Notepad_plus.cpp:897-933`; `panels_open_at_the_last_exit_reopen_at_launch`)",
    ),
    (
        "multiInst",
        Some("documentList"),
        "applied: under `-nosession`, the Document List reopens at launch only when `yes` (PANEL-KEEP-1, `Notepad_plus.cpp:897-933`; `panels_open_at_the_last_exit_reopen_at_launch`)",
    ),
    (
        "multiInst",
        Some("characterPanel"),
        "applied: under `-nosession`, the Character Panel reopens at launch only when `yes` (PANEL-KEEP-1, `Notepad_plus.cpp:897-933`; `panels_open_at_the_last_exit_reopen_at_launch`)",
    ),
    (
        "multiInst",
        Some("projectPanels"),
        "applied: under `-nosession`, Projects 1-3 reopens at launch only when `yes` (PANEL-KEEP-1, `Notepad_plus.cpp:897-933`; `panels_open_at_the_last_exit_reopen_at_launch`)",
    ),
    (
        "multiInst",
        Some("documentMap"),
        "applied: under `-nosession`, the Document Map reopens at launch only when `yes` (PANEL-KEEP-1, `Notepad_plus.cpp:897-933`; `panels_open_at_the_last_exit_reopen_at_launch`)",
    ),
    (
        "multiInst",
        Some("fuctionList"),
        "applied: under `-nosession`, the Function List reopens at launch only when `yes` (PANEL-KEEP-1, `Notepad_plus.cpp:897-933`; `panels_open_at_the_last_exit_reopen_at_launch`)",
    ),
    (
        "TabBar",
        Some("dragAndDrop"),
        "applied: `no` stops a tab being dragged (VIEW-TABBAR-1, `TabBar.cpp:883-888`; `the_tab_bar_follows_config_xml`)",
    ),
    (
        "TabBar",
        Some("drawTopBar"),
        "applied: the active tab's top bar, the focused or unfocused indicator (VIEW-TABBAR-1, `TabBar.cpp:1545-1572`; `tab_tints_follow_draw_top_bar_and_draw_inactive_tab`)",
    ),
    (
        "TabBar",
        Some("drawInactiveTab"),
        "applied: inactive tabs take *Inactive tabs*' background, else the active tab's (VIEW-TABBAR-1, `TabBar.cpp:1575-1590`; `tab_tints_follow_draw_top_bar_and_draw_inactive_tab`)",
    ),
    (
        "TabBar",
        Some("reduce"),
        "applied: `no` draws taller tabs, 25 to 22 (VIEW-TABBAR-1, `Notepad_plus.cpp:466`; `the_tab_bar_follows_config_xml`)",
    ),
    (
        "TabBar",
        Some("pinButton"),
        "applied: every tab has a pin button beside its close button (VIEW-TABBAR-1, `TabBar.cpp:1632-1700`; `the_tab_bar_follows_config_xml`)",
    ),
    (
        "TabBar",
        Some("showOnlyPinnedButton"),
        "applied: only pinned tabs have a pin button (VIEW-TABBAR-1, `TabBar.cpp:1679-1683`; `the_tab_bar_follows_config_xml`)",
    ),
    (
        "TabBar",
        Some("doubleClick2Close"),
        "applied: a double click on a tab closes it through fileClose, asking Notepad++'s save question for an unsaved document (VIEW-TABBAR-1, `TabBar.cpp:1215-1229`, `NppIO.cpp:1139-1185`; `the_tab_bar_follows_config_xml`, `a_double_click_on_a_dirty_tab_asks_before_closing_it`)",
    ),
    (
        "TabBar",
        Some("quitOnEmpty"),
        "applied: closing a window's last document sends File > Exit through the quit sequence in the last window and closes any other window, each window being an instance (VIEW-TABBAR-1, `NppIO.cpp:957-964`; `closing_the_last_document_quits_when_config_says`, `closing_the_last_document_of_one_of_two_windows_closes_that_window`)",
    ),
    (
        "TabBar",
        Some("tabCompactLabelLen"),
        "applied: a longer file name shows its first characters and `...` (VIEW-TABBAR-1, `Buffer.cpp:294-305`; `the_tab_bar_follows_config_xml`, `a_long_name_is_compacted`)",
    ),
    (
        "TabBar",
        Some("vertical"),
        "applied: the tabs stand in a column on the document's left, one under another, scrolling up and down, whatever `multiLine` says (VIEW-TABBAR-1, `TCS_VERTICAL | TCS_MULTILINE`, `TabBar.cpp:58`; `the_tabs_stand_beside_the_document_with_vertical`); deviation: the labels stay upright, where Notepad++ turns them 90 degrees (`lfEscapement = 900`, `TabBar.cpp:406-407`), GPUI drawing no turned text",
    ),
    (
        "TabBar",
        Some("multiLine"),
        "applied: the tabs wrap into rows, every tab in view, the bar growing a row at a time, where one row scrolls them sideways (VIEW-TABBAR-1, `TCS_MULTILINE`, `TabBar.cpp:64`; `the_tabs_wrap_into_rows_with_multi_line`)",
    ),
    (
        "DarkMode",
        Some("darkTabUseTheme"),
        "applied: in dark mode inactive tabs take *Inactive tabs*' background only when `yes` (VIEW-TABBAR-1, `TabBar.cpp:1459-1464`; `tab_tints_follow_draw_top_bar_and_draw_inactive_tab`)",
    ),
    (
        "DarkMode",
        Some("lightTabUseTheme"),
        "kept: Notepad++ reads it only in dark mode (`NppDarkMode::useTabTheme`, `NppDarkMode.cpp:663-666`), so it changes nothing there either (VIEW-TABBAR-1)",
    ),
    (
        "TabBar",
        Some("hide"),
        "applied: Zed's `tab_bar.show` (`Notepad_plus_Window.cpp:165-172`; test `tab_and_status_bar_fields_set_zeds_settings`)",
    ),
    (
        "TabBar",
        Some("closeButton"),
        "applied: `no` is Zed's `show_close_button` `hidden` (test `tab_and_status_bar_fields_set_zeds_settings`)",
    ),
    (
        "TabBar",
        Some("buttonsOninactiveTabs"),
        "applied: `yes` shows the close button on every tab (`always`), `no` on the active and the hovered tab (`TabBar.cpp:520-570`; test `tab_and_status_bar_fields_set_zeds_settings`)",
    ),
    (
        "ScintillaPrimaryView",
        Some("virtualSpace"),
        "kept, no effect on macOS: Zed's carets are buffer positions that cannot lie past a line's end, where Scintilla keeps a virtual column on every caret (EDIT-VS-1)",
    ),
    (
        "ScintillaPrimaryView",
        Some("lineWrapMethod"),
        "applied: wrapped rows start at the edge, at the line's indent or one level past it (EDIT-WRAP-1, `preferences::tests::line_wrap_method_maps_to_zed`)",
    ),
    (
        "MISC",
        Some("backSlashIsEscapeCharacterForSql"),
        "applied: the SQL lexer's `sql.backslash.escapes`, every open document restyled (LEX-SQL-1, `highlight::tests::the_sql_backslash_option_restyles_open_documents`)",
    ),
    (
        "ScintillaPrimaryView",
        Some("disableSelectedTextDragDrop"),
        "applied: Zed's selection drag is off (EDIT-SEL-1, `preferences::tests::drag_and_drop_follows_config`)",
    ),
    (
        "ScintillaPrimaryView",
        Some("multiSelection"),
        "applied: off, a modifier click places one caret and no command adds a selection, the multi-select ones selecting the word at the caret (EDIT-SEL-2, `preferences::tests::multi_selection_off_keeps_one_caret`, `edit_keys::tests::multi_selection_off_adds_no_caret_from_the_keyboard`)",
    ),
    (
        "ScintillaPrimaryView",
        Some("columnSel2MultiEdit"),
        "applied: off, an arrow, Home or End key leaves a column selection as one caret; on, a caret on each of its lines (EDIT-COLSEL-1, `ScintillaEditView.cpp:797-822`; `commands::column::tests::a_column_selection_becomes_carets_as_config_says`)",
    ),
    (
        "ScintillaPrimaryView",
        Some("rightClickKeepsSelection"),
        "applied: a right click in the text keeps the selection (EDIT-SEL-3, `preferences::tests::right_click_keeps_the_selection_when_asked`)",
    ),
    (
        "ScintillaPrimaryView",
        Some("selectedTextForegroundSingleColor"),
        "applied: selected text takes *Selected text colour*'s foreground, and the Style Configurator enables that well only then (EDIT-SEL-4, `preferences::tests::selected_text_takes_one_colour_when_asked`, `configurator::tests::the_selected_text_foreground_follows_its_preference`)",
    ),
    (
        "ScintillaPrimaryView",
        Some("eolMode"),
        "applied: the line-end mark in a box or plain, in *EOL custom color* for 2 and 3 (VIEW-EOL-2, `commands::representations::tests::the_eol_mode_draws_the_mark_as_notepad_plus_plus_draws_it`)",
    ),
    (
        "ScintillaPrimaryView",
        Some("npcMode"),
        "applied: a shown non-printing character draws itself, its abbreviation or its code point (VIEW-NPC-3, `commands::representations::tests::the_npc_custom_colour_and_modes_reach_the_editor`)",
    ),
    (
        "ScintillaPrimaryView",
        Some("npcCustomColor"),
        "applied: shown non-printing characters take *Non-printing characters custom color* (VIEW-NPC-3, `commands::representations::tests::the_npc_custom_colour_and_modes_reach_the_editor`)",
    ),
    (
        "ScintillaPrimaryView",
        Some("npcIncludeCcUniEOL"),
        "applied: controls and Unicode line ends take `npcMode` and the custom colour too (VIEW-NPC-3, `commands::representations::tests::the_npc_custom_colour_and_modes_reach_the_editor`)",
    ),
    (
        "DarkMode",
        Some("enable"),
        "applied: the dark styles and Zed's dark mode when `yes`, the light when `no` (STYLE-APPEAR-1, `themes::tests::the_dark_mode_fields_choose_the_styles`)",
    ),
    (
        "DarkMode",
        Some("enableWindowsMode"),
        "applied: the styles and Zed's mode follow the system's light or dark mode (STYLE-APPEAR-1, `themes::tests::the_dark_mode_fields_choose_the_styles`)",
    ),
    (
        "DarkMode",
        Some("darkThemeName"),
        "applied: the dark styles are read from and saved to `themes/` under this name (STYLE-APPEAR-1, `themes::tests::the_dark_mode_fields_choose_the_styles`)",
    ),
    (
        "DarkMode",
        Some("lightThemeName"),
        "applied: the light styles are read from and saved to `themes/` under this name, `stylers.xml` when empty (STYLE-APPEAR-1, `npp_core::theme::tests::the_dark_mode_fields_choose_the_appearance_and_files`)",
    ),
    (
        "TagsMatchHighLight",
        Some("HighLightNonHtmlZone"),
        "kept, no effect in Notepad++ either: 8.9.9 reads and writes it (`Parameters.cpp:6297`, `:7888`) and nothing uses it",
    ),
    (
        "multiInst",
        Some("folderAsWorkspace"),
        "applied: under `-nosession`, Folder as Workspace reopens at launch only when `yes` (FAW-CONFIG-2)",
    ),
    (
        "multiInst",
        Some("setting"),
        "applied: a window is an instance; under 2 a Finder open or a command-line launch makes a new window and leaves the running one's `-nosession` as it was, and under 1 and 2 Load Session or opening a session file in a window that is not empty loads it in a new window (VIEW-INST-2, `winmain.cpp:841-849`, `NppIO.cpp:2880-2901`; `a_finder_open_makes_a_window_when_always_multi_instance`, `load_session_opens_a_new_window_under_multi_instance`)",
    ),
    (
        "multiInst",
        Some("pluginPanels"),
        "kept, no effect on macOS: it reopens plugins' docked panels under `-nosession` (`Notepad_plus.cpp:924`), and a Tessera plugin runs in its own process and docks no panel (ADR 0020)",
    ),
    (
        "Print",
        Some("headerLeft"),
        "applied: the printed page's header and footer (FILE-PRINT-2)",
    ),
    (
        "Print",
        Some("headerMiddle"),
        "applied: the printed page's header and footer (FILE-PRINT-2)",
    ),
    (
        "Print",
        Some("headerRight"),
        "applied: the printed page's header and footer (FILE-PRINT-2)",
    ),
    (
        "Print",
        Some("footerLeft"),
        "applied: the printed page's header and footer (FILE-PRINT-2)",
    ),
    (
        "Print",
        Some("footerMiddle"),
        "applied: the printed page's header and footer (FILE-PRINT-2)",
    ),
    (
        "Print",
        Some("footerRight"),
        "applied: the printed page's header and footer (FILE-PRINT-2)",
    ),
    (
        "Print",
        Some("lineNumber"),
        "applied: line numbers print while the line-number margin shows and this is `yes` (FILE-PRINT-1, `print_options_come_from_config_xml`)",
    ),
    (
        "Print",
        Some("formFeedPageBreak"),
        "applied: a form feed ends its printed page (FILE-PRINT-1, `print_options_come_from_config_xml`)",
    ),
    (
        "Print",
        Some("printOption"),
        "applied: the printed colours: screen, inverted light, black on white or colour on white (FILE-PRINT-1, `printed_colours_are_the_documents_styles`)",
    ),
    (
        "Print",
        Some("headerFontName"),
        "applied: the printed header's font, Arial when empty (FILE-PRINT-2, `print_options_come_from_config_xml`)",
    ),
    (
        "Print",
        Some("headerFontStyle"),
        "applied: the printed header's bold and italic bits (FILE-PRINT-2, `print_options_come_from_config_xml`)",
    ),
    (
        "Print",
        Some("headerFontSize"),
        "applied: the printed header's size, 9 points when 0 (FILE-PRINT-2, `print_options_come_from_config_xml`)",
    ),
    (
        "Print",
        Some("footerFontName"),
        "applied: the printed footer's font, Arial when empty (FILE-PRINT-2, `print_options_come_from_config_xml`)",
    ),
    (
        "Print",
        Some("footerFontStyle"),
        "applied: the printed footer's bold and italic bits (FILE-PRINT-2, `print_options_come_from_config_xml`)",
    ),
    (
        "Print",
        Some("footerFontSize"),
        "applied: the printed footer's size, 9 points when 0 (FILE-PRINT-2, `print_options_come_from_config_xml`)",
    ),
    (
        "Print",
        Some("margeLeft"),
        "applied: the printed page's left margin in millimetres, at least the printer's (FILE-PRINT-1, `print_options_come_from_config_xml`)",
    ),
    (
        "Print",
        Some("margeRight"),
        "applied: the printed page's right margin in millimetres, at least the printer's (FILE-PRINT-1, `print_options_come_from_config_xml`)",
    ),
    (
        "Print",
        Some("margeTop"),
        "applied: the printed page's top margin in millimetres, at least the printer's (FILE-PRINT-1, `print_options_come_from_config_xml`)",
    ),
    (
        "Print",
        Some("margeBottom"),
        "applied: the printed page's bottom margin in millimetres, at least the printer's (FILE-PRINT-1, `print_options_come_from_config_xml`)",
    ),
    (
        "insertDateTime",
        Some("customizedFormat"),
        "applied: Edit > Insert > Date Time (customized) (EDIT-DATE-1)",
    ),
    (
        "MISC",
        Some("enableFoldCmdToggable"),
        "applied: Fold and Unfold Current Level each toggle the current level (VIEW-FOLD-1, test `fold_current_level_toggles_when_config_says`)",
    ),
    (
        "insertDateTime",
        Some("reverseDefaultOrder"),
        "applied: Date Time (short/long) puts the date first (EDIT-DATE-2, test `insert_date_time_follows_reverse_default_order`)",
    ),
    (
        "ScintillaPrimaryView",
        Some("isChangeHistoryEnabled"),
        "applied: 1 and 3 draw the change-history margin, 0 and 2 none (SRCH-CHG-1); 0 greys Change History's items for the session (CMD-STATE-1, change_history_off_greys_its_items_for_the_session)",
    ),
    (
        "Backup",
        Some("isSnapshotMode"),
        "applied: snapshots and periodic backup (VIEW-SNAP-1); starts `no` (CFG-DEV-6)",
    ),
    (
        "Backup",
        Some("snapshotBackupTiming"),
        "applied: the snapshot period in ms, at least 1000 (`Notepad_plus.cpp:8988-8990`)",
    ),
    (
        "TabSetting",
        Some("size"),
        "applied: Zed's `tab_size`, where langs.xml sets no `tabSettings` (`ScintillaEditView.cpp:4436-4451`)",
    ),
    (
        "TabSetting",
        Some("replaceBySpace"),
        "applied: Zed's `hard_tabs` is its opposite, where langs.xml sets no `tabSettings`",
    ),
    (
        "TabSetting",
        Some("backspaceUnindent"),
        "applied: off, Backspace in leading spaces deletes one space; on, it goes back to the tab stop; a langs.xml language with `tabSettings` uses its own (EDIT-BKSP-1, test `backspace_in_indentation_follows_config_xml`)",
    ),
    (
        "ScintillaPrimaryView",
        Some("whiteSpaceShow"),
        "applied: View > Show Symbol > Show Space and Tab, read at launch and kept on toggle; Zed's `show_whitespaces` `all` or `none` (`view::tests::view_toggles_are_kept_in_config`)",
    ),
    (
        "ScintillaPrimaryView",
        Some("eolShow"),
        "applied: View > Show Symbol > Show End of Line, read at launch and kept on toggle (`view::tests::view_toggles_are_kept_in_config`)",
    ),
    (
        "ScintillaPrimaryView",
        Some("npcShow"),
        "applied: View > Show Symbol > Show Non-Printing Characters, read at launch and kept on toggle (`view::tests::view_toggles_are_kept_in_config`)",
    ),
    (
        "ScintillaPrimaryView",
        Some("ccShow"),
        "applied: View > Show Symbol > Show Control Characters & Unicode EOL, read at launch and kept on toggle (`view::tests::view_toggles_are_kept_in_config`)",
    ),
    (
        "ScintillaPrimaryView",
        Some("wrapSymbolShow"),
        "applied: View > Show Symbol > Show Wrap Symbol, read at launch and kept on toggle (`view::tests::view_toggles_are_kept_in_config`)",
    ),
    (
        "ScintillaPrimaryView",
        Some("indentGuideLine"),
        "applied: View > Show Symbol > Show Indent Guide; Zed's `indent_guides.enabled` (`view::tests::view_toggles_are_kept_in_config`)",
    ),
    (
        "ScintillaPrimaryView",
        Some("zoom"),
        "applied: the buffer font grows by this many points at launch, written back at quit (`view::tests::zoom_is_read_and_written`)",
    ),
    (
        "ScintillaPrimaryView",
        Some("zoom2"),
        "applied: written equal to `zoom`, since Zed has one buffer font size (VIEW-SYNC-1; `view::tests::zoom_is_read_and_written`)",
    ),
    (
        "ScintillaPrimaryView",
        Some("lineNumberDynamicWidth"),
        "applied: Zed's `gutter.min_line_number_digits`, 3 when `yes`, else 4 (`ScintillaEditView.cpp:3581-3611`; Zed counts all lines; `preferences::tests::view_fields_map_to_zed`)",
    ),
    (
        "ScintillaPrimaryView",
        Some("bookMarkMargin"),
        "applied: Zed's `gutter.bookmarks` (`preferences::tests::view_fields_map_to_zed`)",
    ),
    (
        "ScintillaPrimaryView",
        Some("folderMarkStyle"),
        "applied: `none` turns Zed's `gutter.folds` off; the other styles draw as Zed's chevrons (`preferences::tests::view_fields_map_to_zed`)",
    ),
    (
        "ScintillaPrimaryView",
        Some("currentLineIndicator"),
        "applied: 0 Zed's `current_line_highlight` `none`, 1 `line`, 2 a frame (EDIT-LINE-1; `preferences::tests::current_line_frame_follows_config`)",
    ),
    (
        "ScintillaPrimaryView",
        Some("currentLineFrameWidth"),
        "applied: the frame's width in pixels with `currentLineIndicator` 2 (EDIT-LINE-1; `preferences::tests::current_line_frame_follows_config`)",
    ),
    (
        "ScintillaPrimaryView",
        Some("edgeMultiColumnPos"),
        "applied: Zed's `wrap_guides`, or the background mode with one column and `isEdgeBgMode` (EDIT-EDGE-1; `preferences::tests::view_fields_map_to_zed`)",
    ),
    (
        "ScintillaPrimaryView",
        Some("isEdgeBgMode"),
        "applied: with one edge column, the text past it is painted in Edge colour (EDIT-EDGE-1; `edge::tests::the_background_mode_paints_past_the_column`)",
    ),
    (
        "ScintillaPrimaryView",
        Some("scrollBeyondLastLine"),
        "applied: Zed's `scroll_beyond_last_line` `one_page` or `off` (`preferences::tests::view_fields_map_to_zed`)",
    ),
    (
        "ScintillaPrimaryView",
        Some("distractionFreeDivPart"),
        "applied: Distraction Free pads each side by 1/n of the width, Zed's `centered_layout` (`preferences::tests::view_fields_map_to_zed`)",
    ),
    (
        "ScintillaPrimaryView",
        Some("paddingLeft"),
        "applied: blank pixels between the gutter and the text (EDIT-PAD-1; `view::tests::padding_narrows_the_text`)",
    ),
    (
        "ScintillaPrimaryView",
        Some("paddingRight"),
        "applied: pixels taken from the wrap width (EDIT-PAD-1; `view::tests::padding_narrows_the_text`)",
    ),
    (
        "ScintillaPrimaryView",
        Some("lineNumberMargin"),
        "applied: Zed's `gutter.line_numbers` (`Notepad_plus.cpp:354-355`)",
    ),
    (
        "ScintillaPrimaryView",
        Some("npcNoInputC0"),
        "kept, no effect on macOS: typing never inserts a C0 character, as `yes` asks (`ScintillaEditView.cpp:678-686`): AppKit sends control keys to commands, not text, and GPUI keeps keys with Control away from the text input (`gpui_macos/src/window.rs:2750-2778`), so `no` has nothing to let through; the value is written back as read",
    ),
    (
        "ScintillaPrimaryView",
        Some("lineCopyCutWithoutSelection"),
        "applied: `no` makes Cut and Copy with nothing selected do nothing (EDIT-LINECOPY-1, test `cut_without_a_selection_follows_config_xml`)",
    ),
    (
        "ScintillaPrimaryView",
        Some("Wrap"),
        "applied: Zed's `soft_wrap`, `editor_width` or `none` (`Notepad_plus.cpp:394-395`)",
    ),
    (
        "Caret",
        Some("width"),
        "applied: 0–3 Zed's `cursor_shape` `bar`, 4 (Block) and 5 (Block After) `block` (`NppBigSwitch.cpp:1981-2000`, test `each_field_maps_to_its_zed_setting`). Deviation, since Zed v1.28.1 has no setting for it (`assets/settings/default.json:295-307` offers only `cursor_blink` and `cursor_shape`): Zed's bar is 2 px whatever the width (`editor/src/element.rs:11083`), so 0, which hides Scintilla's caret (`ViewStyle::IsCaretVisible`, `ViewStyle.cxx:739-743`), and 1–3 all show it; Zed's block sits after a forward selection, as Block After does, where Block draws inside it (`DrawCaretInsideSelection`, `ViewStyle.cxx:745-751`)",
    ),
    (
        "Caret",
        Some("blinkRate"),
        "applied: 0 turns Zed's `cursor_blink` off (`SCI_SETCARETPERIOD`, `NppBigSwitch.cpp:2130-2131`, test `each_field_maps_to_its_zed_setting`). Deviation, since Zed v1.28.1 has no setting for it: any other period blinks at Zed's fixed 500 ms (`CURSOR_BLINK_INTERVAL`, `editor/src/editor.rs:305`)",
    ),
    (
        "NewDocDefaultSettings",
        Some("format"),
        "applied: a new document's EOL (`Buffer.cpp:110`, ENC-EOL-1); 2 when absent (CFG-DEV-5)",
    ),
    (
        "NewDocDefaultSettings",
        Some("encoding"),
        "applied: a new document's encoding (`Buffer.cpp:111`)",
    ),
    (
        "ScintillaPrimaryView",
        Some("zoomSync"),
        "applied: View > Zoom > Synchronize, read and written (`commands::sync::tests::zoom_sync_flips_and_is_kept`)",
    ),
    (
        "MISC",
        Some("isFolderDroppedOpenFiles"),
        "applied: a dropped folder opens its files when `yes` (`folder_workspace::tests::a_drop_is_files_folders_or_refused`)",
    ),
    (
        "auto-completion",
        Some("autoCBrief"),
        "applied: with `autoCAction` 1, `yes` lists the API's brief form (`preferences::tests::auto_c_brief_lists_the_brief_api`)",
    ),
    (
        "auto-completion",
        Some("autoCAction"),
        "applied: 0 opens no list while typing (EDIT-AC-1, `AutoCompletion.cpp:1047-1084`)",
    ),
    (
        "auto-completion",
        Some("triggerFromNbChar"),
        "applied: the list opens once the word has this many characters (EDIT-AC-1)",
    ),
    (
        "auto-completion",
        Some("autoCIgnoreNumbers"),
        "applied: EDIT-AC-1's \"Ignore numbers\"",
    ),
    (
        "auto-completion",
        Some("insertSelectedItemUseENTER"),
        "applied: off, Enter on the list types a new line (EDIT-AC-1, test `list_keys_and_hints_follow_config_xml`)",
    ),
    (
        "auto-completion",
        Some("insertSelectedItemUseTAB"),
        "applied: off, Tab on the list types a tab (EDIT-AC-1, test `list_keys_and_hints_follow_config_xml`)",
    ),
    (
        "auto-completion",
        Some("funcParams"),
        "applied: off, typing shows no call tip (EDIT-AC-1, test `list_keys_and_hints_follow_config_xml`)",
    ),
];

/// What Tessera does with a field: its own effect, else its entry's (CFG-APPLY-1). The field
/// table and the Preferences dialog's tooltips both say it.
pub fn effect(entry: &str, attr: Option<&str>) -> &'static str {
    FIELD_EFFECTS
        .iter()
        .find(|(name, a, _)| *name == entry && *a == attr)
        .map(|(_, _, effect)| *effect)
        .or_else(|| {
            EFFECTS
                .iter()
                .find(|(name, _)| *name == entry)
                .map(|(_, effect)| *effect)
        })
        .unwrap_or("kept, no effect")
}

/// The field table of `docs/spec/02-formats/config.md`: one row per field.
pub fn doc_rows() -> String {
    let mut rows = String::from(
        "| Entry | Field | Rule | Default | Read | Write | Tessera |\n|---|---|---|---|---|---|---|\n",
    );
    for field in FIELDS {
        let Some(entry) = ENTRIES.iter().find(|e| e.name == field.entry) else {
            continue;
        };
        let rule = match field.rule {
            Rule::Bool { yes, no, keep } => {
                format!("`{yes}`/`{no}`, else {}", if keep { "kept" } else { no })
            }
            Rule::Int { absent: Some(v) } => format!("int, absent {v}"),
            Rule::Int { absent: None } => "int".to_owned(),
            Rule::Word => "16-bit unsigned".to_owned(),
            Rule::I64 => "64-bit int".to_owned(),
            Rule::U64 => "64-bit unsigned".to_owned(),
            Rule::Range { min, max } => format!("{min}–{max}, else kept"),
            Rule::Clamp { min, max } => format!("clamped {min}–{max}"),
            Rule::Str { absent: Some(v) } => format!("string, absent `{v}`"),
            Rule::Str { absent: None } => "string".to_owned(),
            Rule::NonEmpty => "string, if not empty".to_owned(),
            Rule::Text => "text".to_owned(),
            Rule::Choice { map, other } => format!(
                "one of {}{}",
                map.iter()
                    .map(|(from, _)| format!("`{from}`"))
                    .collect::<Vec<_>>()
                    .join(" "),
                other.map_or(String::new(), |o| format!(", else `{o}`"))
            ),
            Rule::Stoi => "`stoi`, all or none".to_owned(),
            Rule::Special => "see CFG-READ".to_owned(),
        };
        let rule = if field.group && !matches!(field.rule, Rule::Stoi) {
            format!("{rule}; all or none")
        } else {
            rule
        };
        let default = if field.default.is_empty() {
            "\"\"".to_owned()
        } else {
            format!("`{}`", field.default)
        };
        let effect = effect(field.entry, field.attr);
        rows.push_str(&format!(
            "| {} | {} | {rule} | {default} | `Parameters.cpp:{}` | `:{}` | {effect} |\n",
            field.entry,
            field.attr.map_or("(text)".to_owned(), |a| format!("`{a}`")),
            entry.read,
            entry.write,
        ));
    }
    rows
}

/// `std::stoi`: optional leading white space and sign, then digits; `None` where it throws (no
/// digits, or outside `int`).
fn stoi(value: &str) -> Option<i32> {
    let value = value.trim_start_matches([' ', '\t', '\n', '\x0B', '\x0C', '\r']);
    let (negative, rest) = match value.as_bytes().first() {
        Some(b'-') => (true, &value[1..]),
        Some(b'+') => (false, &value[1..]),
        _ => (false, value),
    };
    let digits: &str = &rest[..rest.bytes().take_while(u8::is_ascii_digit).count()];
    if digits.is_empty() {
        return None;
    }
    let magnitude: i64 = digits.parse().ok()?;
    i32::try_from(if negative { -magnitude } else { magnitude }).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `effect` takes the first row for a key, so a second row for it is never read: the
    /// track merges left a stale `Searching` row ahead of the applied one.
    #[test]
    fn every_effect_row_has_its_own_key() {
        let mut seen = std::collections::HashSet::new();
        for (entry, attr, _) in FIELD_EFFECTS {
            assert!(
                seen.insert((*entry, *attr)),
                "two rows for {entry} {attr:?}"
            );
        }
        let mut seen = std::collections::HashSet::new();
        for (entry, _) in EFFECTS {
            assert!(seen.insert(*entry), "two rows for {entry}");
        }
    }

    /// `<ColumnEditor>` is read as `feedColumnEditorParameters` reads it and written as
    /// `writeColumnEditorSettings` writes it (`Parameters.cpp:3855-3925`, `:5554-5644`); a file
    /// without one gets none until the dialog sets it, then it is added at the end.
    #[test]
    fn column_editor_reads_and_writes_its_fields() {
        use crate::column_editor::{Base, Leading, Params};
        let file = br#"<NotepadPlus><ColumnEditor choice="text" x="1"><text content="ab"/><number initial="3" increase="-4" repeat="2" formatChoice="hexuc" leadingChoice="zeros"/></ColumnEditor></NotepadPlus>"#;
        let config = Config::parse(file).expect("parse");
        let params = config.column_editor.clone().expect("read");
        assert_eq!(
            params,
            Params {
                text_mode: true,
                text: "ab".into(),
                initial: Some(3),
                increase: None,
                repeat: Some(2),
                base: Base::HexUppercase,
                leading: Leading::Zeros,
            }
        );
        let written = String::from_utf8(config.to_bytes()).expect("utf-8");
        assert!(
            written.contains(r#"<ColumnEditor choice="text" x="1">"#),
            "{written}"
        );
        assert!(written.contains(r#"<text content="ab" />"#), "{written}");
        assert!(
            written.contains(r#"<number initial="3" increase="-1" repeat="2" formatChoice="hexuc" leadingChoice="zeros" />"#),
            "{written}"
        );
        assert_eq!(
            Config::parse(written.as_bytes())
                .expect("again")
                .column_editor,
            Some(params)
        );

        // No <text>: nothing after it is read (`:3868-3869`).
        let bare = Config::parse(br#"<NotepadPlus><ColumnEditor choice="number"><number initial="5"/></ColumnEditor></NotepadPlus>"#)
            .expect("parse");
        assert_eq!(bare.column_editor, Some(Params::default()));

        let mut fresh = Config::default();
        assert!(
            !String::from_utf8(fresh.to_bytes())
                .expect("utf-8")
                .contains("ColumnEditor")
        );
        fresh.column_editor = Some(Params::default());
        let written = String::from_utf8(fresh.to_bytes()).expect("utf-8");
        let at = written.find("<ColumnEditor").expect("added");
        assert!(
            at > written.find("</GUIConfigs>").expect("gui"),
            "added last"
        );
    }

    /// `<FileBrowser>` is read as `feedFileBrowserParameters` reads it (`Parameters.cpp:
    /// 3785-3830`: a non-empty `latestSelectedItem`, roots with a `foldername`, expanded paths
    /// under their root, once each, ignoring case) and written as `writeFileBrowserSettings`
    /// writes it (`:5677-5720`: `latestSelectedItem` only with roots, each root's expanded paths
    /// sorted), where it was, its unknown attributes and children kept.
    #[test]
    fn file_browser_reads_and_writes_its_roots() {
        use super::super::session::{BrowserRoot, FileBrowser};
        let file = br#"<NotepadPlus><History nbMaxFile="10" /><FileBrowser latestSelectedItem="/w/a/x.txt" k="v"><root foldername="/w/a"><expanded path="/w/a/z" /><expanded path="/W/A/b" /><expanded path="/w/a/Z" /><expanded path="/elsewhere" /><expanded path="" /></root><root foldername="" /><root foldername="/w/c" /><other /></FileBrowser><GUIConfigs /></NotepadPlus>"#;
        let config = Config::parse(file).expect("parse");
        let root = |folder: &str, expanded: &[&str]| BrowserRoot {
            folder: folder.into(),
            expanded: expanded.iter().map(|p| p.to_string()).collect(),
            ..BrowserRoot::default()
        };
        let read = FileBrowser {
            selected_item: "/w/a/x.txt".into(),
            roots: vec![root("/w/a", &["/w/a/z", "/W/A/b"]), root("/w/c", &[])],
        };
        assert_eq!(config.file_browser, Some(read.clone()));
        let written = String::from_utf8(config.to_bytes()).expect("utf-8");
        let at = |needle: &str| {
            written
                .find(needle)
                .unwrap_or_else(|| panic!("{needle} in {written}"))
        };
        assert!(at("<History") < at("<FileBrowser") && at("<FileBrowser") < at("<GUIConfigs"));
        assert!(
            written.contains(r#"<FileBrowser latestSelectedItem="/w/a/x.txt" k="v">"#),
            "{written}"
        );
        assert!(
            written.contains(
                "<root foldername=\"/w/a\">\r\n            <expanded path=\"/W/A/b\" />\r\n            <expanded path=\"/w/a/z\" />"
            ),
            "sorted: {written}"
        );
        assert!(written.contains("<other />"), "{written}");
        assert_eq!(
            Config::parse(written.as_bytes())
                .expect("again")
                .file_browser,
            Some(FileBrowser {
                roots: vec![root("/w/a", &["/W/A/b", "/w/a/z"]), root("/w/c", &[])],
                ..read
            })
        );

        // No roots: an empty element, no `latestSelectedItem` (`:5697`).
        let mut fresh = Config::default();
        assert!(
            !String::from_utf8(fresh.to_bytes())
                .expect("utf-8")
                .contains("FileBrowser")
        );
        fresh.file_browser = Some(FileBrowser {
            selected_item: "/gone".into(),
            roots: Vec::new(),
        });
        let written = String::from_utf8(fresh.to_bytes()).expect("utf-8");
        assert!(written.contains("<FileBrowser />"), "{written}");
        assert!(
            written.find("<FileBrowser").expect("added")
                < written.find("<GUIConfigs").expect("gui"),
            "added after ProjectPanels: {written}"
        );
    }

    /// `DockingManager`'s internal panels: an `isVisible="yes"` `PluginDlg` of
    /// [`INTERNAL_PANEL`] with the command's id is shown (`feedDockingManager`,
    /// `Parameters.cpp:7454-7468`; any other value, plugin or id is not); a panel set this run is
    /// written in place, one the element lacks is added before `ActiveTabs`, and with no
    /// element one is added with Notepad++'s default sizes; unset, the element is kept as written.
    #[test]
    fn docking_manager_keeps_and_sets_internal_panels() {
        const FAW: i32 = 44085;
        let file = br#"<NotepadPlus><GUIConfigs><GUIConfig name="DockingManager" leftWidth="328" rightWidth="200" topHeight="200" bottomHeight="436" k="v"><FloatingWindow cont="4" x="1" y="2" width="3" height="4" /><PluginDlg pluginName="Notepad++::InternalFunction" id="44085" curr="1" prev="-1" isVisible="yes" /><PluginDlg pluginName="Other.dll" id="44085" curr="0" prev="-1" isVisible="no" /><ActiveTabs cont="0" activeTab="-1" /></GUIConfig></GUIConfigs></NotepadPlus>"#;
        let config = Config::parse(file).expect("parse");
        assert!(config.internal_panel_shown(FAW));
        assert!(!config.internal_panel_shown(44070));
        let kept = String::from_utf8(config.to_bytes()).expect("utf-8");
        assert!(
            kept.contains(r#"<PluginDlg pluginName="Notepad++::InternalFunction" id="44085" curr="1" prev="-1" isVisible="yes" />"#),
            "{kept}"
        );

        let mut closed = config.clone();
        closed.set_internal_panel_shown(FAW, false);
        let written = String::from_utf8(closed.to_bytes()).expect("utf-8");
        assert_eq!(
            written,
            kept.replace(
                r#"id="44085" curr="1" prev="-1" isVisible="yes""#,
                r#"id="44085" curr="1" prev="-1" isVisible="no""#
            ),
            "only that attribute changes"
        );
        assert!(
            !Config::parse(written.as_bytes())
                .expect("again")
                .internal_panel_shown(FAW)
        );

        // A panel the element does not list goes before ActiveTabs.
        let mut map = config.clone();
        map.set_internal_panel_shown(44070, true);
        let written = String::from_utf8(map.to_bytes()).expect("utf-8");
        let at = |needle: &str| {
            written
                .find(needle)
                .unwrap_or_else(|| panic!("{needle} in {written}"))
        };
        assert!(at(r#"id="44070" curr="0" prev="-1" isVisible="yes""#) < at("<ActiveTabs"));
        let again = Config::parse(written.as_bytes()).expect("again");
        assert!(again.internal_panel_shown(44070) && again.internal_panel_shown(FAW));

        // No element: one with the default sizes.
        let mut fresh = Config::default();
        assert!(!fresh.internal_panel_shown(FAW));
        assert!(
            !String::from_utf8(fresh.to_bytes())
                .expect("utf-8")
                .contains("DockingManager")
        );
        fresh.set_internal_panel_shown(FAW, true);
        let written = String::from_utf8(fresh.to_bytes()).expect("utf-8");
        assert!(
            written.contains(r#"<GUIConfig name="DockingManager" leftWidth="200" rightWidth="200" topHeight="200" bottomHeight="200">"#),
            "{written}"
        );
        assert!(
            Config::parse(written.as_bytes())
                .expect("again")
                .internal_panel_shown(FAW)
        );

        // Only "yes" is shown, only the internal panel's entry counts.
        for dlg in [
            r#"<PluginDlg pluginName="Notepad++::InternalFunction" id="44085" isVisible="true" />"#,
            r#"<PluginDlg pluginName="Notepad++::InternalFunction" id="44086" isVisible="yes" />"#,
            r#"<PluginDlg pluginName="Other.dll" id="44085" isVisible="yes" />"#,
            r#"<PluginDlg id="44085" isVisible="yes" />"#,
        ] {
            let file = format!(
                r#"<NotepadPlus><GUIConfigs><GUIConfig name="DockingManager">{dlg}</GUIConfig></GUIConfigs></NotepadPlus>"#
            );
            assert!(
                !Config::parse(file.as_bytes())
                    .expect("parse")
                    .internal_panel_shown(FAW),
                "{dlg}"
            );
        }
    }

    #[test]
    fn every_field_belongs_to_an_entry_in_writer_order() {
        let mut last = 0;
        for field in FIELDS {
            let position = ENTRIES
                .iter()
                .position(|e| e.name == field.entry)
                .unwrap_or_else(|| panic!("{} has no entry", field.entry));
            assert!(position >= last, "{} out of order", field.entry);
            last = position;
        }
        let mut seen = std::collections::HashSet::new();
        for field in FIELDS {
            assert!(seen.insert((field.entry, field.attr)), "{field:?} twice");
        }
    }

    #[test]
    fn stoi_follows_the_c_library() {
        assert_eq!(stoi(" 42px"), Some(42));
        assert_eq!(stoi("-7"), Some(-7));
        assert_eq!(stoi("+3"), Some(3));
        assert_eq!(stoi("x1"), None);
        assert_eq!(stoi(""), None);
        assert_eq!(stoi("99999999999"), None);
    }
}
