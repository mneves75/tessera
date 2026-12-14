# Plugin RPC: `PluginGroup.tla` and `PluginSession.tla`

Two models of one machine, split where the state is independent: the plugin's **process group**
under stop and kill, and the **session** (requests, host calls, handshake, openFile prompt) of a
plugin slot over its runs. Model only: `crates/plugin_rpc/src/client.rs` and `folder.rs` were not
edited.

## Promises

- ADR 0020:69-72, spec 10-plugins.md:84-88. A stop or a kill takes every child of the plugin
  with it, the kill repeated every 10 ms until the group is empty. A plugin that closes its
  output is killed after 2 s.
- client.rs:338. Every request gets exactly one result.
- Every host call gets at most one reply, and while its run lives, exactly one.
- plugins.rs:1375 and :1493-1502, :1577, :1626. One openFile prompt per run, and a run that
  stopped while its prompt was open is granted nothing.

## PluginGroup: state

| Variable | Code | Values |
|---|---|---|
| `leader` | the plugin process (`Child`) | "run" / "zombie" (exited, unreaped) / "reaped" (`try_wait` returned Some) |
| `member` | a child the plugin forked into its group (`setpgroup`, spawn.rs:175-177) | "none" / "run" / "dead" |
| `holdsOut` | the member inherited stdout | bool |
| `missed` | a group kill raced a fork and missed the member | bool |
| `stdinOpen`, `killed`, `stopping` | `Shared::stdin`, `Shared::killed`, a shutdown began | bool |
| `shut` | `Plugin::shutdown`'s grace poll | "idle" / "polling" / "returned" |
| `groupGone` | `kill_group_again` stopped repeating | bool |
| `eof`, `done` | `read_stdout` saw EOF; its tail finished | bool |
| `killAfterReap` | history: a group kill was sent after the leader was reaped | bool |

## PluginGroup: transitions

| Action | Rust | file:line |
|---|---|---|
| `Fork` | the plugin forks a member (with or without stdout) | spawn.rs:175-177 (group) |
| `LeaderExit` | the plugin exits by itself (EOF on stdin, crash) | — |
| `Kill` / `KillBody` | `Shared::kill`: `try_wait` (reaps a zombie) at :196, group kill only if still running at :200, stdin taken :207, pending drained :208-210 | client.rs:185-211, spawn.rs:36-59, :65-71, :74-84 |
| `ShutdownBegin` | `Plugin::shutdown`: stdin closed | client.rs:447-458 |
| `ShutdownPoll` | `try_wait` until the grace ends; returns when reaped | client.rs:451-453 |
| `ShutdownTimeout` | the grace passed: `kill` | client.rs:456 |
| `WatchRepeat` | `watch`'s 10 ms tick: `kill_group_again` until the group is empty | client.rs:220-229, :544-567 (:561-564) |
| `ReaderEOF` | `read_stdout` reads EOF (every holder of stdout gone) | client.rs:569-598 |
| `ReaderTail` | tail: `try_wait` :603, stdin taken :614, drain :615-617, done :618, `on_exit` :619 | client.rs:598-623 |
| `ReaderTailKill` | the 2 s kill after a closed output | client.rs:606-607 |
| `MemberExit` | the member ends by itself (not fair) | — |
| `GroupKill` (`Missable`) | `kill_group` = `killpg`; with `MayMiss` it may miss a member being forked while the leader runs | spawn.rs:65-71 |

## PluginSession: state

| Variable | Code |
|---|---|
| `gen`, `run` | `Slot.generation`, `Slot.run` (plugins.rs:167-182), next_run :189 |
| `proc`, `stdinOpen`, `killed`, `done`, `shut` | per generation: process alive/dead, `Shared::stdin`, `Shared::killed`, reader done, shutdown called |
| `reqSt`, `pend`, `shot`, `out`, `res` | per request (`hello` = initialize/getName/getFuncsArray; `cmd` = runCommand): `Plugin::request` progress, `Shared::pending`, the oneshot, the caller's result, results counted |
| `callSt`, `kind`, `replies` | per host call: issued / dropped / prompt / opening / orphan / replied; plain or openFile; `Plugin::respond` count |
| `prompting`, `held` | `Plugins.prompting` (plugins.rs:256); the `Hold`'s paused requests (client.rs:429-439) |
| `events` | the UI event channel (`Event::Call`, `Event::Exited`), FIFO, drained by plugins.rs:507-511 |
| `badGrant` | history: a grant reached a run that was not current |

## PluginSession: transitions

