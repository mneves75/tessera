# Findings: the process, RPC and timer state machines

Checked exhaustively with everystate 0.4.1 over finite constants. Every counterexample was read
against the code. The models, commands and state counts are in the `pi-rpc/`, `plugin-rpc/`,
`text-filter/` and `app-position/` READMEs. Line numbers are at `572deb31` (v0.5.0).

Classes: real (breaks a promise), artifact (model fixed), accepted (allowed by a spec or ADR).

Out of scope:

- **Find in Files:** it has no cancel path and makes no concurrency promise.
- **Run:** ADR 0019 accepts leaving the child running at quit.

## Results

| Machine | Positive cfgs (exit 0, distinct states) | Findings and negative controls (exit) |
|---|---|---|
| pi-rpc `PiPanel` | PiPanel 19927, StaleJoined 19403, Fixed 19275, StopFixed 34039 | Stale 12, StopHang 13; **NoGuard 12** |
| plugin-rpc `PluginGroup` | PluginGroup 52, Fixed 97 | Exit 13, ExitEnds 13, Miss 13; **NoRepeat 13** |
| plugin-rpc `PluginSession` | PluginSession 61454, Fixed 462, FixedFull 42076 | Handshake 13, HandshakeSync 13; **NoCheck 12** |
| text-filter `TextFilter` | TextFilter 61244 | Fork 12; **NoGuard 12**, **NoDeadline 13** |
| app-position `AppPosition` | AppPosition 856, Fixed 700 | Zoom 12, OpenZoomed 12 (at Init); **DropTask 12** |

Bold rows are negative controls: each one removes a guard from the model, and the check must fail.

## Ranked fixes

Commits in the Status column are on `feat/v0.6.0`, each with the test named beside it.

| # | Finding | Class | Severity | Fix | Proven by | Status |
|---|---|---|---|---|---|---|
| 1 | PLUGIN-GROUP | real | medium-high | peek with `waitid(WNOWAIT)` instead of reaping; `killpg` while the leader is unreaped; reap only in the reader tail | PluginGroupFixed 0 | fixed: 034239d9, 14203e7d (`shutdown_removes_the_group_when_the_leader_exits_on_eof`) |
| 2 | PLUGIN-HANDSHAKE | real | medium-low | an `Err` reply to a call for a run that is not Running | PluginSessionFixed, FixedFull 0 | fixed: 95653fb6 (`a_host_call_during_initialize_gets_an_rpc_error`) |
| 3 | APPPOS-ZOOM | real | low-medium | a per-window last normal frame, seeded from AppPosition | AppPositionFixed 0 | fixed on `fix/formal-app` (`a_zoomed_window_records_its_own_normal_frame`) |
| 4 | PI-STALE-EXITED | real, conditional | low | `self._events = None;` in `send` before "Starting pi…" (`ai_panel.rs:255`) | PiPanelFixed 0 | fixed: 86f7445f (`a_failed_pi_late_exit_leaves_the_next_start_alone`) |
| 5 | PLUGIN-QUIT | real, from reading the code | low | close every stdin, wait once, kill every group; cover runs still starting | not modeled | fixed: 9a7eb3f9 (`quit_gives_running_plugins_one_shared_grace`) |
| 6 | PI-STOP-NO-ESCALATION | robustness gap | low | a timer after Stop that calls `shutdown_client` | PiPanelStopFixed 0 | fixed: 86f7445f (`stop_shuts_down_a_pi_that_does_not_settle`) |
| 7 | FILTER-LEFTOVER | real | low | `killpg` once after a normal drain too | TextFilterFork shows the gap | fixed: 02bb815f (`a_filter_leaves_no_member_in_its_process_group`) |
| 8 | PI-NO-GROUP | accepted | low | documented at `lib.rs:595-596`; pi's tools are off (ADR 0012) | none | accepted |
| 9 | FILTER-STDERR-CAP | real, diagnostic only | low | drain stderr past 64 KiB and discard it | not modeled | fixed: 02bb815f (`a_filter_writing_200_kib_to_stderr_succeeds`) |

