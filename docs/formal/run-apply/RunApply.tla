------------------------------ MODULE RunApply ------------------------------
(***************************************************************************)
(* Apply / Conflict / Undo / Bookkeeping protocol in `run_workspace`       *)
(* (`crates/run_workspace/src/apply.rs`, `changeset.rs`, `lib.rs`).        *)
(*                                                                         *)
(* Models one `RunWorkspace::apply` of a two-file changeset followed by    *)
(* `RunWorkspace::undo` (with retries across partial failures and races).  *)
(*                                                                         *)
(* Every action names the Rust function it stands for; `README.md` holds   *)
(* the exact `file:line` table.                                            *)
(***************************************************************************)
EXTENDS Naturals, Sequences

CONSTANTS
  AllowBookkeepingFail,      \* baseline/snapshot/manifest writes may fail
  AllowVaultRace,            \* vault changes before or during undo
  AllowAgentEdit,            \* agent edits snapshot after apply
  AllowDeletedAbsent,        \* a Deleted change whose vault file is already absent
  EmptyStepsIgnoresBaselines,\* as-shipped bug: Undo::is_empty ignored baselines
  Mut                        \* "none" | "noPreCheck" | "overwriteSnapshotOnRetry" | "dropUndoOnBookkeeping"

Files == {"f1", "f2"}
Vals == {"old", "new", "vaultEdit", "agentEdit", "absent"}

VARIABLES
  \* Vault state on disk
  vault,          \* [Files -> {"old", "new", "vaultEdit", "absent"}]
  copyWritten,    \* [Files -> BOOLEAN] whether `X (agente).md` exists in vault
  unsaved,        \* subset of Files with unsaved editor buffers
  \* RunWorkspace state
  snapshot,       \* [Files -> {"old", "new", "agentEdit", "absent"}]
  baselineDir,    \* [Files -> {"old", "new", "absent"}]  (on-disk `baseline/`)
  memBaseline,    \* [Files -> {"old", "new", "absent"}]  (`manifest.baseline`)
  diskManifest,   \* [Files -> {"old", "new", "absent"}]  (`run.json` on disk)
  \* Changeset chosen at start of apply
  chgKind,        \* [Files -> {"Modified", "Deleted"}]
  \* Apply control state
  applyIdx,       \* 1..3 (1=f1, 2=f2, 3=done loop)
  applyOutcome,   \* "idle" | "running" | "ok" | "bookkeepingErr"
  \* Undo state machine (explicit `UndoState` + `RebaselineState`)
  undoPhase,      \* "none" | "empty" | "pending" | "reverting" | "done"
  undoInCall,     \* TRUE while inside a RunWorkspace::undo call (under VaultLock)
  undoSteps,      \* sequence of [file, kind, isCopy]
  undoBaselines,  \* sequence of [file, before, after, state \in {"SnapshotPending", "SnapshotSettled"}]
  undoResult,     \* "none" | "ok" | "refused" | "err"
  \* History / safety flags
  vaultOverwrote, \* history: undo overwrote a vault file modified since apply
  lostAgentEdit,  \* history: retry of undo overwrote agentEdit made after SnapshotSettled
  droppedUndo     \* history: apply returned Bookkeeping error without Undo

vars == <<vault, copyWritten, unsaved, snapshot, baselineDir, memBaseline,
          diskManifest, chgKind, applyIdx, applyOutcome, undoPhase, undoInCall,
          undoSteps, undoBaselines, undoResult, vaultOverwrote,
          lostAgentEdit, droppedUndo>>

