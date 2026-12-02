# Library undo stack (`LibraryUndo.tla`)

**Promise.** Desfazer in the Agents Notes library is never lost to a refusal. A file undo runs off
the main thread; while it runs its step stays on the stack, reserved, and no second undo starts.
The step leaves the stack when the undo happened or failed after it started moving the note, and
stays offered when the undo was refused with the vault as it was (`MetaError::Busy` because a
snapshot, an import or the CLI holds `VaultLock`, a taken name, a list that cannot be saved).
Steps pushed while it runs go above it, so the stack keeps the order the operations happened in.

Model of `UndoStack`, `Library::undo_last` and `Library::run` (`crates/agentnotes/src/library.rs`)
over `agentnotes::ops::undo` and `ops::Failed::refused` (`crates/agentnotes/src/ops.rs`), with
`notes_core::NoteMove::begin` refusing as `MetaError::Busy` (`crates/notes_core/src/meta.rs`).
Two notes are renamed once each, in either order; another holder takes and releases the lock at
any time.

## Run

```sh
EVERYSTATE=<path to everystate 0.4.1> docs/formal/check.sh docs/formal/library-undo
```

Observed (2026-12-02, runner exit 0):

| Config | Purpose | Exit | Distinct / generated | Violated |
|---|---|---|---|---|
| `LibraryUndo.cfg` | fixed: the step stays reserved while its undo runs | 0 | 46 / 91 | |
| `LibraryUndoAsShipped.cfg` | v0.8.0: `undo_last` popped the step before dispatching; Busy did not push it back | 12 | 23 / 31 | `UndoNeverLost` (Residual 26) |
| `MutPushOnTop.cfg` | rejected fix: pop, then push a refused step back on top | 12 | 33 / 51 | `NewestOnTop` |

`LibraryUndoAsShipped` counterexample (5 states): `Rename(1)` → `TakeLock` → `UndoStart` (step
popped) → `UndoBusy`: note 1 is still renamed and the stack is empty.

`MutPushOnTop` counterexample (6 states): `Rename(1)` → `UndoStart` → `Rename(2)` while the undo
runs → `TakeLock` → `UndoBusy`: the stack is `<<2, 1>>`, so the next Desfazer undoes the older
rename before the newer one.

## Variables

| Variable | Code |
|---|---|
| `stack` | `UndoStack::steps` (only `Step::File(Undo::Renamed)` here) |
| `running` | `UndoStack::running` (the reserved index; the model keeps the note it names) |
| `place` | where each note is on disk |
| `heldElsewhere` | another process or window holds `VaultLock` |

## Actions

| Action | Code | Effect |
|---|---|---|
| `Rename(n)` | `Library::confirm_rename` → `ops::rename`; `Library::take_in` pushes the undo | needs the lock free |
| `TakeLock` / `ReleaseLock` | `RunWorkspace::from_vault`, `notes_core::import`, CLI | another holder |
| `UndoStart` | `Library::undo_last` → `UndoStack::start` | reserves the newest step (fixed) or pops it (as shipped) |
| `UndoMoved` | `ops::undo` → `Ok`; `Library::run` → `UndoStack::settle(ix, false)` | the note moves back, the step leaves |
| `UndoBusy` | `NoteMove::begin` → `MetaError::Busy`; `ops::Failed { refused: true }` → `UndoStack::settle(ix, true)` | nothing moved, the step stays |

## Invariants

| Invariant | Meaning |
|---|---|
| `UndoNeverLost` | a note still renamed, whose undo is not running, has its step on the stack |
| `NewestOnTop` | the stack keeps the renames' order |
| `StepsAreLive` | no step twice, and only for a note that is renamed |

Not modeled: a failure after the move started (`Failed { refused: false }`), which drops the step
as v0.8.0 did; list steps (`Step::Listed`), which are undone on the main thread and pushed back on
a failed save.
