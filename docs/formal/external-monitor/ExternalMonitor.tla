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
(* Positive configs:                                                       *)
(*   - `ExternalMonitor.cfg` (exit 0, shipped: disarm + generation check)  *)
(*   - `ExternalMonitorNoDisarm.cfg` (exit 0, generation check alone)      *)
(* Negative controls (exit 12):                                            *)
(*   - `MutNoAppCleanupOnWindowClose.cfg` (`FixAppCleanup = FALSE`)        *)
(*   - `MutNoMonitorGeneration.cfg`       (`FixMonGen = FALSE`)            *)
(*   - `MutQueueGuardNoGen.cfg`           (`FixQueueGuardGen = FALSE` vs   *)
(*                                         `ExternalMonitorNoDisarm.cfg`)  *)
(***************************************************************************)
EXTENDS Naturals, FiniteSets

CONSTANTS
  FixAppCleanup,      \* MonitorGuard uses AsyncApp so window close still stops monitoring
  FixMonGen,          \* Polling loop checks active generation so stop+restart cannot double-poll
  DisarmOnCleanDrain, \* Worker sets `guard.disarmed = true` after draining queue cleanly
  FixQueueGuardGen    \* QueueGuard::drop removes queue only if generation matches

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
  reloadingTasks,   \* SUBSET (1..MaxGen): in-flight `reloading.await` capturing generation
  staleTaskActed,   \* BOOLEAN: an older-generation task reloaded or stopped current monitoring
  \* External-change WorkspaceQueue state
  queueState,       \* "idle" | "running"
  queueGen,         \* 0..MaxGen
  nextQueueGen,     \* 0..MaxGen
  pending,          \* 0..2
  activeQueueTasks, \* SUBSET (1..MaxGen)
  pendingQueueGuards \* SUBSET (1..MaxGen): deferred QueueGuard::drop tasks scheduled by exited workers

vars == <<windowOpen, tabOpen, fileExists,
          monState, monGen, nextMonGen, priorCap, capability, activeMonTasks, reloadingTasks, staleTaskActed,
          queueState, queueGen, nextQueueGen, pending, activeQueueTasks, pendingQueueGuards>>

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
  /\ reloadingTasks \subseteq (1..MaxGen)
  /\ staleTaskActed \in BOOLEAN
  /\ queueState \in {"idle", "running"}
  /\ queueGen \in 0..MaxGen
  /\ nextQueueGen \in 0..MaxGen
  /\ pending \in 0..2
  /\ activeQueueTasks \subseteq (1..MaxGen)
  /\ pendingQueueGuards \subseteq (1..MaxGen)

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
  /\ reloadingTasks = {}
  /\ staleTaskActed = FALSE
  /\ queueState = "idle"
  /\ queueGen = 0
  /\ nextQueueGen = 0
  /\ pending = 0
  /\ activeQueueTasks = {}
  /\ pendingQueueGuards = {}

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
  /\ UNCHANGED <<windowOpen, tabOpen, fileExists, reloadingTasks, staleTaskActed,
                 queueState, queueGen, nextQueueGen, pending, activeQueueTasks, pendingQueueGuards>>

MonStopManual ==
  /\ monState = "monitoring"
  /\ monState' = "off"
  /\ capability' = priorCap
  /\ UNCHANGED <<windowOpen, tabOpen, fileExists, monGen, nextMonGen, priorCap,
                 activeMonTasks, reloadingTasks, staleTaskActed,
                 queueState, queueGen, nextQueueGen, pending, activeQueueTasks, pendingQueueGuards>>

