------------------------------ MODULE VaultMove ------------------------------
(***************************************************************************)
(* VaultLock / NoteMove / Exclusions protocol across `notes_core` and      *)
(* `agentnotes::ops` (`crates/notes_core/src/meta.rs`,                     *)
(* `crates/agentnotes/src/ops.rs`, `crates/run_workspace/src/snapshot.rs`).*)
(*                                                                         *)
(* Models rename, trash, and restore under `VaultLock` concurrent with     *)
(* `RunWorkspace::from_vault` snapshot creation.                           *)
(*                                                                         *)
(* Every action names the Rust function it stands for; `README.md` holds   *)
(* the exact `file:line` table.                                            *)
(***************************************************************************)
EXTENDS Naturals

CONSTANTS
  FixPreCheck,     \* move_note checks destination before NoteMove::cover (Residual 25)
  FixRollback,     \* NoteMove::abort removes newly added destination on move failure
  FixDurableCover, \* V9-1: NoteMove::cover/exclude use save_locked_durably
  AllowFsFail,     \* move_bound / restore_trashed may fail (e.g. FileChangedOnDisk)
  AllowSyncFail,   \* agent-exclude.json folder fsync may fail (V9-1)
  Mut              \* "none" | "noLock" | "noPreCover"

Places == {"A", "B", "Trash"}
NoteVals == {"none", "exclNote", "otherNote"}

VARIABLES
  vaultLock,      \* "none" | "move" | "snap"
  slots,          \* [Places -> NoteVals]
  excludeList,    \* SUBSET {"A", "B"}
  durableExcl,    \* SUBSET {"A", "B"} confirmed on disk by folder fsync
  trashWasExcl,   \* whether the note in Trash was excluded when trashed
  crashed,        \* power cut happened after an operation
  \* NoteMove state
  moveOp,         \* "idle" | "rename" | "trash" | "restore"
  movePhase,      \* "idle" | "locked" | "checked" | "covered" | "moved" | "fsFailed"
  moveExcluded,   \* NoteMove.excluded
  addedB,         \* MoveState::Covered { added }: whether this move added "B"
  \* Snapshot state
  snapPhase,      \* "idle" | "reading"
  snapExcl,       \* excludeList snapshot read under VaultLock
  \* Safety history flags
  leakedExcluded, \* an excluded note entered a snapshot
  movedWhileBusy, \* move proceeded while snapshot held VaultLock
  priorUnsyncedB  \* an earlier cover wrote "B" unsynced (so a retry sees "B" already listed)

vars == <<vaultLock, slots, excludeList, durableExcl, trashWasExcl, crashed,
          moveOp, movePhase, moveExcluded, addedB, snapPhase, snapExcl,
          leakedExcluded, movedWhileBusy, priorUnsyncedB>>

TypeOK ==
  /\ vaultLock \in {"none", "move", "snap"}
  /\ slots \in [Places -> NoteVals]
  /\ excludeList \subseteq {"A", "B"}
  /\ durableExcl \subseteq {"A", "B"}
  /\ trashWasExcl \in BOOLEAN
  /\ crashed \in BOOLEAN
  /\ moveOp \in {"idle", "rename", "trash", "restore"}
  /\ movePhase \in {"idle", "locked", "checked", "covered", "moved", "fsFailed"}
  /\ moveExcluded \in BOOLEAN
  /\ addedB \in BOOLEAN
  /\ snapPhase \in {"idle", "reading"}
  /\ snapExcl \subseteq {"A", "B"}
  /\ leakedExcluded \in BOOLEAN
  /\ movedWhileBusy \in BOOLEAN
  /\ priorUnsyncedB \in BOOLEAN

Init ==
  /\ vaultLock = "none"
  /\ slots \in {[A |-> "exclNote", B |-> "otherNote", Trash |-> "none"],
                [A |-> "exclNote", B |-> "none", Trash |-> "none"]}
  /\ excludeList = {"A"}
  /\ durableExcl = {"A"}
  /\ trashWasExcl = FALSE
  /\ crashed = FALSE
  /\ moveOp = "idle"
  /\ movePhase = "idle"
  /\ moveExcluded = FALSE
  /\ addedB = FALSE
  /\ snapPhase = "idle"
  /\ snapExcl = {}
  /\ leakedExcluded = FALSE
  /\ movedWhileBusy = FALSE
  /\ priorUnsyncedB = FALSE

