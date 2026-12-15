//! The editor's context menu from `contextMenu.xml` (EDIT-CTX-1) and the tab's from
//! `tabContextMenu.xml` (VIEW-TABCM-1), docs/spec/06-commands.md:
//! `NppParameters::getContextMenuFromXmlTree` (`Parameters.cpp:3107-3184` at v8.9.9) reads the
//! items under the root it is given, `Notepad_plus::init` names the unnamed ones from the main
//! menu (`Notepad_plus.cpp:735-761`), and `ContextMenu::create` (`ContextMenu.cpp:36-92`) lays
//! them out.

use super::FormatError;
use super::xml::{Limits, Tree};
use crate::menu::{MAIN_MENU, MenuEntry};

/// `CONTEXTMENU_XML_CONTENT` (`MISC/Common/NppConstants.h:462-540`): the file Notepad++ writes
/// into the settings folder when there is none and no `contextMenu.model.xml`
/// (`Parameters.cpp:1733-1746`).
pub const DEFAULT_XML: &str = include_str!("context_menu/default.xml");

/// `getContextMenuFromXmlTree`'s two roots under `<NotepadPlus>` (`Parameters.cpp:3110`).
pub const EDITOR_ROOT: &str = "ScintillaContextMenu";
pub const TAB_ROOT: &str = "TabContextMenu";

/// `IDM_PINTAB` (`menuCmdID.h:332`), which the menu bar does not hold.
pub const IDM_PINTAB: u32 = 44048;

/// What the tab menu's states read of the tab's document (`NppNotification.cpp:1178-1244`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TabDocument {
    /// Unsaved (`isDirty`); Save follows the menu bar's, which is this (`Notepad_plus.cpp:2769`).
    pub dirty: bool,
    /// Edit › Read-Only is set (`getUserReadOnly`).
    pub read_only: bool,
    /// The file is on disk (`doesFileExist`).
    pub exists: bool,
    /// Never saved (`isUntitled`).
    pub untitled: bool,
    /// Monitoring is on (`isMonitoringOn`).
    pub monitored: bool,
    /// The tab is pinned, and `TabBar pinButton` is on (`TAB_PINBUTTON`).
    pub pinned: bool,
    pub pin_button: bool,
}

/// How the tab menu shows one command for a document.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ItemState {
    pub disabled: bool,
    /// Some: the item carries a check, set or not.
    pub checked: Option<bool>,
    /// A label in place of the item's own.
    pub label: Option<&'static str>,
}

/// The tab menu's state for the command `name` over `document` (`NppNotification.cpp:1178-1244`).
/// Edit › Read-Only is not greyed for a system read-only file: Zed keeps one read-only flag, so
/// that is not known apart; the system item carries no check for the same reason.
pub fn tab_item_state(name: &str, document: &TabDocument) -> ItemState {
    let disabled = |disabled| ItemState {
        disabled,
        ..ItemState::default()
    };
    match name {
        "IDM_FILE_SAVE" => disabled(!document.dirty),
        // `:1182-1188`.
        "IDM_EDIT_TOGGLEREADONLY" => ItemState {
            disabled: document.monitored,
            checked: Some(document.read_only),
            label: None,
        },
        // `:1189-1198`: untitled or gone, unchecked and greyed.
        "IDM_EDIT_TOGGLESYSTEMREADONLY" if document.untitled || !document.exists => ItemState {
            disabled: true,
            checked: Some(false),
            label: None,
        },
        // `:1200-1206`.
        "IDM_FILE_DELETE"
        | "IDM_FILE_RELOAD"
        | "IDM_FILE_OPEN_FOLDER"
        | "IDM_FILE_OPEN_CMD"
        | "IDM_FILE_OPEN_POWERSHELL"
        | "IDM_FILE_CONTAININGFOLDERASWORKSPACE" => disabled(!document.exists),
        // `:1211-1212`.
        "IDM_VIEW_GOTO_NEW_INSTANCE" | "IDM_VIEW_LOAD_IN_NEW_INSTANCE" => {
            disabled(document.dirty || document.untitled)
        }
        // `:1217-1242`.
        "IDM_PINTAB" => ItemState {
            disabled: !document.pin_button,
            checked: None,
            label: (document.pin_button && document.pinned).then_some("Unpin Tab"),
        },
        _ => ItemState::default(),
    }
}

