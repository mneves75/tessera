# 06 — Commands and shortcuts (M5)

Sources at tag `v8.9.9`, paths under `PowerEditor/src/`. Every rule is unverified until its fixture
exists ([14-conformance.md](14-conformance.md)). The file format is
[02-formats/shortcuts.md](02-formats/shortcuts.md); the plan behind these rules is
[docs/specs/m5-commands/plan.md](../specs/m5-commands/plan.md).

## The command funnel (CMD-FUNNEL-1)

Notepad++ performs every command through one switch, `Notepad_plus::command(int id)`
(`NppCommands.cpp:158`), reached by `WM_COMMAND` from the menu, the accelerator table, the toolbar,
macro playback (`shortcut.cpp:1062-1065`) and plugins. After performing it, the same function
appends the id to the macro being recorded when the id is recordable (CMD-REC-1).

Tessera: every menu item and every command shortcut dispatches one action carrying the id,
`NppCommand { id }`. Its handler, in order: (1) checks trust for macro and Run ids (SHORT-TRUST-1),
(2) performs the command, (3) records it (CMD-REC-1). Three ranges are dispatched by range, as
Notepad++ does after its named cases (`NppCommands.cpp:4330-4416`):

| Range | Meaning | Source |
|---|---|---|
| `ID_MACRO` 20000 … `ID_MACRO_LIMIT` | saved macros, by position in `shortcuts.xml` | `resource.h:433`, `NppCommands.cpp:4381-4387` |
| `ID_USER_CMD` 21000 … `ID_USER_CMD_LIMIT` | Run commands, by position | `resource.h:445`, `NppCommands.cpp:4388-4396` |
| `IDM_WINDOW_MRU_FIRST` … `IDM_WINDOW_MRU_LIMIT` | Window menu's open documents | `NppCommands.cpp:4408-4411` |

Performing a command a Zed action does means dispatching that action to the focused element
(`Window::dispatch_action`), as its own key would, so Paste in a focused text field pastes there; the
menu item keeps the action's `OsAction`, so Cut, Copy and Paste still reach native text fields.
With no workspace window, a global handler sends the Zed action to Zed's global handlers (File ›
New, Open). GPUI enables a menu item by its action's type (`Z/gpui/src/platform/app_menu.rs:341`),
so every performed item is enabled while any handler exists, whatever the focus; only `NppMissing`
items stay disabled. Tests `zed_commands_go_through_the_funnel`,
`missing_commands_carry_an_action_nothing_handles`. Trust and recording (steps 1 and 3) come
with tickets 7 and 8.

**Menu rebuild.** GPUI fixes labels and check marks at `set_menus`
(`Z/gpui_macos/src/platform.rs:346`), so `menus::refresh` rebuilds the bar from a `MenuState`
(the active pane's documents, the active one, Begin/End Select's state) after any tab, pane,
title, dirty-flag or window-activation change, and only when that state changed. The Window menu
lists the active pane's documents where the "Recent Window" item stands, at most 40
(`WindowsMenu::initPopupMenu`, `WindowsDlg.cpp:1339-1416`), labelled `npp_core::menu::window_menu_label`;
the active one is checked, and choosing one sends `NppWindowDocument { pos }`, which activates
that tab (`activateDoc`, `Notepad_plus.cpp:4424-4439`). While Begin/End Select is started, its
item is checked and the sibling disabled (`NppCommands.cpp:929-932`); GPUI still sends a disabled
item's action (`Z/gpui_macos/src/platform.rs:1536-1559`), so the handler refuses the sibling
while the other variant is started. AppKit treats a menu named
Window as its `windowsMenu` (`Z/gpui_macos/src/platform.rs:296-298`) and may add its own window
items beside the list; that was not checked live. Tests `window_menu_lists_open_tabs`,
`begin_end_select_selects_a_stream_or_a_rectangle`.

**Begin/End Select** (`ScintillaEditView::beginOrEndSelect`, `ScintillaEditView.cpp:3025-3039`):
the first press stores the caret offset, the second selects from it to the caret, as a stream or,
in column mode, a rectangle of one selection per line between the two display columns, the shape
Sort Lines reads (EDIT-SORT-1). Notepad++ keeps one start per view; Tessera keeps one per editor,
so changing tabs never ends a selection begun elsewhere (deviation). **Column Mode...**
(`NppCommands.cpp:1917-1931`) shows Notepad++'s tip with Tessera's two ways: ⇧⌘-drag or ⌥⇧-click
(`Z/editor/src/editor.rs:4219-4233`), and Begin/End Select in Column Mode. Notepad++'s
Alt+Shift+arrows has no Tessera key, since ⌥⇧ arrows stay macOS's (deviation). Test
`column_mode_shows_its_tip`.

Plugin ranges (`ID_PLUGINS_CMD`, the dynamic range) have no performer (no Windows plugins,
[00-overview.md](00-overview.md)); their ids stay valid in `shortcuts.xml`.

## Greyed items (CMD-STATE-1)

The menu bar and the toolbar grey the items Notepad++ disables by document state
(`npp_core::menu_state::greys`, read from the active window's active document by
`menus::document`). A greyed performed item carries `NppMissing`, since GPUI enables an item by
its action's handler, and keeps its check mark.

| Items | Greyed when | Source |
|---|---|---|
| Save | the document is clean | `checkDocState`, `Notepad_plus.cpp:2769` |
| Save All | no document of the window is unsaved (the scope Save All saves) | `:2754-2770` |
| Move to New Instance, Open in New Instance | dirty, untitled or a session placeholder | `:2771-2772`, `:2828-2829` |
| Read-Only | monitored, or `-fullReadOnlySavingForbidden` | `:2775-2778` |
| Set / Clear Read-Only Flag of All | monitored, or `-fullReadOnlySavingForbidden` | `:2779-2782` |
| Move to Recycle Bin, Open Containing Folder (Explorer, cmd, PowerShell, Folder as Workspace), Reload from Disk, Open in Default Viewer, View Current File in (all four) | the file is not on disk | `:2788-2800` |
| EOL Conversion's Windows, Unix, Macintosh | the document's own EOL | `enableConvertMenuItems`, `:5398-5403` |
| Monitoring | untitled | `:2809` |
| Save As, Rename, Move to Other View, Clone to Other View | a session placeholder (`isInaccessible`) | `:2813-2814`, `:2826-2827` |
| Read-Only Attribute in Windows | untitled or a placeholder | `:2815-2824` |
| Undo, Redo | nothing to undo or redo (`SCI_CANUNDO`, `SCI_CANREDO`, not gated by read-only, `UndoHistory.cxx:561-563`) | `checkUndoState`, `:2832-2836` |
| Cut, Copy | nothing selected while `lineCopyCutWithoutSelection` is off (EDIT-LINECOPY-1) | `checkClipboard`, `:2716-2731` |
| Paste | read-only, or no text on the pasteboard (`SCI_CANPASTE`, `Editor.cxx:2414-2416`, `ScintillaWin.cxx:3031-3035`) | `:2732` |
| Delete, the eight Convert Case items | nothing selected | `:2733-2741` |
| Redact Selection | read-only, or nothing selected | `:2742-2745` |
| Go to Matching Brace, Select All In-between Matching Braces | the caret is not beside a brace with a match, the brace before it first (`findMatchingBracePos`, `:3186-3216`) | `braceMatch`, `:3245-3248`, on `SCN_UPDATEUI` (`NppNotification.cpp:469`) |
| Go to Next Change, Go to Previous Change, Clear All Changes | from the moment `isChangeHistoryEnabled` turns both the margin and the indicator off (0) until the next session (`stopActionUntilNextSession`, `NppBigSwitch.cpp:3625`, `:3641-3647`), at startup (`Notepad_plus_Window.cpp:343`) or from Preferences (`preferenceDlg.cpp:3240`, `:3272`) | `NPPM_INTERNAL_ENABLECHANGEHISTORY`, `NppBigSwitch.cpp:3655-3657` |
| Synchronize Vertical / Horizontal Scrolling, Zoom Sync | one view | `checkSyncState`, `:2864-2866` |
| Start / Stop Recording, Playback, Save Current Recorded Macro, Run a Macro Multiple Times | by the recording | `checkMacroState`, `:2838-2846` |

**When.** Notepad++ rechecks on `SCN_UPDATEUI` (`checkClipboard`, `checkUndoState`,
`NppBigSwitch.cpp:2470-2474`), on buffer activation and save (`checkDocState`,
`Notepad_plus.cpp:7043`, `NppIO.cpp:1898`, `:1989`) and on a read-only change
(`Notepad_plus.cpp:6944-6948`). Tessera: a caret move, a selection or an edit reads the active
editor's part alone (`menu_state::Editor`: the selection, undo, redo, word wrap, the brace match
`matching.rs` records on its own scan, which also rechecks the bar when the match changes) and
rebuilds the bar only when it changed (`menus::editor_changed`), so a caret move that changes
nothing gathers nothing and builds nothing; a save, the dirty flag, the read-only flag, the file,
tabs, panes, docks, window activation and every command through the funnel rebuild it whole, and
only when the whole state changed. Paste reads the pasteboard's types, never its text, on a whole
rebuild, which window activation and every funnel command (Copy included) make, and on the caret
path once the pasteboard's `changeCount` moved since it last read them: macOS sends no
`WM_CLIPBOARDUPDATE`, and `checkClipboard` asks on every `SCN_UPDATEUI` (`Notepad_plus.cpp:2732`),
so a copy made in another application while Tessera is in front shows at the next caret move. Tests
`the_document_greys_the_menu_bar`, `a_caret_move_rebuilds_nothing`,
`the_brace_items_follow_the_caret`, `change_history_off_greys_its_items_for_the_session`,
`a_copy_elsewhere_enables_paste_at_the_next_caret_move`, the `npp_core::menu_state` tests.

Deviations: Zed keeps one read-only flag, so Read-Only is not greyed for a system read-only file
(`:2776`); Copy is not kept enabled for the Find window's field (`allowCopyAction`, `:2722-2727`);
a document too large for brace matching (VIEW-LARGE-1) keeps the brace items enabled, where
Notepad++ keeps whatever state they had (`braceMatch` returns before `enableCommand`,
`:3222-3223`); Encode in ANSI and Convert to ANSI, which Notepad++ greys for good on a UTF-8 system
code page (`Notepad_plus.cpp:726-731`), stay enabled because Tessera performs them in this Mac's
ANSI code page (CFG-DEV-7, [05-encodings.md](05-encodings.md)); opening a menu rechecks nothing,
since GPUI keeps its one `menuWillOpen` callback for itself
(`gpui/src/platform/app_menu.rs:331-338` at v1.28.1) and fixes the items at `set_menus`, so a copy
made elsewhere while a Tessera menu is open shows at the next caret move or activation.

