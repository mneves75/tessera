//! The Shortcut Mapper's rows and edits (`WinControls/Grid/ShortcutMapper.cpp`; docs/spec/06-commands.md,
//! CMD-MAP-1) over the model of `shortcuts.xml` (`formats::shortcuts::Shortcuts`). The dialog is
//! the app's; what each tab lists and what Modify, Clear and Delete change is here.

use crate::formats::shortcuts::{CommandKey, PluginKey, ScintillaKey, Shortcuts};
use crate::keys::{Entry, Tab, npp_key_string};
use crate::shortcuts::{DEFAULT_SHORTCUTS, KeyCombo, SCINTILLA_COMMANDS};

/// No key: what `Shortcut::clear` leaves (`shortcut.h:167-173`).
pub const NO_KEY: KeyCombo = KeyCombo {
    ctrl: false,
    alt: false,
    shift: false,
    key: 0,
};

/// A running plugin's menu command as the Plugin commands tab lists it (`getPluginCommandList`,
/// `PluginsManager.cpp:580-603`): `module` is the plugin's folder (Notepad++'s module name),
/// `internal_id` the item's index in the plugin's menu, separators counted, and `key` the one the
/// plugin asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginItem {
    pub module: String,
    pub internal_id: u32,
    pub name: String,
    pub key: KeyCombo,
}

/// `item`'s key: the file's, else the plugin's own. Notepad++ applies the file's entries in
/// order, so the last that matches wins (`feedPluginCustomizedCmds`, `Parameters.cpp:4203-4234`).
pub fn plugin_key(file: &Shortcuts, item: &PluginItem) -> KeyCombo {
    file.plugin_keys
        .iter()
        .rev()
        .find(|entry| entry.matches(&item.module, item.internal_id))
        .map_or(item.key, |entry| entry.key)
}

/// What a tab lets the user do (`ShortcutMapper::fillOutBabyGrid`, `ShortcutMapper.cpp:378-535`):
/// Main menu and Plugin commands modify and clear; Macros and Run commands also delete, while they
/// hold a row; Scintilla commands only modify, their several keys at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Buttons {
    pub modify: bool,
    pub clear: bool,
    pub delete: bool,
}

pub fn buttons(tab: Tab, rows: usize) -> Buttons {
    let any = rows > 0;
    match tab {
        Tab::MainMenu => Buttons {
            modify: true,
            clear: true,
            delete: false,
        },
        Tab::Macros | Tab::RunCommands => Buttons {
            modify: any,
            clear: any,
            delete: any,
        },
        Tab::PluginCommands => Buttons {
            modify: any,
            clear: any,
            delete: false,
        },
        Tab::ScintillaCommands => Buttons {
            modify: true,
            clear: false,
            delete: false,
        },
    }
}

/// The grid's right-click menu, Modify, Delete and Clear (`BGN_CELLRCLICKED`,
/// `ShortcutMapper.cpp:1256-1306`): all off with no row; else Modify on, Clear on except on the
/// Scintilla commands tab, Delete on the Macros and Run commands tabs only.
pub fn context_menu(tab: Tab, rows: usize) -> Buttons {
    let any = rows > 0;
    Buttons {
        modify: any,
        clear: any && tab != Tab::ScintillaCommands,
        delete: any && matches!(tab, Tab::Macros | Tab::RunCommands),
    }
}

/// A Main menu row's name: the row's own name, else its menu item's label without `&`
/// (`initMenuKeys`, `Parameters.cpp:2979-2988`), and its menu (the Category column).
fn menu_name(row: &crate::shortcuts::DefaultShortcut) -> (String, String) {
    let found = crate::menu::commands()
        .into_iter()
        .find(|(_, _, id)| *id == row.command);
    let category = found
        .as_ref()
        .and_then(|(path, _, _)| path.first().copied())
        .unwrap_or_default()
        .to_string();
    let name = row
        .name
        .map(str::to_string)
        .or_else(|| found.map(|(_, label, _)| label.to_string()))
        .unwrap_or_else(|| row.command.name.to_string());
    (plain(&name), category)
}