## 1. PLUGIN-GROUP: a plugin's children can survive Disable or quit

**Promise:** ADR 0020:69-72 and spec `10-plugins.md:84-88`. A stop or a kill takes every child,
and the kill repeats until the group is empty.

**Code:** three sites reap a leader that has already exited:

- `Shared::kill`'s `try_wait` (`client.rs:196`)
- the shutdown poll (`:451-453`)
- the reader tail (`:603`)

After that, `kill_group` refuses (`spawn.rs:65-71`) and `kill_group_again` (`client.rs:220-229`)
stops. The test `no_group_kill_follows_the_reap` (`client/tests.rs:512-530`) asserts the refusal,
not that the group died.

**Traces:**

- **(a)** PluginGroupExit 13 (trace 9) and ExitEnds 13 (trace 7):
  1. Fork, then LeaderExit.
  2. Kill reaps the zombie, with no `killpg`.
  3. ShutdownPoll, then WatchRepeat marks the group gone.
  4. The member lives on. If it holds stdout, `on_exit` never comes.
- **(b)** PluginGroupMiss 13 (trace 8): a kill misses a child that is still being forked, then a
  reap marks the group gone.

**Repro:** a `/bin/sh` plugin that runs `sleep 1000 >/dev/null &` and exits on stdin EOF. Disable
it; the `sleep` survives.

**Residual:** a child that calls `setsid` escapes the group.

## 2. PLUGIN-HANDSHAKE: a host call during start gets no reply

**Code:** the `Call` arm of `handle` returns without replying when `running()` is `None`
(`plugins.rs:1198-1203`). `running()` (`:377-384`) is `None` from `Run::Starting` (`:905-912`)
until `started_or_failed` (`:983-1018`).

**Traces:**

- PluginSessionHandshake 13 (trace 13): the call is dropped, and the run becomes Running with the
  call never answered.
- PluginSessionHandshakeSync 13 (trace 10): a plugin that waits for the reply is killed at the
  5 s deadline, and the run ends Failed.

**Fix:** an `Err` reply. The UI holds no plugin handle during start, so this needs a weak
responder in `on_call`, or an `Arc<Plugin>` kept in `Run::Starting`.

## 3. APPPOS-ZOOM: a zoomed window saves another window's frame

**Code:**

- `record` takes a zoomed window's frame from the previous record of *any* window
  (`app_position.rs:146-157`), or the screen frame when there is none.
- Placement starts at the default (`:47`) and is never seeded from config.xml.
- Zed reports zoom as Windowed (`gpui_macos window.rs:965-973`).

**Traces:**

- AppPositionZoom 12 (trace 4):
  1. Window 1 zooms at frame a.
  2. Window 2, at frame b, activates.
  3. Window 1 activates. The saved AppPosition is now b, maximized.
- AppPositionOpenZoomed 12 (at Init): `isMaximized` opens the first window zoomed, and its first
  record saves the screen frame.

## 4. PI-STALE-EXITED: a late Exited from the old pi hides "Starting pi…"

**Code:**

- A failed dispatch clears `client` and keeps `_events` (`ai_panel.rs:313-316`).
- `send` starts a new pi (`:255-288`).
- The old pi's Exited can arrive late, when a grandchild holds its stdout (`lib.rs:595-596`).
- `on_event` Exited (`:403-412`) then sets `running=false` and "pi stopped." during the start.

**Traces:**

- PiPanelStale 12 NoStaleEvent (trace 10).
- The same symptom on the Failed path is refuted by PiPanelStaleJoined 0: `Client::drop` joins
  the reader (`lib.rs:633-647`), and the events loop drains without yielding.

## 5. PLUGIN-QUIT: plugins don't all get shut down at quit (from reading the code)

Quit shuts Running plugins down one after another, each with a `SHUTDOWN_GRACE` of 100 ms
(`plugins.rs:572-608`, `:601-605`, `:132`). This happens inside GPUI's 200 ms `on_app_quit` budget
(Zed `gpui app.rs:80`, `:1310`).

