//! Notepad++'s default shortcuts and macro-recordable commands as data, generated from v8.9.9
//! by `tools/gen_shortcuts.py` (docs/spec/02-formats/shortcuts.md, SHORT-DEF-1 and SHORT-DEF-2;
//! docs/spec/06-commands.md, CMD-REC-1).

use crate::menu::CommandId;

/// A Notepad++ key: Windows' Ctrl, Alt and Shift and a virtual-key code, 0 for no key
/// (`WinControls/shortcut/shortcut.h:61-66`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct KeyCombo {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub key: u8,
}

/// One row of `winKeyDefs` (`Parameters.cpp:103`). `nth` is 1 for the second row of a command,
/// as `initMenuKeys` sets it (`Parameters.cpp:2979-2988`); `name` is the row's special name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DefaultShortcut {
    pub command: CommandId,
    pub key: KeyCombo,
    pub nth: u8,
    pub name: Option<&'static str>,
}

/// One Scintilla command of `scintKeyDefs` (`Parameters.cpp:535`), its consecutive rows merged as
/// `initScintillaKeys` merges them (`Parameters.cpp:2990-3013`). `keys[0]` has key 0 when the
/// command has no key; `menu_command` is the Notepad++ command it is redirected through, or 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScintillaCommand {
    pub name: &'static str,
    pub message: u32,
    pub menu_command: u32,
    pub keys: &'static [KeyCombo],
}

/// Which section of the shipped `shortcuts.xml` an entry comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShippedKind {
    Macro,
    RunCommand,
}

/// A macro or Run command of the shipped `shortcuts.xml` (`SHORTCUT_XML_CONTENT`,
/// `MISC/Common/NppConstants.h:408`), with its key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShippedShortcut {
    pub kind: ShippedKind,
    pub name: &'static str,
    pub key: KeyCombo,
}

/// `ID_MACRO` and `ID_USER_CMD` (`resource.h:433`, 445): a saved macro's command id is
/// `ID_MACRO` plus its position in `shortcuts.xml`, a Run command's `ID_USER_CMD` plus its
/// position (SHORT-MACRO-1, SHORT-RUN-1).
pub const ID_MACRO: u32 = 20000;
pub const ID_USER_CMD: u32 = 21000;

/// The command of the saved macro at `index`.
pub fn macro_command(index: usize) -> CommandId {
    CommandId {
        name: "ID_MACRO",
        value: ID_MACRO + index as u32,
    }
}

/// The command of the Run command at `index`.
pub fn user_command(index: usize) -> CommandId {
    CommandId {
        name: "ID_USER_CMD",
        value: ID_USER_CMD + index as u32,
    }
}

pub use crate::shortcut_table::{
    DEFAULT_SHORTCUTS, RECORDABLE_COMMANDS, SCINTILLA_COMMANDS, SHIPPED_FILE_SHORTCUTS,
};

#[cfg(test)]
mod tests {
    use super::*;

    const fn combo(ctrl: bool, alt: bool, shift: bool, key: u8) -> KeyCombo {
        KeyCombo {
            ctrl,
            alt,
            shift,
            key,
        }
    }

