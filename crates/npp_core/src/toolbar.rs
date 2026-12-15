//! Notepad++'s toolbar as data (VIEW-TOOLBAR-1): its buttons in `toolBarIcons` order
//! (`Notepad_plus.cpp:110-184`), whether it is shown (`ToolBar visible`, `Parameters.cpp:6063`,
//! `Notepad_plus.cpp:785`, `:799`) and its icon set, which Notepad++ takes from `DarkMode`'s
//! `lightToolBarIconSet` or `darkToolBarIconSet` for the mode it runs in
//! (`NppDarkMode::getToolbarIconInfo`, `NppDarkMode.cpp:582-596`; `Notepad_plus.cpp:783-784`),
//! not from `ToolBar`'s text, which it overwrites with that set.

use crate::formats::config::Config;
use crate::formats::xml::Tree;

/// The file in the settings folder that hides buttons and swaps their icons
/// (`Parameters.cpp:1661-1673`), read once at start-up.
pub const BUTTONS_CONF: &str = "toolbarButtonsConf.xml";

/// The buttons, each the `IDM_*` command its menu item sends, `None` a separator
/// (`IDI_SEPARATOR_ICON`), in Notepad++'s order (`Notepad_plus.cpp:110-184`).
pub const BUTTONS: &[Option<&str>] = &[
    Some("IDM_FILE_NEW"),
    Some("IDM_FILE_OPEN"),
    Some("IDM_FILE_SAVE"),
    Some("IDM_FILE_SAVEALL"),
    Some("IDM_FILE_CLOSE"),
    Some("IDM_FILE_CLOSEALL"),
    Some("IDM_FILE_PRINT"),
    None,
    Some("IDM_EDIT_CUT"),
    Some("IDM_EDIT_COPY"),
    Some("IDM_EDIT_PASTE"),
    None,
    Some("IDM_EDIT_UNDO"),
    Some("IDM_EDIT_REDO"),
    None,
    Some("IDM_SEARCH_FIND"),
    Some("IDM_SEARCH_REPLACE"),
    None,
    Some("IDM_VIEW_ZOOMIN"),
    Some("IDM_VIEW_ZOOMOUT"),
    None,
    Some("IDM_VIEW_SYNSCROLLV"),
    Some("IDM_VIEW_SYNSCROLLH"),
    None,
    Some("IDM_VIEW_WRAP"),
    Some("IDM_VIEW_ALL_CHARACTERS"),
    Some("IDM_VIEW_INDENT_GUIDE"),
    None,
    Some("IDM_LANG_USER_DLG"),
    Some("IDM_VIEW_DOC_MAP"),
    Some("IDM_VIEW_DOCLIST"),
    Some("IDM_VIEW_FUNC_LIST"),
    Some("IDM_VIEW_FILEBROWSER"),
    None,
    Some("IDM_VIEW_MONITORING"),
    None,
    Some("IDM_MACRO_STARTRECORDINGMACRO"),
    Some("IDM_MACRO_STOPRECORDINGMACRO"),
    Some("IDM_MACRO_PLAYBACKRECORDEDMACRO"),
    Some("IDM_MACRO_RUNMULTIMACRODLG"),
    Some("IDM_MACRO_SAVECURRENTMACRO"),
];

/// `toolBarStatusType` (`ToolBar.h:35`), numbered as config.xml's `DarkMode` fields number it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IconSet {
    /// Fluent UI: small (`TB_SMALL`, 0).
    Small,
    /// Fluent UI: large (`TB_LARGE`, 1).
    Large,
    /// Filled Fluent UI: small (`TB_SMALL2`, 2).
    Small2,
    /// Filled Fluent UI: large (`TB_LARGE2`, 3).
    Large2,
    /// Standard icons: small (`TB_STANDARD`, 4).
    Standard,
}