/// A menu label as shown: `&&` is `&`, a lone `&` (the access key) is dropped.
pub fn plain(label: &str) -> String {
    let mut out = String::new();
    let mut chars = label.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '&' {
            if chars.peek() == Some(&'&') {
                chars.next();
                out.push('&');
            }
            continue;
        }
        out.push(c);
    }
    out
}

/// The five tabs' rows as `file` holds them: Notepad++'s defaults with the file's changes, then
/// its macros, its Run commands, the running plugins' commands (`plugins`; `getPluginCommandList`
/// holds only loaded plugins' commands, `ShortcutMapper.cpp:470-492`) and the Scintilla commands.
pub fn rows(file: &Shortcuts, plugins: &[PluginItem]) -> [Vec<Entry>; 5] {
    let main = DEFAULT_SHORTCUTS
        .iter()
        .map(|row| {
            let key = file
                .commands
                .iter()
                .find(|c| c.command == row.command.value && c.nth == row.nth)
                .map_or(row.key, |c| c.key);
            Entry {
                name: menu_name(row).0,
                keys: vec![key],
            }
        })
        .collect();
    let macros = file
        .macros
        .iter()
        .map(|m| Entry {
            name: m.name.clone(),
            keys: vec![m.key],
        })
        .collect();
    let run = file
        .user_commands
        .iter()
        .map(|c| Entry {
            name: c.name.clone(),
            keys: vec![c.key],
        })
        .collect();
    let scintilla = SCINTILLA_COMMANDS
        .iter()
        .map(|command| Entry {
            name: command.name.to_string(),
            keys: file
                .scintilla_keys
                .iter()
                .find(|k| k.message == command.message && k.menu_command == command.menu_command)
                .map_or_else(|| command.keys.to_vec(), |k| k.keys.clone()),
        })
        .collect();
    let plugin = plugins
        .iter()
        .map(|item| Entry {
            name: item.name.clone(),
            keys: vec![plugin_key(file, item)],
        })
        .collect();
    [main, macros, run, plugin, scintilla]
}

/// The Main menu row's Category column.
pub fn category(index: usize) -> String {
    DEFAULT_SHORTCUTS
        .get(index)
        .map(|row| menu_name(row).1)
        .unwrap_or_default()
}

/// A row's key text: `Shortcut::toString`, or the Scintilla commands' keys joined by ` / `
/// (`ScintillaKeyMap::toString`, `shortcut.cpp:339-350`); empty for no key.
pub fn key_text(entry: &Entry) -> String {
    if entry.keys.first().is_none_or(|key| key.key == 0) {
        return String::new();
    }
    entry
        .keys
        .iter()
        .map(|key| npp_key_string(*key))
        .collect::<Vec<_>>()
        .join(" / ")
}

/// The row indexes of `tab` the filter shows, in order (`isFilterValid`).
pub fn filtered(rows: &[Vec<Entry>; 5], tab: Tab, filter: &str) -> Vec<usize> {
    let words = crate::keys::filter_words(filter);
    let at = Tab::ALL.iter().position(|t| *t == tab).unwrap_or(0);
    rows[at]
        .iter()
        .enumerate()
        .filter(|(_, entry)| crate::keys::filter_matches(&words, &entry.name, &key_text(entry)))
        .map(|(index, _)| index)
        .collect()
}

