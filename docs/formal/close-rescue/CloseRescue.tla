---------------------------- MODULE CloseRescue ----------------------------
(***************************************************************************)
(* Close / Quit / Discarded-Untitled Rescue protocol in Tessera            *)
(* (`crates/tessera/src/commands/close.rs` and `crates/tessera/src/rescue.rs`*)
(*                                                                         *)
(* Models:                                                                 *)
(*   - `Asking` (`PromptAll = AskEach | SaveToAll | NoSaveToAll`)          *)
(*   - Concurrent edits/saves between `ask_each` and `rescue_and_close`    *)
(*   - `stale_tabs` re-prompting and resetting `PromptAll::AskEach`        *)
(*   - `rescue::Batch` (`Prepared -> Preserved -> Committed | RolledBack`)   *)
(*   - `ClosingOnQuit` RAII `ClosingGuard` balance across panic/unwind     *)
(*                                                                         *)
(* Positive config: `CloseRescue.cfg` (exit 0)                             *)
(* Negative controls (exit 12):                                            *)
(*   - `MutLeakClosingGuard.cfg`     (`FixClosingGuard = FALSE`)           *)
(*   - `MutNoStaleCheck.cfg`         (`FixStaleCheck = FALSE`)             *)
(*   - `MutKeepNoToAllOnStale.cfg`   (`FixResetPromptOnStale = FALSE`)     *)
(*   - `MutCloseBeforeRescue.cfg`    (`FixRescueBeforeClose = FALSE`)      *)
(***************************************************************************)
EXTENDS Naturals

CONSTANTS
  FixClosingGuard,       \* RAII ClosingGuard restores ClosingOnQuit on panic/unwind
  FixStaleCheck,         \* stale_tabs catches post-prompt edits before remove()
  FixResetPromptOnStale, \* stale re-prompt resets PromptAll::AskEach
  FixRescueBeforeClose   \* rescue::Batch::preserve runs before remove()

Docs == {1, 2}           \* 1 = untitled doc, 2 = file-backed doc
MaxVer == 2

VARIABLES
  phase,          \* "idle" | "asking" | "prepared" | "preserved" | "closing" | "reAsking" | "done"
  cursor,         \* next doc in {1, 2, 3}
  promptAll,      \* "AskEach" | "SaveToAll" | "NoSaveToAll"
  dirty,          \* [Docs -> BOOLEAN]
  ver,            \* [Docs -> 0..MaxVer]
  approvals,      \* [Docs -> "none" | "clean" | "discarded"]
  approvedVer,    \* [Docs -> 0..MaxVer]
  toRescue,       \* SUBSET {1}
  rescueVer,      \* 0..MaxVer
  rescuedOnDisk,  \* SUBSET {1}
  closed,         \* SUBSET Docs
  closedDirty,    \* SUBSET Docs (docs that were dirty at the moment remove() ran)
  closingDepth,   \* ClosingOnQuit active counter (0..2)
  reAskQueue      \* SUBSET Docs

vars == <<phase, cursor, promptAll, dirty, ver, approvals, approvedVer,
          toRescue, rescueVer, rescuedOnDisk, closed, closedDirty,
          closingDepth, reAskQueue>>

TypeOK ==
  /\ phase \in {"idle", "asking", "prepared", "preserved", "closing", "reAsking", "done"}
  /\ cursor \in 1..3
  /\ promptAll \in {"AskEach", "SaveToAll", "NoSaveToAll"}
  /\ dirty \in [Docs -> BOOLEAN]
  /\ ver \in [Docs -> 0..MaxVer]
  /\ approvals \in [Docs -> {"none", "clean", "discarded"}]
  /\ approvedVer \in [Docs -> 0..MaxVer]
  /\ toRescue \subseteq {1}
  /\ rescueVer \in 0..MaxVer
  /\ rescuedOnDisk \subseteq {1}
  /\ closed \subseteq Docs
  /\ closedDirty \subseteq Docs
  /\ closingDepth \in 0..2
  /\ reAskQueue \subseteq Docs

Init ==
  /\ phase = "idle"
  /\ cursor = 1
  /\ promptAll = "AskEach"
  /\ dirty \in {[d \in Docs |-> TRUE], [d \in Docs |-> (d = 1)]}
  /\ ver = [d \in Docs |-> 0]
  /\ approvals = [d \in Docs |-> "none"]
  /\ approvedVer = [d \in Docs |-> 0]
  /\ toRescue = {}
  /\ rescueVer = 0
  /\ rescuedOnDisk = {}
  /\ closed = {}
  /\ closedDirty = {}
  /\ closingDepth = 0
  /\ reAskQueue = {}

-----------------------------------------------------------------------------
(* Concurrent user/buffer activity while prompts or rescue I/O run. *)

EditDoc(d) ==
  /\ phase \in {"asking", "prepared", "preserved", "reAsking"}
  /\ d \notin closed
  /\ ver[d] < MaxVer
  /\ dirty' = [dirty EXCEPT ![d] = TRUE]
  /\ ver' = [ver EXCEPT ![d] = @ + 1]
  /\ UNCHANGED <<phase, cursor, promptAll, approvals, approvedVer, toRescue,
                 rescueVer, rescuedOnDisk, closed, closedDirty, closingDepth, reAskQueue>>

(* User starts Close All / Quit (`close_windows_with_rescues`). *)
StartClose ==
  /\ phase = "idle"
  /\ closed = {}
  /\ phase' = "asking"
  /\ cursor' = 1
  /\ promptAll' = "AskEach"
  /\ approvals' = [d \in Docs |-> "none"]
  /\ approvedVer' = [d \in Docs |-> 0]
  /\ toRescue' = {}
  /\ rescueVer' = 0
  /\ UNCHANGED <<dirty, ver, rescuedOnDisk, closed, closedDirty, closingDepth, reAskQueue>>

(* ask_each visits clean doc. *)
AskClean ==
  /\ phase = "asking"
  /\ cursor \in Docs
  /\ ~dirty[cursor]
  /\ approvals' = [approvals EXCEPT ![cursor] = "clean"]
  /\ approvedVer' = [approvedVer EXCEPT ![cursor] = ver[cursor]]
  /\ cursor' = cursor + 1
  /\ UNCHANGED <<phase, promptAll, dirty, ver, toRescue, rescueVer,
                 rescuedOnDisk, closed, closedDirty, closingDepth, reAskQueue>>

(* ask_each: Yes or YesToAll saves the doc cleanly. *)
AskYes(all) ==
  /\ phase = "asking"
  /\ cursor \in Docs
  /\ dirty[cursor]
  /\ promptAll \in {"AskEach", "SaveToAll"}
  /\ dirty' = [dirty EXCEPT ![cursor] = FALSE]
  /\ approvals' = [approvals EXCEPT ![cursor] = "clean"]
  /\ approvedVer' = [approvedVer EXCEPT ![cursor] = ver[cursor]]
  /\ promptAll' = IF all THEN "SaveToAll" ELSE promptAll
  /\ cursor' = cursor + 1
  /\ UNCHANGED <<phase, ver, toRescue, rescueVer, rescuedOnDisk,
                 closed, closedDirty, closingDepth, reAskQueue>>

(* ask_each: No or NoToAll discards edits and marks untitled doc 1 for rescue. *)
AskNo(all) ==
  /\ phase = "asking"
  /\ cursor \in Docs
  /\ dirty[cursor]
  /\ promptAll \in {"AskEach", "NoSaveToAll"}
  /\ approvals' = [approvals EXCEPT ![cursor] = "discarded"]
  /\ approvedVer' = [approvedVer EXCEPT ![cursor] = ver[cursor]]
  /\ toRescue' = IF cursor = 1 THEN {1} ELSE toRescue
  /\ promptAll' = IF all THEN "NoSaveToAll" ELSE promptAll
  /\ cursor' = cursor + 1
  /\ UNCHANGED <<phase, dirty, ver, rescueVer, rescuedOnDisk,
                 closed, closedDirty, closingDepth, reAskQueue>>

(* Cancel or failed save aborts the close sequence cleanly. *)
AskCancel ==
  /\ phase \in {"asking", "reAsking"}
  /\ phase' = "idle"
  /\ cursor' = 1
  /\ promptAll' = "AskEach"
  /\ approvals' = [d \in Docs |-> "none"]
  /\ approvedVer' = [d \in Docs |-> 0]
  /\ toRescue' = {}
  /\ reAskQueue' = {}
  /\ UNCHANGED <<dirty, ver, rescueVer, rescuedOnDisk, closed, closedDirty, closingDepth>>

(* MutCloseBeforeRescue: closes tabs right after ask_each without preserving rescue first. *)
MutEarlyClose ==
  /\ ~FixRescueBeforeClose
  /\ phase = "asking"
  /\ cursor = 3
  /\ closed' = Docs
  /\ closedDirty' = {d \in Docs : dirty[d]}
  /\ phase' = "done"
  /\ UNCHANGED <<cursor, promptAll, dirty, ver, approvals, approvedVer,
                 toRescue, rescueVer, rescuedOnDisk, closingDepth, reAskQueue>>

(* rescue_and_close: Batch::prepare. *)
RescuePrepare ==
  /\ FixRescueBeforeClose
  /\ phase = "asking"
  /\ cursor = 3
  /\ phase' = "prepared"
  /\ rescueVer' = ver[1]
  /\ UNCHANGED <<cursor, promptAll, dirty, ver, approvals, approvedVer,
                 toRescue, rescuedOnDisk, closed, closedDirty, closingDepth, reAskQueue>>

(* Batch::preserve writes rescued untitled text to disk. *)
RescuePreserveOk ==
  /\ phase = "prepared"
  /\ rescuedOnDisk' = toRescue
  /\ phase' = "preserved"
  /\ UNCHANGED <<cursor, promptAll, dirty, ver, approvals, approvedVer,
                 toRescue, rescueVer, closed, closedDirty, closingDepth, reAskQueue>>

RescuePreserveFail ==
  /\ phase = "prepared"
  /\ phase' = "idle"
  /\ cursor' = 1
  /\ promptAll' = "AskEach"
  /\ approvals' = [d \in Docs |-> "none"]
  /\ toRescue' = {}
  /\ UNCHANGED <<dirty, ver, approvedVer, rescueVer, rescuedOnDisk,
                 closed, closedDirty, closingDepth, reAskQueue>>

(* Helper: tabs whose dirty state or version drifted since ask_each. *)
StaleDocs ==
  {d \in Docs :
    \/ (dirty[d] /\ approvals[d] = "clean")
    \/ (dirty[d] /\ approvals[d] = "discarded" /\ ver[d] # approvedVer[d])
    \/ (d \in toRescue /\ ver[d] # rescueVer)}

(* Synchronous check in rescue_and_close before remove(). *)
DetectStale ==
  /\ phase = "preserved"
  /\ FixStaleCheck
  /\ StaleDocs # {}
  \* Roll back written rescue files and re-prompt stale tabs.
  /\ rescuedOnDisk' = {}
  /\ reAskQueue' = StaleDocs
  /\ promptAll' = IF FixResetPromptOnStale THEN "AskEach" ELSE promptAll
  /\ approvals' = [d \in Docs |-> IF d \in StaleDocs THEN "none" ELSE approvals[d]]
  /\ toRescue' = toRescue \ StaleDocs
  /\ phase' = "reAsking"
  /\ UNCHANGED <<cursor, dirty, ver, approvedVer, rescueVer,
                 closed, closedDirty, closingDepth>>

(* Re-prompt one stale document (never silently auto-discarding if promptAll reset). *)
ReAskNo(d) ==
  /\ phase = "reAsking"
  /\ d \in reAskQueue
  /\ approvals' = [approvals EXCEPT ![d] = "discarded"]
  /\ approvedVer' = [approvedVer EXCEPT ![d] = ver[d]]
  /\ toRescue' = IF d = 1 /\ dirty[1] THEN {1} ELSE toRescue
  /\ reAskQueue' = reAskQueue \ {d}
  /\ UNCHANGED <<phase, cursor, promptAll, dirty, ver, rescueVer,
                 rescuedOnDisk, closed, closedDirty, closingDepth>>

ReAskYes(d) ==
  /\ phase = "reAsking"
  /\ d \in reAskQueue
  /\ dirty' = [dirty EXCEPT ![d] = FALSE]
  /\ approvals' = [approvals EXCEPT ![d] = "clean"]
  /\ approvedVer' = [approvedVer EXCEPT ![d] = ver[d]]
  /\ reAskQueue' = reAskQueue \ {d}
  /\ UNCHANGED <<phase, cursor, promptAll, ver, toRescue, rescueVer,
                 rescuedOnDisk, closed, closedDirty, closingDepth>>

ReAskDone ==
  /\ phase = "reAsking"
  /\ reAskQueue = {}
  /\ phase' = "prepared"
  /\ rescueVer' = ver[1]
  /\ UNCHANGED <<cursor, promptAll, dirty, ver, approvals, approvedVer,
                 toRescue, rescuedOnDisk, closed, closedDirty, closingDepth, reAskQueue>>

(* Enter ClosingOnQuit and remove tabs when not stale (or when FixStaleCheck=FALSE). *)
EnterCloseTabs ==
  /\ phase = "preserved"
  /\ (~FixStaleCheck \/ StaleDocs = {})
  /\ closingDepth' = closingDepth + 1
  /\ closed' = Docs
  /\ closedDirty' = {d \in Docs : dirty[d]}
  /\ phase' = "closing"
  /\ UNCHANGED <<cursor, promptAll, dirty, ver, approvals, approvedVer,
                 toRescue, rescueVer, rescuedOnDisk, reAskQueue>>

(* Normal completion: deferred leave_closing_on_quit runs and batch commits. *)
FinishClosing ==
  /\ phase = "closing"
  /\ closingDepth' = closingDepth - 1
  /\ phase' = "done"
  /\ UNCHANGED <<cursor, promptAll, dirty, ver, approvals, approvedVer,
                 toRescue, rescueVer, rescuedOnDisk, closed, closedDirty, reAskQueue>>

(* Panic/unwind inside remove() before cx.defer(leave_closing_on_quit) runs. *)
PanicInsideClose ==
  /\ phase = "closing"
  /\ closingDepth' = IF FixClosingGuard THEN closingDepth - 1 ELSE closingDepth
  /\ phase' = "idle"
  /\ cursor' = 1
  /\ promptAll' = "AskEach"
  /\ UNCHANGED <<dirty, ver, approvals, approvedVer, toRescue, rescueVer,
                 rescuedOnDisk, closed, closedDirty, reAskQueue>>

Next ==
  \/ \E d \in Docs : EditDoc(d)
  \/ StartClose
  \/ AskClean
  \/ \E all \in BOOLEAN : AskYes(all)
  \/ \E all \in BOOLEAN : AskNo(all)
  \/ AskCancel
  \/ MutEarlyClose
  \/ RescuePrepare
  \/ RescuePreserveOk
  \/ RescuePreserveFail
  \/ DetectStale
  \/ \E d \in Docs : ReAskNo(d)
  \/ \E d \in Docs : ReAskYes(d)
  \/ ReAskDone
  \/ EnterCloseTabs
  \/ FinishClosing
  \/ PanicInsideClose

Spec == Init /\ [][Next]_vars

-----------------------------------------------------------------------------
(* Invariants                                                              *)

ClosingGuardBalanced ==
  (phase \in {"idle", "done"}) => (closingDepth = 0)

NoUntitledSilentlyLost ==
  (1 \in closed /\ 1 \in closedDirty) => (1 \in rescuedOnDisk)

DirtyNeverClosedWithoutAnswer ==
  \A d \in Docs :
    (d \in closed /\ d \in closedDirty) =>
      (approvals[d] = "discarded" /\ approvedVer[d] = ver[d])

NoSilentAutoDiscardAfterStale ==
  (phase = "reAsking") => (promptAll = "AskEach")

=============================================================================
