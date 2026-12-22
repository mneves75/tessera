# pi RPC and the AI panel: `PiPanel.tla`

## Promise

The AI panel runs one pi request at a time. Every request it sends ends once (Settled, Failed or
Exited). An event from a pi the panel has already let go of never changes the panel. A pi client
the panel drops shuts down its child. Stop ends a request.

## Implementation map

The configurations include historical failure modes. The current implementation
uses [AiPanel](../../../crates/tessera/src/ai_panel.rs) and
[Client](../../../crates/pi_rpc/src/lib.rs).

| State | Transitions and owners |
| --- | --- |
| `client`, `evTask`, `running`, `starting` (the last two are `AiPanel::request` in the code) | `send` starts pi or dispatches to an existing client. `start_pi` and `spawn_pi` bind a generation to its event task. A dispatch failure calls `shutdown_client`, which drops the task before taking the client. |
| `cur`, `sent`, `ends`, `stale`, `overlap` | The model counts request endings and records stale delivery and overlap. `on_event` handles settlement, failure, handled prompts and process exit. |
| `piRun`, `piReq`, `piDeltas`, `chan`, `uiBusy` | The model simulates the external peer. `read_stdout` parses events, bounds lines and reports exit. The panel drains the bounded `event_channel`. |
| `child`, `stdinOpen`, `reader`, `dropped` | The first Stop sends abort and sets a timer. Another Stop cannot extend it. Timeout triggers background shutdown. A new request or completed request cancels escalation. |

`Client::stop` closes stdin, checks for exit, sends TERM after one third of the
budget and escalates after two thirds if required. All phases use the same start
time. Helper completion disconnects a channel. A caller outside the helpers
waits only for the remaining budget, then joins finished threads. A callback
dropping its own client skips the wait. The model abstracts the wait and
does not prove a bound on operating system scheduling or child reaping.

Wrappers: `OnUI(A)` runs an action only while the events loop is not holding the UI thread.
`OffUI` runs actions on pi's side and the reader thread.

## Abstracted, and why

- Request contents, deltas and text are abstracted away. Only how many and which generation
  matter to the properties.
- Real time: 500 ms on drop and 300 ms in panel shutdown, SIGTERM then SIGKILL. A process either exits within the join or,
  with `LateExit`, a grandchild keeps the stdout pipe open and the reader outlives the join.
- Timing assumption: a task woken inside a click handler runs before the next human input
  (`uiBusy` set in `SendDispatchErr`).
- **Not modeled:**
  - pi's grandchildren themselves (pi_rpc kills only the pid, not a group);
  - quit (also calls `shutdown_client`);
  - login-shell PATH capture.

## Commands and results

```
everystate -workers auto -json -config <cfg> PiPanel.tla      # everystate 0.4.13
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
