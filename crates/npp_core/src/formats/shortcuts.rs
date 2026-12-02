//! `shortcuts.xml` (docs/spec/02-formats/shortcuts.md): Notepad++ v8.9.9's readers `feedShortcut`
//! … `feedScintKeys` (`Parameters.cpp:4042-4348`) and its writer `writeShortcuts`
//! (`Parameters.cpp:5016-5104`, `insertCmd` … `insertScintKey` 4721-4828), over the tree
//! `loadFileShortcut` builds and `saveFileShortcut` writes (`NppXml.h:63-86`).
//!
//! [`ShortcutsFile`] keeps the bytes it was read from: a file whose [`Shortcuts`] are not changed
//! is never rewritten (SHORT-WRITE-1). A changed one is written as Notepad++ writes it: the loaded
//! tree with its five sections deleted and appended again from the model.

use super::FormatError;
use super::xml::{Limits, Tree};
use crate::shortcuts::{DEFAULT_SHORTCUTS, KeyCombo, SCINTILLA_COMMANDS};

pub use crate::shortcut_table::SHIPPED_FILE;

/// Larger files are refused before parsing (SHORT-PARSE-1; Notepad++ reads any size). A file of a
/// few hundred shortcuts and macros is kilobytes.
pub const MAX_BYTES: usize = 16 << 20;

/// Longer macros refuse the file before its model is built (SHORT-PARSE-1): playback runs every
/// step on the main thread inside one undo group.
pub const MAX_MACRO_STEPS: usize = 100_000;

/// `menuItemStrLenMax - 1` (`WinControls/shortcut/shortcut.h:26`): `Shortcut::setName` keeps this
/// many bytes of a name (`lstrcpynA`, `shortcut.cpp:315`).
const NAME_BYTES: usize = 127;

/// `SCI_REPLACESEL` and `SCI_NEWLINE` (`scintilla/include/Scintilla.h`).
const SCI_REPLACESEL: i32 = 2170;
const SCI_NEWLINE: i32 = 2329;

/// A default command's key the file changes (SHORT-CMD-1): the row of `winKeyDefs` with this
/// command id and `nth`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommandKey {
    pub command: u32,
    pub nth: u8,
    pub key: KeyCombo,
}

/// One `recordedMacroStep` (`WinControls/shortcut/shortcut.h:283-297`). `wparam` and `lparam` are
/// `uptr_t`: read as `int` and widened, so `-1` is written back as 18446744073709551615
/// (`Parameters.cpp:4104-4106`, `4757-4758`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MacroStep {
    pub kind: i32,
    pub message: i32,
    pub wparam: u64,
    pub lparam: u64,
    pub sparam: String,
}

impl MacroStep {
    /// `recordedMacroStep(SCI_NEWLINE, 0, 0, nullptr, 0)` (`Parameters.cpp:4133`).
    fn newline() -> Self {
        Self {
            kind: 0,
            message: SCI_NEWLINE,
            wparam: 0,
            lparam: 0,
            sparam: String::new(),
        }
    }

    fn is_cr(&self) -> bool {
        self.message == SCI_REPLACESEL && self.sparam == "\r"
    }
}

/// A `Macro` (SHORT-MACRO-1). `name` is the menu name, `&` included; `folder` is `FolderName`,
/// empty for none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Macro {
    pub name: String,
    pub key: KeyCombo,
    pub folder: String,
    pub steps: Vec<MacroStep>,
}

/// A Run command, `UserDefinedCommands/Command` (SHORT-RUN-1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserCommand {
    pub name: String,
    pub key: KeyCombo,
    pub folder: String,
    pub command: String,
}

/// A Scintilla command's keys the file changes (SHORT-SCI-1); `keys[0]` is the main key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScintillaKey {
    pub message: u32,
    pub menu_command: u32,
    pub keys: Vec<KeyCombo>,
}

/// A `PluginCommands/PluginCommand` (SHORT-PLUGIN-1): the key of one plugin menu command.
/// `module` names the plugin: Notepad++ takes the first loaded command whose module name starts
/// with it, case aside, and has `internal_id`, the item's index in its plugin's menu with
/// separators counted (`feedPluginCustomizedCmds`, `Parameters.cpp:4203-4234`;
/// `PluginsManager.cpp:580-603`). Tessera's module name is the plugin's folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginKey {
    pub module: String,
    pub internal_id: u32,
    pub key: KeyCombo,
}

impl PluginKey {
    /// Whether this entry is the key of item `internal_id` of the plugin in `folder`.
    pub fn matches(&self, folder: &str, internal_id: u32) -> bool {
        self.internal_id == internal_id
            && folder
                .get(..self.module.len())
                .is_some_and(|start| start.eq_ignore_ascii_case(&self.module))
    }
}

/// What Notepad++ reads from the file, in the order its writer writes it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shortcuts {
    /// `_customizedShortcuts`: one entry per changed default row, in the order first read.
    pub commands: Vec<CommandKey>,
    pub macros: Vec<Macro>,
    pub user_commands: Vec<UserCommand>,
    /// `_pluginCustomizedCmds`: every `PluginCommand` with a module, an id and a key, in file
    /// order, whether or not its plugin runs.
    pub plugin_keys: Vec<PluginKey>,
    /// `_scintillaModifiedKeyIndices`: one entry per changed Scintilla command.
    pub scintilla_keys: Vec<ScintillaKey>,
}

/// A parsed `shortcuts.xml`: the model, the tree it came from and its bytes.
#[derive(Clone, Debug)]
pub struct ShortcutsFile {
    pub shortcuts: Shortcuts,
    loaded: Shortcuts,
    tree: Tree,
    root: usize,
    bytes: Vec<u8>,
    /// `InternalCommands/Shortcut` elements whose id has no default row: kept and written after
    /// the known ones (Tessera deviation; Notepad++ drops them on its next write).
    unknown_commands: Vec<usize>,
    /// The `PluginCommand` elements read into [`Shortcuts::plugin_keys`], each with its entry: an
    /// entry still as read is written back as its element was.
    plugin_nodes: Vec<(PluginKey, usize)>,
    /// The `PluginCommand` elements with no module, id or key, kept as read (SHORT-PLUGIN-1,
    /// Tessera deviation).
    plugin_commands: Vec<usize>,
}