## Checked items (CMD-CHECK-1)

Each item Notepad++ checks with `checkMenuItem`, `CheckMenuItem` or `doCheck` carries its mark
(`MenuState::checks`), and the toolbar's button shows pressed with it (`_toolBar.setCheck`).

| Item | Checked while | Source |
|---|---|---|
| Begin/End Select, in Column Mode | started (the sibling greyed) | `NppCommands.cpp:929-932` |
| Read-Only | Edit › Read-Only is set | `Notepad_plus.cpp:2784-2785` |
| Read-Only Attribute in Windows | never (see deviations) | `:2815-2824` |
| Character Panel, Clipboard History | the panel shows | `NppCommands.cpp:1102-1123` |
| Document List, Folder as Workspace, Document Map, Function List | the panel shows | `:1138-1161`, `:1222-1242`, `:1256-1265`, `:1280-1300` |
| Project Panel 1, 2, 3 | the panel shows | `:1188`, `Notepad_plus.cpp:7910` |
| Define your language... | the dialog shows; closing it unchecks it | `NppCommands.cpp:2052-2053`, `NppBigSwitch.cpp:477-478` |
| Always on Top | set for the window | `NppCommands.cpp:2412-2418` |
| Show Space and Tab, Show End of Line, Show Non-Printing Characters, Show Control Characters & Unicode EOL, Show All Characters | shown (VIEW-SYM-1) | `:2571-2674`, `Notepad_plus.cpp:5366-5371` |
| Show Indent Guide | `indentGuideLine` is `show` | `NppCommands.cpp:2713-2714`, `Notepad_plus.cpp:5375-5376` |
| Word wrap | the active editor wraps | `NppCommands.cpp:2734-2735`, `Notepad_plus.cpp:5381-5382` |
| Show Wrap Symbol | shown | `NppCommands.cpp:2751`, `Notepad_plus.cpp:5383` |
| Zoom Sync, Synchronize Vertical / Horizontal Scrolling | on (VIEW-SYNC-1) | `NppCommands.cpp:2786-2814`, `Notepad_plus.cpp:2855-2858` |
| Monitoring | the document is monitored | `Notepad_plus.cpp:2810-2811`, `:9228-9229` |
| The Encoding menu's radio item | a character set's item for a document in one, else the Unicode mode's (ANSI, UTF-8, UTF-8-BOM, UTF-16 BE BOM, UTF-16 LE BOM); none for UTF-16 without a BOM | `checkUnicodeMenuItems`, `:5406-5457` |
| The Language menu's item | the document's language (LANG-MENU-3) | `checkLangsMenu`, `:2978-3008` |
| The Window menu's document | the active one | `WindowsDlg.cpp:1339-1416` |
| A plugin's item | the plugin checked it (PLUG-MENU-1) | `NppBigSwitch.cpp:3294-3295` |

Tests `check_marks_follow_the_state`, `the_toolbar_follows_the_menu_state`,
`the_encoding_item_is_checked`. Deviations: macOS menus cannot check a submenu, so the parents
`doCheck` marks (Character sets and its group, the Language menu's letter, View › Project Panels,
`checkProjectMenuItem`, `Notepad_plus.cpp:7826-7862`) carry none; Read-Only Attribute in Windows
carries no check on a read-only file, as on the tab menu (VIEW-TABCM-1); the EOL items are greyed,
never checked, as Notepad++'s are (`enableConvertMenuItems`).

## Recordable commands (CMD-REC-1)

While recording, a performed command is appended as a type-2 step (`recordedMacroStep(id)`) when its
id is one of the 194 that `NppCommands.cpp:4418-4644` lists: 191 recorded directly (4421-4612) and
the three Insert Date Time commands (4626-4641), which first remove the two Scintilla steps their own
insertion recorded. Cut, Copy, Paste, Move Line Up and Move Line Down are not recorded as commands
(4615-4621): the Scintilla messages they send are recorded instead. Tessera records Cut, Copy and
Paste as `SCI_CUT`/`SCI_COPY`/`SCI_PASTE` steps for the same reason. The set is generated
(`npp_core::shortcuts::RECORDABLE_COMMANDS`, test `recordable_ids_match_nppcommands`).

## Default shortcuts (CMD-KEY-1)

The defaults are `winKeyDefs` and `scintKeyDefs` (SHORT-DEF-1, SHORT-DEF-2), generated into
`npp_core::shortcuts`. Notepad++'s accelerator table is built from the menu shortcuts, then
macros, Run commands and plugin commands, in that order (`Accelerator::updateShortcuts`,
`WinControls/shortcut/shortcut.cpp:709-784`); no validation is applied to it (731). Scintilla keys
are bound to each editor after `SCI_CLEARALLCMDKEYS`, last row first so the top of the list wins
(`ScintillaAccelerator::updateKeys`, `shortcut.cpp:1122-1149`).

Tessera's keymap (plan, Decisions › Keymap): Zed's defaults are cleared, then two layers are
loaded: Tessera's base (pickers, Tessera's search dialogs, native text editing; no multi-key chords), then
Notepad++'s menu keys through CMD-MAC-1, with the user's `shortcuts.xml` applied to them before
they are mapped (below), so a key the file moves leaves its default chord free. Running plugins'
keys follow, then the Project panels' tree keys in their own context (PRJ-KEY-1), which win only
while a panel has the focus. The menus show the
resulting keys. Macro and Run command keys from the file are not bound yet: their commands have no
menu items until the file is read from the settings folder.

The menu-key layer is `npp_core::keys::bindings`: `winKeyDefs` in accelerator order through
CMD-MAC-1 with the ⌥ rule of `OptionLayout::TypesCharacters`, the class every Apple Latin layout
falls in (no layout detection), followed by every key of a `scintKeyDefs` row linked to a menu
command (its last column, `Parameters.cpp:535-646`), bound to that menu command: Undo, Redo and
Select All have their keys only there, and the accelerator table sees a key before Scintilla
does, so the menu's rows come first. Only a Scintilla key that maps to a ⌘ chord joins: the others
(Delete for Clear, ⌥⌫ for Alt+Backspace's Undo) are editing keys, which stay macOS's own as the
navigation keys do (below). Each chord is written as GPUI keystroke text (`Chord::keystroke`).
GPUI reports a keypad key as its character (`gpui_macos/src/events.rs:360-420`), so a keypad chord
(Ctrl+Numpad+, zoom) binds the main key that types the same character. A keystroke two rows reach
goes to the first, decided after that mapping, so keys Notepad++ tells apart (Ctrl+1, Ctrl+Numpad1)
are never bound twice; each later row of another command is a `ChordConflict` the keymap logs, as the
Shortcut Mapper marks a conflict (`ShortcutMapper.h:103-109`). The first row wins because that is
Notepad++'s rule for two commands on one key: `Accelerator::updateShortcuts` puts every enabled row in
the accelerator table in table order with "no validation performed"
(`WinControls/shortcut/shortcut.cpp:731-748`), and `TranslateAccelerator` acts on the first entry that
matches. Windows documents no tie rule ("About Keyboard Accelerators", Microsoft Learn); Wine's
`NtUserTranslateAccelerator` (`dlls/win32u/menu.c`) stops at the first match, and still takes the key
when that entry's menu item is disabled. Tessera departs on that last point: a command it does not
perform is left out before keystrokes are shared out (above), since its menu item is not merely
greyed but missing. Notepad++'s own defaults meet five times on a Mac, though not on Windows:
Ctrl+1..5 (Next style of the nth style) and Ctrl+Numpad1..5 (go to tab n) are different keys there
and both `cmd-1`..`cmd-5` in GPUI. The markers come first in the table, so they take them once
performed, as M3 performs them: the tabs' Ctrl+Numpad1..5 rows are logged as conflicts (tests
`a_shared_keystroke_goes_to_the_first_accelerator_entry`,
`the_markers_take_cmd_digits_once_performed`). The user's `shortcuts.xml` changes the keys before they are mapped: an
`InternalCommands` row replaces the key of the row it names, so the default key is gone
(SHORT-CMD-1), and a `ScintillaKeys` entry replaces the keys of a Scintilla command linked to a
menu command (SHORT-SCI-1), still through the ⌘-only rule above. A `ScintillaKeys` entry for a
command with no menu link is kept in the file but not bound yet: it needs the Scintilla→Zed action
table at the keymap. The parsed file is the app's `keymap::UserShortcuts`; until it is read from
the settings folder at launch the keys are the defaults. Tests `file_keys_replace_their_rows`,
`shortcuts_xml_layer_replaces_a_default_key`, `default_bindings_give_a_chord_to_its_first_row`,
`chords_read_as_gpui_keystrokes`.

The layers are loaded by `crates/tessera/src/keymap.rs` after `clear_key_bindings`; the base is
`crates/tessera/src/keymap-base.json`, copied from Zed's `default-macos.json` (each group cites
its lines) minus every chord a default takes: ⌘↩ (also in the replace field), ⌃H, ⇧⌘↑ and
⇧⌘↓. A missing command's key is not bound, so it never swallows a keystroke, and it is left out
before keystrokes are shared out, so it never takes one from a performed command (test
`a_missing_command_takes_no_keystroke`). The base also keeps Zed's popup contexts (an inline input,
the completion and code-action menus; `default-macos.json:894-956`), so Enter accepts a completion
rather than inserting a newline (`Editor::newline` would run, `Z/editor/src/input.rs:543-548`;
test `enter_accepts_a_completion`).

Deliberate departures from macOS conventions (coordinator's decision, 2026-11-16): Notepad++'s
bindings win where they meet macOS's. ⌘G is Go To Line, as Ctrl+G is in Notepad++, not Find
Next, which is F3. ⇧⌘↑ and ⇧⌘↓ move lines (Ctrl+Shift+Up/Down), not select to the document's
ends; ⌃H is Replace (Ctrl+H moved off ⌘H, which is Hide), not delete-backward; ⌘↩ is
Notepad++'s, so pickers lose Secondary Confirm and the replace field loses Replace All by key. Tests `keymap_holds_no_zed_binding` (exactly the two layers,
no chord, ⌘C ⌘V ⌘X ⌘Z ⌘A ⌘S ⌘F ⌘W bound), `no_base_binding_shadows_a_default`.