-----------------------------------------------------------------------------
(* NoteMove::begin (`meta.rs:116-126`) + ops::{rename, trash, restore}     *)

MoveBeginRename ==
  /\ movePhase = "idle"
  /\ slots["A"] = "exclNote"
  /\ (Mut = "noLock" \/ vaultLock = "none")
  /\ movedWhileBusy' = (movedWhileBusy \/ vaultLock = "snap")
  /\ vaultLock' = IF Mut = "noLock" THEN vaultLock ELSE "move"
  /\ moveOp' = "rename"
  /\ movePhase' = "locked"
  /\ moveExcluded' = ("A" \in excludeList)
  /\ addedB' = FALSE
  /\ UNCHANGED <<slots, excludeList, durableExcl, trashWasExcl, crashed, snapPhase, snapExcl, leakedExcluded, priorUnsyncedB>>

MoveBeginTrash ==
  /\ movePhase = "idle"
  /\ slots["A"] = "exclNote"
  /\ (Mut = "noLock" \/ vaultLock = "none")
  /\ movedWhileBusy' = (movedWhileBusy \/ vaultLock = "snap")
  /\ vaultLock' = IF Mut = "noLock" THEN vaultLock ELSE "move"
  /\ moveOp' = "trash"
  /\ movePhase' = "locked"
  /\ moveExcluded' = ("A" \in excludeList)
  /\ addedB' = FALSE
  /\ UNCHANGED <<slots, excludeList, durableExcl, trashWasExcl, crashed, snapPhase, snapExcl, leakedExcluded, priorUnsyncedB>>

MoveBeginRestore ==
  /\ movePhase = "idle"
  /\ slots["Trash"] = "exclNote"
  /\ (Mut = "noLock" \/ vaultLock = "none")
  /\ movedWhileBusy' = (movedWhileBusy \/ vaultLock = "snap")
  /\ vaultLock' = IF Mut = "noLock" THEN vaultLock ELSE "move"
  /\ moveOp' = "restore"
  /\ movePhase' = "locked"
  /\ moveExcluded' = TRUE   \* restore always excludes destination
  /\ addedB' = FALSE
  /\ UNCHANGED <<slots, excludeList, durableExcl, trashWasExcl, crashed, snapPhase, snapExcl, leakedExcluded, priorUnsyncedB>>

(* Destination pre-check (`ops.rs:366-370` for restore, FixPreCheck for move_note) *)
MoveCheckDest ==
  /\ movePhase = "locked"
  /\ moveOp \in {"rename", "restore"}
  /\ IF (FixPreCheck \/ moveOp = "restore") /\ slots["B"] # "none" THEN
       \* Refused with NameTaken BEFORE touching excludeList; release lock.
       /\ vaultLock' = IF Mut = "noLock" THEN vaultLock ELSE "none"
       /\ moveOp' = "idle"
       /\ movePhase' = "idle"
       /\ moveExcluded' = FALSE
       /\ addedB' = FALSE
     ELSE
       /\ movePhase' = "checked"
       /\ UNCHANGED <<vaultLock, moveOp, moveExcluded, addedB>>
  /\ UNCHANGED <<slots, excludeList, durableExcl, trashWasExcl, crashed, snapPhase, snapExcl,
                 leakedExcluded, movedWhileBusy, priorUnsyncedB>>

