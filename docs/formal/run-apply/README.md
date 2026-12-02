# RunWorkspace Apply / Conflict / Undo / Bookkeeping (`RunApply.tla`)

**Promise.** `RunWorkspace::apply` writes every change through `safe_save`, keeps conflicts beside the user's note, returns `Undo` even on `Error::Bookkeeping`, and keeps `Desfazer` offered (`!Undo::is_empty()`) whenever vault steps or run bookkeeping (`baselines` / `run.json`) remain pending. `RunWorkspace::undo` checks all vault steps before changing anything, never overwrites a vault edit made since `apply`, never re-overwrites a snapshot file modified by the agent after `RebaselineState::SnapshotSettled`, and keeps `baseline/` aligned with `manifest.baseline`.

Model of `RunWorkspace::apply` (`crates/run_workspace/src/apply.rs:474-534`) and `RunWorkspace::undo` (`:577-647`) over a 2-file changeset with retries, external vault races, post-apply agent snapshot edits, and baseline/manifest failures.

## Run

```sh
EVERYSTATE=<path to everystate 0.4.1> docs/formal/check.sh docs/formal/run-apply
```

Observed (2026-12-01, runner exit 0):

| Config | Purpose | Exit | Distinct / generated | Violated |
|---|---|---|---|---|
| `RunApply.cfg` | fixed `UndoState`/`RebaselineState` with all faults & races | 0 | 17,332 / 32,372 | |
| `RunApplyAsShipped.cfg` | as shipped (`Undo::is_empty` ignored `baselines`) | 12 | 344 / 344 | `BookkeepingPendingImpliesUndoOffered` (finding V7-1) |
| `MutNoPreCheck.cfg` | negative: omit `check_undo_steps` & revision check | 12 | 478 / 602 | `NoVaultOverwriteOnRacer` |
| `MutOverwriteAgentEdit.cfg` | negative: ignore `SnapshotSettled` on retry | 12 | 6,188 / 7,748 | `LaterAgentEditSurvivesRetry` |
| `MutDropUndoOnBookkeeping.cfg` | negative: drop `Undo` on `Error::Bookkeeping` | 12 | 64 / 66 | `NoLostUndoOnBookkeeping` |

## States (`UndoState` / `RebaselineState`)

| State | Code | Meaning |
|---|---|---|
| `empty` | `UndoState::Empty` (`apply.rs:55`) | Nothing to undo (`is_empty() == true`) |
| `pending` | `UndoState::Pending` (`apply.rs:57-60`) | Apply recorded steps and/or rebaselined entries (`is_empty() == false`) |
| `reverting` | `UndoState::Reverting` (`apply.rs:63-68`) | `undo` passed `check_undo_steps` and is reverting steps/baselines/manifest |
| `done` | `Undo::finish` (`apply.rs:133-139`) | Steps, baselines, and `run.json` all reverted; transitions back to `Empty` |
| `SnapshotPending` / `SnapshotSettled` | `RebaselineState` (`apply.rs:155-161`) | Tracks whether `undo` already settled the snapshot file before `set_baseline` |

## Transitions

| Action | Code | Effect |
|---|---|---|
| `ApplyStepOk` | `apply_one` (`apply.rs:375-456`), `set_baseline` (`changeset.rs:429-457`) | Applies change or writes `(agente)` copy; records `Step` + `Rebaseline`; updates `baseline/` and `manifest.baseline` |
| `ApplySetBaselineFail` | `apply` (`apply.rs:525-527`) | `set_baseline` fails atomically (old baseline kept); returns `Error::Bookkeeping` with `Undo` |
| `ApplyFinishOk` / `ApplyFinishManifestFail` | `save_manifest` (`lib.rs:178-185`, called `apply.rs:529-533`) | Flushes `run.json` or returns `Error::Bookkeeping` with `Undo` (Residual 10) |
| `VaultRaceBetweenCalls` | external vault edit | Another writer edits a vault file between `apply` and `undo` (or between `undo` retries) |
| `AgentEditSnapshot` | agent edit in sandbox | Agent edits snapshot file between `apply` and `undo` (or between `undo` retries) |
| `UndoCallRefused` / `UndoCallStart` | `check_undo_steps` (`apply.rs:536-567`), `enter_reverting` (`:112-129`) | Refuses whole if any step changed (`Error::UndoRefused`); else enters `Reverting` |
| `UndoStepOk` / `UndoStepRaceFail` | `undo` step loop (`apply.rs:584-621`) | Restores via `write_atomically_checking_revision` / `trash` / `restore_trashed`; aborts on race |
| `UndoBaselineStepOk` / `UndoSnapshotSettledBaselineFail` | `undo` baseline loop (`apply.rs:623-637`) | Restores snapshot once (`SnapshotPending -> SnapshotSettled`), then `set_baseline` |
| `UndoSaveManifestOk` / `UndoSaveManifestFail` | `save_manifest` + `Undo::finish` (`apply.rs:638-639`) | Flushes `run.json` and transitions to `Empty`; failure keeps `Reverting` for retry |
