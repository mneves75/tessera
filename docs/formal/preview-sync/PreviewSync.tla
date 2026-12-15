---- MODULE PreviewSync ----
(***************************************************************************)
(* NotePreviewView index & link-navigation async coordination              *)
(* (crates/agentnotes/src/preview/view.rs): IndexSync and NavSync enums    *)
(* prevent stale background completions from clearing active tasks or      *)
(* navigating to superseded links.                                         *)
(***************************************************************************)
EXTENDS Naturals

CONSTANTS
  CheckIdxGen, \* TRUE: reload_index checks IndexSync::Loading { generation } before clearing
  CheckNavGen  \* TRUE: open_*_link checks NavSync::Resolving { generation } before clearing/opening

VARIABLES
  idxState,        \* "idle" | "loading"
  idxGen,          \* current active reload generation (0 when idle)
  nextIdxGen,      \* monotonic counter
  idxWorkers,      \* subset of {1, 2}
  navState,        \* "idle" | "resolving"
  navGen,          \* current active nav generation (0 when idle)
  nextNavGen,      \* monotonic counter
  navWorkers,      \* subset of {1, 2}
  staleIdxClobber, \* invariant breach witness: stale index task cleared active loading state
  staleNavOpen     \* invariant breach witness: stale nav opened superseded target

vars == <<idxState, idxGen, nextIdxGen, idxWorkers, navState, navGen, nextNavGen, navWorkers, staleIdxClobber, staleNavOpen>>

Init ==
  /\ idxState = "idle" /\ idxGen = 0 /\ nextIdxGen = 0 /\ idxWorkers = {}
  /\ navState = "idle" /\ navGen = 0 /\ nextNavGen = 0 /\ navWorkers = {}
  /\ staleIdxClobber = FALSE /\ staleNavOpen = FALSE

StartIndex ==
  /\ nextIdxGen < 2
  /\ LET g == nextIdxGen + 1 IN
     /\ nextIdxGen' = g
     /\ idxGen' = g
     /\ idxState' = "loading"
     /\ idxWorkers' = idxWorkers \cup {g}
  /\ UNCHANGED <<navState, navGen, nextNavGen, navWorkers, staleIdxClobber, staleNavOpen>>

FinishIndex(g) ==
  /\ g \in idxWorkers
  /\ idxWorkers' = idxWorkers \ {g}
  /\ IF CheckIdxGen /\ ~(idxState = "loading" /\ idxGen = g)
     THEN UNCHANGED <<idxState, idxGen, staleIdxClobber>>
     ELSE
       /\ IF ~(idxState = "loading" /\ idxGen = g)
          THEN staleIdxClobber' = TRUE
          ELSE staleIdxClobber' = staleIdxClobber
       /\ idxState' = "idle"
       /\ idxGen' = 0
  /\ UNCHANGED <<nextIdxGen, navState, navGen, nextNavGen, navWorkers, staleNavOpen>>

StartNav ==
  /\ nextNavGen < 2
  /\ LET g == nextNavGen + 1 IN
     /\ nextNavGen' = g
     /\ navGen' = g
     /\ navState' = "resolving"
     /\ navWorkers' = navWorkers \cup {g}
  /\ UNCHANGED <<idxState, idxGen, nextIdxGen, idxWorkers, staleIdxClobber, staleNavOpen>>

FinishNav(g) ==
  /\ g \in navWorkers
  /\ navWorkers' = navWorkers \ {g}
  /\ IF CheckNavGen /\ ~(navState = "resolving" /\ navGen = g)
     THEN UNCHANGED <<navState, navGen, staleNavOpen>>
     ELSE
       /\ IF ~(navState = "resolving" /\ navGen = g)
          THEN staleNavOpen' = TRUE
          ELSE staleNavOpen' = staleNavOpen
       /\ navState' = "idle"
       /\ navGen' = 0
  /\ UNCHANGED <<idxState, idxGen, nextIdxGen, idxWorkers, nextNavGen, staleIdxClobber>>

Next ==
  \/ StartIndex
  \/ \E g \in {1, 2} : FinishIndex(g)
  \/ StartNav
  \/ \E g \in {1, 2} : FinishNav(g)

Spec == Init /\ [][Next]_vars

TypeOK ==
  /\ idxState \in {"idle", "loading"}
  /\ idxGen \in 0..2
  /\ nextIdxGen \in 0..2
  /\ idxWorkers \subseteq {1, 2}
  /\ navState \in {"idle", "resolving"}
  /\ navGen \in 0..2
  /\ nextNavGen \in 0..2
  /\ navWorkers \subseteq {1, 2}
  /\ staleIdxClobber \in BOOLEAN
  /\ staleNavOpen \in BOOLEAN

NoStaleIdxClobber == ~staleIdxClobber
NoStaleNavOpen == ~staleNavOpen
====
