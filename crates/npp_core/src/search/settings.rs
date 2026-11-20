//! The Find dialog's persisted state in `config.xml` (SRCH-CFG-1, SRCH-HIST-1): `<FindHistory>`
//! (`feedFindHistoryParameters`, `Parameters.cpp:3927-4040`; `writeFindHistory`, `:8306-8382`),
//! `<GUIConfig name="Searching">` (`:6975-6998`), `FinderConfig` (`:6506-6524`) and
//! `FindWindowPosition` (`:6473-6504`). The values are [`Config`]'s, so the reader's clamps and
//! the writer's layout are its; this module turns them into the dialog's terms and back.

use super::Mode;
use super::dialog::History;
use super::status::add_to_history;
use crate::formats::config::Config;

/// `FINDREPLACE_MAXLENGTH2SAVE` (`FindReplaceDlg.h:50`): an entry of this many UTF-16 units or
/// more is not saved.
pub const MAX_LENGTH_TO_SAVE: usize = 2048;

/// `FindHistory`'s `_transparencyMode` (`Parameters.h:1160`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Transparency {
    None,
    #[default]
    OnLosingFocus,
    Always,
}

/// The `FindHistory` attributes that are not the dialog's [`History`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FindHistory {
    pub history: History,
    /// `nbMaxFindHistoryPath`, `…Filter`, `…Find`, `…Replace`.
    pub caps: Caps,
    pub fif_recursive: bool,
    pub fif_hidden: bool,
    pub fif_projects: [bool; 3],
    pub fif_filter_follows_doc: bool,
    pub transparency_mode: Transparency,
    /// 1-200 as read; the slider shows 20-200 (`TBM_SETRANGE`, `FindReplaceDlg.cpp:461`).
    pub transparency: u8,
    pub two_buttons: bool,
    pub regex_backward: bool,
    pub incremental: Incremental,
}

/// The four lists' bounds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Caps {
    pub paths: usize,
    pub filters: usize,
    pub finds: usize,
    pub replaces: usize,
}

/// The incremental bar's three boxes (`FindReplaceDlg.cpp:6507-6509`, `:6566-6579`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Incremental {
    pub match_case: bool,
    pub highlight_all: bool,
    pub count: bool,
}

fn yes(config: &Config, entry: &str, attr: &str) -> bool {
    config.value(entry, Some(attr)) == Some("yes")
}

fn number(config: &Config, entry: &str, attr: &str) -> i64 {
    config
        .value(entry, Some(attr))
        .and_then(|v| v.parse().ok())
        .unwrap_or(0)
}

fn set_bool(config: &mut Config, entry: &str, attr: &str, on: bool) {
    config.set(entry, Some(attr), if on { "yes" } else { "no" });
}

const FH: &str = "FindHistory";

impl FindHistory {
    pub fn read(config: &Config) -> FindHistory {
        let cap = |attr| usize::try_from(number(config, FH, attr)).unwrap_or(0);
        FindHistory {
            history: History {
                match_word: yes(config, FH, "matchWord"),
                match_case: yes(config, FH, "matchCase"),
                wrap: yes(config, FH, "wrap"),
                direction_down: yes(config, FH, "directionDown"),
                dot_matches_newline: yes(config, FH, "dotMatchesNewline"),
                mode: match number(config, FH, "searchMode") {
                    1 => Mode::Extended,
                    2 => Mode::Regex,
                    _ => Mode::Normal,
                },
                bookmark_line: yes(config, FH, "bookmarkLine"),
                purge: yes(config, FH, "purge"),
            },
            caps: Caps {
                paths: cap("nbMaxFindHistoryPath"),
                filters: cap("nbMaxFindHistoryFilter"),
                finds: cap("nbMaxFindHistoryFind"),
                replaces: cap("nbMaxFindHistoryReplace"),
            },
            fif_recursive: yes(config, FH, "fifRecuisive"),
            fif_hidden: yes(config, FH, "fifInHiddenFolder"),
            fif_projects: [
                yes(config, FH, "fifProjectPanel1"),
                yes(config, FH, "fifProjectPanel2"),
                yes(config, FH, "fifProjectPanel3"),
            ],
            fif_filter_follows_doc: yes(config, FH, "fifFilterFollowsDoc"),
            transparency_mode: match number(config, FH, "transparencyMode") {
                0 => Transparency::None,
                2 => Transparency::Always,
                _ => Transparency::OnLosingFocus,
            },
            transparency: u8::try_from(number(config, FH, "transparency")).unwrap_or(150),
            two_buttons: yes(config, FH, "isSearch2ButtonsMode"),
            regex_backward: yes(config, FH, "regexBackward4PowerUser"),
            incremental: Incremental {
                match_case: yes(config, FH, "incrementalMatchCase"),
                highlight_all: yes(config, FH, "incrementalHighlightAll"),
                count: yes(config, FH, "incrementalCount"),
            },
        }
    }