StartReload(g) ==
  /\ g \in activeMonTasks
  /\ g \notin reloadingTasks
  /\ IF monState # "monitoring" \/ (FixMonGen /\ monGen # g) THEN
       \* Task belongs to a stopped/superseded generation -> exit without touching state
       /\ activeMonTasks' = activeMonTasks \ {g}
       /\ UNCHANGED <<monState, capability, reloadingTasks, staleTaskActed>>
     ELSE IF ~FixMonGen /\ monState = "monitoring" /\ monGen # g THEN
       \* Bug: without generation check, old task keeps polling/reloading alongside new one!
       /\ staleTaskActed' = TRUE
       /\ UNCHANGED <<monState, capability, activeMonTasks, reloadingTasks>>
     ELSE IF ~tabOpen \/ ~windowOpen \/ ~fileExists THEN
       /\ activeMonTasks' = activeMonTasks \ {g}
       /\ IF FixAppCleanup \/ windowOpen THEN
            /\ monState' = "off"
            /\ capability' = priorCap
          ELSE
            \* Bug: AsyncWindowContext::update fails when window closed -> stuck Monitoring & Read!
            UNCHANGED <<monState, capability>>
       /\ UNCHANGED <<reloadingTasks, staleTaskActed>>
     ELSE
       \* File changed -> start async reload (`reloading.await`), capturing generation g
       /\ reloadingTasks' = reloadingTasks \cup {g}
       /\ UNCHANGED <<monState, capability, activeMonTasks, staleTaskActed>>
  /\ UNCHANGED <<windowOpen, tabOpen, fileExists, monGen, nextMonGen, priorCap,
                 queueState, queueGen, nextQueueGen, pending, activeQueueTasks, pendingQueueGuards>>

CompleteReload(g) ==
  /\ g \in activeMonTasks
  /\ g \in reloadingTasks
  /\ reloadingTasks' = reloadingTasks \ {g}
  /\ IF monState # "monitoring" \/ monGen # g THEN
       IF FixMonGen THEN
         \* Re-checks generation after `await` -> exit cleanly before moving carets
         /\ activeMonTasks' = activeMonTasks \ {g}
         /\ UNCHANGED <<monState, capability, staleTaskActed>>
       ELSE
         \* Bug: resumes after `await` and moves carets on stopped/restarted monitoring!
         /\ staleTaskActed' = TRUE
         /\ activeMonTasks' = activeMonTasks \ {g}
         /\ UNCHANGED <<monState, capability>>
     ELSE
       \* Generation still active -> move carets cleanly
       /\ UNCHANGED <<monState, capability, activeMonTasks, staleTaskActed>>
  /\ UNCHANGED <<windowOpen, tabOpen, fileExists, monGen, nextMonGen, priorCap,
                 queueState, queueGen, nextQueueGen, pending, activeQueueTasks, pendingQueueGuards>>

FileDeleted ==
  /\ fileExists
  /\ fileExists' = FALSE
  /\ UNCHANGED <<windowOpen, tabOpen, monState, monGen, nextMonGen, priorCap,
                 capability, activeMonTasks, reloadingTasks, staleTaskActed,
                 queueState, queueGen, nextQueueGen, pending, activeQueueTasks, pendingQueueGuards>>

CloseTab ==
  /\ tabOpen
  /\ tabOpen' = FALSE
  /\ UNCHANGED <<windowOpen, fileExists, monState, monGen, nextMonGen, priorCap,
                 capability, activeMonTasks, reloadingTasks, staleTaskActed,
                 queueState, queueGen, nextQueueGen, pending, activeQueueTasks, pendingQueueGuards>>

CloseWindow ==
  /\ windowOpen
  /\ windowOpen' = FALSE
  \* If FixAppCleanup, MonitorGuard cleanup runs on AsyncApp even if polling task is dropped.
  /\ IF FixAppCleanup /\ monState = "monitoring" THEN
       /\ monState' = "off"
       /\ capability' = priorCap
       /\ activeMonTasks' = {}
       /\ reloadingTasks' = {}
     ELSE
       UNCHANGED <<monState, capability, activeMonTasks, reloadingTasks>>
  /\ UNCHANGED <<tabOpen, fileExists, monGen, nextMonGen, priorCap, staleTaskActed,
                 queueState, queueGen, nextQueueGen, pending, activeQueueTasks, pendingQueueGuards>>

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
                 monState, monGen, nextMonGen, priorCap, capability, activeMonTasks, reloadingTasks, staleTaskActed,
                 pendingQueueGuards>>