(* NoteMove::cover / NoteMove::exclude (`meta.rs:152-206`)                *)
MoveCover ==
  /\ movePhase = "checked"
  /\ moveOp \in {"rename", "restore"}
  /\ IF Mut = "noPreCover" THEN
       \* Mut: skips pre-cover before the filesystem move
       /\ movePhase' = "covered"
       /\ UNCHANGED <<excludeList, durableExcl, addedB, vaultLock, moveOp, moveExcluded>>
     ELSE IF ~moveExcluded THEN
       /\ movePhase' = "covered"
       /\ addedB' = FALSE
       /\ UNCHANGED <<excludeList, durableExcl, vaultLock, moveOp, moveExcluded>>
     ELSE IF "B" \in excludeList THEN
       \* `meta.rs:170-177`: destination already listed -> re-sync durability without adding to `addedB`
       /\ durableExcl' = IF FixDurableCover THEN durableExcl \cup {"B"} ELSE durableExcl
       /\ addedB' = FALSE
       /\ movePhase' = "covered"
       /\ UNCHANGED <<excludeList, vaultLock, moveOp, moveExcluded>>
     ELSE
       /\ excludeList' = excludeList \cup {"B"}
       /\ durableExcl' = IF FixDurableCover THEN durableExcl \cup {"B"} ELSE durableExcl
       /\ addedB' = TRUE
       /\ movePhase' = "covered"
       /\ UNCHANGED <<vaultLock, moveOp, moveExcluded>>
  /\ UNCHANGED <<slots, trashWasExcl, crashed, snapPhase, snapExcl, leakedExcluded, movedWhileBusy, priorUnsyncedB>>

(* V9-1: folder fsync fails during cover/exclude (`MetaError::Unsynced`). *)
MoveCoverUnsynced ==
  /\ AllowSyncFail
  /\ movePhase = "checked"
  /\ moveOp \in {"rename", "restore"}
  /\ Mut # "noPreCover"
  /\ moveExcluded
  /\ IF FixDurableCover THEN
       \* save_locked_durably wrote "B" to disk (visible, undurable) and returned MetaError::Unsynced,
       \* refusing the move before MoveFsOk; a later retry hits the `"B" \in excludeList` re-sync branch.
       /\ excludeList' = excludeList \cup {"B"}
       /\ priorUnsyncedB' = TRUE
       /\ vaultLock' = IF Mut = "noLock" THEN vaultLock ELSE "none"
       /\ moveOp' = "idle"
       /\ movePhase' = "idle"
       /\ moveExcluded' = FALSE
       /\ addedB' = FALSE
       /\ UNCHANGED durableExcl
     ELSE
       \* V9-1 bug: old save_locked ignores FolderSync failure; move proceeds without durable list
       /\ excludeList' = excludeList \cup {"B"}
       /\ addedB' = ("B" \notin excludeList)
       /\ movePhase' = "covered"
       /\ UNCHANGED <<vaultLock, moveOp, moveExcluded, durableExcl, priorUnsyncedB>>
  /\ UNCHANGED <<slots, trashWasExcl, crashed, snapPhase, snapExcl, leakedExcluded, movedWhileBusy>>

MoveCoverFail ==
  /\ movePhase = "checked"
  /\ moveOp \in {"rename", "restore"}
  /\ Mut # "noPreCover"
  /\ moveExcluded /\ "B" \notin excludeList
  \* Writing `.agentnotes/agent-exclude.json` failed -> note stays put, lock released
  /\ vaultLock' = IF Mut = "noLock" THEN vaultLock ELSE "none"
  /\ moveOp' = "idle"
  /\ movePhase' = "idle"
  /\ moveExcluded' = FALSE
  /\ addedB' = FALSE
  /\ UNCHANGED <<slots, excludeList, durableExcl, trashWasExcl, crashed, snapPhase, snapExcl,
                 leakedExcluded, movedWhileBusy, priorUnsyncedB>>