impl ShortcutsFile {
    /// The file `bytes` hold, read as `loadFileShortcut` and the five feeders read it.
    ///
    /// Refused, so that the caller runs on the defaults and never writes the file back
    /// (SHORT-PARSE-1): more than [`MAX_BYTES`], XML the reader does not take, no
    /// `<NotepadPlus>` root, or a macro of more than [`MAX_MACRO_STEPS`] steps.
    pub fn parse(bytes: &[u8]) -> Result<Self, FormatError> {
        if bytes.len() > MAX_BYTES {
            return Err(FormatError::TooLarge(bytes.len()));
        }
        let tree = Tree::parse_shortcuts(bytes, Limits::FORMATS)?;
        let root = tree
            .root_element("NotepadPlus")
            .ok_or(FormatError::WrongRoot)?;
        if let Some(macros) = tree.first_child_named(root, "Macros") {
            for (index, element) in tree.children_named(macros, "Macro").enumerate() {
                if tree.children_named(element, "Action").count() > MAX_MACRO_STEPS {
                    return Err(FormatError::MacroTooLong(index));
                }
            }
        }
        let mut file = Self {
            shortcuts: Shortcuts::default(),
            loaded: Shortcuts::default(),
            tree,
            root,
            bytes: bytes.to_vec(),
            unknown_commands: Vec::new(),
            plugin_nodes: Vec::new(),
            plugin_commands: Vec::new(),
        };
        file.feed_commands();
        file.feed_macros();
        file.feed_user_commands();
        file.feed_plugin_commands();
        file.feed_scintilla_keys();
        file.loaded = file.shortcuts.clone();
        Ok(file)
    }

    /// The shipped file, `SHORTCUT_XML_CONTENT` (SHORT-LOC-1).
    pub fn shipped() -> Self {
        Self::parse(SHIPPED_FILE.as_bytes()).expect("the shipped shortcuts.xml parses")
    }

    /// The bytes the file was read from.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// The bytes to write, or `None` when [`ShortcutsFile::shortcuts`] is as read
    /// (`_isAnyShortcutModified`, `Parameters.cpp:5018`). An error as [`ShortcutsFile::written`].
    pub fn changed_bytes(&self) -> Result<Option<Vec<u8>>, FormatError> {
        if self.shortcuts == self.loaded {
            return Ok(None);
        }
        self.written().map(Some)
    }

    /// `writeShortcuts` (`Parameters.cpp:5025-5090`) and `saveFileShortcut` (`NppXml.h:67-86`):
    /// each section is deleted and appended again at the end of `<NotepadPlus>`, so comments and
    /// unknown elements outside the five sections stay where they were and come before them.
    ///
    /// Output [`ShortcutsFile::parse`] would refuse is refused with the error it would give, so
    /// the caller keeps the file it has: the writer spells out attributes a compact file leaves
    /// out, so an accepted file can grow past the reader's caps (SHORT-WRITE-1). Whatever this
    /// returns reads back.
    pub fn written(&self) -> Result<Vec<u8>, FormatError> {
        let bytes = self.unchecked_bytes();
        Self::parse(&bytes)?;
        Ok(bytes)
    }

    fn unchecked_bytes(&self) -> Vec<u8> {
        let mut tree = self.tree.clone();
        let root = self.root;
        // The section is made again, but keeps the namespace declarations it was read with, so
        // a carried entry whose prefix the old section declared still reads back (M4's carried
        // XML does the same, 02-formats/shortcuts.md SHORT-WRITE-1).
        let section = |tree: &mut Tree, name: &str| {
            let mut declarations = Vec::new();
            if let Some(old) = tree.first_child_named(root, name) {
                declarations = tree
                    .attributes(old)
                    .iter()
                    .filter(|(attribute, _)| {
                        attribute == "xmlns" || attribute.starts_with("xmlns:")
                    })
                    .cloned()
                    .collect();
                tree.remove_child(Some(root), old);
            }
            let element = tree.append_element(Some(root), name);
            for (attribute, value) in &declarations {
                tree.set_attribute(element, attribute, value);
            }
            element
        };
        let bool_attribute = |tree: &mut Tree, element: usize, name: &str, value: bool| {
            tree.set_attribute(element, name, if value { "yes" } else { "no" });
        };
        let key_attributes = |tree: &mut Tree, element: usize, key: KeyCombo| {
            bool_attribute(tree, element, "Ctrl", key.ctrl);
            bool_attribute(tree, element, "Alt", key.alt);
            bool_attribute(tree, element, "Shift", key.shift);
            tree.set_attribute(element, "Key", &key.key.to_string());
        };

        let commands = section(&mut tree, "InternalCommands");
        for command in &self.shortcuts.commands {
            let element = tree.append_element(Some(commands), "Shortcut");
            tree.set_attribute(element, "id", &command.command.to_string());
            key_attributes(&mut tree, element, command.key);
            if command.nth != 0 {
                tree.set_attribute(element, "nth", &command.nth.to_string());
            }
        }
        for &unknown in &self.unknown_commands {
            tree.append_copy(commands, &self.tree, unknown);
        }

        let macros = section(&mut tree, "Macros");
        for item in &self.shortcuts.macros {
            let element = tree.append_element(Some(macros), "Macro");
            tree.set_attribute(element, "name", name(&item.name));
            key_attributes(&mut tree, element, item.key);
            if !item.folder.is_empty() {
                tree.set_attribute(element, "FolderName", &item.folder);
            }
            for step in &item.steps {
                let action = tree.append_element(Some(element), "Action");
                tree.set_attribute(action, "type", &step.kind.to_string());
                tree.set_attribute(action, "message", &step.message.to_string());
                tree.set_attribute(action, "wParam", &step.wparam.to_string());
                tree.set_attribute(action, "lParam", &step.lparam.to_string());
                tree.set_attribute(action, "sParam", &step.sparam);
            }
        }

        let user_commands = section(&mut tree, "UserDefinedCommands");
        for command in &self.shortcuts.user_commands {
            let element = tree.append_element(Some(user_commands), "Command");
            tree.set_attribute(element, "name", name(&command.name));
            key_attributes(&mut tree, element, command.key);
            tree.append_text(element, &command.command);
            // After the text: `insertUserCmd` sets it last (`Parameters.cpp:4776-4780`).
            if !command.folder.is_empty() {
                tree.set_attribute(element, "FolderName", &command.folder);
            }
        }

        let plugins = section(&mut tree, "PluginCommands");
        for plugin in &self.shortcuts.plugin_keys {
            if let Some((_, node)) = self.plugin_nodes.iter().find(|(read, _)| read == plugin) {
                tree.append_copy(plugins, &self.tree, *node);
                continue;
            }
            // `insertPluginCmd` (`Parameters.cpp:4784-4795`).
            let element = tree.append_element(Some(plugins), "PluginCommand");
            tree.set_attribute(element, "moduleName", &plugin.module);
            tree.set_attribute(element, "internalID", &plugin.internal_id.to_string());
            key_attributes(&mut tree, element, plugin.key);
        }
        for &plugin in &self.plugin_commands {
            tree.append_copy(plugins, &self.tree, plugin);
        }

        let scintilla = section(&mut tree, "ScintillaKeys");
        for command in &self.shortcuts.scintilla_keys {
            let element = tree.append_element(Some(scintilla), "ScintKey");
            tree.set_attribute(element, "ScintID", &command.message.to_string());
            tree.set_attribute(element, "menuCmdID", &command.menu_command.to_string());
            let mut keys = command.keys.iter().copied();
            key_attributes(&mut tree, element, keys.next().unwrap_or(NO_KEY));
            for key in keys {
                let next = tree.append_element(Some(element), "NextKey");
                key_attributes(&mut tree, next, key);
            }
        }
        tree.to_bytes()
    }

