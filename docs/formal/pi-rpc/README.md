# pi RPC and the AI panel: `PiPanel.tla`

## Promise

The AI panel runs one pi request at a time. Every request it sends ends once (Settled, Failed or
Exited). An event from a pi the panel has already let go of never changes the panel. A pi client
the panel drops takes its child with it (pi_rpc `Client::drop`, lib.rs:666-672). Stop ends a
request.

## State

| Variable | Code | Values |
|---|---|---|
| `client` | `AiPanel.client` (ai_panel.rs:59-84) | 0 (None) or a generation |
| `evTask` | `AiPanel._events`, the events loop task (ai_panel.rs:330-331) | 0 or the generation whose channel it drains |
| `running`, `starting` | `AiPanel.running`; the "Starting pi…" task (ai_panel.rs:255-288) | bool |
| `cur` | the request the panel shows, `[r, g]` | request number, generation |
| `sent`, `ends` | requests sent; `ends[r]` = end events the panel acted on for request r | Nat |
| `stale`, `overlap` | history flags for NoStaleEvent and NoOverlap | bool |
| `child`, `stdinOpen`, `reader`, `dropped` | per generation: the pi process, `Client` stdin, `read_stdout` (lib.rs:745-799), Client dropped | |
| `piRun`, `piReq`, `piDeltas` | pi's side: working on a request, which one, deltas sent | |
| `chan` | per generation, the event channel (`event_channel`, ai_panel.rs:531-543), bounded by `MaxChan` | Seq |
| `uiBusy` | the events loop holds the UI thread (it drains every ready event without yielding) | bool |

## Transitions

| Action | Rust | file:line |
|---|---|---|
| `SendDispatchOk` | `send` with a client, then `dispatch` Ok: `running = true` | ai_panel.rs:248-251, :302-311 |
| `SendDispatchErr` | `dispatch` Err: `client = None`, `_events` left in place | ai_panel.rs:313-316 |
| `SendStart` | `send` with no client: "Starting pi…", the start task spawned | ai_panel.rs:255-288 |
| `StartOk` / `StartFail` | the start task's `update_in`: `running = false`, `start_pi`, `dispatch` | ai_panel.rs:273-286, `start_pi` :321-341 (`_events` at :330) |
| `StopWhileStarting` | Stop pressed with a start in flight | ai_panel.rs:492-506 |
| `StopAbort` | `stop`: sends `abort` (pi_rpc `write_record` lib.rs:456-471); its Closed/Stalled branches | ai_panel.rs:492-506 |
| `AbortTimeout` | the fix only (`StopEscalates`): a timer after Stop calls `shutdown_client` | (new) `shutdown_client` ai_panel.rs:477-490 |
| `PiDelta`, `PiSettle`, `PiHandled`, `PiCrash`, `PiStopReading` | pi itself (a settled `abort` only if `PiHonorsAbort`) | pi's side, outside Tessera |
| `Overflow` | `read_stdout` line cap: Failed, reader closing | lib.rs:769-776 |
| `ReaderEOF` | `read_stdout` sees EOF, waits for exit, takes stdin, sends Exited | lib.rs:786-798 |
| `ChildReap` | the child exits and is reaped | lib.rs:786-794 |
| `Deliver` | the events loop calls `on_event`: Settled :384, Failed :398-402 and Exited :403-412 set `client = None` and drop the Client; the drop runs `stop` and joins the reader (`JoinChan`) | ai_panel.rs:384-412, lib.rs:601-649 |
| `JoinsReader` / `JoinChan` | `Client::drop` → `stop(500 ms)` SIGTERM :615-621, SIGKILL :623-629, the join :633-647; a reader a grandchild keeps open (`LateExit`) is not joined | lib.rs:595-596, :633-647 |

Wrappers: `OnUI(A)` runs an action only while the events loop is not holding the UI thread.
`OffUI` runs actions on pi's side and the reader thread.

## Abstracted, and why

- Request contents, deltas and text are abstracted away. Only how many and which generation
  matter to the properties.
- Real time: 500 ms in `stop`, SIGTERM then SIGKILL. A process either exits within the join or,
  with `LateExit`, a grandchild keeps the stdout pipe open and the reader outlives the join (the
  case lib.rs:595-596 documents).
- Timing assumption: a task woken inside a click handler runs before the next human input
  (`uiBusy` set in `SendDispatchErr`).
- **Not modeled:**
  - pi's grandchildren themselves (pi_rpc kills only the pid, not a group);
  - quit (`Quit`, ai_panel.rs:127-139, is a `shutdown_client`);
  - login-shell PATH capture.

## Commands and results

```
everystate -workers auto -json -config <cfg> PiPanel.tla      # everystate 0.4.1
```

| cfg | Checks | Expected | Exit | generated / distinct | depth / trace |
|---|---|---|---|---|---|
| PiPanel.cfg | TypeOK NoOverlap NoOrphanChild, DroppedChildDies | 0 | 0 | 72237 / 19927 | 22 |
| PiPanelStale.cfg (finding PI-STALE-EXITED) | NoStaleEvent AtMostOneEnd | 12 | 12 NoStaleEvent | 1769 / 847 | trace 10 |
| PiPanelStaleJoined.cfg (no late Exited) | all invariants | 0 | 0 | 71081 / 19403 | 22 |
| PiPanelFixed.cfg (`Fix`: `_events = None` in send) | all invariants, EveryRequestEnds DroppedChildDies | 0 | 0 | 70773 / 19275 | 22 |
| PiPanelStopHang.cfg (finding PI-STOP-NO-ESCALATION) | EveryRequestEnds | 13 | 13 | 70251 / 19275 | trace 5 |
| PiPanelStopFixed.cfg (`StopEscalates`) | all | 0 | 0 | 145190 / 34039 | 22 |
| PiPanelNoGuard.cfg (negative: Send while running) | NoOverlap | 12 | 12 NoOverlap | 12 / 10 | trace 4 |

Constants: MaxGen = 2, MaxReq = 3, MaxChan = 2. See ../FINDINGS-rpc.md.
