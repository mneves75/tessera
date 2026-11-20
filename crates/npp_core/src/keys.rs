//! Notepad++'s key model on macOS: a Windows `KeyCombo` becomes a macOS chord by Ctrl→⌘, Alt→⌥,
//! Shift→⇧, and a chord macOS reserves, or one that would type a character with ⌥, moves to its
//! ⌃ form (docs/spec/06-commands.md, CMD-MAC-1 and CMD-MAC-2). Conflicts are found on Notepad++'s
//! own keys, as its Shortcut Mapper finds them (CMD-CONFLICT-1).

use std::fmt;

use crate::shortcuts::KeyCombo;

/// A key on a Mac keyboard, named by the US layout as Notepad++'s Shortcut Mapper names the
/// virtual key (`namedKeyArray`, `WinControls/shortcut/shortcut.cpp:35-221`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MacKey {
    /// A letter (uppercase), a digit or a US punctuation key.
    Char(char),
    /// A key of the numeric keypad, by its character.
    Keypad(char),
    Space,
    Tab,
    Return,
    Escape,
    /// ⌫, Windows' Backspace.
    Delete,
    /// ⌦, Windows' Delete.
    ForwardDelete,
    /// Insert on a PC keyboard, which macOS reports as Help.
    Insert,
    Home,
    End,
    PageUp,
    PageDown,
    Left,
    Up,
    Right,
    Down,
    F(u8),
}

/// A macOS key chord.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Chord {
    pub control: bool,
    pub option: bool,
    pub shift: bool,
    pub command: bool,
    pub key: MacKey,
}

impl Chord {
    const fn new(control: bool, option: bool, shift: bool, command: bool, key: MacKey) -> Self {
        Chord {
            control,
            option,
            shift,
            command,
            key,
        }
    }

    /// The ⌃ form: ⌘ replaced by ⌃ when the chord has ⌘, otherwise ⌃ added.
    pub fn control_form(self) -> Chord {
        Chord {
            control: true,
            command: false,
            ..self
        }
    }

    /// Keys that type a character when held with ⌥ alone (or ⌥⇧).
    fn is_character_key(self) -> bool {
        matches!(
            self.key,
            MacKey::Char(_) | MacKey::Keypad(_) | MacKey::Space
        )
    }
}

impl fmt::Display for Chord {
    /// Apple's order: ⌃ ⌥ ⇧ ⌘, then the key.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (on, symbol) in [
            (self.control, "⌃"),
            (self.option, "⌥"),
            (self.shift, "⇧"),
            (self.command, "⌘"),
        ] {
            if on {
                f.write_str(symbol)?;
            }
        }
        match self.key {
            MacKey::Char(c) => write!(f, "{c}"),
            MacKey::Keypad(c) => write!(f, "Keypad {c}"),
            MacKey::F(n) => write!(f, "F{n}"),
            key => f.write_str(match key {
                MacKey::Space => "Space",
                MacKey::Tab => "Tab",
                MacKey::Return => "Return",
                MacKey::Escape => "Esc",
                MacKey::Delete => "Delete",
                MacKey::ForwardDelete => "Forward Delete",
                MacKey::Insert => "Insert",
                MacKey::Home => "Home",
                MacKey::End => "End",
                MacKey::PageUp => "Page Up",
                MacKey::PageDown => "Page Down",
                MacKey::Left => "←",
                MacKey::Up => "↑",
                MacKey::Right => "→",
                _ => "↓",
            }),
        }
    }
}

/// The Mac key for a Windows virtual-key code, or `None` when a Mac keyboard has no such key
/// (0, `VK_OEM_8`, `VK_OEM_102`, the reserved and OEM-specific codes).
pub fn mac_key(vk: u8) -> Option<MacKey> {
    Some(match vk {
        0x08 => MacKey::Delete,
        0x09 => MacKey::Tab,
        0x0D => MacKey::Return,
        0x1B => MacKey::Escape,
        0x20 => MacKey::Space,
        0x21 => MacKey::PageUp,
        0x22 => MacKey::PageDown,
        0x23 => MacKey::End,
        0x24 => MacKey::Home,
        0x25 => MacKey::Left,
        0x26 => MacKey::Up,
        0x27 => MacKey::Right,
        0x28 => MacKey::Down,
        0x2D => MacKey::Insert,
        0x2E => MacKey::ForwardDelete,
        b'0'..=b'9' | b'A'..=b'Z' => MacKey::Char(vk as char),
        0x60..=0x69 => MacKey::Keypad((b'0' + vk - 0x60) as char),
        0x6A => MacKey::Keypad('*'),
        0x6B => MacKey::Keypad('+'),
        0x6D => MacKey::Keypad('-'),
        0x6E => MacKey::Keypad('.'),
        0x6F => MacKey::Keypad('/'),
        0x70..=0x87 => MacKey::F(vk - 0x6F),
        0xBA => MacKey::Char(';'),
        0xBB => MacKey::Char('='),
        0xBC => MacKey::Char(','),
        0xBD => MacKey::Char('-'),
        0xBE => MacKey::Char('.'),
        0xBF => MacKey::Char('/'),
        0xC0 => MacKey::Char('`'),
        0xDB => MacKey::Char('['),
        0xDC => MacKey::Char('\\'),
        0xDD => MacKey::Char(']'),
        0xDE => MacKey::Char('\''),
        _ => return None,
    })
}

/// The key's name as Notepad++ shows it (`namedKeyArray`, US layout; `shortcut.cpp:35-221`).
pub fn npp_key_name(vk: u8) -> String {
    let name = match vk {
        0x00 => "None",
        0x08 => "Backspace",
        0x09 => "Tab",
        0x0D => "Enter",
        0x1B => "Esc",
        0x20 => "Spacebar",
        0x21 => "Page up",
        0x22 => "Page down",
        0x23 => "End",
        0x24 => "Home",
        0x25 => "Left",
        0x26 => "Up",
        0x27 => "Right",
        0x28 => "Down",
        0x2D => "INS",
        0x2E => "DEL",
        b'0'..=b'9' | b'A'..=b'Z' => return (vk as char).to_string(),
        0x60..=0x69 => return format!("Numpad {}", vk - 0x60),
        0x6A => "Num *",
        0x6B => "Num +",
        0x6D => "Num -",
        0x6E => "Num .",
        0x6F => "Num /",
        0x70..=0x87 => return format!("F{}", vk - 0x6F),
        0xC0 => "~",
        0xBD => "-",
        0xBB => "=",
        0xDB => "[",
        0xDD => "]",
        0xBA => ";",
        0xDE => "'",
        0xDC => "\\",
        0xBC => ",",
        0xBE => ".",
        0xBF => "/",
        0xE2 => "<>",
        _ => return format!("0x{vk:02X}"),
    };
    name.to_string()
}

/// `Shortcut::toString` (`shortcut.cpp:294-311`): `Ctrl+Alt+Shift+<key>`, empty for no key.
pub fn npp_key_string(combo: KeyCombo) -> String {
    if combo.key == 0 {
        return String::new();
    }
    let mut out = String::new();
    for (on, name) in [
        (combo.ctrl, "Ctrl+"),
        (combo.alt, "Alt+"),
        (combo.shift, "Shift+"),
    ] {
        if on {
            out.push_str(name);
        }
    }
    out.push_str(&npp_key_name(combo.key));
    out
}

