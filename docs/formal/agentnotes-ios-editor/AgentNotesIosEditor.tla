---- MODULE AgentNotesIosEditor ----
(***************************************************************************)
(* Explicit editor save, flush, reload, and inspection state machine in    *)
(* ios/AgentNotesIOS/AgentNotesIOS/Note/NoteEditorModel.swift.             *)
(* Proves flush() never returns while dirty edits remain unpersisted, and  *)
(* stale saves or inspections after edits/reloads never clobber state.     *)
(***************************************************************************)
EXTENDS Naturals

CONSTANTS
  FlushAwaitsActiveSave,     \* TRUE: saveIfNeeded awaits activeSaveTask and loops while dirty
  CheckLoadGenOnSave,        \* TRUE: performSave drops result if loadGeneration changed
  CheckInspectRevAndGen      \* TRUE: inspect/save drops metadata if editRev or loadGen changed

NoTask == [active |-> FALSE, gen |-> 0, rev |-> 0, val |-> 0]

VARIABLES
  loadGen,            \* 1..2 (incremented on reload)
  editRev,            \* 0..4 (incremented on each edit or reload)
  editorVal,          \* 0..4
  persistedVal,       \* 0..4
  diskVal,            \* 0..4
  inspectVal,         \* 0..4 (metadata matches this text version)
  activeSave,         \* NoTask or active [active |-> TRUE, gen, rev, val]
  pendingSave,        \* BOOLEAN
  flushState,         \* "idle" | "waiting" | "done"
  flushTargetVal,     \* 0..4
  activeInspect,      \* NoTask or active [active |-> TRUE, gen, rev, val]
  flushDroppedEdit,   \* witness: flush completed with persistedVal /= flushTargetVal
  staleSaveCommit,    \* witness: pre-reload save overwrote persistedVal after reload
  staleInspectCommit  \* witness: stale inspect/save overwrote metadata for newer edit

vars == <<loadGen, editRev, editorVal, persistedVal, diskVal, inspectVal,
          activeSave, pendingSave, flushState, flushTargetVal, activeInspect,
          flushDroppedEdit, staleSaveCommit, staleInspectCommit>>

Init ==
  /\ loadGen = 1
  /\ editRev = 0
  /\ editorVal = 0
  /\ persistedVal = 0
  /\ diskVal = 0
  /\ inspectVal = 0
  /\ activeSave = NoTask
  /\ pendingSave = FALSE
  /\ flushState = "idle"
  /\ flushTargetVal = 0
  /\ activeInspect = NoTask
  /\ flushDroppedEdit = FALSE
  /\ staleSaveCommit = FALSE
  /\ staleInspectCommit = FALSE

TypeEdit ==
  /\ editRev < 3
  /\ editRev' = editRev + 1
  /\ editorVal' = editRev + 1
  /\ UNCHANGED <<loadGen, persistedVal, diskVal, inspectVal, activeSave, pendingSave,
                 flushState, flushTargetVal, activeInspect, flushDroppedEdit,
                 staleSaveCommit, staleInspectCommit>>

StartSave ==
  /\ ~activeSave.active
  /\ editorVal /= persistedVal
  /\ activeSave' = [active |-> TRUE, gen |-> loadGen, rev |-> editRev, val |-> editorVal]
  /\ pendingSave' = FALSE
  /\ UNCHANGED <<loadGen, editRev, editorVal, persistedVal, diskVal, inspectVal,
                 flushState, flushTargetVal, activeInspect, flushDroppedEdit,
                 staleSaveCommit, staleInspectCommit>>

FinishSave ==
  /\ activeSave.active
  /\ LET s == activeSave
         sameGen == s.gen = loadGen
         sameRev == sameGen /\ s.rev = editRev
     IN /\ activeSave' = NoTask
        /\ IF sameGen
           THEN /\ diskVal' = s.val
                /\ persistedVal' = s.val
                /\ inspectVal' = IF CheckInspectRevAndGen
                                 THEN (IF sameRev THEN s.val ELSE inspectVal)
                                 ELSE s.val
                /\ staleInspectCommit' = IF ~CheckInspectRevAndGen /\ ~sameRev
                                         THEN TRUE
                                         ELSE staleInspectCommit
                /\ UNCHANGED staleSaveCommit
           ELSE IF CheckLoadGenOnSave
                THEN UNCHANGED <<diskVal, persistedVal, inspectVal, staleInspectCommit, staleSaveCommit>>
                ELSE /\ persistedVal' = s.val
                     /\ staleSaveCommit' = TRUE
                     /\ UNCHANGED <<diskVal, inspectVal, staleInspectCommit>>
  /\ UNCHANGED <<loadGen, editRev, editorVal, pendingSave, flushState, flushTargetVal,
                 activeInspect, flushDroppedEdit>>

