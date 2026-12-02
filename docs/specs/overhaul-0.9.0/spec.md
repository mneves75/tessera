# Overhaul 0.9.0

Status: resolved · Type: release · Owner: main session · Base: v0.8.0 (`c6d46704`) · Integration branch: `overhaul/0.9.0`

## Problem Statement

Tessera 0.8.0 shipped an empirical performance, formal-verification and security round, but the
project's own requirement ledger still carries fixable defects: `docs/SECURITY.md` lists known
residuals, several of which are real bugs a user can hit (an undo that disappears after the vault
is busy, renames a crash can undo, image previews with no memory bound, links the preview and the
snapshot resolve differently, permission prompts whose options can share an id, an agent sandbox
grant based on a folder's name alone). The verification gate's wall-clock time (a 76-minute
release build behind the full test run on 2026-11-27) slows every release. The Tessera-only
surfaces have grown screen by screen without a pass on what each one must show first.

## Solution

One release, 0.9.0, that closes every residual that can be closed without a design change,
proves each fix with a test that fails on 0.8.0, models the undo state machine in TLA+, turns the
remaining uncovered historical bug classes into property tests, shortens the gate's critical path,
improves launch cost only where a frozen harness shows a gain beyond noise, deepens the modules
where recent change concentrates, and simplifies the Tessera-only screens without touching
Notepad++'s generated menus or formats.

## User Stories

1. As a note author, I want Desfazer to stay offered when the vault is busy, so that I can undo once the other operation ends.
2. As a note author, I want renames, Trash moves and restores to survive a crash, so that a power cut does not silently undo them.
3. As a note author, I want an import's exclusion list to be durable before any note it excludes, so that a crash never exposes an excluded note to an agent.
4. As a note author, I want the preview and the agent snapshot to agree on which attachment a link names, so that what I see excluded is what the agent cannot read.
5. As a note author, I want a crafted image to be refused instead of exhausting memory, so that previewing an attachment is always safe.
6. As an agent user, I want a permission prompt whose options share an id to be refused, so that a misbehaving adapter cannot turn my refusal into consent.
7. As an agent user, I want the sandbox to grant a package folder only when the folder really is that package, so that a look-alike path cannot widen an agent's reach.
8. As the maintainer, I want every historical bug class that can recur to have a property test, so that a regression fails the gate.
9. As the maintainer, I want the full gate to finish sooner with the same checks, so that releases are cheaper.
10. As a user, I want Tessera to launch and idle at least as cheaply as 0.8.0, so that the app stays light.
11. As a user, I want each Tessera-only screen to lead with what I need for its task, so that I spend less time reading.

## Implementation Decisions

- The library's undo becomes an explicit state: a step is reserved while its operation runs and returns to the stack on any refusal that left the vault unchanged. The TLA+ vault-move model gains the undo stack and a Busy outcome, with an as-shipped configuration that reproduces the loss.
- Folder synchronisation after a rename follows the save writer's existing rule: never fail after publication; report an unsynced result instead.
- An import confirms the exclusion list's folder synchronisation before its first note write.
- One link resolver serves both the preview and the snapshot's exclusion marking; where they disagreed, the snapshot's stricter reading wins (it is the security boundary).
- Image previews share one decoded-size budget, checked from the header before decoding.
- A permission request with duplicate option ids is malformed and refused.
- A package-folder grant needs a regular `package.json` whose name matches the folder.
- The gate keeps every check; only scheduling changes, measured base against candidate back to back on a quiet machine.
- Performance changes follow the hillclimb discipline: one hypothesis per iteration, frozen harness, median of N, keep only gains beyond noise with a green gate, log every attempt.
- Not edited: Zed crates and `vendor/zed`, Notepad++'s generated menu and shortcut tables, its XML formats.

## Testing Decisions

- A good test exercises behaviour through a module's interface and fails on 0.8.0's behaviour (each new test carries a recorded negative control). New tests only where the repo's rule allows (complexity above 5 or a regular expression).
- Seams (highest available, existing first): the save writer's public rename/Trash/restore functions with its fault hooks; the notes core's move and import interfaces; the library's undo through its GPUI test harness; the preview's decode entry; the agent panel's permission-request handling and the sandbox reach function; the single link resolver, with an agreement property over both call sites; the formal suite (`docs/formal/check.sh`); `init.sh` timings; `tools/perf/bench.py`.
- Prior art: `crates/*/tests/properties.rs`, `docs/formal/*/` as-shipped configurations, the sandbox tests under `crates/agent_panel/tests/`.

## Out of Scope

- Layout-shift (CLS) and wire-byte tracks: Tessera is a native GPUI app with no web pages and no network unless the user asks; its one web surface, the Agents Notes HTML export, was verified in 0.8.0.
- Residuals that need a design change or an upstream edit: outbound network inside the agent sandbox (1), `F_FULLFSYNC` policy (7), `pi-acp` (3), the vendored Zed items (15, 40), and the accepted-by-threat-model items.
- The two Notepad++ commands left with recorded reasons.

## Further Notes

Tickets 01–13 were removed by the finishing commit (see git history). Track notes from executors: `track-<letter>.md`. The campaign's working state
(baselines, decision log) is kept outside the repository.