impl IconSet {
    /// The set numbered `n`; out of range, Notepad++'s default for the mode
    /// (`getRangeDefaultAttribute`, `Parameters.cpp:7085`, `:7096`).
    fn numbered(n: Option<&str>, default: IconSet) -> Self {
        match n.and_then(|n| n.parse::<u8>().ok()) {
            Some(0) => Self::Small,
            Some(1) => Self::Large,
            Some(2) => Self::Small2,
            Some(3) => Self::Large2,
            Some(4) => Self::Standard,
            _ => default,
        }
    }

    /// The icons' side in points: 32 for the large sets, else 16 (`ToolBar.cpp:267`, `:572`).
    pub fn icon_size(self) -> u32 {
        match self {
            Self::Large | Self::Large2 => 32,
            Self::Small | Self::Small2 | Self::Standard => 16,
        }
    }
}

/// What the toolbar shows, from config.xml.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
    pub visible: bool,
    pub icon_set: IconSet,
}

impl Look {
    /// The toolbar of a Notepad++ running in dark mode when `dark`, else in light mode. Without
    /// the fields, the defaults: shown, small in dark mode and standard in light mode
    /// (`Parameters.h:687-688`).
    pub fn from_config(config: &Config, dark: bool) -> Self {
        let (attr, default) = if dark {
            ("darkToolBarIconSet", IconSet::Small)
        } else {
            ("lightToolBarIconSet", IconSet::Standard)
        };
        Self {
            visible: config.value("ToolBar", Some("visible")) != Some("no"),
            icon_set: IconSet::numbered(config.value("DarkMode", Some(attr)), default),
        }
    }
}