**A menu key over a base key (CMD-KEY-2).** The user's `shortcuts.xml` can put a menu command on
a keystroke the base layer uses: New on Windows Ctrl+Backspace is ⌘⌫, the editor's Delete to
Beginning of Line. GPUI ranks a binding with no context as the deepest context and, at equal depth,
the later one first (`Z/gpui/src/keymap.rs:150-160`); the menu keys have no context and load last,
so the menu key wins wherever the base binding's context holds. Notepad++ has the same order (its
accelerator table sees a key before Scintilla does, `shortcut.cpp:709-784`) and says nothing;
Tessera keeps the order and reports it: `keymap::load` returns every base binding a menu key's
keystroke matches (GPUI's own `KeyBinding::match_keystrokes`), logs each, and the first workspace
window shows them once as a notice. Tests `a_menu_key_on_a_base_keystroke_is_reported`,
`the_defaults_hide_no_base_binding`, `the_hidden_bindings_are_shown_once`.

**Editor navigation keys.** Notepad++'s Scintilla defaults bind Ctrl+← to word left, Home to line
start and so on, the Windows conventions. On macOS the same motions are ⌥← and ⌘←. Tessera keeps
macOS-native navigation from its base layer; a `ScintillaKeys` entry the user's file changes is
applied through CMD-MAC-1 only for a command linked to a menu command, as above (plan, open
question 3; the owner decides after reading
[collisions.md](../specs/m5-commands/collisions.md)).

## From a Windows key to a macOS chord (CMD-MAC-1)

`npp_core::keys` (`crates/npp_core/src/keys.rs`). A Notepad++ key is a `KeyCombo`
(Ctrl, Alt, Shift, virtual key; `WinControls/shortcut/shortcut.h:61-66`).

1. **Modifiers.** Ctrl → ⌘, Alt → ⌥, Shift → ⇧. ⌃ is never produced by this step.
2. **Key.** The virtual key becomes a logical key by its US-layout name, the one Notepad++'s
   Shortcut Mapper shows (`namedKeyArray`, `shortcut.cpp:35-221`): letters, digits, F1–F24, the
   navigation keys, the US punctuation keys (`VK_OEM_1` is `;`, `VK_OEM_2` is `/`, and so on),
   and the numeric keypad. Insert maps to Zed's `insert` key, which a PC keyboard on macOS sends
   as `NSHelpFunctionKey` (Zed v1.28.1 `crates/gpui_macos/src/events.rs:384-385`), so Ctrl+Insert is ⌘Insert. A key
   with no macOS counterpart (`VK_OEM_8`, `VK_OEM_102`, the reserved and OEM-specific codes) has no
   chord: the shortcut is kept in the file and reported as unbound.
3. **Collision rule.** The chord moves to its **⌃ form** when either holds:
   - it is a chord macOS or the app menu reserves (CMD-MAC-2);
   - it holds ⌥ without ⌘ on a character key (letter, digit, punctuation, Space) and the active
     keyboard layout types a character with ⌥ there. Every Apple Latin layout does (⌥C types ç on
     ABC and Brazilian), and on macOS a binding beats ⌥ text input
     (`gpui_macos/src/events.rs:142` at Zed v1.28.1), so binding it would make the character
     impossible to type.

   The ⌃ form replaces ⌘ by ⌃ when the chord has ⌘ (⌘Q → ⌃Q), and otherwise adds ⌃ (⌥C → ⌃⌥C,
   F11 → ⌃F11). A ⌃ chord never types a character.
4. **Unbindable.** When the ⌃ form is itself reserved (⌃↑ is Mission Control), the shortcut is not
   bound, and is reported.
5. **Reporting.** Each moved or unbound shortcut is listed with its Windows and macOS keys: at
   start-up in the log, in the Shortcut Mapper as a marked row, and for the defaults in the
   generated [collisions.md](../specs/m5-commands/collisions.md). Two Windows keys that end on the
   same macOS chord are a conflict (CMD-CONFLICT-1) on the macOS side; the first one in Notepad++'s
   accelerator order is bound.
6. **The file keeps Windows keys.** `shortcuts.xml` stores the virtual key and Notepad++'s three
   modifiers only; ⌃ is never written (plan, open question 4), and a Tessera edit in the Shortcut
   Mapper is stored in Notepad++'s terms ([windows-mapping.md](windows-mapping.md)).

Tests: `ctrl_maps_to_cmd`, `reserved_chords_move_and_are_reported`.

## Reserved chords (CMD-MAC-2)

A chord is reserved when the system takes it before the app sees it, or when it is the standard
app-menu item every Mac app has, so binding it would remove that item's key. The table is
`keys::RESERVED`, one source per row:

| Chord | Owner | Source |
|---|---|---|
| ⌘Q, ⌘H, ⌥⌘H, ⌘M, ⌥⌘M | app menu: Quit, Hide, Hide Others, Minimize | Apple, Mac keyboard shortcuts (support.apple.com/en-us/102650), "Cut, copy, paste, and other common shortcuts" |
| ⌘Tab, ⇧⌘Tab, ⌘\`, ⇧⌘\` | app and window switching | same page; HIG Keyboards (developer.apple.com/design/human-interface-guidelines/keyboards), "Tab", "Grave accent" |
| ⌘Space, ⌥⌘Space, ⌃⌘Space | Spotlight, Character Viewer | support.apple.com/en-us/102650; HIG Keyboards, "Space" |
| ⌥⌘Esc | Force Quit | same |
| ⇧⌘3, ⇧⌘4, ⇧⌘5, ⌃⇧⌘3, ⌃⇧⌘4 | screenshots | same |
| ⌃⌘Q, ⇧⌘Q, ⌥⇧⌘Q | lock screen, log out | support.apple.com/en-us/102650, "Sleep, log out, and shut down shortcuts" |
| ⌥⌘D | show or hide the Dock | support.apple.com/en-us/102650, "Finder and system shortcuts"; HIG Keyboards, "D" |
| ⌃⌘F | full screen | support.apple.com/en-us/102650 |
| ⌃↑, ⌃↓ | Mission Control, App Exposé | support.apple.com/en-us/102650, "Mission Control" |
| ⌃←, ⌃→ | move between spaces | Apple, Work in multiple spaces (support.apple.com/guide/mac-help/mh14112/mac) |
| ⌃F1–⌃F7, ⌃⇧F4, ⌃⇧F6, ⌘F5 | keyboard focus, VoiceOver | HIG Keyboards, "F1"–"F7" |
| F11 | show desktop | HIG Keyboards, "F11" |
| ⌃Space, ⌃⌥Space | previous and next input source | Apple, Use input sources (support.apple.com/guide/mac-help/mchlp1406/mac) |
| ⌥⌘F5 | Accessibility Shortcuts panel | Apple, Accessibility shortcuts (support.apple.com/guide/mac-help/mchlp2975/mac) |

Standard shortcuts that mean the same thing in Notepad++ (⌘S, ⌘N, ⌘F, ⌘Z) are not reserved; they
are the point of the Ctrl→⌘ rule. ⌃Tab and ⌃⇧Tab are not reserved either: the HIG lists them as
moving focus between control groups inside a dialog or table, which the app itself implements, so
the editor window receives them (Notepad++'s Ctrl+Tab lands there, CMD-MAC-1).

## Conflicts (CMD-CONFLICT-1)

As the Shortcut Mapper finds them (`ShortcutMapper::findKeyConflicts`,
`WinControls/Grid/ShortcutMapper.cpp:1422-1615`, equality `isConflict`, `ShortcutMapper.h:103-109`):

- Two keys conflict when Ctrl, Alt, Shift and the virtual key are all equal.
- A key of 0 never conflicts (1425-1426); an entry without a key is skipped (`isEnabled`,
  `shortcut.h:139-141`; for a Scintilla command its first combo, `shortcut.cpp:416-419`).
- The search covers the five tabs in order: Main menu, Macros, Run commands, Plugin commands,
  Scintilla commands (`getTabString`, `ShortcutMapper.cpp:85-108`), and every combo of a Scintilla
  command.
- The entry being tested is skipped only in its own tab, by index (1443-1444): the same index in
  another tab is another entry.
- The report lists each conflict as `<tab>  |  <1-based index>   <name>  ( <keys> )`, a `*` after
  the index for a Scintilla command's second or later combo (1601-1604), entries separated by a
  line break; keys are written `Ctrl+Alt+Shift+<key>` (`Shortcut::toString`,
  `shortcut.cpp:294-311`). The grid marks each conflicting row (`fillOutBabyGrid`, 389-390).

Tessera reports the same set in the same form, on Notepad++'s keys; it then adds the macOS-side
conflicts CMD-MAC-1 creates. Test: `conflicts_match_shortcut_mapper`.

## The Shortcut Mapper (CMD-MAP-1)

Settings › Shortcut Mapper... (`IDM_SETTING_SHORTCUT_MAPPER`, `NppCommands.cpp:3498-3508`;
`WinControls/Grid/ShortcutMapper.cpp`) opens on the Main menu tab; the Macro and Run menus'
"Modify Shortcut/Delete..." items open it on the Macros or Run commands tab
(`IDM_SETTING_SHORTCUT_MAPPER_MACRO`, `_RUN`, `menuCmdID.h:617-618`).

- **Tabs and rows** (`fillOutBabyGrid`, 305-535): Main menu (name, key, category), Macros, Run
  commands, Plugin commands (the running plugins' commands with their key and module, 470-492;
  Modify and Clear write SHORT-PLUGIN-1 entries and rebind the key), Scintilla commands (every combo,
  `" / "`-joined). A row with a key conflict is marked (389-513, CMD-CONFLICT-1).
- **Filter** (`isFilterValid`, 231-303): the text is split at spaces and lowercased; a row shows
  when every word is in its lowercased name or key text.
- **Buttons per tab** (305-535):

  | Tab | Modify | Clear | Delete |
  |---|---|---|---|
  | Main menu | yes | yes | no |
  | Macros, Run commands | with rows | with rows | with rows |
  | Plugin commands | with rows | with rows | no |
  | Scintilla commands | yes | no | no |

- **Modify** (945-1100) opens the Shortcut dialog (`Shortcut::run_dlgProc`,
  `shortcut.cpp:534-706`), with a name field for a macro or Run command (`_canModifyName`,
  `shortcut.h:310`, 320); OK is disabled while the name is empty or the key is not valid
  (`shortcut.cpp:552`): a letter, digit, Space, CapsLock, Backspace or Enter needs Ctrl or Alt
  (`Shortcut::isValid`, `shortcut.h:128-138`). The dialog shows the key's conflicts as it changes
  (`updateConflictState`, `shortcut.cpp:518-532`). **Clear** (822-943) sets the key to none; for a
  Scintilla command it is not offered. **Delete** (1103-1245) asks "Are you sure you want to delete
  this shortcut?" / "Are you sure?" (1111-1112), then removes the macro or Run command, which
  renumbers the ones after it.
- **Info line** (`BGN_ROWCHANGED`, 1328-1386): the selected row's conflict report, or "No shortcut
  conflicts for this item.".
- **Right-click menu** (`BGN_CELLRCLICKED`, 1256-1306): a right click selects the row under the
  mouse (BabyGrid's `WM_RBUTTONUP` moves the cursor row, `BabyGrid.cpp:2120-2135`) and shows
  Modify, Delete and Clear (nativeLang `ModifyContextMenu`, `DeleteContextMenu`,
  `ClearContextMenu`), which act as the buttons do. With no row all three are disabled; otherwise
  Modify is on, Clear is on except on the Scintilla commands tab, and Delete is on only on the
  Macros and Run commands tabs. The grid has no column sorting: no header click sorts it.

Tessera (`crates/tessera/src/shortcut_mapper.rs`, rows and edits in
`npp_core::shortcut_mapper`): every change is written to `shortcuts.xml` at once through the
settings door (`user_shortcuts::change`), with its HMAC stored (SHORT-TRUST-1), and the keymap and
menus are rebuilt; Notepad++ writes the file at exit. The conflict lines are Notepad++'s report
(CMD-CONFLICT-1), then the macOS side: a key CMD-MAC-1 moves to its ⌃ form or cannot bind, a base
binding the chord hides (`keymap::hides`, CMD-KEY-2), and, when Notepad++ finds no conflict, a
menu command that takes the same Mac keystroke after mapping (`keymap::menu_layer`); a conflicting
key is bound to one command only. Deviation: the key is one text field in Notepad++'s own form
(`Ctrl+Alt+Shift+F5`, several `" / "`-separated for a Scintilla command; `keys::parse_key_string`)
instead of three checkboxes and a key list; the right-click menu's labels are English only, as
the rest of the Mapper is. Wave C1's report listed column sorting as left out; that was a mistake,
since Notepad++ v8.9.9's Mapper has none, so Tessera adds none. Tests
`five_tabs_list_their_commands`, `filter_keeps_rows_matching_every_word`,
`modify_clear_and_delete_change_the_model`, `key_strings_round_trip`, `letters_need_ctrl_or_alt`,
`right_click_menu_follows_the_tab` (`npp_core`), `modify_writes_file_and_rebinds`,
`conflict_shown_not_bound`, `right_click_menu_offers_modify_delete_clear`.

## Modal dialogs (CMD-DIALOG-1)

Notepad++'s `StaticDialog`s with fields are Zed workspace modals (`Workspace::toggle_modal`), built
from `crates/tessera/src/dialog.rs`: a titled frame, labelled rows, boxed one-line fields and
text boxes, choice buttons for radio groups and combo boxes, checkboxes, and an error line where
Notepad++ shows a balloon tip. Enter is `menu::Confirm` (OK) and Escape `menu::Cancel` from the base
keymap; Tab and ⇧Tab (`menu::SelectNext`, `SelectPrevious`) move between the fields. The Column
Editor (EDIT-COLED-1) is the first; the hash dialogs use the same pieces.

## The ? menu's dialogs (CMD-HELP-1)

- **Debug Info...** (`NppCommands.cpp:3735-3742`, `AboutDlg.cpp:272-600`, dialog
  `Notepad_plus.rc:1425-1434`): an alert titled "Debug Info" with Notepad++'s lines macOS has an
  answer for, in its order: the version and architecture, "Zed included" where Notepad++ names
  Scintilla, Path, Command Line, OS Name and Version, and "Plugins: none" (`npp_core::about`). Build
  time, compiler, bundled libraries, admin, cloud, Windows rendering and display lines and the ANSI
  code page are left out. "Copy debug info to clipboard" copies the text (`AboutDlg.cpp:644-651`)
  and, unlike Notepad++'s, closes the alert. Tests `debug_info_lists_notepad_plus_plus_lines_macos_has`,
  `debug_info_and_arguments_show_their_text`.
- **Command Line Arguments...** (`NppCommands.cpp:3804-3808`, `AboutDlg.cpp:706-760`): Notepad++
  shows its own usage, and so does Tessera: `COMMAND_ARG_HELP` with "Tessera" and macOS example
  paths; 11-cli-and-launch.md says what each flag does. Tests `command_line_help_is_notepad_plus_plus_usage`,
  `debug_info_and_arguments_show_their_text`.

## Show Symbol (VIEW-SYM-1)

- **Show End of Line** (`NppCommands.cpp:2587-2603`) flips its check and every view's
  `SCI_SETVIEWEOL` (`ScintillaEditView.h:428-430`). Scintilla then draws the bytes each line really
  ends with, CR and LF as their control-character names (`scintilla/src/PositionCache.cxx:713`),
  so a mixed document shows CR LF, LF and CR on its own lines. Tessera takes each break's ending
  from M1's registry (`Format::eol` and its exceptions, `npp_core::symbols::eol_marks`), never
  from Zed's one line ending per buffer, and draws it as an inlay after the line's text, which the
  caret steps over (`command_seams::eol_inlays_do_not_take_the_caret`). Every full editor of a
  document keeps its own marks and redraws them on every edit, reload, encoding change or EOL
  conversion of its buffer. Tests `mixed_endings_show_their_own_mark`,
  `npp_core::symbols::tests`.
- **Show All Characters** (`NppCommands.cpp:2666-2685`) sets every symbol to the opposite of its
  own check; Show Space and Tab and Show End of Line each recompute that check (2579-2582,
  2598-2601). All three items carry their check marks. Test
  `all_characters_sets_both_and_follows_them`.
- Each symbol's state, Show Indent Guide's and the zoom are `config.xml`'s `ScintillaPrimaryView`
  values (`feedScintillaParam`, `Parameters.cpp:7214`, `:7288`, `:7305-7333`): read at launch,
  kept on each toggle and written at exit (`writeScintillaParams`, `:7585-7608`); off by default
  except Show Control Characters & Unicode EOL and Show Indent Guide. The zoom is the buffer
  font's change in points (`SCI_SETZOOM`, `Notepad_plus.cpp:411-413`, `:5934-5935`); Zed's zoom
  steps are whole pixels, so a written zoom is rounded to the nearest point, and `zoom2` is
  written equal to `zoom` (VIEW-SYNC-1). Show Indent Guide is Tessera's, setting Zed's
  `indent_guides.enabled` for every view (`NppCommands.cpp:2709-2718`), where Zed's
  `ToggleIndentGuides` toggled one editor. Tests `view_toggles_are_kept_in_config`,
  `config_view_state_applies`, `zoom_is_read_and_written`.
- VIEW-EOL-2: `eolMode` (`Parameters.cpp:7315-7318`, `Parameters.h:929-930`; `setCRLF`,
  `ScintillaEditView.cpp:1656-1701`) draws the mark in a rounded box (1, the default; 3) or as
  plain text (0; 2), and with 2 or 3 in *EOL custom color*'s `fgColor` (`liteGrey` where the
  styles set none): the box's fill, or the text's colour when plain. Another number is the
  default. The vendored `editor`'s line-end inlay reads `EolMarkLook`, which
  `representations::apply` sets from `config.xml` and again after the styles change. Tests
  `the_eol_mode_chooses_box_and_colour`,
  `the_eol_mode_draws_the_mark_as_notepad_plus_plus_draws_it`.
- VIEW-EOL-3: a CR LF break draws two labels, CR then LF, as Scintilla draws one representation
  for each character (`setCRLF`, `ScintillaEditView.cpp:1690-1699`). Test
  `a_cr_lf_break_draws_a_cr_label_and_an_lf_label`.
- Departures: each label is Zed's small rounded inlay with a gap before it, its text in the theme's muted colour
  (Scintilla's blob draws the text in the background colour). Every redraw reads the whole
  document, which a very large file will feel while marks are shown.

## Non-printing characters and the wrap symbol (VIEW-NPC-1 to VIEW-NPC-3, VIEW-WRAPSYM-1)

- **Show Non-Printing Characters** (`NppCommands.cpp:2606-2625`) and **Show Control Characters &
  Unicode EOL** (`:2628-2663`) flip their checks and redraw every view; All Characters' check
  follows them (`allChecked`), and All Characters sets both. Scintilla draws each character of
  `g_nonPrintingChars` (`ScintillaEditView.cpp:279-329`: NBSP, the fixed-width spaces, ZWSP and
  the joiners, the bidi and format marks, BOM) as its abbreviation while Non-Printing is on, and
  as its glyph otherwise (`showNpc`, `:3395-3428`); each of `g_ccUniEolChars` (`:208-277`: C0
  except tab, LF and CR, DEL, C1, NEL, LS and PS) as its abbreviation while Control Characters is
  on, and as nothing otherwise (`showCcUniEol`, `:3430-3473`). Defaults: Non-Printing off,
  Control Characters on (`Parameters.h:931-936`). `npp_core::symbols::drawn` holds both tables;
  the vendored `editor`'s representations hook (`invisibles.rs`) asks it before Zed's own choice,
  so a control character shows its name, not Zed's control picture. A character Tessera draws
  no label for keeps Zed's choice: an invisible one stays a visible placeholder. Bidi controls
  and tag characters are always their labels (CFG-DEV-9, `always_shown`), and any character the
  hook answers for is drawn even inside a grapheme, as Scintilla's representations are, except a
  tag of an RGI emoji tag sequence (England, Scotland, Wales), which draws as its emoji (the vendored editor's drawn-alone
  hook asks `in_emoji_tag_sequence`). Tests `an_emoji_tag_sequence_draws_as_its_emoji`,
  `only_a_valid_emoji_tag_sequence_hides_its_tags`,
  `characters_are_drawn_as_notepad_plus_plus_represents_them`,
  `bidi_controls_and_tags_are_always_shown`,
  `non_printing_characters_are_drawn_as_notepad_plus_plus_draws_them`.
- VIEW-NPC-3: `npcMode` (`Parameters.cpp:7324-7327`, `Parameters.h:932-933`) picks which column
  of the tables a shown non-printing character draws: itself (0), its abbreviation (1, the
  default) or its code point, `U+00A0` (2); another number is the default. A control character
  or Unicode EOL draws the same column only with `npcIncludeCcUniEOL`, and its abbreviation
  otherwise (`showCcUniEol`, `:3436`). `npcCustomColor` (`setNpcAndCcUniEOL`, `:1703-1745`)
  gives the shown non-printing characters, and the shown controls when included, *Non-printing
  characters custom color*'s `fgColor` (`liteGrey` where the styles set none) as their box's
  colour, through the vendored `editor`'s colour hook. A change of mode re-wraps as VIEW-NPC-2
  says; a change of colour only redraws. Tests
  `the_npc_mode_fields_choose_the_label_and_colour`,
  `the_npc_custom_colour_and_modes_reach_the_editor`.
- VIEW-NPC-2: a change of either check, or All Characters, re-wraps every open document at once:
  Notepad++ sets the new representations and redraws (`ScintillaEditView.cpp:3395-3473`), and
  Scintilla wraps by the width it draws, so a line of labels wraps to more rows, or fewer when
  they are hidden. Zed's wrap map keeps its rows until an edit or a new width, so Tessera clears
  each document's wrap width and the editor sets it again at its next layout, as a window resize
  does (`representations::rewrap`). Test `a_show_symbol_change_rewraps_the_lines_at_once`.
- **Show Wrap Symbol** (`NppCommands.cpp:2747-2752`) flips `SC_WRAPVISUALFLAG_END`
  (`ScintillaEditView.h:500-503`): with word wrap on, each row that continues on the next ends in
  a wrap mark near the right border. The vendored `editor`'s `WrapIndicator` hook (`element.rs`)
  hands Tessera each such row; Tessera paints ↵ there in the theme's invisibles colour. Off at
  launch. Test `the_wrap_symbol_is_drawn_at_each_wrapped_row`.
- The three are view state: `tessera-cli run` performs them, plugins may not. The checks last the
  session and are the process's (the editor's hooks have no app context).
- Departures: an abbreviation is drawn as Zed draws an invisible, the label in a hint-coloured
  box, not Scintilla's blob in the style's foreground; with
  Non-Printing off, a no-break space and the other non-printing characters keep Zed's
  placeholder, not their plain glyph, and bidi controls and tags stay labelled (CFG-DEV-9)
  (`setNpcAndCcUniEOL`, `:1704`); a bidi control or tag drawn by CFG-DEV-9 while Non-Printing is
  off takes no custom colour; the wrap mark is ↵,
  where Scintilla draws its own bent arrow.

## The toolbar (VIEW-TOOLBAR-1)

Notepad++'s toolbar sits in the top rebar under the menu bar (`Notepad_plus.cpp:794-799`); on
macOS the menu bar is the screen's, so Tessera's toolbar runs along the top of each window, above
the tabs and panels, as the workspace's title bar item (`toolbar.rs`, `npp_core::toolbar`).

- **Buttons.** `toolBarIcons`' 34 buttons and 7 separators in its order
  (`Notepad_plus.cpp:110-184`): New, Open, Save, Save All, Close, Close All, Print | Cut, Copy,
  Paste | Undo, Redo | Find, Replace | Zoom In, Zoom Out | Synchronize Vertical and Horizontal
  Scrolling | Word wrap, Show All Characters, Show Indent Guide | Define your language, Document
  Map, Document List, Function List, Folder as Workspace | Monitoring | Start Recording, Stop
  Recording, Playback, Run a Macro Multiple Times, Save Current Recorded Macro. Each sends its menu
  item's `IDM_*` command through the funnel (`menus::run`, CMD-FUNNEL-1), so it records into a
  macro as the menu item does, and its tooltip is the menu item's label
  (`ToolBar::getNameStrFromCmd`).
- **Greyed** as the menu item is (`enableCommand(…, MENU | TOOLBAR)`): a command Tessera does not
  perform and every item the menu state greys (CMD-STATE-1). **Pressed** while the menu item is
  checked (`_toolBar.setCheck` beside each `checkMenuItem`, CMD-CHECK-1): Word wrap, Show All
  Characters, Show Indent Guide, the sync buttons, Define your language, Document Map, Document
  List, Function List, Folder as Workspace and Monitoring. The state is the menu bar's, which
  follows the active window. Test `the_toolbar_follows_the_menu_state`.
- **Hidden** by `toolbarButtonsConf.xml` in the settings folder (CFG-TOOLBAR-1), read once at
  start-up as Notepad++ reads it (`Parameters.cpp:1661-1673`, `Notepad_plus.cpp:208-214`),
  through the settings door and bound to `MAX_FILE_BYTES` (`npp_core::toolbar::hidden_buttons`;
  `ToolBar::initHideButtonsConf`, `ToolBar.cpp:106-149`): `<NotepadPlus><ToolbarButtons><Standard
  hideAll="yes">` hides every button and separator; otherwise each `<Button hide="yes">` hides
  the entry at its `index` (separators counted) when its `id` is that entry's command (`0` for a
  separator), as `TBSTATE_HIDDEN` does (`:317`). A missing file, one too large, or one that does
  not parse hides nothing: pugixml's failed load drops the document (`Parameters.cpp:1667-1672`).
  Tessera never writes the file. Not applied: the `ToolBarIcons icoFolderName` custom icons
  (`ToolBar::initTheme`, `ToolBar.cpp:176-250`), since GPUI decodes an `.ico` through the `image`
  crate with no size limit Tessera can set (`Z/gpui/src/platform.rs:3363-3380`), so a bound read
  of the file still leaves an unbounded decode of a user-supplied image; and the `Plugin`
  section, since plugins add no toolbar buttons (ADR 0020). Tests
  `toolbar_buttons_conf_hides_buttons` (both crates), `only_a_read_names_the_file`.
- **Shown** unless `ToolBar visible` is `no` (`Parameters.cpp:6063`, `Notepad_plus.cpp:785`,
  `:799`; Preferences › Toolbar › Hide, `NPPM_HIDETOOLBAR`, `preferenceDlg.cpp:1174-1178`).
- **Icon set.** Notepad++ draws the set of `DarkMode lightToolBarIconSet` in light mode and
  `darkToolBarIconSet` in dark mode (`NppDarkMode::getToolbarIconInfo`, `NppDarkMode.cpp:582-596`,
  `Notepad_plus.cpp:783-784`; defaults standard and small, `Parameters.h:687-688`), and only writes
  `ToolBar`'s text from it at exit. The large sets (1, 3) draw 32-point icons and the others
  (0, 2, 4) 16-point ones (`ToolBar.cpp:267`, `:572`). Preferences › Toolbar's five radio buttons
  write the field of the mode Tessera paints in (`NppDarkMode::setToolbarIconSet`,
  `preferenceDlg.cpp:1181-1216`).
- **Icons.** Every command is drawn as an icon, as in Notepad++'s toolbar bitmap buttons
  (`WinControls/ToolBar/ToolBar.cpp:315-320`). Tessera uses Zed's icons and supplies its own
  glyphs where needed. The command name is available as a tooltip and accessibility label.
- When the window is too narrow, the toolbar keeps the fitting commands in order and puts the
  remaining suffix behind a chevron. The menu uses the labels, enabled and checked state, and
  dispatch of the toolbar commands (`NppNotification.cpp:1339–1345`,
  `WinControls/ToolBar/ToolBar.cpp:655–689`).
- Departures: the small, Fluent and standard sets differ only in size, since Tessera ships none of
  Notepad++'s icon images, and the Fluent colours (`fluentColor`, `fluentCustomColor`,
  `fluentMono` and `DarkMode`'s `*TbFluent*`) have no effect; the toolbar does not dock or wrap into a
  rebar band of its own. Tests
  `the_toolbar_follows_config_xml`, `npp_core::toolbar` tests
  (`the_buttons_are_notepad_plus_plus_s_in_its_order` reads the table from the clone),
  `the_toolbar_icon_sets_write_the_mode_s_field`.

## The tab bar's settings (VIEW-TABBAR-1)

config.xml's `TabBar` (`Parameters.cpp:6115-6167`; Preferences › Tab Bar) and `DarkMode
darkTabUseTheme` (`:7090`), read by `npp_core::tab_bar::Look` and applied by
`commands::tab_colours` through two hooks in the vendored `workspace` pane (`TabBarLook`,
`TabTint`) and one in the vendored `ui` tab (`LargeTabs`); every change applies at once.

- `dragAndDrop`: off, a tab cannot be dragged (`TabBar.cpp:883-888`).
- `drawTopBar`: the active tab has a bar along its top, *Active tab focused indicator* while its
  view has the focus and *Active tab unfocused indicator* otherwise (`TabBar.cpp:1545-1572`,
  `Notepad_plus.cpp:6705-6716`), or its tab colour's hue; off, none, coloured or not.
- `drawInactiveTab`: inactive tabs take *Inactive tabs*' background; off, the active tab's
  (`TabBar.cpp:1575-1590`). A tab colour fills an inactive tab either way.
- `darkTabUseTheme`: in dark mode the inactive tabs take *Inactive tabs*' background only when it
  is on; off, dark mode's colour, which is Zed's dark theme's (`TabBar.cpp:1459-1464`).
  `lightTabUseTheme` is read only in dark mode (`NppDarkMode::useTabTheme`, `NppDarkMode.cpp:663-666`),
  so it changes nothing in Notepad++ or here.
- `reduce`: off, tabs and their bar are taller in Notepad++'s proportion, 25 to 22
  (`g_TabHeightLarge`, `Notepad_plus.cpp:466`).
- `pinButton`: every tab has a pin button that pins or unpins it, next to its close button,
  and a pinned tab can still be closed (`TabBar.cpp:1632-1700`); off, no tab has one.
  `showOnlyPinnedButton`: an unpinned tab has none (`:1679-1683`, `:849-866`).
- `doubleClick2Close`: a double click on a tab closes it (`TCN_TABDELETE`, `TabBar.cpp:1215-1229`)
  through `fileClose` (`NppIO.cpp:1139-1185`): an unsaved document asks `doSaveOrNot`'s
  `Save file "<name>" ?` (`Notepad_plus.cpp:2585-2629`), Cancel keeps the tab, No closes it with
  no reload, and a document the other view shows too asks nothing (`commands::close::close_tab`).
  The close button and a middle click, pinned tab or not, are the same `TCN_TABDELETE`
  (`TabBar.cpp:1120-1132`, `:1204-1212`; VIEW-CLOSE-1).
- `quitOnEmpty`: closing the last document of the window, after the new document takes its
  place, sends File › Exit (`NppIO.cpp:957-964`). Each window stands for a Notepad++ instance
  ("Open in New Instance" opens one), and `IDM_FILE_EXIT` ends only its own: in the last window it
  is Tessera's quit sequence (VIEW-QUIT-1, ADR 0015), and any other window closes as its close
  button closes it.
- `tabCompactLabelLen`: a file name longer than it shows its first characters and `...`
  (`_compactFileName`, `Buffer.cpp:294-305`, `PathCompactPathExW` on a bare name).
- `multiLine` (Preferences › Tab Bar › Multi-line): the tabs wrap into rows, pinned ones first,
  so every tab stays in view, the bar's buttons beside the first row and its drop target ending
  the last (`TCS_MULTILINE`, `TabBar.cpp:64`); off, one row that scrolls sideways. Notepad++'s
  tab control moves the active tab's row next to the document; Tessera keeps the rows in tab
  order.
- `vertical` (Preferences › Tab Bar › Vertical): the tabs stand in a column on the document's
  left, one under another, whatever `multiLine` says (`TCS_VERTICAL | TCS_MULTILINE`,
  `TabBar.cpp:58`), the bar's buttons on top and the unpinned tabs scrolling up and down. A
  change of layout scrolls the active tab into view. Departures: the labels stay upright, where
  Notepad++ turns them 90 degrees (`lfEscapement = 900`, `TabBar.cpp:406-407`), since GPUI draws
  no turned text, so the column is as wide as the longest label, at most 20 rem; Notepad++ wraps
  a full column into another, Tessera's scrolls.
- `ScintillaPrimaryView borderWidth` (0 to 30, Preferences › Margins/Border/Edge › Border Width):
  the editor stands that many pixels in from the tab bar and from the view's other three sides,
  and touches them while the tab bar is hidden (`DocTabView::reSizeTo`, `DocTabView.cpp:263-284`).
  The incremental search bar stays outside the gap, as it sits in Notepad++'s rebar.
- Departures: Notepad++ also draws the tab's text in *Active tab text* and *Inactive tabs*' colour,
  and `reduce` changes the tab font too; Tessera keeps Zed's text colours and font. Shift+wheel
  moving a tab (`TabBar.cpp:726-760`) has no Zed counterpart. Tests
  `the_tab_bar_follows_config_xml`, `tab_tints_follow_draw_top_bar_and_draw_inactive_tab`,
  `closing_the_last_document_quits_when_config_says`,
  `closing_the_last_document_of_one_of_two_windows_closes_that_window`,
  `a_double_click_on_a_dirty_tab_asks_before_closing_it`, `closing_one_tab_of_a_clone_asks_nothing`,
  `the_editor_keeps_border_width_from_the_tab_bar`, `the_tabs_wrap_into_rows_with_multi_line`,
  `the_tabs_stand_beside_the_document_with_vertical`, `npp_core::tab_bar` tests.


## The window title (VIEW-TITLE-1)

`Notepad_plus::setTitle` (`Notepad_plus.cpp:4360-4394`): `*` while the active document is
unsaved, its file name when config.xml's `titleBar short` is yes (`Parameters.cpp:6890`;
Preferences › MISC. › Show only filename in title bar) and its full path otherwise, then
` - Tessera` in place of Notepad++'s window class. An untitled document shows its name. The
vendored workspace asks `title::title` through its `WindowTitle` hook (portability ledger), and
again when a document turns dirty or clean. Departures: the `[Administrator]` mark and the
command line's `-titleAdd` have no Tessera counterpart. Test `the_title_follows_title_bar_short`.

## Peeking at a tab's document (VIEW-PEEK-1)

With config.xml's `MISC docPeekOnTab` (`Parameters.cpp:7002`; Preferences › MISC. › Peek on
tab), hovering a tab whose document neither view shows opens a peek at it in place of the tab's
tooltip (`TCN_MOUSEHOVERING`, `NppNotification.cpp:684-716`; `DocumentPeeker::doDialog`,
`documentSnapshot.cpp:46-95`): its lines from the one its view last showed at the top, in the
buffer's font, with no caret or margin; hovering the active tab shows the tooltip. The vendored
pane asks the `TabPeek` hook (portability ledger), set by `commands::tab_colours::peek`.

## Text direction

View › Text Direction RTL and Text Direction LTR set the active document's base direction.
The two views of a cloned document share it. A new or normally opened document takes its
default from the active language and its `editZoneRTL` override. The session restores the
saved direction in view order
(`NppCommands.cpp:4096–4116`, `ScintillaComponent/ScintillaEditView.cpp:4544–4596`,
`localization.cpp:149–162`, `NppIO.cpp:2619,2761`).

Core Text shapes the rows, using their font runs and tab widths. Selection, hit testing,
wrapping and the Document Map share the direction, with the gutter on the right in RTL.
Left, Right and their word and selection variants use the direction's logical Scintilla
messages. On macOS, Option–Shift–Left and Right extend word selection. The keyboard keeps
that mapping in both directions. Tests exercise Core Text row geometry and session restore.
See [document direction](../specs/text-direction/spec.md).
Departures: the peek shows 20 lines of up to 100 characters in plain text, where Notepad++'s is a
read-only Scintilla view with the document's styles, folds and wrapping, sized to the view.
The independent `docPeekOnMap` preference previews the inactive tab in the visible Document Map
(DM-PEEK-1, `NppNotification.cpp:718–763`). Both previews can appear together.
Test `a_hovered_tab_peeks_at_its_document`.

## Tab colours (VIEW-TABCOL-1)

- **View › Tab › Apply Color 1–5** and **Remove Color** (`NppCommands.cpp:1307-1325`) give the
  active tab of the active view one of five colours, or none; each tab of each view holds its
  own (`DocTabView::setIndividualTabColour`), so a document's clone in the other view keeps its
  own colour. The tab bar draws it as `TabBar::drawItem` does (`TabBar.cpp:1535-1600`): an
  inactive tab is filled with the hue (`getIndividualTabColor(.., false)`), the active tab keeps
  its background and its top bar takes the saturated hue (lightness 140, saturation +30; dark
  146 and +100; `Parameters.cpp:9440-9466`). The hues are the `bgColor` of the styles' "Tab color
  1"–"5" ("Tab color dark mode 1"–"5" for the dark styles, `stylers.model.xml:2019-2028`;
  `initTabCustomColors`, `Parameters.cpp:9361-9426`), else `Parameters.h:1864-1865`'s, converted
  with the shell's 0–240 HLS (`npp_core::theme::Hls`). The colour is kept in session.xml's
  `tabColourId` (03-editing.md). The Document List fills the tab's row with the inactive hue
  (07-panels, DL-COLOUR-1); the Windows dialog shows none, as in Notepad++ (WIN-DLG-1).
- Zed's tab sets its own background, so Tessera vendors `ui` (`Tab::tint`) and `workspace`
  (`Pane::render_tab` asks the `TabTint` global) with one hook each (portability ledger).
- They are view state: `tessera-cli run` performs them (ADR 0021) and plugins may not
  (`plugins::PLUGIN_COMMANDS`).
- Departures: Notepad++'s hovered inactive tab is drawn lighter; Zed's hover is kept. The top
  bar takes the unsaturated hue while its view is not focused, as in Notepad++. The Document List's colour (`setItemColor`) is not drawn. Tests
  `tab_colours_tint_inactive_tabs_and_bar_the_active_one`, `tab_colours_come_from_the_styles`,
  `a_saturated_tab_colour_and_the_default_hues`, `load_session_restores_view_state`.

## Summary (VIEW-SUM-1)

View › Summary... (`NppCommands.cpp:2831-2906`) shows an alert titled "Summary". For a document
saved on disk (`getFileLength` is not -1, `Buffer.cpp:616-631`) it starts with the full path and
the created and modified times (`Buffer::getTimeString`, `Buffer.cpp:633-651`: short date, space,
time with seconds, in the user's locale). Then:

- Characters (without line endings): `getCurrentDocCharCount` (`Notepad_plus.cpp:4509-4560`). In
  UTF-8 and UTF-8 with BOM, the characters other than CR and LF; in any other mode, the document's
  bytes less one or two (the EOL mode's width, not each break's) per line after the first.
- Words: matches of ``[^ \t\\.,;:!?()+\r\n\-\*/=\]\[{}&~"'`|@$%<>\^]+`` (`wordCount`, 4590-4596).
- Lines: `SCI_GETLINECOUNT`, breaks plus one; CR LF, LF and a lone CR each end a line.
- Document length: `SCI_GETLENGTH`, the UTF-8 bytes Scintilla holds, every break as its own bytes;
  not the file's size, so a UTF-16 or code-page file counts its UTF-8 form.