    fn rows(name: &str) -> Vec<&'static DefaultShortcut> {
        DEFAULT_SHORTCUTS
            .iter()
            .filter(|row| row.command.name == name)
            .collect()
    }

    fn scintilla(name: &str) -> &'static ScintillaCommand {
        SCINTILLA_COMMANDS
            .iter()
            .find(|command| command.name == name)
            .unwrap_or_else(|| panic!("{name} is not a Scintilla default"))
    }

    /// Spot checks read by hand from `Parameters.cpp` at v8.9.9, not from the generator.
    #[test]
    fn defaults_match_parameters_cpp() {
        assert_eq!(DEFAULT_SHORTCUTS.len(), 369);
        assert_eq!(
            DEFAULT_SHORTCUTS
                .iter()
                .filter(|row| row.key.key != 0)
                .count(),
            119
        );

        // Line 109: { VK_N, IDM_FILE_NEW, true, false, false, nullptr }
        let first = DEFAULT_SHORTCUTS[0];
        assert_eq!(first.command.value, 41001);
        assert_eq!(first.key, combo(true, false, false, b'N'));
        assert_eq!((first.nth, first.name), (0, None));

        // Line 111: no key, a special name.
        let folder = rows("IDM_FILE_OPEN_FOLDER");
        assert_eq!(folder[0].key, combo(false, false, false, 0));
        assert_eq!(folder[0].name, Some("Open containing folder in Explorer"));

        // Lines 139-140: Shift+Del then Ctrl+X; the second row is nth 1.
        let cut = rows("IDM_EDIT_CUT");
        assert_eq!(cut.len(), 2);
        assert_eq!((cut[0].command.value, cut[0].nth), (42001, 0));
        assert_eq!(cut[0].key, combo(false, false, true, 0x2E));
        assert_eq!(
            (cut[1].key, cut[1].nth),
            (combo(true, false, false, b'X'), 1)
        );

        // Line 356: IDC_PREV_DOC is IDCMD + 3 (resource.h:491, 495).
        let previous = rows("IDC_PREV_DOC");
        assert_eq!(previous[0].command.value, 50003);
        assert_eq!(previous[0].key, combo(true, false, true, 0x09));
        assert_eq!(previous[0].name, Some("Switch to previous document"));

        // Line 480: Ctrl+Shift+R toggles macro recording.
        assert_eq!(
            rows("IDC_EDIT_TOGGLEMACRORECORDING")[0].key,
            combo(true, false, true, b'R')
        );

        // Line 514, the last row: F1 opens About (IDM + 7000).
        let last = DEFAULT_SHORTCUTS[368];
        assert_eq!(
            (last.command.name, last.command.value),
            ("IDM_ABOUT", 47000)
        );
        assert_eq!(last.key, combo(false, false, false, 0x70));

        // Scintilla, lines 556-559: Undo has Ctrl+Z and Alt+Backspace; Redo Ctrl+Y and Ctrl+Shift+Z.
        let undo = scintilla("SCI_UNDO");
        assert_eq!((undo.message, undo.menu_command), (2176, 42003));
        assert_eq!(
            undo.keys,
            [
                combo(true, false, false, b'Z'),
                combo(false, true, false, 0x08)
            ]
        );
        assert_eq!(
            scintilla("SCI_REDO").keys,
            [
                combo(true, false, false, b'Y'),
                combo(true, false, true, b'Z')
            ]
        );
        // Line 642: no key, redirected through IDM_EDIT_DUP_LINE.
        let duplicate = scintilla("SCI_LINEDUPLICATE");
        assert_eq!((duplicate.message, duplicate.menu_command), (2404, 42010));
        assert_eq!(duplicate.keys, [combo(false, false, false, 0)]);
        // 100 rows, four of them a second key of the row before (Undo, Redo, Newline, Delete Back).
        assert_eq!(SCINTILLA_COMMANDS.len(), 96);
        assert_eq!(SCINTILLA_COMMANDS[0].name, "SCI_SELECTALL");
        assert_eq!(SCINTILLA_COMMANDS[95].name, "SCI_ROTATESELECTION");

        // The shipped shortcuts.xml (NppConstants.h:447-457): one macro and three Run commands.
        let shipped: Vec<_> = SHIPPED_FILE_SHORTCUTS
            .iter()
            .map(|entry| (entry.kind, entry.name, entry.key))
            .collect();
        assert_eq!(
            shipped,
            [
                (
                    ShippedKind::Macro,
                    "Trim Trailing Space and Save",
                    combo(false, true, true, 83)
                ),
                (
                    ShippedKind::RunCommand,
                    "Get PHP help",
                    combo(false, true, false, 112)
                ),
                (
                    ShippedKind::RunCommand,
                    "Wikipedia Search",
                    combo(false, true, false, 114)
                ),
                (
                    ShippedKind::RunCommand,
                    "Open selected file path in new instance",
                    combo(false, true, false, 117)
                ),
            ]
        );
    }

    /// `NppCommands.cpp:4418-4644`: 191 ids recorded directly and the three date-time inserts;
    /// Cut, Copy, Paste and the two line moves are not recorded as commands.
    #[test]
    fn recordable_ids_match_nppcommands() {
        assert_eq!(RECORDABLE_COMMANDS.len(), 194);
        let has = |name: &str| RECORDABLE_COMMANDS.iter().any(|id| id.name == name);
        for name in [
            "IDM_FILE_NEW",
            "IDM_FILE_SAVE",
            "IDM_EDIT_TRIMTRAILING",
            "IDC_PREV_DOC",
            "IDM_EDIT_REDACT_SELECTION",
            "IDM_EDIT_INSERT_DATETIME_SHORT",
            "IDM_EDIT_INSERT_DATETIME_CUSTOMIZED",
        ] {
            assert!(has(name), "{name} should be recordable");
        }
        for name in [
            "IDM_EDIT_CUT",
            "IDM_EDIT_COPY",
            "IDM_EDIT_PASTE",
            "IDM_EDIT_LINE_UP",
            "IDM_EDIT_LINE_DOWN",
            "IDM_MACRO_STARTRECORDINGMACRO",
        ] {
            assert!(!has(name), "{name} should not be recordable");
        }
        let trim = RECORDABLE_COMMANDS
            .iter()
            .find(|id| id.name == "IDM_EDIT_TRIMTRAILING")
            .expect("listed");
        assert_eq!(trim.value, 42024);
        let mut values: Vec<u32> = RECORDABLE_COMMANDS.iter().map(|id| id.value).collect();
        values.sort_unstable();
        values.dedup();
        assert_eq!(values.len(), 194, "ids are distinct");
    }
}
