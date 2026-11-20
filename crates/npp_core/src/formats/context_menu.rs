//! The editor's context menu from `contextMenu.xml` (EDIT-CTX-1, docs/spec/06-commands.md):
//! `NppParameters::getContextMenuFromXmlTree` (`Parameters.cpp:3107-3184` at v8.9.9) reads the
//! items, `Notepad_plus::init` names the unnamed ones from the main menu
//! (`Notepad_plus.cpp:735-745`), and `ContextMenu::create` (`ContextMenu.cpp:36-92`) lays them
//! out.

use super::FormatError;
use super::xml::{Limits, Tree};
use crate::menu::{MAIN_MENU, MenuEntry};

/// `CONTEXTMENU_XML_CONTENT` (`MISC/Common/NppConstants.h:462-540`): the file Notepad++ writes
/// into the settings folder when there is none and no `contextMenu.model.xml`
/// (`Parameters.cpp:1733-1746`).
pub const DEFAULT_XML: &str = include_str!("context_menu/default.xml");

/// One `<Item>` as `MenuItemUnit` keeps it: the command (`0` a separator), the `ItemNameAs`
/// (empty: named from the main menu) and the `FolderName`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub id: u32,
    pub name: String,
    pub folder: String,
}

/// One line of the laid-out menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Node {
    Command {
        id: u32,
        name: String,
    },
    Separator,
    /// A sub-menu with its own lines (commands and separators).
    Folder {
        name: String,
        nodes: Vec<Node>,
    },
}

const LIMITS: Limits = Limits {
    attributes: 100_000,
    nodes: 100_000,
};

/// `getContextMenuFromXmlTree(…, isEditCM = true)`: the items of
/// `<NotepadPlus><ScintillaContextMenu>`, in file order. An `id` of 0 or more is taken as it is;
/// otherwise `MenuEntryName` and `MenuItemName` find the command in the main menu
/// ([`command_by_names`]); plugin items find nothing (Tessera has no Plugins menu).
/// `translate(id, default)` is `getLocalizedStrFromID` for a `TranslateID`. A file without
/// `<NotepadPlus>` has no menu (`None`), one without `<ScintillaContextMenu>` an empty one.
pub fn parse(
    bytes: &[u8],
    translate: impl Fn(&str, &str) -> String,
) -> Result<Option<Vec<Item>>, FormatError> {
    let tree = Tree::parse_with(bytes, LIMITS)?;
    let Some(root) = tree.root_element("NotepadPlus") else {
        return Ok(None);
    };
    let mut items = Vec::new();
    let Some(menu) = tree.first_child_named(root, "ScintillaContextMenu") else {
        return Ok(Some(items));
    };
    for node in tree.children_named(menu, "Item") {
        let mut folder = tree.attribute(node, "FolderName").unwrap_or("").to_owned();
        if let Some(id) = tree.attribute(node, "TranslateID") {
            folder = translate(id, &folder);
        }
        let name = tree.attribute(node, "ItemNameAs").unwrap_or("").to_owned();
        let id = tree.int_attribute(node, "id", -1);
        let id = if id >= 0 {
            Some(id as u32)
        } else {
            let entry = tree.attribute(node, "MenuEntryName").unwrap_or("");
            let item = tree.attribute(node, "MenuItemName").unwrap_or("");
            (!entry.is_empty() && !item.is_empty())
                .then(|| command_by_names(entry, item))
                .flatten()
        };
        if let Some(id) = id {
            items.push(Item { id, name, folder });
        }
    }
    Ok(Some(items))
}

/// `getCmdIdFromMenuEntryItemName` (`Parameters.cpp:3022-3080`): the first command, depth first,
/// under the top-level menu named `entry` whose label is `item`, both compared without regard to
/// case (`_wcsicmp`) with the labels `purgeMenuItemString` leaves. Tessera compares with the
/// English labels whatever the interface language (deviation: Notepad++ reads its translated
/// menu, and the default file's comment asks for English names).
pub fn command_by_names(entry: &str, item: &str) -> Option<u32> {
    fn find(entries: &[MenuEntry], item: &str) -> Option<u32> {
        entries.iter().find_map(|entry| match entry {
            MenuEntry::Popup(_, items) => find(items, item),
            MenuEntry::Item(label, id) if label.to_lowercase() == item => Some(id.value),
            _ => None,
        })
    }
    let (entry, item) = (entry.to_lowercase(), item.to_lowercase());
    MAIN_MENU.iter().find_map(|top| match top {
        MenuEntry::Popup(label, items) if label.to_lowercase() == entry => find(items, &item),
        _ => None,
    })
}

/// The main menu's label for `id`, as `GetMenuString(…, MF_BYCOMMAND)` gives it; empty for a
/// command the menu does not hold.
pub fn menu_label(id: u32) -> &'static str {
    fn find(entries: &'static [MenuEntry], id: u32) -> Option<&'static str> {
        entries.iter().find_map(|entry| match entry {
            MenuEntry::Popup(_, items) => find(items, id),
            MenuEntry::Item(label, command) if command.value == id => Some(*label),
            _ => None,
        })
    }
    find(MAIN_MENU, id).unwrap_or("")
}

