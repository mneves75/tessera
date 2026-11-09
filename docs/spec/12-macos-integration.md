# 12 — macOS integration

Rules in this chapter are **Tessera-only**: Notepad++ has no counterpart, so they cite no upstream
source. Each one names the practice it follows in BBEdit 16.1 (read from its installed bundle on
2026-11-09, never launched) and the fixture that proves it. None changes a Notepad++ format or a
behavior path Notepad++ defines. Where a practice would do that, it is listed under "Awaiting the
owner" and is not a requirement.

## Adopted

### MAC-LAUNCH-1 — Interrupted-launch guard (M2b)

BBEdit asks before reopening documents when the previous launch did not finish, and Shift at launch
skips reopening (`Localizable.strings`: `UNCLEAN_START_MAIN`, `STARTUP_BYPASS_MAIN`).

- Tessera creates `<settings>/launching` before it loads the session (VIEW-LAUNCH-1) and removes it
  when every buffer of the session has loaded.
- If that file exists at launch, or Shift is held, ask "Reopen Documents" (default) /
  "Don't Reopen Documents".
- "Don't Reopen Documents" makes the whole run behave as `-nosession`: no session load, no
  `session.xml` write at quit, no snapshot writes or deletions. `session.xml` and `backup/` stay
  byte-identical, so the next normal launch can still recover them.
- Fixture MAC-01: a marker left behind produces the question; after "Don't Reopen" and a quit,
  `session.xml` and every payload are unchanged.

### MAC-LIFE-1 — The app owns what reopens (M1)

BBEdit sets `NSDisablePersistence` and keeps its own state files. Tessera does the same:
AppKit/SwiftUI window restoration is off (`restorationBehavior(.disabled)` on the scene), and
`session.xml` is the only record of what reopens (ADR 0007). Fixture MAC-02: after `kill -9`, no
window or tab appears that `session.xml` does not describe.

### MAC-DOC-1 — Document types without taking ownership (M1)

BBEdit declares text types as Editor with default rank and a final "Anything" entry with rank
Alternate. Tessera's `Info.plist.in` declares `public.data` as Editor with `LSHandlerRank`
Alternate, so "Open With" and drops on the Dock icon work for any file and installing Tessera
never changes a default handler. It claims no Notepad++ format as an owned type. Fixture MAC-03:
the built bundle's `CFBundleDocumentTypes` has no `Owner` rank. Notepad++'s Preferences > File
Association page (registry) has no macOS equivalent and stays out (windows-mapping).

### MAC-FIND-1 — Find pasteboard (M3a)

BBEdit shares its search string with other apps (`FindDialog_UsesFindScrap`) and has Use Selection
for Find.

- Every search that reads Find what (SRCH-FIND-1 step 1, Replace, Replace All, Count, Mark All)
  also writes that text to `NSPasteboard(name: .find)`.
- Tessera never reads the Find pasteboard on its own: what Find Next searches stays what
  Notepad++'s rules say (SRCH-FILL-1).
- Search > Use Selection for Find (⌘E) puts the selection in Find what with SRCH-FILL-1's rules,
  without showing the panel. It counts as "the dialog has been opened" for Find Next
  (`NppCommands.cpp:1604`), as Notepad++'s nearest command, Select and Find Next, also creates the
  dialog (`NppCommands.cpp:1636–1641`).
- Fixture MAC-04: after Find Next for `abc`, the Find pasteboard holds `abc`; copying another
  string to it from outside does not change the next Find Next.

### MAC-CLI-1 — Command-line tool (chapter 11)

BBEdit ships a small tool separate from the app (`Contents/Helpers/bbedit_tool`, man page
`Resources/bbedit.1`) that hands files to the running app, can wait until they close, and reads
standard input; a menu command installs it ("Install Command Line Tools…").

- `tessera` accepts every Notepad++ v8.9.9 switch with Notepad++'s meaning (`winmain.cpp:340–362`
  and the `-n -c -p -x -y -l -L -z` family). Those are single-dash.
- Tessera's own switches are double-dash only, so they cannot collide: `--wait` (return when the
  named buffers are closed; exit 0, or non-zero if the app could not be reached), `--background`,
  `--version`, and `--` to end switch parsing. Notepad++ defines only `--help` with two dashes
  (`winmain.cpp:349`).
- With no file arguments and standard input not a terminal, the bytes open as an untitled buffer
  through ENC-LOAD-1.
- BBEdit's `+N file` and `file:N:C` forms are not adopted: an existing file may be named that way,
  and Notepad++'s `-n` and `-c` already cover it.