StartFlush ==
  /\ flushState = "idle"
  /\ flushTargetVal' = editorVal
  /\ IF activeSave.active
     THEN IF FlushAwaitsActiveSave
          THEN /\ pendingSave' = TRUE
               /\ flushState' = "waiting"
               /\ UNCHANGED <<flushDroppedEdit>>
          ELSE /\ flushState' = "done"
               /\ flushDroppedEdit' = IF persistedVal < editorVal THEN TRUE ELSE flushDroppedEdit
               /\ UNCHANGED pendingSave
     ELSE IF editorVal = persistedVal
          THEN /\ flushState' = "done"
               /\ UNCHANGED <<pendingSave, flushDroppedEdit>>
          ELSE /\ pendingSave' = TRUE
               /\ flushState' = "waiting"
               /\ UNCHANGED flushDroppedEdit
  /\ UNCHANGED <<loadGen, editRev, editorVal, persistedVal, diskVal, inspectVal,
                 activeSave, activeInspect, staleSaveCommit, staleInspectCommit>>

FinishFlush ==
  /\ flushState = "waiting"
  /\ ~activeSave.active
  /\ ~pendingSave
  /\ editorVal = persistedVal
  /\ flushState' = "done"
  /\ flushDroppedEdit' = IF persistedVal < flushTargetVal THEN TRUE ELSE flushDroppedEdit
  /\ UNCHANGED <<loadGen, editRev, editorVal, persistedVal, diskVal, inspectVal,
                 activeSave, pendingSave, flushTargetVal, activeInspect,
                 staleSaveCommit, staleInspectCommit>>

Reload ==
  /\ loadGen = 1
  /\ editRev < 4
  /\ loadGen' = 2
  /\ editRev' = editRev + 1
  /\ editorVal' = diskVal
  /\ persistedVal' = diskVal
  /\ inspectVal' = diskVal
  /\ pendingSave' = FALSE
  /\ flushState' = "idle"
  /\ flushTargetVal' = diskVal
  /\ UNCHANGED <<diskVal, activeSave, activeInspect, flushDroppedEdit,
                 staleSaveCommit, staleInspectCommit>>

StartInspect ==
  /\ ~activeInspect.active
  /\ activeInspect' = [active |-> TRUE, gen |-> loadGen, rev |-> editRev, val |-> editorVal]
  /\ UNCHANGED <<loadGen, editRev, editorVal, persistedVal, diskVal, inspectVal,
                 activeSave, pendingSave, flushState, flushTargetVal,
                 flushDroppedEdit, staleSaveCommit, staleInspectCommit>>

FinishInspect ==
  /\ activeInspect.active
  /\ LET i == activeInspect
         fresh == i.gen = loadGen /\ i.rev = editRev
     IN /\ activeInspect' = NoTask
        /\ IF CheckInspectRevAndGen
           THEN /\ inspectVal' = IF fresh THEN i.val ELSE inspectVal
                /\ UNCHANGED staleInspectCommit
           ELSE /\ inspectVal' = i.val
                /\ staleInspectCommit' = IF ~fresh THEN TRUE ELSE staleInspectCommit
  /\ UNCHANGED <<loadGen, editRev, editorVal, persistedVal, diskVal,
                 activeSave, pendingSave, flushState, flushTargetVal,
                 flushDroppedEdit, staleSaveCommit>>

Next ==
  \/ TypeEdit
  \/ StartSave
  \/ FinishSave
  \/ StartFlush
  \/ FinishFlush
  \/ Reload
  \/ StartInspect
  \/ FinishInspect

Spec == Init /\ [][Next]_vars

TypeOK ==
  /\ loadGen \in 1..2
  /\ editRev \in 0..4
  /\ editorVal \in 0..4
  /\ persistedVal \in 0..4
  /\ diskVal \in 0..4
  /\ inspectVal \in 0..4
  /\ activeSave.active \in BOOLEAN
  /\ activeInspect.active \in BOOLEAN
  /\ pendingSave \in BOOLEAN
  /\ flushState \in {"idle", "waiting", "done"}
  /\ flushTargetVal \in 0..4
  /\ flushDroppedEdit \in BOOLEAN
  /\ staleSaveCommit \in BOOLEAN
  /\ staleInspectCommit \in BOOLEAN

FlushCompletesLatestEdit == ~flushDroppedEdit
ReloadNeverClobberedByStaleSave == ~staleSaveCommit
InspectNeverStale == ~staleInspectCommit
====
