# Formal models, property tests, a smaller tree and a faster gate (folded into 0.6.0)

Owner goal (2026-11-29, unattended): make the gate faster; make implicit state machines explicit
and model-check them with everystate (TLA+); turn fixed bugs into property tests; find and prove
implicit invariants; delete what the tree no longer needs; audit; release.

The same owner goal's perf hill-climb, audit run 2, feature sweep and theme belong to the 0.6.0
run on `feat/v0.6.0` (`docs/specs/release-0.6.0/spec.md`), which another session owns. This run
does not touch that run's files: `tools/perf/*`, `perf_probe.rs`, `plugins*.rs`, `highlight.rs`,
`plugin_rpc/src/{client,folder}.rs`, Lexilla fuzzing, `crates/lexilla/src/document.{h,cxx}`,
`crates/lexilla/upstream/scintilla/src/*`, `SHA256SUMS`, `npp_core` `api.rs` `find_word`,
`autocomplete.rs`, `run.rs`, `find_in_files`, `tessera_tools.rs`, `agent.rs`, `links.rs`,
`find.rs`, `tab_settings`/`zed_settings` and `fs.rs`. Findings in those files go to that run.

2026-11-29: the 0.6.0 run asked for this work as a branch to fold into `feat/v0.6.0`, so there is
one release and one gate run. This run therefore does not bump the version, merge to `main`, tag,
install or purge. It hands over `feat/formal-ci`, cut from `feat/v0.6.0` at `dd6258da`, with
`feat/v0.6.0` merged in again before handover.

## Ground rules

- Integration branch `feat/formal-ci`, worktree `/Users/mneves/dev/PROJETOS/tessera-formal-ci`,
  from `dd6258da`. The worker branches `feat/formal-prop` and `feat/formal-del` started at
  `572deb31`; their commits are rebased onto it. The models were written in the
  `tessera-formal` worktree, so their cited line numbers are at `572deb31`.
- Builds: `KACHE_DISABLED=1`, a per-worktree `CARGO_TARGET_DIR` under
  `/Volumes/MARCUS_S7/ARCHIVE/dev-scratch/notepad++_macos/formal-0.5.1/`, and a per-worktree
  `--cfg tessera_worktree_*` in `RUSTFLAGS`.
- The base gate (`./init.sh --app --archive --advisories` at `572deb31`, a detached worktree) is
  the green baseline and the gate-time baseline.
- Load average was 850 at the start, so wall-clock timings are reported with the load beside
  them. Each gate change is judged on CPU seconds and on the work removed: builds, test cases and
  files that no longer run. Wall time alone does not decide it.
- The builder of a change never reviews it: Opus workers' changes go to Codex for review.

## Tracks

| # | Track | Seat | Output |
| --- | --- | --- | --- |
| 1 | Gate speed | main | `init.sh`; timings in this file |
| 2 | State machines on the save, reload and snapshot path | Opus worker | `docs/formal/{safe-save,…}/`, `FINDINGS-save.md` |
| 3 | State machines in processes, RPC and timers | Opus worker | `docs/formal/{pi-rpc,…}/`, `FINDINGS-rpc.md` |
| 4 | Bug ledger and property tests | Opus worker | `docs/formal/bug-ledger.csv`, proptest suites |
| 5 | Deletion: `archive/swift` and dead code | Opus worker | a smaller tree, link check |
| 6 | Fixes for confirmed findings | workers, Codex review | failing test first |
| 7 | Security review of the release delta | `mneves-security` | verdict on the exact commit |
| 8 | Handover to the 0.6.0 run | main | branch, SHA, commands and results; CHANGELOG lines |

## What a top practitioner would add

1. **Unasked work.** They would link each model to the code it describes, through cited
   `file:line` transitions and, where possible, a trace check (`everystate conform`). Without
   that link a model only proves itself. They would also run negative controls, so a property
   that holds vacuously shows up.
2. **Rawest material.** The pre-squash history of 1,524 commits, 621 of them fixes, rather than
   the changelog's summary. For the gate, per-test-binary timings rather than `init.sh`'s
   per-check totals.
