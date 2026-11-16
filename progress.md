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
| 10 | Review: crossed review on Codex (see Recorded conflict), mneves-verify, code-review, improve | no open finding above low | in progress: Codex review 1 (6 findings) and 2 (shutdown P2, fixed 9a52846); verify 1 FAIL (Find, save whitespace, Finder launch; fixed f626bfc); verify 2 (fresh, full, at f626bfc) FAIL: Dock/AppleScript quit loses unsaved edits, Save All refuses silently after Overwrite, no syntax colours; improve P1 folder trust fixed 772620f; Codex review 3: symlink-swap race and Finder-timing race documented, unreadable launch file opens as a tab (open). Loop closed per mneves-verify: **blocked, owner decides** |
| 11 | Release 0.3.0: CHANGELOG, merge, tag v0.3.0, cleanup, `cargo clean` | tag on origin; `git status` clean | blocked: verification failed, no merge or tag |
