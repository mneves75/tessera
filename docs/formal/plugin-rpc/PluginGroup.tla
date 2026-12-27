---- MODULE PluginGroup ----
(***************************************************************************)
(* A plugin's process group under stop and kill (plugin_rpc client.rs and  *)
(* spawn.rs). ADR 0020: "a stop or a kill takes every child of the plugin  *)
(* with it, the kill repeated until the group is empty".                   *)
(*                                                                         *)
(* One leader (the plugin, posix_spawn with POSIX_SPAWN_SETPGROUP 0) and   *)
(* one member it forks. The leader is "run", "zombie" (exited, unreaped)   *)
(* or "reaped" (Child::try_wait saw it; Child::status is Some). kill(-pid) *)
(* is only ever sent while the leader is unreaped (spawn.rs:65-71), so the *)
(* pid still names this group.                                             *)
(***************************************************************************)
EXTENDS Naturals

CONSTANTS
  LeaderMayExit, \* the plugin may exit by itself (a crash, or on stdin EOF)
  MayMiss,       \* a member being forked as the group is killed misses that signal
  Repeat,        \* the watchdog's kill_group_again (TRUE in the code)
  Fix            \* recommended fix: peek, never reap, before the group is killed

VARIABLES
  leader,       \* "run" | "zombie" | "reaped"
  member,       \* "none" | "run" | "dead"
  holdsOut,     \* the member inherited the plugin's stdout and keeps it open
  missed,       \* the member already missed one group kill
  stdinOpen,    \* Shared::stdin is Some
  killed,       \* Shared::killed is Some
  stopping,     \* Plugin::shutdown was called
  shut,         \* shutdown: "idle" | "polling" | "returned"
  groupGone,    \* Shared::group_gone
  eof,          \* read_stdout's read loop saw EOF
  done,         \* read_stdout finished: Shared::done, on_exit called
  killAfterReap \* history: kill(-pid) sent after the leader was reaped

vars == <<leader, member, holdsOut, missed, stdinOpen, killed, stopping, shut,
          groupGone, eof, done, killAfterReap>>

Init ==
  /\ leader = "run" /\ member = "none" /\ holdsOut = FALSE /\ missed = FALSE
  /\ stdinOpen = TRUE /\ killed = FALSE /\ stopping = FALSE /\ shut = "idle"
  /\ groupGone = FALSE /\ eof = FALSE /\ done = FALSE /\ killAfterReap = FALSE

Unreaped == leader \in {"run", "zombie"}

(* kill(-pid, SIGKILL): every member of the group dies, except a child the *)
(* running plugin is forking as the group is killed, which can miss that   *)
(* one signal (spec 10-plugins.md:84-87). A zombie leader forks nothing.   *)
Missable == MayMiss /\ ~missed /\ leader = "run"
GroupKill ==
  /\ killAfterReap' = (killAfterReap \/ leader = "reaped")
  /\ leader' = IF leader = "run" THEN "zombie" ELSE leader
  /\ IF member = "run" /\ ~Missable
       THEN member' = "dead" /\ missed' = missed
     ELSE IF member = "run"
       THEN member' = "run" /\ missed' = TRUE
     ELSE member' = member /\ missed' = missed

-----------------------------------------------------------------------------
(* The plugin forks a child; it may keep the plugin's stdout.              *)
Fork ==
  /\ leader = "run" /\ member = "none"
  /\ member' = "run"
  /\ holdsOut' \in BOOLEAN
  /\ UNCHANGED <<leader, missed, stdinOpen, killed, stopping, shut, groupGone, eof,
                 done, killAfterReap>>

(* The plugin exits by itself: a crash, or it read EOF on stdin.           *)
LeaderExit ==
  /\ leader = "run"
  /\ LeaderMayExit
  /\ leader' = "zombie"
  /\ UNCHANGED <<member, holdsOut, missed, stdinOpen, killed, stopping, shut,
                 groupGone, eof, done, killAfterReap>>

(* Shared::kill (client.rs:185-211), reached from a late deadline (watch), *)
(* a full queue (queue), an over-cap record, the 64-call cap, shutdown's   *)
(* grace or the reader's 2 s wait. Under the child lock: try_wait; only if *)
(* it says running: kill(-pid) and kill(pid). try_wait reaps a zombie.     *)
KillBody ==
  /\ killed' = TRUE
  /\ stdinOpen' = FALSE
  /\ IF Fix
       THEN IF Unreaped THEN GroupKill ELSE UNCHANGED <<leader, member, missed, killAfterReap>>
     ELSE IF leader = "run" THEN GroupKill
     ELSE IF leader = "zombie"
       THEN leader' = "reaped" /\ UNCHANGED <<member, missed, killAfterReap>>
     ELSE UNCHANGED <<leader, member, missed, killAfterReap>>

Kill ==
  /\ ~killed /\ ~done
  /\ KillBody
  /\ UNCHANGED <<holdsOut, stopping, shut, groupGone, eof, done>>

(* Plugin::shutdown (client.rs:447-458): stdin taken, then polls try_wait  *)
(* for `grace` and returns as soon as it is not None, else kills.          *)
ShutdownBegin ==
  /\ shut = "idle"
  /\ stdinOpen' = FALSE /\ stopping' = TRUE /\ shut' = "polling"
  /\ UNCHANGED <<leader, member, holdsOut, missed, killed, groupGone, eof, done, killAfterReap>>

(* The poll sees the leader gone. Code: try_wait reaps it and returns.     *)
(* Fix: peek (waitid WNOWAIT), kill the group while it is unreaped.        *)
ShutdownPoll ==
  /\ shut = "polling" /\ leader # "run"
  /\ shut' = "returned"
  /\ IF Fix
       THEN /\ (IF Unreaped THEN GroupKill ELSE UNCHANGED <<leader, member, missed, killAfterReap>>)
     ELSE IF leader = "zombie"
       THEN leader' = "reaped" /\ UNCHANGED <<member, missed, killAfterReap>>
     ELSE UNCHANGED <<leader, member, missed, killAfterReap>>
  /\ UNCHANGED <<holdsOut, stdinOpen, killed, stopping, groupGone, eof, done>>

(* The grace elapsed with the leader running: Shared::kill.                *)
ShutdownTimeout ==
  /\ shut = "polling" /\ leader = "run"
  /\ shut' = "returned"
  /\ IF killed THEN UNCHANGED <<killed, stdinOpen, leader, member, missed, killAfterReap>>
     ELSE KillBody
  /\ UNCHANGED <<holdsOut, stopping, groupGone, eof, done>>

(* watch -> kill_group_again (client.rs:220-229), every 10 ms until done.  *)
(* Code: only once killed. Fix: also once a stop found the leader gone.    *)
WatchRepeat ==
  /\ Repeat /\ ~done /\ ~groupGone
  /\ killed \/ (Fix /\ stopping /\ leader # "run")
  /\ IF Unreaped
       THEN GroupKill /\ UNCHANGED groupGone
     ELSE groupGone' = TRUE /\ UNCHANGED <<leader, member, missed, killAfterReap>>
  /\ UNCHANGED <<holdsOut, stdinOpen, killed, stopping, shut, eof, done>>

(* read_stdout's loop ends at EOF: no live process holds its stdout.       *)
ReaderEOF ==
  /\ ~eof
  /\ leader # "run"
  /\ ~(member = "run" /\ holdsOut)
  /\ eof' = TRUE
  /\ UNCHANGED <<leader, member, holdsOut, missed, stdinOpen, killed, stopping, shut,
                 groupGone, done, killAfterReap>>

(* read_stdout's tail (client.rs:598-622): try_wait until Some (reaping),  *)
(* stdin taken, pending drained, done, on_exit. Fix: a last group kill     *)
(* before the reap.                                                        *)
ReaderTail ==
  /\ eof /\ ~done /\ leader # "run"
  /\ IF Fix /\ leader = "zombie"
       THEN /\ killAfterReap' = killAfterReap
            /\ leader' = "reaped"
            /\ member' = IF member = "run" THEN "dead" ELSE member
            /\ missed' = missed
     ELSE /\ leader' = "reaped"
          /\ UNCHANGED <<member, missed, killAfterReap>>
  /\ stdinOpen' = FALSE /\ done' = TRUE
  /\ UNCHANGED <<holdsOut, killed, stopping, shut, groupGone, eof>>

(* The read loop ended (EOF) with the leader still running: kept running   *)
(* for 2 s, Shared::kill "it closed its output but kept running".          *)
ReaderTailKill ==
  /\ eof /\ ~done /\ leader = "run" /\ ~killed
  /\ KillBody
  /\ UNCHANGED <<holdsOut, stopping, shut, groupGone, eof, done>>

(* The member's own end: never assumed (a `sleep 1000 &`).                 *)
MemberExit ==
  /\ member = "run"
  /\ member' = "dead"
  /\ UNCHANGED <<leader, holdsOut, missed, stdinOpen, killed, stopping, shut,
                 groupGone, eof, done, killAfterReap>>

Next == Fork \/ LeaderExit \/ Kill \/ ShutdownBegin \/ ShutdownPoll \/ ShutdownTimeout
        \/ WatchRepeat \/ ReaderEOF \/ ReaderTail \/ ReaderTailKill \/ MemberExit

Spec == Init /\ [][Next]_vars
        /\ WF_vars(ShutdownPoll) /\ WF_vars(ShutdownTimeout) /\ WF_vars(WatchRepeat)
        /\ WF_vars(ReaderEOF) /\ WF_vars(ReaderTail) /\ WF_vars(ReaderTailKill)

-----------------------------------------------------------------------------
TypeOK ==
  /\ leader \in {"run", "zombie", "reaped"} /\ member \in {"none", "run", "dead"}
  /\ shut \in {"idle", "polling", "returned"}
  /\ {holdsOut, missed, stdinOpen, killed, stopping, groupGone, eof, done, killAfterReap}
       \subseteq BOOLEAN

(* The pid is never signalled as a group id after the reap (pid reuse).    *)
NoKillAfterReap == ~killAfterReap

(* ADR 0020: a stop or a kill takes every child of the plugin with it.     *)
StopTakesGroup == (stopping \/ killed) ~> (member # "run")

(* A stopped or killed plugin is eventually reported ended (on_exit).      *)
StopEnds == (stopping \/ killed) ~> done
====
