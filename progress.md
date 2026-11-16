# Progress — Tessera on Rust and Zed

Branch `feat/rust-zed`. Spec: [docs/specs/rust-zed/spec.md](docs/specs/rust-zed/spec.md);
tickets: [docs/specs/rust-zed/issues/](docs/specs/rust-zed/issues/).
The Swift build's own progress log is `archive/swift/progress.md`.

## What this run ships

M0 of the Rust app as 0.3.0: Zed's editor and workspace in our own binary, the Notepad++ menu bar
(full, M0 commands wired), save through the atomic bound writer, the AI panel on pi, no
unrequested network. Not this run: M1 onward (encodings and line-ending gaps, session.xml,
search syntax, styles, macros, plugins), re-planned in `docs/spec/15-roadmap.md`.

## Recorded conflict

AGENTS.md says merging to `main` is the owner's; the run template pre-approves merging after
verification. The owner's explicit task wins (global precedence), so this run merges after
verification passes, and AGENTS.md keeps its rule for runs that do not say otherwise.

The global big-change rule names the `reviewer` agent, which runs on Opus; AGENTS.md says the
model that built a change never reviews it, and Opus built this branch (workers and main session).
The project rule wins: the crossed review runs on Codex (GPT-6.1 Sol through `codex-auto`) with the
`reviewer` agent's brief (write and run tests from the requirements, leave app code alone). If no
Codex account can run, Fable 5.2 at high takes the seat and the error is recorded here.

## Plan and acceptance

| # | Task | Acceptance | State |
|---|---|---|---|
| 1 | Archive the Swift app under `archive/swift/` | `archive/swift/init.sh` green from there (390 tests) | done (46e22c8, c86810a) |
| 2 | Spikes E1 (Zed as library), E2 (encodings, regex), pi RPC negative control | numbers in ADR 0011, 0013; 0 tool events in ADR 0012 | done |
| 3 | ADRs 0011–0013, superseded marks on 0001–0005, 0007–0009 | each ADR states decision, evidence, rejected options | done |
| 4 | T1 workspace and pins | `cargo metadata` resolves; pure crates test alone | done |
| 5 | T2 `safe_save` (worker) | its tests and clippy green; reviewed by the main session | done (fb9c1cc, cc06a39; merged 7fdb414) |
| 6 | T3 `pi_rpc` (worker) | its tests and clippy green; reviewed by the main session | done (84e6468, 097b00c) |
| 7 | T4 menu table generator | `--check` 0 clean, 1 after a hand edit | done (28b4811; re-checked 0 and 1) |
| 8 | T5 app crate | `cargo test -p tessera`; live acceptance in the spec | done (973a1b2; live R1–R7 on the debug build, pi from a bare `PATH`) |
| 8a | Zed's logs stay in Tessera's folder (found live: every launch truncated `~/Library/Logs/Zed/telemetry.log`) | `zed_logs_stay_in_tesseras_data_folder` fails without the vendored `paths` patch, passes with it | done (ba940d2) |
| 8b | The built `Tessera.app`, started by launchd, with a real pi answer | byte-exact save, quit prompt, pi found without `TESSERA_PI` | done (live at 95e66f8: CRLF save byte-exact, real pi answered, Zed's telemetry.log untouched) |
| 9 | T6 `init.sh`, `build.sh`, docs | `./init.sh` green | done (95e66f8; `./init.sh --app` all 8 checks pass) |
| 10 | Review: crossed review on Codex (see Recorded conflict), mneves-verify, code-review, improve | no open finding above low | in progress: Codex review 1 (6 findings) and 2 (shutdown P2, fixed 9a52846); verify 1 FAIL (Find, save whitespace, Finder launch; fixed f626bfc); verify 2 (fresh, full, at f626bfc) FAIL: Dock/AppleScript quit loses unsaved edits, Save All refuses silently after Overwrite, no syntax colours; improve P1 folder trust fixed 772620f; Codex review 3: symlink-swap race and Finder-timing race documented, unreadable launch file opens as a tab (open). Owner 2026-11-16: "yes to all, continue". Fixed 580d392 (Dock/AppleScript quit asks, Save All and quit name refusals, syntax colours; unreadable file = error tab, pinned); verify 3 running |
| 11 | Release 0.3.0: CHANGELOG, merge, tag v0.3.0, cleanup, `cargo clean` | tag on origin; `git status` clean | waits for verify 3 |

## Full coverage (owner goal, 2026-11-16)

"Implement all features, do not stop until all Notepad++ features are implemented and verified."
Measured by `docs/spec/command-coverage.md` (15-roadmap.md): every command of v8.9.9's main menu
performed, or disabled with a recorded reason. Each release ships a working app and passes
`./init.sh --app`, a crossed review and a fresh source-blind verification before its merge.

| # | Release | Scope | Acceptance | State |
|---|---|---|---|---|
| C1 | 0.4.0 command wave | every missing command a linked Zed action performs, and the small Tessera ones (map: scratchpad command-wave-map.md, to be checked in as docs/specs/command-wave/) | coverage rises by every ZED/SMALL row; one test per Tessera command; live spot checks | planned |
| C2 | 0.5.0 M1 encodings | 05-encodings parity | 15-roadmap M1 exit checks | planned |
| C3 | 0.6.0 M2 session and lifecycle | 02-formats/session, 03-editing; carries Codex review 4 (P2, plausible): AppleScript `quit` replies before the question is answered (suspend the event, reply userCanceledErr on Cancel); the refused-save slot is process-global (scope it to the quit); the quit question names a launched file "untitled" | M2 exit checks | planned |
| C4 | 0.7.0 M3 search | 04-search, ADR 0013 | M3 exit checks | planned |
| C5 | 0.8.0 M4 languages and styles | langs, stylers, UDL | M4 exit checks | planned |
| C6 | 0.9.0 M5 macros, Run, shortcuts | 06, 09, shortcuts | M5 exit checks | planned |
| C7 | 0.10.0 M6 panels | 07-panels | M6 exit checks | planned |
| C8 | 0.11.0 M7 preferences, l10n | 08, config | M7 exit checks | planned |
| C9 | 0.12.0 M8 plugins | 10-plugins | M8 exit checks | planned |
| C10 | 1.0.0 M9 macOS integrations, coverage complete | 12-macos-integration | no "missing" row without a reason | planned |