    fn section(&self, name: &str) -> Option<usize> {
        self.tree.first_child_named(self.root, name)
    }

    /// `getShortcuts` (`Parameters.cpp:4327-4348`): `None` without a `Key`.
    fn key(&self, element: usize) -> Option<KeyCombo> {
        let key = self.tree.int_attribute(element, "Key", -1);
        (key != -1).then(|| KeyCombo {
            ctrl: self.bool_attribute(element, "Ctrl"),
            alt: self.bool_attribute(element, "Alt"),
            shift: self.bool_attribute(element, "Shift"),
            // `static_cast<unsigned char>` (`Parameters.cpp:4347`).
            key: key as u8,
        })
    }

    /// `getBoolAttribute(elem, name)` (`Parameters.cpp:719-730`): `yes`, `no`, else false.
    fn bool_attribute(&self, element: usize, name: &str) -> bool {
        self.tree.attribute(element, name) == Some("yes")
    }

    fn string_attribute(&self, element: usize, name: &str) -> String {
        self.tree.attribute(element, name).unwrap_or("").to_owned()
    }

    /// `feedShortcut` with `getInternalCommandShortcuts` (`Parameters.cpp:4042-4069`,
    /// 4297-4325).
    fn feed_commands(&mut self) {
        let Some(section) = self.section("InternalCommands") else {
            return;
        };
        let elements: Vec<usize> = self.tree.children_named(section, "Shortcut").collect();
        for element in elements {
            let id = self.tree.int_attribute(element, "id", -1);
            if id <= 0 {
                continue;
            }
            let Some(key) = self.key(element) else {
                continue;
            };
            let nth = self.tree.int_attribute(element, "nth", -1);
            // The first row with the id, or with `nth="1"` the first such row whose `nth` is 1.
            let row = DEFAULT_SHORTCUTS.iter().find(|row| {
                i64::from(row.command.value) == i64::from(id) && (nth != 1 || row.nth == 1)
            });
            let Some(row) = row else {
                self.unknown_commands.push(element);
                continue;
            };
            let entry = CommandKey {
                command: row.command.value,
                nth: row.nth,
                key,
            };
            // `addUserModifiedIndex` keeps a row's first place (`Parameters.cpp:9144-9151`).
            match self
                .shortcuts
                .commands
                .iter_mut()
                .find(|c| c.command == entry.command && c.nth == entry.nth)
            {
                Some(existing) => existing.key = key,
                None => self.shortcuts.commands.push(entry),
            }
        }
    }

    /// `feedMacros` and `getActions` (`Parameters.cpp:4071-4173`).
    fn feed_macros(&mut self) {
        let Some(section) = self.section("Macros") else {
            return;
        };
        let elements: Vec<usize> = self.tree.children_named(section, "Macro").collect();
        for element in elements {
            let Some(key) = self.key(element) else {
                continue;
            };
            let mut steps: Vec<MacroStep> = Vec::new();
            let actions: Vec<usize> = self.tree.children_named(element, "Action").collect();
            for action in actions {
                let kind = self.tree.int_attribute(action, "type", 4);
                if kind > 3 {
                    continue;
                }
                let widen = |value: i32| i64::from(value) as u64;
                let step = MacroStep {
                    kind,
                    message: self.tree.int_attribute(action, "message", 0),
                    wparam: widen(self.tree.int_attribute(action, "wParam", 0)),
                    lparam: widen(self.tree.int_attribute(action, "lParam", 0)),
                    sparam: self.string_attribute(action, "sParam"),
                };
                // The line-end normalization of 4108-4166.
                let previous_cr = steps.last().is_some_and(MacroStep::is_cr);
                let is_cr = step.sparam == "\r";
                if step.message == SCI_REPLACESEL
                    && (is_cr || step.sparam == "\r\n" || step.sparam == "\n")
                {
                    if previous_cr {
                        if is_cr {
                            *steps.last_mut().expect("a previous step") = MacroStep::newline();
                        } else {
                            steps.pop();
                        }
                    }
                    steps.push(if is_cr { step } else { MacroStep::newline() });
                } else {
                    if previous_cr {
                        *steps.last_mut().expect("a previous step") = MacroStep::newline();
                    }
                    steps.push(step);
                }
            }
            if let Some(last) = steps.last_mut()
                && last.is_cr()
            {
                *last = MacroStep::newline();
            }
            self.shortcuts.macros.push(Macro {
                name: name(&self.string_attribute(element, "name")).to_owned(),
                key,
                folder: self.string_attribute(element, "FolderName"),
                steps,
            });
        }
    }

