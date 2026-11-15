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

pub use crate::menu_table::MAIN_MENU;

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

#[cfg(test)]
mod tests {
    use super::*;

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
