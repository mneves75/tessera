---- MODULE InstallProxy ----
(***************************************************************************)
(* EgressProxy teardown & tunnel lifecycle (crates/agent_panel/src/        *)
(* install.rs): listener accept loop, wake-on-drop, tunnel registration,   *)
(* and RAII AcceptGuard marking ProxyPhase::Stopped after listener drop.   *)
(***************************************************************************)
EXTENDS Naturals

CONSTANTS
  JoinAlways,              \* TRUE in fixed code: unconditionally join accept thread on Drop
  CheckStoppedBeforeTunnel \* TRUE: tunnel checks phase == Running before adding sockets

VARIABLES
  phase,           \* "running" | "stopping" | "stopped"
  listener,        \* "bound" | "closed"
  tunnels,         \* active tunnel sockets in Open::sockets
  dropped,         \* Drop::drop has returned
  wakeAttempted,   \* Drop attempted loopback connect wake
  acceptSawStop,   \* accept thread observed phase != "running" and broke out
  tunnelAfterStop  \* safety violation witness: socket registered after Stopping/Stopped

vars == <<phase, listener, tunnels, dropped, wakeAttempted, acceptSawStop, tunnelAfterStop>>

Init ==
  /\ phase = "running"
  /\ listener = "bound"
  /\ tunnels = 0
  /\ dropped = FALSE
  /\ wakeAttempted = FALSE
  /\ acceptSawStop = FALSE
  /\ tunnelAfterStop = FALSE

OpenTunnel ==
  /\ tunnels < 2
  /\ IF CheckStoppedBeforeTunnel THEN phase = "running" ELSE TRUE
  /\ IF phase /= "running" THEN tunnelAfterStop' = TRUE ELSE tunnelAfterStop' = tunnelAfterStop
  /\ tunnels' = tunnels + 1
  /\ UNCHANGED <<phase, listener, dropped, wakeAttempted, acceptSawStop>>

CloseTunnel ==
  /\ tunnels > 0
  /\ tunnels' = tunnels - 1
  /\ UNCHANGED <<phase, listener, dropped, wakeAttempted, acceptSawStop, tunnelAfterStop>>

StartDrop ==
  /\ phase = "running" /\ ~dropped
  /\ phase' = "stopping"
  /\ tunnels' = 0
  /\ wakeAttempted' = TRUE
  /\ UNCHANGED <<listener, dropped, acceptSawStop, tunnelAfterStop>>

AcceptBreak ==
  /\ phase = "stopping" /\ ~acceptSawStop
  /\ acceptSawStop' = TRUE
  /\ listener' = "closed"
  /\ phase' = "stopped"
  /\ UNCHANGED <<tunnels, dropped, wakeAttempted, tunnelAfterStop>>

FinishDropWakeOk ==
  /\ phase = "stopped" /\ wakeAttempted /\ ~dropped
  /\ listener = "closed"
  /\ dropped' = TRUE
  /\ UNCHANGED <<phase, listener, tunnels, wakeAttempted, acceptSawStop, tunnelAfterStop>>

\* If wake connect returns Err while accept thread has not closed listener yet:
FinishDropWakeErr ==
  /\ phase = "stopping" /\ wakeAttempted /\ ~dropped
  /\ IF JoinAlways THEN FALSE ELSE TRUE
  /\ dropped' = TRUE
  /\ UNCHANGED <<phase, listener, tunnels, wakeAttempted, acceptSawStop, tunnelAfterStop>>

Next ==
  \/ OpenTunnel
  \/ CloseTunnel
  \/ StartDrop
  \/ AcceptBreak
  \/ FinishDropWakeOk
  \/ FinishDropWakeErr

Spec == Init /\ [][Next]_vars

TypeOK ==
  /\ phase \in {"running", "stopping", "stopped"}
  /\ listener \in {"bound", "closed"}
  /\ tunnels \in 0..2
  /\ dropped \in BOOLEAN
  /\ wakeAttempted \in BOOLEAN
  /\ acceptSawStop \in BOOLEAN
  /\ tunnelAfterStop \in BOOLEAN

ListenerClosedOnDrop == dropped => listener = "closed"
NoTunnelWhenStopped == ~tunnelAfterStop
====
