---
name: lifecycle-formal-verify
description: "Formally verifies Tessera's Unsaved-Work Close / Quit / Snapshot / Rescue lifecycle state machine using Z3 (SMT-LIB2) and exhaustive explicit-state BFS. Use before and after any change to lifecycle.rs, commands/close.rs, rescue.rs, or main.rs window/quit close paths to catch silent data loss, session-payload corruption, rollback leaks, and concurrent quit/close races."
---

# Tessera Lifecycle Formal Verification

Use this skill whenever a change touches Tessera's document close, window close, quit, snapshot, session publication, or untitled-rescue logic. Hand-written GPUI tests exercise linear paths, while this protocol spans 7+ async `.await` suspension points across UI updates and background I/O where a second Quit, window close, `SnapshotTimer` tick, T2 plugin/CLI edit, new window open, Cancel, or I/O failure can land at any suspension point.

## Properties Verified and Concrete Harm

1. **No Silent Data Loss**
   - **Property:** No buffer with unsaved edits (`has_unsaved_edits() == true`) is ever closed by `remove()` or abandoned by `cx.quit()` unless its exact current `(version, format)` was saved, explicitly discarded by the user at that exact `(version, format)` (and durably rescued in `rescued/` when untitled and rescue is enabled), or preserved in a read-back-verified snapshot payload referenced by `session.xml` with zero subsequent edits.
   - **Harm if broken:** The user's unsaved text is silently destroyed without a prompt, save, rescue file, or crash-recovery backup.

2. **Session-Payload Referential Integrity**
   - **Property:** Every payload named by `session.xml` (and every `Retired::Replaced` payload named by `session.xml.bak`) exists on disk in `backup/` with matching format; `remove_payloads` never unlinks a payload while a session file that depends on it still names it.
   - **Harm if broken:** Crash recovery or the next launch reads `session.xml` (or falls back to `session.xml.bak`), hits a missing payload in `backup/`, and loses the user's draft.

3. **Cancel / Failure Atomicity**
   - **Property:** When Close All or Quit is cancelled or fails to save or rescue a document, no tab is closed, every newly written rescue file from that attempt is removed by `Batch::roll_back`, `Lifecycle::quitting` returns to `false`, `SnapshotTimer` restarts if it was running, and `session.xml` is left intact.
   - **Harm if broken:** Clicking Cancel or hitting a disk error leaves half the tabs closed, leaks orphaned files in `rescued/`, wipes `session.xml`, or leaves `quitting == true` / `SnapshotTimer` stopped for the rest of the run.

4. **Single-Flight Termination & Guard Integrity**
   - **Property:** Concurrent Quit triggers (⌘Q, Dock/AppleScript `kAEQuitApplication`, last-window close), overlapping `close_window` calls, and background `SnapshotTimer` ticks cannot run two simultaneous `quit_then` or same-window `close_window` flows, cannot clear `quitting` or restart `SnapshotTimer` while a quit is active, cannot clear `ClosingOnQuit` while another `remove()` is still in flight (which would let `never_empty` + `quit_on_empty` falsely fire), and cannot overwrite `session.xml` with a post-close empty session.
   - **Harm if broken:** Double-pressing ⌘Q or closing two windows rapidly races `session.xml` against background snapshots, wipes `session.xml` to empty, or triggers spurious recursive quits mid-close.

## Coverage Record

- **Verifier:** [tools/verify_lifecycle_model.py](../../../tools/verify_lifecycle_model.py)
- **Tool & reproducible version:** `/opt/homebrew/bin/z3` (`Z3 version 5.4.1 - 64 bit`) + Python 3 stdlib (zero third-party Python packages; runs under `python3 -I`).
- **Sync commit:** `028475e96f968b95a12111e5155fb8bcca169009` (`028475e9`, branch `fix/icon-only-toolbar`).
  - **Important status note at `028475e9`:** HEAD `028475e9` matches `--mode baseline` and reproduces confirmed Findings #1 and #2 (see below). `--mode fixed` models the Track 2 lifecycle fixes (atomic pre-remove dirty/version recheck, pre-quit `cx.windows()` rescan, app-global `Quitting` single-flight guard, per-window closing guard, ref-counted `ClosingOnQuit`). **Once Track 2's commit lands, inspect the diff against `--mode fixed` and bump this sync commit only after confirming the Rust code matches the verified model.**

