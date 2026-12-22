# 00 — Overview and compatibility contract

## Goal

A native macOS editor that a Notepad++ user can switch to without relearning: the same files
(settings, themes, UDLs, shortcuts, macros, sessions) and the same results when editing, searching
and converting encodings. Built in Rust on Zed's editor and workspace crates (ADR 0011), with AI
calls through pi (ADR 0012).

## Baseline (pinned)

| Component | Version | Source |
|---|---|---|
| Notepad++ | v8.9.9, commit `41cd10385b579e1bfbf0c0e8d8036ccdd3110ca7` (2026-11-06) | github.com/notepad-plus-plus/notepad-plus-plus |
| Zed | v1.33.0, commit `3b41dc26161f439597e42a189131869c46775d8c`; GPUI at `72729192efec27c9f1072f5fba3c272dc38ee2fa` | github.com/zed-industries/zed and github.com/zed-industries/gpui (crates as git dependencies, `Cargo.lock`); ten vendored with patches ([01-architecture.md](01-architecture.md), Boundaries) |
| Rust | 1.100.0 (Zed's pin) | `rust-toolchain.toml` |
| pi | 1.5.2 or later, the user's install | pi.dev (`@earendil-works/pi-coding-agent`) |

Upgrades follow [16-upstream-tracking.md](16-upstream-tracking.md).

## In scope

1. **Formats.** Read and write every Notepad++ user file at v8.9.9's layout: `config.xml`,
   `langs.xml`, `stylers.xml` and `themes/*.xml`, `userDefineLang.xml` and `userDefineLangs/`,
   `shortcuts.xml` (shortcuts, macros, Run commands, Scintilla keys), `session.xml` with its
   `backup/` payloads, `contextMenu.xml`, `tabContextMenu.xml`, `functionList/` and
   `overrideMap.xml`, `autoCompletion/`, `nativeLang.xml`/`localization/`, project workspace
   files, and the zero-byte flag files. `toolbarButtonsConf.xml` is read, never written: its
   hidden buttons are hidden, its custom icons are not loaded, and a copied settings folder keeps
   the file as it was (CFG-TOOLBAR-1, windows-mapping.md).
2. **Behavior.** Editing (multi-caret, column mode, column editor, line operations, sorts, case
   conversion, auto-indent, auto-completion, brace and tag matching, smart highlight, marks 1–5,
   bookmarks, folding, change history), search (Normal / Extended / Regex with Notepad++'s Boost
   flavor, Find in Files, Mark, incremental search, results panel), encodings (detection, BOMs,
   46 code pages, conversion), EOL handling, macros, Run commands, hashing tools, large-file mode,
   file monitoring, session snapshot and periodic backup.
3. **Commands.** Every runtime menu command of v8.9.9 (~480) has a disposition: match, adapt
   (macOS form, same effect), exception (documented reason), or non-goal.

## Out of scope

- Loading Windows plugin DLLs. Plugin records in `shortcuts.xml` and `config.xml` are preserved
  inertly so files round-trip. Tessera's plugins run out of process over the `tessera-plugin/1`
  JSON-RPC protocol in a sandbox (M8, [10-plugins.md](10-plugins.md),
  [ADR 0020](../adr/0020-out-of-process-plugins.md)).
- Windows shell features with no macOS meaning (tray icon, `-systemtray`, file-association
  registry writes, Explorer context menu). Each is listed in [windows-mapping.md](windows-mapping.md).
- Notepad++'s auto-updater, and Plugins Admin's Available and Updates tabs, which download a list
  from the network. Tessera's Plugins Admin manages installed plugins only (chapter 10).

## Status (`1.0.0-beta.11`)

Milestones M0–M9, macOS power tools (`docs/specs/bbedit-features/spec.md`), speed and audit
hardening ([beta-11.md](../specs/perf-hillclimb/beta-11.md)), Agents Notes and sandboxed ACP agents (`docs/specs/agentnotes/plan.md`), formal
verification ([160 model and trace checks](../formal/README.md)), property-testing suites, security residual closure, and the
native SwiftUI iOS/iPadOS companions (`TesseraIOS` & `AgentNotesIOS`) are all consolidated into **`1.0.0-beta.11`**
on **Zed v1.33.0** ([15-roadmap.md](15-roadmap.md)). Counts
from the generated docs:

- [command-coverage.md](command-coverage.md): 478 of v8.9.9's 480 main-menu commands performed
  (57 by a Zed action, 421 by Tessera). Only the updater's two items remain disabled.
- [02-formats/config.md](02-formats/config.md) (CFG-FIELD-1): all 309 `config.xml` fields read
  and written at v8.9.9's layout. 255 are applied, 44 have no effect on macOS, and 10 are
  kept for other reasons.
- Notepad++'s own oracles run as tests (`TESSERA_NPP_ORACLE`): the FunctionList cases,
  UrlDetection, the xmlValidator schemas against the files Tessera writes, and the shipped model
  files' round trips ([14-conformance.md](14-conformance.md)).
- App Intents (8 extension intents + 3 foreground document intents), Quick Look, and `Tools › Tessera`
  power tools ship in the bundle ([12-macos-integration.md](12-macos-integration.md)). The
  release's history and gaps are listed in `CHANGELOG.md`.

## What "compatible" means, testably

- **Reference profiles.** Parity is measured against official Notepad++ v8.9.9 portable builds on
  Windows 11 with "Beta: Use Unicode UTF-8 for worldwide language support" on (macOS is a UTF-8
  system, [ADR 0006](../adr/0006-utf8-system-code-page.md)) and system locales en-US (ANSI code
  page 1252), pt-BR (1252) and ja-JP (932). Each profile starts from a clean `-settingsDir`.
- **Writer rule.** Tessera writes v8.9.9's layout, so files open in Notepad++ v8.9.9 unchanged in
  meaning. Readers also accept documented later layouts (example: post-8.9.9 master moves
  `incrementalSearchBarAtTop` from `GUIConfig name="Searching"` to `FindHistory`).
- **Round-trip.** Semantic by default: unknown elements and attributes survive a load/save.
  Byte-exact where content is hashed (`shortcuts.xml`, whose HMAC is in `config.xml`).
- **Oracle.** Behavior claims are proven by differential fixtures captured from the reference
  build ([14-conformance.md](14-conformance.md)). Until a fixture exists, the claim is marked
  unverified in its chapter.

## Chapters

| File | Owns |
|---|---|
| [01-architecture.md](01-architecture.md) | modules, bridge, document model, concurrency, lifecycle |
| [02-formats/](02-formats/) | one file per Notepad++ format: `config.md`, `langs.md`, `project.md`, `session.md`, `shortcuts.md`, `stylers.md`, `udl.md` |
| 03-editing.md · 04-search.md · 05-encodings.md | behavior chapters (M1–M3) |
| 06-commands.md · 07-panels.md · 08-preferences.md | UI surface (M5–M7) |
| 09-macros-run-tools.md · 10-plugins.md · [11-cli-and-launch.md](11-cli-and-launch.md) | M5, M8, M9 |
| 12-macos-integration.md · 13-a11y-l10n.md | platform chapters |
| 14-conformance.md · 16-upstream-tracking.md | proof and maintenance |
| [15-roadmap.md](15-roadmap.md) | milestones and exit criteria |
| [windows-mapping.md](windows-mapping.md) | every Windows-only surface and its macOS decision |
| [portability-ledger.csv](portability-ledger.csv) | every upstream file Tessera compiles, ports, generates from or patches (Zed included); the Swift build's was in `archive/swift/docs/` (removed in 0.6.0; see tag `v0.5.0`) |

Each chapter is written at the start of the milestone that implements it, before its code.
Behavior entries use one template: requirement id, normative description, upstream source
(`path:line@v8.9.9`), macOS adaptation or exception, edge cases (blank, malformed, huge input),
fixture ids.