- "N selected characters (B bytes) in R ranges": `getSelectedCharNumber` (4444-4485), which in
  UTF-8 counts each selected line's part without its break, taking on each line the first range
  that touches it (`SCI_GETLINESELSTARTPOSITION`, `Editor.cxx:8528-8540`), and elsewhere takes
  bytes less the EOL mode's width per line crossed, doubled in UTF-16; `getSelectedBytes`
  (4581-4588); `getSelectedAreas` (4573-4579).
- Numbers are grouped as the user's locale groups them (`commafyInt`, `Common.cpp:72-78`).

Tessera counts over the "view" of M1's document: its LF text with each break's own ending
(`npp_core::summary::view`), in the document's Unicode mode and EOL mode from the registry, and
maps Zed's selections to view offsets in creation order. Departures: Tessera has no rectangular
selection, so a column selection is several ranges where Notepad++ counts one; lines are
separated by line breaks, not Notepad++'s CR. Tests `summary_counts_the_documents_real_bytes`,
`npp_core::summary::tests`.

## The editor's context menu (EDIT-CTX-1)

- At start-up `contextMenu.xml` is read from the settings folder through the settings door
  (`Parameters.cpp:1733-1754`). When it is missing, Notepad++'s built-in content
  (`CONTEXTMENU_XML_CONTENT`, kept byte for byte with its CR LF breaks in
  `crates/npp_core/src/formats/context_menu/default.xml`) is written first, as
  `generateXmlFromScratch` does. A file that cannot be read or parsed leaves the editor with no
  context menu (`_pXmlContextMenuDoc` null); Zed's own menu is never shown. Tests
  `the_editor_menu_is_the_file_s_never_zed_s`, `npp_core::formats::context_menu::tests`.