/// Modify (`ShortcutMapper.cpp:945-1100`): the row's keys, and for a macro or Run command its name
/// too. A Main menu change joins the customized rows (`addUserModifiedIndex`), so the file writes
/// it, as does a plugin command's (`addPluginModifiedIndex`, `ShortcutMapper.cpp:1034-1062`),
/// written with its folder as the module name. `keys` must not be empty; only a Scintilla command
/// keeps more than one. `plugins` is the Plugin commands tab's list.
pub fn modify(
    file: &mut Shortcuts,
    tab: Tab,
    index: usize,
    keys: &[KeyCombo],
    name: Option<&str>,
    plugins: &[PluginItem],
) {
    let Some(&first) = keys.first() else {
        return;
    };
    match tab {
        Tab::MainMenu => {
            let Some(row) = DEFAULT_SHORTCUTS.get(index) else {
                return;
            };
            match file
                .commands
                .iter_mut()
                .find(|c| c.command == row.command.value && c.nth == row.nth)
            {
                Some(changed) => changed.key = first,
                None => file.commands.push(CommandKey {
                    command: row.command.value,
                    nth: row.nth,
                    key: first,
                }),
            }
        }
        Tab::Macros => {
            if let Some(saved) = file.macros.get_mut(index) {
                saved.key = first;
                if let Some(name) = name {
                    saved.name = name.to_string();
                }
            }
        }
        Tab::RunCommands => {
            if let Some(saved) = file.user_commands.get_mut(index) {
                saved.key = first;
                if let Some(name) = name {
                    saved.name = name.to_string();
                }
            }
        }
        Tab::PluginCommands => {
            let Some(item) = plugins.get(index) else {
                return;
            };
            match file
                .plugin_keys
                .iter_mut()
                .rev()
                .find(|entry| entry.matches(&item.module, item.internal_id))
            {
                Some(changed) => {
                    changed.module = item.module.clone();
                    changed.key = first;
                }
                None => file.plugin_keys.push(PluginKey {
                    module: item.module.clone(),
                    internal_id: item.internal_id,
                    key: first,
                }),
            }
        }
        Tab::ScintillaCommands => {
            let Some(command) = SCINTILLA_COMMANDS.get(index) else {
                return;
            };
            match file
                .scintilla_keys
                .iter_mut()
                .find(|k| k.message == command.message && k.menu_command == command.menu_command)
            {
                Some(changed) => changed.keys = keys.to_vec(),
                None => file.scintilla_keys.push(ScintillaKey {
                    message: command.message,
                    menu_command: command.menu_command,
                    keys: keys.to_vec(),
                }),
            }
        }
    }
}

/// Clear (`ShortcutMapper.cpp:822-943`): the row loses its key; a Scintilla command is left as it
/// is (`STATE_SCINTILLA: // Do nothing`).
pub fn clear(file: &mut Shortcuts, tab: Tab, index: usize, plugins: &[PluginItem]) {
    let name = match tab {
        Tab::Macros => file.macros.get(index).map(|m| m.name.clone()),
        Tab::RunCommands => file.user_commands.get(index).map(|c| c.name.clone()),
        _ => None,
    };
    if tab != Tab::ScintillaCommands {
        modify(file, tab, index, &[NO_KEY], name.as_deref(), plugins);
    }
}