(* Filesystem move (`ops.rs:222-231` move_bound, `245-259` trash)          *)
MoveFsOk ==
  /\ ( (moveOp \in {"rename", "restore"} /\ movePhase = "covered")
       \/ (moveOp = "trash" /\ movePhase = "locked") )
  /\ IF moveOp = "rename" THEN
       IF slots["B"] # "none" THEN
         /\ movePhase' = "fsFailed"
         /\ UNCHANGED <<slots, trashWasExcl>>
       ELSE
         /\ slots' = [slots EXCEPT !["A"] = "none", !["B"] = slots["A"]]
         /\ movePhase' = "moved"
         /\ UNCHANGED trashWasExcl
     ELSE IF moveOp = "restore" THEN
       IF slots["B"] # "none" THEN
         /\ movePhase' = "fsFailed"
         /\ UNCHANGED <<slots, trashWasExcl>>
       ELSE
         /\ slots' = [slots EXCEPT !["Trash"] = "none", !["B"] = slots["Trash"]]
         /\ movePhase' = "moved"
         /\ UNCHANGED trashWasExcl
     ELSE \* trash
       /\ slots' = [slots EXCEPT !["A"] = "none", !["Trash"] = slots["A"]]
       /\ trashWasExcl' = moveExcluded
       /\ movePhase' = "moved"
  /\ UNCHANGED <<vaultLock, excludeList, durableExcl, crashed, moveOp, moveExcluded, addedB,
                 snapPhase, snapExcl, leakedExcluded, movedWhileBusy, priorUnsyncedB>>

MoveFsFail ==
  /\ AllowFsFail
  /\ ( (moveOp \in {"rename", "restore"} /\ movePhase = "covered")
       \/ (moveOp = "trash" /\ movePhase = "locked") )
  /\ movePhase' = "fsFailed"
  /\ UNCHANGED <<vaultLock, slots, excludeList, durableExcl, trashWasExcl, crashed, moveOp,
                 moveExcluded, addedB, snapPhase, snapExcl, leakedExcluded,
                 movedWhileBusy, priorUnsyncedB>>

(* NoteMove::abort (`meta.rs:212-231` rollback on move failure)            *)
MoveAbort ==
  /\ movePhase = "fsFailed"
  /\ IF FixRollback /\ addedB THEN
       /\ excludeList' = excludeList \ {"B"}
       /\ durableExcl' = durableExcl \ {"B"}
     ELSE
       UNCHANGED <<excludeList, durableExcl>>
  /\ vaultLock' = IF Mut = "noLock" THEN vaultLock ELSE "none"
  /\ moveOp' = "idle"
  /\ movePhase' = "idle"
  /\ moveExcluded' = FALSE
  /\ addedB' = FALSE
  /\ UNCHANGED <<slots, trashWasExcl, crashed, snapPhase, snapExcl, leakedExcluded, movedWhileBusy, priorUnsyncedB>>

(* `meta.rs:224` calls `save_locked` (not `save_locked_durably`), so rollback can return Ok
   with `excludeList` updated while folder fsync fails and `durableExcl` still retains "B". *)
MoveAbortUnsynced ==
  /\ AllowSyncFail
  /\ movePhase = "fsFailed"
  /\ FixRollback /\ addedB
  /\ excludeList' = excludeList \ {"B"}
  /\ UNCHANGED durableExcl
  /\ vaultLock' = IF Mut = "noLock" THEN vaultLock ELSE "none"
  /\ moveOp' = "idle"
  /\ movePhase' = "idle"
  /\ moveExcluded' = FALSE
  /\ addedB' = FALSE
  /\ UNCHANGED <<slots, trashWasExcl, crashed, snapPhase, snapExcl, leakedExcluded, movedWhileBusy, priorUnsyncedB>>

(* NoteMove::finish (`meta.rs:158-168`) / NoteMove::keep (`meta.rs:176`)   *)
MoveFinish ==
  /\ movePhase = "moved"
  /\ IF moveOp = "rename" THEN
       /\ excludeList' = excludeList \ {"A"}
       /\ durableExcl' = durableExcl \ {"A"}
     ELSE
       \* trash keeps "A" in excludeList; restore had nothing in Trash in excludeList
       UNCHANGED <<excludeList, durableExcl>>
  /\ vaultLock' = IF Mut = "noLock" THEN vaultLock ELSE "none"
  /\ moveOp' = "idle"
  /\ movePhase' = "idle"
  /\ moveExcluded' = FALSE
  /\ addedB' = FALSE
  /\ UNCHANGED <<slots, trashWasExcl, crashed, snapPhase, snapExcl, leakedExcluded, movedWhileBusy, priorUnsyncedB>>