TypeOK ==
  /\ vault \in [Files -> {"old", "new", "vaultEdit", "absent"}]
  /\ copyWritten \in [Files -> BOOLEAN]
  /\ unsaved \subseteq Files
  /\ snapshot \in [Files -> Vals]
  /\ baselineDir \in [Files -> {"old", "new", "absent"}]
  /\ memBaseline \in [Files -> {"old", "new", "absent"}]
  /\ diskManifest \in [Files -> {"old", "new", "absent"}]
  /\ chgKind \in [Files -> {"Modified", "Deleted"}]
  /\ applyIdx \in 1..3
  /\ applyOutcome \in {"idle", "running", "ok", "bookkeepingErr"}
  /\ undoPhase \in {"none", "empty", "pending", "reverting", "done"}
  /\ undoInCall \in BOOLEAN
  /\ undoResult \in {"none", "ok", "refused", "err"}
  /\ vaultOverwrote \in BOOLEAN
  /\ lostAgentEdit \in BOOLEAN
  /\ droppedUndo \in BOOLEAN

FileAt(idx) == IF idx = 1 THEN "f1" ELSE "f2"
AfterVal(k) == IF k = "Modified" THEN "new" ELSE "absent"

UndoOffered ==
  IF EmptyStepsIgnoresBaselines
  THEN Len(undoSteps) > 0 \/ undoPhase = "reverting"
  ELSE undoPhase \in {"pending", "reverting"}

Init ==
  /\ vault \in [Files -> {"old", "vaultEdit", "absent"}]
  /\ \A f \in Files :
       /\ (vault[f] = "absent" => AllowDeletedAbsent)
  /\ copyWritten = [f \in Files |-> FALSE]
  /\ unsaved \in SUBSET Files
  /\ chgKind \in [Files -> {"Modified", "Deleted"}]
  /\ \A f \in Files :
       /\ (vault[f] = "absent" => chgKind[f] = "Deleted")
       /\ (chgKind[f] = "Modified" => vault[f] \in {"old", "vaultEdit"})
  /\ snapshot = [f \in Files |-> AfterVal(chgKind[f])]
  /\ baselineDir = [f \in Files |-> "old"]
  /\ memBaseline = [f \in Files |-> "old"]
  /\ diskManifest = [f \in Files |-> "old"]
  /\ applyIdx = 1
  /\ applyOutcome = "running"
  /\ undoPhase = "none"
  /\ undoInCall = FALSE
  /\ undoSteps = <<>>
  /\ undoBaselines = <<>>
  /\ undoResult = "none"
  /\ vaultOverwrote = FALSE
  /\ lostAgentEdit = FALSE
  /\ droppedUndo = FALSE

-----------------------------------------------------------------------------
(* RunWorkspace::apply step for `f = FileAt(applyIdx)`                     *)

ApplyStepOk ==
  /\ applyOutcome = "running" /\ applyIdx <= 2
  /\ LET f == FileAt(applyIdx)
         k == chgKind[f]
         after == AfterVal(k)
         conflict == (f \in unsaved \/ vault[f] # "old")
     IN
     /\ IF k = "Deleted" /\ vault[f] = "absent" THEN
          \* Already absent in vault: Outcome::Applied(None), still pushes Rebaseline!
          /\ UNCHANGED <<vault, copyWritten, undoSteps>>
        ELSE IF k = "Deleted" THEN
          IF conflict THEN
            /\ UNCHANGED <<vault, copyWritten, undoSteps>>
          ELSE
            /\ vault' = [vault EXCEPT ![f] = "absent"]
            /\ UNCHANGED copyWritten
            /\ undoSteps' = Append(undoSteps, [file |-> f, kind |-> "Trashed", isCopy |-> FALSE])
        ELSE \* Modified
          IF conflict THEN
            /\ UNCHANGED vault
            /\ copyWritten' = [copyWritten EXCEPT ![f] = TRUE]
            /\ undoSteps' = Append(undoSteps, [file |-> f, kind |-> "Wrote", isCopy |-> TRUE])
          ELSE
            /\ vault' = [vault EXCEPT ![f] = "new"]
            /\ UNCHANGED copyWritten
            /\ undoSteps' = Append(undoSteps, [file |-> f, kind |-> "Wrote", isCopy |-> FALSE])
     /\ undoBaselines' = Append(undoBaselines,
          [file |-> f, before |-> "old", after |-> after, state |-> "SnapshotPending"])
     /\ baselineDir' = [baselineDir EXCEPT ![f] = after]
     /\ memBaseline' = [memBaseline EXCEPT ![f] = after]
     /\ applyIdx' = applyIdx + 1
  /\ UNCHANGED <<unsaved, snapshot, diskManifest, chgKind, applyOutcome,
                 undoPhase, undoInCall, undoResult, vaultOverwrote,
                 lostAgentEdit, droppedUndo>>