- Items are read as `getContextMenuFromXmlTree` reads them (`Parameters.cpp:3107`): by `id`, or by
  `MenuEntryName` and `MenuItemName` matched against the English menu bar, with `FolderName`
  submenus and `ItemNameAs` names; `TranslateID` names come from the loaded translation's
  `<MiscStrings>`. An unnamed item takes the menu bar's label, translated when a translation is
  loaded (`Notepad_plus.cpp:735-745`). Each item carries the menu bar's `NppCommand`, so it goes
  through the command funnel (CMD-FUNNEL-1) and macro recording captures it (MACRO-REC-1). A
  command the menu bar shows disabled is disabled here too (`ContextMenu.cpp:92-104`). Test
  `a_context_menu_command_is_recorded`.
- A right click outside the selections puts the caret where it clicked first, as Scintilla's right
  button does. Test `a_click_outside_the_selection_moves_the_caret`.
- Settings > Edit Popup ContextMenu (`NppCommands.cpp:3521-3533`) shows Notepad++'s notice
  (`ContextMenuXmlEditWarning`, translated when the translation has it, L10N-MSG-1), then opens
  the settings folder's `contextMenu.xml` in the editor. As in Notepad++, the edited file applies
  at the next start. Test `edit_popup_context_menu_opens_the_file`.
