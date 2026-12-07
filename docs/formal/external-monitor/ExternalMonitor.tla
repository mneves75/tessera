--------------------------- MODULE ExternalMonitor ---------------------------
(***************************************************************************)
(* External-change prompt queue & View > Monitoring state machines         *)
(* (`crates/tessera/src/documents/external_change.rs` and                  *)
(*  `crates/tessera/src/commands/monitoring.rs`).                          *)
(*                                                                         *)
(* Models:                                                                 *)
(*   - `WorkspaceQueue` (`Idle | Running { generation, pending }`)         *)
(*   - `QueueGuard` generation-checked cleanup on drop / window close      *)
(*   - `Monitoring` (`Off | Active { generation, made_read_only }`)        *)
(*   - `MonitorGuard` using `AsyncApp` cleanup on window/tab close         *)
(*                                                                         *)
(* Positive config: `ExternalMonitor.cfg` (exit 0)                         *)
(* Negative controls (exit 12):                                            *)
(*   - `MutNoAppCleanupOnWindowClose.cfg` (`FixAppCleanup = FALSE`)        *)
(*   - `MutNoMonitorGeneration.cfg`       (`FixMonGen = FALSE`)            *)
(*   - `MutQueueGuardNoGen.cfg`           (`FixQueueGuardGen = FALSE`)     *)
(***************************************************************************)
EXTENDS Naturals, FiniteSets

CONSTANTS
  FixAppCleanup,    \* MonitorGuard uses AsyncApp so window close still stops monitoring
  FixMonGen,        \* Polling loop checks active generation so stop+restart cannot double-poll
  FixQueueGuardGen  \* QueueGuard::drop removes queue only if generation matches

MaxGen == 3

VARIABLES
  windowOpen,       \* BOOLEAN
  tabOpen,          \* BOOLEAN
  fileExists,       \* BOOLEAN
  \* Monitoring state
  monState,         \* "off" | "monitoring"
  monGen,           \* 0..MaxGen
  nextMonGen,       \* 0..MaxGen
  priorCap,         \* "ReadWrite" | "Read"
  capability,       \* "ReadWrite" | "Read"
  activeMonTasks,   \* SUBSET (1..MaxGen)
  staleTaskActed,   \* BOOLEAN: an older-generation task reloaded or stopped current monitoring
  \* External-change WorkspaceQueue state
  queueState,       \* "idle" | "running"
  queueGen,         \* 0..MaxGen
  nextQueueGen,     \* 0..MaxGen
  pending,          \* 0..2
  activeQueueTasks  \* SUBSET (1..MaxGen)

vars == <<windowOpen, tabOpen, fileExists,
          monState, monGen, nextMonGen, priorCap, capability, activeMonTasks, staleTaskActed,
          queueState, queueGen, nextQueueGen, pending, activeQueueTasks>>

TypeOK ==
  /\ windowOpen \in BOOLEAN
  /\ tabOpen \in BOOLEAN
  /\ fileExists \in BOOLEAN
  /\ monState \in {"off", "monitoring"}
  /\ monGen \in 0..MaxGen
  /\ nextMonGen \in 0..MaxGen
  /\ priorCap \in {"ReadWrite", "Read"}
  /\ capability \in {"ReadWrite", "Read"}
  /\ activeMonTasks \subseteq (1..MaxGen)
  /\ staleTaskActed \in BOOLEAN
  /\ queueState \in {"idle", "running"}
  /\ queueGen \in 0..MaxGen
  /\ nextQueueGen \in 0..MaxGen
  /\ pending \in 0..2
  /\ activeQueueTasks \subseteq (1..MaxGen)

Init ==
  /\ windowOpen = TRUE
  /\ tabOpen = TRUE
  /\ fileExists = TRUE
  /\ monState = "off"
  /\ monGen = 0
  /\ nextMonGen = 0
  /\ priorCap = "ReadWrite"
  /\ capability = "ReadWrite"
  /\ activeMonTasks = {}
  /\ staleTaskActed = FALSE
  /\ queueState = "idle"
  /\ queueGen = 0
  /\ nextQueueGen = 0
  /\ pending = 0
  /\ activeQueueTasks = {}

-----------------------------------------------------------------------------
(* Monitoring transitions (`commands/monitoring.rs`)                         *)

