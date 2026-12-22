------------------------------ MODULE AiPanel ------------------------------
\* The AI panel's request across its two backends (crates/tessera/src/ai_panel.rs): the pi child,
\* which outlives a request, and an ACP agent, which lives for one.
\* Explicit = FALSE is beta 11: `running`, `starting`, `acp_session`, `client` and `stopping` are
\* separate fields. Explicit = TRUE is beta 12: one `Request` value, and Stop acts on it.
EXTENDS Naturals

CONSTANT Explicit

VARIABLES
  backend,  \* the backend the next Send uses
  pi,       \* the pi child: "none", "idle" or "busy"
  start,    \* the start task: "none", "pi" or "acp"
  agent,    \* an ACP agent is running
  running,  \* the panel shows Stop, and Send does nothing
  timer,    \* Stop's deadline for pi is armed
  stopped   \* ghost: the user stopped the ACP request and has sent nothing since

vars == <<backend, pi, start, agent, running, timer, stopped>>

TypeOK ==
  /\ backend \in {"pi", "acp"}
  /\ pi \in {"none", "idle", "busy"}
  /\ start \in {"none", "pi", "acp"}
  /\ {agent, running, timer, stopped} \subseteq BOOLEAN

Init ==
  /\ backend = "pi" /\ pi = "none" /\ start = "none"
  /\ agent = FALSE /\ running = FALSE /\ timer = FALSE /\ stopped = FALSE

Send ==
  /\ ~running
  /\ running' = TRUE /\ stopped' = FALSE
  /\ IF backend = "acp"
       THEN start' = "acp" /\ UNCHANGED <<pi, timer>>
       ELSE IF pi = "none"
         THEN start' = "pi" /\ UNCHANGED <<pi, timer>>
         ELSE pi' = "busy" /\ timer' = FALSE /\ UNCHANGED start
  /\ UNCHANGED <<backend, agent>>

PiStarted ==
  /\ start = "pi"
  /\ start' = "none" /\ pi' = "busy" /\ running' = TRUE /\ timer' = FALSE
  /\ UNCHANGED <<backend, agent, stopped>>

AcpStarted ==
  /\ start = "acp"
  /\ start' = "none" /\ agent' = TRUE
  /\ running' = IF Explicit THEN TRUE ELSE running
  /\ UNCHANGED <<backend, pi, timer, stopped>>

StartFails ==
  /\ start # "none"
  /\ start' = "none" /\ running' = FALSE
  /\ UNCHANGED <<backend, pi, agent, timer, stopped>>

\* What stop() does to the state, for the Stop button and for a backend switch.
StopShipped ==
  IF agent
    THEN agent' = FALSE /\ start' = "none" /\ running' = FALSE /\ UNCHANGED <<pi, timer>>
    ELSE IF pi # "none"
      THEN timer' = TRUE /\ UNCHANGED <<pi, start, agent, running>>
      ELSE start' = "none" /\ running' = FALSE /\ UNCHANGED <<pi, agent, timer>>

StopExplicit ==
  IF agent \/ start # "none"
    THEN agent' = FALSE /\ start' = "none" /\ running' = FALSE /\ UNCHANGED <<pi, timer>>
    ELSE IF pi = "busy"
      THEN timer' = TRUE /\ UNCHANGED <<pi, start, agent, running>>
      ELSE UNCHANGED <<pi, start, agent, running, timer>>

StopRun == IF Explicit THEN StopExplicit ELSE StopShipped

Stop ==
  /\ running
  /\ StopRun
  /\ stopped' = (stopped \/ agent \/ start = "acp")
  /\ UNCHANGED backend

Switch ==
  /\ StopRun
  /\ stopped' = (stopped \/ agent \/ start = "acp")
  /\ backend' = IF backend = "pi" THEN "acp" ELSE "pi"

\* A pi event that ends pi's request.
PiSettles ==
  /\ pi = "busy"
  /\ pi' = "idle" /\ running' = FALSE /\ timer' = FALSE
  /\ UNCHANGED <<backend, start, agent, stopped>>

\* The child can exit at any time, also between requests.
PiExits ==
  /\ pi # "none"
  /\ pi' = "none"
  /\ IF Explicit /\ pi = "idle"
       THEN UNCHANGED <<running, timer>>
       ELSE running' = FALSE /\ timer' = FALSE
  /\ UNCHANGED <<backend, start, agent, stopped>>

Deadline ==
  /\ timer
  /\ timer' = FALSE
  /\ IF (Explicit /\ pi = "busy") \/ (~Explicit /\ running)
       THEN pi' = "none" /\ running' = FALSE
       ELSE UNCHANGED <<pi, running>>
  /\ UNCHANGED <<backend, start, agent, stopped>>

AcpEnds ==
  /\ agent
  /\ agent' = FALSE /\ running' = FALSE
  /\ UNCHANGED <<backend, pi, start, timer, stopped>>

Next ==
  \/ Send \/ PiStarted \/ AcpStarted \/ StartFails \/ Stop \/ Switch
  \/ PiSettles \/ PiExits \/ Deadline \/ AcpEnds

Spec == Init /\ [][Next]_vars /\ WF_vars(Deadline)

\* Whatever works for the user can be stopped by the user.
WorkShowsStop == (agent \/ start # "none" \/ pi = "busy") => running

\* A stopped ACP request never starts, or keeps, its agent.
StopIsFinal == stopped => (~agent /\ start # "acp")

\* Only pi's own request is under Stop's deadline.
DeadlineIsPis == timer => pi = "busy"

\* Stop's deadline ends a pi that never settles.
DeadlineEnds == timer ~> ~timer
=============================================================================
