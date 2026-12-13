---- MODULE IOSFind ----
EXTENDS Naturals, FiniteSets

CONSTANTS ReleaseOnCancel, CheckFindVersion, CheckReplaceErrorVersion, CheckApplyVersion

Jobs == 1..2
Modes == {"find", "replace", "line"}
Phases == {"unused", "running", "result", "error", "delivered"}
EmptyJob == [phase |-> "unused", mode |-> "find", version |-> 0, cancelled |-> FALSE]

VARIABLES jobs, busy, version, unsynced, badResult, badWrite, badError

vars == <<jobs, busy, version, unsynced, badResult, badWrite, badError>>

Init ==
  /\ jobs = [j \in Jobs |-> EmptyJob]
  /\ busy = FALSE
  /\ version = 0
  /\ unsynced = FALSE
  /\ badResult = FALSE
  /\ badWrite = FALSE
  /\ badError = FALSE

Start(j, mode) ==
  /\ ~busy
  /\ jobs[j].phase = "unused"
  /\ jobs' = [jobs EXCEPT ![j] =
         [phase |-> "running", mode |-> mode, version |-> version, cancelled |-> FALSE]]
  /\ busy' = TRUE
  /\ UNCHANGED <<version, unsynced, badResult, badWrite, badError>>

Cancel(j) ==
  /\ jobs[j].phase \in {"running", "result", "error"}
  /\ ~jobs[j].cancelled
  /\ jobs' = [jobs EXCEPT ![j].cancelled = TRUE]
  /\ busy' = IF ReleaseOnCancel /\ jobs[j].phase = "running" THEN FALSE ELSE busy
  /\ UNCHANGED <<version, unsynced, badResult, badWrite, badError>>

WorkerReturns(j, phase) ==
  /\ jobs[j].phase = "running"
  /\ jobs' = [jobs EXCEPT ![j].phase = phase]
  /\ busy' = FALSE
  /\ UNCHANGED <<version, unsynced, badResult, badWrite, badError>>

Edit ==
  /\ version < 2
  /\ ~unsynced
  /\ version' = version + 1
  /\ UNCHANGED <<jobs, busy, unsynced, badResult, badWrite, badError>>

RecordReload ==
  /\ ~unsynced
  /\ version < 2
  /\ unsynced' = TRUE
  /\ UNCHANGED <<jobs, busy, version, badResult, badWrite, badError>>

SyncReload ==
  /\ unsynced
  /\ version < 2
  /\ unsynced' = FALSE
  /\ version' = version + 1
  /\ UNCHANGED <<jobs, busy, badResult, badWrite, badError>>

Deliver(j) ==
  /\ jobs[j].phase \in {"result", "error"}
  /\ jobs' = [jobs EXCEPT ![j].phase = "delivered"]
  /\ LET job == jobs[j]
         stale == job.version /= version
         live == ~job.cancelled
         reportFind == live /\ job.mode = "find" /\ job.phase = "result"
                       /\ (~CheckFindVersion \/ ~stale)
         reportError == live /\ job.phase = "error"
                        /\ CASE job.mode = "find" -> ~stale
                             [] job.mode = "replace" -> ~CheckReplaceErrorVersion \/ ~stale
                             [] OTHER -> FALSE
         sheetApplies == live /\ job.mode /= "find" /\ job.phase = "result"
                         /\ (job.mode = "line" \/ ~stale)
         commit == sheetApplies /\ (~CheckApplyVersion \/ (~stale /\ ~unsynced)) /\ version < 2
     IN /\ badResult' = (badResult \/ (reportFind /\ stale))
        /\ badWrite' = (badWrite \/ (commit /\ (stale \/ unsynced \/ job.cancelled)))
        /\ badError' = (badError \/ (reportError /\ stale))
        /\ version' = IF commit THEN version + 1 ELSE version
  /\ UNCHANGED <<busy, unsynced>>

Next ==
  \/ \E j \in Jobs :
       \/ \E mode \in Modes : Start(j, mode)
       \/ Cancel(j)
       \/ \E phase \in {"result", "error"} : WorkerReturns(j, phase)
       \/ Deliver(j)
  \/ Edit
  \/ RecordReload
  \/ SyncReload

Spec == Init /\ [][Next]_vars

TypeOK ==
  /\ jobs \in [Jobs -> [phase : Phases, mode : Modes, version : 0..2, cancelled : BOOLEAN]]
  /\ version \in 0..2
  /\ <<busy, unsynced, badResult, badWrite, badError>> \in [1..5 -> BOOLEAN]

OneWorker == Cardinality({j \in Jobs : jobs[j].phase = "running"}) <= 1
NoStaleFindResult == ~badResult
NoStaleDocumentWrite == ~badWrite
NoStaleFindOrReplaceError == ~badError
====
