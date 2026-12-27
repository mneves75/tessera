---- MODULE FindSession ----
(***************************************************************************)
(* Find in Files / Replace in Files session lifecycle                      *)
(* (crates/tessera/src/find_window.rs): generation-stamped FilesSession     *)
(* and RAII ReplaceSessionGuard.                                           *)
(***************************************************************************)
EXTENDS Naturals

CONSTANTS
  CheckGen,     \* TRUE: FindInFiles checks FilesSession::Searching { generation }
  GuardReplace  \* TRUE: ReplaceInFiles refuses overlap while ReplacingInFiles

VARIABLES
  session,        \* "idle" | "searching" | "replacing"
  activeGen,      \* current Searching generation (0 if not searching)
  nextGen,        \* monotonic search generation (bounded 0..2)
  inFlight,       \* subset of {1, 2} representing active background search tasks
  replaceCount,   \* active overlapping replace operations (must stay <= 1)
  staleApplied    \* safety witness: superseded search clobbered session or dialog

vars == <<session, activeGen, nextGen, inFlight, replaceCount, staleApplied>>

Init ==
  /\ session = "idle"
  /\ activeGen = 0
  /\ nextGen = 0
  /\ inFlight = {}
  /\ replaceCount = 0
  /\ staleApplied = FALSE

StartSearch ==
  /\ session /= "replacing"
  /\ nextGen < 2
  /\ LET g == nextGen + 1 IN
     /\ nextGen' = g
     /\ activeGen' = g
     /\ session' = "searching"
     /\ inFlight' = inFlight \cup {g}
  /\ UNCHANGED <<replaceCount, staleApplied>>

FinishSearch(g) ==
  /\ g \in inFlight
  /\ inFlight' = inFlight \ {g}
  /\ IF CheckGen /\ ~(session = "searching" /\ activeGen = g)
     THEN UNCHANGED <<session, activeGen, staleApplied>>
     ELSE
       /\ IF ~(session = "searching" /\ activeGen = g)
          THEN staleApplied' = TRUE
          ELSE staleApplied' = staleApplied
       /\ session' = "idle"
       /\ activeGen' = 0
  /\ UNCHANGED <<nextGen, replaceCount>>

StartReplace ==
  /\ (IF GuardReplace THEN session /= "replacing" ELSE TRUE)
  /\ replaceCount < 2
  /\ session' = "replacing"
  /\ activeGen' = 0
  /\ replaceCount' = replaceCount + 1
  /\ UNCHANGED <<nextGen, inFlight, staleApplied>>

EndReplace ==
  /\ replaceCount > 0
  /\ replaceCount' = replaceCount - 1
  /\ session' = IF replaceCount' = 0 /\ session = "replacing" THEN "idle" ELSE session
  /\ UNCHANGED <<activeGen, nextGen, inFlight, staleApplied>>

Next ==
  \/ StartSearch
  \/ \E g \in {1, 2} : FinishSearch(g)
  \/ StartReplace
  \/ EndReplace

Spec == Init /\ [][Next]_vars

TypeOK ==
  /\ session \in {"idle", "searching", "replacing"}
  /\ activeGen \in 0..2
  /\ nextGen \in 0..2
  /\ inFlight \subseteq {1, 2}
  /\ replaceCount \in 0..2
  /\ staleApplied \in BOOLEAN

NoStaleSessionClear == ~staleApplied
NoOverlapReplace == replaceCount <= 1
====