    /// `feedUserCmds` (`Parameters.cpp:4175-4201`): the value of the first child, of any kind.
    fn feed_user_commands(&mut self) {
        let Some(section) = self.section("UserDefinedCommands") else {
            return;
        };
        let elements: Vec<usize> = self.tree.children_named(section, "Command").collect();
        for element in elements {
            let Some(key) = self.key(element) else {
                continue;
            };
            let Some(command) = self.tree.first_child_value(element) else {
                continue;
            };
            let command = command.to_owned();
            self.shortcuts.user_commands.push(UserCommand {
                name: name(&self.string_attribute(element, "name")).to_owned(),
                key,
                folder: self.string_attribute(element, "FolderName"),
                command,
            });
        }
    }

    /// `feedPluginCustomizedCmds` (`Parameters.cpp:4203-4234`) for every `PluginCommand`, its
    /// plugin running or not; one without a module, an id or a key is kept as read
    /// (SHORT-PLUGIN-1).
    fn feed_plugin_commands(&mut self) {
        let Some(section) = self.section("PluginCommands") else {
            return;
        };
        let elements: Vec<usize> = self.tree.children_named(section, "PluginCommand").collect();
        for element in elements {
            let module = self
                .tree
                .attribute(element, "moduleName")
                .map(str::to_owned);
            let internal_id =
                u32::try_from(self.tree.int_attribute(element, "internalID", -1)).ok();
            match (module, internal_id, self.key(element)) {
                (Some(module), Some(internal_id), Some(key)) => {
                    let entry = PluginKey {
                        module,
                        internal_id,
                        key,
                    };
                    self.shortcuts.plugin_keys.push(entry.clone());
                    self.plugin_nodes.push((entry, element));
                }
                _ => self.plugin_commands.push(element),
            }
        }
    }

    /// `feedScintKeys` (`Parameters.cpp:4236-4294`) with `ScintillaKeyMap`'s `clearDups`,
    /// `setKeyComboByIndex` and `addKeyCombo` (`shortcut.h:228-231`, `shortcut.cpp:377-414`).
    fn feed_scintilla_keys(&mut self) {
        let Some(section) = self.section("ScintillaKeys") else {
            return;
        };
        let elements: Vec<usize> = self.tree.children_named(section, "ScintKey").collect();
        for element in elements {
            let message = self.tree.int_attribute(element, "ScintID", -1);
            if message == -1 {
                continue;
            }
            let menu_command = self.tree.int_attribute(element, "menuCmdID", -1);
            if menu_command == -1 {
                continue;
            }
            // `unsigned long` and `int` comparisons (4256).
            let Some(default) = SCINTILLA_COMMANDS.iter().find(|command| {
                command.message == message as u32 && command.menu_command as i32 == menu_command
            }) else {
                continue;
            };
            let index = match self.shortcuts.scintilla_keys.iter().position(|k| {
                k.message == default.message && k.menu_command == default.menu_command
            }) {
                Some(index) => index,
                None => {
                    self.shortcuts.scintilla_keys.push(ScintillaKey {
                        message: default.message,
                        menu_command: default.menu_command,
                        keys: default.keys.to_vec(),
                    });
                    self.shortcuts.scintilla_keys.len() - 1
                }
            };
            let main = self.key(element);
            let next: Vec<KeyCombo> = self
                .tree
                .children_named(element, "NextKey")
                .filter_map(|next| {
                    let flag = |name| self.tree.attribute(next, name).map(|v| v == "yes");
                    let (ctrl, alt, shift) = (flag("Ctrl")?, flag("Alt")?, flag("Shift")?);
                    let key = self.tree.int_attribute(next, "Key", -1);
                    (key != -1).then_some(KeyCombo {
                        ctrl,
                        alt,
                        shift,
                        key: key as u8,
                    })
                })
                .collect();
            let keys = &mut self.shortcuts.scintilla_keys[index].keys;
            // `clearDups` keeps the first combo. It leaves `_size` as it was, so Notepad++'s later
            // `addKeyCombo` scans past the vector; Tessera keeps the two in step (deviation).
            keys.truncate(1);
            if let Some(main) = main {
                keys[0] = main;
            }
            for combo in next {
                if combo.key == 0 {
                    continue;
                }
                if keys[0].key == 0 {
                    keys[0] = combo;
                } else if !keys.contains(&combo) {
                    keys.push(combo);
                }
            }
        }
    }
}

const NO_KEY: KeyCombo = KeyCombo {
    ctrl: false,
    alt: false,
    shift: false,
    key: 0,
};

/// `Shortcut::setName`'s copy of the menu name, at most [`NAME_BYTES`] bytes
/// (`shortcut.cpp:315`). `lstrcpynA` may cut a character in two; Tessera cuts before it
/// (deviation).
fn name(value: &str) -> &str {
    if value.len() <= NAME_BYTES {
        return value;
    }
    let mut end = NAME_BYTES;
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    &value[..end]
}