Runs still starting are not shut down at all, and finding 1 compounds this.

## 6. PI-STOP-NO-ESCALATION: Stop never escalates

Stop only sends `abort` (`ai_panel.rs:492-506`). If pi never settles, `running` stays true and
Send stays hidden (`:780-791`). PiPanelStopHang 13 (trace 5). No spec sets a deadline for Stop.

## 7. FILTER-LEFTOVER: a filter's background job outlives the run

`kill_process_group` (`tessera_tools.rs:1466-1476`) runs only on the deadline, overflow and error
paths. A normal exit (`:1541-1602`) never signals the group.

TextFilterFork 12 (trace 6): a `cmd >/dev/null &` job outlives the run.

**Severity:** low. Shells behave the same, and MAC-FILTER-1 (`bbedit-features/spec.md:36-41`)
promises only bounds and an untouched buffer on error.

**Related:** the kill paths call `killpg` after `try_wait` has reaped the leader. That is correct
while the group still has members. When it is empty, the risk that the pid was reused is
negligible.

## 8. PI-NO-GROUP: Stop signals pi only (accepted)

`stop_child` signals only the pid (`pi_rpc lib.rs:475-482`, `:615-629`). This is documented at
`:595-596`.

## 9. FILTER-STDERR-CAP: a filter loses stderr past 64 KiB (not modeled)

`take(64 KiB)` (`tessera_tools.rs:1525`) drops the pipe. A filter still writing to stderr gets
SIGPIPE, and its message is truncated.

## Model artifacts fixed

- **PiPanel:**
  - added JoinsReader/JoinChan, because the drop joins the reader (`lib.rs:633-647`);
  - added uiBusy, because the events loop does not yield;
  - set uiBusy' in SendDispatchErr. This is a timing assumption: a task woken in a click handler
    runs before the next input.
- **PluginGroup:** Missable now needs a running leader, and the `~done` guard on ShutdownBegin is
  gone.
- **PluginSession:** added Stuck(g), so only a call that is never answered starves a sync plugin
  into its deadline.
- **AppPosition:** the first window records at open (`:49-50`), and zoom and move act on the
  active window.

## Invariants that hold

- **pi:**
  - NoOverlap: PiPanel, Fixed, StopFixed. The negative control NoGuard fails it.
  - NoOrphanChild and DroppedChildDies: PiPanel, Fixed.
  - NoStaleEvent, without a late Exited: StaleJoined.
  - AtMostOneEnd and EveryRequestEnds, with the fixes: Fixed, StopFixed.
- **Plugin group:**
  - NoKillAfterReap: every cfg.
  - StopTakesGroup and StopEnds, when the leader stays and no fork races: PluginGroup. The
    negative control NoRepeat fails.
- **Plugin session:**
  - AtMostOneResult, EveryRequestResolves and AtMostOneReply: PluginSession, FixedFull.
  - NoGrantToStoppedRun: PluginSession. The negative control NoCheck fails it.
  - OnePrompt: trivial at MaxCalls 1.
- **Text filter:**
  - NoStaleApply: the negative control NoGuard fails it.
  - ErrorLeavesBuffer and ErrorLeavesNoProcess.
  - EveryRunEnds: the negative control NoDeadline fails it.
- **AppPosition:** NoLostRecord, FlushHappens and QuitWritesFront. The negative control DropTask
  fails NoLostRecord.

## Not modeled, and open questions

- **PluginSession bound:** MaxGen 2, MaxCalls 1. The run at MaxGen 3, MaxCalls 2 was killed for
  low host memory, so a second openFile during a prompt (`:1375`) was not enumerated.
- **Not modeled:**
  - quit timing (finding 5)
  - setsid
  - the plugins' messages and ended events
  - pi's quit path
  - the filter at quit
  - the stderr cap
  - AppPosition's crash, which is stated as an invariant
  - the display UUID
  - the missing settings root
- **Open questions:**
  - Should a call made during Starting get an error reply, or be queued?
  - Can the zoom button of an inactive window zoom it without activating it?
