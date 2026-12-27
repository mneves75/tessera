---- MODULE AgentNotesIosLibrary ----
(***************************************************************************)
(* Explicit vault/search generation and selection-flush ordering in        *)
(* ios/AgentNotesIOS/AgentNotesIOS/Library/LibraryModel.swift.             *)
(* Proves out-of-order scans across rapid queries or vault switches never  *)
(* overwrite newer results, and mutations flush the active editor first.   *)
(***************************************************************************)
EXTENDS Naturals

CONSTANTS
  CheckScanGen,            \* TRUE: refresh() drops results when scanGeneration changed
  CheckVaultGen,           \* TRUE: refresh() drops results when vaultGeneration changed
  AwaitPendingFlushOnMut   \* TRUE: create/rename/trash/switch awaits selectionFlushTask

VARIABLES
  vaultGen,             \* 1..2
  scanGen,              \* 1..3
  query,                \* 1..2
  displayedVault,       \* 1..2
  displayedQuery,       \* 1..2
  editorDirty,          \* BOOLEAN
  inFlight,             \* set of [v : 1..2, q : 1..2, g : 1..3]
  staleScanApplied,     \* witness: superseded scan committed stale notes
  mutationWithDirty     \* witness: vault mutation ran while selection flush was still dirty

vars == <<vaultGen, scanGen, query, displayedVault, displayedQuery,
          editorDirty, inFlight, staleScanApplied, mutationWithDirty>>

Init ==
  /\ vaultGen = 1
  /\ scanGen = 1
  /\ query = 1
  /\ displayedVault = 1
  /\ displayedQuery = 1
  /\ editorDirty = FALSE
  /\ inFlight = {}
  /\ staleScanApplied = FALSE
  /\ mutationWithDirty = FALSE

EditActiveNote ==
  /\ ~editorDirty
  /\ editorDirty' = TRUE
  /\ UNCHANGED <<vaultGen, scanGen, query, displayedVault, displayedQuery,
                 inFlight, staleScanApplied, mutationWithDirty>>

SelectAnotherNote ==
  /\ editorDirty
  /\ UNCHANGED <<vaultGen, scanGen, query, displayedVault, displayedQuery,
                 editorDirty, inFlight, staleScanApplied, mutationWithDirty>>

FlushSelection ==
  /\ editorDirty
  /\ editorDirty' = FALSE
  /\ UNCHANGED <<vaultGen, scanGen, query, displayedVault, displayedQuery,
                 inFlight, staleScanApplied, mutationWithDirty>>

ChangeQuery ==
  /\ scanGen < 3
  /\ query' = IF query = 1 THEN 2 ELSE 1
  /\ scanGen' = scanGen + 1
  /\ UNCHANGED <<vaultGen, displayedVault, displayedQuery, editorDirty,
                 inFlight, staleScanApplied, mutationWithDirty>>

SwitchVault ==
  /\ vaultGen = 1
  /\ IF AwaitPendingFlushOnMut THEN ~editorDirty ELSE TRUE
  /\ mutationWithDirty' = IF editorDirty THEN TRUE ELSE mutationWithDirty
  /\ vaultGen' = 2
  /\ query' = 1
  /\ displayedVault' = 2
  /\ displayedQuery' = 1
  /\ UNCHANGED <<scanGen, editorDirty, inFlight, staleScanApplied>>

MutateNote ==
  /\ IF AwaitPendingFlushOnMut THEN ~editorDirty ELSE TRUE
  /\ mutationWithDirty' = IF editorDirty THEN TRUE ELSE mutationWithDirty
  /\ UNCHANGED <<vaultGen, scanGen, query, displayedVault, displayedQuery,
                 editorDirty, inFlight, staleScanApplied>>

StartScan ==
  /\ inFlight' = inFlight \cup {[v |-> vaultGen, q |-> query, g |-> scanGen]}
  /\ UNCHANGED <<vaultGen, scanGen, query, displayedVault, displayedQuery,
                 editorDirty, staleScanApplied, mutationWithDirty>>

FinishScan(s) ==
  /\ s \in inFlight
  /\ inFlight' = inFlight \ {s}
  /\ LET allowVault == ~CheckVaultGen \/ s.v = vaultGen
         allowScan == ~CheckScanGen \/ s.g = scanGen
     IN IF allowVault /\ allowScan
        THEN /\ displayedVault' = s.v
             /\ displayedQuery' = s.q
             /\ staleScanApplied' = IF s.v /= vaultGen \/ s.g /= scanGen
                                    THEN TRUE
                                    ELSE staleScanApplied
        ELSE UNCHANGED <<displayedVault, displayedQuery, staleScanApplied>>
  /\ UNCHANGED <<vaultGen, scanGen, query, editorDirty, mutationWithDirty>>

Next ==
  \/ EditActiveNote
  \/ SelectAnotherNote
  \/ FlushSelection
  \/ ChangeQuery
  \/ SwitchVault
  \/ MutateNote
  \/ StartScan
  \/ \E s \in inFlight : FinishScan(s)

Spec == Init /\ [][Next]_vars

TypeOK ==
  /\ vaultGen \in 1..2
  /\ scanGen \in 1..3
  /\ query \in 1..2
  /\ displayedVault \in 1..2
  /\ displayedQuery \in 1..2
  /\ editorDirty \in BOOLEAN
  /\ inFlight \subseteq [v : 1..2, q : 1..2, g : 1..3]
  /\ staleScanApplied \in BOOLEAN
  /\ mutationWithDirty \in BOOLEAN

DisplayedNotesMatchCurrentQueryAndVault == ~staleScanApplied
MutationSeesFlushedEditor == ~mutationWithDirty
====