(* Power cut: durable move on disk (`slots`) survives (Residual 8), while *)
(* any unsynced write to `agent-exclude.json` reverts to `durableExcl`.   *)
PowerCut ==
  /\ AllowSyncFail
  /\ ~crashed
  /\ excludeList' = durableExcl
  /\ crashed' = TRUE
  /\ vaultLock' = "none"
  /\ moveOp' = "idle"
  /\ movePhase' = "idle"
  /\ moveExcluded' = FALSE
  /\ addedB' = FALSE
  /\ snapPhase' = "idle"
  /\ UNCHANGED <<slots, trashWasExcl, durableExcl, snapExcl, leakedExcluded, movedWhileBusy, priorUnsyncedB>>

-----------------------------------------------------------------------------
(* RunWorkspace::from_vault snapshot (`crates/run_workspace/src/snapshot.rs`) *)

SnapBegin ==
  /\ snapPhase = "idle"
  /\ (Mut = "noLock" \/ vaultLock = "none")
  /\ vaultLock' = IF Mut = "noLock" THEN vaultLock ELSE "snap"
  /\ snapPhase' = "reading"
  /\ snapExcl' = excludeList
  /\ UNCHANGED <<slots, excludeList, durableExcl, trashWasExcl, crashed, moveOp, movePhase,
                 moveExcluded, addedB, leakedExcluded, movedWhileBusy, priorUnsyncedB>>

SnapRead(p) ==
  /\ snapPhase = "reading"
  /\ p \in {"A", "B"}
  /\ IF slots[p] = "exclNote" /\ p \notin snapExcl THEN
       leakedExcluded' = TRUE
     ELSE
       UNCHANGED leakedExcluded
  /\ UNCHANGED <<vaultLock, slots, excludeList, durableExcl, trashWasExcl, crashed, moveOp,
                 movePhase, moveExcluded, addedB, snapPhase, snapExcl, movedWhileBusy, priorUnsyncedB>>

SnapEnd ==
  /\ snapPhase = "reading"
  /\ vaultLock' = IF Mut = "noLock" THEN vaultLock ELSE "none"
  /\ snapPhase' = "idle"
  /\ UNCHANGED <<slots, excludeList, durableExcl, trashWasExcl, crashed, moveOp, movePhase,
                 moveExcluded, addedB, snapExcl, leakedExcluded, movedWhileBusy, priorUnsyncedB>>

Next ==
  \/ MoveBeginRename
  \/ MoveBeginTrash
  \/ MoveBeginRestore
  \/ MoveCheckDest
  \/ MoveCover
  \/ MoveCoverUnsynced
  \/ MoveCoverFail
  \/ MoveFsOk
  \/ MoveFsFail
  \/ MoveAbort
  \/ MoveAbortUnsynced
  \/ MoveFinish
  \/ PowerCut
  \/ SnapBegin
  \/ \E p \in {"A", "B"} : SnapRead(p)
  \/ SnapEnd

Spec == Init /\ [][Next]_vars

-----------------------------------------------------------------------------
(* Invariants                                                              *)

(* No snapshot ever copies the excluded note. *)
ExcludedNeverInSnapshot == ~leakedExcluded

(* Residual 25: an unexcluded note holding "B" is never added to excludeList by a refused rename. *)
RefusedRenameNeverExcludesOther ==
  (slots["B"] = "otherNote") => ("B" \notin excludeList)

(* When a move is idle without a crash (or prior unsynced cover leaving "B" pre-listed)
   and "B" is empty, rollback removes "B" from the live exclusion list (`excludeList`);
   if a power cut follows an unsynced rollback (`crashed = TRUE`), safe over-exclusion of
   empty slot "B" may return from `durableExcl` without ever leaking `exclNote`. *)
FailedMoveLeavesListClean ==
  (~crashed /\ ~priorUnsyncedB /\ movePhase = "idle" /\ slots["B"] = "none") =>
    ("B" \notin excludeList)

(* Whenever idle, the excluded note's current vault slot is covered by excludeList. *)
ExcludedNoteStaysCovered ==
  (movePhase = "idle") =>
    (\A p \in {"A", "B"} : slots[p] = "exclNote" => p \in excludeList)

=============================================================================