/// Notepad++'s tab menu when `tabContextMenu.xml` gives no item
/// (`NppNotification.cpp:1104-1151`): each command's name (empty: a separator), its label and
/// its folder.
const DEFAULT_TAB: &[(&str, &str, &str)] = &[
    ("IDM_FILE_CLOSE", "Close", ""),
    (
        "IDM_FILE_CLOSEALL_BUT_CURRENT",
        "Close All BUT This",
        "Close Multiple Tabs",
    ),
    (
        "IDM_FILE_CLOSEALL_BUT_PINNED",
        "Close All BUT Pinned",
        "Close Multiple Tabs",
    ),
    (
        "IDM_FILE_CLOSEALL_TOLEFT",
        "Close All to the Left",
        "Close Multiple Tabs",
    ),
    (
        "IDM_FILE_CLOSEALL_TORIGHT",
        "Close All to the Right",
        "Close Multiple Tabs",
    ),
    (
        "IDM_FILE_CLOSEALL_UNCHANGED",
        "Close All Unchanged",
        "Close Multiple Tabs",
    ),
    ("IDM_PINTAB", "Pin Tab", ""),
    ("IDM_FILE_SAVE", "Save", ""),
    ("IDM_FILE_SAVEAS", "Save As...", ""),
    (
        "IDM_FILE_OPEN_FOLDER",
        "Open Containing Folder in Explorer",
        "Open into",
    ),
    (
        "IDM_FILE_OPEN_CMD",
        "Open Containing Folder in cmd",
        "Open into",
    ),
    (
        "IDM_FILE_OPEN_POWERSHELL",
        "Open Containing Folder in PowerShell",
        "Open into",
    ),
    (
        "IDM_FILE_CONTAININGFOLDERASWORKSPACE",
        "Open Containing Folder as Workspace",
        "Open into",
    ),
    ("", "", "Open into"),
    (
        "IDM_FILE_OPEN_DEFAULT_VIEWER",
        "Open in Default Viewer",
        "Open into",
    ),
    ("IDM_FILE_RENAME", "Rename", ""),
    ("IDM_FILE_DELETE", "Move to Recycle Bin", ""),
    ("IDM_FILE_RELOAD", "Reload", ""),
    ("IDM_FILE_PRINT", "Print", ""),
    ("", "", ""),
    ("IDM_EDIT_TOGGLEREADONLY", "Read-Only in Notepad++", ""),
    (
        "IDM_EDIT_TOGGLESYSTEMREADONLY",
        "Read-Only Attribute in Windows",
        "",
    ),
    ("", "", ""),
    (
        "IDM_EDIT_FULLPATHTOCLIP",
        "Copy Full File Path",
        "Copy to Clipboard",
    ),
    (
        "IDM_EDIT_FILENAMETOCLIP",
        "Copy Filename",
        "Copy to Clipboard",
    ),
    (
        "IDM_EDIT_CURRENTDIRTOCLIP",
        "Copy Current Dir. Path",
        "Copy to Clipboard",
    ),
    ("IDM_VIEW_GOTO_START", "Move to Start", "Move Document"),
    ("IDM_VIEW_GOTO_END", "Move to End", "Move Document"),
    ("", "", "Move Document"),
    (
        "IDM_VIEW_GOTO_ANOTHER_VIEW",
        "Move to Other View",
        "Move Document",
    ),
    (
        "IDM_VIEW_CLONE_TO_ANOTHER_VIEW",
        "Clone to Other View",
        "Move Document",
    ),
    (
        "IDM_VIEW_GOTO_NEW_INSTANCE",
        "Move to New Instance",
        "Move Document",
    ),
    (
        "IDM_VIEW_LOAD_IN_NEW_INSTANCE",
        "Open in New Instance",
        "Move Document",
    ),
    (
        "IDM_VIEW_TAB_COLOUR_1",
        "Apply Color 1",
        "Apply Color to Tab",
    ),
    (
        "IDM_VIEW_TAB_COLOUR_2",
        "Apply Color 2",
        "Apply Color to Tab",
    ),
    (
        "IDM_VIEW_TAB_COLOUR_3",
        "Apply Color 3",
        "Apply Color to Tab",
    ),
    (
        "IDM_VIEW_TAB_COLOUR_4",
        "Apply Color 4",
        "Apply Color to Tab",
    ),
    (
        "IDM_VIEW_TAB_COLOUR_5",
        "Apply Color 5",
        "Apply Color to Tab",
    ),
    (
        "IDM_VIEW_TAB_COLOUR_NONE",
        "Remove Color",
        "Apply Color to Tab",
    ),
];

/// Notepad++'s built-in tab menu, as items; each command's value is the menu bar's.
pub fn default_tab_items() -> Vec<Item> {
    let commands = crate::menu::commands();
    DEFAULT_TAB
        .iter()
        .map(|(command, name, folder)| {
            let id = match *command {
                "" => 0,
                "IDM_PINTAB" => IDM_PINTAB,
                command => commands
                    .iter()
                    .find(|(_, _, id)| id.name == command)
                    .map_or(0, |(_, _, id)| id.value),
            };
            Item {
                id,
                name: (*name).to_owned(),
                folder: (*folder).to_owned(),
            }
        })
        .collect()
}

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