- **macOS adaptation.** Notepad++ copies a `contextMenu.xml` from its install folder when one is
  there (`Parameters.cpp:1738-1743`); Tessera ships none, so the built-in content is always the
  default.

## The tab's context menu (VIEW-TABCM-1)

A right click on a tab makes it the active tab (`TabBar.cpp:894`) and opens Notepad++'s tab
menu. Its items come from `<NotepadPlus><TabContextMenu>` in the settings folder's
`tabContextMenu.xml`, read the way `contextMenu.xml` is (`getContextMenuFromXmlTree(…, false)`,
`Parameters.cpp:3107-3184`) once at start-up; Notepad++ never writes that file
(`Parameters.cpp:1757-1769`). When it gives no item (no file, one that does not parse, or no
`<TabContextMenu>` item), the menu is Notepad++'s built-in one (`NppNotification.cpp:1104-1151`),
laid out by `ContextMenu::create` like the editor's. Every command carries the menu bar's
`NppCommand`, so it goes through the funnel against the clicked tab's document; one the menu bar
does not hold, or shows disabled, is disabled. Pin Tab (`IDM_PINTAB`) is Zed's pin of the tab,
enabled with `TabBar pinButton` and named Unpin Tab on a pinned tab (`NppNotification.cpp:1217-1242`).
Each item takes the clicked document's state (`npp_core::formats::context_menu::tab_item_state`,
`NppNotification.cpp:1178-1212`): Save is greyed on a clean document; Read-Only carries its check
and is greyed while the document is monitored; System Read-Only is unchecked and greyed for an
untitled or missing file; Delete, Reload and the Open Containing Folder items are greyed for a
document not on disk; the two new-instance items for a dirty or untitled one. The vendored
`Pane::render_tab` asks the `TabMenu` global for the menu (portability ledger). Tests:
`tab_menu_follows_tab_context_menu_xml`, `a_clicked_tab_menu_item_runs_on_its_tab` (a mouse click
on Pin Tab, Unpin Tab, a greyed Save and Close), `tab_items_follow_the_document`.