ApplySetBaselineFail ==
  /\ AllowBookkeepingFail
  /\ applyOutcome = "running" /\ applyIdx <= 2
  /\ LET f == FileAt(applyIdx)
         k == chgKind[f]
         after == AfterVal(k)
         conflict == (f \in unsaved \/ vault[f] # "old")
         newSteps ==
           IF k = "Deleted" /\ vault[f] = "absent" THEN undoSteps
           ELSE IF k = "Deleted" THEN
             IF conflict THEN undoSteps
             ELSE Append(undoSteps, [file |-> f, kind |-> "Trashed", isCopy |-> FALSE])
           ELSE
             IF conflict THEN Append(undoSteps, [file |-> f, kind |-> "Wrote", isCopy |-> TRUE])
             ELSE Append(undoSteps, [file |-> f, kind |-> "Wrote", isCopy |-> FALSE])
         newBaselines == Append(undoBaselines,
           [file |-> f, before |-> "old", after |-> after, state |-> "SnapshotPending"])
     IN
     /\ IF k = "Deleted" /\ vault[f] = "absent" THEN
          /\ UNCHANGED <<vault, copyWritten>>
        ELSE IF k = "Deleted" THEN
          IF conflict THEN UNCHANGED <<vault, copyWritten>>
          ELSE /\ vault' = [vault EXCEPT ![f] = "absent"] /\ UNCHANGED copyWritten
        ELSE
          IF conflict THEN /\ UNCHANGED vault /\ copyWritten' = [copyWritten EXCEPT ![f] = TRUE]
          ELSE /\ vault' = [vault EXCEPT ![f] = "new"] /\ UNCHANGED copyWritten
     /\ IF Mut = "dropUndoOnBookkeeping" THEN
          /\ undoSteps' = <<>>
          /\ undoBaselines' = <<>>
          /\ undoPhase' = "empty"
          /\ droppedUndo' = TRUE
        ELSE
          /\ undoSteps' = newSteps
          /\ undoBaselines' = newBaselines
          /\ undoPhase' = IF Len(newSteps) > 0 \/ Len(newBaselines) > 0 THEN "pending" ELSE "empty"
          /\ UNCHANGED droppedUndo
     /\ applyOutcome' = "bookkeepingErr"
  /\ UNCHANGED <<unsaved, snapshot, baselineDir, memBaseline, diskManifest,
                 chgKind, applyIdx, undoInCall, undoResult, vaultOverwrote, lostAgentEdit>>

ApplyFinishOk ==
  /\ applyOutcome = "running" /\ applyIdx = 3
  /\ diskManifest' = memBaseline
  /\ applyOutcome' = "ok"
  /\ undoPhase' = IF Len(undoSteps) > 0 \/ Len(undoBaselines) > 0 THEN "pending" ELSE "empty"
  /\ UNCHANGED <<vault, copyWritten, unsaved, snapshot, baselineDir, memBaseline,
                 chgKind, applyIdx, undoInCall, undoSteps, undoBaselines, undoResult,
                 vaultOverwrote, lostAgentEdit, droppedUndo>>

ApplyFinishManifestFail ==
  /\ AllowBookkeepingFail
  /\ applyOutcome = "running" /\ applyIdx = 3
  /\ applyOutcome' = "bookkeepingErr"
  /\ IF Mut = "dropUndoOnBookkeeping" THEN
       /\ undoSteps' = <<>>
       /\ undoBaselines' = <<>>
       /\ undoPhase' = "empty"
       /\ droppedUndo' = TRUE
     ELSE
       /\ undoPhase' = IF Len(undoSteps) > 0 \/ Len(undoBaselines) > 0 THEN "pending" ELSE "empty"
       /\ UNCHANGED <<undoSteps, undoBaselines, droppedUndo>>
  /\ UNCHANGED <<vault, copyWritten, unsaved, snapshot, baselineDir, memBaseline,
                 diskManifest, chgKind, applyIdx, undoInCall, undoResult,
                 vaultOverwrote, lostAgentEdit>>

-----------------------------------------------------------------------------
(* External vault change and agent snapshot edit between calls             *)

VaultRaceBetweenCalls(f) ==
  /\ AllowVaultRace
  /\ applyOutcome \in {"ok", "bookkeepingErr"}
  /\ undoPhase \in {"pending", "reverting"}
  /\ ~undoInCall
  /\ \E i \in 1..Len(undoSteps) : undoSteps[i].file = f /\ ~undoSteps[i].isCopy
  /\ vault[f] # "vaultEdit"
  /\ vault' = [vault EXCEPT ![f] = "vaultEdit"]
  /\ UNCHANGED <<copyWritten, unsaved, snapshot, baselineDir, memBaseline,
                 diskManifest, chgKind, applyIdx, applyOutcome, undoPhase,
                 undoInCall, undoSteps, undoBaselines, undoResult,
                 vaultOverwrote, lostAgentEdit, droppedUndo>>

AgentEditSnapshot(f) ==
  /\ AllowAgentEdit
  /\ applyOutcome \in {"ok", "bookkeepingErr"}
  /\ undoPhase \in {"pending", "reverting"}
  /\ ~undoInCall
  /\ snapshot[f] # "agentEdit"
  /\ snapshot' = [snapshot EXCEPT ![f] = "agentEdit"]
  /\ UNCHANGED <<vault, copyWritten, unsaved, baselineDir, memBaseline,
                 diskManifest, chgKind, applyIdx, applyOutcome, undoPhase,
                 undoInCall, undoSteps, undoBaselines, undoResult,
                 vaultOverwrote, lostAgentEdit, droppedUndo>>

-----------------------------------------------------------------------------
(* RunWorkspace::undo (`apply.rs:464-556`)                                 *)

StepIntact(s) ==
  IF s.isCopy THEN copyWritten[s.file]
  ELSE IF s.kind = "Wrote" THEN vault[s.file] = "new"
  ELSE vault[s.file] = "absent"

AllStepsIntact == \A i \in 1..Len(undoSteps) : StepIntact(undoSteps[i])

UndoCallRefused ==
  /\ applyOutcome \in {"ok", "bookkeepingErr"}
  /\ undoPhase \in {"pending", "reverting"}
  /\ ~undoInCall
  /\ UndoOffered
  /\ Mut # "noPreCheck"
  /\ ~AllStepsIntact
  /\ undoResult' = "refused"
  /\ UNCHANGED <<vault, copyWritten, unsaved, snapshot, baselineDir, memBaseline,
                 diskManifest, chgKind, applyIdx, applyOutcome, undoPhase,
                 undoInCall, undoSteps, undoBaselines, vaultOverwrote,
                 lostAgentEdit, droppedUndo>>

UndoCallStart ==
  /\ applyOutcome \in {"ok", "bookkeepingErr"}
  /\ undoPhase \in {"pending", "reverting"}
  /\ ~undoInCall
  /\ UndoOffered
  /\ (Mut = "noPreCheck" \/ AllStepsIntact)
  /\ undoPhase' = "reverting"
  /\ undoInCall' = TRUE
  /\ undoResult' = "none"
  /\ UNCHANGED <<vault, copyWritten, unsaved, snapshot, baselineDir, memBaseline,
                 diskManifest, chgKind, applyIdx, applyOutcome, undoSteps,
                 undoBaselines, vaultOverwrote, lostAgentEdit, droppedUndo>>

UndoStepOk ==
  /\ undoPhase = "reverting" /\ undoInCall /\ Len(undoSteps) > 0
  /\ LET s == undoSteps[Len(undoSteps)]
         f == s.file
     IN
     \* `safe_save::write_atomically_checking_revision` checks binding+revision
     \* when Mut # "noPreCheck" (negative control disables both pre-check & bound check).
     /\ (Mut = "noPreCheck" \/ StepIntact(s))
     /\ IF s.isCopy THEN
          /\ copyWritten' = [copyWritten EXCEPT ![f] = FALSE]
          /\ UNCHANGED <<vault, vaultOverwrote>>
        ELSE
          /\ vaultOverwrote' = (vaultOverwrote \/ vault[f] = "vaultEdit")
          /\ vault' = [vault EXCEPT ![f] = "old"]
          /\ UNCHANGED copyWritten
     /\ undoSteps' = SubSeq(undoSteps, 1, Len(undoSteps) - 1)
  /\ UNCHANGED <<unsaved, snapshot, baselineDir, memBaseline, diskManifest,
                 chgKind, applyIdx, applyOutcome, undoPhase, undoInCall,
                 undoBaselines, undoResult, lostAgentEdit, droppedUndo>>

UndoStepRaceFail ==
  /\ AllowVaultRace
  /\ undoPhase = "reverting" /\ undoInCall /\ Len(undoSteps) > 0
  /\ LET s == undoSteps[Len(undoSteps)]
         f == s.file
     IN
     /\ ~s.isCopy /\ vault[f] # "vaultEdit"
     /\ vault' = [vault EXCEPT ![f] = "vaultEdit"]
     /\ undoInCall' = FALSE
     /\ undoResult' = "err"
  /\ UNCHANGED <<copyWritten, unsaved, snapshot, baselineDir, memBaseline,
                 diskManifest, chgKind, applyIdx, applyOutcome, undoPhase,
                 undoSteps, undoBaselines, vaultOverwrote, lostAgentEdit, droppedUndo>>

UndoBaselineStepOk ==
  /\ undoPhase = "reverting" /\ undoInCall /\ Len(undoSteps) = 0 /\ Len(undoBaselines) > 0
  /\ LET b == undoBaselines[Len(undoBaselines)]
         f == b.file
         snapMatch == snapshot[f] = b.after
         overwriteAgent == (b.state = "SnapshotSettled" /\ snapshot[f] = "agentEdit")
     IN
     IF memBaseline[f] = b.after THEN
       /\ IF b.state = "SnapshotPending" /\ snapMatch THEN
            /\ snapshot' = [snapshot EXCEPT ![f] = b.before]
            /\ UNCHANGED lostAgentEdit
          ELSE IF Mut = "overwriteSnapshotOnRetry" /\ b.state = "SnapshotSettled" THEN
            /\ snapshot' = [snapshot EXCEPT ![f] = b.before]
            /\ lostAgentEdit' = (lostAgentEdit \/ overwriteAgent)
          ELSE
            /\ UNCHANGED <<snapshot, lostAgentEdit>>
       /\ baselineDir' = [baselineDir EXCEPT ![f] = b.before]
       /\ memBaseline' = [memBaseline EXCEPT ![f] = b.before]
       /\ undoBaselines' = SubSeq(undoBaselines, 1, Len(undoBaselines) - 1)
     ELSE
       /\ undoBaselines' = SubSeq(undoBaselines, 1, Len(undoBaselines) - 1)
       /\ UNCHANGED <<snapshot, baselineDir, memBaseline, lostAgentEdit>>
  /\ UNCHANGED <<vault, copyWritten, unsaved, diskManifest, chgKind, applyIdx,
                 applyOutcome, undoPhase, undoInCall, undoSteps, undoResult,
                 vaultOverwrote, droppedUndo>>

UndoSnapshotSettledBaselineFail ==
  /\ AllowBookkeepingFail
  /\ undoPhase = "reverting" /\ undoInCall /\ Len(undoSteps) = 0 /\ Len(undoBaselines) > 0
  /\ LET idx == Len(undoBaselines)
         b == undoBaselines[idx]
         f == b.file
     IN
     /\ memBaseline[f] = b.after
     /\ IF b.state = "SnapshotPending" /\ snapshot[f] = b.after THEN
          snapshot' = [snapshot EXCEPT ![f] = b.before]
        ELSE
          UNCHANGED snapshot
     /\ undoBaselines' = [undoBaselines EXCEPT ![idx] =
          [file |-> f, before |-> b.before, after |-> b.after, state |-> "SnapshotSettled"]]
     /\ undoInCall' = FALSE
     /\ undoResult' = "err"
  /\ UNCHANGED <<vault, copyWritten, unsaved, baselineDir, memBaseline,
                 diskManifest, chgKind, applyIdx, applyOutcome, undoPhase,
                 undoSteps, vaultOverwrote, lostAgentEdit, droppedUndo>>