    /// Writes the attributes back as `writeFindHistory` does (`:8316-8346`); the caps and
    /// `regexBackward4PowerUser`, which nothing in the dialog changes, are written as read.
    pub fn write(&self, config: &mut Config) {
        let h = &self.history;
        for (attr, on) in [
            ("matchWord", h.match_word),
            ("matchCase", h.match_case),
            ("wrap", h.wrap),
            ("directionDown", h.direction_down),
            ("fifRecuisive", self.fif_recursive),
            ("fifInHiddenFolder", self.fif_hidden),
            ("fifProjectPanel1", self.fif_projects[0]),
            ("fifProjectPanel2", self.fif_projects[1]),
            ("fifProjectPanel3", self.fif_projects[2]),
            ("fifFilterFollowsDoc", self.fif_filter_follows_doc),
            ("dotMatchesNewline", h.dot_matches_newline),
            ("isSearch2ButtonsMode", self.two_buttons),
            ("bookmarkLine", h.bookmark_line),
            ("purge", h.purge),
        ] {
            set_bool(config, FH, attr, on);
        }
        self.write_incremental(config);
        let mode = match h.mode {
            Mode::Normal => "0",
            Mode::Extended => "1",
            Mode::Regex => "2",
        };
        config.set(FH, Some("searchMode"), mode);
        let transparency_mode = match self.transparency_mode {
            Transparency::None => "0",
            Transparency::OnLosingFocus => "1",
            Transparency::Always => "2",
        };
        config.set(FH, Some("transparencyMode"), transparency_mode);
        config.set(FH, Some("transparency"), &self.transparency.to_string());
    }

    /// The incremental bar's boxes alone, as each click writes them (`:6566-6579`).
    pub fn write_incremental(&self, config: &mut Config) {
        let i = self.incremental;
        set_bool(config, FH, "incrementalMatchCase", i.match_case);
        set_bool(config, FH, "incrementalHighlightAll", i.highlight_all);
        set_bool(config, FH, "incrementalCount", i.count);
    }

    /// The window's opacity: `SetLayeredWindowAttributes` with the slider's position as the
    /// alpha byte (`Parameters.cpp:1995-2003`), the slider holding 20-200 (`:461-462`). `active`
    /// is whether the window has the focus (`WA_INACTIVE`, `FindReplaceDlg.cpp:1884-1895`).
    pub fn alpha(&self, active: bool) -> f64 {
        let percent = f64::from(self.transparency.clamp(20, 200));
        match self.transparency_mode {
            Transparency::None => 1.0,
            Transparency::OnLosingFocus if active => 1.0,
            Transparency::OnLosingFocus | Transparency::Always => percent / 255.0,
        }
    }
}

/// A combo box filled from a saved list (`fillComboHistory`, `FindReplaceDlg.cpp:490-508`):
/// each entry added from the last to the first as `addText2Combo` adds text (an empty one is
/// skipped, one equal ignoring case replaces the other), and the field's text: the first entry,
/// or empty when the list's first entry is.
pub fn fill(list: &[String]) -> (Vec<String>, String) {
    let mut combo = Vec::new();
    for entry in list.iter().rev() {
        add_to_history(&mut combo, entry);
    }
    let field = match list.first() {
        Some(first) if first.is_empty() => String::new(),
        _ => combo.first().cloned().unwrap_or_default(),
    };
    (combo, field)
}

