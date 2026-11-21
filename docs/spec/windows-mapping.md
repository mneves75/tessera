# Windows → macOS mapping

One row per Windows-only surface. "Import" is reading a Notepad++ file, "Export" is what Tessera
writes back. Rows gain fixture ids when their milestone lands.

| Surface | Notepad++ v8.9.9 source | Import | Runtime on macOS | Export | Milestone |
|---|---|---|---|---|---|
| Settings folder | `%APPDATA%\Notepad++`, `doLocalConf.xml`, `cloud\choice`, `-settingsDir` (`Parameters.cpp:1300–1420`) | Copy a chosen Windows folder | `~/Library/Application Support/Tessera/`; `-settingsDir` honored (01-architecture, Settings location); cloud folder supported as a path | Same tree | M7 |
| File paths in session/history | Drive and UNC paths (`Parameters.cpp:3472–3621`) | Kept verbatim when unresolvable; user can remap a prefix | Missing files listed, not dropped (`KeepSessionAbsentFileEntries`) | Unresolved entries written back unchanged | M2 |
| Timestamps | FILETIME split into `originalFileLastModifTimestamp` + `High` | Converted to `Date` | — | Written as FILETIME | M2 |
| `shortcuts.xml` trust | HMAC keyed to Windows MachineGuid, stored in `config.xml` `shortcutsXmlHMAC` (`NppCommands.cpp:4330–4375`) | A Windows signature cannot be verified: macros and Run commands from an imported file stay blocked until the user validates them | Key kept in the macOS Keychain; same validate flow | HMAC computed with the Mac key; never claims the Windows one | M5 |
| Keyboard shortcuts | Windows virtual keys + Ctrl/Alt/Shift (`Parameters.cpp:4721–4828`, `WinControls/shortcut/shortcut.h:61–66`) | Ctrl→⌘, Alt→⌥, Shift→⇧; a reserved chord or one that types a character with ⌥ moves to its ⌃ form and is reported (CMD-MAC-1, [collisions.md](../specs/m5-commands/collisions.md)) | Logical key equivalents | Original virtual keys kept unless the user changes the shortcut | M5 |
| Plugin records | `PluginCommands`, plugin docking entries, toolbar buttons | Parsed and kept inert | Not shown | Written back unchanged | M5–M7 |
| Run commands | `$(FULL_CURRENT_PATH)` etc., `ShellExecute "open"` (`RunDlg.cpp:46–238`) | Kept | Split as `extractArgs`; a URL or document opens with `NSWorkspace`; anything else runs with no shell: the variables expand as text, the program starts directly and its arguments are split as a Windows program's C runtime splits them (RUN-EXEC-1, ADR 0019); Windows-only programs (`cmd`, `powershell`, `.exe`, `.bat`) reported, not run | Unchanged | M5 |
| Toolbar layout | `toolbarButtonsConf.xml`, read at start (`Parameters.cpp:1660-1673`), never written by Notepad++ | Not read | Tessera's toolbar shows Notepad++'s default buttons (VIEW-TOOLBAR-1); the file's hidden buttons and icons are not applied | Never written; a copied settings folder keeps the file as it was (CFG-TOOLBAR-1, `no_code_path_names_the_file`) | track T4 |
| Read-only file attribute | Edit > Read-Only Attribute in Windows, `FILE_ATTRIBUTE_READONLY` (`NppCommands.cpp:2301-2326`, `Common.cpp:1708-1748`) | — | The owner write bit (`chmod u±w`), flipped by descriptor on the bound file through `safe_save::toggle_owner_write_bound`; the buffer's read-only state follows (EDIT-RO-2) | — | wave B |
| Recycle Bin | File > Move to Recycle Bin | — | Move to Trash (`NSFileManager trashItem`) | — | M5 |
| Explorer / cmd / PowerShell | Open Containing Folder variants | — | Finder / Terminal / the user's shell | — | M5 |
| System tray | `-systemtray`, minimize to tray | Setting kept | Non-goal (macOS has no tray); menu-bar extra is out of scope | Setting unchanged | — |
| Locale sort | `LCMapStringEx` with `LOCALE_NAME_USER_DEFAULT` (`SortLocale.cpp:200–205`) | — | `CFStringCompareWithOptionsAndLocale` (`kCFCompareLocalized`, case-insensitive, numeric) with `CFLocaleCopyCurrent`, the macOS counterpart; differences listed as exceptions (03-editing.md, EDIT-SORT-1) | — | M5 |
| UTF-16 without BOM | `IsTextUnicode` heuristic | — | Ported heuristic with fixtures | — | M1 |
| ANSI code page | System code page decides ANSI decoding (`Buffer.cpp:2303–2340`) | — | System code page is UTF-8 (ADR 0006); the default code page follows the macOS preferred language with Windows' locale defaults (ENC-SYS-1) | — | M1 |
| Windows-125x / OEM code pages | Encoding menu, 46 code pages | — | Table-driven `MultiByteToWideChar`/`WideCharToMultiByte` from Microsoft's published tables where they exist (ENC-CP-1), each with a byte round-trip fixture | — | M1 |
| Fonts | Windows font names in stylers | Missing fonts fall back to the system monospaced font; name preserved | — | Original name written back | M4 |
| File associations | Preferences > File Association (registry) | — | `CFBundleDocumentTypes` with rank Alternate + "Open With" (MAC-DOC-1); no association page | — | M1 |
| New document line ending | `EolType::osdefault`, which the Windows build defines as `windows` (`Parameters.h:498`, `NppConstants.h:175`): CR LF | — | `osdefault` means this system's ending, LF; it also applies to a loaded file with no line break (ENC-EOL-1). A file with a break keeps its own | Each file is written with the break it was loaded or typed with | M1 |
| Close All shortcut | Ctrl+Shift+W (`Parameters.cpp:122`) | — | ⇧⌘W through the Ctrl→⌘ rule. Apple's convention for closing every window is ⌥⌘W; Tessera keeps Notepad++'s key so the `shortcuts.xml` import (M5) applies one rule to every command | — | M2a chrome |
