-------------------------- MODULE SnapshotPayload --------------------------
(***************************************************************************)
(* The session snapshot's payload write / publish / retire protocol only   *)
(* (crates/tessera/src/lifecycle.rs): take_snapshot :930-1094,             *)
(* write_payload :2134-2162, write_session :2095-2129 (SES-EX-2 backup     *)
(* first), named_payloads :2064-2085, remove_payloads :882-918.            *)
(* The quit / close question flow and the async single-flight (busy,       *)
(* quitting) are tools/verify_lifecycle_model.py's; here one snapshot runs *)
(* at a time, as busy guarantees (:941-944).                               *)
(*                                                                         *)
(* Document D is the one under test; document E owns payload "e", named by *)
(* every session, to check SES-EX-1 (no other document's payload replaced).*)
(* A payload's content is its format (1 or 2); its text is abstracted to   *)
(* "holds the current text" (held).                                        *)
(***************************************************************************)
EXTENDS Naturals, FiniteSets

CONSTANTS
  EditBudget, FormatBudget, Mut
  \* Mut: "none" | "removeBeforePublish" | "removeEarlyUnchecked" | "noNameCheck"
  \*      | "primaryOnlyForReplaced"
  \*      | "inPlaceOnFormatChange" | "seedOverwrite"

Names == {"e", "n1", "n2", "n3"}
None == "none"
Entry == [ok : BOOLEAN, d : Names \cup {None}, dfmt : {0, 1, 2}]

VARIABLES
  dirty, fmt, held, edits, fmts,
  disk, owner,
  map, mapFmt,
  retired, stale,
  primary, backup,
  pc, job, changed,
  cleanRemoved, corrupted

vars == <<dirty, fmt, held, edits, fmts, disk, owner, map, mapFmt, retired, stale,
          primary, backup, pc, job, changed, cleanRemoved, corrupted>>

TypeOK ==
  /\ dirty \in BOOLEAN /\ fmt \in {1, 2} /\ held \in BOOLEAN
  /\ edits \in 0..EditBudget /\ fmts \in 0..FormatBudget
  /\ disk \in [Names -> {0, 1, 2}]            \* 0: no file
  /\ owner \in [Names -> {"D", "E", None}]
  /\ map \in Names \cup {None} /\ mapFmt \in {0, 1, 2}
  /\ retired \subseteq ((Names \ {"e"}) \X {"clean", "replaced"})
  /\ stale \in BOOLEAN
  /\ primary \in Entry /\ backup \in Entry \cup {[ok |-> FALSE, d |-> None, dfmt |-> 0]}
  /\ pc \in {"idle", "write", "bak", "pri", "remove", "crashed"}
  /\ changed \in BOOLEAN /\ corrupted \in BOOLEAN
  /\ cleanRemoved \subseteq Names

Init ==
  /\ dirty = FALSE /\ fmt = 1 /\ held = TRUE /\ edits = 0 /\ fmts = 0
  /\ disk = [n \in Names |-> IF n = "e" THEN 1 ELSE 0]
  /\ owner = [n \in Names |-> IF n = "e" THEN "E" ELSE None]
  /\ map = None /\ mapFmt = 0
  /\ retired = {} /\ stale = FALSE
  /\ primary = [ok |-> TRUE, d |-> None, dfmt |-> 0]
  /\ backup = [ok |-> FALSE, d |-> None, dfmt |-> 0]   \* no session.xml backup yet
  /\ pc = "idle" /\ job = [kind |-> None, name |-> None, fmt |-> 0, replaces |-> None, ver |-> 0]
  /\ changed = FALSE /\ cleanRemoved = {} /\ corrupted = FALSE

NoJob == [kind |-> None, name |-> None, fmt |-> 0, replaces |-> None, ver |-> 0]

\* ------------------------------------------------------------ the user --

Edit ==
  /\ pc # "crashed" /\ edits < EditBudget
  /\ edits' = edits + 1 /\ dirty' = TRUE /\ held' = FALSE
  /\ UNCHANGED <<fmt, fmts, disk, owner, map, mapFmt, retired, stale, primary, backup,
                 pc, job, changed, cleanRemoved, corrupted>>

FormatChange ==   \* Encoding / EOL menu: a new recorded format, the document dirty
  /\ pc # "crashed" /\ fmts < FormatBudget
  /\ fmts' = fmts + 1 /\ fmt' = 3 - fmt /\ dirty' = TRUE /\ held' = FALSE
  /\ UNCHANGED <<edits, disk, owner, map, mapFmt, retired, stale, primary, backup,
                 pc, job, changed, cleanRemoved, corrupted>>

Save ==           \* saved (or closed with No): no unsaved edits
  /\ pc # "crashed" /\ dirty
  /\ dirty' = FALSE
  /\ UNCHANGED <<fmt, held, edits, fmts, disk, owner, map, mapFmt, retired, stale,
                 primary, backup, pc, job, changed, cleanRemoved, corrupted>>

\* ------------------------------------------------------- take_snapshot --

(* The synchronous part, under busy (:941-1027): a clean document's payload *)
(* retires (:983-990); a dirty one not held gets a job: in place when the  *)
(* recorded format is the same (:1003-1011), else a new payload replacing  *)
(* the old one.                                                            *)
Start ==
  /\ pc = "idle"
  /\ IF ~dirty
     THEN /\ map # None
          /\ retired' = retired \cup {<<map, "clean">>}
          /\ map' = None /\ mapFmt' = 0
          /\ changed' = TRUE /\ pc' = "bak" /\ UNCHANGED job
     ELSE /\ ~held \/ stale
          /\ map' = map /\ mapFmt' = mapFmt /\ retired' = retired
          /\ changed' = stale
          /\ IF held
             THEN pc' = "bak" /\ UNCHANGED job               \* only a stale publication
             ELSE /\ pc' = "write"
                  /\ job' = IF map # None /\ (mapFmt = fmt \/ Mut = "inPlaceOnFormatChange")
                            THEN [kind |-> "inplace", name |-> map, fmt |-> fmt, replaces |-> None, ver |-> edits]
                            ELSE [kind |-> "new", name |-> None, fmt |-> fmt, replaces |-> map, ver |-> edits]
  /\ UNCHANGED <<dirty, fmt, held, edits, fmts, disk, owner, stale, primary, backup,
                 cleanRemoved, corrupted>>

(* write_payload (:2134-2162): write_private over its own payload (atomic: *)
(* staged, renamed, settings.rs:409-452) or seed_private under a name not  *)
(* taken (RENAME_EXCL, settings.rs:462-493). Applying the result: :1047-1065. *)
Write ==
  /\ pc = "write"
  /\ \/ \* failure: nothing on disk changes; failed is reported
        /\ pc' = IF changed THEN "bak" ELSE "idle"
        /\ UNCHANGED <<disk, owner, map, mapFmt, held, retired, changed>>
     \/ /\ job.kind = "inplace"
        /\ disk' = [disk EXCEPT ![job.name] = job.fmt]
        /\ map' = job.name /\ mapFmt' = job.fmt /\ held' = (fmt = job.fmt /\ edits = job.ver)
        /\ pc' = IF changed THEN "bak" ELSE "idle"
        /\ UNCHANGED <<owner, retired, changed>>
     \/ \E n \in Names :
        /\ job.kind = "new"
        /\ IF Mut = "seedOverwrite" THEN n # job.replaces ELSE disk[n] = 0
        /\ disk' = [disk EXCEPT ![n] = job.fmt] /\ owner' = [owner EXCEPT ![n] = "D"]
        /\ map' = n /\ mapFmt' = job.fmt /\ held' = (fmt = job.fmt /\ edits = job.ver)
        /\ retired' = IF job.replaces # None
                      THEN retired \cup {<<job.replaces, "replaced">>} ELSE retired
        /\ changed' = TRUE /\ pc' = "bak"
  /\ job' = NoJob
  /\ UNCHANGED <<dirty, fmt, edits, fmts, stale, primary, backup, cleanRemoved, corrupted>>

Named(s) == IF s.d = None THEN {"e"} ELSE {"e", s.d}

(* remove_payloads (:882-918): Clean ones checked against session.xml,     *)
(* Replaced ones against session.xml and its backup; a session file that  *)
(* does not parse names everything (:2071-2073); a removal may fail (kept).*)
RemoveStep(next) ==
  \E gone \in SUBSET retired :
    LET keepP == IF primary.ok THEN Named(primary) ELSE Names
        keepB == IF backup.ok THEN Named(backup)
                 ELSE IF backup.d = None THEN {} ELSE Names
        mayGo(r) == IF Mut \in {"noNameCheck", "removeEarlyUnchecked"} THEN TRUE
                    ELSE IF r[2] = "clean" \/ Mut = "primaryOnlyForReplaced"
                    THEN r[1] \notin keepP
                    ELSE r[1] \notin (keepP \cup keepB)
    IN /\ \A r \in gone : mayGo(r)
       /\ disk' = [n \in Names |-> IF \E r \in gone : r[1] = n THEN 0 ELSE disk[n]]
       /\ owner' = [n \in Names |-> IF \E r \in gone : r[1] = n THEN None ELSE owner[n]]
       /\ retired' = retired \ gone
       /\ cleanRemoved' = cleanRemoved \cup {r[1] : r \in {g \in gone : g[2] = "clean"}}
       /\ pc' = next

(* write_session step 1 (SES-EX-2, :2100-2114): back the primary up when it *)
(* parses (BackUpPrimary); a corrupt primary is left for step 2 to         *)
(* overwrite (OverwriteCorruptPrimary). Failure: session_stale (:1075-1077).*)
Bak ==
  /\ pc = "bak" /\ Mut \notin {"removeBeforePublish", "removeEarlyUnchecked"}
  /\ \/ /\ backup' = IF primary.ok THEN primary ELSE backup
        /\ pc' = "pri" /\ UNCHANGED stale
     \/ /\ stale' = TRUE /\ pc' = "idle" /\ UNCHANGED backup
  /\ UNCHANGED <<dirty, fmt, held, edits, fmts, disk, owner, map, mapFmt, retired,
                 primary, job, changed, cleanRemoved, corrupted>>

(* Negative control: remove the retired payloads before publishing.        *)
BakEarlyRemove ==
  /\ pc = "bak" /\ Mut \in {"removeBeforePublish", "removeEarlyUnchecked"}
  /\ RemoveStep("pri")
  /\ backup' = IF primary.ok THEN primary ELSE backup
  /\ UNCHANGED <<dirty, fmt, held, edits, fmts, map, mapFmt, stale, primary, job,
                 changed, corrupted>>

(* Step 2: the atomic write of session.xml naming map (:2126-2127).        *)
Pri ==
  /\ pc = "pri"
  /\ \/ /\ primary' = [ok |-> TRUE, d |-> map, dfmt |-> mapFmt]
        /\ stale' = FALSE /\ pc' = "remove"
     \/ /\ stale' = TRUE /\ pc' = "idle" /\ UNCHANGED primary
  /\ UNCHANGED <<dirty, fmt, held, edits, fmts, disk, owner, map, mapFmt, retired,
                 backup, job, changed, cleanRemoved, corrupted>>

Remove ==
  /\ pc = "remove"
  /\ RemoveStep("idle")
  /\ UNCHANGED <<dirty, fmt, held, edits, fmts, map, mapFmt, stale, primary, backup,
                 job, changed, corrupted>>

\* --------------------------------------------------------------- world --

Corrupt ==        \* session.xml damaged on disk (another program, a torn disk)
  /\ ~corrupted /\ primary.ok
  /\ corrupted' = TRUE /\ primary' = [primary EXCEPT !.ok = FALSE]
  /\ UNCHANGED <<dirty, fmt, held, edits, fmts, disk, owner, map, mapFmt, retired, stale,
                 backup, pc, job, changed, cleanRemoved>>

Crash ==
  /\ pc # "crashed" /\ pc' = "crashed"
  /\ UNCHANGED <<dirty, fmt, held, edits, fmts, disk, owner, map, mapFmt, retired, stale,
                 primary, backup, job, changed, cleanRemoved, corrupted>>

Next ==
  \/ Edit \/ FormatChange \/ Save
  \/ Start \/ Write \/ Bak \/ BakEarlyRemove \/ Pri \/ Remove
  \/ Corrupt \/ Crash

Spec == Init /\ [][Next]_vars

\* ----------------------------------------------------------- promises --

Sound(s) == s.ok /\ s.d # None => (disk[s.d] = s.dfmt /\ owner[s.d] = "D")

(* At every step and after a crash, session.xml names only payloads that  *)
(* exist and hold the format it records.                                   *)
PrimarySound == Sound(primary)

(* The backup a launch falls back to (session.rs load) names existing      *)
(* payloads in the recorded format, except a clean document's (accepted:   *)
(* lifecycle.rs:878-881; that draft was saved or discarded).               *)
BackupSound == (backup.ok /\ backup.d # None /\ backup.d \notin cleanRemoved) => Sound(backup)

(* The same without the exception: expected to fail (accepted limit).     *)
BackupSoundStrict == Sound(backup)

(* SES-EX-1: no other document's payload is ever replaced or removed.      *)
OtherUntouched == disk["e"] = 1 /\ owner["e"] = "E"
=============================================================================
