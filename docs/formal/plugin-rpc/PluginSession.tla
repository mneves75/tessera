---- MODULE PluginSession ----
(***************************************************************************)
(* One plugin slot over its runs (generations): Tessera's requests to the  *)
(* plugin (plugin_rpc Plugin::request, kill, read_stdout), the plugin's    *)
(* host calls to Tessera (plugins.rs handle, host_call, open_file), the    *)
(* handshake window (Run::Starting) and the openFile prompt with its hold. *)
(* The process group is PluginGroup.tla's: here a dead plugin's output     *)
(* closes.                                                                 *)
(***************************************************************************)
EXTENDS Naturals, Sequences, FiniteSets

CONSTANTS
  MaxGen,       \* generations next_run() hands out (Enable, Disable, Enable ...)
  MaxCalls,     \* host calls one run makes
  SyncPlugin,   \* the plugin waits for each host call's reply before it answers anything
  CanCrash,     \* the plugin may die by itself
  SlowPlugin,   \* the plugin may miss a deadline it could have met
  Fix,          \* recommended fix: a host call to a run that is not Running gets an error reply
  CheckCurrent  \* open_file's "a run that stopped gets nothing" checks (TRUE in the code)

Gens == 1..MaxGen
Calls == 1..MaxCalls
Reqs == {"hello", "cmd"}

VARIABLES
  gen, run,       \* Slot.generation and Slot.run (plugins.rs:167-182)
  proc,           \* proc[g]: "none" | "alive" | "dead"
  stdinOpen,      \* Shared::stdin is Some
  killed,         \* Shared::killed is Some
  done,           \* read_stdout finished (pending drained, Exited sent)
  shut,           \* Plugin::shutdown was called (stdin closed; killed after the grace)
  started,        \* the start task ran started_or_failed
  reqSt,          \* reqSt[g][r]: "idle" | "inserted" | "sent" | "over" (Plugin::request)
  pend,           \* r is in Shared::pending
  shot,           \* r's oneshot: "none" | "ok" | "err"
  out,            \* what the caller of request() got: "none" | "ok" | "err"
  res,            \* how many results the caller got
  callSt,         \* callSt[g][c]: "none" | "issued" | "dropped" | "prompt" | "opening" | "orphan" | "replied"
  kind,           \* kind[g][c]: "plain" | "open"
  replies,        \* replies[g][c]: Plugin::respond calls for this host call
  prompting,      \* Plugins::prompting contains the run
  held,           \* the requests the run's Hold pauses ({} = no hold)
  events,         \* the UI's event channel (Event::Call, Event::Exited), FIFO
  badGrant        \* history: a grant reached a run that was not current

vars == <<gen, run, proc, stdinOpen, killed, done, shut, started, reqSt, pend, shot, out,
          res, callSt, kind, replies, prompting, held, events, badGrant>>
reqVars == <<reqSt, pend, shot, out, res>>
callVars == <<callSt, kind, replies, prompting, held>>
procVars == <<proc, stdinOpen, killed, done, shut>>

Init ==
  /\ gen = 0 /\ run = "Stopped"
  /\ proc = [g \in Gens |-> "none"] /\ stdinOpen = [g \in Gens |-> FALSE]
  /\ killed = [g \in Gens |-> FALSE] /\ done = [g \in Gens |-> FALSE]
  /\ shut = [g \in Gens |-> FALSE] /\ started = [g \in Gens |-> FALSE]
  /\ reqSt = [g \in Gens |-> [r \in Reqs |-> "idle"]]
  /\ pend = [g \in Gens |-> [r \in Reqs |-> FALSE]]
  /\ shot = [g \in Gens |-> [r \in Reqs |-> "none"]]
  /\ out = [g \in Gens |-> [r \in Reqs |-> "none"]]
  /\ res = [g \in Gens |-> [r \in Reqs |-> 0]]
  /\ callSt = [g \in Gens |-> [c \in Calls |-> "none"]]
  /\ kind = [g \in Gens |-> [c \in Calls |-> "plain"]]
  /\ replies = [g \in Gens |-> [c \in Calls |-> 0]]
  /\ prompting = [g \in Gens |-> FALSE] /\ held = [g \in Gens |-> {}]
  /\ events = <<>> /\ badGrant = FALSE

Current(g) == gen = g /\ run = "Running"     \* Plugins::running(folder, g) is Some
Waiting(g) == SyncPlugin /\ \E c \in Calls : callSt[g][c] \in {"issued", "dropped", "prompt", "opening", "orphan"}
(* Timing assumption: a call in flight (issued, opening) is handled in    *)
(* milliseconds, far inside the 5 s deadline; only a call that will never *)
(* be answered starves a waiting plugin into its deadline.                *)
Stuck(g) == SyncPlugin /\ \E c \in Calls : callSt[g][c] \in {"dropped", "orphan"}
Inc(n) == IF n < 2 THEN n + 1 ELSE n
(* Shared::kill and read_stdout's tail: stdin taken first, then every      *)
(* pending request answered with an error.                                 *)
Drained(g) == [pend EXCEPT ![g] = [r \in Reqs |-> FALSE]]
DrainShot(g) == [shot EXCEPT ![g] = [r \in Reqs |-> IF pend[g][r] THEN "err" ELSE shot[g][r]]]

-----------------------------------------------------------------------------
(* plugins.rs start (:905-908): generation = next_run(), Run::Starting;    *)
(* the background task spawns the plugin (Plugin::start).                  *)
Enable ==
  /\ run \in {"Stopped", "Failed"} /\ gen < MaxGen
  /\ LET g == gen + 1 IN
     /\ gen' = g /\ run' = "Starting"
     /\ proc' = [proc EXCEPT ![g] = "alive"]
     /\ stdinOpen' = [stdinOpen EXCEPT ![g] = TRUE]
  /\ UNCHANGED <<killed, done, shut, started, reqVars, callVars, events, badGrant>>

(* plugins.rs disable (:2235-2280): generation bumped, Run::Stopped; a     *)
(* Running plugin is shut down in the background. A Starting one is left  *)
(* to its start task, whose started_or_failed sees an old generation.     *)
Disable ==
  /\ run \in {"Starting", "Running"} /\ gen < MaxGen
  /\ gen' = gen + 1 /\ run' = "Stopped"
  /\ IF run = "Running"
       THEN /\ shut' = [shut EXCEPT ![gen] = TRUE]
            /\ stdinOpen' = [stdinOpen EXCEPT ![gen] = FALSE]
       ELSE UNCHANGED <<shut, stdinOpen>>
  /\ UNCHANGED <<proc, killed, done, started, reqVars, callVars, events, badGrant>>

-----------------------------------------------------------------------------
(* Plugin::request (client.rs:339-359), step 1: insert into pending.       *)
(* `hello` is the start task's (initialize, getName, getFuncsArray as one);*)
(* `cmd` is a runCommand or messageProc of a Running run.                  *)
Insert(g, r) ==
  /\ reqSt[g][r] = "idle"
  /\ IF r = "hello" THEN proc[g] # "none" ELSE Current(g) /\ reqSt[g]["hello"] = "over"
  /\ reqSt' = [reqSt EXCEPT ![g][r] = "inserted"]
  /\ pend' = [pend EXCEPT ![g][r] = TRUE]
  /\ UNCHANGED <<gen, run, procVars, started, shot, out, res, callVars, events, badGrant>>

(* Step 2: Shared::send -> queue. Closed: removed from pending, the caller *)
(* gets the error (`sent?`), whatever the oneshot holds.                   *)
Send(g, r) ==
  /\ reqSt[g][r] = "inserted"
  /\ IF stdinOpen[g]
       THEN /\ reqSt' = [reqSt EXCEPT ![g][r] = "sent"]
            /\ UNCHANGED <<pend, out, res>>
       ELSE /\ reqSt' = [reqSt EXCEPT ![g][r] = "over"]
            /\ pend' = [pend EXCEPT ![g][r] = FALSE]
            /\ out' = [out EXCEPT ![g][r] = "err"]
            /\ res' = [res EXCEPT ![g][r] = Inc(@)]
  /\ UNCHANGED <<gen, run, procVars, started, shot, callVars, events, badGrant>>

(* The caller's `answered.await`.                                          *)
Await(g, r) ==
  /\ reqSt[g][r] = "sent" /\ shot[g][r] # "none"
  /\ reqSt' = [reqSt EXCEPT ![g][r] = "over"]
  /\ out' = [out EXCEPT ![g][r] = shot[g][r]]
  /\ res' = [res EXCEPT ![g][r] = Inc(@)]
  /\ UNCHANGED <<gen, run, procVars, started, pend, shot, callVars, events, badGrant>>

(* The plugin answers; client.rs handle removes it from pending.           *)
PluginAnswer(g, r) ==
  /\ proc[g] = "alive" /\ reqSt[g][r] = "sent" /\ pend[g][r] /\ ~Waiting(g)
  /\ pend' = [pend EXCEPT ![g][r] = FALSE]
  /\ shot' = [shot EXCEPT ![g][r] = "ok"]
  /\ UNCHANGED <<gen, run, procVars, started, reqSt, out, res, callVars, events, badGrant>>

KillBody(g) ==
  /\ killed' = [killed EXCEPT ![g] = TRUE]
  /\ proc' = [proc EXCEPT ![g] = IF @ = "alive" THEN "dead" ELSE @]
  /\ stdinOpen' = [stdinOpen EXCEPT ![g] = FALSE]
  /\ pend' = Drained(g) /\ shot' = DrainShot(g)

(* watch (client.rs:544-567): a pending request past its deadline, unless *)
(* the open Hold pauses it, kills the plugin (Shared::kill).               *)
Deadline(g, r) ==
  /\ pend[g][r] /\ r \notin held[g] /\ ~killed[g] /\ proc[g] = "alive"
  /\ SlowPlugin \/ Stuck(g)
  /\ KillBody(g)
  /\ UNCHANGED <<gen, run, done, shut, started, reqSt, out, res, callVars, events, badGrant>>

(* Plugin::shutdown's grace passed with the plugin running: Shared::kill.  *)
ShutdownKill(g) ==
  /\ shut[g] /\ proc[g] = "alive" /\ ~killed[g]
  /\ KillBody(g)
  /\ UNCHANGED <<gen, run, done, shut, started, reqSt, out, res, callVars, events, badGrant>>

PluginCrash(g) ==
  /\ CanCrash /\ proc[g] = "alive"
  /\ proc' = [proc EXCEPT ![g] = "dead"]
  /\ UNCHANGED <<gen, run, stdinOpen, killed, done, shut, started, reqVars, callVars, events, badGrant>>

(* A plugin exits when its stdin closes (it may also ignore it: then the   *)
(* shutdown grace kills it).                                               *)
PluginEOF(g) ==
  /\ proc[g] = "alive" /\ ~stdinOpen[g]
  /\ proc' = [proc EXCEPT ![g] = "dead"]
  /\ UNCHANGED <<gen, run, stdinOpen, killed, done, shut, started, reqVars, callVars, events, badGrant>>

(* read_stdout's tail (client.rs:598-622): stdin taken, pending drained    *)
(* (Closed), done, on_exit -> Event::Exited.                               *)
ReaderTail(g) ==
  /\ proc[g] = "dead" /\ ~done[g]
  /\ done' = [done EXCEPT ![g] = TRUE]
  /\ stdinOpen' = [stdinOpen EXCEPT ![g] = FALSE]
  /\ pend' = Drained(g) /\ shot' = DrainShot(g)
  /\ events' = Append(events, [k |-> "Exited", g |-> g, c |-> 0])
  /\ UNCHANGED <<gen, run, proc, killed, shut, started, reqSt, out, res, callVars, badGrant>>

(* The start task after hello: started_or_failed (plugins.rs:983-1018).    *)
(* An old generation returns and drops the Plugin (Drop -> shutdown); so   *)
(* does an error (`hello(..).await?` drops it inside the task).            *)
HelloDone(g) ==
  /\ out[g]["hello"] # "none" /\ ~started[g]
  /\ started' = [started EXCEPT ![g] = TRUE]
  /\ LET keep == gen = g /\ out[g]["hello"] = "ok" IN
     /\ run' = IF gen = g THEN (IF out[g]["hello"] = "ok" THEN "Running" ELSE "Failed") ELSE run
     /\ shut' = IF keep THEN shut ELSE [shut EXCEPT ![g] = TRUE]
     /\ stdinOpen' = IF keep THEN stdinOpen ELSE [stdinOpen EXCEPT ![g] = FALSE]
  /\ UNCHANGED <<gen, proc, killed, done, reqVars, callVars, events, badGrant>>

-----------------------------------------------------------------------------
(* The plugin makes host call c: client.rs handle -> on_call ->            *)
(* Event::Call {generation} on the UI channel (plugins.rs:953-962).        *)
Issue(g, c) ==
  /\ proc[g] = "alive" /\ stdinOpen[g] /\ callSt[g][c] = "none"
  /\ IF c = 1 THEN TRUE ELSE callSt[g][c - 1] # "none"
  /\ \E k \in {"plain", "open"} :
       /\ kind' = [kind EXCEPT ![g][c] = k]
       /\ callSt' = [callSt EXCEPT ![g][c] = "issued"]
  /\ events' = Append(events, [k |-> "Call", g |-> g, c |-> c])
  /\ UNCHANGED <<gen, run, procVars, started, reqVars, replies, prompting, held, badGrant>>

Reply(g, c) == /\ callSt' = [callSt EXCEPT ![g][c] = "replied"]
               /\ replies' = [replies EXCEPT ![g][c] = Inc(@)]

(* The event consumer (plugins.rs:509) runs handle (plugins.rs:1170-1220). *)
Handle ==
  /\ events # <<>>
  /\ LET e == Head(events) IN
     /\ events' = Tail(events)
     /\ IF e.k = "Exited"
          THEN \* counted only for the current, Running generation
               /\ run' = IF Current(e.g) THEN "Failed" ELSE run
               /\ UNCHANGED <<callVars>>
        ELSE IF ~Current(e.g)
          THEN \* `running()` is None: code returns with no reply (:1198-1203)
               /\ IF Fix THEN Reply(e.g, e.c)
                  ELSE /\ callSt' = [callSt EXCEPT ![e.g][e.c] = "dropped"]
                       /\ UNCHANGED replies
               /\ UNCHANGED <<run, kind, prompting, held>>
        ELSE IF kind[e.g][e.c] = "plain" \/ prompting[e.g]
          THEN \* host_call answers; open_file refuses while a prompt is open (:1375)
               /\ Reply(e.g, e.c)
               /\ UNCHANGED <<run, kind, prompting, held>>
        ELSE \* open_file: prompt shown, prompting, plugin.hold() over the pending requests
             /\ callSt' = [callSt EXCEPT ![e.g][e.c] = "prompt"]
             /\ prompting' = [prompting EXCEPT ![e.g] = TRUE]
             /\ held' = [held EXCEPT ![e.g] = {r \in Reqs : pend[e.g][r]}]
             /\ UNCHANGED <<run, kind, replies>>
  /\ UNCHANGED <<gen, procVars, started, reqVars, badGrant>>

(* The prompt ends: an answer or prompt_max (plugins.rs:1458-1502). Hold   *)
(* dropped, prompting removed; Cancel/Deny/timeout reply; Allow goes on if *)
(* the run is still current, else nothing is sent (the run is stopping).   *)
PromptEnd(g, c) ==
  /\ callSt[g][c] = "prompt"
  /\ prompting' = [prompting EXCEPT ![g] = FALSE]
  /\ held' = [held EXCEPT ![g] = {}]
  /\ \E a \in {"allow", "refuse"} :
       IF a = "refuse" THEN Reply(g, c)
       ELSE IF ~CheckCurrent \/ Current(g)
         THEN callSt' = [callSt EXCEPT ![g][c] = "opening"] /\ UNCHANGED replies
         ELSE callSt' = [callSt EXCEPT ![g][c] = "orphan"] /\ UNCHANGED replies
  /\ UNCHANGED <<gen, run, procVars, started, reqVars, kind, events, badGrant>>

(* Zed's open completes (:1575-1700): granted only if the run is live      *)
(* (`live`, :1577 and :1626); a stopped run gets no grant.                 *)
OpenDone(g, c) ==
  /\ callSt[g][c] = "opening"
  /\ IF ~CheckCurrent \/ Current(g)
       THEN /\ Reply(g, c)
            /\ badGrant' = (badGrant \/ ~Current(g))
       ELSE /\ callSt' = [callSt EXCEPT ![g][c] = "orphan"]
            /\ UNCHANGED <<replies, badGrant>>
  /\ UNCHANGED <<gen, run, procVars, started, reqVars, kind, prompting, held, events>>

-----------------------------------------------------------------------------
Next ==
  \/ Enable \/ Disable \/ Handle
  \/ \E g \in Gens :
       \/ ShutdownKill(g) \/ PluginCrash(g) \/ PluginEOF(g) \/ ReaderTail(g) \/ HelloDone(g)
       \/ \E r \in Reqs : Insert(g, r) \/ Send(g, r) \/ Await(g, r) \/ PluginAnswer(g, r) \/ Deadline(g, r)
       \/ \E c \in Calls : Issue(g, c) \/ PromptEnd(g, c) \/ OpenDone(g, c)

Fairness ==
  /\ WF_vars(Handle)
  /\ \A g \in Gens :
       /\ WF_vars(ShutdownKill(g)) /\ WF_vars(ReaderTail(g)) /\ WF_vars(HelloDone(g))
       /\ \A r \in Reqs : WF_vars(Send(g, r)) /\ WF_vars(Await(g, r))
                          /\ WF_vars(PluginAnswer(g, r)) /\ WF_vars(Deadline(g, r))
       /\ \A c \in Calls : WF_vars(PromptEnd(g, c)) /\ WF_vars(OpenDone(g, c))
  /\ \A g \in Gens : WF_vars(Insert(g, "hello"))

Spec == Init /\ [][Next]_vars /\ Fairness

-----------------------------------------------------------------------------
TypeOK ==
  /\ gen \in 0..MaxGen /\ run \in {"Stopped", "Starting", "Running", "Failed"}
  /\ proc \in [Gens -> {"none", "alive", "dead"}]
  /\ reqSt \in [Gens -> [Reqs -> {"idle", "inserted", "sent", "over"}]]
  /\ shot \in [Gens -> [Reqs -> {"none", "ok", "err"}]]
  /\ callSt \in [Gens -> [Calls -> {"none", "issued", "dropped", "prompt", "opening", "orphan", "replied"}]]
  /\ Len(events) <= MaxGen * (MaxCalls + 1)

(* Promise (client.rs:338): every request has exactly one result.          *)
AtMostOneResult == \A g \in Gens, r \in Reqs : res[g][r] <= 1
EveryRequestResolves == \A g \in Gens, r \in Reqs : (reqSt[g][r] # "idle") ~> (res[g][r] = 1)

(* Every host call is answered at most once, and, while its run lives, once.*)
AtMostOneReply == \A g \in Gens, c \in Calls : replies[g][c] <= 1
EveryCallAnswered ==
  \A g \in Gens, c \in Calls : (callSt[g][c] = "issued") ~> (callSt[g][c] = "replied" \/ proc[g] = "dead")

(* One prompt per run at a time (plugins.rs:1375).                         *)
OnePrompt == \A g \in Gens : Cardinality({c \in Calls : callSt[g][c] = "prompt"}) <= 1

(* Decision 4: a run that stopped while its prompt was open gets nothing.  *)
NoGrantToStoppedRun == ~badGrant

(* A plugin that answers everything finishes its handshake (or is replaced).*)
StartCompletes == \A g \in Gens : (gen = g /\ run = "Starting") ~> (gen # g \/ run = "Running")
====
