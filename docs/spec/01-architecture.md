# 01 — Architecture

Decisions and their rejected alternatives are in [docs/adr/](../adr/). This chapter states the
contracts every milestone builds on.

## Modules

```
Tessera (SwiftUI + AppKit app, main-actor default isolation)
  ├─ EditorKit (Swift) — typed wrapper over the bridge, generated SCI_* constants
  │    └─ NppEngine (C++ / Objective-C++)
  │         ├─ scintilla/   Notepad++ v8.9.9 copy: core + Cocoa layer (ScintillaView)
  │         ├─ lexilla/     Notepad++ v8.9.9 copy, incl. LexUser (UDL)
  │         ├─ boostregex/  Notepad++ v8.9.9 Boost.Regex search (SCI_OWNREGEX)
  │         ├─ compat/      shim headers that replace Windows headers (no logic changes)
  │         ├─ bridge/      Objective-C++ façade (ours)
  │         └─ include/     NppEngine.h — the only header Swift sees (pure Objective-C)
  └─ NppCore (C++ / Objective-C++, from M1) — Notepad++ compatibility logic extracted from
       Win32/UI classes: Utf8_16, uchardet, EncodingMapper, sorters, XML formats, macro model,
       functionList parser, the search functions (ADR 0008). Same façade rules as NppEngine.
       NppCore never links NppEngine: the search extract reaches a view through an Objective-C
       messaging protocol that `NPEEditorView` satisfies.
```

One build system: SwiftPM, driven by `build.sh` for the `.app` bundle (ADR 0003).

## The bridge contract

- Swift imports `NppEngine.h` and later `NppCore.h` only. They are pure Objective-C: no C++ types,
  no STL, no Scintilla pointers.
- Values cross as buffer ids, explicit-length bytes (`NSData`), plain scalars, immutable result
  objects, and `NSError`. The bridge catches every C++ exception and converts it.
- Scintilla messages are reachable through one passthrough (`-message:wParam:lParam:`) so the
  command layer can replay Notepad++ macros, which store raw `SCI_*` messages and parameters.

## Text and positions

- A Scintilla document always holds UTF-8 (`SC_CP_UTF8`): Tessera runs Notepad++'s branches for a
  UTF-8 system code page ([ADR 0006](../adr/0006-utf8-system-code-page.md)). A file's code page is
  converted to UTF-8 on load and back on save, exactly as Notepad++ does
  ([05-encodings.md](05-encodings.md)).
- Units never mix. Scintilla positions are **byte offsets** into that UTF-8 document. Search
  results, macro parameters, session `startPos`/`endPos` and Notepad++ file formats use those byte
  offsets. Swift `String` indices and UTF-16 offsets appear only at the AppKit edge (IME, VoiceOver,
  pasteboard) and are converted by EditorKit with a test per conversion.
- The Boost search iterates UTF-8 as UTF-16 with surrogate pairs (`UTF8DocumentIterator.cxx:155–165`),
  so a character above U+FFFF counts as two in regex semantics, as on Windows. macOS `wchar_t` is
  32-bit; the vendored iterator emits 16-bit units explicitly, and a fixture locks the behavior.

## Document model (ADR 0004)

```
Workspace window
  └─ two editor groups (main view, sub view), each an ordered tab list
       └─ buffer references
            └─ Buffer: id, file URL or untitled name, encoding, BOM, EOL, language, read-only flags,
                       dirty state, recovery identity, last disk timestamp
                 └─ one Scintilla document (SCI_CREATEDOCUMENT), retained by the BufferStore
```

- **BufferStore** owns every Scintilla document and its refcount. Showing a buffer in a view is
  `SCI_SETDOCPOINTER`; cloning to the other view attaches the same document (shared text and undo),
  with `SCI_ADDREFDOCUMENT`/`SCI_RELEASEDOCUMENT` balanced by the store alone.
- Per-view state lives with the view, not the buffer: selection, caret, first visible line, x
  offset, fold state (Notepad++ keeps these per view, `Buffer.cpp:748–769`).
- The last view releasing a buffer closes it (`Buffer.cpp:926–937`); closing one clone never
  prompts to save.

## Lifecycle rules (each gets a state machine and tests in its milestone)

- Save writes to a temporary file in the same directory, then replaces atomically; failure leaves
  the original untouched and the buffer dirty, with the error shown.
- External change: Notepad++ compares the last-write time only (any difference counts), then
  reloads silently or asks per the Auto-detection setting; a dirty buffer is never silently
  replaced ([03-editing.md](03-editing.md) VIEW-EXT-1).
- Snapshot recovery (M2): the active buffer is written to `backup/` on the snapshot timer and before
  a tab switch; on launch payloads restore with their original-file timestamp; a file changed on
  disk since then gets the dirty reload question, default No. Recovery never overwrites a file on
  disk (VIEW-SNAP-1, VIEW-LAUNCH-1).
- Quit with unsaved buffers follows Notepad++'s session rules: in snapshot mode, quit without
  prompting while each dirty buffer's payload exists; otherwise prompt per buffer (VIEW-QUIT-1).
- Disk full, permission denied, file deleted while open: explicit errors, buffer kept.

## Concurrency

- Live Scintilla views and documents are main-actor only. Swift 6 strict concurrency does not make
  C++ globals thread-safe, so no NppEngine call happens off the main actor.
- Background work (file loading over 128 KiB blocks, encoding detection, Find in Files, hashing)
  receives immutable inputs (bytes, URLs, options) and returns results tagged with buffer id and
  document revision; stale results are dropped.

## Commands

- One command path: menus, keyboard shortcuts, macro playback, context menus and the future plugin
  API all invoke `CommandID` values equal to Notepad++'s `IDM_*` numbers (`menuCmdID.h`), so
  `shortcuts.xml` and macros round-trip without translation.
- Keyboard shortcuts map Windows virtual keys to macOS key equivalents through one table
  ([windows-mapping.md](windows-mapping.md)); the imported file is never rewritten unless the user
  changes a shortcut.

## Settings location

`~/Library/Application Support/Tessera/` holds the same file tree as Notepad++'s `%APPDATA%\Notepad++\`.
`-settingsDir=<path>` overrides it, as in Notepad++. Import from a Windows folder copies files and
leaves Windows paths inside them preserved but unresolved until the user remaps them.