/// `getContextMenuFromXmlTree`: the items of `<NotepadPlus><root>` ([`EDITOR_ROOT`] or
/// [`TAB_ROOT`]), in file order. An `id` of 0 or more is taken as it is;
/// otherwise `MenuEntryName` and `MenuItemName` find the command in the main menu
/// ([`command_by_names`]); plugin items find nothing (Tessera has no Plugins menu).
/// `translate(id, default)` is `getLocalizedStrFromID` for a `TranslateID`. A file without
/// `<NotepadPlus>` has no menu (`None`), one without `root` an empty one.
pub fn parse(
    bytes: &[u8],
    root_name: &str,
    translate: impl Fn(&str, &str) -> String,
) -> Result<Option<Vec<Item>>, FormatError> {
    let tree = Tree::parse_with(bytes, LIMITS)?;
    let Some(root) = tree.root_element("NotepadPlus") else {
        return Ok(None);
    };
    let mut items = Vec::new();
    let Some(menu) = tree.first_child_named(root, root_name) else {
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

    /// VIEW-TABCM-1: Save greys on a clean document, Read-Only carries its check, the file
    /// items grey for a document not on disk, and Pin Tab follows `pinButton` and the pin
    /// (`NppNotification.cpp:1178-1244`).
    #[test]
    fn tab_items_follow_the_document() {
        let on_disk = TabDocument {
            exists: true,
            pin_button: true,
            ..TabDocument::default()
        };
        assert!(tab_item_state("IDM_FILE_SAVE", &on_disk).disabled);
        let dirty = TabDocument {
            dirty: true,
            ..on_disk
        };
        assert!(!tab_item_state("IDM_FILE_SAVE", &dirty).disabled);
        let read_only = TabDocument {
            read_only: true,
            ..on_disk
        };
        assert_eq!(
            tab_item_state("IDM_EDIT_TOGGLEREADONLY", &read_only).checked,
            Some(true)
        );
        assert_eq!(
            tab_item_state("IDM_EDIT_TOGGLEREADONLY", &on_disk).checked,
            Some(false)
        );
        let monitored = TabDocument {
            monitored: true,
            ..on_disk
        };
        assert!(tab_item_state("IDM_EDIT_TOGGLEREADONLY", &monitored).disabled);
        let untitled = TabDocument {
            untitled: true,
            pin_button: true,
            ..TabDocument::default()
        };
        for name in ["IDM_FILE_DELETE", "IDM_FILE_RELOAD", "IDM_FILE_OPEN_FOLDER"] {
            assert!(tab_item_state(name, &untitled).disabled, "{name}");
            assert!(!tab_item_state(name, &on_disk).disabled, "{name}");
        }
        assert_eq!(
            tab_item_state("IDM_EDIT_TOGGLESYSTEMREADONLY", &untitled),
            ItemState {
                disabled: true,
                checked: Some(false),
                label: None
            }
        );
        assert_eq!(tab_item_state("IDM_PINTAB", &on_disk).label, None);
        let pinned = TabDocument {
            pinned: true,
            ..on_disk
        };
        assert_eq!(
            tab_item_state("IDM_PINTAB", &pinned).label,
            Some("Unpin Tab")
        );
        let no_button = TabDocument {
            pin_button: false,
            ..pinned
        };
        assert!(tab_item_state("IDM_PINTAB", &no_button).disabled);
        assert_eq!(tab_item_state("IDM_PINTAB", &no_button).label, None);
    }
    use super::*;

    fn english(_: &str, default: &str) -> String {
        default.to_owned()
    }

    #[test]
    fn the_default_file_gives_notepad_plus_plus_menu() {
        let items = parse(DEFAULT_XML.as_bytes(), EDITOR_ROOT, english)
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
        let items = parse(xml.as_bytes(), EDITOR_ROOT, translate)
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
        assert_eq!(
            parse(b"<Other/>", EDITOR_ROOT, translate).expect("parses"),
            None
        );
        assert_eq!(
            parse(b"<NotepadPlus/>", EDITOR_ROOT, translate).expect("parses"),
            Some(Vec::new())
        );
        assert!(parse(b"<NotepadPlus>", EDITOR_ROOT, translate).is_err());
    }

    /// Every command of the built-in tab menu is one the menu bar holds, but Pin Tab
    /// (`NppNotification.cpp:1110-1150`); a `TabContextMenu` root reads like the editor's.
    #[test]
    fn the_tab_menu_has_notepad_plus_pluss_items() {
        let items = default_tab_items();
        assert_eq!(items.len(), 39);
        let named = |name: &str| {
            items
                .iter()
                .find(|item| item.name == name)
                .map(|item| item.id)
        };
        assert_eq!(named("Close"), Some(41003));
        assert_eq!(named("Pin Tab"), Some(IDM_PINTAB));
        assert_eq!(named("Remove Color"), Some(44110));
        assert_eq!(
            items.iter().filter(|item| item.id == 0).count(),
            4,
            "separators only"
        );
        let xml =
            br#"<NotepadPlus><TabContextMenu><Item id="41003"/></TabContextMenu></NotepadPlus>"#;
        let translate = |_: &str, default: &str| default.to_owned();
        assert_eq!(
            parse(xml, TAB_ROOT, translate)
                .expect("parses")
                .map(|i| i.len()),
            Some(1)
        );
        assert_eq!(
            parse(xml, EDITOR_ROOT, translate).expect("parses"),
            Some(Vec::new())
        );
    }
}
