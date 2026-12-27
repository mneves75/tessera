---- MODULE TextFilter ----
(***************************************************************************)
(* Apply Unix Text Filter / Paste Using Filter (MAC-FILTER-1):             *)
(* apply_prompt_tool's UnixFilter arm (tessera_tools.rs:1938-2061) and     *)
(* execute_filter_command (tessera_tools.rs:1478-1603). Several runs may   *)
(* be in flight on one document while the user keeps typing or closes it. *)
(***************************************************************************)
EXTENDS Naturals

CONSTANTS
  Runs,         \* filter runs the user starts (no cancel exists)
  MaxEdits,     \* user edits while runs are in flight
  MayFork,      \* the filter may leave a background member in its process group
  Guard,        \* the version check before the edit (tessera_tools.rs:2027-2036)
  Deadline      \* FILTER_TIMEOUT exists (tessera_tools.rs:57, :1532)

VARIABLES
  ver,      \* buffer version (a counter standing for clock::Global)
  edits,    \* user edits made
  closed,   \* the editor or buffer was dropped (weak upgrade fails)
  st,       \* st[r]: "idle" | "polling" | "draining" | "result" | "done"
  expVer,   \* expected_version captured at start (:1994)
  leader,   \* "none" | "run" | "exited" | "reaped"
  exitOk,   \* the leader's exit status is success
  member,   \* background member: "none" | "holds" (keeps stdout) | "free" (closed stdout) | "dead"
  late,     \* the shared deadline has passed for r
  outcome,  \* "none" | "ok" | "err"
  applied,  \* applied[r]: the edit landed
  killed,   \* kill_process_group ran for r
  bad       \* history: an edit landed on a version other than the one filtered

vars == <<ver, edits, closed, st, expVer, leader, exitOk, member, late, outcome, applied, killed, bad>>
procVars == <<leader, exitOk, member, late>>

Init ==
  /\ ver = 0 /\ edits = 0 /\ closed = FALSE
  /\ st = [r \in Runs |-> "idle"] /\ expVer = [r \in Runs |-> 0]
  /\ leader = [r \in Runs |-> "none"] /\ exitOk = [r \in Runs |-> FALSE]
  /\ member = [r \in Runs |-> "none"] /\ late = [r \in Runs |-> FALSE]
  /\ outcome = [r \in Runs |-> "none"] /\ applied = [r \in Runs |-> FALSE] /\ bad = FALSE
  /\ killed = [r \in Runs |-> FALSE]

(* The UI arm: read-only refused, text and snapshot taken, version kept,   *)
(* the command spawned in its own group (:1486-1495, process_group(0)).    *)
Start(r) ==
  /\ st[r] = "idle" /\ ~closed
  /\ st' = [st EXCEPT ![r] = "polling"]
  /\ expVer' = [expVer EXCEPT ![r] = ver]
  /\ leader' = [leader EXCEPT ![r] = "run"]
  /\ \E m \in (IF MayFork THEN {"none", "holds", "free"} ELSE {"none"}) :
       member' = [member EXCEPT ![r] = m]
  /\ UNCHANGED <<ver, edits, closed, exitOk, late, outcome, applied, bad, killed>>

UserEdit ==
  /\ edits < MaxEdits /\ ~closed
  /\ ver' = ver + 1 /\ edits' = edits + 1
  /\ UNCHANGED <<closed, st, expVer, procVars, outcome, applied, bad, killed>>

CloseDoc ==
  /\ ~closed /\ closed' = TRUE
  /\ UNCHANGED <<ver, edits, st, expVer, procVars, outcome, applied, bad, killed>>

(* The filter ends by itself, either way. Not fair: it may hang forever.   *)
LeaderExit(r) ==
  /\ leader[r] = "run"
  /\ leader' = [leader EXCEPT ![r] = "exited"]
  /\ \E ok \in BOOLEAN : exitOk' = [exitOk EXCEPT ![r] = ok]
  /\ UNCHANGED <<ver, edits, closed, st, expVer, member, late, outcome, applied, bad, killed>>

(* A background member may end too (or hold stdout forever).               *)
MemberExit(r) ==
  /\ member[r] \in {"holds", "free"}
  /\ member' = [member EXCEPT ![r] = "dead"]
  /\ UNCHANGED <<ver, edits, closed, st, expVer, leader, exitOk, late, outcome, applied, bad, killed>>

Tick(r) ==
  /\ Deadline /\ st[r] \in {"polling", "draining"} /\ ~late[r]
  /\ late' = [late EXCEPT ![r] = TRUE]
  /\ UNCHANGED <<ver, edits, closed, st, expVer, leader, exitOk, member, outcome, applied, bad, killed>>

(* kill_process_group (:1466-1476): killpg(pid, SIGKILL), kill, wait. The *)
(* group outlives a reaped leader while a member is in it, so killpg      *)
(* reaches the member.                                                     *)
KillGroup(r) ==
  /\ member' = [member EXCEPT ![r] = IF @ \in {"holds", "free"} THEN "dead" ELSE @]
  /\ leader' = [leader EXCEPT ![r] = "reaped"]
  /\ outcome' = [outcome EXCEPT ![r] = "err"]
  /\ st' = [st EXCEPT ![r] = "result"]
  /\ killed' = [killed EXCEPT ![r] = TRUE]

(* The try_wait loop (:1533-1556). Overflow (:1534) is one more way to the *)
(* kill; it is folded into Tick's kill branch (same effect, an error).     *)
Poll(r) ==
  /\ st[r] = "polling"
  /\ \/ /\ leader[r] = "exited"
        /\ leader' = [leader EXCEPT ![r] = "reaped"]
        /\ st' = [st EXCEPT ![r] = "draining"]
        /\ UNCHANGED <<member, outcome, killed>>
     \/ /\ leader[r] = "run" /\ late[r]
        /\ KillGroup(r)
  /\ UNCHANGED <<ver, edits, closed, expVer, exitOk, late, applied, bad>>

(* stdout and stderr drained with the time left (:1557-1593). A member    *)
(* holding stdout keeps the pipe open until the deadline kills the group. *)
Drain(r) ==
  /\ st[r] = "draining"
  /\ \/ /\ member[r] # "holds"
        /\ outcome' = [outcome EXCEPT ![r] = IF exitOk[r] THEN "ok" ELSE "err"]   \* :1594-1602
        /\ st' = [st EXCEPT ![r] = "result"]
        /\ UNCHANGED <<member, leader, killed>>
     \/ /\ member[r] = "holds" /\ late[r]
        /\ KillGroup(r)
  /\ UNCHANGED <<ver, edits, closed, expVer, exitOk, late, applied, bad>>

(* workspace.update_in (:2015-2057): one UI-thread step, so the check and  *)
(* the edit are atomic. Err -> toast; closed -> toast; changed -> toast.   *)
Apply(r) ==
  /\ st[r] = "result"
  /\ st' = [st EXCEPT ![r] = "done"]
  /\ IF outcome[r] = "ok" /\ ~closed /\ (~Guard \/ ver = expVer[r])
       THEN /\ ver' = ver + 1
            /\ applied' = [applied EXCEPT ![r] = TRUE]
            /\ bad' = (bad \/ ver # expVer[r])
       ELSE UNCHANGED <<ver, applied, bad>>
  /\ UNCHANGED <<edits, closed, expVer, procVars, outcome, killed>>

Next ==
  \/ UserEdit \/ CloseDoc
  \/ \E r \in Runs : Start(r) \/ LeaderExit(r) \/ MemberExit(r) \/ Tick(r)
                     \/ Poll(r) \/ Drain(r) \/ Apply(r)

Spec == Init /\ [][Next]_vars
        /\ \A r \in Runs : WF_vars(Tick(r)) /\ WF_vars(Poll(r)) /\ WF_vars(Drain(r)) /\ WF_vars(Apply(r))

TypeOK ==
  /\ ver \in 0..(MaxEdits + 3) /\ st \in [Runs -> {"idle", "polling", "draining", "result", "done"}]
  /\ outcome \in [Runs -> {"none", "ok", "err"}]

(* The edit lands only on the text the filter read.                        *)
NoStaleApply == ~bad
(* Non-zero exit (or kill) leaves the buffer untouched (spec :41).         *)
ErrorLeavesBuffer == \A r \in Runs : applied[r] => outcome[r] = "ok" /\ exitOk[r]
(* Every run ends within its deadline, whatever the filter does.           *)
EveryRunEnds == \A r \in Runs : (st[r] = "polling") ~> (st[r] = "done")
(* A run that ended with an error left nothing of its group running.      *)
ErrorLeavesNoProcess == \A r \in Runs : killed[r] => member[r] \notin {"holds", "free"}
(* A finished run left nothing of its group running (fails: success path  *)
(* never kills the group).                                                 *)
DoneLeavesNoProcess == \A r \in Runs : st[r] = "done" => member[r] \notin {"holds", "free"}
====
