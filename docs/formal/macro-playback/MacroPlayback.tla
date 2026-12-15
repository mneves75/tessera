--------------------------- MODULE MacroPlayback ---------------------------
(***************************************************************************)
(* Macro Recorder / PendingInput Flush / Playback Undo Transaction model   *)
(* (`crates/tessera/src/commands/macros.rs` and                            *)
(*  `crates/tessera/src/playback.rs`).                                     *)
(*                                                                         *)
(* Models:                                                                 *)
(*   - `RecorderPhase::Idle | Recording { pending_inputs } | Playing`      *)
(*   - `PlaybackGuard` RAII cleanup on task cancellation/drop              *)
(*   - `flush_pending_inputs` before Stop Recording & keystrokes             *)
(*   - `UndoSteps` open/suspend/close_all/Drop transaction balance         *)
(*                                                                         *)
(* Positive config: `MacroPlayback.cfg` (exit 0)                           *)
(* Negative controls (exit 12):                                            *)
(*   - `MutRecordDuringPlayback.cfg`     (`FixPhaseEnum = FALSE`)          *)
(*   - `MutSkipFlushOnStop.cfg`          (`FixFlushOnStop = FALSE`)        *)
(*   - `MutDoubleEndOnSuspendPanic.cfg`  (`FixSuspendRemove = FALSE`)      *)
(*   - `MutLeakPlaybackOnCancel.cfg`     (`FixPlayGuard = FALSE`)          *)
(*   - `MutLeakHandingOnOnPanic.cfg`     (`FixHandingOnGuard = FALSE`)     *)
(***************************************************************************)
EXTENDS Naturals

CONSTANTS
  FixPhaseEnum,      \* RecorderPhase enum forbids Recording while Playing
  FixFlushOnStop,    \* Stop Recording flushes pending_inputs before going Idle
  FixSuspendRemove,  \* UndoSteps::suspend removes opener before end() so Drop never double-ends
  FixPlayGuard,      \* PlaybackGuard::drop schedules async leave_playing on task cancellation
  FixHandingOnGuard  \* HandingOnGuard::drop resets HANDING_ON on unwind

VARIABLES
  phase,               \* "Idle" | "Recording" | "Playing"
  pendingInputs,       \* 0..2
  steps,               \* 0..3
  playDepth,           \* 0..1
  playbackActive,      \* BOOLEAN: whether async playback task is actually running
  cleanupPending,      \* BOOLEAN: detached PlaybackGuard::drop cleanup task queued
  undoOpen,            \* BOOLEAN: whether UndoSteps.open holds the active buffer
  undoTxDepth,         \* 0..2: actual open Zed transaction depth on buffer
  undoErr,             \* BOOLEAN: double-end / unbalanced transaction
  simultaneousRecPlay, \* BOOLEAN: recording started while playback was active
  handingOn,           \* BOOLEAN: clipboard_history::HANDING_ON thread-local flag
  copyDispatching      \* BOOLEAN: inside focused.dispatch_action in copy_then_record

vars == <<phase, pendingInputs, steps, playDepth, playbackActive, cleanupPending,
          undoOpen, undoTxDepth, undoErr, simultaneousRecPlay, handingOn,
          copyDispatching>>

TypeOK ==
  /\ phase \in {"Idle", "Recording", "Playing"}
  /\ pendingInputs \in 0..2
  /\ steps \in 0..3
  /\ playDepth \in 0..1
  /\ playbackActive \in BOOLEAN
  /\ cleanupPending \in BOOLEAN
  /\ undoOpen \in BOOLEAN
  /\ undoTxDepth \in 0..2
  /\ undoErr \in BOOLEAN
  /\ simultaneousRecPlay \in BOOLEAN
  /\ handingOn \in BOOLEAN
  /\ copyDispatching \in BOOLEAN

Init ==
  /\ phase = "Idle"
  /\ pendingInputs = 0
  /\ steps = 0
  /\ playDepth = 0
  /\ playbackActive = FALSE
  /\ cleanupPending = FALSE
  /\ undoOpen = FALSE
  /\ undoTxDepth = 0
  /\ undoErr = FALSE
  /\ simultaneousRecPlay = FALSE
  /\ handingOn = FALSE
  /\ copyDispatching = FALSE

-----------------------------------------------------------------------------
(* Recording transitions (`commands/macros.rs`)                            *)