/// The standard buttons `toolbarButtonsConf.xml`'s `bytes` hide, one flag per [`BUTTONS`] entry,
/// separators included (`ToolBar::initHideButtonsConf`, `ToolBar.cpp:106-149`; applied as
/// `TBSTATE_HIDDEN`, `:317`). `None`, every button shows: no `<NotepadPlus><ToolbarButtons>
/// <Standard>`, or a file that does not parse, which Notepad++ drops whole (`Parameters.cpp:1667-1672`).
/// `hideAll="yes"` hides every entry; otherwise a `<Button>` with `hide="yes"` hides the entry at
/// its `index` when its `id` is that entry's command (`0` a separator). `command` gives a
/// button's command id.
pub fn hidden_buttons(bytes: &[u8], command: impl Fn(&str) -> u32) -> Option<Vec<bool>> {
    let tree = Tree::parse(bytes).ok()?;
    let root = tree.root_element("NotepadPlus")?;
    let buttons = tree.first_child_named(root, "ToolbarButtons")?;
    let standard = tree.first_child_named(buttons, "Standard")?;
    if tree.attribute(standard, "hideAll") == Some("yes") {
        return Some(vec![true; BUTTONS.len()]);
    }
    let mut hidden = vec![false; BUTTONS.len()];
    for button in tree.children_named(standard, "Button") {
        let id = tree.int_attribute(button, "id", -1);
        let index = tree.int_attribute(button, "index", -1);
        if id < 0 || index < 0 || tree.attribute(button, "hide") != Some("yes") {
            continue;
        }
        let Some(entry) = usize::try_from(index).ok().and_then(|i| BUTTONS.get(i)) else {
            continue;
        };
        if u32::try_from(id).ok() == Some(entry.map_or(0, &command)) {
            hidden[index as usize] = true;
        }
    }
    Some(hidden)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// VIEW-TOOLBAR-1: the buttons are `toolBarIcons`' (`Notepad_plus.cpp:110-184`), read from
    /// the clone `TESSERA_NPP_ORACLE` names: each row's command, `0` a separator.
    #[test]
    fn the_buttons_are_notepad_plus_plus_s_in_its_order() {
        let Some(clone) = std::env::var_os("TESSERA_NPP_ORACLE") else {
            eprintln!("skipped: set TESSERA_NPP_ORACLE to the Notepad++ v8.9.9 clone");
            return;
        };
        let source = std::fs::read_to_string(
            std::path::Path::new(&clone).join("PowerEditor/src/Notepad_plus.cpp"),
        )
        .expect("Notepad_plus.cpp");
        let start = source.find("toolBarIcons[]{").expect("the table");
        let end = start + source[start..].find("};").expect("its end");
        let rows: Vec<Option<&str>> = source[start..end]
            .lines()
            .filter_map(|line| line.trim().strip_prefix('{'))
            .map(|row| row.split(',').next().expect("a command").trim())
            .map(|command| (command != "0").then_some(command))
            .collect();
        assert_eq!(rows, BUTTONS);
    }

    /// Shown with no field; `visible="no"` hides it.
    #[test]
    fn visible_shows_or_hides_it() {
        let mut config = Config::default();
        assert!(Look::from_config(&config, false).visible);
        assert!(config.set("ToolBar", Some("visible"), "no"));
        assert!(!Look::from_config(&config, false).visible);
    }

    /// The set is the mode's `DarkMode` field, never `ToolBar`'s text; the large sets draw
    /// 32-point icons, the others 16.
    #[test]
    fn the_icon_set_is_the_mode_s_dark_mode_field() {
        let mut config = Config::default();
        assert_eq!(
            Look::from_config(&config, false).icon_set,
            IconSet::Standard
        );
        assert_eq!(Look::from_config(&config, true).icon_set, IconSet::Small);
        assert!(config.set("ToolBar", None, "large"));
        assert_eq!(
            Look::from_config(&config, false).icon_set,
            IconSet::Standard
        );
        assert!(config.set("DarkMode", Some("lightToolBarIconSet"), "1"));
        assert!(config.set("DarkMode", Some("darkToolBarIconSet"), "3"));
        let light = Look::from_config(&config, false).icon_set;
        let dark = Look::from_config(&config, true).icon_set;
        assert_eq!((light, dark), (IconSet::Large, IconSet::Large2));
        assert_eq!((light.icon_size(), IconSet::Small2.icon_size()), (32, 16));
    }

    /// CFG-TOOLBAR-1: `ToolBar::initHideButtonsConf` (`ToolBar.cpp:106-149`).
    #[test]
    fn toolbar_buttons_conf_hides_buttons() {
        let command = |name: &str| match name {
            "IDM_FILE_NEW" => 41001,
            "IDM_FILE_SAVE" => 41006,
            "IDM_EDIT_CUT" => 42001,
            _ => 1,
        };
        let conf = |standard: &str| {
            format!("<NotepadPlus><ToolbarButtons>{standard}</ToolbarButtons></NotepadPlus>")
        };
        let hidden = hidden_buttons(
            conf(
                r#"<Standard hideAll="no">
                <Button hide="yes" index="0" id="41001"/>
                <Button hide="yes" index="7" id="0"/>
                <Button hide="yes" index="3" id="41006"/>
                <Button hide="no" index="8" id="42001"/>
                <Button hide="yes" index="99" id="42001"/>
                <Button hide="YES" index="2" id="41006"/>
                </Standard>"#,
            )
            .as_bytes(),
            command,
        )
        .expect("a Standard section");
        assert_eq!(hidden.len(), BUTTONS.len());
        let shown_hidden: Vec<usize> = (0..hidden.len()).filter(|&i| hidden[i]).collect();
        assert_eq!(shown_hidden, [0, 7], "a wrong id or index hides nothing");
        let all = hidden_buttons(
            conf(r#"<Standard hideAll="yes"><Button hide="no" index="0" id="41001"/></Standard>"#)
                .as_bytes(),
            command,
        )
        .expect("hideAll");
        assert!(all.iter().all(|&h| h));
        assert_eq!(hidden_buttons(conf("").as_bytes(), command), None);
        assert_eq!(
            hidden_buttons(b"<NotepadPlus><ToolbarButtons>", command),
            None
        );
        assert_eq!(hidden_buttons(b"", command), None);
    }
}
