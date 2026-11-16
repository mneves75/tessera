# 15 — Roadmap

Each milestone ships a working app, starts by writing its spec chapters, and ends only when its
exit checks pass. Who plans, writes and reviews is in [AGENTS.md](../../AGENTS.md). Re-based on
Rust and Zed on 2026-11-15 ([ADR 0011](../adr/0011-rust-on-zed.md)); the Swift milestones M0–M2,
M4a are in `archive/swift/` and their behavior chapters stay normative.

"All Notepad++ features" is measured by [command-coverage.md](command-coverage.md): every `IDM_*`
command of v8.9.9's main menu, performed or shown disabled.

| # | Scope | Chapters written first | Exit checks |
|---|---|---|---|
| M0 | Walking skeleton on Zed (0.3.0): our own main, Notepad++ menu bar, save through `safe_save`, status bar, AI panel on pi, no unrequested network | ADR 0011–0013, `docs/specs/rust-zed/` | `./init.sh`; live: open, edit, save byte-exact; no socket in 40 s; pi answer replaces a selection in one undo |
| M1 | Encodings and line endings at Notepad++ parity: CR-only and mixed endings, NUL-bearing text, Notepad++'s code pages and uchardet detection, conversions as unsaved edits (EOL ones undoable; Convert to an encoding empties undo, ENC-MENU-1), "new N" untitled names, read-only | 05-encodings | the E2 fixtures all byte-exact; round-trip per code page; malformed and huge input |
| M2 | Session and lifecycle: `session.xml`, snapshot recovery, VIEW-EXT-1 external changes, quit rules (VIEW-QUIT-1), main and sub view semantics | 02-formats/session, 03-editing | lifecycle tests: quit dirty, crash recovery, newer-on-disk |
| M3 | Search: Normal / Extended / Regex with Boost syntax (ADR 0013), Find in Files, Count, Mark, results panel, incremental search | 04-search, ADR 0013 | oracle fixtures: zero-length matches, supplementary characters, Extended escapes, replace syntax |
| M4 | Languages and styles: Notepad++'s languages coloured by Lexilla through a Zed highlight overlay, Zed grammars kept for brackets, indentation and outline only ([ADR 0017](../adr/0017-languages-on-lexilla.md)), `langs.xml`, `stylers.xml`, themes, UDL and its editor | 02-formats/langs, stylers, udl | every language in `langs.model.xml` has a highlighter; every shipped theme round-trips |
| M5 | Commands to full coverage, `shortcuts.xml` and Notepad++ key bindings, macros, Run, hashing tools | 06-commands, 09-macros-run-tools, 02-formats/shortcuts | command-coverage.md has no "missing" row without a recorded reason; macro replay fixtures |
| M6 | Panels: Function List, Document Map, Document List, Folder as Workspace, Projects, Clipboard History, Character Panel | 07-panels, 02-formats/functionList, project | parser fixtures per functionList file |
| M7 | Preferences and `config.xml`; localization | 08-preferences, 02-formats/config, 13-a11y-l10n | every `config.xml` field read and written at v8.9.9 layout |
| M8 | Plugin interface (small, versioned) | 10-plugins | a sample plugin loads, calls commands, survives unload |
| M9 | macOS integrations (Quick Look, App Intents, Spotlight, agent CLI); AI agent mode with scoped tools, opt-in | 12-macos-integration, a new ADR beside 0012 | per-feature checks; the agent mode's negative control |

The conformance oracle ([14-conformance.md](14-conformance.md)) is built during M1 and grows with
each milestone.