| Action | Rust | file:line |
|---|---|---|
| `Enable` | `start`: `generation = next_run()`, `Run::Starting`, spawn | plugins.rs:862-981 (:905-912) |
| `Disable` | `disable`: `next_run()`, `Run::Stopped`; a Running plugin gets `shutdown(SHUTDOWN_GRACE)` | plugins.rs:2235-2278 (:2251-2256, :2270-2273) |
| `Insert`, `Send`, `Await` | `Plugin::request`: insert :348, send :350 (removed on failure :352), the answer awaited | client.rs:339-359 |
| `PluginAnswer` | the plugin's response; `handle` removes it from pending | client.rs:339-359 |
| `Deadline` | `watch`: a pending request past its deadline, not paused by a Hold, kills the plugin | client.rs:544-567, Hold :429-439 |
| `ShutdownKill` | the grace passed: `Shared::kill` | client.rs:447-458 |
| `PluginCrash`, `PluginEOF` | the plugin dies by itself, or on stdin EOF | — |
| `ReaderTail` | stdin taken, pending drained (Closed), `on_exit` → `Event::Exited` | client.rs:598-623 |
| `HelloDone` | `started_or_failed`: an old generation returns (the Plugin drops → shutdown); Ok → Running, Err → Failed | plugins.rs:983-1018 (:994-996), hello :974, client.rs:362-390 |
| `Issue` | the plugin's host call → `on_call` → `Event::Call {generation}` | plugins.rs:953-962 |
| `Handle` | `handle`: Exited counts only for the current Running generation (:1177-1190); a Call with no `running()` returns with **no reply** (:1198-1203); else `host_call` | plugins.rs:1170-1220, `running` :377-384 |
| `Handle` (open) | `open_file`: refused while prompting (:1375-1376); prompt, `prompting.insert` :1429, `hold` :1454 | plugins.rs:1358-1457 |
| `PromptEnd` | answer or `prompt_max` timeout: `drop(hold)` :1468, `prompting.remove` :1470; refuse → reply; allow → only if current (:1493-1502) | plugins.rs:1458-1502 |
| `OpenDone` | grant only while `live` (:1577, :1625-1638); respond :1700 | plugins.rs:1575-1700 |

## Abstracted, and why

- PluginGroup has one member. More members add nothing new: each is killed or missed the same
  way.
- PluginSession treats a dead plugin's output as closing; the group's own problem is
  PluginGroup's.
- Time:
  - 5 s handshake deadline, 10 ms watch tick, 100 ms `SHUTDOWN_GRACE` (plugins.rs:132), 2 s
    closed-output kill. These become fair actions.
  - Timing assumption: a host call in flight is handled far inside its request's 5 s deadline.
    Only a call that will never be answered (`dropped`, `orphan`) starves a plugin that waits
    on it (`Stuck`).
  - `SlowPlugin` lets a deadline fire anyway.
- `hello`'s three requests are folded into one request: they share the same path.
- **Not modeled:**
  - `setsid` escapes from the group;
  - quit's sequential shutdowns (plugins.rs:572-608, see PLUGIN-QUIT, code-read only);
  - `messages` / `ended` bookkeeping;
  - the `calls` counter.

## Commands and results

```
everystate -workers auto -json -config <cfg> PluginGroup.tla      # everystate 0.4.12
everystate -workers auto -json -config <cfg> PluginSession.tla
```

| cfg | Expected | Exit | generated / distinct | depth / trace |
|---|---|---|---|---|
| PluginGroup.cfg (leader stays, no fork race) | 0 | 0 | 101 / 52 | 8 |
| PluginGroupExit.cfg (finding PLUGIN-GROUP a, StopTakesGroup) | 13 | 13 | 327 / 145 | trace 9 |
| PluginGroupExitEnds.cfg (PLUGIN-GROUP a, StopEnds) | 13 | 13 | 327 / 145 | trace 7 |
| PluginGroupMiss.cfg (PLUGIN-GROUP b, fork race) | 13 | 13 | 198 / 99 | trace 8 |
| PluginGroupFixed.cfg (peek, group-kill until reaped) | 0 | 0 | 276 / 97 | 7 |
| PluginGroupNoRepeat.cfg (negative: no 10 ms repeat) | 13 | 13 | 110 / 64 | trace 3 |
| PluginSession.cfg (MaxGen 2, MaxCalls 1, crash + slow) | 0 | 0 | 172586 / 61454 | 33 |
| PluginSessionHandshake.cfg (finding PLUGIN-HANDSHAKE, EveryCallAnswered) | 13 | 13 | 1138 / 582 | trace 13 |
| PluginSessionHandshakeSync.cfg (PLUGIN-HANDSHAKE, StartCompletes) | 13 | 13 | 4235 / 2016 | trace 10 |
| PluginSessionFixed.cfg (Fix, sync plugin) | 0 | 0 | 935 / 462 | 18 |
| PluginSessionFixedFull.cfg (Fix, sync + crash + slow) | 0 | 0 | 121760 / 42076 | 33 |
| PluginSessionNoCheck.cfg (negative: no current/live check) | 12 | 12 NoGrantToStoppedRun | 2111 / 1155 | trace 12 |

Constants were shrunk after the first PluginSession run (MaxGen 3, MaxCalls 2) was killed by the
host for low memory before it finished. The numbers above are for MaxGen = 2 and MaxCalls = 1.
That bound covers one stale generation and one host call per run. Two calls per run (a second
call while a prompt is open) were not enumerated.
