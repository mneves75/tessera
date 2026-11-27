//! config.xml's `TabBar` settings as Notepad++'s tab bar applies them (`Parameters.cpp:6115-6167`,
//! `WinControls/TabBar/TabBar.cpp`), and `DarkMode darkTabUseTheme` (`Parameters.cpp:7090`).

use crate::formats::config::Config;

/// What the tab bar does, from config.xml.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Look {
    /// `TAB_DRAGNDROP`: a tab can be dragged to another place (`TabBar.cpp:883-888`).
    pub drag_and_drop: bool,
    /// `TAB_DRAWTOPBAR`: the active tab has its bar along the top (`TabBar.cpp:1545-1572`).
    pub draw_top_bar: bool,
    /// `TAB_DRAWINACTIVETAB`: inactive tabs take the inactive colour, else the active one's
    /// (`TabBar.cpp:1579-1590`).
    pub draw_inactive_tab: bool,
    /// `TAB_REDUCE`: the shorter tab height (`g_TabHeight`, `Notepad_plus.cpp:466`).
    pub reduce: bool,
    /// `TAB_PINBUTTON`: each tab draws a pin button (`TabBar.cpp:1632-1700`), and the tab menu's
    /// Pin Tab is enabled (`NppNotification.cpp:1221-1246`).
    pub pin_button: bool,
    /// `TAB_SHOWONLYPINNEDBUTTON`: an unpinned tab draws an empty pin button that takes no
    /// click (`TabBar.cpp:1679-1683`, `:849-866`).
    pub show_only_pinned_button: bool,
    /// `TAB_DBCLK2CLOSE`: a double click on a tab closes it (`TabBar.cpp:1221-1229`).
    pub double_click_to_close: bool,
    /// `TAB_QUITONEMPTY`: closing the last document quits (`NppIO.cpp:957-964`).
    pub quit_on_empty: bool,
    /// `tabCompactLabelLen`, 0 to 257: a longer file name is compacted (`Buffer.cpp:294-305`).
    pub compact_label_len: usize,
    /// `darkTabUseTheme`: in dark mode the tabs take the theme's colours, else dark mode's
    /// (`TabBar.cpp:1459-1464`). `lightTabUseTheme` is read only in dark mode, so never.
    pub dark_tab_use_theme: bool,
    /// `TAB_MULTILINE`: the tabs wrap into rows (`TCS_MULTILINE`, `TabBar.cpp:64`).
    pub multi_line: bool,
    /// `TAB_VERTICAL`: the tabs stand in a column beside the document, multi-line whatever
    /// `multiLine` says (`TCS_VERTICAL | TCS_MULTILINE`, `TabBar.cpp:58`).
    pub vertical: bool,
    /// `ScintillaPrimaryView borderWidth`, 0 to 30: the pixels `DocTabView::reSizeTo` leaves
    /// between the tab control's frame and the editor on each side, while the tabs show
    /// (`DocTabView.cpp:263-284`).
    pub border_width: u8,
}

impl Look {
    pub fn from_config(config: &Config) -> Self {
        let yes = |entry, attr| config.value(entry, Some(attr)) == Some("yes");
        let tab = |attr| yes("TabBar", attr);
        Self {
            drag_and_drop: tab("dragAndDrop"),
            draw_top_bar: tab("drawTopBar"),
            draw_inactive_tab: tab("drawInactiveTab"),
            reduce: tab("reduce"),
            pin_button: tab("pinButton"),
            show_only_pinned_button: tab("showOnlyPinnedButton"),
            double_click_to_close: tab("doubleClick2Close"),
            quit_on_empty: tab("quitOnEmpty"),
            compact_label_len: config
                .value("TabBar", Some("tabCompactLabelLen"))
                .and_then(|n| n.parse().ok())
                .unwrap_or(0),
            dark_tab_use_theme: yes("DarkMode", "darkTabUseTheme"),
            multi_line: tab("multiLine"),
            vertical: tab("vertical"),
            border_width: config
                .value("ScintillaPrimaryView", Some("borderWidth"))
                .and_then(|n| n.parse().ok())
                .unwrap_or(2),
        }
    }
}

/// `_compactFileName` (`Buffer.cpp:294-305`): `name` as it is when `len` is 0 or the name has
/// no more than `len` characters, else `PathCompactPathExW(…, len + 1)` of a bare file name: its
/// first `len - 3` characters and `...`, `len` characters in all; with `len` under 4 the first
/// `len` characters.
pub fn compact_label(name: &str, len: usize) -> Option<String> {
    if len == 0 || name.chars().count() <= len {
        return None;
    }
    Some(if len < 4 {
        name.chars().take(len).collect()
    } else {
        name.chars().take(len - 3).chain("...".chars()).collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Notepad++'s defaults (`Parameters.h:731`): drag, top bar, inactive tabs, reduce, close
    /// and pin buttons on, the rest off.
    #[test]
    fn the_defaults_are_notepad_plus_plus_s() {
        let look = Look::from_config(&Config::default());
        assert!(look.drag_and_drop && look.draw_top_bar && look.draw_inactive_tab);
        assert!(look.reduce && look.pin_button);
        assert!(!look.show_only_pinned_button && !look.double_click_to_close);
        assert!(!look.quit_on_empty && !look.dark_tab_use_theme && !look.multi_line);
        assert!(!look.vertical);
        assert_eq!(look.compact_label_len, 0);
        assert_eq!(look.border_width, 2, "`_borderWidth` 2 (`Parameters.h`)");
    }

    #[test]
    fn a_long_name_is_compacted() {
        assert_eq!(compact_label("abcdefghij.txt", 0), None);
        assert_eq!(compact_label("abc.txt", 7), None);
        assert_eq!(
            compact_label("abcdefghij.txt", 8).as_deref(),
            Some("abcde...")
        );
        assert_eq!(compact_label("éééééé", 5).as_deref(), Some("éé..."));
        assert_eq!(compact_label("abcdef", 2).as_deref(), Some("ab"));
    }
}