QueueProcessNext(g) ==
  /\ g \in activeQueueTasks
  /\ queueState = "running"
  /\ queueGen = g
  /\ IF ~windowOpen THEN
       \* Window closed -> `cx.update(...)?` returns Err at external_change.rs:315 before disarming,
       \* so QueueGuard::drop schedules deferred cleanup on AsyncApp.
       /\ activeQueueTasks' = activeQueueTasks \ {g}
       /\ pendingQueueGuards' = pendingQueueGuards \cup {g}
       /\ UNCHANGED <<queueState, pending, queueGen, nextQueueGen>>
     ELSE IF pending > 0 THEN
       /\ pending' = pending - 1
       /\ UNCHANGED <<queueState, queueGen, nextQueueGen, activeQueueTasks, pendingQueueGuards>>
     ELSE
       \* Queue drained cleanly; worker disarms QueueGuard when DisarmOnCleanDrain holds.
       /\ queueState' = "idle"
       /\ activeQueueTasks' = activeQueueTasks \ {g}
       /\ pendingQueueGuards' = IF DisarmOnCleanDrain THEN pendingQueueGuards ELSE pendingQueueGuards \cup {g}
       /\ UNCHANGED <<queueGen, nextQueueGen, pending>>
  /\ UNCHANGED <<windowOpen, tabOpen, fileExists,
                 monState, monGen, nextMonGen, priorCap, capability, activeMonTasks, reloadingTasks, staleTaskActed>>

(* Task g cancelled/dropped early, retaining queueState until deferred QueueGuard::drop runs on AsyncApp *)
QueueTaskDroppedEarly(g) ==
  /\ g \in activeQueueTasks
  /\ activeQueueTasks' = activeQueueTasks \ {g}
  /\ pendingQueueGuards' = pendingQueueGuards \cup {g}
  /\ UNCHANGED <<queueState, pending, queueGen, nextQueueGen,
                 windowOpen, tabOpen, fileExists,
                 monState, monGen, nextMonGen, priorCap, capability, activeMonTasks, reloadingTasks, staleTaskActed>>

(* Deferred QueueGuard::drop scheduled by exited task g fires later *)
DeferredQueueGuardDrop(g) ==
  /\ g \in pendingQueueGuards
  /\ pendingQueueGuards' = pendingQueueGuards \ {g}
  /\ IF queueState = "running" /\ (~FixQueueGuardGen \/ queueGen = g) THEN
       /\ queueState' = "idle"
       /\ pending' = 0
     ELSE
       UNCHANGED <<queueState, pending>>
  /\ UNCHANGED <<windowOpen, tabOpen, fileExists,
                 monState, monGen, nextMonGen, priorCap, capability, activeMonTasks, reloadingTasks, staleTaskActed,
                 queueGen, nextQueueGen, activeQueueTasks>>

Next ==
  \/ MonStart
  \/ MonStopManual
  \/ \E g \in 1..MaxGen : StartReload(g)
  \/ \E g \in 1..MaxGen : CompleteReload(g)
  \/ FileDeleted
  \/ CloseTab
  \/ CloseWindow
  \/ QueueEnqueue
  \/ \E g \in 1..MaxGen : QueueProcessNext(g)
  \/ \E g \in 1..MaxGen : QueueTaskDroppedEarly(g)
  \/ \E g \in 1..MaxGen : DeferredQueueGuardDrop(g)

Spec == Init /\ [][Next]_vars

-----------------------------------------------------------------------------
(* Invariants                                                              *)

NoStuckReadOnlyCapability ==
  /\ (monState = "off") => (capability = priorCap)
  /\ (~windowOpen /\ activeMonTasks = {}) => (monState = "off" /\ capability = priorCap)

NoStaleMonitorTask == ~staleTaskActed

QueueMatchesWorker ==
  /\ (queueState = "running") => (queueGen \in (activeQueueTasks \cup pendingQueueGuards))
  /\ (activeQueueTasks # {}) => (queueState = "running")
  /\ (queueState = "idle") => (pending = 0)

=============================================================================
