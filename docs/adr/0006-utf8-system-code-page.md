# ADR 0006 — macOS behaves like Windows with a UTF-8 system code page

Status: accepted by the owner, 2026-11-09.

## Context

Notepad++ keeps "ANSI" files as raw bytes in the Windows ANSI code page and tells Scintilla that
code page. Scintilla's Cocoa layer does not use the document code page for display, typing or the
clipboard: it uses the style's character set, and its table maps `Default`, `Ansi` and `Oem` to
ISO Latin-1 and the CJK sets to Apple's tables, not Windows' (`PlatCocoa.mm:1198–1250`,
`ScintillaCocoa.mm:2340`). Raw Windows-1252 bytes therefore cannot display or accept `€` correctly
without patching vendored Scintilla, and every display path would use a conversion table different
from the one used to save.

Windows itself has a mode where the system code page is UTF-8 ("Beta: Use Unicode UTF-8 for
worldwide language support"), and Notepad++ v8.9.9 handles it in a small set of branches:

| Rule | Source |
|---|---|
| A file with no BOM, not UTF-16, not valid UTF-8 and no detected code page is converted to UTF-8 from `defaultCodepage()` (the locale's ANSI code page); the buffer keeps that code page | `Buffer.cpp:2309–2340`, `Parameters.h:1706–1715` |
| Pure ASCII gets code page 65001, which `resolveLoadedEncoding` turns into UTF-8 without BOM | `Buffer.cpp:2321–2322`, `1159–1175` |
| An empty file is UTF-8 | `Buffer.cpp:2203–2209` (the condition at `2205`) |
| *Encode in ANSI* and *Convert to ANSI* are disabled | `Notepad_plus.cpp:726–731`, `NppCommands.cpp:3000–3004` |
| A new-document default of ANSI becomes UTF-8 with BOM; "Apply to opened ANSI files" is off | `Parameters.cpp:6553–6571` |
| Scintilla's code page is UTF-8 | `NppCommands.cpp:3081` |

## Decision

Tessera runs Notepad++'s UTF-8-system-code-page branches: its system code page is 65001, every
Scintilla document is UTF-8 (`SC_CP_UTF8`), and its "default code page" setting plays the role of
`defaultCodepage()`. The default value follows the first macOS preferred language with Windows'
locale defaults ([05-encodings.md](../spec/05-encodings.md), ENC-SYS-1). Parity is measured against
the reference profiles with the UTF-8 option on.

Product-visible consequences: a legacy 8-bit file shows its code page (for example
"Windows-1252") in the status bar instead of "ANSI"; *Encode in ANSI* and *Convert to ANSI* are
disabled, as they are on such Windows systems; bytes that are invalid in the chosen code page are
converted on load, so a save can change them (the same as Notepad++ in that mode).

## Rejected: raw ANSI bytes with a patched Cocoa layer

Keep raw bytes and patch `EncodingFromCharacterSet` (and the CJK cases) to use the configured code
page. It reproduces the default Windows profile, but it is a permanent patch to vendored Scintilla,
it renders through CoreFoundation's tables while saving through Windows' tables, and it gives
regex search a second document iterator to keep correct. The UTF-8 mode is an upstream-supported
configuration, needs no vendored patch, and matches what macOS is: a UTF-8 system.
