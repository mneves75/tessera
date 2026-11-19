//! The Preferences dialog's pages and controls as data (`IDM_SETTING_PREFERENCE`; chapter
//! `docs/spec/08-preferences.md`, PREF-*). The page list is `PreferenceDlg::run_dlgProc`'s
//! (`WinControls/Preference/preferenceDlg.cpp:313-336`); each control's label and resource ID are
//! `preference.rc`'s and `preference_rc.h`'s, so nativeLang can name it (`<Item id=…>`).

use crate::formats::config::{self, FIELDS};

/// What a control does to its field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A check box: `on` when checked, `off` when not.
    Check { on: &'static str, off: &'static str },
    /// One radio button, or one item of a drop-down list: the field takes `value`.
    Radio { value: &'static str },
    /// A number, stepped within `min..=max`.
    Number { min: i64, max: i64 },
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
    /// The `config.xml` entries this page sets in Notepad++; the fields no control of Tessera
    /// performs are shown disabled.
    pub entries: &'static [&'static str],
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

const fn page(
    title: &'static str,
    key: &'static str,
    controls: &'static [Control],
    entries: &'static [&'static str],
) -> Page {
    Page {
        title,
        key,
        controls,
        entries,
    }
}

const NDDS: &str = "NewDocDefaultSettings";
const AC: &str = "auto-completion";
const SPV: &str = "ScintillaPrimaryView";

/// The pages, in Notepad++'s order.
pub const PAGES: &[Page] = &[
    page("General", "Global", &[], &["StatusBar", "MenuBar"]),
    page("Toolbar", "Toolbar", &[], &["ToolBar"]),
    page("Tab Bar", "Tabbar", &[], &["TabBar"]),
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
        &["Caret", SPV],
    ),
    page("Editing 2", "Scintillas2", &[], &[]),
    page("Dark Mode", "DarkMode", &[], &["DarkMode"]),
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
        &[],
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
        &[NDDS],
    ),
    page("Default Directory", "DefaultDir", &[], &["openSaveDir"]),
    page(
        "Recent Files History",
        "RecentFilesHistory",
        &[],
        &["History", "CheckHistoryFiles"],
    ),
    page("File Association", "FileAssoc", &[], &[]),
    page("Language", "Language", &[], &["langsExcluded"]),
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
        &["TabSetting", "MaintainIndent"],
    ),
    page(
        "Highlighting",
        "Highlighting",
        &[],
        &["SmartHighLight", "MarkAll", "TagsMatchHighLight"],
    ),
    page("Print", "Print", &[], &["Print"]),
    page("Searching", "Searching", &[], &["Searching"]),
    page(
        "Backup",
        "Backup",
        &[],
        &[
            "Backup",
            "RememberLastSession",
            "KeepSessionAbsentFileEntries",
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
        ],
        &[AC, "auto-insert"],
    ),
    page(
        "Multi-Instance & Date",
        "MultiInstance",
        &[],
        &["multiInst", "insertDateTime"],
    ),
    page(
        "Delimiter",
        "Delimiter",
        &[],
        &["delimiterSelection", "wordCharList"],
    ),
    page("Performance", "Performance", &[], &["largeFileRestriction"]),
    page(
        "Cloud & Link",
        "Cloud",
        &[],
        &["URL", "uriCustomizedSchemes"],
    ),
    page("Search Engine", "SearchEngine", &[], &["searchEngine"]),
    page(
        "MISC.",
        "MISC",
        &[],
        &[
            "MISC",
            "TaskList",
            "MRU",
            "Auto-detection",
            "DetectEncoding",
            "SaveAllConfirm",
            "titleBar",
            "noUpdate",
        ],
    ),
];

/// A field the page shows but Tessera does not perform: shown disabled, its tooltip the reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Disabled {
    pub label: String,
    pub tooltip: &'static str,
}

/// The fields of `page`'s entries that no control of any page performs, in [`FIELDS`] order.
pub fn disabled(page: &Page) -> Vec<Disabled> {
    FIELDS
        .iter()
        .filter(|field| page.entries.contains(&field.entry))
        .filter(|field| {
            !PAGES
                .iter()
                .flat_map(|page| page.controls)
                .any(|control| control.entry == field.entry && control.attr == field.attr)
        })
        .map(|field| Disabled {
            label: match field.attr {
                Some(attr) => format!("{} {attr}", field.entry),
                None => field.entry.to_owned(),
            },
            tooltip: config::effect(field.entry, field.attr),
        })
        .collect()
}

/// Whether `control` shows as set (checked, or the radio picked) for the field's `value`.
pub fn is_set(control: &Control, value: &str) -> bool {
    match control.kind {
        // Any value but `off` is checked: a blink rate of 250 is on, as `autoCAction` 2 is.
        Kind::Check { off, .. } => value != off,
        Kind::Radio { value: v } => value == v,
        Kind::Number { .. } => false,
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formats::config::{Config, field_index};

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

    /// Every control names a field, every value it gives is one the reader takes, and every
    /// entry belongs to one page at most.
    #[test]
    fn controls_set_real_fields() {
        let mut seen = Vec::new();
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
            for entry in page.entries {
                assert!(!seen.contains(entry), "{entry} on two pages");
                seen.push(entry);
            }
        }
    }

    /// PREF-CTRL-2: a field no control performs is listed disabled, with its effect as the reason;
    /// a performed one is not.
    #[test]
    fn unperformed_fields_are_disabled_with_their_reason() {
        let indentation = PAGES
            .iter()
            .find(|p| p.title == "Indentation")
            .expect("page");
        let rows = disabled(indentation);
        let backspace = rows
            .iter()
            .find(|row| row.label == "TabSetting backspaceUnindent")
            .expect("backspaceUnindent disabled");
        assert!(
            backspace.tooltip.contains("no effect"),
            "{}",
            backspace.tooltip
        );
        assert!(!rows.iter().any(|row| row.label == "TabSetting size"));
        let misc = PAGES.iter().find(|p| p.title == "MISC.").expect("page");
        let update = disabled(misc)
            .into_iter()
            .find(|row| row.label == "noUpdate")
            .expect("noUpdate disabled");
        assert!(update.tooltip.contains("no network"), "{}", update.tooltip);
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
}