StartRecording ==
  /\ IF FixPhaseEnum THEN phase = "Idle" ELSE phase # "Recording"
  /\ simultaneousRecPlay' = (simultaneousRecPlay \/ (phase = "Playing"))
  /\ phase' = "Recording"
  /\ pendingInputs' = 0
  /\ steps' = 0
  /\ UNCHANGED <<playDepth, playbackActive, cleanupPending, undoOpen,
                 undoTxDepth, undoErr, handingOn, copyDispatching>>

QueueInput ==
  /\ phase = "Recording"
  /\ pendingInputs < 2
  /\ pendingInputs' = pendingInputs + 1
  /\ UNCHANGED <<phase, steps, playDepth, playbackActive, cleanupPending,
                 undoOpen, undoTxDepth, undoErr, simultaneousRecPlay,
                 handingOn, copyDispatching>>

FlushPendingInputs ==
  /\ phase = "Recording"
  /\ pendingInputs > 0
  /\ steps' = IF steps + pendingInputs > 3 THEN 3 ELSE steps + pendingInputs
  /\ pendingInputs' = 0
  /\ UNCHANGED <<phase, playDepth, playbackActive, cleanupPending, undoOpen,
                 undoTxDepth, undoErr, simultaneousRecPlay, handingOn,
                 copyDispatching>>

RecordKeystroke ==
  /\ phase = "Recording"
  /\ LET flushed == IF steps + pendingInputs > 3 THEN 3 ELSE steps + pendingInputs IN
     steps' = IF flushed + 1 > 3 THEN 3 ELSE flushed + 1
  /\ pendingInputs' = 0
  /\ UNCHANGED <<phase, playDepth, playbackActive, cleanupPending, undoOpen,
                 undoTxDepth, undoErr, simultaneousRecPlay, handingOn,
                 copyDispatching>>

StopRecording ==
  /\ phase = "Recording"
  /\ IF FixFlushOnStop THEN
       /\ steps' = IF steps + pendingInputs > 3 THEN 3 ELSE steps + pendingInputs
       /\ pendingInputs' = 0
     ELSE
       \* Mutant: transitions to Idle without flushing pending_inputs
       /\ UNCHANGED <<steps, pendingInputs>>
  /\ phase' = "Idle"
  /\ UNCHANGED <<playDepth, playbackActive, cleanupPending, undoOpen,
                 undoTxDepth, undoErr, simultaneousRecPlay, handingOn,
                 copyDispatching>>

-----------------------------------------------------------------------------
(* Playback & UndoSteps transitions (`commands/macros.rs`, `playback.rs`)  *)

StartPlayback ==
  /\ phase = "Idle"
  /\ ~playbackActive
  /\ ~cleanupPending
  /\ steps > 0
  /\ phase' = "Playing"
  /\ playDepth' = 1
  /\ playbackActive' = TRUE
  /\ UNCHANGED <<pendingInputs, steps, cleanupPending, undoOpen, undoTxDepth,
                 undoErr, simultaneousRecPlay, handingOn, copyDispatching>>

PlayEditStep ==
  /\ phase = "Playing"
  /\ playbackActive
  /\ IF ~undoOpen THEN
       /\ undoOpen' = TRUE
       /\ undoTxDepth' = undoTxDepth + 1
     ELSE
       UNCHANGED <<undoOpen, undoTxDepth>>
  /\ UNCHANGED <<phase, pendingInputs, steps, playDepth, playbackActive,
                 cleanupPending, undoErr, simultaneousRecPlay, handingOn,
                 copyDispatching>>

PlayUndoActionOk ==
  /\ phase = "Playing"
  /\ playbackActive
  /\ undoOpen
  \* suspend closes tx and reopens tx cleanly
  /\ UNCHANGED <<phase, pendingInputs, steps, playDepth, playbackActive,
                 cleanupPending, undoOpen, undoTxDepth, undoErr,
                 simultaneousRecPlay, handingOn, copyDispatching>>

PlayUndoActionPanic ==
  /\ phase = "Playing"
  /\ playbackActive
  /\ undoOpen
  /\ IF FixSuspendRemove THEN
       \* suspend() removed opener from UndoSteps.open before end(), so Drop does NOT double-end.
       /\ undoOpen' = FALSE
       /\ undoTxDepth' = 0
       /\ UNCHANGED undoErr
     ELSE
       \* Shipped bug: suspend() left opener in UndoSteps.open after end(), so Drop calls end() again!
       /\ undoOpen' = FALSE
       /\ undoTxDepth' = 0
       /\ undoErr' = TRUE
  /\ playbackActive' = FALSE
  /\ IF FixPlayGuard THEN
       /\ cleanupPending' = TRUE
       /\ UNCHANGED <<phase, playDepth>>
     ELSE
       UNCHANGED <<phase, playDepth, cleanupPending>>
  /\ UNCHANGED <<pendingInputs, steps, simultaneousRecPlay, handingOn, copyDispatching>>

