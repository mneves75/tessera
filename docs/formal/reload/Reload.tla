------------------------------ MODULE Reload ------------------------------
(***************************************************************************)
(* Reload of one path open in two twin buffers A and B (ADR 0016, ADR     *)
(* 0018 "twin tabs never cross reload authorizations").                    *)
(*                                                                         *)
(* The reload paths:                                                       *)
(*  - Zed's: file_updated emits ReloadNeeded for a clean buffer            *)
(*    (vendor/zed/language/src/buffer.rs:1829-1845), Tessera's subscriber  *)
(*    marks it watched (documents.rs:3662 -> watched() :2853-2862), and    *)
(*    project.rs:4140-4143 spawns reload_buffers (buffer_store.rs:886-895), *)
(*    which calls buffer.reload() LATER, in its own task.                  *)
(*  - Tessera's: VIEW-EXT-1's question; Yes runs arm_reload and            *)
(*    buffer.reload() in one update (external_change.rs:448-461, 569-580). *)
(* Both: reload_impl captures prev_version when reload() is called         *)
(* (buffer.rs:1705), its first update runs ReloadByteLoader ->             *)
(* claim_reload_for (fs.rs:1042-1050, documents.rs:1138-1177), the read    *)
(* goes through Documents::reload (documents.rs:1201-1385), and the text   *)
(* is adopted only if version == prev_version (buffer.rs:1763), then       *)
(* Documents::reloaded clears armed/watched/triggers (documents.rs:2248).  *)
(*                                                                         *)
(* Contents are named: "base" (opened), "ext" (another program wrote it),  *)
(* "tess" (Tessera wrote it: written.bytes matches), "typed" (unsaved).    *)
(***************************************************************************)
EXTENDS Naturals, Sequences

CONSTANTS
  FixDirtyRecheck,  \* proposed fix: Zed's spawned reload skips a buffer dirty by then
  TypeBudget,       \* keystroke batches per buffer
  AskBudget,        \* VIEW-EXT-1 questions per buffer
  Mut               \* "none" | "noVersionGuard" | "noTwinScope" | "noRefusal"

Buf == {"A", "B"}
Contents == {"base", "ext", "tess", "typed"}
Kinds == {"none", "armed", "watched"}

VARIABLES
  disk, extDone, saveDone,
  text, dirty, known, seen,
  watched, armed, approved, trig,
  sched, phase, kind, typedSince, okToLose, readB,
  types, asks,
  lost, unasked

vars == <<disk, extDone, saveDone, text, dirty, known, seen, watched, armed,
          approved, trig, sched, phase, kind, typedSince, okToLose, readB,
          types, asks, lost, unasked>>

TypeOK ==
  /\ disk \in Contents \ {"typed"} /\ extDone \in BOOLEAN /\ saveDone \in BOOLEAN
  /\ text \in [Buf -> Contents] /\ dirty \in [Buf -> BOOLEAN]
  /\ known \in [Buf -> Contents] /\ seen \in [Buf -> Contents]
  /\ watched \in [Buf -> BOOLEAN] /\ armed \in [Buf -> BOOLEAN]
  /\ approved \in [Buf -> BOOLEAN]
  /\ trig \in Seq(Buf \X {"armed", "watched"})
  /\ sched \in [Buf -> BOOLEAN]
  /\ phase \in [Buf -> {"idle", "reading", "applying"}]
  /\ kind \in [Buf -> Kinds] /\ typedSince \in [Buf -> BOOLEAN]
  /\ okToLose \in [Buf -> BOOLEAN] /\ readB \in [Buf -> Contents]
  /\ types \in [Buf -> 0..TypeBudget] /\ asks \in [Buf -> 0..AskBudget]
  /\ lost \in BOOLEAN /\ unasked \in BOOLEAN

Init ==
  /\ disk = "base" /\ extDone = FALSE /\ saveDone = FALSE
  /\ text = [b \in Buf |-> "base"] /\ dirty = [b \in Buf |-> FALSE]
  /\ known = [b \in Buf |-> "base"] /\ seen = [b \in Buf |-> "base"]
  /\ watched = [b \in Buf |-> FALSE] /\ armed = [b \in Buf |-> FALSE]
  /\ approved = [b \in Buf |-> FALSE] /\ trig = <<>>
  /\ sched = [b \in Buf |-> FALSE]
  /\ phase = [b \in Buf |-> "idle"] /\ kind = [b \in Buf |-> "none"]
  /\ typedSince = [b \in Buf |-> FALSE] /\ okToLose = [b \in Buf |-> FALSE]
  /\ readB = [b \in Buf |-> "base"]
  /\ types = [b \in Buf |-> 0] /\ asks = [b \in Buf |-> 0]
  /\ lost = FALSE /\ unasked = FALSE

RemoveAt(s, i) == SubSeq(s, 1, i - 1) \o SubSeq(s, i + 1, Len(s))
DropBuf(s, b) == SelectSeq(s, LAMBDA e : e[1] # b)
DropWatched(s, b) == SelectSeq(s, LAMBDA e : ~(e[1] = b /\ e[2] = "watched"))
HasWatched(s, b) == \E i \in 1..Len(s) : s[i] = <<b, "watched">>
FirstFor(s, b) ==   \* claim_reload_for scans for the buffer's own trigger (1147-1150)
  LET is == {i \in 1..Len(s) : Mut = "noTwinScope" \/ s[i][1] = b}
  IN IF is = {} THEN 0 ELSE CHOOSE i \in is : \A j \in is : i <= j

(* claim_reload_for(buffer, path), documents.rs:1138-1177, as a value:      *)
(* <<kind, new trig>>. Forced (encoding reload) is not modeled.            *)
Claim(b) ==
  LET i == FirstFor(trig, b) IN
  IF i # 0 THEN <<trig[i][2], RemoveAt(trig, i)>>
  ELSE IF armed[b] THEN <<"armed", trig>>
  ELSE IF watched[b] THEN <<"watched", trig>>
  ELSE <<"armed", trig>>    \* explicit reload fallback (1168-1173)

\* ------------------------------------------------------------- world --

ExtWrite ==   \* another program writes the file
  /\ ~extDone /\ extDone' = TRUE /\ disk' = "ext"
  /\ UNCHANGED <<saveDone, text, dirty, known, seen, watched, armed, approved, trig,
                 sched, phase, kind, typedSince, okToLose, readB, types, asks, lost, unasked>>

(* Save from buffer b through the bound writer (fs.rs:220-382): the file   *)
(* now holds b's text; did_save makes b clean and records what it wrote.   *)
Save(b) ==
  /\ ~saveDone /\ dirty[b] /\ phase[b] = "idle"
  /\ saveDone' = TRUE /\ disk' = "tess"
  /\ text' = [text EXCEPT ![b] = "tess"] /\ dirty' = [dirty EXCEPT ![b] = FALSE]
  /\ known' = [known EXCEPT ![b] = "tess"] /\ seen' = [seen EXCEPT ![b] = "tess"]
  /\ UNCHANGED <<extDone, watched, armed, approved, trig, sched, phase, kind,
                 typedSince, okToLose, readB, types, asks, lost, unasked>>

(* A keystroke batch. After reload() captured prev_version it makes the    *)
(* version differ (typedSince).                                            *)
Type(b) ==
  /\ types[b] < TypeBudget
  /\ types' = [types EXCEPT ![b] = @ + 1]
  /\ text' = [text EXCEPT ![b] = "typed"] /\ dirty' = [dirty EXCEPT ![b] = TRUE]
  /\ typedSince' = [typedSince EXCEPT ![b] = phase[b] # "idle" \/ @]
  /\ approved' = [approved EXCEPT ![b] = FALSE]   \* a Yes covers only the text it was asked about
  /\ UNCHANGED <<disk, extDone, saveDone, known, seen, watched, armed, trig,
                 sched, phase, kind, okToLose, readB, asks, lost, unasked>>

(* The worktree reports the new disk state: file_updated (buffer.rs:1829). *)
(* Clean: ReloadNeeded -> watched() (documents.rs:2853-2862) pushes a      *)
(* Watched trigger unless armed, and project.rs:4142 spawns the reload.    *)
FileUpdated(b) ==
  /\ seen[b] # disk
  /\ seen' = [seen EXCEPT ![b] = disk]
  /\ IF ~dirty[b]
     THEN /\ watched' = [watched EXCEPT ![b] = TRUE]
          /\ trig' = IF armed[b] THEN trig ELSE Append(trig, <<b, "watched">>)
          /\ sched' = [sched EXCEPT ![b] = TRUE]
     ELSE UNCHANGED <<watched, trig, sched>>
  /\ UNCHANGED <<disk, extDone, saveDone, text, dirty, known, armed, approved, phase,
                 kind, typedSince, okToLose, readB, types, asks, lost, unasked>>

(* reload_buffers' task runs: buffer.reload() (buffer_store.rs:895)        *)
(* captures prev_version now and claims. No question was asked.            *)
ZedReload(b) ==
  /\ sched[b]   \* replaces an in-flight reload: reload_task = Some(..) (buffer.rs:1706)
  /\ sched' = [sched EXCEPT ![b] = FALSE]
  /\ IF FixDirtyRecheck /\ dirty[b]
     THEN UNCHANGED <<trig, phase, kind, typedSince, okToLose>>   \* left to VIEW-EXT-1
     ELSE LET c == Claim(b) IN
          /\ kind' = [kind EXCEPT ![b] = c[1]] /\ trig' = c[2]
          /\ okToLose' = [okToLose EXCEPT ![b] = approved[b] /\ c[1] = "armed"]
          /\ typedSince' = [typedSince EXCEPT ![b] = FALSE]
          /\ phase' = [phase EXCEPT ![b] = "reading"]
  /\ UNCHANGED <<disk, extDone, saveDone, text, dirty, known, seen, watched, armed,
                 approved, readB, types, asks, lost, unasked>>

(* VIEW-EXT-1 (external_change.rs:371-461): the question; Yes arms and     *)
(* reloads in one update, No takes the disk state as known.                *)
(* Timing assumption (~sched[b]): a person cannot answer a modal question *)
(* before a foreground task spawned on the previous tick is polled         *)
(* (project.rs:4142 detaches it; buffer_store.rs:893-895 calls reload()   *)
(* on its first poll). Without it the stale task claims the explicit      *)
(* fallback (documents.rs:1168-1173) after the Yes; see README.           *)
AskYes(b) ==
  /\ asks[b] < AskBudget /\ phase[b] = "idle" /\ disk # known[b] /\ ~sched[b]
  /\ asks' = [asks EXCEPT ![b] = @ + 1]
  /\ LET t1 == Append(DropWatched(trig, b), <<b, "armed">>)   \* arm_reload
         a1 == [armed EXCEPT ![b] = TRUE]
         i == FirstFor(t1, b)
         k == IF i # 0 THEN t1[i][2] ELSE "armed"
     IN /\ armed' = a1 /\ approved' = [approved EXCEPT ![b] = TRUE]
        /\ watched' = [watched EXCEPT ![b] = FALSE]
        /\ trig' = IF i # 0 THEN RemoveAt(t1, i) ELSE t1
        /\ kind' = [kind EXCEPT ![b] = k]
        /\ okToLose' = [okToLose EXCEPT ![b] = k = "armed"]
  /\ typedSince' = [typedSince EXCEPT ![b] = FALSE]
  /\ phase' = [phase EXCEPT ![b] = "reading"]
  /\ UNCHANGED <<disk, extDone, saveDone, text, dirty, known, seen, sched, readB,
                 types, lost, unasked>>

AskNo(b) ==
  /\ asks[b] < AskBudget /\ phase[b] = "idle" /\ disk # known[b] /\ ~sched[b]
  /\ asks' = [asks EXCEPT ![b] = @ + 1]
  /\ known' = [known EXCEPT ![b] = disk]
  /\ UNCHANGED <<disk, extDone, saveDone, text, dirty, seen, watched, armed, approved,
                 trig, sched, phase, kind, typedSince, okToLose, readB, types, lost, unasked>>

(* The read, decided by Documents::reload (documents.rs:1245-1265, 1346-1359): *)
(* a Watched claim is refused unless armed, Tessera wrote the bytes, or the *)
(* text is unchanged; refusal is read_failed (2815-2851).                  *)
Read(b) ==
  /\ phase[b] = "reading" /\ ~sched[b]
  /\ readB' = [readB EXCEPT ![b] = disk]
  /\ LET refused == Mut # "noRefusal" /\ kind[b] = "watched" /\ ~armed[b]
                    /\ disk # "tess" /\ disk # text[b]
         more == HasWatched(trig, b)
     IN IF refused
        THEN /\ phase' = [phase EXCEPT ![b] = "idle"]
             /\ watched' = [watched EXCEPT ![b] = more]
        ELSE /\ phase' = [phase EXCEPT ![b] = "applying"]
             /\ watched' = IF kind[b] = "watched"
                           THEN [watched EXCEPT ![b] = more] ELSE watched
  /\ UNCHANGED <<disk, extDone, saveDone, text, dirty, known, seen, armed, approved,
                 trig, sched, kind, typedSince, okToLose, types, asks, lost, unasked>>

(* reload_impl's completion (buffer.rs:1760-1791) and Documents::reloaded. *)
Apply(b) ==
  /\ phase[b] = "applying" /\ ~sched[b]
  /\ phase' = [phase EXCEPT ![b] = "idle"]
  /\ armed' = [armed EXCEPT ![b] = FALSE] /\ approved' = [approved EXCEPT ![b] = FALSE]
  /\ watched' = [watched EXCEPT ![b] = FALSE] /\ trig' = DropBuf(trig, b)
  /\ IF typedSince[b] /\ Mut # "noVersionGuard"
     THEN UNCHANGED <<text, dirty, known, lost, unasked>>      \* kept, has_conflict
     ELSE /\ lost' = (lost \/ (dirty[b] /\ ~okToLose[b]))
          /\ unasked' = (unasked \/ (readB[b] = "ext" /\ text[b] # "ext" /\ ~okToLose[b]))
          /\ text' = [text EXCEPT ![b] = readB[b]]
          /\ dirty' = [dirty EXCEPT ![b] = FALSE]
          /\ known' = [known EXCEPT ![b] = readB[b]]
  /\ UNCHANGED <<disk, extDone, saveDone, seen, sched, kind, typedSince, okToLose,
                 readB, types, asks>>

Next ==
  \/ ExtWrite
  \/ \E b \in Buf : Save(b) \/ Type(b) \/ FileUpdated(b) \/ ZedReload(b)
                    \/ AskYes(b) \/ AskNo(b) \/ Read(b) \/ Apply(b)

Spec == Init /\ [][Next]_vars

TrigBound == Len(trig) <= 4

(* Unsaved text is replaced by a reload only after a Yes covering it.      *)
NoSilentLoss == ~lost
(* Another program's bytes reach a buffer only through that buffer's Yes.  *)
NoUnaskedAdopt == ~unasked
=============================================================================
