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
(***************************************************************************)
EXTENDS Naturals

CONSTANTS
  FixPhaseEnum,      \* RecorderPhase enum forbids Recording while Playing
  FixFlushOnStop,    \* Stop Recording flushes pending_inputs before going Idle
  FixSuspendRemove,  \* UndoSteps::suspend removes opener before end() so Drop never double-ends
  FixPlayGuard       \* PlaybackGuard::drop clears Playing even on task cancellation

VARIABLES
  phase,               \* "Idle" | "Recording" | "Playing"
  pendingInputs,       \* 0..2
  steps,               \* 0..3
  playDepth,           \* 0..1
  playbackActive,      \* BOOLEAN: whether async playback task is actually running
  undoOpen,            \* BOOLEAN: whether UndoSteps.open holds the active buffer
  undoTxDepth,         \* 0..2: actual open Zed transaction depth on buffer
  undoErr,             \* BOOLEAN: double-end / unbalanced transaction
  simultaneousRecPlay  \* BOOLEAN: recording started while playback was active

vars == <<phase, pendingInputs, steps, playDepth, playbackActive,
          undoOpen, undoTxDepth, undoErr, simultaneousRecPlay>>

TypeOK ==
  /\ phase \in {"Idle", "Recording", "Playing"}
  /\ pendingInputs \in 0..2
  /\ steps \in 0..3
  /\ playDepth \in 0..1
  /\ playbackActive \in BOOLEAN
  /\ undoOpen \in BOOLEAN
  /\ undoTxDepth \in 0..2
  /\ undoErr \in BOOLEAN
  /\ simultaneousRecPlay \in BOOLEAN

Init ==
  /\ phase = "Idle"
  /\ pendingInputs = 0
  /\ steps = 0
  /\ playDepth = 0
  /\ playbackActive = FALSE
  /\ undoOpen = FALSE
  /\ undoTxDepth = 0
  /\ undoErr = FALSE
  /\ simultaneousRecPlay = FALSE

-----------------------------------------------------------------------------
(* Recording transitions (`commands/macros.rs`)                            *)

StartRecording ==
  /\ IF FixPhaseEnum THEN phase = "Idle" ELSE phase # "Recording"
  /\ simultaneousRecPlay' = (simultaneousRecPlay \/ (phase = "Playing"))
  /\ phase' = "Recording"
  /\ pendingInputs' = 0
  /\ steps' = 0
  /\ UNCHANGED <<playDepth, playbackActive, undoOpen, undoTxDepth, undoErr>>

QueueInput ==
  /\ phase = "Recording"
  /\ pendingInputs < 2
  /\ pendingInputs' = pendingInputs + 1
  /\ UNCHANGED <<phase, steps, playDepth, playbackActive, undoOpen, undoTxDepth,
                 undoErr, simultaneousRecPlay>>

FlushPendingInputs ==
  /\ phase = "Recording"
  /\ pendingInputs > 0
  /\ steps' = IF steps + pendingInputs > 3 THEN 3 ELSE steps + pendingInputs
  /\ pendingInputs' = 0
  /\ UNCHANGED <<phase, playDepth, playbackActive, undoOpen, undoTxDepth,
                 undoErr, simultaneousRecPlay>>

RecordKeystroke ==
  /\ phase = "Recording"
  /\ LET flushed == IF steps + pendingInputs > 3 THEN 3 ELSE steps + pendingInputs IN
     steps' = IF flushed + 1 > 3 THEN 3 ELSE flushed + 1
  /\ pendingInputs' = 0
  /\ UNCHANGED <<phase, playDepth, playbackActive, undoOpen, undoTxDepth,
                 undoErr, simultaneousRecPlay>>

StopRecording ==
  /\ phase = "Recording"
  /\ IF FixFlushOnStop THEN
       /\ steps' = IF steps + pendingInputs > 3 THEN 3 ELSE steps + pendingInputs
       /\ pendingInputs' = 0
     ELSE
       \* Mutant: transitions to Idle without flushing pending_inputs
       /\ UNCHANGED <<steps, pendingInputs>>
  /\ phase' = "Idle"
  /\ UNCHANGED <<playDepth, playbackActive, undoOpen, undoTxDepth,
                 undoErr, simultaneousRecPlay>>

-----------------------------------------------------------------------------
(* Playback & UndoSteps transitions (`commands/macros.rs`, `playback.rs`)  *)

StartPlayback ==
  /\ phase = "Idle"
  /\ ~playbackActive
  /\ steps > 0
  /\ phase' = "Playing"
  /\ playDepth' = 1
  /\ playbackActive' = TRUE
  /\ UNCHANGED <<pendingInputs, steps, undoOpen, undoTxDepth,
                 undoErr, simultaneousRecPlay>>

PlayEditStep ==
  /\ phase = "Playing"
  /\ playbackActive
  /\ IF ~undoOpen THEN
       /\ undoOpen' = TRUE
       /\ undoTxDepth' = undoTxDepth + 1
     ELSE
       UNCHANGED <<undoOpen, undoTxDepth>>
  /\ UNCHANGED <<phase, pendingInputs, steps, playDepth, playbackActive,
                 undoErr, simultaneousRecPlay>>

PlayUndoActionOk ==
  /\ phase = "Playing"
  /\ playbackActive
  /\ undoOpen
  \* suspend closes tx and reopens tx cleanly
  /\ UNCHANGED <<phase, pendingInputs, steps, playDepth, playbackActive,
                 undoOpen, undoTxDepth, undoErr, simultaneousRecPlay>>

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
       /\ phase' = "Idle"
       /\ playDepth' = 0
     ELSE
       UNCHANGED <<phase, playDepth>>
  /\ UNCHANGED <<pendingInputs, steps, simultaneousRecPlay>>

PlayFinish ==
  /\ phase = "Playing"
  /\ playbackActive
  /\ undoOpen' = FALSE
  /\ undoTxDepth' = IF undoOpen /\ undoTxDepth > 0 THEN undoTxDepth - 1 ELSE 0
  /\ playbackActive' = FALSE
  /\ phase' = "Idle"
  /\ playDepth' = 0
  /\ UNCHANGED <<pendingInputs, steps, undoErr, simultaneousRecPlay>>

PlayCancelOrError ==
  /\ phase = "Playing"
  /\ playbackActive
  /\ undoOpen' = FALSE
  /\ undoTxDepth' = IF undoOpen /\ undoTxDepth > 0 THEN undoTxDepth - 1 ELSE 0
  /\ playbackActive' = FALSE
  /\ IF FixPlayGuard THEN
       /\ phase' = "Idle"
       /\ playDepth' = 0
     ELSE
       \* Shipped bug: cancelling task at .await skips post-await cleanup, leaving playing = 1!
       UNCHANGED <<phase, playDepth>>
  /\ UNCHANGED <<pendingInputs, steps, undoErr, simultaneousRecPlay>>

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
  \/ PlayCancelOrError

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
  (phase = "Playing") <=> playbackActive

=============================================================================
