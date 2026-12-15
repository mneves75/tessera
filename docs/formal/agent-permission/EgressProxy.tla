----------------------------- MODULE EgressProxy -----------------------------
(***************************************************************************)
(* `EgressProxy` auth-before-slot + single-deadline lifecycle              *)
(* (`crates/agent_panel/src/install.rs:119-374`).                          *)
(*                                                                         *)
(* Models connection admission (`MAX_CONNECTIONS`), single-deadline        *)
(* `read_head` (`:287-302`), auth + target check before `MAX_TUNNELS` slot *)
(* acquisition (`:317-341`), and `Drop` shutdown (`:254-270`).             *)
(***************************************************************************)
EXTENDS Naturals

CONSTANTS
  MaxConns,   \* MAX_CONNECTIONS (scaled)
  MaxTunnels, \* MAX_TUNNELS (scaled)
  Deadline,   \* PROXY_TIMEOUT ticks
  Mut         \* "none" | "slotBeforeAuth" | "resetDeadlineOnByte"

Clients == {"c1", "c2"}

VARIABLES
  stopped,     \* Open.stopped
  live,        \* Open.live
  tunnels,     \* Len(Open.sockets)
  phase,       \* [Clients -> {"idle", "reading", "slotted", "tunnel", "closed"}]
  timer,       \* [Clients -> 0..Deadline]
  trickleBit,  \* [Clients -> 0..1] non-stuttering progress bit for TrickleByte
  trickler,    \* [Clients -> BOOLEAN] client trickles slowly and never sends \r\n\r\n
  authed,      \* [Clients -> BOOLEAN]
  allowedHost, \* [Clients -> BOOLEAN]
  unauthSlot   \* history: an unauthenticated or disallowed-host client held a tunnel slot

vars == <<stopped, live, tunnels, phase, timer, trickleBit, trickler,
          authed, allowedHost, unauthSlot>>

TypeOK ==
  /\ stopped \in BOOLEAN
  /\ live \in 0..MaxConns
  /\ tunnels \in 0..MaxTunnels
  /\ phase \in [Clients -> {"idle", "reading", "slotted", "tunnel", "closed"}]
  /\ timer \in [Clients -> 0..Deadline]
  /\ trickleBit \in [Clients -> 0..1]
  /\ trickler \in [Clients -> BOOLEAN]
  /\ authed \in [Clients -> BOOLEAN]
  /\ allowedHost \in [Clients -> BOOLEAN]
  /\ unauthSlot \in BOOLEAN

Init ==
  /\ stopped = FALSE
  /\ live = 0
  /\ tunnels = 0
  /\ phase = [c \in Clients |-> "idle"]
  /\ timer = [c \in Clients |-> 0]
  /\ trickleBit = [c \in Clients |-> 0]
  /\ trickler \in [Clients -> BOOLEAN]
  /\ authed \in [Clients -> BOOLEAN]
  /\ allowedHost \in [Clients -> BOOLEAN]
  /\ unauthSlot = FALSE

-----------------------------------------------------------------------------
(* Accept loop (`install.rs:194-224`)                                      *)

Accept(c) ==
  /\ ~stopped /\ phase[c] = "idle"
  /\ live < MaxConns
  /\ live' = live + 1
  /\ phase' = [phase EXCEPT ![c] = "reading"]
  /\ timer' = [timer EXCEPT ![c] = 0]
  /\ UNCHANGED <<stopped, tunnels, trickleBit, trickler, authed, allowedHost, unauthSlot>>

(* Time advances / trickle byte in `read_head` (`install.rs:287-302`)      *)
TickOrTrickle(c) ==
  /\ phase[c] = "reading" /\ timer[c] < Deadline
  /\ trickleBit' = [trickleBit EXCEPT ![c] = 1 - @]
  /\ IF Mut = "resetDeadlineOnByte" /\ trickler[c] THEN
       \* Buggy per-read timeout: each trickled byte resets the deadline
       timer' = [timer EXCEPT ![c] = 0]
     ELSE
       \* Single deadline: elapsed wall-clock strictly advances toward Deadline
       timer' = [timer EXCEPT ![c] = @ + 1]
  /\ UNCHANGED <<stopped, live, tunnels, phase, trickler, authed, allowedHost, unauthSlot>>