/// `computeHMAC` (`MISC/hmac/hmac.h:11-58`): HMAC-SHA256 of the file's bytes, lowercase hex, as
/// `config.xml`'s `shortcutsXmlHMAC` holds it (SHORT-TRUST-1). Tessera's key is its Keychain
/// item's 32 bytes, where Notepad++'s is the Windows `MachineGuid` (ADR 0019).
pub fn hmac(key: &[u8], bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    const BLOCK: usize = 64;
    let mut block = [0u8; BLOCK];
    if key.len() > BLOCK {
        block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let pad = |byte: u8| block.map(|b| b ^ byte);
    let inner = Sha256::new()
        .chain_update(pad(0x36))
        .chain_update(bytes)
        .finalize();
    let outer = Sha256::new()
        .chain_update(pad(0x5c))
        .chain_update(inner)
        .finalize();
    outer.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// MACRO-SAVE-1: a recorded macro appended as `addCurrentMacro` appends it
    /// (`Notepad_plus.cpp:5952-5991`) is written after the shipped ones and reads back the same,
    /// with id `ID_MACRO + n`.
    #[test]
    fn saved_macro_round_trips() {
        use crate::macros::{Step, from_file, to_file};
        let recorded = vec![
            Step::Text {
                message: 2170,
                wparam: 0,
                text: "a\"<&>".into(),
            },
            Step::Command(42024),
            Step::Message {
                message: 2300,
                wparam: 0,
                lparam: 0,
            },
        ];
        let mut file = ShortcutsFile::shipped();
        let before = file.shortcuts.macros.len();
        file.shortcuts.macros.push(Macro {
            name: "My macro".into(),
            key: combo(true, true, false, b'M'),
            folder: String::new(),
            steps: recorded.iter().map(to_file).collect(),
        });
        let bytes = file.changed_bytes().expect("written").expect("changed");
        let read = ShortcutsFile::parse(&bytes).expect("reads back");
        let saved = &read.shortcuts.macros[before];
        assert_eq!(saved.name, "My macro");
        assert_eq!(saved.key, combo(true, true, false, b'M'));
        assert_eq!(
            saved.steps.iter().map(from_file).collect::<Vec<_>>(),
            recorded
        );
        assert_eq!(
            crate::shortcuts::macro_command(before).value,
            20000 + before as u32
        );
    }

    /// RFC 4231 test cases 1, 2 and 6 (a key longer than the block).
    #[test]
    fn hmac_matches_rfc_4231() {
        assert_eq!(
            hmac(&[0x0b; 20], b"Hi There"),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
        assert_eq!(
            hmac(b"Jefe", b"what do ya want for nothing?"),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
        assert_eq!(
            hmac(
                &[0xaa; 131],
                b"Test Using Larger Than Block-Size Key - Hash Key First"
            ),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
    }

    const fn combo(ctrl: bool, alt: bool, shift: bool, key: u8) -> KeyCombo {
        KeyCombo {
            ctrl,
            alt,
            shift,
            key,
        }
    }

    fn written(file: &ShortcutsFile) -> String {
        String::from_utf8(file.written().expect("written")).expect("UTF-8")
    }

    /// SHORT-F-RT. Loaded and not changed, the shipped file is not rewritten. Changed, it is
    /// written as `writeShortcuts` writes it: the expected bytes below follow `node_output` with a
    /// four-space indent, the root's comment before the five appended sections, the comments
    /// inside them gone, and CR LF line ends (`pugixml.cpp:4360-4451`, `Parameters.cpp:5025-5090`).
    /// Unverified against a file Notepad++ saved until SHORT-F-RT2 exists.
    #[test]
    fn shipped_file_round_trips_byte_exact() {
        let mut file = ShortcutsFile::shipped();
        assert_eq!(file.bytes(), SHIPPED_FILE.as_bytes());
        assert_eq!(
            file.changed_bytes(),
            Ok(None),
            "an unchanged file is not rewritten"
        );
        assert!(file.shortcuts.commands.is_empty());
        assert_eq!(
            file.shortcuts.macros,
            vec![Macro {
                name: "Trim Trailing Space and Save".into(),
                key: combo(false, true, true, 83),
                folder: String::new(),
                steps: [42024, 41006]
                    .map(|command| MacroStep {
                        kind: 2,
                        message: 0,
                        wparam: command,
                        lparam: 0,
                        sparam: String::new(),
                    })
                    .to_vec(),
            }]
        );
        let names: Vec<&str> = file
            .shortcuts
            .user_commands
            .iter()
            .map(|c| c.name.as_str())
            .collect();
        assert_eq!(
            names,
            [
                "Get PHP help",
                "Wikipedia Search",
                "Open selected file path in new instance"
            ]
        );
        assert_eq!(
            file.shortcuts.user_commands[2].command,
            "$(NPP_FULL_FILE_PATH) $(CURRENT_WORD) -nosession -multiInst"
        );

        file.shortcuts.commands.push(CommandKey {
            command: 41001,
            nth: 0,
            key: combo(true, false, true, 78),
        });
        let expected = concat!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\r\n",
            "<NotepadPlus>\r\n",
            "    <!--\r\n",
            "\tYou can organize you Macro menu & Run menu by adding the attribute 'FolderName=\"My sub-menu name\"' to any Macro or Command node.\r\n",
            "\tThis will place the corresponding node within a \"My sub-menu name\" sub-menu in the appropriate menu. Please consider the following examples:\r\n",
            "\t-->\r\n",
            "    <InternalCommands>\r\n",
            "        <Shortcut id=\"41001\" Ctrl=\"yes\" Alt=\"no\" Shift=\"yes\" Key=\"78\" />\r\n",
            "    </InternalCommands>\r\n",
            "    <Macros>\r\n",
            "        <Macro name=\"Trim Trailing Space and Save\" Ctrl=\"no\" Alt=\"yes\" Shift=\"yes\" Key=\"83\">\r\n",
            "            <Action type=\"2\" message=\"0\" wParam=\"42024\" lParam=\"0\" sParam=\"\" />\r\n",
            "            <Action type=\"2\" message=\"0\" wParam=\"41006\" lParam=\"0\" sParam=\"\" />\r\n",
            "        </Macro>\r\n",
            "    </Macros>\r\n",
            "    <UserDefinedCommands>\r\n",
            "        <Command name=\"Get PHP help\" Ctrl=\"no\" Alt=\"yes\" Shift=\"no\" Key=\"112\">https://www.php.net/$(CURRENT_WORD)</Command>\r\n",
            "        <Command name=\"Wikipedia Search\" Ctrl=\"no\" Alt=\"yes\" Shift=\"no\" Key=\"114\">https://en.wikipedia.org/wiki/Special:Search?search=$(CURRENT_WORD)</Command>\r\n",
            "        <Command name=\"Open selected file path in new instance\" Ctrl=\"no\" Alt=\"yes\" Shift=\"no\" Key=\"117\">$(NPP_FULL_FILE_PATH) $(CURRENT_WORD) -nosession -multiInst</Command>\r\n",
            "    </UserDefinedCommands>\r\n",
            "    <PluginCommands />\r\n",
            "    <ScintillaKeys />\r\n",
            "</NotepadPlus>\r\n",
        );
        let bytes = file
            .changed_bytes()
            .expect("within the caps")
            .expect("a changed file is written");
        assert_eq!(String::from_utf8(bytes.clone()).expect("UTF-8"), expected);

        // What Tessera wrote reads back to the same model and writes the same bytes.
        let again = ShortcutsFile::parse(&bytes).expect("parses");
        assert_eq!(again.shortcuts, file.shortcuts);
        assert_eq!(again.changed_bytes(), Ok(None));
        assert_eq!(again.written(), Ok(bytes));
    }

    /// SHORT-PLUGIN-1 and SHORT-CMD-1's deviation: plugin commands and shortcuts for ids with no
    /// default row are written back unchanged, in order, after a change elsewhere.
    #[test]
    fn plugin_commands_survive() {
        let input = concat!(
            "<NotepadPlus>\r\n",
            "\t<InternalCommands>\r\n",
            "\t\t<Shortcut id=\"99999\" Ctrl=\"yes\" Alt=\"no\" Shift=\"no\" Key=\"70\" extra=\"kept\" />\r\n",
            "\t\t<Shortcut id=\"41001\" Ctrl=\"no\" Alt=\"yes\" Shift=\"no\" Key=\"78\" />\r\n",
            "\t</InternalCommands>\r\n",
            "\t<PluginCommands>\r\n",
            "\t\t<PluginCommand moduleName=\"NppExport.dll\" internalID=\"2\" Ctrl=\"yes\" Alt=\"no\" Shift=\"no\" Key=\"69\" />\r\n",
            "\t\t<!-- a note -->\r\n",
            "\t\t<PluginCommand moduleName=\"Other.dll\" internalID=\"0\" Ctrl=\"no\" Alt=\"yes\" Shift=\"yes\" Key=\"112\" />\r\n",
            "\t</PluginCommands>\r\n",
            "</NotepadPlus>\r\n",
        );
        let mut file = ShortcutsFile::parse(input.as_bytes()).expect("parses");
        assert_eq!(
            file.shortcuts.commands,
            [CommandKey {
                command: 41001,
                nth: 0,
                key: combo(false, true, false, 78)
            }]
        );
        file.shortcuts.commands[0].key = combo(true, true, false, 78);
        let text = String::from_utf8(file.changed_bytes().expect("written").expect("changed"))
            .expect("UTF-8");
        let expected = concat!(
            "<?xml version=\"1.0\"?>\r\n",
            "<NotepadPlus>\r\n",
            "    <InternalCommands>\r\n",
            "        <Shortcut id=\"41001\" Ctrl=\"yes\" Alt=\"yes\" Shift=\"no\" Key=\"78\" />\r\n",
            "        <Shortcut id=\"99999\" Ctrl=\"yes\" Alt=\"no\" Shift=\"no\" Key=\"70\" extra=\"kept\" />\r\n",
            "    </InternalCommands>\r\n",
            "    <Macros />\r\n",
            "    <UserDefinedCommands />\r\n",
            "    <PluginCommands>\r\n",
            "        <PluginCommand moduleName=\"NppExport.dll\" internalID=\"2\" Ctrl=\"yes\" Alt=\"no\" Shift=\"no\" Key=\"69\" />\r\n",
            "        <PluginCommand moduleName=\"Other.dll\" internalID=\"0\" Ctrl=\"no\" Alt=\"yes\" Shift=\"yes\" Key=\"112\" />\r\n",
            "    </PluginCommands>\r\n",
            "    <ScintillaKeys />\r\n",
            "</NotepadPlus>\r\n",
        );
        assert_eq!(text, expected);
    }

    /// A carried entry whose prefix the old section declared keeps that declaration: the section
    /// is made again, so its `xmlns` attributes go onto the new one, and the rewrite reads back.
    #[test]
    fn carried_entries_keep_their_section_namespaces() {
        let input = concat!(
            "<NotepadPlus>",
            "<InternalCommands xmlns:i=\"urn:i\"><Shortcut id=\"99999\" Key=\"70\" i:note=\"x\" /></InternalCommands>",
            "<PluginCommands xmlns:p=\"urn:p\" xmlns=\"urn:d\">",
            "<PluginCommand moduleName=\"A.dll\" internalID=\"1\" Key=\"69\" p:note=\"y\" />",
            "</PluginCommands>",
            "</NotepadPlus>",
        );
        let mut file = ShortcutsFile::parse(input.as_bytes()).expect("parses");
        file.shortcuts.commands.push(CommandKey {
            command: 41001,
            nth: 0,
            key: combo(true, false, false, 78),
        });
        let bytes = file.changed_bytes().expect("written").expect("changed");
        let text = String::from_utf8(bytes.clone()).expect("UTF-8");
        assert!(
            text.contains("<InternalCommands xmlns:i=\"urn:i\">"),
            "{text}"
        );
        assert!(
            text.contains("<PluginCommands xmlns:p=\"urn:p\" xmlns=\"urn:d\">"),
            "{text}"
        );
        assert!(text.contains("i:note=\"x\""), "{text}");
        assert!(text.contains("p:note=\"y\""), "{text}");
        ShortcutsFile::parse(&bytes).expect("the rewrite reads back");
    }

    /// SHORT-WRITE-1: a write whose output the reader would refuse is refused itself, with the
    /// reader's error. Compact actions (no `wParam`, `lParam`) pass the reader's caps, but the
    /// writer spells out all five attributes (`Parameters.cpp:4751-4761`), so a file can grow past
    /// 16 MiB, or past a million attributes while under 16 MiB. At the attribute boundary the
    /// largest write reads back and one step more is refused.
    #[test]
    fn a_write_past_the_readers_caps_is_refused() {
        let action = "<Action type=\"1\" message=\"2170\" sParam=\"a\"/>";
        let changed = |steps: &[usize]| {
            let macros: String = steps
                .iter()
                .map(|&n| format!("<Macro name=\"m\" Key=\"0\">{}</Macro>", action.repeat(n)))
                .collect();
            let input = format!("<NotepadPlus><Macros>{macros}</Macros></NotepadPlus>");
            let mut file = ShortcutsFile::parse(input.as_bytes()).expect("parses");
            // One Shortcut row: five attributes.
            file.shortcuts.commands.push(CommandKey {
                command: 41001,
                nth: 0,
                key: combo(true, true, false, 78),
            });
            file
        };
        // Past 16 MiB: three macros of 73,000 steps write 17.7 MB.
        assert!(matches!(
            changed(&[73_000; 3]).written(),
            Err(FormatError::TooLarge(_))
        ));
        // Under 16 MiB but past a million attributes: five per step, five per macro (name, Ctrl,
        // Alt, Shift, Key) and five for the Shortcut row, so 5 × steps + 15 for two macros.
        assert!(matches!(
            changed(&[100_000, 100_000]).changed_bytes(),
            Err(FormatError::TooManyAttributes)
        ));
        // 5 × 199,997 + 15 = 1,000,000 attributes reads back; one step more is refused.
        let largest = changed(&[100_000, 99_997]);
        let bytes = largest
            .changed_bytes()
            .expect("within the caps")
            .expect("changed");
        assert!(bytes.len() < MAX_BYTES);
        let again = ShortcutsFile::parse(&bytes).expect("reads back");
        assert_eq!(again.shortcuts, largest.shortcuts);
        assert!(matches!(
            changed(&[100_000, 99_998]).written(),
            Err(FormatError::TooManyAttributes)
        ));
    }

    /// SHORT-PARSE-1: a file Tessera will not read is refused whole, so the caller keeps it and
    /// runs on the defaults.
    #[test]
    fn malformed_and_huge_are_refused() {
        assert!(matches!(
            ShortcutsFile::parse(b"<NotepadPlus><Macros></NotepadPlus>"),
            Err(FormatError::Xml(_))
        ));
        assert_eq!(
            ShortcutsFile::parse(b"<Other />").err(),
            Some(FormatError::WrongRoot)
        );
        let mut huge = b"<NotepadPlus>".to_vec();
        huge.resize(MAX_BYTES + 1, b' ');
        assert_eq!(
            ShortcutsFile::parse(&huge).err(),
            Some(FormatError::TooLarge(MAX_BYTES + 1))
        );
        let action = "<Action type=\"1\" message=\"2170\" sParam=\"a\" />";
        let long = |steps: usize| {
            format!(
                "<NotepadPlus><Macros><Macro name=\"m\" Key=\"0\" /><Macro name=\"long\" Key=\"0\">{}</Macro></Macros></NotepadPlus>",
                action.repeat(steps)
            )
        };
        assert_eq!(
            ShortcutsFile::parse(long(MAX_MACRO_STEPS + 1).as_bytes()).err(),
            Some(FormatError::MacroTooLong(1))
        );
        let file = ShortcutsFile::parse(long(MAX_MACRO_STEPS).as_bytes()).expect("at the limit");
        assert_eq!(file.shortcuts.macros[1].steps.len(), MAX_MACRO_STEPS);
    }

    /// The feeders' rules (SHORT-PARSE-1, SHORT-CMD-1, SHORT-MACRO-1, SHORT-RUN-1, SHORT-SCI-1).
    #[test]
    fn feeders_follow_parameters_cpp() {
        let input = concat!(
            "<NotepadPlus>",
            "<InternalCommands>",
            // Skipped: no id, id 0, no Key.
            "<Shortcut Ctrl=\"yes\" Key=\"1\" />",
            "<Shortcut id=\"0\" Key=\"1\" />",
            "<Shortcut id=\"41001\" Ctrl=\"yes\" />",
            // Cut's second row (nth 1), then its first; `Key` past a byte wraps; `Ctrl="YES"` is false.
            "<Shortcut id=\"42001\" Ctrl=\"no\" Alt=\"no\" Shift=\"yes\" Key=\"46\" nth=\"1\" />",
            "<Shortcut id=\"42001\" Ctrl=\"YES\" Alt=\"yes\" Shift=\"no\" Key=\"344\" />",
            // A later element for the same row keeps its place and takes the key.
            "<Shortcut id=\"42001\" Ctrl=\"yes\" Alt=\"no\" Shift=\"no\" Key=\"78x\" nth=\"1\" />",
            "</InternalCommands>",
            "<Macros>",
            "<Macro name=\"no key\" />",
            "<Macro name=\"m\" Key=\"abc\" FolderName=\"f\">",
            "<Action message=\"2170\" sParam=\"dropped, type 4\" />",
            "<Action type=\"1\" message=\"2170\" sParam=\"&#x0D;\" />",
            "<Action type=\"1\" message=\"2170\" sParam=\"&#x0D;&#x0A;\" />",
            "<Action type=\"1\" message=\"2170\" sParam=\"&#x0D;\" />",
            "<Action type=\"0\" message=\"2300\" wParam=\"-1\" lParam=\"-2\" />",
            "<Action type=\"1\" message=\"2170\" sParam=\"&#x0D;\" />",
            "</Macro>",
            "</Macros>",
            "<UserDefinedCommands>",
            "<Command name=\"empty\" Key=\"0\" />",
            "<Command name=\"comment\" Key=\"0\"><!--c\r\nd--></Command>",
            "<Command name=\"crlf\" Key=\"0\">a\r\nb</Command>",
            "</UserDefinedCommands>",
            "<ScintillaKeys>",
            // Unknown pair: skipped. SCI_LINEDOWN (2300) has Down; a NextKey without Shift is skipped.
            "<ScintKey ScintID=\"2300\" menuCmdID=\"1\" Key=\"1\" />",
            "<ScintKey ScintID=\"2300\" menuCmdID=\"0\" Ctrl=\"yes\" Alt=\"no\" Shift=\"no\" Key=\"74\">",
            "<NextKey Ctrl=\"no\" Alt=\"no\" Shift=\"no\" Key=\"40\" />",
            "<NextKey Ctrl=\"no\" Alt=\"no\" Key=\"41\" />",
            "<NextKey Ctrl=\"yes\" Alt=\"no\" Shift=\"no\" Key=\"74\" />",
            "</ScintKey>",
            "</ScintillaKeys>",
            "</NotepadPlus>",
        );
        let file = ShortcutsFile::parse(input.as_bytes()).expect("parses");
        assert_eq!(
            file.shortcuts.commands,
            [
                CommandKey {
                    command: 42001,
                    nth: 1,
                    key: combo(true, false, false, 78)
                },
                CommandKey {
                    command: 42001,
                    nth: 0,
                    key: combo(false, true, false, 88)
                },
            ]
        );
        assert!(file.unknown_commands.is_empty());

        let [item] = file.shortcuts.macros.as_slice() else {
            panic!("one macro: {:?}", file.shortcuts.macros);
        };
        assert_eq!(
            (item.name.as_str(), item.key, item.folder.as_str()),
            ("m", combo(false, false, false, 0), "f")
        );
        let messages: Vec<(i32, &str)> = item
            .steps
            .iter()
            .map(|s| (s.message, s.sparam.as_str()))
            .collect();
        // CR then CR LF is one newline; a CR before another step, or last, becomes a newline.
        assert_eq!(messages, [(2329, ""), (2329, ""), (2300, ""), (2329, "")]);
        assert_eq!(
            (item.steps[2].wparam, item.steps[2].lparam),
            (u64::MAX, u64::MAX - 1)
        );

        let commands: Vec<(&str, &str)> = file
            .shortcuts
            .user_commands
            .iter()
            .map(|c| (c.name.as_str(), c.command.as_str()))
            .collect();
        // No child: skipped. A comment child's text is the command; line ends are kept.
        assert_eq!(commands, [("comment", "c\r\nd"), ("crlf", "a\r\nb")]);

        let down = &file.shortcuts.scintilla_keys;
        assert_eq!(down.len(), 1);
        assert_eq!(
            down[0].keys,
            [
                combo(true, false, false, 74),
                combo(false, false, false, 40)
            ]
        );

        // Written as Notepad++ writes: wParam widened, a CR as `&#x0D;`, a CR LF in text as
        // CR CR LF (text mode), and the comment's line ends normalized.
        let text = written(&file);
        assert!(
            text.contains("<Action type=\"0\" message=\"2300\" wParam=\"18446744073709551615\" lParam=\"18446744073709551614\" sParam=\"\" />"),
            "{text}"
        );
        assert!(text.contains("<Command name=\"crlf\" Ctrl=\"no\" Alt=\"no\" Shift=\"no\" Key=\"0\">a\r\r\nb</Command>"), "{text}");
        assert!(
            text.contains(
                "<Macro name=\"m\" Ctrl=\"no\" Alt=\"no\" Shift=\"no\" Key=\"0\" FolderName=\"f\">"
            ),
            "{text}"
        );
        assert!(
            text.contains("<ScintKey ScintID=\"2300\" menuCmdID=\"0\" Ctrl=\"yes\" Alt=\"no\" Shift=\"no\" Key=\"74\">\r\n            <NextKey Ctrl=\"no\" Alt=\"no\" Shift=\"no\" Key=\"40\" />"),
            "{text}"
        );
        // An sParam CR is written in hexadecimal.
        let mut cr = file.clone();
        cr.shortcuts.macros[0].steps[0].sparam = "\r\t".into();
        assert!(written(&cr).contains("sParam=\"&#x0D;&#x09;\""));
    }

    /// A name is cut to 127 bytes at a character boundary.
    #[test]
    fn long_names_are_cut_as_set_name_cuts() {
        let long = "é".repeat(100);
        assert_eq!(name(&long).len(), 126);
        assert_eq!(name("short"), "short");
    }

    /// SHORT-PLUGIN-1: a `PluginCommand` with a module, an id and a key is read into the model;
    /// one still as read is written back as its element was, a changed or new one as
    /// `insertPluginCmd` writes it (`Parameters.cpp:4784-4795`), and one with no key is kept.
    #[test]
    fn plugin_keys_are_read_and_written() {
        let input = concat!(
            "<NotepadPlus>\r\n",
            "\t<PluginCommands>\r\n",
            "\t\t<PluginCommand moduleName=\"Kept.dll\" internalID=\"1\" Ctrl=\"yes\" Alt=\"no\" Shift=\"no\" Key=\"69\" extra=\"x\" />\r\n",
            "\t\t<PluginCommand moduleName=\"upper\" internalID=\"0\" Ctrl=\"yes\" Alt=\"no\" Shift=\"yes\" Key=\"74\" />\r\n",
            "\t\t<PluginCommand moduleName=\"NoKey.dll\" internalID=\"3\" />\r\n",
            "\t</PluginCommands>\r\n",
            "</NotepadPlus>\r\n",
        );
        let mut file = ShortcutsFile::parse(input.as_bytes()).expect("parses");
        assert_eq!(
            file.shortcuts.plugin_keys,
            [
                PluginKey {
                    module: "Kept.dll".into(),
                    internal_id: 1,
                    key: combo(true, false, false, 69)
                },
                PluginKey {
                    module: "upper".into(),
                    internal_id: 0,
                    key: combo(true, false, true, 74)
                },
            ]
        );
        assert_eq!(file.changed_bytes(), Ok(None));
        file.shortcuts.plugin_keys[1].key = combo(true, true, false, 75);
        file.shortcuts.plugin_keys.push(PluginKey {
            module: "other".into(),
            internal_id: 2,
            key: combo(false, false, false, 0),
        });
        let text = String::from_utf8(file.changed_bytes().expect("written").expect("changed"))
            .expect("UTF-8");
        for element in [
            "<PluginCommand moduleName=\"Kept.dll\" internalID=\"1\" Ctrl=\"yes\" Alt=\"no\" Shift=\"no\" Key=\"69\" extra=\"x\" />",
            "<PluginCommand moduleName=\"upper\" internalID=\"0\" Ctrl=\"yes\" Alt=\"yes\" Shift=\"no\" Key=\"75\" />",
            "<PluginCommand moduleName=\"other\" internalID=\"2\" Ctrl=\"no\" Alt=\"no\" Shift=\"no\" Key=\"0\" />",
            "<PluginCommand moduleName=\"NoKey.dll\" internalID=\"3\" />",
        ] {
            assert!(text.contains(element), "{element} in {text}");
        }
        let again = ShortcutsFile::parse(text.as_bytes()).expect("parses");
        assert_eq!(again.shortcuts.plugin_keys, file.shortcuts.plugin_keys);
    }
}
