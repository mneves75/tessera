---- MODULE IntentObject ----
CONSTANTS Replace, Verify
VARIABLES phase, entry, fresh
vars == <<phase, entry, fresh>>
Builders == {"a", "b"}

\* One cache key. Different bytes model a collision, or stale contents.
Init ==
    /\ phase = [i \in Builders |-> "publish"]
    /\ entry \in {"empty", "one", "other"}
    /\ fresh \in [Builders -> {"one", "two"}]

Publish(i) ==
    /\ phase[i] = "publish"
    /\ entry' = IF entry = "empty" \/ Replace THEN fresh[i] ELSE entry
    /\ phase' = [phase EXCEPT ![i] = "compare"]
    /\ UNCHANGED fresh

Compare(i) ==
    /\ phase[i] = "compare"
    /\ phase' = [phase EXCEPT ![i] =
        IF Verify /\ entry # fresh[i] THEN "refused" ELSE "ready"]
    /\ UNCHANGED <<entry, fresh>>

Link(i) ==
    /\ phase[i] = "ready"
    /\ phase' = [phase EXCEPT ![i] = "linked"]
    /\ UNCHANGED <<entry, fresh>>

Next == \E i \in Builders : Publish(i) \/ Compare(i) \/ Link(i)
Spec == Init /\ [][Next]_vars
CorrectInput == \A i \in Builders : phase[i] = "ready" => entry = fresh[i]
====
