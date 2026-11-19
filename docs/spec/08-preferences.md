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

## The dialog (PREF-PAGE-1, PREF-CTRL-1..3)

- **PREF-PAGE-1.** Settings > Preferences... (`IDM_SETTING_PREFERENCE`,
  `P/NppCommands.cpp:3509-3519`) opens the dialog, with Notepad++'s 24 pages in its order
  (`preferenceDlg.cpp:313-336`). Each page keeps its nativeLang key (`Global`, `Scintillas`, …).
  Deviation: the dialog is a modal over the window, as the Style Configurator is; Notepad++'s is
  modeless.
- **PREF-CTRL-1.** The controls Tessera performs carry Notepad++'s label and resource ID
  (`preference.rc`, `preference_rc.h`), named by the localization file when one is loaded:
  Editing 1's caret width and blink (`preference.rc:125-133`);
  Margins' line-number Display (`:237`); New Document's format and encoding (`:262-271`;
  ANSI is not offered, the UTF-8 code page makes it UTF-8 with BOM); Indentation's size, tab or
  spaces and auto-indent (`:339-349`); Auto-Completion's enable, kind, "From" and Ignore numbers
  (`:485-502`). A change writes `config.xml` and applies at once, as each sub-dialog applies its
  control when it changes.
- **PREF-CTRL-2.** Every other item of the page, in the order of the localization file's
  `<Dialog><Preference><page>` (L10N-DLG-1), shows with Notepad++'s own label: a group box or
  static text (the `IDC_*` names with `STATIC` or `GB` in `preference_rc.h`) as a heading, any
  other control disabled with a tooltip. The tooltip says Tessera does not perform the control
  and `config.xml` keeps its field (the per-field effects are in 02-formats/config.md); the
  auto-updater (`IDC_AUTOUPDATE_STATIC`, `preference_rc.h:293`) says Tessera has no updater and
  reaches no network. A drop-down's own entries (`<ComboBox>`) are not listed.
- **PREF-CTRL-3.** General's Localization group is performed as the language list
  (L10N-SWITCH-1, chapter 13).
- Settings menu: Preferences... is performed. Edit Popup ContextMenu
  (`NppCommands.cpp:3521-3533`) opens `contextMenu.xml`, which Tessera does not read, so it stays
  disabled; Shortcut Mapper is M5's.
