# Tessera

A native macOS text editor compatible with Notepad++ v8.9.9 (working name; GPL-3).

Tessera runs Notepad++'s own editing engine — Scintilla 5.6.9 with its Cocoa layer, Lexilla 5.5.5
with the Notepad++ UDL lexer, and Notepad++'s Boost.Regex search — inside a Swift 6 / SwiftUI app
for macOS 26 and later. It aims to read and write Notepad++'s settings, themes, user-defined
languages, shortcuts and sessions, and to behave the same way when you edit, search and convert
encodings.

Status: M2a (tabs and two views) is implemented; its final GUI acceptance is in progress.
M2b (session recovery) and M3a (current-document search) remain next. See the
[roadmap](docs/spec/15-roadmap.md) and [current verification](docs/verification/2026-11-10-m2a-part-b.md).

- Spec: [docs/spec/](docs/spec/) — start at [00-overview.md](docs/spec/00-overview.md)
- Decisions: [docs/adr/](docs/adr/)
- Build: `./build.sh --open` (Swift 6.2+, macOS 26+)

Prior art: [Nextpad++](https://github.com/nextpad-plus-plus/nextpad-plus-plus-macos), an Objective-C++
port. Tessera differs in tracking Notepad++'s own code for exact v8.9.9 behavior; see
[ADR 0005](docs/adr/0005-starting-codebase.md).

Notepad++ is © Don Ho and contributors, GPL-3. Scintilla and Lexilla are © Neil Hodgson (HPND
licence). Boost is under the Boost Software License. Their licence files ship in `Sources/NppEngine/`.
