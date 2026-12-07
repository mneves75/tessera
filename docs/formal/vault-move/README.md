# VaultLock / NoteMove / Exclusions (`VaultMove.tla`)

**Promise.** Every note move (`rename`, `trash`, `restore`, `undo(Undo::Trashed)`) holds `VaultLock` (`flock` on the vault root) from reading `agent-exclude.json` through the filesystem move and exclusion update, so a concurrent `RunWorkspace::from_vault` snapshot never sees an excluded note at an unlisted path. A refused rename onto a taken destination checks the destination *before* calling `NoteMove::cover`, and any filesystem move failure after `cover`/`exclude` rolls back newly added destination entries via `NoteMove::abort` while still holding `VaultLock`.

Model of `notes_core::NoteMove` (`crates/notes_core/src/meta.rs:97-238`) and `agentnotes::ops::{move_note, trash, undo, restore}` (`crates/agentnotes/src/ops.rs:215-395`) concurrent with `RunWorkspace::from_vault` (`crates/run_workspace/src/snapshot.rs`).

## Run

```sh
EVERYSTATE=<path to everystate 0.4.1> docs/formal/check.sh docs/formal/vault-move
```

Observed (2026-12-01, runner exit 0):

| Config | Purpose | Exit | Distinct / generated | Violated |
|---|---|---|---|---|
| `VaultMove.cfg` | fixed `move_note` pre-check + `NoteMove::abort` rollback + V9-1 `save_locked_durably` | 0 | 164 / 326 | |
| `VaultMoveAsShipped.cfg` | as shipped (`move_note` called `cover` before checking destination) | 12 | 19 / 25 | `RefusedRenameNeverExcludesOther` (Residual 25) |
| `VaultMoveNoRollback.cfg` | pre-check only, without `NoteMove::abort` on post-cover move failure | 12 | 35 / 46 | `FailedMoveLeavesListClean` |
| `MutNoLock.cfg` | negative: omit `VaultLock` mutual exclusion | 12 | 52 / 163 | `ExcludedNeverInSnapshot` |
| `MutNoPreCover.cfg` | negative: defer `cover` until after filesystem move | 12 | 29 / 37 | `ExcludedNoteStaysCovered` |
| `MutNoDurableCover.cfg` | negative (V9-1): `cover`/`exclude` use `save_locked` instead of `save_locked_durably` | 12 | 66 / 102 | `ExcludedNoteStaysCovered` |

## States (`MoveState`)

| State | Code | Meaning |
|---|---|---|
| `locked` | `MoveState::Locked` (`meta.rs:99`) | `VaultLock` acquired and `agent-exclude.json` read; destination not yet added |
| `checked` | `move_note` / `restore` (`ops.rs:217-222`, `:377-382`) | Destination verified absent via `symlink_metadata` |
| `covered` | `MoveState::Covered { added }` (`meta.rs:102`) | Destination listed if needed; `added` tracks entries this move inserted |
| `moved` / `fsFailed` | `move_bound` / `trash` / `restore_trashed` | Filesystem move succeeded or failed |

## Transitions

| Action | Code | Effect |
|---|---|---|
| `MoveBeginRename` / `MoveBeginTrash` / `MoveBeginRestore` | `NoteMove::begin` (`meta.rs:129-139`) | Acquires `VaultLock::try_acquire` (else `MetaError::Busy`); reads `agent-exclude.json` and `covers` |
| `MoveCheckDest` | `ops::move_note` (`ops.rs:217-222`), `ops::restore` (`:377-382`) | Checks `to.symlink_metadata()` before touching `agent-exclude.json`; refuses taken names cleanly |
| `MoveCover` / `MoveCoverUnsynced` / `MoveCoverFail` | `NoteMove::cover` (`meta.rs:152-160`), `NoteMove::exclude` (`:170-206`) | Saves destination durably (`save_locked_durably`) before moving; `Unsynced` removes the unconfirmed entry and refuses the move |
| `PowerCut` | power cut after durable move | Reverts `excludeList` to `durableExcl`; proves `save_locked_durably` prevents V9-1 |
| `MoveFsOk` / `MoveFsFail` | `move_bound` (`ops.rs:231-240`), `trash` (`:246-272`), `restore_trashed` (`:303-315`) | Renames / trashes / restores via `safe_save`; failures route to `MoveAbort` |
| `MoveAbort` | `NoteMove::abort` (`meta.rs:193-211`) | Under `VaultLock`, removes only entries in `added` while leaving pre-existing entries intact |
| `MoveFinish` | `NoteMove::finish` (`meta.rs:218-228`), `NoteMove::keep` (`:236-238`) | Drops `from` for renames; keeps `from` for `trash`; releases `VaultLock` |
| `SnapBegin` / `SnapRead` / `SnapEnd` | `RunWorkspace::from_vault` (`snapshot.rs`) | Acquires `VaultLock::acquire`, loads exclusions, copies non-excluded notes |
