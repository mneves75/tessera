---- MODULE VaultDuplicate ----
EXTENDS Naturals
CONSTANT LockFirst
VARIABLES phase, source, bytes, excluded, covered
vars == <<phase, source, bytes, excluded, covered>>

Init ==
    /\ phase = "start" /\ source = "private"
    /\ bytes = "none" /\ excluded = FALSE /\ covered = FALSE

\* One competing rename moves the private note and its exclusion away.
\* A public note can now occupy the original name.
Replace ==
    /\ phase \in {"start", "readEarly", "done"}
    /\ source = "private" /\ source' = "public"
    /\ UNCHANGED <<phase, bytes, excluded, covered>>

ReadEarly ==
    /\ ~LockFirst /\ phase = "start"
    /\ bytes' = source /\ phase' = "readEarly"
    /\ UNCHANGED <<source, excluded, covered>>

Lock ==
    /\ phase = (IF LockFirst THEN "start" ELSE "readEarly")
    /\ excluded' = (source = "private")
    /\ phase' = (IF LockFirst THEN "locked" ELSE "read")
    /\ UNCHANGED <<source, bytes, covered>>

Read ==
    /\ phase = "locked" /\ bytes' = source /\ phase' = "read"
    /\ UNCHANGED <<source, excluded, covered>>

Cover ==
    /\ phase = "read" /\ covered' = excluded /\ phase' = "covered"
    /\ UNCHANGED <<source, bytes, excluded>>

Publish ==
    /\ phase = "covered" /\ phase' = "done"
    /\ UNCHANGED <<source, bytes, excluded, covered>>

Next == Replace \/ ReadEarly \/ Lock \/ Read \/ Cover \/ Publish
Spec == Init /\ [][Next]_vars
CopyMatchesPolicy == phase = "done" => (covered = (bytes = "private"))
====