/// The key `text` names, written as [`npp_key_string`] writes it (`Ctrl+`, `Alt+`, `Shift+` in
/// that order, then a `namedKeyArray` name), ignoring case; empty text or `None` is no key. The
/// Shortcut Mapper's key field takes this text where Notepad++'s dialog has three checkboxes and
/// a key list (`shortcut.cpp:580-650`).
pub fn parse_key_string(text: &str) -> Option<KeyCombo> {
    let mut rest = text.trim();
    let mut combo = KeyCombo {
        ctrl: false,
        alt: false,
        shift: false,
        key: 0,
    };
    if rest.is_empty() || rest.eq_ignore_ascii_case("none") {
        return Some(combo);
    }
    for (prefix, flag) in [("ctrl+", 0), ("alt+", 1), ("shift+", 2)] {
        if rest.len() > prefix.len()
            && rest.is_char_boundary(prefix.len())
            && rest[..prefix.len()].eq_ignore_ascii_case(prefix)
        {
            rest = &rest[prefix.len()..];
            match flag {
                0 => combo.ctrl = true,
                1 => combo.alt = true,
                _ => combo.shift = true,
            }
        }
    }
    // Only the names `namedKeyArray` lists; a bare hexadecimal code is not one.
    combo.key = (1..=255u8).find(|&vk| {
        let name = npp_key_name(vk);
        !name.starts_with("0x") && name.eq_ignore_ascii_case(rest)
    })?;
    Some(combo)
}

/// `Shortcut::isValid` (`WinControls/shortcut/shortcut.h:128-138`): a letter, a digit, Space,
/// Caps Lock, Backspace or Enter needs Ctrl or Alt; no key is valid (disabled).
pub fn is_valid_key(combo: KeyCombo) -> bool {
    let needs_modifier = combo.key.is_ascii_uppercase()
        || combo.key.is_ascii_digit()
        || matches!(combo.key, 0x20 | 0x14 | 0x08 | 0x0D);
    combo.key == 0 || !needs_modifier || combo.ctrl || combo.alt
}

/// The Shortcut Mapper's filter words: the filter lowercased, split on spaces, empty words dropped
/// (`ShortcutMapper.cpp:364-376`).
pub fn filter_words(filter: &str) -> Vec<String> {
    filter
        .to_lowercase()
        .split(' ')
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect()
}

/// `ShortcutMapper::isFilterValid` (`ShortcutMapper.cpp:231-300`): every word is in the row's
/// lowercased name or key text.
pub fn filter_matches(words: &[String], name: &str, keys: &str) -> bool {
    let name = name.to_lowercase();
    let keys = keys.to_lowercase();
    words
        .iter()
        .all(|word| name.contains(word.as_str()) || keys.contains(word.as_str()))
}

/// What ⌥ does on the active keyboard layout's class.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptionLayout {
    /// ⌥ (or ⌥⇧) with a character key types a character or starts a dead key: every Apple Latin
    /// layout (ABC, U.S., U.S. International – PC, Brazilian), where ⌥C types ç.
    TypesCharacters,
    /// ⌥ types nothing, so ⌥ chords stay as Notepad++ defines them.
    Inert,
}

/// Why a chord moved to its ⌃ form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveReason {
    /// macOS or the app menu owns the chord (`RESERVED`).
    Reserved,
    /// ⌥ without ⌘ on a character key types a character on this layout.
    TypesWithOption,
}

/// The macOS form of one Notepad++ key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mapping {
    /// No key assigned (key 0).
    None,
    /// Bound as Ctrl→⌘, Alt→⌥, Shift→⇧.
    Bound(Chord),
    /// Bound at its ⌃ form; reported.
    Moved {
        from: Chord,
        to: Chord,
        reason: MoveReason,
    },
    /// Not bound; reported. `chord` is the direct form when the key exists on a Mac.
    Unbound { chord: Option<Chord>, why: Unbound },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unbound {
    /// A Mac keyboard has no such key.
    NoMacKey,
    /// The chord moved, and its ⌃ form is reserved too.
    ControlFormReserved { to: Chord, reason: MoveReason },
}

impl Mapping {
    /// The chord this key is bound to, if any.
    pub fn bound(self) -> Option<Chord> {
        match self {
            Mapping::Bound(chord) | Mapping::Moved { to: chord, .. } => Some(chord),
            Mapping::None | Mapping::Unbound { .. } => None,
        }
    }
}

const fn key(c: char) -> MacKey {
    MacKey::Char(c)
}

/// Chords macOS takes before the app sees them, or that every Mac app's own menu uses
/// (docs/spec/06-commands.md, CMD-MAC-2). Sources:
const SUPPORT: &str = "support.apple.com/en-us/102650";
const HIG: &str = "developer.apple.com/design/human-interface-guidelines/keyboards";
const SPACES: &str = "support.apple.com/guide/mac-help/mh14112/mac";
const INPUT: &str = "support.apple.com/guide/mac-help/mchlp1406/mac";
const ACCESSIBILITY: &str = "support.apple.com/guide/mac-help/mchlp2975/mac";

/// Each row: ⌃, ⌥, ⇧, ⌘, key, what owns it, source.
pub static RESERVED: &[(Chord, &str, &str)] = &[
    (
        Chord::new(false, false, false, true, key('Q')),
        "Quit",
        SUPPORT,
    ),
    (
        Chord::new(false, false, false, true, key('H')),
        "Hide",
        SUPPORT,
    ),
    (
        Chord::new(false, true, false, true, key('H')),
        "Hide Others",
        SUPPORT,
    ),
    (
        Chord::new(false, false, false, true, key('M')),
        "Minimize",
        SUPPORT,
    ),
    (
        Chord::new(false, true, false, true, key('M')),
        "Minimize All",
        SUPPORT,
    ),
    (
        Chord::new(false, false, false, true, MacKey::Tab),
        "app switcher",
        SUPPORT,
    ),
    (
        Chord::new(false, false, true, true, MacKey::Tab),
        "app switcher",
        HIG,
    ),
    (
        Chord::new(false, false, false, true, key('`')),
        "next window",
        SUPPORT,
    ),
    (
        Chord::new(false, false, true, true, key('`')),
        "previous window",
        HIG,
    ),
    (
        Chord::new(false, false, false, true, MacKey::Space),
        "Spotlight",
        SUPPORT,
    ),
    (
        Chord::new(false, true, false, true, MacKey::Space),
        "Spotlight window",
        SUPPORT,
    ),
    (
        Chord::new(true, false, false, true, MacKey::Space),
        "Character Viewer",
        SUPPORT,
    ),
    (
        Chord::new(false, true, false, true, MacKey::Escape),
        "Force Quit",
        SUPPORT,
    ),
    (
        Chord::new(false, false, true, true, key('3')),
        "screenshot",
        SUPPORT,
    ),
    (
        Chord::new(false, false, true, true, key('4')),
        "screenshot",
        SUPPORT,
    ),
    (
        Chord::new(false, false, true, true, key('5')),
        "screenshot",
        SUPPORT,
    ),
    (
        Chord::new(true, false, true, true, key('3')),
        "screenshot",
        HIG,
    ),
    (
        Chord::new(true, false, true, true, key('4')),
        "screenshot",
        HIG,
    ),
    (
        Chord::new(true, false, false, true, key('Q')),
        "Lock Screen",
        SUPPORT,
    ),
    (
        Chord::new(false, false, true, true, key('Q')),
        "Log Out",
        SUPPORT,
    ),
    (
        Chord::new(false, true, true, true, key('Q')),
        "Log Out",
        SUPPORT,
    ),
    (
        Chord::new(false, true, false, true, key('D')),
        "Dock",
        SUPPORT,
    ),
    (
        Chord::new(true, false, false, true, key('F')),
        "full screen",
        SUPPORT,
    ),
    (
        Chord::new(true, false, false, false, MacKey::Up),
        "Mission Control",
        SUPPORT,
    ),
    (
        Chord::new(true, false, false, false, MacKey::Down),
        "App Exposé",
        SUPPORT,
    ),
    (
        Chord::new(true, false, false, false, MacKey::Left),
        "previous space",
        SPACES,
    ),
    (
        Chord::new(true, false, false, false, MacKey::Right),
        "next space",
        SPACES,
    ),
    (
        Chord::new(true, false, false, false, MacKey::F(1)),
        "keyboard access",
        HIG,
    ),
    (
        Chord::new(true, false, false, false, MacKey::F(2)),
        "focus menu bar",
        HIG,
    ),
    (
        Chord::new(true, false, false, false, MacKey::F(3)),
        "focus Dock",
        HIG,
    ),
    (
        Chord::new(true, false, false, false, MacKey::F(4)),
        "focus window",
        HIG,
    ),
    (
        Chord::new(true, false, true, false, MacKey::F(4)),
        "focus window",
        HIG,
    ),
    (
        Chord::new(true, false, false, false, MacKey::F(5)),
        "focus toolbar",
        HIG,
    ),
    (
        Chord::new(true, false, false, false, MacKey::F(6)),
        "focus panel",
        HIG,
    ),
    (
        Chord::new(true, false, true, false, MacKey::F(6)),
        "focus panel",
        HIG,
    ),
    (
        Chord::new(true, false, false, false, MacKey::F(7)),
        "keyboard access mode",
        HIG,
    ),
    (
        Chord::new(false, false, false, true, MacKey::F(5)),
        "VoiceOver",
        HIG,
    ),
    (
        Chord::new(false, true, false, true, MacKey::F(5)),
        "Accessibility Shortcuts",
        ACCESSIBILITY,
    ),
    (
        Chord::new(false, false, false, false, MacKey::F(11)),
        "Show Desktop",
        HIG,
    ),
    (
        Chord::new(true, false, false, false, MacKey::Space),
        "previous input source",
        INPUT,
    ),
    (
        Chord::new(true, true, false, false, MacKey::Space),
        "next input source",
        INPUT,
    ),
];

