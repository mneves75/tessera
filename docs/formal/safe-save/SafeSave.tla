---------------------------- MODULE SafeSave ----------------------------
(***************************************************************************)
(* One document save through safe_save's bound writer, with the optional  *)
(* FILE-BACKUP-1 backup: write_atomically_with_backup_with                 *)
(* (crates/safe_save/src/lib.rs:1187-1255) and, without a backup,          *)
(* resolve_and_write -> write_into -> stage_and_swap (lib.rs:1333-1507).   *)
(*                                                                         *)
(* Every system-call step is an action; each may fail (errno), the process *)
(* may crash between any two steps (Crash), and another program may act    *)
(* between any two steps (RacerReplace / RacerEdit / RacerDelete).         *)
(*                                                                         *)
(* Files are named by what they are, not by inode numbers:                 *)
(*   "old"      the bound file (the inode the document last read/wrote)    *)
(*   "new"      Tessera's staged file, fsynced before it is renamed        *)
(*   "racer"    a file another program put at the name (atomic save)       *)
(*   "bakPrior" the backup that existed before this save                   *)
(*   "bakNew"   the backup this save writes (a copy of the bound file)     *)
(*   "none"     no entry                                                   *)
(***************************************************************************)
EXTENDS Naturals

CONSTANTS
  SwapSupported,          \* volume has renameatx_np RENAME_SWAP / RENAME_EXCL
  WithBackup,             \* FILE-BACKUP-1 backup requested (fs.rs:300)
  HasPriorBackup,         \* a backup file already exists at the backup name
  RevisionCheck,          \* confirmOverwriteChangedFile on: revision passed (fs.rs:296)
  RacerBudget,            \* how many actions the other program may take
  AllowPostPublishFailure,\* lib.rs:1781-1782 may fail after the rename
  ModelPower,             \* model power loss (un-fsynced directory entries revert)
  FsyncFolder,            \* hypothetical fix: fsync the folder after publication
  Mut                     \* negative controls: "none", "noSwapCheck", "noRestore"

VARIABLES
  pc,           \* the writer's step
  docName,      \* entry at the document's name
  bakName,      \* entry at the backup's name
  dStage,       \* document staging directory .tessera-<uuid>: [doc, keep]
  bStage,       \* backup staging directory: [doc, prior, keep]
  displaced,    \* what the document publication took out of the name
  oldEdited,    \* the bound file was rewritten in place (same inode, new revision)
  bakCopy,      \* bytes of "bakNew": "old" or "edited" (read from the source fd)
  bakPublished, \* the new backup is at the backup name (BackupCommit exists)
  replacedKnown,\* BackupCommit.replaced_identity is Some (lib.rs:1012, 1758)
  racerUsed, racerMade, racerDeleted,
  result,       \* "none" | "ok" | "err" | "errKept" | "errKeptBackup"
  durDoc,       \* what the document name holds on stable storage (power model)
  powerLost

vars == <<pc, docName, bakName, dStage, bStage, displaced, oldEdited, bakCopy,
          bakPublished, replacedKnown, racerUsed, racerMade, racerDeleted,
          result, durDoc, powerLost>>

Files     == {"none", "old", "new", "racer"}
BakFiles  == {"none", "bakPrior", "bakNew"}
Pcs == {"resolve", "validate", "stage", "recheck", "bakStage", "bakSwap",
        "bakExcl", "bakPark", "bakPublish", "bakPark2", "swap", "checkSwap",
        "verify", "rename", "written", "restore", "done", "crashed"}
Errs == {"err", "errKept", "errKeptBackup"}

TypeOK ==
  /\ pc \in Pcs
  /\ docName \in Files /\ durDoc \in Files /\ displaced \in Files
  /\ bakName \in BakFiles
  /\ dStage \in [doc : Files, keep : BOOLEAN]
  /\ bStage \in [doc : BakFiles, prior : BakFiles, keep : BOOLEAN]
  /\ oldEdited \in BOOLEAN /\ bakCopy \in {"none", "old", "edited"}
  /\ bakPublished \in BOOLEAN /\ replacedKnown \in BOOLEAN
  /\ racerUsed \in 0..RacerBudget /\ racerMade \in BOOLEAN /\ racerDeleted \in BOOLEAN
  /\ result \in {"none"} \cup {"ok"} \cup Errs
  /\ powerLost \in BOOLEAN

Init ==
  /\ pc = "resolve"
  /\ docName = "old" /\ durDoc = "old"
  /\ bakName = IF HasPriorBackup THEN "bakPrior" ELSE "none"
  /\ dStage = [doc |-> "none", keep |-> FALSE]
  /\ bStage = [doc |-> "none", prior |-> "none", keep |-> FALSE]
  /\ displaced = "none" /\ oldEdited = FALSE /\ bakCopy = "none"
  /\ bakPublished = FALSE /\ replacedKnown = FALSE
  /\ racerUsed = 0 /\ racerMade = FALSE /\ racerDeleted = FALSE
  /\ result = "none" /\ powerLost = FALSE

Running == pc \notin {"done", "crashed"}

(* Stage::drop (lib.rs:2467-2481): unlink stage/doc only when it is the     *)
(* entry the save expects there (removable); anything else stays.          *)
DropDocStage(removable) ==
  dStage' = IF ~dStage.keep /\ dStage.doc = removable
            THEN [dStage EXCEPT !.doc = "none"] ELSE dStage

(* A failure before any backup was published: the staged file goes, the    *)
(* backup stage (if any) is dropped with its own staged copy.              *)
EarlyErr ==
  /\ result' = "err" /\ pc' = "done"
  /\ DropDocStage("new")
  /\ bStage' = IF bStage.doc = "bakNew" THEN [bStage EXCEPT !.doc = "none"] ELSE bStage

(* A document-swap failure: lib.rs:1240-1253; restore runs if a backup was *)
(* published.                                                              *)
DocErr(r, removable) ==
  /\ result' = r
  /\ pc' = IF bakPublished THEN "restore" ELSE "done"
  /\ DropDocStage(removable)

\* ---------------------------------------------------------------- steps --

(* open_folder (lib.rs:2426-2440, called at 1199 / 1346).                  *)
Resolve ==
  /\ pc = "resolve"
  /\ \/ pc' = "validate" /\ UNCHANGED <<result>>
     \/ result' = "err" /\ pc' = "done"
  /\ UNCHANGED <<docName, bakName, dStage, bStage, displaced, oldEdited, bakCopy,
                 bakPublished, replacedKnown, racerUsed, racerMade, racerDeleted,
                 durDoc, powerLost>>

(* validate_write_target (lib.rs:1366-1457): the entry at the name, opened *)
(* O_NOFOLLOW, must be the bound file (1413-1420) and, with a revision,    *)
(* hold that revision (1421-1427); NotWritable / NotEnoughRoom refuse.     *)
Validate ==
  /\ pc = "validate"
  /\ IF docName # "old" \/ (RevisionCheck /\ oldEdited)
     THEN result' = "err" /\ pc' = "done"
     ELSE \/ pc' = "stage" /\ UNCHANGED result
          \/ result' = "err" /\ pc' = "done"
  /\ UNCHANGED <<docName, bakName, dStage, bStage, displaced, oldEdited, bakCopy,
                 bakPublished, replacedKnown, racerUsed, racerMade, racerDeleted,
                 durDoc, powerLost>>

(* stage_write (lib.rs:1510-1592): mkdirat the 0700 stage, create doc      *)
(* O_EXCL, clear ACL, copy ACL, write_all, fsync (1575), fstat, metadata.  *)
(* Any failure: Stage::drop removes the staged file (removable, 1562).     *)
(* A crash inside leaves a partial file only inside the stage.             *)
Stage ==
  /\ pc = "stage"
  /\ \/ /\ dStage' = [dStage EXCEPT !.doc = "new"] /\ pc' = "recheck"
        /\ UNCHANGED result
     \/ /\ result' = "err" /\ pc' = "done" /\ UNCHANGED dStage
  /\ UNCHANGED <<docName, bakName, bStage, displaced, oldEdited, bakCopy,
                 bakPublished, replacedKnown, racerUsed, racerMade, racerDeleted,
                 durDoc, powerLost>>

(* stage_write's in-place recheck on the original descriptor (1594-1599). *)
Recheck ==
  /\ pc = "recheck"
  /\ IF RevisionCheck /\ oldEdited
     THEN /\ result' = "err" /\ pc' = "done" /\ DropDocStage("new")
     ELSE /\ pc' = IF ~WithBackup THEN IF SwapSupported THEN "swap" ELSE "verify"
                   ELSE "bakStage"
          /\ UNCHANGED <<result, dStage>>
  /\ UNCHANGED <<docName, bakName, bStage, displaced, oldEdited, bakCopy,
                 bakPublished, replacedKnown, racerUsed, racerMade, racerDeleted,
                 durDoc, powerLost>>

(* open_backup_folder + write_backup_from_open up to its stage_write       *)
(* (lib.rs:1215-1136): check_target (claims, fs.rs:308-314), lstat the     *)
(* backup name, read the SOURCE DESCRIPTOR (1118: the bound file, whatever *)
(* is at the name now), validate and stage. Failure: Backup error.         *)
BakStage ==
  /\ pc = "bakStage"
  /\ \/ /\ bStage' = [bStage EXCEPT !.doc = "bakNew"]
        /\ bakCopy' = IF oldEdited THEN "edited" ELSE "old"
        /\ pc' = IF SwapSupported THEN "bakSwap"
                 ELSE IF HasPriorBackup THEN "bakPark" ELSE "bakExcl"
        /\ UNCHANGED <<result, dStage>>
     \/ /\ result' = "err" /\ pc' = "done" /\ DropDocStage("new")
        /\ UNCHANGED <<bStage, bakCopy>>
  /\ UNCHANGED <<docName, bakName, displaced, oldEdited, bakPublished, replacedKnown,
                 racerUsed, racerMade, racerDeleted, durDoc, powerLost>>

(* swap_staged(preserve_prior) for the backup, swap volume (1681-1709):    *)
(* RENAME_SWAP with the prior backup, or RENAME_EXCL when there is none.   *)
BakSwap ==
  /\ pc = "bakSwap"
  /\ \/ /\ bakName' = "bakNew"
        /\ bStage' = [bStage EXCEPT !.doc = bakName]
        /\ bakPublished' = TRUE /\ replacedKnown' = (bakName = "bakPrior")
        /\ pc' = "swap" /\ UNCHANGED <<result, dStage>>
     \/ /\ EarlyErr /\ UNCHANGED <<bakName, bakPublished, replacedKnown>>
  /\ UNCHANGED <<docName, displaced, oldEdited, bakCopy, racerUsed, racerMade,
                 racerDeleted, durDoc, powerLost>>

(* No prior backup on a volume without RENAME_EXCL: checked_rename         *)
(* (1774-1776, 1670-1677).                                                 *)
BakExcl ==
  /\ pc = "bakExcl"
  /\ \/ /\ bakName' = "bakNew" /\ bStage' = [bStage EXCEPT !.doc = "none"]
        /\ bakPublished' = TRUE /\ replacedKnown' = FALSE
        /\ pc' = "verify" /\ UNCHANGED <<result, dStage>>
     \/ /\ EarlyErr /\ UNCHANGED <<bakName, bakPublished, replacedKnown>>
  /\ UNCHANGED <<docName, displaced, oldEdited, bakCopy, racerUsed, racerMade,
                 racerDeleted, durDoc, powerLost>>

(* ENOTSUP with preserve_prior, step 1 (1711-1720): verify_target, then    *)
(* renameat(name -> stage/prior). Between this and BakPublish the backup   *)
(* name is empty.                                                          *)
BakPark ==
  /\ pc = "bakPark"
  /\ \/ /\ bakName' = "none" /\ bStage' = [bStage EXCEPT !.prior = bakName]
        /\ pc' = "bakPublish" /\ UNCHANGED <<result, dStage>>
     \/ /\ EarlyErr /\ UNCHANGED bakName
  /\ UNCHANGED <<docName, displaced, oldEdited, bakCopy, bakPublished, replacedKnown,
                 racerUsed, racerMade, racerDeleted, durDoc, powerLost>>

(* Step 2 (1740-1751): renameat(stage/doc -> name); on failure put the     *)
(* prior back (1744-1749), keeping the stage when that fails too.          *)
BakPublish ==
  /\ pc = "bakPublish"
  /\ \/ /\ bakName' = "bakNew" /\ bStage' = [bStage EXCEPT !.doc = "none"]
        /\ bakPublished' = TRUE /\ pc' = "bakPark2" /\ UNCHANGED <<result, dStage>>
     \/ /\ bakName' = "bakPrior" /\ bStage' = [doc |-> "none", prior |-> "none", keep |-> FALSE]
        /\ result' = "err" /\ pc' = "done" /\ DropDocStage("new")
        /\ UNCHANGED bakPublished
     \/ /\ bStage' = [bStage EXCEPT !.keep = TRUE]   \* prior kept, not reported
        /\ result' = "err" /\ pc' = "done" /\ DropDocStage("new")
        /\ UNCHANGED <<bakName, bakPublished>>
  /\ UNCHANGED <<docName, displaced, oldEdited, bakCopy, replacedKnown,
                 racerUsed, racerMade, racerDeleted, durDoc, powerLost>>

(* Step 3 (1753-1762): park stage/prior as stage/doc for BackupCommit.     *)
BakPark2 ==
  /\ pc = "bakPark2"
  /\ \/ /\ bStage' = [bStage EXCEPT !.doc = "bakPrior", !.prior = "none"]
        /\ replacedKnown' = TRUE
     \/ /\ bStage' = [bStage EXCEPT !.keep = TRUE] /\ replacedKnown' = FALSE
  /\ pc' = "verify"
  /\ UNCHANGED <<docName, bakName, dStage, displaced, oldEdited, bakCopy, bakPublished,
                 racerUsed, racerMade, racerDeleted, result, durDoc, powerLost>>

(* Document swap_staged, swap volume: RENAME_SWAP (1682). The entry at the *)
(* name, whatever it is now, goes to stage/doc.                            *)
Swap ==
  /\ pc = "swap"
  /\ IF docName = "none"
     THEN DocErr("err", "new") /\ UNCHANGED <<docName, displaced>>
     ELSE \/ /\ docName' = "new" /\ displaced' = docName
             /\ dStage' = [dStage EXCEPT !.doc = docName]
             /\ pc' = "checkSwap" /\ UNCHANGED result
          \/ DocErr("err", "new") /\ UNCHANGED <<docName, displaced>>
  /\ UNCHANGED <<bakName, bStage, oldEdited, bakCopy, bakPublished, replacedKnown,
                 racerUsed, racerMade, racerDeleted, durDoc, powerLost>>

(* The swapped-out entry must be the bound file at its revision            *)
(* (1684-1690); otherwise undo with a second RENAME_SWAP and require our   *)
(* own file back in the stage (1694-1705).                                 *)
CheckSwap ==
  /\ pc = "checkSwap"
  /\ LET ok == displaced = "old" /\ ~(RevisionCheck /\ oldEdited) IN
     IF ok \/ Mut = "noSwapCheck"
     THEN /\ pc' = "written"
          /\ UNCHANGED <<docName, dStage, result>>
     ELSE \/ /\ docName' = dStage.doc
             /\ pc' = IF bakPublished THEN "restore" ELSE "done"
             /\ IF docName = "new"
                THEN \* our own file came back: Err(problem); Stage::drop unlinks it
                     /\ result' = "err"
                     /\ dStage' = [dStage EXCEPT !.doc = "none"]
                ELSE \* something else came back: keep the stage (1701-1705)
                     /\ result' = "errKept"
                     /\ dStage' = [doc |-> docName, keep |-> TRUE]
          \/ /\ dStage' = [dStage EXCEPT !.keep = TRUE] /\ result' = "errKept"
             /\ pc' = IF bakPublished THEN "restore" ELSE "done"
             /\ UNCHANGED docName
  /\ UNCHANGED <<bakName, bStage, displaced, oldEdited, bakCopy, bakPublished,
                 replacedKnown, racerUsed, racerMade, racerDeleted, durDoc, powerLost>>

(* No RENAME_SWAP: checked_rename's verify_target (1656-1667, 1764-1766).  *)
Verify ==
  /\ pc = "verify"
  /\ IF docName = "old" /\ ~(RevisionCheck /\ oldEdited)
     THEN pc' = "rename" /\ UNCHANGED <<result, dStage>>
     ELSE DocErr("err", "new")
  /\ UNCHANGED <<docName, bakName, bStage, displaced, oldEdited, bakCopy, bakPublished,
                 replacedKnown, racerUsed, racerMade, racerDeleted, durDoc, powerLost>>

(* checked_rename's renameat (1675): replaces WHATEVER is at the name now. *)
Rename ==
  /\ pc = "rename"
  /\ \/ /\ docName' = "new" /\ displaced' = docName
        /\ dStage' = [dStage EXCEPT !.doc = "none"]
        /\ pc' = "written" /\ UNCHANGED result
     \/ DocErr("err", "new") /\ UNCHANGED <<docName, displaced>>
  /\ UNCHANGED <<bakName, bStage, oldEdited, bakCopy, bakPublished, replacedKnown,
                 racerUsed, racerMade, racerDeleted, durDoc, powerLost>>

(* After publication (1781-1790): seams.at(Written) and fstat(staged). On  *)
(* success the stage drops with removable = expected (1707): the old file *)
(* goes; the BackupCommit drops: the parked prior backup goes.             *)
Written ==
  /\ pc = "written"
  /\ \/ /\ result' = "ok" /\ pc' = "done"
        /\ DropDocStage("old")
        /\ bStage' = IF ~bStage.keep /\ bStage.doc = "bakPrior"
                     THEN [bStage EXCEPT !.doc = "none"] ELSE bStage
        /\ durDoc' = IF FsyncFolder THEN docName ELSE durDoc
     \/ /\ AllowPostPublishFailure
        /\ result' = "err" /\ pc' = IF bakPublished THEN "restore" ELSE "done"
        /\ DropDocStage("old")
        /\ UNCHANGED <<bStage, durDoc>>
  /\ UNCHANGED <<docName, bakName, displaced, oldEdited, bakCopy, bakPublished,
                 replacedKnown, racerUsed, racerMade, racerDeleted, powerLost>>

(* BackupCommit::restore (lib.rs:1019-1073), run on every document error   *)
(* once a backup was published (1242-1251).                                *)
Restore ==
  /\ pc = "restore"
  /\ IF Mut = "noRestore"
     THEN \* negative control: the commit is dropped without restore(); its
          \* Stage::drop unlinks stage/doc = the expected prior (1707, 2472).
          /\ bStage' = IF ~bStage.keep /\ bStage.doc = "bakPrior"
                       THEN [bStage EXCEPT !.doc = "none"] ELSE bStage
          /\ UNCHANGED <<bakName, result>>
     ELSE IF ~replacedKnown \/ bakName # "bakNew"
     THEN \* return None (1020-1021): nothing put back; with no prior there is
          \* nothing parked, and a failed park kept the stage (1760).
          /\ UNCHANGED <<bakName, bStage, result>>
     ELSE \/ /\ bakName' = "bakPrior" /\ bStage' = [bStage EXCEPT !.doc = "none"]
             /\ UNCHANGED result
          \/ /\ bStage' = [bStage EXCEPT !.keep = TRUE] /\ result' = "errKeptBackup"
             /\ UNCHANGED bakName
  /\ pc' = "done"
  /\ dStage' = IF ~dStage.keep /\ dStage.doc = "new" THEN [dStage EXCEPT !.doc = "none"] ELSE dStage
  /\ UNCHANGED <<docName, displaced, oldEdited, bakCopy, bakPublished, replacedKnown,
                 racerUsed, racerMade, racerDeleted, durDoc, powerLost>>

\* ------------------------------------------------------ other programs --

RacerReplace ==   \* another program's atomic save at the name
  /\ Running /\ racerUsed < RacerBudget /\ ~racerMade
  /\ docName' = "racer" /\ racerMade' = TRUE /\ racerUsed' = racerUsed + 1
  /\ UNCHANGED <<pc, bakName, dStage, bStage, displaced, oldEdited, bakCopy,
                 bakPublished, replacedKnown, racerDeleted, result, durDoc, powerLost>>

RacerEdit ==      \* another program rewrites the bound file in place
  /\ Running /\ racerUsed < RacerBudget /\ docName = "old" /\ ~oldEdited
  /\ oldEdited' = TRUE /\ racerUsed' = racerUsed + 1
  /\ UNCHANGED <<pc, docName, bakName, dStage, bStage, displaced, bakCopy,
                 bakPublished, replacedKnown, racerMade, racerDeleted, result,
                 durDoc, powerLost>>

RacerDelete ==
  /\ Running /\ racerUsed < RacerBudget /\ docName = "old"
  /\ docName' = "none" /\ racerDeleted' = TRUE /\ racerUsed' = racerUsed + 1
  /\ UNCHANGED <<pc, bakName, dStage, bStage, displaced, oldEdited, bakCopy,
                 bakPublished, replacedKnown, racerMade, result, durDoc, powerLost>>

Crash ==          \* the process dies; every completed syscall stays
  /\ Running /\ pc' = "crashed"
  /\ UNCHANGED <<docName, bakName, dStage, bStage, displaced, oldEdited, bakCopy,
                 bakPublished, replacedKnown, racerUsed, racerMade, racerDeleted,
                 result, durDoc, powerLost>>

FsFlush ==        \* the file system commits the directory on its own schedule
  /\ ModelPower /\ ~powerLost /\ durDoc # docName
  /\ durDoc' = docName
  /\ UNCHANGED <<pc, docName, bakName, dStage, bStage, displaced, oldEdited, bakCopy,
                 bakPublished, replacedKnown, racerUsed, racerMade, racerDeleted,
                 result, powerLost>>

PowerLoss ==      \* power cut after the writer returned
  /\ ModelPower /\ pc = "done" /\ ~powerLost
  /\ docName' = durDoc /\ powerLost' = TRUE
  /\ UNCHANGED <<pc, bakName, dStage, bStage, displaced, oldEdited, bakCopy,
                 bakPublished, replacedKnown, racerUsed, racerMade, racerDeleted,
                 result, durDoc>>

Next ==
  \/ Resolve \/ Validate \/ Stage \/ Recheck
  \/ BakStage \/ BakSwap \/ BakExcl \/ BakPark \/ BakPublish \/ BakPark2
  \/ Swap \/ CheckSwap \/ Verify \/ Rename \/ Written \/ Restore
  \/ RacerReplace \/ RacerEdit \/ RacerDelete \/ Crash \/ FsFlush \/ PowerLoss

Spec == Init /\ [][Next]_vars

\* ------------------------------------------------------------ promises --

(* The name never loses its entry: at every step and after any crash it    *)
(* holds the complete old file, the complete new file, or the other        *)
(* program's file ("new" is only renamed in after its fsync, Stage).       *)
DocNeverVanishes == docName = "none" => racerDeleted

(* Another program's file is never destroyed: it is at the name, or kept   *)
(* in the stage that the error names.                                      *)
(* (A power cut that reverts the other program's own unsynced save is not  *)
(* Tessera's to prevent: the promise is stated before any power loss.)     *)
NoRacerLoss == (racerMade /\ ~powerLost) => (docName = "racer" \/ dStage.doc = "racer")

(* A save reported successful took exactly the bound file out of the name. *)
OkReplacedBound == result = "ok" => displaced = "old"

(* A plain failure leaves the name as it was.                              *)
(* Stated before a power cut: an unsynced undo can revert too (F2).        *)
ErrLeavesDoc == (pc = "done" /\ result = "err" /\ ~powerLost) => docName # "new"

(* A failed save never destroys the backup that was there.                 *)
PriorBackupSafe ==
  (WithBackup /\ HasPriorBackup /\ pc = "done" /\ result \in Errs)
    => (bakName = "bakPrior" \/ "bakPrior" \in {bStage.doc, bStage.prior})

(* A crash at any point leaves the prior backup on disk somewhere.         *)
PriorSurvivesCrash ==
  (WithBackup /\ HasPriorBackup /\ pc = "crashed")
    => (bakName = "bakPrior" \/ "bakPrior" \in {bStage.doc, bStage.prior})

(* Whatever the outcome, the bytes that were at the name before the save   *)
(* are on disk: at the name or in the new backup (no other program acting).*)
OldBytesKept ==
  (WithBackup /\ pc = "done" /\ racerUsed = 0)
    => (docName = "old" \/ (bakName = "bakNew" /\ bakCopy = "old"))

(* On success the backup holds exactly what the save replaced.             *)
BackupIsWhatWasReplaced ==
  (WithBackup /\ result = "ok" /\ pc = "done")
    => (bakName = "bakNew" /\ bakCopy = IF oldEdited THEN "edited" ELSE "old")

(* A save reported successful survives a power cut.                        *)
DurableOk == (powerLost /\ result = "ok" /\ racerUsed = 0) => docName = "new"

(* The backup name is never empty while a prior backup existed (crash).   *)
BackupNameNeverEmpty ==
  (WithBackup /\ HasPriorBackup /\ pc = "crashed") => bakName # "none"
=============================================================================
