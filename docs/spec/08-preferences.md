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
- **Tab width hardening.** No tab width above 256 reaches the editor: `config.xml` `TabSetting`,
  a `langs.xml` `tabSettings` and the `tab_size` written to Zed all pass through
  `preferences::tab_settings`, which clamps a larger width to 256. Notepad++ maps only `0` and
  `-1` to 4 (`Parameters.cpp:6428-6430`), draws any width below 1 at 4
  (`ScintillaEditView.cpp:4447`), and keeps a `tabSettings` width to 7 bits
  (`Parameters.h:997-1004`); the upper clamp is Tessera's, the rest is Notepad++'s.
- **No modeline, no `.editorconfig` save rules.** Notepad++ reads neither. Tessera's user settings
  set Zed's `modeline_lines` to 0, and the vendored `language` crate's `merge_with_editorconfig`
  keeps only an `.editorconfig`'s indentation (width clamped to 256), for the opt-in
  `honorEditorConfigIndent` (MAC-ERG-1); its final-newline, trimming, line-ending and line-length
  rules apply nothing, so a save writes no byte Tessera did not ask for.

## The dialog (PREF-PAGE-1, PREF-CTRL-1..3)

- **PREF-PAGE-1.** Settings > Preferences... (`IDM_SETTING_PREFERENCE`,
  `P/NppCommands.cpp:3509-3519`) opens the dialog, with Notepad++'s 24 pages in its order
  (`preferenceDlg.cpp:313-336`). Each page keeps its nativeLang key (`Global`, `Scintillas`, …).
  Deviation: the dialog is a modal over the window, as the Style Configurator is; Notepad++'s is
  modeless. The titled Preferences dialog (`preference.rc:26-29`) fits its editor window in
  either appearance. Its page list and controls scroll within the dialog, and Done closes it.
- **PREF-CTRL-1.** The controls Tessera performs carry Notepad++'s label and resource ID
  (`preference.rc`, `preference_rc.h`), named by the localization file when one is loaded
  (`preference.rc:48-156`, `:157-158`, `:222-271`, `:291-502`, `:505-650`): General's
  localization, tab/status bar, and panel toggles; Toolbar's hide, size and dark-mode icon sets;
  Tab Bar's layout and behaviour; Editing 1's caret width/blink, line-wrap indent, scroll beyond
  last line, right-click selection, drag-and-drop, foreground selection color, current-line
  indicator/width, copy/cut without selection, and toggleable fold commands (virtual space stays
  disabled, and smooth font is a Windows ClearType no-op on macOS); Editing 2's multi-editing;
  Dark Mode's appearance; Margins/Border/Edge's fold margin style, line-number margin/width,
  bookmark margin, Change History margin (`isChangeHistoryEnabled` bit 1; bit 2 in-text stays
  disabled), vertical edge background/columns, border width, padding, and distraction-free width;
  New Document's format, encoding, language, startup document, and first-line tab name; Default
  Directory's open/save directory mode, custom path, and folder-drop behavior; Recent Files
  History; Language's compact menu and SQL backslash escape; Indentation's size, tab/spaces,
  auto-indent, and backspace unindent; Highlighting's Mark All, Smart Highlighting, and Tag
  Matching; Print's line numbers, formfeed, color options, margins, and header/footer parts/fonts;
  Searching; Backup's snapshot mode, timing (shown in seconds, stored in milliseconds), session
  remember/absent entries, backup on save, and custom directory; Auto-Completion's enable, kind,
  "From", ignore numbers, brief list, TAB/ENTER, hints, and auto-insert pairs; Multi-Instance &
  Date's instance mode, date order/custom format, and panel keep flags; Delimiter; Performance's
  large-file restriction and per-feature flags; Cloud & Link's clickable link mode (`0`–`4`,
  independent Enable, No underline, and Fullbox checkboxes) and URI schemes; Search Engine's five
  choices and URL box; and MISC.'s encoding autodetect, document switcher, MRU, sounds, document
  peeker, short title bar, Save All confirm, and FAW symlinks. A change writes `config.xml` (0600
  private) and applies at once, as each sub-dialog applies its control when it changes; text boxes
  write on `EN_CHANGE` within their character limit. Deviation: Search Engine's custom URL box is
  editable whatever the
  choice; Notepad++ disables it unless the custom choice is picked.
- **Appearance.** Dark Mode offers Light mode, Dark mode and Follow macOS
  (`preference.rc:183-185`, `preferenceDlg.cpp:2709-2736`). A choice writes
  `DarkMode enable` and `enableWindowsMode` together, then applies the resulting
  appearance to the editor, toolbar and dialogs (STYLE-APPEAR-1).
- **PREF-SE-1.** Edit > On Selection > Change Search Engine... (`NppCommands.cpp:888-893`) opens
  the dialog at Search Engine (`showDialogByName`). Opening it settles the choice as
  `WM_INITDIALOG` does (`preferenceDlg.cpp:7138-7149`): custom with no URL becomes Google, Bing
  becomes DuckDuckGo. Search on Internet (`NppCommands.cpp:845-885`) builds its URL from the
  choice: DuckDuckGo (and Bing), Google, Yahoo!, Stack Overflow, or the custom URL with its white
  space removed, Google's when it does not start with `http://` or `https://`. Run's variables
  are filled in (`Command::run`), the current word URL-encoded (a deviation: Notepad++ passes it
  raw to `ShellExecute`). It opens the browser only on the user's command.
- **PREF-CTRL-2.** Every other item of the page, in the order of the localization file's
  `<Dialog><Preference><page>` (L10N-DLG-1), shows with Notepad++'s own label: a group box or
  static text as a heading (the `IDC_*` names with `STATIC` or `GB` in `preference_rc.h`, and per
  page the `IDD_*STATIC*` texts, whose ids other pages reuse), any other control disabled with a
  tooltip saying why. Each control has its own reason (`npp_core::preferences::reason`): its
  field's effect where that says why (02-formats/config.md, `config::effect`), else a written
  one: Windows only (touchpad workaround, ClearType, file associations), no macOS counterpart
  (menu bar, tray), Zed draws it its own way (fold markers, invisible characters, gutter widths),
  or not performed yet and what stands instead (such as Change History in-text).
  The auto-updater and its two checks (`IDC_AUTOUPDATE_STATIC`, `preference_rc.h:293`) say Tessera
  has no updater and reaches no network. A drop-down's own entries (`<ComboBox>`) are not
  listed. Test: `every_disabled_control_has_its_own_reason` (no row may carry the unreasoned
  text or a bare "no effect yet").
- **PREF-CTRL-3.** General's Localization group is performed as the language list
  (L10N-SWITCH-1, chapter 13).
- Settings menu: Preferences... and Edit Popup ContextMenu are performed; the latter opens
  `contextMenu.xml` (EDIT-CTX-1, chapter 06). Shortcut Mapper is M5's.