/// A combo box's list as `saveComboHistory` saves it (`:521-553`): with `save_empty` and an empty
/// field, an empty first entry; then the first `max` entries, skipping those of
/// [`MAX_LENGTH_TO_SAVE`] UTF-16 units or more.
pub fn save(combo: &[String], field: &str, max: usize, save_empty: bool) -> Vec<String> {
    let mut saved = Vec::new();
    if save_empty && field.is_empty() {
        saved.push(String::new());
    }
    saved.extend(
        combo
            .iter()
            .take(max)
            .filter(|entry| entry.encode_utf16().count() < MAX_LENGTH_TO_SAVE)
            .cloned(),
    );
    saved
}

/// Find in Files' Filters for the current document's language (`fifFilterFollowsDoc`,
/// `Notepad_plus.cpp:7222-7255`): `*.` and a space after each of the language's extensions as
/// `cutString` splits them on white space (`Parameters.cpp:806-829`), or `*.*` when it has none.
pub fn filter_following(extensions: Option<&str>) -> String {
    let filter: String = extensions
        .unwrap_or_default()
        .split(|c: char| c.is_ascii_whitespace())
        .filter(|ext| !ext.is_empty())
        .map(|ext| format!("*.{ext} "))
        .collect();
    if filter.is_empty() {
        "*.*".to_owned()
    } else {
        filter
    }
}

/// The working folder Find in Files' Directory takes with `fillDirFieldFromActiveDoc`
/// (`Notepad_plus.cpp:7217-7220`, `getWorkingDir`): `setWorkingDir` (`:7345-7358`) follows
/// the active document's existing folder when `openSaveDir` is 0, never moves from the last
/// used folder when it is 1, and is the user's folder when it is 2.
pub fn working_folder(config: &Config, document_folder: Option<&str>) -> Option<String> {
    let value = |attr| config.value("openSaveDir", Some(attr)).unwrap_or_default();
    let folder = match value("value") {
        "1" => value("lastUsedDirPath"),
        "2" => value("defaultDirPath"),
        _ => document_folder?,
    };
    (!folder.is_empty()).then(|| folder.to_owned())
}

/// `<GUIConfig name="Searching">` (`Parameters.cpp:6975-6998`, defaults `Parameters.h:787-796`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Searching {
    pub monospaced_font: bool,
    pub fill_with_selected: bool,
    pub fill_select_caret: bool,
    pub always_visible: bool,
    pub confirm_replace_in_open_docs: bool,
    pub replace_stops: bool,
    pub in_selection_threshold: usize,
    pub fill_threshold: usize,
    pub fill_dir_from_active_doc: bool,
}

const SE: &str = "Searching";

impl Searching {
    pub fn read(config: &Config) -> Searching {
        let size = |attr| usize::try_from(number(config, SE, attr)).unwrap_or(0);
        Searching {
            monospaced_font: yes(config, SE, "monospacedFontFindDlg"),
            fill_with_selected: yes(config, SE, "fillFindFieldWithSelected"),
            fill_select_caret: yes(config, SE, "fillFindFieldSelectCaret"),
            always_visible: yes(config, SE, "findDlgAlwaysVisible"),
            confirm_replace_in_open_docs: yes(config, SE, "confirmReplaceInAllOpenDocs"),
            replace_stops: yes(config, SE, "replaceStopsWithoutFindingNext"),
            in_selection_threshold: size("inSelectionAutocheckThreshold"),
            fill_threshold: size("fillFindWhatThreshold"),
            fill_dir_from_active_doc: yes(config, SE, "fillDirFieldFromActiveDoc"),
        }
    }
}

/// `FinderConfig` (`Parameters.cpp:6505-6512`, defaults `Parameters.h:742-745`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Finder {
    pub wrapped_lines: bool,
    pub purge_before_every_search: bool,
    pub one_entry_per_line: bool,
    pub ignore_unsaved_in_open_files: bool,
}

const FC: &str = "FinderConfig";

impl Finder {
    pub fn read(config: &Config) -> Finder {
        Finder {
            wrapped_lines: yes(config, FC, "wrappedLines"),
            purge_before_every_search: yes(config, FC, "purgeBeforeEverySearch"),
            one_entry_per_line: yes(config, FC, "showOnlyOneEntryPerFoundLine"),
            ignore_unsaved_in_open_files: yes(config, FC, "FiF_ignoreunsavedChangesInOpenedFiles"),
        }
    }

