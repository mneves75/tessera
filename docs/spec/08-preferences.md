# 08 — Preferences (M7)

Notepad++ v8.9.9 (`P/` = `PowerEditor/src/`) keeps its preferences in `config.xml`
([02-formats/config.md](02-formats/config.md)) and edits them in the Preferences dialog,
`P/WinControls/Preference/`. Tessera's code: `crates/tessera/src/preferences.rs` (the file and
what it changes), `crates/tessera/src/preferences_dialog.rs` (the dialog) and
`npp_core::preferences` (its pages and controls as data).

## The file (PREF-FILE-1)

- `config.xml` is read at start-up and written at quit (`NppBigSwitch.cpp:3019-3026`) and after
  each control a user changes, through the settings door only (CFG-LOAD-1).
- A file Tessera cannot read gives the defaults and a notice, and is not written over until a
  preference changes (CFG-DEV-3).
- The fields Tessera honors are applied to Zed's user settings at start-up and after each change
  (CFG-APPLY-1); the mapping is in 02-formats/config.md.

## The dialog (PREF-PAGE-1, PREF-CTRL-1..2)

- **PREF-PAGE-1.** Settings > Preferences... (`IDM_SETTING_PREFERENCE`,
  `P/NppCommands.cpp:3509-3519`) opens the dialog, with Notepad++'s 24 pages in its order
  (`preferenceDlg.cpp:313-336`). Each page keeps its nativeLang key (`Global`, `Scintillas`, …).
  Deviation: the dialog is a modal over the window, as the Style Configurator is; Notepad++'s is
  modeless.
- **PREF-CTRL-1.** The controls Tessera performs carry Notepad++'s label and resource ID
  (`preference.rc`, `preference_rc.h`): Editing 1's caret width and blink (`preference.rc:125-133`);
  Margins' line-number Display (`:237`); New Document's format and encoding (`:262-271`;
  ANSI is not offered, the UTF-8 code page makes it UTF-8 with BOM); Indentation's size, tab or
  spaces and auto-indent (`:339-349`); Auto-Completion's enable, kind, "From" and Ignore numbers
  (`:485-502`). A change writes `config.xml` and applies at once, as each sub-dialog applies its
  control when it changes.
- **PREF-CTRL-2.** Every other field of a page's `config.xml` entries is shown disabled, named by
  its entry and attribute, with Tessera's reason as its tooltip (the field table's last column).
  Notepad++'s update checker and auto-updater (`noUpdate`) are listed so: Tessera has no updater
  and reaches no network.
- Settings menu: Preferences... is performed. Edit Popup ContextMenu
  (`NppCommands.cpp:3521-3533`) opens `contextMenu.xml`, which Tessera does not read, so it stays
  disabled; Shortcut Mapper is M5's.