Deviations: the built-in menu's labels stay English (Notepad++ translates them through
`changeLangTabContextMenu`, `localization.cpp:485-532`), Unpin Tab's too; Zed keeps one
read-only flag, so Read-Only is not greyed for a system read-only file and System Read-Only
carries no check on a file on disk (`:1186-1198`); `isFullReadOnlySavingForbidden` is not read.

## Path Completion (EDIT-PATHC-1)

Edit › Auto-Completion › Path Completion (`NppCommands.cpp:3882-3884`,
`AutoCompletion::showPathCompletion`, `ScintillaComponent/AutoCompletion.cpp:534-676`):

- It reads the 260 bytes (`MAX_PATH`) before the caret (612-616) and finds the path being typed
  (`getRawPath`, 556-574). Notepad++ looks for a drive letter and colon at the input's start or
  after whitespace, `'`, `"` or `(` (551-554); Tessera looks for the last `/` in that position,
  so `a/b` and `http://` start no path.
- **macOS adaptation.** `~/` in that position starts a path too. `~` is read as the home folder
  (`$HOME`) for the listing and the path's kind, and the entries keep `~/` as typed. Test
  `a_tilde_path_lists_the_home_folder`.
- A path naming a file, with or without a trailing separator, shows nothing (583-586). A folder
  lists itself (587-592); otherwise the folder up to the last separator is listed (595-603).
- Each entry is the folder with one trailing `/`, the name, and a `/` after a folder; `.` and `..`
  are skipped and at most 2000 entries are read (634-668). A folder that cannot be read shows
  nothing (666-667). Choosing an entry replaces the typed path (674).
- The menu lists every entry and opens on the first one that starts with the typed path, ignoring
  case (`SCI_AUTOCSETIGNORECASE`, `SCI_AUTOCSETCASEINSENSITIVEBEHAVIOUR`, 671-674). When no entry
  starts with it, no menu opens, as Scintilla's auto-hide box cancels itself
  (`AutoComplete::Select`). It never matches fuzzily. Test `the_menu_opens_on_the_first_prefix_match`.
- It reads one directory listing and the kind of the typed path; nothing reaches the network.
  Both run on one thread of their own, one lookup at a time, inspecting at most 4,096 entries,
  and the menu opens when they return within 250 ms, on the same text and caret, for the latest
  request and with the completion menu as it was at the request (Zed's menu id; one opened,
  closed, or dismissed and opened again meanwhile keeps the answer out); otherwise nothing opens,
  so a FIFO or an automounted path never holds the window (ADR 0021). A request while a lookup
  has run under 2 s opens nothing and starts nothing; a lookup still in the file system after 2 s
  (an unresponsive mount) no longer blocks the next one, and at most 4 lookup threads live, stuck
  ones included, past which a request starts nothing. Tests
  `a_lookup_runs_alone_off_the_ui_thread_and_answers_only_its_request`,
  `a_stuck_lookup_stops_blocking_path_completion_after_two_seconds`,
  `the_inspection_cap_stops_a_listing_of_failed_entries`.
- Departures: entries are sorted without case, since APFS lists them in no order. Characters typed
  after the menu opens filter it as Zed's menu does, where Scintilla moves the selection. A listing over 2000 entries
  takes the first 2000 the system returns. The menu replaces the editor's completion provider with
  one that shows the listing once and then defers to Zed's project provider.
- Tests `path_completion_lists_the_folder_and_replaces_the_path`,
  `npp_core::path_completion::tests`.

## The panels' starting folder (FILE-DIR-1)

config.xml's `openSaveDir` (`Parameters.cpp:6871-6886`; Preferences › Default Directory) picks
the folder the open and save panels start in (`CustomFileDialog.cpp:988`):

- `value` 0 follows the current document: its folder, or the last active document's
  (`Notepad_plus::setWorkingDir` on each activation, `Notepad_plus.cpp:6985, 7053, 7345-7358`).
- 2 is `defaultDirPath`, with `%NAME%` expanded (`ExpandEnvironmentStrings`, `:6880`); a folder
  that is not there falls back to the current document's (Notepad++ falls back to its own folder,
  `Parameters.cpp:3184-3196`).
- 1 is `lastUsedDirPath`, set to the folder of what each panel returned
  (`CustomFileDialog.cpp:875-881`) and written with config.xml at quit.

Tessera: `commands::file::starting_folder` (pure part `npp_core::doc::open_save_folder`). Every
save panel goes through `documents::register`'s seam; the open panels of File › Open (Zed's open
seam), its menu path (`menus.rs` `open_files`) and Load Session go through
`commands::file::open_panel`, an application-modal NSOpenPanel with `directoryURL` set (GPUI's
open panel takes no folder).

Every other panel Notepad++ opens through a `CustomFileDialog` with no folder of its own starts
there too, since its constructor takes the folder (`CustomFileDialog.cpp:984-991`) and `show`
falls back to it when no `setFolder` folder exists (`:744-748`); each one's folder is remembered
under `value` 1 as well:

- File › Open Folder as Workspace (`NppCommands.cpp:325-330`, `folderBrowser`,
  `Common.cpp:224-240`, no default);
- Settings › Import › Import style theme(s) and Import plugin(s) (`addNppComponents`,
  `addNppPlugins`, `Notepad_plus.cpp:7261-7300`);
- Run's browse button (`RunDlg.cpp:461-465`) and the hash tools' file chooser
  (`md5Dlgs.cpp:124-127`);
- Define your language's Import and Export (`UserDefineDialog.cpp:1410-1412`, `:1467-1470`);
- Projects 1–3: Open Workspace (`ProjectPanel.cpp:1097-1099`) and Add Files (`:1290-1293`);
  Save As starts in the workspace file's folder, the open and save folder for a workspace with no
  file (`:1252-1257`); Add Files from Directory in the folder it last added, else the workspace
  file's folder, else the open and save folder (`:1370-1388`).

Tessera: `commands::file::open_panel_in` (a workspace) and `open_panel_on` (a dialog's window)
take an optional `setFolder` folder. Panels Notepad++ starts elsewhere keep their folder: Find in
Files' directory picker (the field's folder, `FindReplaceDlg.cpp:2932`) and the Preferences
folder pickers (their field's folder). Tests `panels_start_in_the_open_save_dir_folder`,
`every_panel_starts_in_the_open_save_dir_folder`,
`the_project_panels_start_in_the_open_save_dir_folder`,
`import_and_export_start_in_the_open_save_dir_folder`,
`open_save_folder_follows_open_save_dir`, `file_open_remembers_its_folder`.

## Session and workspace files opened as files (FILE-OPEN-EXT-1)

`doOpen` looks at a file's extension before it reads it (`NppIO.cpp:332-345`; `isFileSession`
and `isFileWorkspace`, 2435-2481; `Parameters.cpp:6823-6845`):

- An existing file whose extension is config.xml's `sessionExt` (with or without its dot,
  compared without case; empty matches nothing) loads as a session in the active window, as Load
  Session loads it (`fileLoadSession(fn)`); one of `workspaceExt` opens in Project Panel 1, shown,
  as its Open Workspace opens a file. Neither opens as a document, whichever way it was opened (a
  panel, Finder, the command line, a drop): the load door turns it away before reading
  (`Documents::opens_as_other`, `documents/open_as.rs`) and Zed's "could not open" tab for it is
  taken away (`fs.rs`). Tessera's rule: the 2 GB question (`Buffer.cpp:2042-2084`) is asked
  first, as for a document, and a session is read bound, at most session.xml's 64 MiB, off the
  UI thread; a workspace file is read at most `prj::MAX_FILE_BYTES`.
- A session's entries of either extension are skipped (`loadSession`, 2524-2530, 2667-2673).
- Tessera's rule: a plugin's `openFile` opens such a file as a document, never as a session or
  workspace, so a plugin reaches only the file the user allowed and none it lists
  (`Documents::open_as_document`; ADR 0020). Notepad++ has no consent to keep.
- The extension is `PathFindExtension`'s: from the file name's last dot
  (`npp_core::formats::session::has_defined_ext`).
- Tests `a_session_extension_file_loads_as_a_session`,
  `a_workspace_extension_file_opens_in_project_panel_1`,
  `a_plugins_open_of_a_session_file_opens_only_that_file`, `a_2gb_session_file_asks_first`,
  `a_session_file_past_the_cap_loads_nothing`, `has_defined_ext`'s tests.

## Print (FILE-PRINT-1)

File › Print... and Print Now (`NppCommands.cpp:465-471`, `Notepad_plus::filePrint`,
`Notepad_plus.cpp:2574-2583`; `ScintillaComponent/Printer.cpp`):