UndoSaveManifestOk ==
  /\ undoPhase = "reverting" /\ undoInCall /\ Len(undoSteps) = 0 /\ Len(undoBaselines) = 0
  /\ diskManifest' = memBaseline
  /\ undoPhase' = "done"
  /\ undoInCall' = FALSE
  /\ undoResult' = "ok"
  /\ UNCHANGED <<vault, copyWritten, unsaved, snapshot, baselineDir, memBaseline,
                 chgKind, applyIdx, applyOutcome, undoSteps, undoBaselines,
                 vaultOverwrote, lostAgentEdit, droppedUndo>>

UndoSaveManifestFail ==
  /\ AllowBookkeepingFail
  /\ undoPhase = "reverting" /\ undoInCall /\ Len(undoSteps) = 0 /\ Len(undoBaselines) = 0
  /\ undoInCall' = FALSE
  /\ undoResult' = "err"
  /\ UNCHANGED <<vault, copyWritten, unsaved, snapshot, baselineDir, memBaseline,
                 diskManifest, chgKind, applyIdx, applyOutcome, undoPhase,
                 undoSteps, undoBaselines, vaultOverwrote, lostAgentEdit, droppedUndo>>

DoneStutter ==
  /\ undoPhase \in {"empty", "done"}
  /\ UNCHANGED vars