MonStart ==
  /\ windowOpen /\ tabOpen /\ fileExists
  /\ monState = "off"
  /\ nextMonGen < MaxGen
  /\ LET g == nextMonGen + 1 IN
     /\ nextMonGen' = g
     /\ monGen' = g
     /\ monState' = "monitoring"
     /\ priorCap' = capability
     /\ capability' = IF capability = "ReadWrite" THEN "Read" ELSE capability
     /\ activeMonTasks' = activeMonTasks \cup {g}
  /\ UNCHANGED <<windowOpen, tabOpen, fileExists, staleTaskActed,
                 queueState, queueGen, nextQueueGen, pending, activeQueueTasks>>

MonStopManual ==
  /\ monState = "monitoring"
  /\ monState' = "off"
  /\ capability' = priorCap
  /\ UNCHANGED <<windowOpen, tabOpen, fileExists, monGen, nextMonGen, priorCap,
                 activeMonTasks, staleTaskActed,
                 queueState, queueGen, nextQueueGen, pending, activeQueueTasks>>

MonPollTick(g) ==
  /\ g \in activeMonTasks
  /\ IF monState # "monitoring" \/ (FixMonGen /\ monGen # g) THEN
       \* Task belongs to a stopped/superseded generation -> exit without touching state
       /\ activeMonTasks' = activeMonTasks \ {g}
       /\ UNCHANGED <<monState, capability, staleTaskActed>>
     ELSE IF ~FixMonGen /\ monState = "monitoring" /\ monGen # g THEN
       \* Bug: without generation check, old task keeps polling/reloading alongside new one!
       /\ staleTaskActed' = TRUE
       /\ UNCHANGED <<monState, capability, activeMonTasks>>
     ELSE IF ~tabOpen \/ ~windowOpen \/ ~fileExists THEN
       /\ activeMonTasks' = activeMonTasks \ {g}
       /\ IF FixAppCleanup \/ windowOpen THEN
            /\ monState' = "off"
            /\ capability' = priorCap
          ELSE
            \* Bug: AsyncWindowContext::update fails when window closed -> stuck Monitoring & Read!
            UNCHANGED <<monState, capability>>
       /\ UNCHANGED staleTaskActed
     ELSE
       \* File changed -> reload cleanly in current generation
       /\ UNCHANGED <<monState, capability, activeMonTasks, staleTaskActed>>
  /\ UNCHANGED <<windowOpen, tabOpen, fileExists, monGen, nextMonGen, priorCap,
                 queueState, queueGen, nextQueueGen, pending, activeQueueTasks>>

FileDeleted ==
  /\ fileExists
  /\ fileExists' = FALSE
  /\ UNCHANGED <<windowOpen, tabOpen, monState, monGen, nextMonGen, priorCap,
                 capability, activeMonTasks, staleTaskActed,
                 queueState, queueGen, nextQueueGen, pending, activeQueueTasks>>

CloseTab ==
  /\ tabOpen
  /\ tabOpen' = FALSE
  /\ UNCHANGED <<windowOpen, fileExists, monState, monGen, nextMonGen, priorCap,
                 capability, activeMonTasks, staleTaskActed,
                 queueState, queueGen, nextQueueGen, pending, activeQueueTasks>>

CloseWindow ==
  /\ windowOpen
  /\ windowOpen' = FALSE
  \* If FixAppCleanup, MonitorGuard cleanup runs on AsyncApp even if polling task is dropped.
  /\ IF FixAppCleanup /\ monState = "monitoring" THEN
       /\ monState' = "off"
       /\ capability' = priorCap
       /\ activeMonTasks' = {}
     ELSE
       UNCHANGED <<monState, capability, activeMonTasks>>
  /\ UNCHANGED <<tabOpen, fileExists, monGen, nextMonGen, priorCap, staleTaskActed,
                 queueState, queueGen, nextQueueGen, pending, activeQueueTasks>>

-----------------------------------------------------------------------------
(* External-change WorkspaceQueue transitions (`documents/external_change.rs`)*)

QueueEnqueue ==
  /\ windowOpen /\ tabOpen
  /\ monState = "off"    \* Monitored files skip external-change queue
  /\ pending < 2
  /\ IF queueState = "running" THEN
       /\ pending' = pending + 1
       /\ UNCHANGED <<queueState, queueGen, nextQueueGen, activeQueueTasks>>
     ELSE
       /\ nextQueueGen < MaxGen
       /\ LET g == nextQueueGen + 1 IN
          /\ nextQueueGen' = g
          /\ queueGen' = g
          /\ queueState' = "running"
          /\ pending' = pending + 1
          /\ activeQueueTasks' = activeQueueTasks \cup {g}
  /\ UNCHANGED <<windowOpen, tabOpen, fileExists,
                 monState, monGen, nextMonGen, priorCap, capability, activeMonTasks, staleTaskActed>>