    /// As the results panel's Word wrap long lines and Purge for every search toggles write
    /// them (`wrapLongLinesToggle`, `purgeToggle`, `FindReplaceDlg.cpp:6005-6027`), and the
    /// Preferences box the one-entry rule.
    pub fn write(&self, config: &mut Config) {
        set_bool(config, FC, "wrappedLines", self.wrapped_lines);
        set_bool(
            config,
            FC,
            "purgeBeforeEverySearch",
            self.purge_before_every_search,
        );
        set_bool(
            config,
            FC,
            "showOnlyOneEntryPerFoundLine",
            self.one_entry_per_line,
        );
    }
}

/// `FindWindowPosition` (`Parameters.cpp:6473-6504`): the window's frame and less mode.
/// Tessera keeps macOS points, the frame's left, top, right and bottom in the screen space
/// GPUI places windows in (an adaptation: Notepad++ writes Windows virtual-screen pixels).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WindowPosition {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub less_mode: bool,
}

const FW: &str = "FindWindowPosition";

impl WindowPosition {
    pub fn read(config: &Config) -> WindowPosition {
        let side = |attr| i32::try_from(number(config, FW, attr)).unwrap_or(0);
        WindowPosition {
            left: side("left"),
            top: side("top"),
            right: side("right"),
            bottom: side("bottom"),
            less_mode: yes(config, FW, "isLessModeOn"),
        }
    }

    /// The frame to restore, when there is one: a height other than 0 is "valid data from
    /// config" (`FindReplaceDlg.cpp:379`); otherwise the window opens centred (`goToCenter`).
    /// The width is the saved one; the height stays the dialog's own (`:382-383`).
    pub fn origin_and_width(&self) -> Option<(i32, i32, i32)> {
        (self.bottom - self.top != 0).then_some((self.left, self.top, self.right - self.left))
    }

    /// Where a saved frame `[left, top, right, bottom]` opens on screens whose usable areas are
    /// `screens` (`getViewablePositionRect`, `StaticDialog.cpp:173-225`): unchanged when a screen
    /// it overlaps shows its title bar (the top within the area, a title bar's height above the
    /// bottom, and two title bars' width inside either side); otherwise centred on that screen,
    /// or on the nearest one when it overlaps none. The macOS title bar is 28 points.
    pub fn viewable(frame: [i32; 4], screens: &[[i32; 4]]) -> [i32; 4] {
        const MARGIN: i32 = 28;
        let [left, top, right, bottom] = frame;
        let overlaps = |s: &[i32; 4]| left < s[2] && right > s[0] && top < s[3] && bottom > s[1];
        let distance = |s: &[i32; 4]| {
            let dx = (left.max(s[0]) - right.min(s[2])).max(0) as i64;
            let dy = (top.max(s[1]) - bottom.min(s[3])).max(0) as i64;
            dx * dx + dy * dy
        };
        let Some(screen) = screens
            .iter()
            .find(|s| overlaps(s))
            .or_else(|| screens.iter().min_by_key(|s| distance(s)))
        else {
            return frame;
        };
        let [s_left, s_top, s_right, s_bottom] = *screen;
        if overlaps(screen)
            && top >= s_top
            && top + MARGIN <= s_bottom
            && right - MARGIN * 2 > s_left
            && left + MARGIN * 2 < s_right
        {
            return frame;
        }
        let (width, height) = (right - left, bottom - top);
        let (screen_width, screen_height) = (s_right - s_left, s_bottom - s_top);
        let new_left = s_left
            + if width < screen_width {
                (screen_width - width) / 2
            } else {
                0
            };
        let new_top = s_top
            + if height < screen_height {
                (screen_height - height) / 2
            } else {
                0
            };
        [new_left, new_top, new_left + width, new_top + height]
    }

    /// `saveGUIParams` takes the window's frame (`Notepad_plus.cpp:1005-1013`) and the
    /// writer writes it with less mode (`Parameters.cpp:7786-7791`).
    pub fn write(&self, config: &mut Config) {
        for (attr, value) in [
            ("left", self.left),
            ("top", self.top),
            ("right", self.right),
            ("bottom", self.bottom),
        ] {
            config.set(FW, Some(attr), &value.to_string());
        }
        set_bool(config, FW, "isLessModeOn", self.less_mode);
    }
}

#[cfg(test)]
mod tests;
