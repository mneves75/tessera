---- MODULE PiPanel ----
(***************************************************************************)
(* The AI panel's request lifecycle over pi_rpc's child process.           *)
(*                                                                         *)
(* pi_rpc::Event carries no request id: correlation is the panel's.        *)
(* The panel keeps it with two guards: one request at a time (`running`,   *)
(* the Send button exists only while it is FALSE) and one event task per   *)
(* client (`_events`, replaced or dropped when the client changes).        *)
(* Every action names the Rust function it stands for; README.md has the   *)
(* file:line table.                                                        *)
(***************************************************************************)
EXTENDS Naturals, Sequences

CONSTANTS
  MaxGen,        \* pi children the panel may start
  MaxReq,        \* requests the user may send
  MaxChan,       \* events waiting in one client's channel (QUEUE_MAX, scaled down)
  Fix,           \* recommended fix: send() sets `_events = None` before "Starting pi..."
  GuardRunning,  \* send() returns while `running` (TRUE in the code; FALSE = negative control)
  PiHonorsAbort, \* pi ends an aborted run with agent_settled
  StopEscalates, \* recommended fix: Stop's timer shuts pi down if it has not settled
  LateExit       \* a grandchild holds pi's stdout after pi is killed (pi_rpc/src/lib.rs:595-596),
                 \* so read_stdout stays blocked in read() past Client::drop's join

Gens == 1..MaxGen
Reqs == 1..MaxReq
NoReq == 0
Kinds == {"Delta", "Settled", "Handled", "Failed", "Exited"}
Event == [k : Kinds, g : Gens, r : 0..MaxReq]

VARIABLES
  \* AiPanel fields (ai_panel.rs:59-84)
  client,     \* `client`: generation of the live pi_rpc::Client, 0 = None
  evTask,     \* `_events`: generation whose channel the panel drains, 0 = None
  running,    \* `running`
  starting,   \* `starting`: the login-shell wait task is alive
  cur,        \* the request the panel is answering: [r, g]; g = 0 while starting
  sent,       \* requests sent so far (request ids 1..sent)
  ends,       \* ends[r]: times the panel ended request r (an answer, an error or a cancel)
  stale,      \* history: an event acted on a request it does not belong to
  overlap,    \* history: a prompt reached a pi that was still running another one
  \* pi_rpc::Client internals, per generation (pi_rpc/src/lib.rs)
  nextGen,
  child,      \* "none" | "alive" | "dead"
  stdinOpen,  \* SharedStdin is Some
  reading,    \* pi still reads its stdin (else the queue fills: Error::Stalled)
  reader,     \* read_stdout: "reading" | "closing" (after Failed) | "done" (Exited sent)
  dropped,    \* the Client value was dropped or shut down: Client::stop runs
  \* pi itself
  piRun,      \* "idle" | "busy" | "aborting"
  piReq,      \* the request id pi is running
  piDeltas,   \* deltas sent in this run (bounded to 1)
  chan,       \* chan[g]: events from g's reader thread to the panel (event_channel)
  uiBusy      \* the UI thread is inside one poll of the `_events` task

vars == <<client, evTask, running, starting, cur, sent, ends, stale, overlap,
          nextGen, child, stdinOpen, reading, reader, dropped, piRun, piReq, piDeltas, chan,
          uiBusy>>
piVars == <<child, stdinOpen, reading, reader, piRun, piReq, piDeltas>>

Bump(f, r) == IF r = NoReq THEN f ELSE [f EXCEPT ![r] = IF @ < 3 THEN @ + 1 ELSE @]
Ev(k, g, r) == [k |-> k, g |-> g, r |-> r]
(* event_channel's `forward` (ai_panel.rs:531-543): while g's `_events`     *)
(* task lives, a full channel blocks the reader thread (block_on send);     *)
(* once that task is dropped the receiver is gone, the send fails and the   *)
(* event is discarded.                                                      *)
CanEmit(g) == evTask # g \/ Len(chan[g]) < MaxChan
EmitTo(g, e) == IF evTask = g THEN [chan EXCEPT ![g] = Append(@, e)] ELSE chan
(* Dropping a task drops its receiver and every event still in it.          *)
Forget(old, new) == IF old # 0 /\ old # new THEN [chan EXCEPT ![old] = <<>>] ELSE chan
(* Client::drop on the UI thread runs stop(DROP_GRACE): the child is dead,  *)
(* and stop joins read_stdout for up to 500 ms (lib.rs:633-647). The reader *)
(* finishes inside that join, appending Exited, unless it is still blocked  *)
(* in read() on a pipe a grandchild holds (LateExit). A reader already past *)
(* its loop ("closing", after Failed) always finishes.                      *)
JoinsReader(g) == reader[g] = "closing" \/ (reader[g] = "reading" /\ ~LateExit)
JoinChan(c, g) == IF JoinsReader(g) /\ evTask = g THEN [c EXCEPT ![g] = Append(@, Ev("Exited", g, NoReq))] ELSE c
JoinReader(g) == IF JoinsReader(g) THEN [reader EXCEPT ![g] = "done"] ELSE reader

Init ==
  /\ client = 0 /\ evTask = 0 /\ running = FALSE /\ starting = FALSE
  /\ cur = [r |-> NoReq, g |-> 0] /\ sent = 0
  /\ ends = [r \in Reqs |-> 0] /\ stale = FALSE /\ overlap = FALSE
  /\ nextGen = 1
  /\ child = [g \in Gens |-> "none"] /\ stdinOpen = [g \in Gens |-> FALSE]
  /\ reading = [g \in Gens |-> TRUE] /\ reader = [g \in Gens |-> "reading"]
  /\ dropped = [g \in Gens |-> FALSE]
  /\ piRun = [g \in Gens |-> "idle"] /\ piReq = [g \in Gens |-> NoReq]
  /\ piDeltas = [g \in Gens |-> 0] /\ chan = [g \in Gens |-> <<>>]
  /\ uiBusy = FALSE

CanSend == (GuardRunning => ~running) /\ sent < MaxReq

-----------------------------------------------------------------------------
(* AiPanel::send -> dispatch -> Client::prompt -> write_record: Ok.        *)
SendDispatchOk ==
  /\ CanSend /\ client # 0
  /\ stdinOpen[client] /\ reading[client]
  /\ LET r == sent + 1 IN
     /\ sent' = r
     /\ overlap' = (overlap \/ piRun[client] # "idle")
     /\ piRun' = [piRun EXCEPT ![client] = "busy"]
     /\ piReq' = [piReq EXCEPT ![client] = r]
     /\ piDeltas' = [piDeltas EXCEPT ![client] = 0]
     /\ running' = TRUE
     /\ cur' = [r |-> r, g |-> client]
  /\ UNCHANGED <<client, evTask, starting, ends, stale, nextGen, child, stdinOpen,
                 reading, reader, dropped, chan>>

(* AiPanel::dispatch, Err arm: write_record said Closed or Stalled.        *)
(* `self.client = None` drops the Client (Client::drop -> stop) but leaves *)
(* `_events` alive. Stalled has already killed the child (stop_child).     *)
SendDispatchErr ==
  /\ CanSend /\ client # 0
  /\ ~(stdinOpen[client] /\ reading[client])
  /\ LET r == sent + 1
         g == client
         stalled == stdinOpen[g]
     IN
     /\ sent' = r
     /\ ends' = Bump(ends, r)
     /\ cur' = [r |-> r, g |-> g]
     /\ client' = 0
     /\ dropped' = [dropped EXCEPT ![g] = TRUE]
     \* Both arms leave the child dead (Stalled: stop_child; Closed: the reader
     \* took stdin after EOF or after an over-cap record), then Client::drop joins.
     /\ stdinOpen' = [stdinOpen EXCEPT ![g] = FALSE]
     /\ child' = [child EXCEPT ![g] = "dead"]
     /\ chan' = JoinChan(chan, g)
     /\ reader' = JoinReader(g)
     \* An Exited queued inside this click wakes `_events`, which runs before
     \* the next human input (timing assumption, README).
     /\ uiBusy' = (chan'[g] # <<>> /\ evTask = g)
  /\ UNCHANGED <<evTask, running, starting, stale, overlap, nextGen, reading,
                 piRun, piReq, piDeltas>>

(* AiPanel::send with no client, or a mode switch (client_agent != agent): *)
(* shutdown_client (`_events = None`, client taken, background stop), then *)
(* running = TRUE, "Starting pi...", the login-shell task is spawned       *)
(* (`starting = Some(..)` drops any earlier one).                          *)
SendStart ==
  /\ CanSend
  /\ LET r == sent + 1
         shut == client # 0
         ev == IF Fix \/ shut THEN 0 ELSE evTask
     IN
     /\ sent' = r
     /\ dropped' = IF shut THEN [dropped EXCEPT ![client] = TRUE] ELSE dropped
     /\ evTask' = ev
     /\ chan' = Forget(evTask, ev)
     /\ client' = 0
     /\ running' = TRUE
     /\ starting' = TRUE
     /\ cur' = [r |-> r, g |-> 0]
  /\ UNCHANGED <<ends, stale, overlap, nextGen, piVars>>

(* The `starting` task resumes (update_in): running = FALSE, start_pi ->   *)
(* Client::spawn, `_events` replaced by the new client's task, dispatch Ok.*)
StartOk ==
  /\ starting /\ nextGen <= MaxGen
  /\ LET g == nextGen IN
     /\ nextGen' = nextGen + 1
     /\ child' = [child EXCEPT ![g] = "alive"]
     /\ stdinOpen' = [stdinOpen EXCEPT ![g] = TRUE]
     /\ client' = g
     /\ evTask' = g
     /\ chan' = Forget(evTask, g)
     /\ piRun' = [piRun EXCEPT ![g] = "busy"]
     /\ piReq' = [piReq EXCEPT ![g] = cur.r]
     /\ piDeltas' = [piDeltas EXCEPT ![g] = 0]
     /\ starting' = FALSE
     /\ running' = TRUE
     /\ cur' = [cur EXCEPT !.g = g]
  /\ UNCHANGED <<sent, ends, stale, overlap, reading, reader, dropped>>

(* start_pi failed (pi not installed, spawn error): the status says so.     *)
StartFail ==
  /\ starting
  /\ starting' = FALSE /\ running' = FALSE
  /\ ends' = Bump(ends, cur.r)
  /\ UNCHANGED <<client, evTask, cur, sent, stale, overlap, nextGen, dropped, chan, piVars>>

(* The Stop button (rendered only while running): AiPanel::stop, no client:*)
(* `starting = None` (the task is dropped), running = FALSE.                *)
StopWhileStarting ==
  /\ running /\ client = 0
  /\ starting' = FALSE /\ running' = FALSE
  /\ ends' = Bump(ends, cur.r)
  /\ UNCHANGED <<client, evTask, cur, sent, stale, overlap, nextGen, dropped, chan, piVars>>

(* AiPanel::stop with a client: Client::abort -> write_record. `running`   *)
(* stays TRUE: the request ends at pi's agent_settled (or its exit).       *)
StopAbort ==
  /\ running /\ client # 0
  /\ LET g == client IN
     \/ /\ ~stdinOpen[g]                                \* Closed: logged, nothing else
        /\ UNCHANGED vars
     \/ /\ stdinOpen[g] /\ ~reading[g]                   \* Stalled: stop_child
        /\ stdinOpen' = [stdinOpen EXCEPT ![g] = FALSE]
        /\ child' = IF child[g] = "alive" THEN [child EXCEPT ![g] = "dead"] ELSE child
        /\ UNCHANGED <<client, evTask, running, starting, cur, sent, ends, stale, overlap,
                       nextGen, reading, reader, dropped, piRun, piReq, piDeltas, chan>>
     \/ /\ stdinOpen[g] /\ reading[g]                    \* the abort record reaches pi
        /\ piRun' = IF piRun[g] = "busy" THEN [piRun EXCEPT ![g] = "aborting"] ELSE piRun
        /\ UNCHANGED <<client, evTask, running, starting, cur, sent, ends, stale, overlap,
                       nextGen, child, stdinOpen, reading, reader, dropped, piReq, piDeltas, chan>>

(* Recommended fix for PI-STOP-NO-ESCALATION, not in the code: a timer      *)
(* started by Stop runs shutdown_client and ends the request if pi has not  *)
(* settled. With StopEscalates = FALSE it never fires.                      *)
AbortTimeout ==
  /\ StopEscalates
  /\ running /\ client # 0 /\ piRun[client] = "aborting"
  /\ dropped' = [dropped EXCEPT ![client] = TRUE]
  /\ evTask' = 0
  /\ chan' = Forget(evTask, 0)
  /\ client' = 0
  /\ running' = FALSE
  /\ ends' = Bump(ends, cur.r)
  /\ UNCHANGED <<starting, cur, sent, stale, overlap, nextGen, piVars>>

-----------------------------------------------------------------------------
(* pi's side, as read_stdout / handle_record turn its records into events. *)
PiDelta(g) ==
  /\ child[g] = "alive" /\ piRun[g] = "busy" /\ piDeltas[g] = 0 /\ CanEmit(g)
  /\ chan' = EmitTo(g, Ev("Delta", g, piReq[g]))
  /\ piDeltas' = [piDeltas EXCEPT ![g] = 1]
  /\ UNCHANGED <<client, evTask, running, starting, cur, sent, ends, stale, overlap,
                 nextGen, child, stdinOpen, reading, reader, dropped, piRun, piReq>>

(* agent_settled -> Event::Settled (handle_record).                        *)
PiSettle(g) ==
  /\ child[g] = "alive" /\ CanEmit(g)
  /\ \/ piRun[g] = "busy"
     \/ piRun[g] = "aborting" /\ PiHonorsAbort
  /\ chan' = EmitTo(g, Ev("Settled", g, piReq[g]))
  /\ piRun' = [piRun EXCEPT ![g] = "idle"]
  /\ UNCHANGED <<client, evTask, running, starting, cur, sent, ends, stale, overlap,
                 nextGen, child, stdinOpen, reading, reader, dropped, piReq, piDeltas>>

(* response{command:"prompt", disposition:"handled"} -> PromptHandled.     *)
PiHandled(g) ==
  /\ child[g] = "alive" /\ piRun[g] = "busy" /\ CanEmit(g)
  /\ chan' = EmitTo(g, Ev("Handled", g, piReq[g]))
  /\ piRun' = [piRun EXCEPT ![g] = "idle"]
  /\ UNCHANGED <<client, evTask, running, starting, cur, sent, ends, stale, overlap,
                 nextGen, child, stdinOpen, reading, reader, dropped, piReq, piDeltas>>

PiCrash(g) ==
  /\ child[g] = "alive"
  /\ child' = [child EXCEPT ![g] = "dead"]
  /\ UNCHANGED <<client, evTask, running, starting, cur, sent, ends, stale, overlap,
                 nextGen, stdinOpen, reading, reader, dropped, piRun, piReq, piDeltas, chan>>

(* pi stops reading stdin: the next write fills the queue (Stalled).       *)
PiStopReading(g) ==
  /\ child[g] = "alive" /\ reading[g]
  /\ reading' = [reading EXCEPT ![g] = FALSE]
  /\ UNCHANGED <<client, evTask, running, starting, cur, sent, ends, stale, overlap,
                 nextGen, child, stdinOpen, reader, dropped, piRun, piReq, piDeltas, chan>>

(* read_stdout: a record over MAX_RECORD: stdin taken, stop_child,         *)
(* Event::Failed; Exited follows after the exit-status wait.               *)
Overflow(g) ==
  /\ child[g] = "alive" /\ reader[g] = "reading" /\ CanEmit(g)
  /\ chan' = EmitTo(g, Ev("Failed", g, NoReq))
  /\ stdinOpen' = [stdinOpen EXCEPT ![g] = FALSE]
  /\ child' = [child EXCEPT ![g] = "dead"]
  /\ reader' = [reader EXCEPT ![g] = "closing"]
  /\ UNCHANGED <<client, evTask, running, starting, cur, sent, ends, stale, overlap,
                 nextGen, reading, dropped, piRun, piReq, piDeltas>>

(* read_stdout's tail: EOF (or after Failed), try_wait loop, stdin taken,  *)
(* Event::Exited.                                                          *)
ReaderEOF(g) ==
  /\ child[g] = "dead" /\ reader[g] # "done" /\ CanEmit(g)
  /\ chan' = EmitTo(g, Ev("Exited", g, NoReq))
  /\ stdinOpen' = [stdinOpen EXCEPT ![g] = FALSE]
  /\ reader' = [reader EXCEPT ![g] = "done"]
  /\ UNCHANGED <<client, evTask, running, starting, cur, sent, ends, stale, overlap,
                 nextGen, child, reading, dropped, piRun, piReq, piDeltas>>

(* Client::stop for a dropped or shut-down client: stdin closed, SIGTERM,  *)
(* then SIGKILL + wait. It runs off the reader thread, so it always kills. *)
ChildReap(g) ==
  /\ dropped[g] /\ child[g] = "alive"
  /\ child' = [child EXCEPT ![g] = "dead"]
  /\ stdinOpen' = [stdinOpen EXCEPT ![g] = FALSE]
  /\ UNCHANGED <<client, evTask, running, starting, cur, sent, ends, stale, overlap,
                 nextGen, reading, reader, dropped, piRun, piReq, piDeltas, chan>>

-----------------------------------------------------------------------------
(* The `_events` task: AiPanel::on_event for the head of its channel.      *)
(* Settled, PromptHandled, Failed and Exited set running = FALSE; Failed   *)
(* and Exited also set `self.client = None`, whatever client is.           *)
EndsRequest(k) == k \in {"Settled", "Handled", "Failed", "Exited"}

Deliver ==
  /\ evTask # 0 /\ chan[evTask] # <<>>
  /\ LET g == evTask
         e == Head(chan[g])
         wrong == running /\ (e.g # cur.g \/ (e.r # NoReq /\ e.r # cur.r))
         gone == e.k \in {"Failed", "Exited"}
     IN
     /\ stale' = (stale \/ wrong)
     /\ running' = IF EndsRequest(e.k) THEN FALSE ELSE running
     /\ ends' = IF EndsRequest(e.k) /\ running THEN Bump(ends, cur.r) ELSE ends
     /\ client' = IF gone THEN 0 ELSE client
     /\ dropped' = IF gone /\ client # 0 THEN [dropped EXCEPT ![client] = TRUE] ELSE dropped
     \* `self.client = None` drops the Client here, inside this update: its
     \* stop joins the reader (the Failed reader is past its loop: always).
     /\ LET dropsLive == gone /\ client = g /\ child[g] = "dead"
            popped == [chan EXCEPT ![g] = Tail(@)]
        IN /\ chan' = IF dropsLive THEN JoinChan(popped, g) ELSE popped
           /\ reader' = IF dropsLive THEN JoinReader(g) ELSE reader
           \* `events_rx.next()` on a ready item does not yield: the loop
           \* handles the next queued event in the same poll (ai_panel.rs:331).
           /\ uiBusy' = (chan'[g] # <<>>)
  /\ UNCHANGED <<evTask, starting, cur, sent, overlap, nextGen,
                 child, stdinOpen, reading, piRun, piReq, piDeltas>>

-----------------------------------------------------------------------------
(* GPUI's foreground executor is one thread: a click, the `starting` task  *)
(* and the `_events` task never interleave inside one poll.                *)
OnUI(A) == ~uiBusy /\ A /\ UNCHANGED uiBusy
OffUI(A) == A /\ UNCHANGED uiBusy

User == OnUI(SendDispatchOk \/ SendStart \/ StopWhileStarting \/ StopAbort)
        \/ (~uiBusy /\ SendDispatchErr)
Pi(g) == PiDelta(g) \/ PiSettle(g) \/ PiHandled(g) \/ PiCrash(g) \/ PiStopReading(g)
         \/ Overflow(g) \/ ReaderEOF(g) \/ ChildReap(g)

Next == User \/ OnUI(StartOk \/ StartFail) \/ OnUI(AbortTimeout) \/ Deliver \/ \E g \in Gens : OffUI(Pi(g))

Fairness ==
  /\ WF_vars(Deliver)
  /\ WF_vars(OnUI(StartOk \/ StartFail))
  /\ WF_vars(OnUI(AbortTimeout))
  /\ \A g \in Gens : WF_vars(OffUI(PiSettle(g))) /\ WF_vars(OffUI(ReaderEOF(g)))
                     /\ WF_vars(OffUI(ChildReap(g)))

Spec == Init /\ [][Next]_vars /\ Fairness

-----------------------------------------------------------------------------
TypeOK ==
  /\ client \in 0..MaxGen /\ evTask \in 0..MaxGen
  /\ running \in BOOLEAN /\ starting \in BOOLEAN /\ uiBusy \in BOOLEAN
  /\ cur \in [r : 0..MaxReq, g : 0..MaxGen] /\ sent \in 0..MaxReq
  /\ ends \in [Reqs -> 0..3]
  /\ nextGen \in 1..(MaxGen + 1)
  /\ child \in [Gens -> {"none", "alive", "dead"}]
  /\ reader \in [Gens -> {"reading", "closing", "done"}]
  /\ piRun \in [Gens -> {"idle", "busy", "aborting"}]
  \* + 1: the join appends Exited without the room check (the real channel holds 256)
  /\ \A g \in Gens : chan[g] \in Seq(Event) /\ Len(chan[g]) <= MaxChan + 1

(* Promise: a late event of an earlier client never acts on the current    *)
(* request.                                                                *)
NoStaleEvent == ~stale

(* Promise: every request gets at most one end (answer, error or cancel).  *)
AtMostOneEnd == \A r \in Reqs : ends[r] <= 1

(* One request at a time reaches pi.                                       *)
NoOverlap == ~overlap

(* A live child always has an owner: the panel's client, or Client::stop.  *)
NoOrphanChild == \A g \in Gens : child[g] = "alive" => (g = client \/ dropped[g])

(* Promise: every request sent is eventually ended.                        *)
EveryRequestEnds == \A r \in Reqs : (sent >= r) ~> (ends[r] >= 1)

(* A dropped client's child always dies.                                   *)
DroppedChildDies == \A g \in Gens : dropped[g] ~> (child[g] # "alive")
====
