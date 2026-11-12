# Tessera

A native macOS text editor compatible with Notepad++ v8.9.9 (working name; GPL-3).

Tessera runs Notepad++'s own editing engine — Scintilla 5.6.9 with its Cocoa layer, Lexilla 5.5.5
with the Notepad++ UDL lexer, and Notepad++'s Boost.Regex search — inside a Swift 6 / SwiftUI app
for macOS 26 and later. It aims to read and write Notepad++'s settings, themes, user-defined
languages, shortcuts and sessions, and to behave the same way when you edit, search and convert
encodings.

Status: version 0.2.2 in preparation (prompt fixes); 0.2.1 released 2026-11-12 (tag `v0.2.1`): save-security fixes on top of 0.2.0. Tabs and two views (M2a) and syntax colours for every built-in Notepad++
language (M4a) are in the app. Session recovery (M2b) is in the tree but not connected to the app
or accepted yet; search (M3) is next. See the [changelog](CHANGELOG.md), the
[roadmap](docs/spec/15-roadmap.md) and the
[current verification](docs/verification/2026-11-11-ui-m4a-fixes.md).

- Spec: [docs/spec/](docs/spec/) — start at [00-overview.md](docs/spec/00-overview.md)
- Decisions: [docs/adr/](docs/adr/)
- Build: `./build.sh --open` (Swift 6.2+, macOS 26+); `tools/check-launch-window.sh` checks the
  installed app

Prior art: [Nextpad++](https://github.com/nextpad-plus-plus/nextpad-plus-plus-macos), an Objective-C++
port. Tessera differs in tracking Notepad++'s own code for exact v8.9.9 behavior; see
[ADR 0005](docs/adr/0005-starting-codebase.md).

Notepad++ is © Don Ho and contributors, GPL-3. Scintilla and Lexilla are © Neil Hodgson (HPND
licence). Boost is under the Boost Software License. Their licence files ship in `Sources/NppEngine/`.