PlayFinish ==
  /\ phase = "Playing"
  /\ playbackActive
  /\ undoOpen' = FALSE
  /\ undoTxDepth' = IF undoOpen /\ undoTxDepth > 0 THEN undoTxDepth - 1 ELSE 0
  /\ playbackActive' = FALSE
  /\ cleanupPending' = FALSE
  /\ phase' = "Idle"
  /\ playDepth' = 0
  /\ UNCHANGED <<pendingInputs, steps, undoErr, simultaneousRecPlay, handingOn,
                 copyDispatching>>

CancelPlayback ==
  /\ phase = "Playing"
  /\ playbackActive
  /\ undoOpen' = FALSE
  /\ undoTxDepth' = IF undoOpen /\ undoTxDepth > 0 THEN undoTxDepth - 1 ELSE 0
  /\ playbackActive' = FALSE
  /\ IF FixPlayGuard THEN
       \* `PlaybackGuard::drop` schedules async `leave_playing` while `phase` stays "Playing".
       /\ cleanupPending' = TRUE
       /\ UNCHANGED <<phase, playDepth>>
     ELSE
       \* Shipped bug: cancelling task at .await skips post-await cleanup, leaving playing = 1!
       UNCHANGED <<phase, playDepth, cleanupPending>>
  /\ UNCHANGED <<pendingInputs, steps, undoErr, simultaneousRecPlay, handingOn,
                 copyDispatching>>

FinishAsyncCleanup ==
  /\ cleanupPending
  /\ cleanupPending' = FALSE
  /\ phase' = "Idle"
  /\ playDepth' = 0
  /\ UNCHANGED <<pendingInputs, steps, playbackActive, undoOpen, undoTxDepth,
                 undoErr, simultaneousRecPlay, handingOn, copyDispatching>>

-----------------------------------------------------------------------------
(* Clipboard copy dispatch (`panels/clipboard_history.rs`)                 *)

StartCopyDispatch ==
  /\ ~copyDispatching
  /\ ~handingOn
  /\ copyDispatching' = TRUE
  /\ handingOn' = TRUE
  /\ UNCHANGED <<phase, pendingInputs, steps, playDepth, playbackActive,
                 cleanupPending, undoOpen, undoTxDepth, undoErr,
                 simultaneousRecPlay>>

FinishCopyDispatch ==
  /\ copyDispatching
  /\ copyDispatching' = FALSE
  /\ handingOn' = FALSE
  /\ UNCHANGED <<phase, pendingInputs, steps, playDepth, playbackActive,
                 cleanupPending, undoOpen, undoTxDepth, undoErr,
                 simultaneousRecPlay>>

PanicCopyDispatch ==
  /\ copyDispatching
  /\ copyDispatching' = FALSE
  /\ IF FixHandingOnGuard THEN
       handingOn' = FALSE
     ELSE
       UNCHANGED handingOn
  /\ UNCHANGED <<phase, pendingInputs, steps, playDepth, playbackActive,
                 cleanupPending, undoOpen, undoTxDepth, undoErr,
                 simultaneousRecPlay>>

Next ==
  \/ StartRecording
  \/ QueueInput
  \/ FlushPendingInputs
  \/ RecordKeystroke
  \/ StopRecording
  \/ StartPlayback
  \/ PlayEditStep
  \/ PlayUndoActionOk
  \/ PlayUndoActionPanic
  \/ PlayFinish
  \/ CancelPlayback
  \/ FinishAsyncCleanup
  \/ StartCopyDispatch
  \/ FinishCopyDispatch
  \/ PanicCopyDispatch

Spec == Init /\ [][Next]_vars

-----------------------------------------------------------------------------
(* Invariants                                                              *)

NoRecordDuringPlayback ==
  /\ ~simultaneousRecPlay
  /\ (phase = "Playing") => (pendingInputs = 0)

UndoTransactionBalanced ==
  /\ ~undoErr
  /\ (~playbackActive) => (undoTxDepth = 0 /\ ~undoOpen)

PendingInputsFlushedBeforeStop ==
  (phase = "Idle") => (pendingInputs = 0)

PlaybackGuardBalanced ==
  (phase = "Playing") <=> (playbackActive \/ cleanupPending)

HandingOnNeverStuck ==
  (~copyDispatching) => (~handingOn)

=============================================================================