QueueProcessNext(g) ==
  /\ g \in activeQueueTasks
  /\ queueState = "running"
  /\ queueGen = g
  /\ IF ~windowOpen THEN
       \* Window closed while task ran -> worker exits via QueueGuard drop
       /\ activeQueueTasks' = activeQueueTasks \ {g}
       /\ IF FixQueueGuardGen THEN
            /\ queueState' = "idle"
            /\ pending' = 0
          ELSE
            \* Bug: deferred drop may lag or fire later against a newer queue
            /\ queueState' = "idle"
            /\ pending' = 0
       /\ UNCHANGED <<queueGen, nextQueueGen>>
     ELSE IF pending > 0 THEN
       /\ pending' = pending - 1
       /\ UNCHANGED <<queueState, queueGen, nextQueueGen, activeQueueTasks>>
     ELSE
       \* Queue drained cleanly and disarmed QueueGuard
       /\ queueState' = "idle"
       /\ activeQueueTasks' = activeQueueTasks \ {g}
       /\ UNCHANGED <<queueGen, nextQueueGen, pending>>
  /\ UNCHANGED <<windowOpen, tabOpen, fileExists,
                 monState, monGen, nextMonGen, priorCap, capability, activeMonTasks, staleTaskActed>>

(* Task g cancelled/dropped early while a newer queue may start before its deferred cleanup runs *)
QueueTaskDroppedEarly(g) ==
  /\ g \in activeQueueTasks
  /\ IF FixQueueGuardGen THEN
       \* Guard cleans up ONLY if g matches current queueGen
       /\ IF queueGen = g THEN
            /\ queueState' = "idle"
            /\ pending' = 0
          ELSE
            UNCHANGED <<queueState, pending>>
       /\ activeQueueTasks' = activeQueueTasks \ {g}
       /\ UNCHANGED <<queueGen, nextQueueGen>>
     ELSE
       \* Mutant: task exited and deferred drop clears queue regardless of generation!
       \* Model task g leaving activeQueueTasks now, and a new queue starting before deferred drop:
       /\ activeQueueTasks' = activeQueueTasks \ {g}
       /\ IF queueGen = g /\ nextQueueGen < MaxGen THEN
            \* Suppose another enqueue races before deferred drop runs, or drop wipes new queue
            /\ queueState' = "idle"
            /\ pending' = 0
          ELSE
            \* Old deferred drop wipes a newer running queue!
            /\ queueState' = "idle"
            /\ pending' = 0
       /\ UNCHANGED <<queueGen, nextQueueGen>>
  /\ UNCHANGED <<windowOpen, tabOpen, fileExists,
                 monState, monGen, nextMonGen, priorCap, capability, activeMonTasks, staleTaskActed>>

(* Deferred drop from an already-exited old task g fires later after a new queue started *)
MutOldGuardDeferredDrop ==
  /\ ~FixQueueGuardGen
  /\ queueState = "running"
  /\ queueGen > 1
  \* An older generation's deferred QueueGuard::drop removes the workspace entry unconditionally!
  /\ queueState' = "idle"
  /\ pending' = 0
  /\ UNCHANGED <<windowOpen, tabOpen, fileExists,
                 monState, monGen, nextMonGen, priorCap, capability, activeMonTasks, staleTaskActed,
                 queueGen, nextQueueGen, activeQueueTasks>>

Next ==
  \/ MonStart
  \/ MonStopManual
  \/ \E g \in 1..MaxGen : MonPollTick(g)
  \/ FileDeleted
  \/ CloseTab
  \/ CloseWindow
  \/ QueueEnqueue
  \/ \E g \in 1..MaxGen : QueueProcessNext(g)
  \/ \E g \in 1..MaxGen : QueueTaskDroppedEarly(g)
  \/ MutOldGuardDeferredDrop

Spec == Init /\ [][Next]_vars

-----------------------------------------------------------------------------
(* Invariants                                                              *)

NoStuckReadOnlyCapability ==
  /\ (monState = "off") => (capability = priorCap)
  /\ (~windowOpen /\ activeMonTasks = {}) => (monState = "off" /\ capability = priorCap)

NoStaleMonitorTask == ~staleTaskActed

QueueMatchesWorker ==
  /\ (queueState = "running") => (queueGen \in activeQueueTasks)
  /\ (activeQueueTasks # {}) => (queueState = "running")
  /\ (queueState = "idle") => (pending = 0)

=============================================================================