(* `read_head` timeout once `Deadline` reached -> returns None and drops   *)
ReadTimeout(c) ==
  /\ phase[c] = "reading" /\ timer[c] = Deadline
  /\ phase' = [phase EXCEPT ![c] = "closed"]
  /\ live' = live - 1
  /\ UNCHANGED <<stopped, tunnels, timer, trickleBit, trickler, authed, allowedHost, unauthSlot>>

(* `read_head` completes -> auth + host check + tunnel slot (`:314-345`)   *)
ProcessHead(c) ==
  /\ phase[c] = "reading" /\ timer[c] < Deadline /\ ~trickler[c]
  /\ IF Mut = "slotBeforeAuth" THEN
       IF ~stopped /\ tunnels < MaxTunnels THEN
         /\ tunnels' = tunnels + 1
         /\ unauthSlot' = (unauthSlot \/ ~authed[c] \/ ~allowedHost[c])
         /\ IF authed[c] /\ allowedHost[c] THEN
              /\ phase' = [phase EXCEPT ![c] = "tunnel"]
              /\ UNCHANGED live
            ELSE
              /\ phase' = [phase EXCEPT ![c] = "slotted"]
              /\ UNCHANGED live
       ELSE
         /\ phase' = [phase EXCEPT ![c] = "closed"]
         /\ live' = live - 1
         /\ UNCHANGED <<tunnels, unauthSlot>>
     ELSE
       IF ~authed[c] \/ ~allowedHost[c] THEN
         \* 407 or 403 before taking any tunnel slot
         /\ phase' = [phase EXCEPT ![c] = "closed"]
         /\ live' = live - 1
         /\ UNCHANGED <<tunnels, unauthSlot>>
       ELSE IF ~stopped /\ tunnels < MaxTunnels THEN
         /\ tunnels' = tunnels + 1
         /\ phase' = [phase EXCEPT ![c] = "tunnel"]
         /\ UNCHANGED <<live, unauthSlot>>
       ELSE
         /\ phase' = [phase EXCEPT ![c] = "closed"]
         /\ live' = live - 1
         /\ UNCHANGED <<tunnels, unauthSlot>>
  /\ UNCHANGED <<stopped, timer, trickleBit, trickler, authed, allowedHost>>

CloseTunnel(c) ==
  /\ phase[c] \in {"slotted", "tunnel"}
  /\ phase' = [phase EXCEPT ![c] = "closed"]
  /\ live' = live - 1
  /\ tunnels' = tunnels - 1
  /\ UNCHANGED <<stopped, timer, trickleBit, trickler, authed, allowedHost, unauthSlot>>

(* EgressProxy::drop (`install.rs:254-270`)                                *)
ProxyDrop ==
  /\ ~stopped
  /\ stopped' = TRUE
  /\ UNCHANGED <<live, tunnels, phase, timer, trickleBit, trickler, authed, allowedHost, unauthSlot>>

DoneStutter ==
  /\ \A c \in Clients : phase[c] \in {"idle", "closed"}
  /\ UNCHANGED vars

Next ==
  \/ \E c \in Clients :
       Accept(c) \/ TickOrTrickle(c) \/ ReadTimeout(c) \/ ProcessHead(c) \/ CloseTunnel(c)
  \/ ProxyDrop
  \/ DoneStutter

Spec == Init /\ [][Next]_vars
  /\ \A c \in Clients : WF_vars(TickOrTrickle(c))
  /\ \A c \in Clients : WF_vars(ReadTimeout(c))
  /\ \A c \in Clients : WF_vars(ProcessHead(c))
  /\ \A c \in Clients : WF_vars(CloseTunnel(c))

-----------------------------------------------------------------------------
(* Safety invariants                                                       *)

TunnelRequiresAuthAndHost == ~unauthSlot

BoundsHold == live <= MaxConns /\ tunnels <= MaxTunnels

(* Liveness: no client stays in "reading" forever (single deadline bounds trickle). *)
ReadingEventuallyFinishes ==
  \A c \in Clients : [](phase[c] = "reading" => <>(phase[c] # "reading"))

=============================================================================