/// The owner of a reserved chord, if it is one.
pub fn reserved_by(chord: Chord) -> Option<&'static str> {
    RESERVED
        .iter()
        .find(|(reserved, _, _)| *reserved == chord)
        .map(|(_, owner, _)| *owner)
}

/// Notepad++'s key on macOS (CMD-MAC-1).
pub fn map(combo: KeyCombo, layout: OptionLayout) -> Mapping {
    if combo.key == 0 {
        return Mapping::None;
    }
    let Some(key) = mac_key(combo.key) else {
        return Mapping::Unbound {
            chord: None,
            why: Unbound::NoMacKey,
        };
    };
    let from = Chord::new(false, combo.alt, combo.shift, combo.ctrl, key);
    let reason = if reserved_by(from).is_some() {
        MoveReason::Reserved
    } else if layout == OptionLayout::TypesCharacters
        && from.option
        && !from.command
        && from.is_character_key()
    {
        MoveReason::TypesWithOption
    } else {
        return Mapping::Bound(from);
    };
    let to = from.control_form();
    if reserved_by(to).is_some() {
        return Mapping::Unbound {
            chord: Some(from),
            why: Unbound::ControlFormReserved { to, reason },
        };
    }
    Mapping::Moved { from, to, reason }
}

/// The Shortcut Mapper's five tabs, in its order (`ShortcutMapper::getTabString`,
/// `WinControls/Grid/ShortcutMapper.cpp:85-108`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    MainMenu,
    Macros,
    RunCommands,
    PluginCommands,
    ScintillaCommands,
}

impl Tab {
    pub const ALL: [Tab; 5] = [
        Tab::MainMenu,
        Tab::Macros,
        Tab::RunCommands,
        Tab::PluginCommands,
        Tab::ScintillaCommands,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Tab::MainMenu => "Main menu",
            Tab::Macros => "Macros",
            Tab::RunCommands => "Run commands",
            Tab::PluginCommands => "Plugin commands",
            Tab::ScintillaCommands => "Scintilla commands",
        }
    }
}

/// One row of a Shortcut Mapper tab: its name and its keys. Only Scintilla commands have more
/// than one key; for the other tabs only `keys[0]` counts, as `getKeyCombo` returns one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub keys: Vec<KeyCombo>,
}

/// One conflicting row found: its tab, its 0-based index there, and which of its keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Conflict {
    pub tab: Tab,
    pub index: usize,
    pub key: usize,
}

/// `ShortcutMapper::findKeyConflicts` (`ShortcutMapper.cpp:1422-1615`): every row whose key equals
/// `combo` (`isConflict`, `ShortcutMapper.h:103-109`), skipping rows without a key and the row
/// being tested, `(tab, index)`, in its own tab only.
pub fn find_conflicts(
    tabs: &[Vec<Entry>; 5],
    combo: KeyCombo,
    tab: Tab,
    index: usize,
) -> Vec<Conflict> {
    let mut out = Vec::new();
    if combo.key == 0 {
        return out;
    }
    for (state, entries) in Tab::ALL.into_iter().zip(tabs) {
        for (item, entry) in entries.iter().enumerate() {
            let enabled = entry.keys.first().is_some_and(|first| first.key != 0);
            if !enabled || (item == index && state == tab) {
                continue;
            }
            let keys = if state == Tab::ScintillaCommands {
                &entry.keys[..]
            } else {
                &entry.keys[..1]
            };
            for (key, candidate) in keys.iter().enumerate() {
                if *candidate == combo {
                    out.push(Conflict {
                        tab: state,
                        index: item,
                        key,
                    });
                }
            }
        }
    }
    out
}

/// The conflict text the Shortcut Mapper shows (`ShortcutMapper.cpp:1450-1460`, `1592-1606`):
/// `<tab>  |  <index from 1>   <name>  ( <keys> )`, `*` after the index for a Scintilla
/// command's second or later key, lines joined by CR LF.
pub fn conflict_report(tabs: &[Vec<Entry>; 5], conflicts: &[Conflict]) -> String {
    let tab_index = |tab: Tab| Tab::ALL.iter().position(|t| *t == tab).unwrap_or(0);
    conflicts
        .iter()
        .map(|conflict| {
            let entry = &tabs[tab_index(conflict.tab)][conflict.index];
            format!(
                "{}  |  {}{}   {}  ( {} )",
                conflict.tab.name(),
                conflict.index + 1,
                if conflict.key > 0 { "*" } else { "" },
                entry.name,
                npp_key_string(entry.keys[conflict.key])
            )
        })
        .collect::<Vec<_>>()
        .join("\r\n")
}

impl Chord {
    /// The chord as GPUI's keystroke text (`gpui::Keystroke::parse`): `ctrl-alt-shift-cmd-` and
    /// the key's name as `gpui_macos/src/events.rs:360-420` reports it.
    pub fn keystroke(self) -> String {
        let mut text = String::new();
        for (on, name) in [
            (self.control, "ctrl-"),
            (self.option, "alt-"),
            (self.shift, "shift-"),
            (self.command, "cmd-"),
        ] {
            if on {
                text.push_str(name);
            }
        }
        match self.key {
            // GPUI cannot tell a keypad key from the main key with the same character.
            MacKey::Char(c) | MacKey::Keypad(c) => text.push(c.to_ascii_lowercase()),
            MacKey::F(n) => text.push_str(&format!("f{n}")),
            key => text.push_str(match key {
                MacKey::Space => "space",
                MacKey::Tab => "tab",
                MacKey::Return => "enter",
                MacKey::Escape => "escape",
                MacKey::Delete => "backspace",
                MacKey::ForwardDelete => "delete",
                MacKey::Insert => "insert",
                MacKey::Home => "home",
                MacKey::End => "end",
                MacKey::PageUp => "pageup",
                MacKey::PageDown => "pagedown",
                MacKey::Left => "left",
                MacKey::Up => "up",
                MacKey::Right => "right",
                _ => "down",
            }),
        }
        text
    }
}