Check whether your change touches any of these covered files and functions (`git diff --name-only 028475e9..HEAD`):

| File | Covered functions / types |
| --- | --- |
| `crates/tessera/src/lifecycle.rs` | `quit_then`, `take_snapshot`, `payloads_hold_every_text`, `payloads_are_current`, `remove_payloads`, `write_session`, `Lifecycle::{quitting, busy, payloads, retired}`, `SnapshotTimer` |
| `crates/tessera/src/commands/close.rs` | `close_windows_with_rescues`, `close`, `ask_each`, `rescue_and_close`, `remove`, `ClosingOnQuit` |
| `crates/tessera/src/rescue.rs` | `Batch::{prepare, preserve, check_current, roll_back, committed}` |
| `crates/tessera/src/main.rs` | `close_window`, `close_instance`, `never_empty` (`quit_on_empty`) |

## One-Command Verification

Run the full check (typically `< 0.5s`):

```bash
python3 -I tools/verify_lifecycle_model.py --check
```

What `--check` verifies and requires for exit code `0`:
1. **`fixed` passes** both:
   - Z3 SMT-LIB2 (`QF_AUFLIA`) unbounded inductive proof across all 11 base/step obligations (`UNSAT`).
   - Exhaustive explicit-state interleaving BFS across all 4 async protocol scenarios (`0 violations`).
