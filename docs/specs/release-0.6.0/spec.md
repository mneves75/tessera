# Tessera 0.6.0 — speed, audit run 2, live verification, Liquid Glass theme

Owner goal (2026-11-28, run unattended): hill-climb latency, bytes and lag; audit every layer
and fix every finding; implement and live-test every feature; fork the macOS Classic Zed theme
and match Liquid Glass as far as a theme can; bump, document, merge, tag, install, clean up.
Nothing may change how Tessera looks.

This file is the map. Tickets live in `issues/`. Bulky evidence stays outside the tree, under
`<external-scratch>/tessera/v060-evidence/`.

## Ground rules for this run

- Branch `feat/v0.6.0`, worktree `$HOME/dev/PROJETOS/tessera-v060`, from `572deb31`.
- Every build: `KACHE_DISABLED=1`, `CARGO_TARGET_DIR=…/cargo-target-v060` on the SSD,
  `RUSTFLAGS="-C symbol-mangling-version=v0 --cfg tokio_unstable --cfg tessera_worktree_v060"`,
  and the pinned 1.98.1 toolchain first on `PATH`. A benchmarked binary must have printed its own
  `Compiling tessera (…/tessera-v060/…)` line. It is copied to a SHA-named file before it is
  measured.
- The builder of a change never reviews it. The main session and the Opus executors are the same
  model, so independent review goes to Codex (`gpt-6.2-sol`). Fable takes it when Codex cannot run.
- Changes to `lifecycle.rs`, `commands/close.rs`, `rescue.rs` or the `main.rs` quit paths need
  `lifecycle-formal-verify` before and after, plus a failing test first. The hill-climb avoids
  those files.
- A Zed change goes through a ledger row, the vendored copy, the `[patch]` entry and then
  `python3 -I tools/vendor_zed.py --check`.

## Tracks

| # | Ticket | Owner seat | Blocked by |
| --- | --- | --- | --- |
| 01 | [Perf harness](issues/01-perf-harness.md) | Opus executor, Codex review | — |
| 02 | [Hill-climb round 2](issues/02-hillclimb.md) | main + executors | 01 |
| 03 | [Security audit run 2](issues/03-audit-run-2.md) | main (parent), hunters/verifiers | — |
| 04 | [Audit fixes](issues/04-audit-fixes.md) | executors, Codex review | 03 |
| 05 | [Live feature sweep](issues/05-feature-sweep.md) | main via cua-driver | 02, 04 |
| 06 | [Liquid Glass theme fork](issues/06-liquid-glass-theme.md) | frontend executor | — |
| 07 | [Release 0.6.0](issues/07-release.md) | main | 02, 04, 05, 06 |

## What a top practitioner would add (owner's "deeper, not bigger" questions)

1. **Unasked work.** Lag means how long a keystroke and a scroll take on a big file, and the
   0.5.0 round never measured either. The first deliverable is therefore a harness that measures
   them, not a fix:
   - GPUI's own `profiler` feature: input-to-present latency histograms and per-frame draw
     phases;
   - retired instructions per keystroke from `proc_pid_rusage` (`ri_instructions`).
   It must be proven sensitive before any fix is trusted. Separately, the audit covers what
   run 1 deferred, re-checks what changed since then, and adds the Zed subsystems that are
   compiled in but meant to stay inert (extensions, language servers, network client).
2. **Rawest material.** Measurements over assumptions:
   - Perf: retired instruction counts, `sample` stacks of the main thread while typing,
     `cargo bloat`/`nm` size attribution by crate, `cargo tree -e features -i` for why a crate
     links.
   - Audit: the source at `572deb31`, not run 1's prose.
   - Theme: Apple's HIG JSON (Materials, Color, Liquid Glass) and Zed's theme JSON schema v0.2.0.
3. **Methods and tools.**
   - Perf: interleaved A/B (one launch of each binary per round) with an A/A noise band, median
     of N, and an instruction count that holds steady when wall time is noisy. The load average
     is in the hundreds.
   - Audit: the coverage ledger (`validate-coverage-ledger.cjs`, `validate-findings.cjs`) and
     fresh verifiers.
   - Fixes: failing test first.
   - Features: `cua-driver`, which has Accessibility and Screen Recording, drives the real app
     with real key events and records the screen.
4. **Evidence beyond us.**
   - The OS counters themselves (instructions, footprint, sockets).
   - The two ledger validators.
   - `init.sh`'s full gate (fmt, clippy, every test, sanitizers, vendored-Zed check).
   - `cargo audit` advisories.
   - A different-model review.
   - Screenshots and recordings of the real app.
   - For the theme, Zed loading it without errors.
5. **Five years out.** The parts most likely to be regretted:
   - A perf win nothing guards. Keep the harness in the tree.
   - An audit that only re-reads what run 1 saw. Seed from the source diff, not run 1's prose.
   - A theme that claims "Liquid Glass" beyond what a theme can express. State the limit in
     the theme's README.

## Red team

| Likely cause of failure | Trigger | Cheapest early experiment |
| --- | --- | --- |
| A "win" is noise. The load average was 650–860 at the start. | wall-clock medians | A/A run of one binary against itself; keep a change only when it clears the band, and prefer instruction counts |
| A stale binary voids a row | shared target or kache | own `--cfg`, `KACHE_DISABLED=1`, check the `Compiling` line, SHA-named copies |
| An audit fix breaks save or lifecycle | `fs.rs`, `safe_save`, `lifecycle.rs` | failing test first; full `init.sh` on the final SHA; formal lifecycle check if those files change |

A simpler route would fix the obvious suspects without measuring. It is rejected: the owner
asked for tracked metrics, and an unmeasured change cannot be kept or reverted honestly.
Verdict: build the harness first, then ship.

## Decisions so far

- 2026-11-28: one map for the whole release. Perf round 2 results also extend
  `docs/specs/perf-hillclimb/spec.md`, and audit findings get their own tickets under
  `docs/specs/audit-0.6.0/` once run 2 confirms them.
- 2026-11-30: the live sweep found one real regression at the end of the release: EDIT-URL-1's
  `NoUrlFinder` had turned `Edit > On Selection > Open File` into a no-op, because the command was
  Zed's and Zed resolves through the finder the audit disabled. Ticket 08 performs the command in
  Tessera, as NppCommands.cpp:762-846 has it, after an independent Codex review of the first
  attempt. The sweep-tool fix (`e55aec7b`) substitutes a document's name inside a menu path and
  matches the Window menu's numbered labels, which clears the last of the six old sweep failures.
- 2026-11-29: the orchestrating session stopped on a usage quota with audit tickets 01, 03, 04
  and 05 mid-flight. Their uncommitted work was saved as WIP commits (`a252dba0`, `bfb8c86c`,
  `8daca586`, `1c5f1ccf`) on the pushed `fix/a060-NN` branches, and fresh executors resumed each
  from those. Red-first evidence is re-shown on each branch. Ticket 05's perf before/after is
  measured by the main session after the merge, as the first C1/C2 rows of ticket 02.
