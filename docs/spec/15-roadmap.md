# 15 — Roadmap

Each milestone ships a working app, starts by writing its spec chapters, and ends only when its
exit checks pass. Who plans, writes and reviews is in [AGENTS.md](../../AGENTS.md). Re-based on Rust and Zed ([ADR 0011](../adr/0011-rust-on-zed.md)); the earlier Swift prototype's
behavior chapters stay normative.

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

## State (`1.0.0-beta.11`, 2026-12-16)

All milestones M0–M9, macOS power tools, Agents Notes (macOS & Linux), TesseraIOS & AgentNotesIOS (`iPhone`/`iPad`),
and sandboxed ACP agents ship on **Zed v1.32.0** and **Rust 1.100.0**.
Beta 11 delivers [empirical performance, wire-bytes, zero-CLS, concurrency, and CI improvements](../specs/perf-hillclimb/beta-11.md) (`160` formal checks, `AgentNotesIOS` concurrent save livelock fix, SIMD backward plain search, conditional ETag cache, expanded property tests) over Beta 10.
Beta 10 hardens `agentnotes_ios_core` with `safe_save` revision checks and `O_NOFOLLOW` confinement, fixes async concurrency and accessibility issues in `AgentNotesIOS` and `TesseraIOS`, and hardens build scripts.
Beta 9 avoids relinking identical Swift inputs and restricts CI cache writes to main.
Beta 8 improves [Mark All and Find All](../specs/perf-hillclimb/beta-8.md).
Beta 7 restores idle I/O worker retirement and models [note duplication](../formal/vault-duplicate/README.md).
Beta 6 added [iOS workflow models](../formal/README.md), one-shot save approval, faster
document loading and bounded catalog compression. The [measurement report](../specs/perf-hillclimb/beta-6.md)
records the workloads, layout changes, regressions and remaining limits.

| # | Merged into `feat/integration` | Left open |
|---|---|---|
| M1 | 79041cd (with M2) | — |
| M2 | 79041cd; session restore, snapshots off by default (CFG-DEV-6) and the change-history margin in afeae00; VIEW-EXT-1 in eda843a (`documents/external_change.rs`) | — |
| M3 | e92965f; Find in Projects in 9951c26 | — |
| M4 | de75af6; the UDL dialog in 4c2ad48 | — |
| M5 | f1466ed, the command wave e9128fd, waves A–E (5b8338d … 3912fe4) | 2 of 480 commands left with reasons ([command-coverage.md](command-coverage.md)) |
| M6 | c74394b, fixes 2e1b79c; the panels waves 69c89b4 and c15569e; the Project Panels config 83d5df5 | — |
| M7 | 51bbe6a; the remaining Preferences rows in tracks T1–T5 (5662e41 … 9951c26); the gaps waves a94c7cc and 4914400; menu-state 8a82481 | 44 `config.xml` fields have no effect on macOS ([02-formats/config.md](02-formats/config.md)) |
| M8 | 969469f | — |
| M9 | d9cba60 (tessera-cli, agent mode); Spotlight in 4c2ad48; the macOS waves d0da22b and 4432cc1; the command-line waves b2b76a7, 3a2926c and 928d783 | App Intents (MAC-INT-2), Quick Look (MAC-QL-1) and the text service (MAC-SVC-1) are built; they are proved in Shortcuts and `qlmanage` at install ([12-macos-integration.md](12-macos-integration.md)) |

This table records the milestone baseline now shipped in **`1.0.0-beta.11`** (including 478/480
Notepad++ menu coverage, Liquid Glass icon, BBEdit-inspired `Tools › Tessera` power tools, lag
probe and live menu sweep, Agents Notes on macOS and Linux, TesseraIOS & AgentNotesIOS companions, sandboxed ACP
agents, 160 formal checks, historical-bug property suites, empirical Hillclimb speedups,
Notepad++ `v8.9.9.1` & Nextpad++ macOS parity enhancements, and security audit findings closed). The full build proof runs
`./init.sh --app --formal --advisories` at the release commit with
the pinned compiler (`tools/pinned_toolchain.zsh`). Live app verification and the security gate are
separate release checks.