3. **Methods.** Exhaustive model checking on small bounds, property-based tests that generalize
   a bug class (round-trips, idempotence, bounds, no panic on arbitrary input), mutation-style
   negative controls, and phase-parallel gate lanes. Stable cargo still locks the whole build
   directory (fine-grained locking is nightly-only, cargo#16155), so only lanes with separate
   target folders can overlap.
4. **Evidence beyond us.** Evidence that does not depend on this session:
   - everystate's exit codes;
   - proptest's shrunk counterexamples;
   - the full `init.sh` on the final commit;
   - a different-model review;
   - the link checker and the generators' `--check` modes after the deletion.
5. **Five years out.** Things to avoid:
   - Models nobody runs. They join the gate behind an opt-in flag, because everystate is an extra
     tool and a plain `./init.sh` needs none.
   - A ledger that claims "every bug" without counting. It counts every fix commit.

## Red team

| Likely cause of failure | Trigger | Cheapest early experiment |
| --- | --- | --- |
| Models pass because they omit the step that matters | modeler abstracts the race away | negative control per spec; cited transitions reviewed against code |
| Deleting the archive breaks a generator or a normative link | `gen_codepages.py`, `gen_lexer_goldens.py`, spec links | generator `--check` and a link checker before the merge |
| A gate change hides a failure (parallel lanes swallow an exit status) | background jobs in zsh | a deliberately failing check in each lane under `--print-plan`-free dry run |

Simpler route: only parallelize `init.sh`. Rejected as the whole answer: the owner asked for every
track, and the deletion and the release-build dedupe remove work instead of overlapping it.
Verdict: run the tracks, gate on evidence.

## Results so far

- **Models.** 8 machines (TLA specs) in 7 folders of `docs/formal/`, 59 checks, every exit code
  matching its `EXPECT` (`docs/formal/check.sh`, 69 s wall, 12 s CPU). Findings: `FINDINGS-save.md` (R1, S1–S3) and
  `FINDINGS-rpc.md` (9 items, 5 in the 0.6.0 run's files).
- **Gate.**
  - Lanes: `init.sh` runs in four lanes. `build` (fmt, clippy, `cargo test --no-run`), `sanitizers`
    and `other` run at once, and `run` (save-orderings, test, release-build, perf-probe-off, app)
    starts when `build` and `sanitizers` end.
  - Removed work: `release-build` now builds `build.sh`'s package set, and `--archive` is gone
    with `archive/swift`.
  - Proof: `tests/scripts_test.py` breaks one check in each lane under stubs and asserts the exit
    status and every `tests.json` row. It caught the first draft storing the literal `$!` as the
    pid, so the lanes neither waited nor reported.
  - Interrupt: zsh starts background lanes with SIGINT ignored, so Ctrl-C used to leave them
    building. `stop_lanes` stops every child of `init.sh`, and each process is stopped before its
    children are listed, then all get TERM and CONT, and the run exits 130. A stub run in which
    `cargo clippy` keeps starting processes every 2 ms left 100–200 running with the earlier
    list-then-kill and none with this (3 runs each).
  - Model checker: `EVERYSTATE` names everystate's prebuilt `native/darwin-<arch>/everystate`
    binary; the npm launcher needs Node 20.11 or later just to find it.

## Decisions

- 2026-11-29: no 0.5.1. The work folds into 0.6.0 on the 0.6.0 run's request (one release, one
  gate run).
- 2026-11-29: `archive/swift` is deleted. It stays recoverable at tag `v0.5.0`. Live inputs that
  tools still read move under `tools/`. The strongest alternative was keeping it for the
  generators, but that keeps 13 MB of duplicated upstream C++ for two rarely-run oracles.
- 2026-11-29: Cloudflare, Electron, iOS and web standards do not apply. Tessera is a local-only
  macOS app with no web service: no `wrangler` or `package.json` exists, and nothing reaches the
  network unless the user asks (AGENTS.md, "Local only").
