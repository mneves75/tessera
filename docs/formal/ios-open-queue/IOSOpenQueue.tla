---- MODULE IOSOpenQueue ----
EXTENDS Naturals, Sequences, FiniteSets

CONSTANTS DrainAfterAlert, RetryDuringDismissal, ArmDrainOnDismissingArrival

URLs == 1..3
Opening == {"reveal", "opening"}
Phases == Opening \cup {"idle", "alert", "alertDismissing", "editor", "editorDismissing"}

VARIABLES phase, active, queue, received, settled, drain
vars == <<phase, active, queue, received, settled, drain>>

Init ==
  /\ phase = "idle"
  /\ active = 0
  /\ queue = <<>>
  /\ received = {}
  /\ settled = {}
  /\ drain = FALSE

ReceiveURL(url) ==
  /\ url \in URLs \ received
  /\ received' = received \cup {url}
  /\ IF phase = "idle"
     THEN /\ phase' = "reveal"
          /\ active' = url
          /\ UNCHANGED queue
     ELSE /\ queue' = Append(queue, url)
          /\ UNCHANGED <<phase, active>>
  /\ drain' = (drain \/ (ArmDrainOnDismissingArrival
                     /\ phase \in {"alertDismissing", "editorDismissing"}))
  /\ UNCHANGED settled

Revealed ==
  /\ phase = "reveal"
  /\ phase' = "opening"
  /\ UNCHANGED <<active, queue, received, settled, drain>>

OpenFinished(outcome) ==
  /\ phase \in Opening
  /\ outcome = "alert" \/ phase = "opening"
  /\ phase' = outcome
  /\ settled' = settled \cup {active}
  /\ active' = 0
  /\ UNCHANGED <<queue, received, drain>>

TapOK ==
  /\ phase = "alert"
  /\ phase' = "alertDismissing"
  /\ drain' = (drain \/ DrainAfterAlert)
  /\ UNCHANGED <<active, queue, received, settled>>

CloseEditor ==
  /\ phase = "editor"
  /\ phase' = "editorDismissing"
  /\ UNCHANGED <<active, queue, received, settled, drain>>

Dismissed ==
  /\ phase \in {"alertDismissing", "editorDismissing"}
  /\ phase' = "idle"
  /\ drain' = (drain \/ phase = "editorDismissing")
  /\ UNCHANGED <<active, queue, received, settled>>

Drain ==
  /\ drain
  /\ IF phase = "idle" /\ Len(queue) > 0
     THEN /\ queue' = Tail(queue)
          /\ active' = Head(queue)
          /\ phase' = "reveal"
          /\ drain' = FALSE
     ELSE /\ drain' = (RetryDuringDismissal /\ Len(queue) > 0
                       /\ phase \in {"alertDismissing", "editorDismissing"})
          /\ UNCHANGED <<phase, active, queue>>
  /\ UNCHANGED <<received, settled>>

Next ==
  \/ \E url \in URLs : ReceiveURL(url)
  \/ Revealed
  \/ \E outcome \in {"alert", "editor"} : OpenFinished(outcome)
  \/ TapOK
  \/ CloseEditor
  \/ Dismissed
  \/ Drain

Spec ==
  /\ Init /\ [][Next]_vars
  /\ WF_vars(Revealed \/ OpenFinished("alert") \/ OpenFinished("editor"))
  /\ WF_vars(TapOK)
  /\ WF_vars(CloseEditor)
  /\ WF_vars(Dismissed)
  /\ WF_vars(Drain)

Queued == {queue[i] : i \in 1..Len(queue)}
InFlight == IF active = 0 THEN {} ELSE {active}

TypeOK ==
  /\ phase \in Phases
  /\ active \in URLs \cup {0}
  /\ received \subseteq URLs
  /\ settled \subseteq URLs
  /\ Queued \subseteq URLs
  /\ drain \in BOOLEAN

RequestsAccountedFor ==
  /\ received = (Queued \cup InFlight \cup settled)
  /\ Len(queue) = Cardinality(Queued)
  /\ Queued \cap InFlight = {}
  /\ settled \cap (Queued \cup InFlight) = {}
  /\ (phase \in Opening) = (active /= 0)

EveryRequestSettles == \A url \in URLs : (url \in received) ~> (url \in settled)
====
