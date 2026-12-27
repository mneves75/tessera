---- MODULE PreviewAssets ----
EXTENDS Naturals

(***************************************************************************)
(* One key from the display, inline or local image map. A scan means an     *)
(* edited note or a different raster style. A plain repaint stutters.      *)
(* Keep issued tickets deliverable to check late and duplicate arrivals.   *)
(***************************************************************************)
CONSTANTS MatchSize, RetireMissing, CheckOwner, CheckPending
VARIABLES revision, shown, ink, size, state, owner, tickets, errors
vars == <<revision, shown, ink, size, state, owner, tickets, errors>>
Init ==
  /\ revision = 0 /\ shown = FALSE /\ ink = 0 /\ size = 0
  /\ state = "absent" /\ owner = 0 /\ tickets = {} /\ errors = {}

Scan(visible, color, em) ==
  /\ revision < 4
  /\ revision' = revision + 1
  /\ shown' = visible /\ ink' = color /\ size' = em
  /\ LET same == color = ink /\ (em = size \/ ~MatchSize)
         reuse == visible /\ state /= "absent" /\ same
         start == visible /\ ~reuse
         remove == ~visible /\ RetireMissing
         shouldStart == visible /\ (~shown \/ color /= ink \/ em /= size)
     IN /\ state' = IF start THEN "pending" ELSE IF remove THEN "absent" ELSE state
        /\ owner' = IF start THEN revision' ELSE IF remove THEN 0 ELSE owner
        /\ tickets' = IF start THEN tickets \cup {revision'} ELSE tickets
        /\ errors' = errors \cup (IF start /= shouldStart THEN {"work"} ELSE {})

Deliver(id, success) ==
  /\ id \in tickets
  /\ LET accept == state /= "absent" /\ (~CheckOwner \/ owner = id)
                   /\ (~CheckPending \/ state = "pending")
     IN /\ state' = IF accept THEN IF success THEN "ready" ELSE "unavailable" ELSE state
        /\ errors' = errors
            \cup (IF accept /\ id /= owner THEN {"stale"} ELSE {})
            \cup (IF accept /\ state /= "pending" THEN {"second"} ELSE {})
  /\ UNCHANGED <<revision, shown, ink, size, owner, tickets>>

Next ==
  \/ \E visible \in BOOLEAN, color \in 0..1, em \in 0..1 : Scan(visible, color, em)
  \/ \E id \in tickets, ok \in BOOLEAN : Deliver(id, ok)

Spec == Init /\ [][Next]_vars
TypeOK ==
  /\ revision \in 0..4 /\ owner \in 0..revision /\ tickets \subseteq 1..revision
  /\ state \in {"absent", "pending", "ready", "unavailable"}
  /\ (owner = 0) = (state = "absent")
  /\ (owner /= 0 => owner \in tickets)
LiveOnly == shown = (state /= "absent")
ExactWork == "work" \notin errors
CurrentResult == "stale" \notin errors
ConsumeOnce == "second" \notin errors
====