- The app's menu installs the tool as a symlink in a directory the user picks from those on
  `PATH`, and installs `tessera.1`. When the directory is not writable it shows the path and the
  exact command, and never asks for a password itself.
- Fixtures MAC-05 (`EDITOR="tessera --wait" git commit` returns after the tab closes), MAC-06
  (`printf 'a\r\n' | tessera` opens an untitled CRLF buffer).

### MAC-OPEN-1 — Encoding in the Open and Save panels (M7)

BBEdit's Open panel has "Read as:" and its Save panel has encoding and line-break pickers
(`OpenPanelAdditions.nib`, `TextSavePanelAdditions.nib`). In Tessera they only pre-apply menu
commands that already exist:

- Open panel: "Encoding: Automatic" plus the ENC-MENU-1 list. A specific choice loads the file as
  *Encoding > Character sets* would (that code page, detection off).
- Save As panel: shows the buffer's encoding and EOL; changing them equals *Convert to …* and
  *EOL Conversion* before the write.
- Fixture MAC-07: bytes written and buffer state equal those of the menu path.

### MAC-SVC-1 — Services (M9)

BBEdit registers Services for selected text and file paths (`NSServices`, six entries). Tessera
registers "New Tessera Document with Selection" (text opens as an untitled buffer) and "Open File
in Tessera" (paths go through VIEW-OPEN-1). Fixture MAC-08.

### MAC-PREF-1 — Settings Notepad++ does not have (M7)

BBEdit keeps factory defaults in data files with a declared type and range per key
(`*.defaults`, `ExpertPreferencesValueConstraints.json`) and lets the user search Settings
(`BBPreferencesSearchIndex.json`).

- A setting with no field in a Notepad++ file (for example the tool install path) lives in
  `UserDefaults`, declared once with key, type, default and range. It is never written to a
  Notepad++ file. Every setting Notepad++ has lives only in its Notepad++ file.
- The Settings window has a search field that filters pages by control label.
- Fixture MAC-09: `config.xml` written with every Tessera-only setting changed is identical to one
  written with defaults.

### MAC-INT-1 — Shortcuts actions (M9)

BBEdit exposes a few text-in/text-out actions (`Metadata.appintents`: Sort Lines, Replace All in
Text, get and set front document text), not its whole command set. Tessera's intents do the same
and call the same NppCore extract as the menu command (ADR 0008, sorters). Fixture MAC-10: output
equals the menu command's for the same input and options.

### MAC-PLUG-1 — Loading third-party code (chapter 10, M8)

BBEdit carries `com.apple.security.cs.disable-library-validation` to load third-party language
modules under the hardened runtime. Tessera's plugin chapter must state the same entitlement, or
choose out-of-process plugins instead.

## Awaiting the owner

These follow BBEdit but add or change behavior Notepad++ defines, so they are not requirements.

| # | BBEdit practice | Effect on Notepad++ parity | Recommendation |
|---|---|---|---|
| 1 | Warn before a save that loses characters ("Unmappable character(s) detected", offer UTF-8 or cancel) | Notepad++ saves silently (ENC-SAVE-1). A warning adds a prompt; "Save Anyway" writes the same bytes | Adopt, with a setting to turn it off |
| 2 | Ask before saving over a file that changed on disk | Notepad++ overwrites when detection is off or the reload question was answered No | Adopt, with the same setting |
| 3 | Keep the text of a discarded untitled document for 7 days (`RescueDiscardedUntitledDocuments`) | Notepad++ discards. The copy would live outside `backup/` and `session.xml` | Adopt in M7, default on |
| 4 | Closing the window does not quit; Quit is separate | VIEW-WIN-1 follows Notepad++: closing the window quits | Keep Notepad++'s rule |
| 5 | Watch files continuously (`WatchDocumentsOnDisk`) | VIEW-EXT-1 checks on activation by timestamp, as Notepad++ does | Keep Notepad++'s rule |

## Not adopted

- App Sandbox: BBEdit needs a read-write exception for `/` and a first-run access prompt.
- BBEdit's reload dialog labels: Notepad++'s question text is localized through `nativeLang.xml`.
- Multiple text windows, AppleScript dictionary, `x-bbedit://` URL scheme, compare (`bbdiff`),
  per-save backup folders, FTP/Git/LSP, key emulations, its own updater: outside Notepad++'s
  feature set, or already defined by a Notepad++ setting.
- `bbfind` and `bbresults`: revisit in chapter 11 after Find in Files (M3b).

## Not determinable from the bundle

BBEdit's key equivalents (menus are built at run time), its save mechanism, the CLI's exit codes
and wait protocol, what its large-file thresholds do, and VoiceOver behavior.