/// A GPUI keystroke two commands reach (CMD-MAC-1, step 5): `kept` binds it, `dropped` does not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChordConflict {
    pub keystroke: String,
    pub kept: crate::menu::CommandId,
    pub dropped: crate::menu::CommandId,
}

/// The menu-key layer: each bound command with its chord, one per keystroke, and every keystroke
/// a later row also wanted.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Bindings {
    pub bound: Vec<(crate::menu::CommandId, Chord)>,
    pub conflicts: Vec<ChordConflict>,
}

/// Notepad++'s menu keys as macOS chords, in accelerator order (`Accelerator::updateShortcuts`,
/// `shortcut.cpp:709-784`): each row of `DEFAULT_SHORTCUTS` with the key `file` gives it
/// (SHORT-CMD-1), then every key of a Scintilla command linked to a menu command (`scintKeyDefs`'
/// last column, `Parameters.cpp:535-646`), as that menu command, with the keys `file` gives it
/// (SHORT-SCI-1): Undo, Redo and Select All have their keys only there. The accelerator table
/// sees a key before the editor does, so the menu's rows come first. A Scintilla key without ⌘ is
/// an editing key (Delete, ⌥⌫ for Alt+Backspace's Undo) and stays with macOS's own editing keys.
/// A chord two rows reach goes to the first one (CMD-MAC-1, step 5); a row with no chord is left
/// out, as `map` reports it. `Shortcuts::default()` gives Notepad++'s defaults.
pub fn bindings(
    layout: OptionLayout,
    file: &crate::formats::shortcuts::Shortcuts,
    performed: impl Fn(crate::menu::CommandId) -> bool,
) -> Bindings {
    let menu: std::collections::HashMap<u32, crate::menu::CommandId> = crate::menu::commands()
        .into_iter()
        .map(|(_, _, id)| (id.value, id))
        .collect();
    let scintilla = crate::shortcuts::SCINTILLA_COMMANDS
        .iter()
        .filter_map(|command| {
            let keys = file
                .scintilla_keys
                .iter()
                .find(|k| k.message == command.message && k.menu_command == command.menu_command)
                .map_or(command.keys, |k| k.keys.as_slice());
            Some((*menu.get(&command.menu_command)?, keys))
        })
        .flat_map(|(id, keys)| keys.iter().map(move |key| (id, *key)));
    let menu_rows = crate::shortcuts::DEFAULT_SHORTCUTS
        .iter()
        .filter_map(|row| {
            let key = file
                .commands
                .iter()
                .find(|c| c.command == row.command.value && c.nth == row.nth)
                .map_or(row.key, |c| c.key);
            Some((row.command, map(key, layout).bound()?))
        });
    // Then the macros and the Run commands, as `Accelerator::updateShortcuts` adds them after
    // the menu's rows (`shortcut.cpp:731-776`).
    let saved = file
        .macros
        .iter()
        .enumerate()
        .map(|(index, saved)| (crate::shortcuts::macro_command(index), saved.key))
        .chain(
            file.user_commands
                .iter()
                .enumerate()
                .map(|(index, saved)| (crate::shortcuts::user_command(index), saved.key)),
        )
        .filter_map(|(id, key)| Some((id, map(key, layout).bound()?)));
    // A Scintilla key without ⌘ (Delete, ⌥⌫) is an editing key, which stays macOS's own
    // (plan, open question 3).
    let scintilla = scintilla
        .filter_map(|(id, key)| Some((id, map(key, layout).bound()?)))
        .filter(|(_, chord)| chord.command);
    // Rows Tessera does not perform go first, so they take no keystroke; then each GPUI
    // keystroke goes to its first row, after mapping, since keys Notepad++ tells apart (a keypad
    // key, its main key) can be one keystroke. A later row of another command is reported.
    let mut owner = std::collections::HashMap::new();
    let mut out = Bindings::default();
    for (id, chord) in menu_rows
        .chain(saved)
        .chain(scintilla)
        .filter(|(id, _)| performed(*id))
    {
        let keystroke = chord.keystroke();
        match owner.get(&keystroke) {
            None => {
                owner.insert(keystroke, id);
                out.bound.push((id, chord));
            }
            Some(&kept) if kept != id => out.conflicts.push(ChordConflict {
                keystroke,
                kept,
                dropped: id,
            }),
            Some(_) => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::menu;
    use crate::shortcuts::{
        DEFAULT_SHORTCUTS, SCINTILLA_COMMANDS, SHIPPED_FILE_SHORTCUTS, ShippedKind,
    };

    const fn combo(ctrl: bool, alt: bool, shift: bool, key: u8) -> KeyCombo {
        KeyCombo {
            ctrl,
            alt,
            shift,
            key,
        }
    }

    const fn chord(control: bool, option: bool, shift: bool, command: bool, key: MacKey) -> Chord {
        Chord::new(control, option, shift, command, key)
    }

    /// The key field reads back what `Shortcut::toString` writes, for every named key, and
    /// refuses a name `namedKeyArray` does not list.
    #[test]
    fn key_strings_round_trip() {
        for vk in 1..=255u8 {
            if npp_key_name(vk).starts_with("0x") {
                continue;
            }
            for (ctrl, alt, shift) in [
                (false, false, false),
                (true, true, true),
                (false, true, false),
            ] {
                let combo = combo(ctrl, alt, shift, vk);
                assert_eq!(parse_key_string(&npp_key_string(combo)), Some(combo));
            }
        }
        assert_eq!(
            parse_key_string("ctrl+shift+num +"),
            Some(combo(true, false, true, 0x6B))
        );
        assert_eq!(parse_key_string(""), Some(combo(false, false, false, 0)));
        assert_eq!(
            parse_key_string("None"),
            Some(combo(false, false, false, 0))
        );
        assert_eq!(parse_key_string("Ctrl+"), None);
        assert_eq!(parse_key_string("Ctrl+Hyper"), None);
        assert_eq!(parse_key_string("0x07"), None);
        assert_eq!(parse_key_string(&"x".repeat(10_000)), None);
    }

    #[test]
    fn letters_need_ctrl_or_alt() {
        assert!(!is_valid_key(combo(false, false, false, b'A')));
        assert!(!is_valid_key(combo(false, false, true, b'7')));
        assert!(!is_valid_key(combo(false, false, false, 0x0D)));
        assert!(is_valid_key(combo(false, true, false, b'A')));
        assert!(is_valid_key(combo(false, false, false, 0x74)));
        assert!(is_valid_key(combo(false, false, false, 0)));
    }

    /// "foo ctrl" and "bar +a" match "foo bar baz" on Ctrl+A; "foo shift" does not
    /// (`ShortcutMapper.cpp:233-236`).
    #[test]
    fn filter_follows_is_filter_valid() {
        let keys = npp_key_string(combo(true, false, false, b'A'));
        let matches = |filter: &str| filter_matches(&filter_words(filter), "foo bar baz", &keys);
        assert!(matches("foo ctrl"));
        assert!(matches("  BAR   +a "));
        assert!(matches(""));
        assert!(!matches("foo shift"));
        assert!(!matches("quz +a"));
    }

    #[test]
    fn ctrl_maps_to_cmd() {
        let latin = OptionLayout::TypesCharacters;
        // Ctrl+N (File > New) and Ctrl+Shift+W (Close All) keep their direct forms.
        assert_eq!(
            map(combo(true, false, false, b'N'), latin),
            Mapping::Bound(chord(false, false, false, true, key('N')))
        );
        assert_eq!(
            map(combo(true, false, true, b'W'), latin),
            Mapping::Bound(chord(false, false, true, true, key('W')))
        );
        // Ctrl+Alt+F keeps ⌥ with ⌘: ⌘ suppresses ⌥ text input.
        assert_eq!(
            map(combo(true, true, false, b'F'), latin),
            Mapping::Bound(chord(false, true, false, true, key('F')))
        );
        // Alt+F1 and Shift+Tab: no ⌘, no character, so nothing moves.
        assert_eq!(
            map(combo(false, true, false, 0x70), latin),
            Mapping::Bound(chord(false, true, false, false, MacKey::F(1)))
        );
        assert_eq!(
            map(combo(false, false, true, 0x09), latin),
            Mapping::Bound(chord(false, false, true, false, MacKey::Tab))
        );
        // Ctrl+Numpad 1, Ctrl+[ (VK_OEM_4), Ctrl+Insert.
        assert_eq!(
            map(combo(true, false, false, 0x61), latin).bound(),
            Some(chord(false, false, false, true, MacKey::Keypad('1')))
        );
        assert_eq!(
            map(combo(true, false, false, 0xDB), latin).bound(),
            Some(chord(false, false, false, true, key('[')))
        );
        assert_eq!(
            map(combo(true, false, false, 0x2D), latin).bound(),
            Some(chord(false, false, false, true, MacKey::Insert))
        );
        // No key: nothing to bind. ⌃ never comes from Ctrl.
        assert_eq!(map(combo(true, false, false, 0), latin), Mapping::None);
        for row in DEFAULT_SHORTCUTS {
            if let Mapping::Bound(chord) = map(row.key, latin) {
                assert!(!chord.control, "{:?}", row.command);
                assert_eq!(chord.command, row.key.ctrl);
            }
        }
        assert_eq!(chord(true, true, true, true, key('S')).to_string(), "⌃⌥⇧⌘S");
        assert_eq!(
            npp_key_string(combo(true, true, true, 0x2E)),
            "Ctrl+Alt+Shift+DEL"
        );
    }

    #[test]
    fn reserved_chords_move_and_are_reported() {
        let latin = OptionLayout::TypesCharacters;
        let moved = |c: KeyCombo| match map(c, latin) {
            Mapping::Moved { to, reason, .. } => (to.to_string(), reason),
            other => panic!("{c:?} did not move: {other:?}"),
        };
        // Notepad++'s Ctrl+Q (comment), Ctrl+H (Replace), Ctrl+M (Mark), Ctrl+Tab (next document).
        assert_eq!(
            moved(combo(true, false, false, b'Q')),
            ("⌃Q".into(), MoveReason::Reserved)
        );
        assert_eq!(
            moved(combo(true, false, false, b'H')),
            ("⌃H".into(), MoveReason::Reserved)
        );
        assert_eq!(
            moved(combo(true, false, false, b'M')),
            ("⌃M".into(), MoveReason::Reserved)
        );
        assert_eq!(
            moved(combo(true, false, false, 0x09)),
            ("⌃Tab".into(), MoveReason::Reserved)
        );
        // F11 (full screen) is Show Desktop: ⌃ is added.
        assert_eq!(
            moved(combo(false, false, false, 0x7A)),
            ("⌃F11".into(), MoveReason::Reserved)
        );
        // An imported Ctrl+Alt+F5 would be ⌥⌘F5, the Accessibility Shortcuts panel: it takes ⌃.
        assert_eq!(
            moved(combo(true, true, false, 0x74)),
            ("⌃⌥F5".into(), MoveReason::Reserved)
        );
        // Alt+Shift+S, the shipped macro: ⌥⇧S types Í on ABC, so it gains ⌃.
        assert_eq!(
            moved(combo(false, true, true, b'S')),
            ("⌃⌥⇧S".into(), MoveReason::TypesWithOption)
        );
        // Ctrl+Space (Function Completion) is Spotlight's ⌘Space, and ⌃Space selects the previous
        // input source: unbound, reported. Alt+Space types a space with ⌥, and ⌃⌥Space selects
        // the next input source.
        assert_eq!(
            map(combo(true, false, false, 0x20), latin),
            Mapping::Unbound {
                chord: Some(chord(false, false, false, true, MacKey::Space)),
                why: Unbound::ControlFormReserved {
                    to: chord(true, false, false, false, MacKey::Space),
                    reason: MoveReason::Reserved,
                },
            }
        );
        assert!(matches!(
            map(combo(false, true, false, 0x20), latin),
            Mapping::Unbound {
                why: Unbound::ControlFormReserved {
                    reason: MoveReason::TypesWithOption,
                    ..
                },
                ..
            }
        ));
        // On a layout where ⌥ types nothing, Alt+Shift+S stays.
        assert_eq!(
            map(combo(false, true, true, b'S'), OptionLayout::Inert),
            Mapping::Bound(chord(false, true, true, false, key('S')))
        );
        // Ctrl+F5 is VoiceOver's ⌘F5, and ⌃F5 focuses the toolbar: unbound, reported.
        assert_eq!(
            map(combo(true, false, false, 0x74), latin),
            Mapping::Unbound {
                chord: Some(chord(false, false, false, true, MacKey::F(5))),
                why: Unbound::ControlFormReserved {
                    to: chord(true, false, false, false, MacKey::F(5)),
                    reason: MoveReason::Reserved,
                },
            }
        );
        // A key no Mac keyboard has.
        assert_eq!(
            map(combo(true, false, false, 0xE2), latin),
            Mapping::Unbound {
                chord: None,
                why: Unbound::NoMacKey
            }
        );
        // Every reserved row has a source, and no ⌃ form produced for a default is reserved.
        assert!(
            RESERVED
                .iter()
                .all(|(_, owner, source)| !owner.is_empty() && !source.is_empty())
        );
        for row in DEFAULT_SHORTCUTS {
            if let Some(chord) = map(row.key, latin).bound() {
                assert!(reserved_by(chord).is_none(), "{chord} is reserved");
            }
        }
    }

    fn default_tabs() -> [Vec<Entry>; 5] {
        let shipped = |kind| {
            SHIPPED_FILE_SHORTCUTS
                .iter()
                .filter(|entry| entry.kind == kind)
                .map(|entry| Entry {
                    name: entry.name.to_string(),
                    keys: vec![entry.key],
                })
                .collect()
        };
        [
            DEFAULT_SHORTCUTS
                .iter()
                .map(|row| Entry {
                    name: row.command.name.to_string(),
                    keys: vec![row.key],
                })
                .collect(),
            shipped(ShippedKind::Macro),
            shipped(ShippedKind::RunCommand),
            Vec::new(),
            SCINTILLA_COMMANDS
                .iter()
                .map(|command| Entry {
                    name: command.name.to_string(),
                    keys: command.keys.to_vec(),
                })
                .collect(),
        ]
    }

    #[test]
    fn conflicts_match_shortcut_mapper() {
        let tabs = default_tabs();
        // A fresh install shows no conflict: no row of any tab is marked.
        for (tab, entries) in Tab::ALL.into_iter().zip(&tabs) {
            for (index, entry) in entries.iter().enumerate() {
                for key in &entry.keys {
                    assert_eq!(
                        find_conflicts(&tabs, *key, tab, index),
                        [],
                        "{}",
                        entry.name
                    );
                }
            }
        }
        // Ctrl+N tested from the Macros tab finds File > New, row 1 of the main menu.
        let ctrl_n = combo(true, false, false, b'N');
        let found = find_conflicts(&tabs, ctrl_n, Tab::Macros, 0);
        assert_eq!(
            found,
            [Conflict {
                tab: Tab::MainMenu,
                index: 0,
                key: 0
            }]
        );
        assert_eq!(
            conflict_report(&tabs, &found),
            "Main menu  |  1   IDM_FILE_NEW  ( Ctrl+N )"
        );
        // Oneself is skipped only in one's own tab: the same index elsewhere is another row.
        assert_eq!(find_conflicts(&tabs, ctrl_n, Tab::MainMenu, 0), []);
        assert_eq!(find_conflicts(&tabs, ctrl_n, Tab::RunCommands, 0).len(), 1);
        // A Scintilla command's second key: every combo is searched, and the report stars it.
        let ctrl_shift_z = combo(true, false, true, b'Z');
        let found = find_conflicts(&tabs, ctrl_shift_z, Tab::MainMenu, 0);
        let redo = SCINTILLA_COMMANDS
            .iter()
            .position(|command| command.name == "SCI_REDO")
            .expect("listed");
        assert_eq!(
            found,
            [Conflict {
                tab: Tab::ScintillaCommands,
                index: redo,
                key: 1
            }]
        );
        assert_eq!(
            conflict_report(&tabs, &found),
            format!(
                "Scintilla commands  |  {}*   SCI_REDO  ( Ctrl+Shift+Z )",
                redo + 1
            )
        );
        // No key never conflicts, though many rows have key 0 with the same modifiers.
        assert_eq!(
            find_conflicts(&tabs, combo(false, false, false, 0), Tab::Macros, 0),
            []
        );
        // Two matches are both listed, CR LF between them, in tab order.
        let mut tabs = tabs;
        tabs[2].push(Entry {
            name: "mine".into(),
            keys: vec![ctrl_n],
        });
        tabs[1].push(Entry {
            name: "disabled".into(),
            keys: vec![combo(true, false, false, 0)],
        });
        let found = find_conflicts(&tabs, ctrl_n, Tab::Macros, 0);
        assert_eq!(
            conflict_report(&tabs, &found),
            "Main menu  |  1   IDM_FILE_NEW  ( Ctrl+N )\r\nRun commands  |  4   mine  ( Ctrl+N )"
        );
        // Only the first key of a non-Scintilla row counts.
        tabs[3].push(Entry {
            name: "plugin".into(),
            keys: vec![combo(true, false, false, b'P'), ctrl_n],
        });
        assert_eq!(find_conflicts(&tabs, ctrl_n, Tab::Macros, 0).len(), 2);
    }

    fn menu_label(value: u32) -> Option<String> {
        menu::commands()
            .into_iter()
            .find(|(_, _, id)| id.value == value)
            .map(|(path, label, _)| {
                let mut parts = path;
                parts.push(label);
                parts.join(" › ")
            })
    }

    fn describe(mapping: Mapping) -> Option<(String, String)> {
        match mapping {
            Mapping::None | Mapping::Bound(_) => None,
            Mapping::Moved { from, to, reason } => Some((
                format!("{from} → **{to}**"),
                match reason {
                    MoveReason::Reserved => {
                        format!("{from} is {}", reserved_by(from).unwrap_or(""))
                    }
                    MoveReason::TypesWithOption => format!("{from} types a character"),
                },
            )),
            Mapping::Unbound { chord, why } => Some(match why {
                Unbound::NoMacKey => ("not bound".into(), "no such key on a Mac".into()),
                Unbound::ControlFormReserved { to, .. } => (
                    format!(
                        "{} → not bound",
                        chord.map(|c| c.to_string()).unwrap_or_default()
                    ),
                    format!("{to} is {} too", reserved_by(to).unwrap_or("")),
                ),
            }),
        }
    }

    fn collisions_doc() -> String {
        let latin = OptionLayout::TypesCharacters;
        let mut out = String::from(
            "# Default shortcuts that move on macOS\n\n\
             Generated by `cargo test -p npp_core collisions_doc_is_current` \
             (`TESSERA_UPDATE_COLLISIONS=1` rewrites it) from Notepad++ v8.9.9's defaults \
             (`npp_core::shortcuts`) and the key rule (`npp_core::keys`, \
             [06-commands.md](../../spec/06-commands.md), CMD-MAC-1). Do not edit.\n\n\
             Rule: Ctrl→⌘, Alt→⌥, Shift→⇧. A chord macOS reserves (CMD-MAC-2), or ⌥ without ⌘ on a \
             character key (which types a character on Apple's Latin layouts), moves to its ⌃ form: \
             ⌘ becomes ⌃, or ⌃ is added. When the ⌃ form is reserved too the key is not bound. \
             `shortcuts.xml` keeps the Windows keys.\n",
        );
        let mut section = |title: &str, rows: Vec<(String, String, Mapping)>| {
            let listed: Vec<_> = rows
                .into_iter()
                .filter_map(|(name, windows, mapping)| {
                    describe(mapping).map(|(mac, why)| (name, windows, mac, why))
                })
                .collect();
            out.push_str(&format!("\n## {title} ({})\n\n", listed.len()));
            out.push_str("| Command | Windows | macOS | Why |\n|---|---|---|---|\n");
            for (name, windows, mac, why) in listed {
                out.push_str(&format!("| {name} | {windows} | {mac} | {why} |\n"));
            }
        };
        section(
            "Main menu defaults (`winKeyDefs`)",
            DEFAULT_SHORTCUTS
                .iter()
                .map(|row| {
                    let name = menu_label(row.command.value)
                        .or(row.name.map(str::to_string))
                        .unwrap_or_else(|| row.command.name.to_string());
                    (
                        format!("{name} (`{}`)", row.command.name),
                        npp_key_string(row.key),
                        map(row.key, latin),
                    )
                })
                .collect(),
        );
        section(
            "Macros and Run commands of the shipped `shortcuts.xml`",
            SHIPPED_FILE_SHORTCUTS
                .iter()
                .map(|entry| {
                    (
                        entry.name.to_string(),
                        npp_key_string(entry.key),
                        map(entry.key, latin),
                    )
                })
                .collect(),
        );
        section(
            "Scintilla defaults (`scintKeyDefs`; bound only when the user's file changes them, plan open question 3)",
            SCINTILLA_COMMANDS
                .iter()
                .flat_map(|command| {
                    command.keys.iter().map(|key| {
                        (
                            format!("`{}`", command.name),
                            npp_key_string(*key),
                            map(*key, latin),
                        )
                    })
                })
                .collect(),
        );

        // Two Windows keys that end on the same macOS chord (menu defaults and the shipped file;
        // Scintilla keys are left out while they are not bound by default).
        let mut bound: Vec<(Chord, String)> = Vec::new();
        for row in DEFAULT_SHORTCUTS {
            if let Some(chord) = map(row.key, latin).bound() {
                bound.push((
                    chord,
                    format!("{} (`{}`)", npp_key_string(row.key), row.command.name),
                ));
            }
        }
        for entry in SHIPPED_FILE_SHORTCUTS {
            if let Some(chord) = map(entry.key, latin).bound() {
                bound.push((
                    chord,
                    format!("{} ({})", npp_key_string(entry.key), entry.name),
                ));
            }
        }
        let mut clashes = Vec::new();
        for (i, (chord, first)) in bound.iter().enumerate() {
            if bound[..i].iter().any(|(earlier, _)| earlier == chord) {
                continue;
            }
            let others: Vec<_> = bound[i + 1..]
                .iter()
                .filter(|(other, _)| other == chord)
                .map(|(_, name)| name.as_str())
                .collect();
            if !others.is_empty() {
                clashes.push(format!("| {chord} | {first} | {} |\n", others.join("; ")));
            }
        }
        out.push_str(&format!(
            "\n## Two Windows keys on one macOS chord ({})\n\n\
             The first, in Notepad++'s accelerator order, is bound; the others are reported.\n\n\
             | macOS | Bound | Not bound |\n|---|---|---|\n",
            clashes.len()
        ));
        for clash in clashes {
            out.push_str(&clash);
        }
        out
    }

    #[test]
    fn collisions_doc_is_current() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../docs/specs/m5-commands/collisions.md");
        let text = collisions_doc();
        if std::env::var_os("TESSERA_UPDATE_COLLISIONS").is_some() {
            std::fs::write(&path, &text).expect("write collisions.md");
        }
        let current = std::fs::read_to_string(&path).unwrap_or_default();
        assert!(
            current == text,
            "docs/specs/m5-commands/collisions.md is stale; rerun with TESSERA_UPDATE_COLLISIONS=1"
        );
    }
}

#[cfg(test)]
mod binding_tests {
    use super::*;

    #[test]
    fn chords_read_as_gpui_keystrokes() {
        let chord = |control, option, shift, command, key| Chord {
            control,
            option,
            shift,
            command,
            key,
        };
        assert_eq!(
            chord(false, false, true, true, MacKey::Char('S')).keystroke(),
            "shift-cmd-s"
        );
        assert_eq!(
            chord(true, true, false, false, MacKey::Char('C')).keystroke(),
            "ctrl-alt-c"
        );
        assert_eq!(
            chord(false, false, false, true, MacKey::Char('-')).keystroke(),
            "cmd--"
        );
        assert_eq!(
            chord(false, false, false, true, MacKey::Keypad('+')).keystroke(),
            "cmd-+"
        );
        assert_eq!(
            chord(false, false, true, false, MacKey::ForwardDelete).keystroke(),
            "shift-delete"
        );
        assert_eq!(
            chord(false, false, true, false, MacKey::Insert).keystroke(),
            "shift-insert"
        );
        assert_eq!(
            chord(false, false, false, true, MacKey::Delete).keystroke(),
            "cmd-backspace"
        );
        assert_eq!(
            chord(false, false, false, false, MacKey::F(3)).keystroke(),
            "f3"
        );
    }

    #[test]
    fn default_bindings_give_a_chord_to_its_first_row() {
        let Bindings {
            bound: bindings,
            conflicts,
        } = bindings(
            OptionLayout::TypesCharacters,
            &crate::formats::shortcuts::Shortcuts::default(),
            |_| true,
        );
        let find = |name: &str| {
            bindings
                .iter()
                .filter(|(id, _)| id.name == name)
                .map(|(_, chord)| chord.keystroke())
                .collect::<Vec<_>>()
        };
        assert_eq!(find("IDM_FILE_SAVE"), ["cmd-s"]);
        assert_eq!(find("IDM_FILE_SAVEALL"), ["shift-cmd-s"]);
        assert_eq!(find("IDM_SEARCH_FINDNEXT"), ["f3"]);
        // ⌘Q is reserved, so Ctrl+Q (comment toggle) moves to ⌃Q.
        assert_eq!(find("IDM_EDIT_BLOCK_COMMENT"), ["ctrl-q"]);
        // Scintilla keys linked to a menu command (scintKeyDefs' last column) follow the menu's.
        // Alt+Backspace (Undo's second key) becomes ⌥⌫, macOS's delete-word: a Scintilla key
        // without ⌘ is an editing key and stays with the base layer (plan, open question 3).
        assert_eq!(find("IDM_EDIT_UNDO"), ["cmd-z"]);
        assert!(
            bindings
                .iter()
                .all(|(_, chord)| chord.keystroke() != "delete")
        );
        assert_eq!(find("IDM_EDIT_REDO"), ["cmd-y", "shift-cmd-z"]);
        assert_eq!(find("IDM_EDIT_SELECTALL"), ["cmd-a"]);
        // Deliberate departures from macOS conventions (06-commands.md, CMD-KEY-1).
        assert_eq!(find("IDM_SEARCH_GOTOLINE"), ["cmd-g"]);
        assert_eq!(find("IDM_SEARCH_REPLACE"), ["ctrl-h"]);
        assert_eq!(find("IDM_EDIT_LINE_UP"), ["shift-cmd-up"]);
        assert_eq!(find("IDM_EDIT_LINE_DOWN"), ["shift-cmd-down"]);
        // One binding per GPUI keystroke: a keypad chord and its main key are one keystroke.
        let mut keystrokes: Vec<_> = bindings
            .iter()
            .map(|(_, chord)| chord.keystroke())
            .collect();
        let count = keystrokes.len();
        keystrokes.sort();
        keystrokes.dedup();
        assert_eq!(keystrokes.len(), count, "a keystroke is bound twice");
        let shared: Vec<_> = conflicts
            .iter()
            .map(|c| (c.keystroke.as_str(), c.kept.name, c.dropped.name))
            .collect();
        // Notepad++'s own defaults meet once, five times over: Ctrl+1..5 (Next style of the nth
        // style) and Ctrl+Numpad1..5 (go to tab n) are one GPUI keystroke each, and the marker
        // rows come first in the table.
        let tabs: Vec<_> = (1..=5)
            .map(|n| {
                let marker = crate::shortcuts::DEFAULT_SHORTCUTS
                    .iter()
                    .find(|row| row.command.name == format!("IDM_SEARCH_GONEXTMARKER{n}"))
                    .map(|row| row.command.name);
                let tab = crate::shortcuts::DEFAULT_SHORTCUTS
                    .iter()
                    .find(|row| row.command.name == format!("IDM_VIEW_TAB{n}"))
                    .map(|row| row.command.name);
                (
                    format!("cmd-{n}"),
                    marker.expect("marker"),
                    tab.expect("tab"),
                )
            })
            .collect();
        let tabs: Vec<_> = tabs.iter().map(|(k, m, t)| (k.as_str(), *m, *t)).collect();
        assert_eq!(shared, tabs);
        // Every bound row of the table, minus those a reserved or shared chord left out.
        let bound = crate::shortcuts::DEFAULT_SHORTCUTS
            .iter()
            .map(|row| row.key)
            .chain(
                crate::shortcuts::SCINTILLA_COMMANDS
                    .iter()
                    .filter(|command| command.menu_command != 0)
                    .flat_map(|command| command.keys.iter().copied()),
            )
            .filter(|key| map(*key, OptionLayout::TypesCharacters).bound().is_some())
            .count();
        assert!(count > 100 && count <= bound, "{count} of {bound}");
    }

    /// Two commands on one keystroke: the first in accelerator order binds it, the other is not
    /// bound and is reported, as the Shortcut Mapper marks a conflict (`ShortcutMapper.h:103-109`).
    /// Keys Notepad++ tells apart that GPUI does not (Ctrl+1, Ctrl+Numpad1) conflict too.
    #[test]
    fn shared_keystrokes_bind_once_and_are_reported() {
        use crate::formats::shortcuts::{CommandKey, Shortcuts};
        let key = |command, ctrl, key| CommandKey {
            command,
            nth: 0,
            key: KeyCombo {
                ctrl,
                alt: false,
                shift: false,
                key,
            },
        };
        let names = |b: &Bindings, keystroke: &str| -> Vec<&str> {
            b.bound
                .iter()
                .filter(|(_, chord)| chord.keystroke() == keystroke)
                .map(|(id, _)| id.name)
                .collect()
        };
        let reported = |b: &Bindings| -> Vec<(String, &str, &str)> {
            b.conflicts
                .iter()
                .map(|c| (c.keystroke.clone(), c.kept.name, c.dropped.name))
                .collect()
        };
        // New (41001) on Ctrl+S: New comes first in the table, so Save loses ⌘S, and says so.
        let file = Shortcuts {
            commands: vec![key(41001, true, b'S')],
            ..Shortcuts::default()
        };
        let b = bindings(OptionLayout::TypesCharacters, &file, |_| true);
        assert_eq!(names(&b, "cmd-s"), ["IDM_FILE_NEW"]);
        assert_eq!(
            reported(&b)[0],
            ("cmd-s".to_string(), "IDM_FILE_NEW", "IDM_FILE_SAVE")
        );
        // The rest are the defaults' own five (above).
        assert_eq!(reported(&b).len(), 6);
        // New on Ctrl+1 and Save on Ctrl+Numpad1 (VK_NUMPAD1): both are GPUI's `cmd-1`.
        let file = Shortcuts {
            commands: vec![key(41001, true, b'1'), key(41006, true, 0x61)],
            ..Shortcuts::default()
        };
        let b = bindings(OptionLayout::TypesCharacters, &file, |_| true);
        assert_eq!(names(&b, "cmd-1"), ["IDM_FILE_NEW"]);
        assert!(
            reported(&b).contains(&("cmd-1".to_string(), "IDM_FILE_NEW", "IDM_FILE_SAVE")),
            "{:?}",
            reported(&b)
        );
        // A command the predicate leaves out takes no keystroke: Open Folder as Workspace (41022)
        // on Ctrl+S leaves ⌘S with Save, and no conflict is reported for it.
        let file = Shortcuts {
            commands: vec![key(41022, true, b'S')],
            ..Shortcuts::default()
        };
        let b = bindings(OptionLayout::TypesCharacters, &file, |id| id.value != 41022);
        assert_eq!(names(&b, "cmd-s"), ["IDM_FILE_SAVE"]);
        assert!(
            reported(&b)
                .iter()
                .all(|(keystroke, ..)| keystroke != "cmd-s")
        );
        // Saved macros and Run commands come after the menu's rows (`shortcut.cpp:731-776`): a
        // macro on Ctrl+S loses ⌘S to Save and is reported; one on a free key is bound by id.
        let combo = |ctrl, alt, shift, key| KeyCombo {
            ctrl,
            alt,
            shift,
            key,
        };
        let saved = |name: &str, key: KeyCombo| crate::formats::shortcuts::Macro {
            name: name.into(),
            key,
            folder: String::new(),
            steps: Vec::new(),
        };
        let file = Shortcuts {
            macros: vec![
                saved("save", combo(true, false, false, b'S')),
                saved("free", combo(true, false, true, b'J')),
            ],
            user_commands: vec![crate::formats::shortcuts::UserCommand {
                name: "run".into(),
                key: combo(true, false, true, b'Y'),
                folder: String::new(),
                command: "true".into(),
            }],
            ..Shortcuts::default()
        };
        let b = bindings(OptionLayout::TypesCharacters, &file, |_| true);
        assert_eq!(names(&b, "cmd-s"), ["IDM_FILE_SAVE"]);
        assert!(reported(&b).contains(&("cmd-s".to_string(), "IDM_FILE_SAVE", "ID_MACRO")));
        let bound = |keystroke: &str| {
            b.bound
                .iter()
                .find(|(_, chord)| chord.keystroke() == keystroke)
                .map(|(id, _)| *id)
        };
        assert_eq!(
            bound("shift-cmd-j"),
            Some(crate::shortcuts::macro_command(1))
        );
        assert_eq!(
            bound("shift-cmd-y"),
            Some(crate::shortcuts::user_command(0))
        );
    }

    /// Two commands on one keystroke: the one earlier in the accelerator table takes it
    /// (`shortcut.cpp:731-748`; `TranslateAccelerator` acts on the first match). The defaults'
    /// Ctrl+1..5 markers precede Ctrl+Numpad1..5 tabs, one GPUI keystroke each; with the markers
    /// left out, as while Tessera does not perform them, the tabs take the keystrokes.
    #[test]
    fn a_shared_keystroke_goes_to_the_first_accelerator_entry() {
        let defaults = crate::formats::shortcuts::Shortcuts::default();
        let owner = |b: &Bindings, n: u8| -> Vec<&str> {
            b.bound
                .iter()
                .filter(|(_, chord)| chord.keystroke() == format!("cmd-{n}"))
                .map(|(id, _)| id.name)
                .collect()
        };
        let all = bindings(OptionLayout::TypesCharacters, &defaults, |_| true);
        let no_markers = bindings(OptionLayout::TypesCharacters, &defaults, |id| {
            !id.name.starts_with("IDM_SEARCH_GONEXTMARKER")
        });
        for n in 1..=5 {
            assert_eq!(owner(&all, n), [format!("IDM_SEARCH_GONEXTMARKER{n}")]);
            assert_eq!(owner(&no_markers, n), [format!("IDM_VIEW_TAB{n}")]);
        }
    }

    /// The file's keys replace the rows they name (SHORT-CMD-1, SHORT-SCI-1): the old key is
    /// gone, the new one is the command's, and a key given to nothing frees the chord.
    #[test]
    fn file_keys_replace_their_rows() {
        use crate::formats::shortcuts::{CommandKey, ScintillaKey, Shortcuts};
        let combo = |ctrl, alt, shift, key| KeyCombo {
            ctrl,
            alt,
            shift,
            key,
        };
        let file = Shortcuts {
            commands: vec![
                // New: Ctrl+N becomes Ctrl+Alt+N.
                CommandKey {
                    command: 41001,
                    nth: 0,
                    key: combo(true, true, false, b'N'),
                },
                // Save: no key.
                CommandKey {
                    command: 41006,
                    nth: 0,
                    key: combo(false, false, false, 0),
                },
            ],
            // Select All (SCI_SELECTALL, linked to IDM_EDIT_SELECTALL): Ctrl+A becomes Ctrl+Shift+A.
            scintilla_keys: vec![ScintillaKey {
                message: 2013,
                menu_command: 42007,
                keys: vec![combo(true, false, true, b'A')],
            }],
            ..Shortcuts::default()
        };
        let bound = bindings(OptionLayout::TypesCharacters, &file, |_| true).bound;
        let find = |name: &str| {
            bound
                .iter()
                .filter(|(id, _)| id.name == name)
                .map(|(_, chord)| chord.keystroke())
                .collect::<Vec<_>>()
        };
        assert_eq!(find("IDM_FILE_NEW"), ["alt-cmd-n"]);
        assert!(find("IDM_FILE_SAVE").is_empty());
        assert_eq!(find("IDM_EDIT_SELECTALL"), ["shift-cmd-a"]);
        assert!(bound.iter().all(|(_, chord)| {
            let key = chord.keystroke();
            key != "cmd-n" && key != "cmd-s" && key != "cmd-a"
        }));
    }
}
