# Macro Recorder & Playback Undo (`MacroPlayback.tla`)

**Promise.** `Recorder` replaces independent `recording: bool` and `playing: usize` fields with `RecorderPhase::Idle | Recording { pending_inputs } | Playing { depth }`, making simultaneous recording and playback unrepresentable at compile time. Stopping recording flushes `pending_inputs` before leaving `Recording`, `PlaybackGuard` clears `Playing` on task cancellation/unwind, and `UndoSteps::suspend` removes the suspended buffer before closing its transaction so `UndoSteps::drop` never double-ends a transaction on panic.

Model of `crates/tessera/src/commands/macros.rs` (`Recorder`, `RecorderPhase`, `PlaybackGuard`, `perform`, `play_steps`, `flush_pending_inputs`) and `crates/tessera/src/playback.rs` (`UndoSteps`, `play_runs`).

## Run

```sh
EVERYSTATE=<path to everystate 0.4.1> docs/formal/check.sh docs/formal/macro-playback
```

Observed (`everystate 0.4.1`, runner exit 0):

| Config | Purpose | Exit | Distinct / generated | Violated |
|---|---|---|---|---|
| `MacroPlayback.cfg` | `RecorderPhase` enum + flush on stop + `UndoSteps::suspend` remove + `PlaybackGuard` | 0 | 22 / 72 | |
| `MutRecordDuringPlayback.cfg` | negative (as shipped): `perform` starts recording while `playing > 0` | 12 | 18 / 34 | `NoRecordDuringPlayback` |
| `MutSkipFlushOnStop.cfg` | negative: transition `Recording -> Idle` without flushing `pending_inputs` | 12 | 7 / 9 | `PendingInputsFlushedBeforeStop` |
| `MutDoubleEndOnSuspendPanic.cfg` | negative (as shipped): `UndoSteps::suspend` keeps opener in `open` so panic double-ends | 12 | 22 / 54 | `UndoTransactionBalanced` |
| `MutLeakPlaybackOnCancel.cfg` | negative (as shipped): task cancellation at `.await` skips post-await `playing` decrement | 12 | 19 / 36 | `PlaybackGuardBalanced` |

## Invariants

| Invariant | Meaning |
|---|---|
| `NoRecordDuringPlayback` | Recording and playback are mutually exclusive; `pending_inputs` is empty during playback |
| `UndoTransactionBalanced` | No double-end occurs and no open transaction leaks after playback finishes or unwinds |
| `PendingInputsFlushedBeforeStop` | `Idle` never retains unflushed `pending_inputs` |
| `PlaybackGuardBalanced` | `RecorderPhase::Playing` holds iff a playback task is active |