/// `ContextMenu::create`'s layout. A run of items with the same non-empty folder goes into one
/// sub-menu (a folder named again after another one starts a new sub-menu), separators included;
/// a top-level separator is dropped when it is the first or last item or follows another
/// separator. Names are the items' own, else `name_of(id)`.
pub fn layout(items: &[Item], name_of: impl Fn(u32) -> String) -> Vec<Node> {
    let mut nodes: Vec<Node> = Vec::new();
    let mut current: Option<String> = None;
    let mut last_is_separator = false;
    let last = items.len().saturating_sub(1);
    for (i, item) in items.iter().enumerate() {
        let line = if item.id == 0 {
            Node::Separator
        } else {
            let name = if item.name.is_empty() {
                name_of(item.id)
            } else {
                item.name.clone()
            };
            Node::Command { id: item.id, name }
        };
        if item.folder.is_empty() {
            current = None;
        } else if current.as_deref() != Some(&item.folder) {
            current = Some(item.folder.clone());
            nodes.push(Node::Folder {
                name: item.folder.clone(),
                nodes: Vec::new(),
            });
        }
        if current.is_some() {
            if let Some(Node::Folder { nodes, .. }) = nodes.last_mut() {
                nodes.push(line);
            }
            last_is_separator = false;
        } else if (i == 0 || i == last) && item.id == 0 {
            last_is_separator = true;
        } else if item.id != 0 {
            nodes.push(line);
            last_is_separator = false;
        } else if !last_is_separator {
            nodes.push(line);
            last_is_separator = true;
        }
    }
    nodes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn english(_: &str, default: &str) -> String {
        default.to_owned()
    }

    #[test]
    fn the_default_file_gives_notepad_plus_plus_menu() {
        let items = parse(DEFAULT_XML.as_bytes(), english)
            .expect("parses")
            .expect("a menu");
        // 7 Edit items, a separator, 16 style items, a separator, 3 plugin items (skipped), a
        // separator, 2, a separator, 2, a separator, 3, a separator, Hide lines.
        assert_eq!(items.len(), 7 + 1 + 16 + 1 + 1 + 2 + 1 + 2 + 1 + 3 + 1 + 1);
        assert_eq!(items[0].id, 42001, "Edit > Cut");
        assert_eq!(items[4].id, 42007, "Edit > Select all, case ignored");
        assert_eq!(items[6].id, 42089, "Begin/End Select in Column Mode");
        let open_file = items
            .iter()
            .position(|item| item.id == command_by_names("Edit", "Open File").expect("a command"))
            .expect("Open File, in a sub-menu of Edit");
        assert!(open_file > 7);
        let nodes = layout(&items, |id| menu_label(id).to_owned());
        assert_eq!(
            nodes[0],
            Node::Command {
                id: 42001,
                name: "Cut".into()
            }
        );
        let folders: Vec<_> = nodes
            .iter()
            .filter_map(|node| match node {
                Node::Folder { name, nodes } => Some((name.as_str(), nodes.len())),
                _ => None,
            })
            .collect();
        assert_eq!(
            folders,
            [
                ("Style all occurrences of token", 5),
                ("Style one token", 5),
                ("Clear style", 6),
            ]
        );
        // The plugin items are gone, so two separators meet and become one.
        let separators = nodes.iter().filter(|n| **n == Node::Separator).count();
        assert_eq!(separators, 5);
    }

    #[test]
    fn ids_names_folders_and_separators() {
        let xml = r#"<NotepadPlus><ScintillaContextMenu>
            <Item id="0"/>
            <Item id="42016" ItemNameAs="Shout"/>
            <Item id="0"/><Item id="0"/>
            <Item MenuEntryName="SEARCH" MenuItemName="find..."/>
            <Item MenuEntryName="Edit" MenuItemName="No such"/>
            <Item FolderName="F" TranslateID="t" id="42017"/>
            <Item FolderName="F" id="0"/>
            <Item FolderName="G" id="42017"/>
            <Item FolderName="F" id="42016"/>
            <Item id="0"/>
        </ScintillaContextMenu></NotepadPlus>"#;
        let translate = |id: &str, default: &str| {
            if id == "t" {
                "Translated".to_owned()
            } else {
                default.to_owned()
            }
        };
        let items = parse(xml.as_bytes(), translate)
            .expect("parses")
            .expect("a menu");
        assert_eq!(items[4].id, 43001, "Search > Find..., case ignored");
        assert_eq!(items[5].folder, "Translated");
        let nodes = layout(&items, |id| menu_label(id).to_owned());
        let command = |id, name: &str| Node::Command {
            id,
            name: name.to_owned(),
        };
        assert_eq!(
            nodes,
            [
                command(42016, "Shout"),
                Node::Separator,
                command(43001, "Find..."),
                Node::Folder {
                    name: "Translated".into(),
                    nodes: vec![command(42017, "lowercase")]
                },
                Node::Folder {
                    name: "F".into(),
                    nodes: vec![Node::Separator]
                },
                Node::Folder {
                    name: "G".into(),
                    nodes: vec![command(42017, "lowercase")]
                },
                Node::Folder {
                    name: "F".into(),
                    nodes: vec![command(42016, "UPPERCASE")]
                },
            ]
        );
        assert_eq!(parse(b"<Other/>", translate).expect("parses"), None);
        assert_eq!(
            parse(b"<NotepadPlus/>", translate).expect("parses"),
            Some(Vec::new())
        );
        assert!(parse(b"<NotepadPlus>", translate).is_err());
    }
}