- Print... opens the print panel; with a non-empty main selection it prints only the selection,
  since Notepad++ preselects "Selection" (`PD_SELECTION`, `Printer.cpp:59`, 200-219). Print Now
  takes the printer's defaults with no panel (`PD_RETURNDEFAULT`, 64) and prints the whole
  document.
- Line numbers print while the line-number margin shows and config.xml's `lineNumber` is `yes`
  (325-328, 507-508; `Parameters.cpp:6720`): Tessera follows Zed's `gutter.line_numbers` and
  starts each line with its document line number, right-aligned to the widest one printed, then
  two spaces (`npp_core::print::printed`).
- `formFeedPageBreak` (414-435, `Parameters.cpp:6721`): each form feed ends its page and is not
  printed; what follows it starts the next page, on a line of its own with no number. A form feed
  first in what is printed, or right after another, starts no page (Scintilla would print the
  line again). Off, a form feed prints as `␌`, where Scintilla draws its `FF` mnemonic.
- `printOption` (`SCI_SETPRINTCOLOURMODE`, 333; `EditView.cxx:2114-2126`, 2736-2753): the
  document's Lexilla styles (STYLE-PAINT-1) print in their colours, bold, italic and underline;
  0 keeps the screen's colours, 1 inverts each colour's lightness, 2 prints black on white, 3 (the
  default) the text colours on white. Line numbers print in the line-number style on white. A
  document in large-file mode, or with no lexer, prints in the Default Style.
- **FILE-PRINT-2.** The header and footer come from config.xml's `<GUIConfig name="Print">`
  (`headerLeft` … `footerRight`, `Parameters.cpp:6714-6743`) and are empty by default, so nothing
  is printed there. A part that is not empty has its first `$(SHORT_DATE)`, `$(LONG_DATE)` and
  `$(TIME)` replaced once each (`replaceStr`, `Printer.cpp:24-30`, 260-320), then the Run dialog's
  variables expanded into 255 units (`expandNppEnvironmentStrs`); on each page its first
  `$(CURRENT_PRINTING_PAGE)` is the page number (352-356). The dates are the user's region
  format's short and full date and short time (`GetDateFormat`/`GetTimeFormat`, 254-258, read
  through `NSDateFormatter` as for Insert Date Time). The header prints in `headerFontName`
  (Arial when empty), `headerFontSize` (9 points when 0) and `headerFontStyle`'s bold (1) and
  italic (2) bits, the footer in its own three (131-168). Parts are drawn as `doPrint` draws them
  (344-470), black: left parts 5 points in from the text's left edge, middle parts centered on
  the text, right parts ending at its right edge; the header's bottom half a header line above
  the text with a line a quarter line above it, the footer's top half a footer line below the
  text with a line a quarter line below it. Tests `the_header_and_footer_come_from_config_xml`,
  `print_options_come_from_config_xml`, `npp_core::print::tests`.
- Margins (105-122, 170-174, 231-234): the printer's unprintable margins, or, when any of
  `margeLeft`, `margeTop`, `margeRight` and `margeBottom` is not 0, each side's millimetres where
  wider; the text then starts one and a half footer lines in from each, the band the header and
  footer print in (`Settings::text_margins`).
- macOS prints through AppKit's `NSPrintOperation`, which GPUI does not wrap, on an off-screen
  `NSTextView` in the editor's buffer font and size, fitted to the paper's width. The panel is a
  sheet on the window. The job is titled with the file name, "Untitled" for an untitled tab.
- The fonts come from AppKit's font manager on the main thread. The printed text, its styles and
  their attributed string are built off it; the main thread then gives the string to the view and
  runs the panel. The string is made from the text's UTF-16 units, so a leading U+FEFF prints as
  the editor shows it, and the style ranges count on that string and are cut to its length.
  Adjacent stretches that print alike are one range. Test
  `leading_bom_styles_without_range_exception_and_merges_adjacent_paints`.
- Departures: long lines wrap at the paper's width, where Scintilla wraps by the view's wrap
  mode; a style's background covers its characters, not the rest of their line; the line numbers
  take the widest printed number's width, not Scintilla's five digits.
- Tests `print_takes_the_selection_and_print_now_the_document` (the job, in place of AppKit),
  `printed_colours_are_the_documents_styles`, `npp_core::print::tests`.

## Window > Windows... (WIN-DLG-1)

`wd:` is `src/WinControls/WindowsDlg/WindowsDlg.cpp`; the dialog is `IDD_WINDOWS` in
`WindowsDlg.rc:20-31`; the parent's handlers are `src/NppBigSwitch.cpp:4508-4570`. A workspace
modal (CMD-DIALOG-1), `crates/tessera/src/commands/window.rs`.

| Id | Behavior | Source | Test |
|---|---|---|---|
| WIN-DLG-1 | `IDM_WINDOW_WINDOWS` opens the dialog over the active view's documents in tab order, the current one selected, titled "Windows - Total documents: N"; columns Name (with `*` when unsaved, else ` [Read Only]` when Save refuses it), Path (the folder with its trailing separator, empty when untitled), Type (langs.xml's name of the document language, empty for a user language), Size (the document's length in bytes) and Modified time (`YYYY-MM-DD HH:MM:SS` local, empty with none) | `NppCommands.cpp:4120-4126`, wd:440-505, :787-806, :1003-1022, :1137-1150 | `the_windows_dialog_lists_sorts_saves_closes_and_activates` |
| WIN-DLG-2 | A header click sorts by its column, stably, a tie falling back to the full path compared with `numstrcmp`; a second click on the same column reverses, a third sorts ascending again; the header marks ⇵ unsorted, ▽ ascending, △ descending | wd:520-541, :827-930, :160-245, :108-149 | same |
| WIN-DLG-3 | Activate (one row selected; Enter or a double click too) shows that document and closes the dialog; Save saves every selected document one after another as File > Save does (read-only refusal, MAC-SAVE-1's question, then Zed's save of that item, which writes through safe_save); Close window(s) closes every selected document as its tab's Close does, asking about unsaved changes, and the dialog closes with the last; buttons follow the selection (Activate for one, Save and Close for one or more) | wd:360-379, :548-552, :719-737, :1024-1135 | same |
| WIN-DLG-4 | Sort tabs gives the view's tabs the list's order, by name ascending when no column was sorted; Zed keeps pinned tabs first, so the pinned and unpinned groups each take the order in place | wd:381-397, :1269-1300 | same |

Deviations: ⌘-click adds or removes a row where Windows uses Ctrl-click; Shift-click ranges,
⌘A, ⌘C (copy paths), and Copy Name(s) / Copy Path(s) buttons are performed; type-to-select
and the dialog's size and place are not remembered.

The dialog shows no tab colour: Notepad++ fills its list with the default style's colours only
(wd:767-775) and its custom draw paints selection and hover alone (`ListView.cpp:76-160`), unlike
the Document List (07-panels, DL-COLOUR-1).

## Recent Files (FILE-RECENT-1)

`LastRecentFileList` (`P/lastRecentFileList.cpp`), model `npp_core::recent_files`, app
`crates/tessera/src/recent.rs`.

- **The list.** Newest first, at most `History nbMaxFile` (0–30). A file joins the front when its
  last tab closes (`doClose`, `P/NppIO.cpp:950-953`), moving up when it is listed already
  (`add`, `lastRecentFileList.cpp:160-185`), the oldest dropped past the max; it leaves when it is
  opened again (`doOpen`, `NppIO.cpp:297`). Save As puts the name it leaves in front and takes the
  new one off (`NppIO.cpp:2056-2066`); Rename leaves the list alone (`fileRename`). Paths match
  exactly (`wcscmp`). A lower max drops the oldest at once (`setUserMaxNbLRF`, `:248-266`).
- **config.xml.** `<History>` keeps the files oldest first (`saveLRFL`, `:269-279`); the load adds
  them in the file's order, so the last is the newest, and with `CheckHistoryFiles` drops a file
  that is gone (`Notepad_plus.cpp:676-691`). The list is written at quit with the other
  preferences through the settings door (`NppBigSwitch.cpp:3019-3026`). At quit with
  `RememberLastSession` off, the open files join it in `fileCloseAll`'s order, the other panes' tabs
  right to left, then the active pane's (`NppIO.cpp:1388-1398`); with it on the list is locked
  while they close (`NppBigSwitch.cpp:2958-2970`).
- **The menu** (`updateMenu`, `:84-157`), before Exit (`IDM_FILEMENU_EXISTCMDPOSITION`):
  nothing while the list is empty; else the files, a separator, Restore Recent Closed File, Open
  All Recent Files, Empty Recent Files List and a separator. With `inSubMenu` a "Recent Files"
  submenu (nativeLang `file-recentFiles`) holds the three commands, a separator and the files.
  Labels are `BuildMenuFileName` (`MISC/Common/Common.cpp:650-710`): "n: " and the full path
  (`customLength` -1), the file name (0) or the path cut to that many characters (1–259); a name
  of 260 characters or more keeps its first 127 and last 130 around "...". Deviations: no `&`
  mnemonic (macOS menus have none); the cut follows `PathCompactPathEx`'s documented shape (path
  start, "...", the separator and file name), a Windows function with no source in Notepad++.
- **Commands** (`NppCommands.cpp:4070-4089`, `:4279-4288`, `:4302-4310`), through the funnel:
  Restore Recent Closed File (⌃⇧T) opens the newest; Open All Recent Files opens them oldest
  first, the newest shown; Empty Recent Files List clears it; a file's item opens it. They are not
  in `Notepad_plus.rc`'s menu, so the coverage table does not count them.
- **Preferences > Recent Files History** (`preferenceDlg.cpp:4085-4313`): Max. number of entries
  (0–30), Don't check at launch time (`CheckHistoryFiles` off), In Submenu, Only File Name (0),
  Full File Name Path (-1), Customize Maximum Length (picked while the length is above 0; a click
  from the others sets 100, `NB_DEFAULT_LRF_CUSTOMLENGTH`) and its length (1–259). Each applies at
  once. Deviation: the length box steps from the current value even when another radio is picked,
  which picks the custom one; Notepad++ ignores the box then.
- Tests: `npp_core::recent_files::tests::*`, `preferences::tests::custom_length_radio`,
  `recent::tests::closed_files_are_listed_and_restored`, `recent::tests::preferences_shape_the_list`,
  `rename_moves_a_saved_file_and_the_document_follows`.

## Edge cases

- An unknown virtual key in the file (a code no keyboard sends): kept, reported unbound.
- A key that Notepad++'s `Shortcut::isValid` rejects (a letter without Ctrl or Alt;
  `shortcut.h:128-138`): the file can still hold it, Notepad++ binds it anyway (731), and so does
  Tessera. Where the Shortcut dialog applies `isValid` has not been read yet (ticket 10).
- A huge or malformed file: SHORT-PARSE-1.
