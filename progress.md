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

## Plan and acceptance

| # | Task | Acceptance | State |
|---|---|---|---|
| 1 | Archive the Swift app under `archive/swift/` | `archive/swift/init.sh` green from there (390 tests) | done (46e22c8, c86810a) |
| 2 | Spikes E1 (Zed as library), E2 (encodings, regex), pi RPC negative control | numbers in ADR 0011, 0013; 0 tool events in ADR 0012 | done |
| 3 | ADRs 0011–0013, superseded marks on 0001–0005, 0007–0009 | each ADR states decision, evidence, rejected options | done |
| 4 | T1 workspace and pins | `cargo metadata` resolves; pure crates test alone | done |
| 5 | T2 `safe_save` (worker) | its tests and clippy green; reviewed by the main session | |
| 6 | T3 `pi_rpc` (worker) | its tests and clippy green; reviewed by the main session | done (84e6468, 097b00c) |
| 7 | T4 menu table generator | `--check` 0 clean, 1 after a hand edit | done (28b4811; re-checked 0 and 1) |
| 8 | T5 app crate | `cargo test -p tessera`; live acceptance in the spec | |
| 9 | T6 `init.sh`, `build.sh`, docs | `./init.sh` green | |
| 10 | Review: reviewer agent, cross-model review, mneves-verify | no open finding above low | |
| 11 | Release 0.3.0: CHANGELOG, merge, tag v0.3.0, cleanup, `cargo clean` | tag on origin; `git status` clean | |
