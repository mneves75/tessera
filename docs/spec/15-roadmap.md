# 15 — Roadmap

Each milestone ships a working app, starts by writing its spec chapters, and ends only when its
exit checks pass. Who plans, writes and reviews is in [AGENTS.md](../../AGENTS.md).

| # | Scope | Chapters written first | Exit checks |
|---|---|---|---|
| M0 | Engine: Notepad++'s Scintilla Cocoa + Lexilla (with UDL) + Boost search built by SwiftPM; SwiftUI window shows a styled file | 00, 01, ADRs | `swift build`; tests prove cpp lexing, Boost-only regex (lookbehind, `\K`, multi-line), regex error text, constants without drift; app launches; `upstream.lock` verifies |
| M1 | Open, edit, save one file: encodings (BOM, uchardet, code pages), EOL detection and conversion, atomic save, read-only, untitled docs | 05-encodings, 02-formats/backup (payloads) | round-trip fixtures per encoding and EOL; malformed and huge input tests; save-failure tests |
| M2 | Tabs, two views, clone, BufferStore, external-change detection, `session.xml` + snapshot recovery | 02-formats/session, 03-editing (views) | lifecycle tests: close clone vs last, quit dirty, crash recovery, newer-on-disk |
| M4a | Read half of M4, ahead of M3 (owner, 2026-11-10): Notepad++'s `langs.model.xml`, `stylers.model.xml` and `DarkModeDefault.xml` colour every language through the extracted lexer setup ([ADR 0009](../adr/0009-languages-and-styles-extract.md)) | 02-formats/langs, stylers | every language in `langs.model.xml` resolves to a lexer the engine has; snapshots of seven languages in both appearances; the installed app colours a non-C file |
| M3 | Search: Normal / Extended / Regex, Find, Replace, Find in Files, Count, Mark, incremental search, results panel; three rounds (M3a current document, M3b results panel and files, M3c incremental and marks) | 04-search, ADR 0008 | oracle fixtures: zero-length matches, supplementary characters, Extended escapes, replace syntax |
| M4 | Languages, `langs.xml`, `stylers.xml`, themes, UDL load/save and editor, Style Configurator | 02-formats/langs, stylers, udl | every shipped theme and UDL round-trips; lexer-per-language table matches `ScintillaEditView.cpp` |
| M5 | Commands and menus (all ~480), `shortcuts.xml`, key mapping, macros, Run, hashing tools | 06-commands, 09-macros-run-tools, 02-formats/shortcuts | every `IDM_*` has a disposition; macro replay fixtures; HMAC trust flow |
| M6 | Panels: Function List, Document Map, Document List, Folder as Workspace, Projects, Clipboard History, Character Panel | 07-panels, 02-formats/functionList, project | parser fixtures per functionList file |
| M7 | Preferences (24 pages) and `config.xml` complete; localization | 08-preferences, 02-formats/config, 13-a11y-l10n | every `config.xml` field read/written at v8.9.9 layout |
| M8 | Native plugin C ABI (small, versioned) | 10-plugins | sample plugin loads, calls commands, survives unload |
| M9 | macOS integrations: Quick Look, App Intents, Spotlight, agent CLI | 12-macos-integration | per-feature checks |

The conformance oracle ([14-conformance.md](14-conformance.md)) is built during M1 and grows with
each milestone.
