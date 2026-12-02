# Findings: v0.7.0 (`run-apply`, `vault-move`, `agent-permission`)

Models: `run-apply/RunApply.tla`, `vault-move/VaultMove.tla`, `agent-permission/AgentPermission.tla`, `agent-permission/EgressProxy.tla`, checked with `everystate 0.4.1`. Run any folder with:

```sh
EVERYSTATE=<everystate> docs/formal/check.sh docs/formal/<folder>
```

## Results

| Machine | Positive configs (exit 0, distinct states) | Negative controls and findings (exit 12 / 13) |
|---|---|---|
| `run-apply` | `RunApply` 17,332 | `RunApplyAsShipped` (V7-1, exit 12); `MutNoPreCheck`, `MutOverwriteAgentEdit`, `MutDropUndoOnBookkeeping` |
| `vault-move` | `VaultMove` 56 | `VaultMoveAsShipped` (Residual 25, exit 12); `VaultMoveNoRollback` (V7-2, exit 12); `MutNoLock`, `MutNoPreCover` |
| `agent-permission` | `AgentPermission` 44,586; `EgressProxy` 4,992 | `MutNoStaleCheck`, `MutNoPolicyDeny`, `MutNoJudgeOnAnswer`, `MutAllowAlways`, `MutSlotBeforeAuth` (exit 12); `MutResetDeadline` (exit 13) |

## Findings, ranked by severity

### Residual 25 (fixed): a refused rename onto a taken name excluded the existing note

1. `ops::move_note` (`crates/agentnotes/src/ops.rs:215-220` before fix) called `NoteMove::cover` before checking whether `to` already existed.
2. Renaming an excluded note onto an existing unexcluded note wrote `to` into `.agentnotes/agent-exclude.json`, then failed in `move_bound` with `SaveError::NameTaken`.
3. The existing note at `to` became excluded from agent snapshots even though nothing moved.

**Status: fixed** in `crates/agentnotes/src/ops.rs` (`move_note` now checks `to.symlink_metadata()` before `cover`, matching `ops::restore`) and `crates/notes_core/src/meta.rs` (`MoveState::Covered { added }` + `NoteMove::abort`). Verified by `VaultMoveAsShipped.cfg` (exit 12) -> `VaultMove.cfg` (exit 0) and failing-first test `ops::tests::refused_rename_onto_taken_name_never_excludes_existing_note`.

### V7-2 (fixed): a failed move after `cover`/`exclude` left the destination excluded

Even with a pre-check on `to`, if `move_bound` or `restore_trashed` failed *after* `cover`/`exclude` succeeded (for example `SaveError::FileChangedOnDisk` on `from`, or a concurrent `NameTaken` race), the destination stayed listed in `agent-exclude.json`.

**Status: fixed** via explicit `MoveState` and `NoteMove::abort` (`crates/notes_core/src/meta.rs`), called on failure in `ops::{move_note, restore, undo}` (`crates/agentnotes/src/ops.rs`). Verified by `VaultMoveNoRollback.cfg` (exit 12) -> `VaultMove.cfg` (exit 0), `notes_core::tests::note_move_abort_rolls_back_only_newly_added_exclusions`, and `ops::tests::refused_rename_onto_taken_name_never_excludes_existing_note`.

### V7-1 / Residual 10 edge case (fixed): `Undo::is_empty()` ignored pending `baselines` when `steps` was empty

1. When `RunWorkspace::apply` applied a `ChangeKind::Deleted` whose vault file was already absent, `apply_one` returned `Ok(Outcome::Applied(None))` (`steps` remained empty, while `baselines` received the `Rebaseline` and `set_baseline` removed the baseline).
2. `Undo::is_empty()` previously checked `self.steps.is_empty() && !self.pending`, returning `true` even when `baselines` was non-empty and even if `save_manifest()` failed (`Error::Bookkeeping`), hiding `Desfazer` while `run.json` drifted from memory (Residual 10).

**Status: fixed** in `crates/run_workspace/src/apply.rs` by replacing `pending: bool` and `snapshot_done: bool` with explicit `UndoState` (`Empty | Pending | Reverting`) and `RebaselineState` (`SnapshotPending | SnapshotSettled`) enums. `Undo::is_empty()` now returns `matches!(self.state, UndoState::Empty)`. Verified by `RunApplyAsShipped.cfg` (exit 12) -> `RunApply.cfg` (exit 0) and failing-first test `run_workspace::tests::deleting_an_already_absent_file_keeps_undo_when_manifest_save_fails`.

## Accepted / Documented Residuals

- **Residual 10 (`run.json` drift until retry or Desfazer):** if `save_manifest()` fails in `apply` after `set_baseline`, memory is ahead of `run.json` on disk until `Desfazer` runs and saves the manifest (`RunApply.tla` `BookkeepingPendingImpliesUndoOffered` holds for all applied changes).
- **Residual 18 (`Trash/` restore & old-place exclusion):** `ops::restore` always excludes the top-level destination before moving out of `Trash/`, and `NoteMove::finish` failure keeps the old path listed (safe over-exclusion).
- **Residual 26 (`agentnotes::library::undo_last` Busy refusal):** `library.rs:513` pops `Step::File(undo)` before dispatching `ops::undo` on a background thread; a `MetaError::Busy` refusal does not push it back. Not modeled in `VaultMove.tla`; kept out of scope for this track.
- **Residual 20 (`EgressProxy` unauthenticated connection pool):** an unauthenticated local process can occupy up to `MAX_CONNECTIONS` (32) slots for at most `PROXY_TIMEOUT` (15 s) each, but cannot acquire a `MAX_TUNNELS` (16) slot or hold a socket past the single request deadline (`EgressProxy.tla`).
