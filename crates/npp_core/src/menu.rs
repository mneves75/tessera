//! Notepad++'s main menu as data: every command keeps its `IDM_*` name and numeric id, which
//! `shortcuts.xml` and recorded macros refer to (`menuCmdID.h`).

/// One Notepad++ command, as `menuCmdID.h` defines it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CommandId {
    pub name: &'static str,
    pub value: u32,
}

#[derive(Debug)]
pub enum MenuEntry {
    Popup(&'static str, &'static [MenuEntry]),
    Item(&'static str, CommandId),
    Separator,
}

pub use crate::menu_table::{FLAT_LANGUAGE_MENU, MAIN_MENU};

/// Every command in the menu bar, depth first, with the labels of the menus that lead to it.
pub fn commands() -> Vec<(Vec<&'static str>, &'static str, CommandId)> {
    fn walk(
        entries: &'static [MenuEntry],
        path: &mut Vec<&'static str>,
        out: &mut Vec<(Vec<&'static str>, &'static str, CommandId)>,
    ) {
        for entry in entries {
            match entry {
                MenuEntry::Popup(label, items) => {
                    path.push(label);
                    walk(items, path, out);
                    path.pop();
                }
                MenuEntry::Item(label, id) => out.push((path.clone(), label, *id)),
                MenuEntry::Separator => {}
            }
        }
    }
    let mut out = Vec::new();
    walk(MAIN_MENU, &mut Vec::new(), &mut out);
    out
}

/// The Window menu lists at most this many documents: `IDM_WINDOW_MRU_FIRST` (11020) through
/// `IDM_WINDOW_MRU_LIMIT` (11059), `menuCmdID.h:657-658`.
pub const WINDOW_MRU_MAX: usize = 40;

/// A document's Window menu label (`WindowsMenu::initPopupMenu`, `WindowsDlg.cpp:1386-1394`):
/// `BuildMenuFileName(60, pos, name, true)` (`Common.cpp:650-706`), then `*` when it is dirty.
/// The ordinal is `pos + 1` with its mnemonic `&` left out, since macOS menus have none, so `&`
/// in a name is not doubled either. A name over 60 UTF-16 units (`filenameLen`, Common.cpp:679-684)
/// is cut to at most 57, never inside a surrogate pair, and `...`; that
/// `PathCompactPathExW` cuts a bare file name exactly so was not checked on Windows.
pub fn window_menu_label(pos: usize, name: &str, dirty: bool) -> String {
    let mut label = format!("{}: ", pos + 1);
    if name.encode_utf16().count() > 60 {
        let mut units = 0;
        label.extend(name.chars().take_while(|c| {
            units += c.len_utf16();
            units <= 57
        }));
        label.push_str("...");
    } else {
        label.push_str(name);
    }
    if dirty {
        label.push('*');
    }
    label
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_labels_follow_build_menu_file_name() {
        assert_eq!(window_menu_label(0, "new 1", false), "1: new 1");
        assert_eq!(window_menu_label(9, "a.txt", true), "10: a.txt*");
        assert_eq!(window_menu_label(39, "R&D.txt", false), "40: R&D.txt");
        let long = "x".repeat(61);
        assert_eq!(
            window_menu_label(0, &long, false),
            format!("1: {}...", "x".repeat(57))
        );
        assert_eq!(
            window_menu_label(0, &"y".repeat(60), false),
            format!("1: {}", "y".repeat(60))
        );
        // The limit counts UTF-16 units (Common.cpp:679-684): 30 emoji are 60 units and stay
        // whole; 31 are cut, never inside a surrogate pair.
        let emoji = "😀".repeat(30);
        assert_eq!(window_menu_label(0, &emoji, false), format!("1: {emoji}"));
        assert_eq!(
            window_menu_label(0, &"😀".repeat(31), false),
            format!("1: {}...", "😀".repeat(28))
        );
    }

    fn find(name: &str) -> (Vec<&'static str>, &'static str, CommandId) {
        commands()
            .into_iter()
            .find(|(_, _, id)| id.name == name)
            .unwrap_or_else(|| panic!("{name} is not in the menu"))
    }

    #[test]
    fn top_level_menus_are_notepad_plus_plus_order() {
        let labels: Vec<&str> = MAIN_MENU
            .iter()
            .filter_map(|entry| match entry {
                MenuEntry::Popup(label, _) => Some(*label),
                _ => None,
            })
            .collect();
        assert_eq!(
            labels,
            [
                "File", "Edit", "Search", "View", "Encoding", "Language", "Settings", "Tools",
                "Macro", "Run", "Plugins", "Window", "?"
            ]
        );
    }

    #[test]
    fn ids_match_menu_cmd_id_h() {
        // menuCmdID.h: IDM 40000, IDM_FILE (IDM + 1000), IDM_FILE_NEW (IDM_FILE + 1),
        // IDM_ABOUT (IDM + 7000).
        assert_eq!(find("IDM_FILE_NEW").2.value, 41001);
        assert_eq!(find("IDM_ABOUT").2.value, 47000);
        assert_eq!(find("IDM_FILE_SAVE").1, "Save");
    }

    #[test]
    fn language_menu_is_the_compact_one() {
        // Notepad_plus.cpp:279-281 keeps the menu with letter submenus when
        // _isLangMenuCompact is true, its default (Parameters.h:813).
        let (path, label, _) = find("IDM_LANG_C");
        assert_eq!(path, ["Language", "C"]);
        assert_eq!(label, "C");
        let count = commands()
            .iter()
            .filter(|(_, _, id)| id.name == "IDM_LANG_C")
            .count();
        assert_eq!(count, 1);
    }
}