/// Delete (`ShortcutMapper.cpp:1103-1240`): a macro or Run command is removed, and those after it
/// move up one id.
pub fn delete(file: &mut Shortcuts, tab: Tab, index: usize) {
    match tab {
        Tab::Macros if index < file.macros.len() => {
            file.macros.remove(index);
        }
        Tab::RunCommands if index < file.user_commands.len() => {
            file.user_commands.remove(index);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formats::shortcuts::PluginKey;
    use crate::formats::shortcuts::ShortcutsFile;

    const fn combo(ctrl: bool, alt: bool, shift: bool, key: u8) -> KeyCombo {
        KeyCombo {
            ctrl,
            alt,
            shift,
            key,
        }
    }

    fn tab_rows(file: &Shortcuts, tab: Tab) -> Vec<Entry> {
        let at = Tab::ALL.iter().position(|t| *t == tab).expect("a tab");
        rows(file, &[])[at].clone()
    }

    /// The grid's right-click menu (`BGN_CELLRCLICKED`, `ShortcutMapper.cpp:1256-1306`): nothing
    /// with no row; Modify on every tab; Clear on every tab but Scintilla commands; Delete on
    /// Macros and Run commands only.
    #[test]
    fn right_click_menu_follows_the_tab() {
        let on = |modify, clear, delete| Buttons {
            modify,
            clear,
            delete,
        };
        assert_eq!(context_menu(Tab::MainMenu, 3), on(true, true, false));
        assert_eq!(context_menu(Tab::Macros, 1), on(true, true, true));
        assert_eq!(context_menu(Tab::RunCommands, 1), on(true, true, true));
        assert_eq!(context_menu(Tab::PluginCommands, 2), on(true, true, false));
        assert_eq!(
            context_menu(Tab::ScintillaCommands, 3),
            on(true, false, false)
        );
        for tab in Tab::ALL {
            assert_eq!(context_menu(tab, 0), on(false, false, false), "{tab:?}");
        }
    }

    /// The five tabs list what `ShortcutMapper::fillOutBabyGrid` lists: every `winKeyDefs` row,
    /// the shipped file's macros and Run commands, no plugin command, every Scintilla command.
    #[test]
    fn five_tabs_list_their_commands() {
        let file = ShortcutsFile::shipped().shortcuts;
        let all = rows(&file, &[]);
        assert_eq!(all[0].len(), DEFAULT_SHORTCUTS.len());
        assert_eq!(all[1].len(), file.macros.len());
        assert_eq!(all[2].len(), file.user_commands.len());
        assert!(all[3].is_empty());
        assert_eq!(all[4].len(), SCINTILLA_COMMANDS.len());
        let new = DEFAULT_SHORTCUTS
            .iter()
            .position(|row| row.command.name == "IDM_FILE_NEW")
            .expect("New");
        assert_eq!(all[0][new].name, "New");
        assert_eq!(key_text(&all[0][new]), "Ctrl+N");
        assert_eq!(category(new), "File");
        assert_eq!(plain("Save &As..."), "Save As...");
        assert_eq!(plain("A && B"), "A & B");
        assert_eq!(
            buttons(Tab::ScintillaCommands, 3),
            Buttons {
                modify: true,
                clear: false,
                delete: false
            }
        );
        assert!(!buttons(Tab::Macros, 0).modify);
        assert!(buttons(Tab::RunCommands, 1).delete);
        assert!(!buttons(Tab::MainMenu, 5).delete);
    }

    #[test]
    fn filter_keeps_rows_matching_every_word() {
        let file = ShortcutsFile::shipped().shortcuts;
        let all = rows(&file, &[]);
        let shown = filtered(&all, Tab::MainMenu, "save ctrl+s");
        assert!(!shown.is_empty());
        for index in &shown {
            let entry = &all[0][*index];
            assert!(entry.name.to_lowercase().contains("save"), "{}", entry.name);
            assert!(key_text(entry).to_lowercase().contains("ctrl+s"));
        }
        assert_eq!(filtered(&all, Tab::Macros, "").len(), all[1].len());
        assert!(filtered(&all, Tab::Macros, "no such macro").is_empty());
    }

    /// Modify writes a customized row; Clear leaves key 0; Delete moves later macros up.
    #[test]
    fn modify_clear_and_delete_change_the_model() {
        let mut file = ShortcutsFile::shipped().shortcuts;
        let new = DEFAULT_SHORTCUTS
            .iter()
            .position(|row| row.command.name == "IDM_FILE_NEW")
            .expect("New");
        modify(
            &mut file,
            Tab::MainMenu,
            new,
            &[combo(true, true, false, b'N')],
            None,
            &[],
        );
        assert_eq!(
            file.commands.last(),
            Some(&CommandKey {
                command: 41001,
                nth: 0,
                key: combo(true, true, false, b'N')
            })
        );
        clear(&mut file, Tab::MainMenu, new, &[]);
        assert_eq!(file.commands.last().expect("kept").key, NO_KEY);
        assert_eq!(tab_rows(&file, Tab::MainMenu)[new].keys, [NO_KEY]);

        let macros = file.macros.len();
        assert!(macros >= 1, "the shipped file has a macro");
        modify(
            &mut file,
            Tab::Macros,
            0,
            &[combo(true, false, true, b'Q')],
            Some("Renamed"),
            &[],
        );
        assert_eq!(file.macros[0].name, "Renamed");
        clear(&mut file, Tab::Macros, 0, &[]);
        assert_eq!(file.macros[0].key, NO_KEY);
        assert_eq!(file.macros[0].name, "Renamed");
        delete(&mut file, Tab::Macros, 0);
        assert_eq!(file.macros.len(), macros - 1);
        delete(&mut file, Tab::MainMenu, 0);
        assert_eq!(
            tab_rows(&file, Tab::MainMenu).len(),
            DEFAULT_SHORTCUTS.len()
        );

        let keys = [
            combo(true, false, false, b'J'),
            combo(false, true, false, b'J'),
        ];
        modify(&mut file, Tab::ScintillaCommands, 0, &keys, None, &[]);
        assert_eq!(tab_rows(&file, Tab::ScintillaCommands)[0].keys, keys);
        clear(&mut file, Tab::ScintillaCommands, 0, &[]);
        assert_eq!(tab_rows(&file, Tab::ScintillaCommands)[0].keys, keys);
        assert_eq!(
            key_text(&tab_rows(&file, Tab::ScintillaCommands)[0]),
            "Ctrl+J / Alt+J"
        );
    }

    /// SHORT-PLUGIN-1: the Plugin commands tab lists the running plugins' commands with the
    /// file's key, else the plugin's; a module name matches a folder it starts, case aside, and
    /// the last matching entry wins (`Parameters.cpp:4203-4234`); Modify and Clear change that
    /// entry or add one named by the folder (`ShortcutMapper.cpp:900-930`, `:1034-1062`).
    #[test]
    fn plugin_commands_take_the_files_keys() {
        let item = |module: &str, internal_id: u32, name: &str, key| PluginItem {
            module: module.into(),
            internal_id,
            name: name.into(),
            key,
        };
        let plugins = [
            item("NppExport", 0, "Copy RTF", combo(true, false, true, b'E')),
            item("NppExport", 2, "Copy HTML", NO_KEY),
            item("upper", 0, "Uppercase", combo(true, false, true, b'J')),
        ];
        let entry = |module: &str, internal_id, key| PluginKey {
            module: module.into(),
            internal_id,
            key,
        };
        let mut file = Shortcuts {
            plugin_keys: vec![
                entry("nppexport", 2, combo(false, true, false, b'H')),
                entry("NppExport.dll", 0, combo(true, true, true, b'X')),
                entry("NPPEXP", 2, combo(false, false, true, b'W')),
            ],
            ..Shortcuts::default()
        };
        let keys = |file: &Shortcuts| -> Vec<String> {
            tab_rows_with(file, &plugins).iter().map(key_text).collect()
        };
        // "NppExport.dll" is longer than the folder, so it matches nothing here.
        assert_eq!(keys(&file), ["Ctrl+Shift+E", "Shift+W", "Ctrl+Shift+J"]);
        assert!(buttons(Tab::PluginCommands, plugins.len()).modify);

        modify(
            &mut file,
            Tab::PluginCommands,
            1,
            &[combo(true, false, false, b'K')],
            None,
            &plugins,
        );
        assert_eq!(
            file.plugin_keys[2],
            entry("NppExport", 2, combo(true, false, false, b'K'))
        );
        assert_eq!(
            file.plugin_keys[0].key,
            combo(false, true, false, b'H'),
            "the earlier one kept"
        );
        clear(&mut file, Tab::PluginCommands, 2, &plugins);
        assert_eq!(file.plugin_keys.last(), Some(&entry("upper", 0, NO_KEY)));
        assert_eq!(keys(&file), ["Ctrl+Shift+E", "Ctrl+K", ""]);
    }

    fn tab_rows_with(file: &Shortcuts, plugins: &[PluginItem]) -> Vec<Entry> {
        let at = Tab::ALL
            .iter()
            .position(|t| *t == Tab::PluginCommands)
            .expect("tab");
        rows(file, plugins)[at].clone()
    }
}