2. **`baseline` (HEAD `028475e9`) fails** in both Z3 and BFS, reproducing Findings #1 and #2 with minimal counterexample traces.
3. **All 6 isolated negative controls fail** in both Z3 (`SAT`) and BFS (shortest counterexample trace):
   - `baseline_post_prompt_edit` (Finding #1a — missing pre-remove dirty/version recheck)
   - `baseline_new_window_mid_quit` (Finding #1b — missing pre-quit `cx.windows()` rescan)
   - `baseline_reentrant_quit` (Finding #2a/b — missing `Quitting` single-flight guard)
   - `baseline_closing_on_quit_race` (Finding #2c — non-ref-counted `ClosingOnQuit` + `cx.defer`)
   - `broken_early_payload_unlink` (missing `session.xml.bak` check for `Retired::Replaced`)
   - `broken_skip_rescue_rollback` (missing `Batch::roll_back` on `Batch::check_current` failure)

Useful flags:
- Inspect only the `fixed` model: `python3 -I tools/verify_lifecycle_model.py --mode fixed -v`
- Inspect only HEAD `028475e9` (`baseline`, exits `1` because findings are present): `python3 -I tools/verify_lifecycle_model.py --mode baseline`
- Inspect a single broken variant: `python3 -I tools/verify_lifecycle_model.py --mode baseline_post_prompt_edit -v`
- Machine-readable report: `python3 -I tools/verify_lifecycle_model.py --check --json`
- Override Z3 path: `python3 -I tools/verify_lifecycle_model.py --check --z3-bin /path/to/z3`

## Reading a Counterexample

The verifier prints two forms of counterexample:

1. **Exhaustive BFS shortest trace** (e.g., 5–11 numbered steps):
   - Read the numbered steps top to bottom; each step is one indivisible `cx.update` turn or one `.await` completion, tagged with the exact Rust `file:line` and function name.
   - Restate the violation for the user as a short numbered sequence in Tessera's terms (for example: *"1. `quit_then` enters `ask_each` and passes clean `a.txt`; 2. while awaiting the prompt for `new 1`, a T2 edit dirties `a.txt`; 3. `rescue_and_close` only checks untitled discards and calls `remove()` on `a.txt`, destroying version 1."*).
2. **Z3 SMT-LIB2 `SAT` witness**:
   - Names the failing inductive obligation (e.g., `step_close_remove_tab`) and prints the concrete symbolic values (`d0`, `doc_ver`, `doc_saved_ver`, `num_docs`, `snap_num_docs`, `p0`, `active_removals`, `closing_on_quit_depth`) showing a single atomic step that transitions from a valid state (`Inv(S)`) into an invalid state (`¬Inv(S')`).

## Real Bug vs. Modeling Error

When a check fails after you change Rust code or update the model, distinguish the two cases before touching anything:

1. **Trace the counterexample line-by-line against the real Rust code.**
   - Open every `file:line` named in the trace.
   - Ask: *Is each transition in the trace actually possible in the Rust code, with `.await` suspension points in those exact places?*
2. **If YES — it is a real bug.**
   - Do **not** weaken the invariant or hide the interleaving in the model.
   - Fix the Rust code (adding a failing Rust test if the code's cognitive complexity is above 5 or as required by ADR 0015), update the model only if the fix introduces a new verified mechanism, and re-run `--check`.
3. **If NO — it is model drift or a modeling error.**
   - Example: the Rust code now holds a guard across an `.await`, reorders two steps inside one `cx.update` turn, or intentionally retires a `Retired::Clean` payload after `session.xml` drops it (`lifecycle.rs:138-141`).
   - Update the transition or predicate in `tools/verify_lifecycle_model.py` so every indivisible model step matches one indivisible `cx.update` turn in Rust, verify that all 6 negative controls still fail, and re-run `--check`.

## Bounds, Assumptions, and What Is NOT Covered

**What IS verified:**
- **Z3 SMT-LIB2 (`QF_AUFLIA`):** Proves all 4 safety invariants inductively for **unbounded** numbers of documents (`num_docs >= 1`), versions, formats, and payload IDs using sound Skolemization over arbitrary document index `d_bad` and target `d0` / payload `p0`.
- **Exhaustive explicit-state BFS:** Explores 100% of reachable multi-step async interleavings across all 4 protocol scenarios within these explicit bounds:
  - 1–2 windows (`W0`, plus dynamic mid-quit `W1` or concurrent `close_window(W0)`/`close_window(W1)`).
  - 1–2 initial documents per scenario (named clean/dirty + untitled dirty) plus 1 dynamically opened dirty document (`c.txt`).
  - Up to 2 concurrent `quit_then` actors, 2 concurrent `close_window` actors, and 1 background `SnapshotTimer`.
  - Bounded environment budgets per trace: 1–2 T2 edits / format changes / clean saves, 1 mid-quit new window open, 1 external payload readback failure, and `QUIT_ROUNDS = 2` (models both retry and exhaustion-fallthrough; Rust uses `3`).

**Assumptions:**
- GPUI executes each `cx.update` closure atomically on the main thread without interleaving another `cx.update` inside it.
- `safe_save`'s settings door (`Root::write_private`, `seed_private`, `remove_observed`) performs atomic file publication and refuses symlinks/hard links.
- `save_document` either leaves the buffer clean (`!has_unsaved_edits()`) or fails/refuses without falsely reporting clean.

**What this check does NOT cover:**
- Low-level filesystem atomicity, symlink/ACL/hard-link confinement, and `RENAME_SWAP` races (already exhaustively checked by `one_rule_checker.rs` and `settings_checker.rs`).
- Zed's internal `workspace::prepare_windows_to_quit` or `Pane::remove_item` implementation details beyond their modeled contract.
- Large-file mode (`documents.is_large(id)` skipping snapshots — treated as missing payload falling through to `NoBackupDoSaveFile`), cloned tabs across views (`survivors()`), project panel prompts (`ask_at_exit`), and `fileCloseAllGiven` (`Close All but Pinned`) partial-close semantics.
- Liveness / fairness (e.g., unbounded continuous T2 edits starving snapshot mode into falling through to `NoBackupDoSaveFile` is modeled via bounded `QUIT_ROUNDS`, not infinite-trace fairness).

## Updating This Verification

Whenever you make an intentional change to any file in the Coverage Record:
1. Inspect `git diff <sync-commit>..HEAD` for all 4 covered files.
2. Update `tools/verify_lifecycle_model.py` so every `.await` suspension point, guard, and atomic `cx.update` transition matches the updated Rust code.
3. Run `python3 -I tools/verify_lifecycle_model.py --check` and confirm exit `0` (`fixed` passes, `baseline` and all 6 negative controls fail).
4. Prove the check still catches breaks by temporarily disabling a guard (or inspecting the matching `--mode <negative-control>`), confirming failure, and restoring cleanly.
5. Update the **Sync commit** in this `SKILL.md` to the new verified commit SHA.

If covered code changed across several commits without being rechecked, run `/maintain-formal-verification-skill` to audit drift and bring the model and sync commit back into alignment.