Next ==
  \/ ApplyStepOk
  \/ ApplySetBaselineFail
  \/ ApplyFinishOk
  \/ ApplyFinishManifestFail
  \/ \E f \in Files : VaultRaceBetweenCalls(f) \/ AgentEditSnapshot(f)
  \/ UndoCallRefused
  \/ UndoCallStart
  \/ UndoStepOk
  \/ UndoStepRaceFail
  \/ UndoBaselineStepOk
  \/ UndoSnapshotSettledBaselineFail
  \/ UndoSaveManifestOk
  \/ UndoSaveManifestFail
  \/ DoneStutter

Spec == Init /\ [][Next]_vars

-----------------------------------------------------------------------------
(* Invariants                                                              *)

(* `baseline/` folder and `manifest.baseline` hashes always match. *)
BaselineMatchesHash ==
  baselineDir = memBaseline

(* When apply succeeded cleanly or undo finished, `run.json` matches memory. *)
ManifestConsistentWhenClean ==
  (applyOutcome = "ok" /\ undoPhase = "pending") \/ (undoPhase = "done")
    => diskManifest = memBaseline

(* Residual 10: whenever `run.json` or bookkeeping is behind memory, Desfazer is offered. *)
BookkeepingPendingImpliesUndoOffered ==
  (applyOutcome \in {"ok", "bookkeepingErr"} /\ diskManifest # memBaseline /\ undoPhase # "done")
    => UndoOffered

(* Undo never overwrites a vault file changed since apply. *)
NoVaultOverwriteOnRacer == ~vaultOverwrote

(* Retrying undo after SnapshotSettled never overwrites a later agent edit. *)
LaterAgentEditSurvivesRetry == ~lostAgentEdit

(* Bookkeeping failure during apply never drops undo. *)
NoLostUndoOnBookkeeping == ~droppedUndo

=============================================================================
