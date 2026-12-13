---- MODULE IOSSaveApproval ----
EXTENDS Naturals

CONSTANTS CheckRevision, RevokeAfterFailure, CheckCompletion, ConsumeOnce
Versions == [generation : 0..1, revision : 0..2]
None == [generation |-> 2, revision |-> 3]
VARIABLES current, queued, saving, approved, used, violations
vars == <<current, queued, saving, approved, used, violations>>

Init ==
  /\ current = [generation |-> 0, revision |-> 0]
  /\ queued = None /\ saving = None /\ approved = None
  /\ used = FALSE /\ violations = {}

CaptureAutosave ==
  /\ queued = None /\ saving = None
  /\ queued' = current
  /\ UNCHANGED <<current, saving, approved, used, violations>>

Edit ==
  /\ saving = None /\ current.revision < 2
  /\ current' = [current EXCEPT !.revision = @ + 1]
  /\ approved' = None
  /\ UNCHANGED <<queued, saving, used, violations>>

Reload ==
  /\ current.generation = 0
  /\ current' = [generation |-> 1, revision |-> 0]
  /\ approved' = None
  /\ UNCHANGED <<queued, saving, used, violations>>

ApproveAndSave ==
  /\ saving = None
  /\ saving' = current /\ approved' = current /\ used' = FALSE
  /\ UNCHANGED <<current, queued, violations>>

\* Either UIDocument payload may reach the locked writer first.
Write(payload) ==
  /\ payload /= None
  /\ LET eligible == payload.generation = current.generation /\ approved /= None
                      /\ (~CheckRevision \/ payload.revision = current.revision)
     IN /\ approved' = IF eligible /\ ConsumeOnce THEN None ELSE approved
        /\ used' = (used \/ eligible)
        /\ violations' = violations
             \cup (IF eligible /\ payload /= approved THEN {"wrongVersion"} ELSE {})
             \cup (IF eligible /\ used THEN {"secondWrite"} ELSE {})
  /\ UNCHANGED <<current, saving>>

RunAutosave ==
  /\ Write(queued)
  /\ queued' = None

RunWriter ==
  /\ Write(saving)
  /\ UNCHANGED queued

\* A provider may return before RunWriter, or after reloading another document.
Complete ==
  /\ saving /= None
  /\ LET publishes == ~CheckCompletion \/ saving = current
     IN /\ violations' = violations
           \cup (IF publishes /\ saving /= current THEN {"staleCompletion"} ELSE {})
  /\ saving' = None
  /\ approved' = IF RevokeAfterFailure THEN None ELSE approved
  /\ UNCHANGED <<current, queued, used>>

Next == CaptureAutosave \/ Edit \/ Reload \/ ApproveAndSave \/ RunAutosave \/ RunWriter \/ Complete
Spec == Init /\ [][Next]_vars
TypeOK ==
  /\ current \in Versions
  /\ queued \in Versions \cup {None}
  /\ saving \in Versions \cup {None}
  /\ approved \in Versions \cup {None}
  /\ used \in BOOLEAN
OnlyApprovedVersion == "wrongVersion" \notin violations
AtMostOneWrite == "secondWrite" \notin violations
NoLeakedApproval == saving = None => approved = None
OnlyCurrentResult == "staleCompletion" \notin violations
====
