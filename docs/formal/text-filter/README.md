# Unix Text Filters / Paste Using Filter: `TextFilter.tla`

## Promise

MAC-FILTER-1 (docs/specs/bbedit-features/spec.md:36-41):

- The selection, the whole document, or the clipboard is piped through a user-chosen command.
- Stdout is bounded at 16 MiB and the run at 15 s.
- The target range is replaced in one undo step.
- A non-zero exit shows stderr and leaves the buffer untouched.

The code adds:

- the edit lands only on the text that was filtered (version check, tessera_tools.rs:2027-2036);
- an isolated process group that a kill takes whole (:1466-1476, :1489).

There is no cancel. Several runs may be in flight on one document.

## State

| Variable | Code | Values |
|---|---|---|
| `ver`, `edits`, `closed` | the buffer's version, user edits, the editor/buffer dropped (weak upgrade fails, :2018) | |
| `st[r]` | run r: not started / try_wait loop / pipe drain / result back on UI / done | "idle" "polling" "draining" "result" "done" |
| `expVer[r]` | `expected_version` (:1994) | |
| `leader[r]`, `exitOk[r]` | the `/bin/sh -c` (or saved script) process; its exit status | "none" "run" "exited" "reaped" |
| `member[r]` | a background job the filter started in its group | "none" "holds" (keeps stdout) "free" (stdout closed) "dead" |
| `late[r]` | the shared deadline (:1532) passed | bool |
| `outcome[r]`, `applied[r]`, `killed[r]` | Ok/Err of `execute_filter_command`; the edit landed; `kill_process_group` ran | |
| `bad` | history: an edit landed on a version other than the one filtered | bool |

## Transitions

| Action | Rust | file:line |
|---|---|---|
| `Start` | `apply_prompt_tool` UnixFilter: read-only refused, text + snapshot, `expected_version`, spawn in `process_group(0)` | tessera_tools.rs:1938-2014 (:1994), :1486-1495 |
| `UserEdit`, `CloseDoc` | the user types, or closes the tab, while the filter runs | — |
| `LeaderExit` | the filter exits, success or not (not fair: it may hang) | — |
| `MemberExit` | the background job ends by itself (not fair) | — |
| `Tick` | `Instant::now() >= deadline` | :1532, :1543 |
| `Poll` | `try_wait` loop: exited → reaped, on to drain; deadline → `kill_process_group`, Err | :1533-1556 |
| `KillGroup` | `kill_process_group`: `killpg(pid, SIGKILL)`, `kill`, `wait` | :1466-1476 |
| `Drain` | `recv_timeout` with the time left on stdout then stderr; a holder of stdout keeps it open until the deadline kills the group; a non-zero exit → Err | :1557-1602 |
| `Apply` | `workspace.update_in`: Err → toast; closed → toast; read-only or version changed → toast; else one edit (`apply_view_edits` or `buffer.edit`) | :2015-2057 |

## Abstracted, and why

- Overflow (16 MiB, :1534, :1572) and read errors (:1551, :1560, :1582) are more ways to the
  same kill-and-Err branch. They are folded into `Poll` and `Drain` by the deadline branch.
- Text, encoding and format (`apply_view_edits`) are abstracted away. The model only needs to
  know whether the edit landed and on which version.
- `Apply` is a single atomic step. GPUI's foreground executor runs the whole `update_in` closure
  without interleaving.
- The 2 s login-PATH wait (:1996-2005) happens before the run and changes no state here.
- The 64 KiB stderr cap (:1525) is not modeled. The reader stops and drops the pipe, so a filter
  that writes more stderr gets SIGPIPE or EPIPE and ends with a signal or an error. Only the
  first 64 KiB of the message is shown, a diagnostic loss only.
- **Not modeled:**
  - quit while a filter runs. The background thread dies with the app, and the group gets EOF
    or SIGPIPE on its pipes but no SIGKILL.
  - `killpg` after the leader is reaped. When the group is already empty, the pid could
    in principle be reused by an unrelated group leader within the run.

## Commands and results

```
everystate -workers auto -json -config <cfg> TextFilter.tla      # everystate 0.4.12
```

| cfg | Checks | Expected | Exit | generated / distinct | depth / trace |
|---|---|---|---|---|---|
| TextFilter.cfg (Runs {1,2}, MaxEdits 1, fork, guard, deadline) | TypeOK NoStaleApply ErrorLeavesBuffer ErrorLeavesNoProcess, EveryRunEnds | 0 | 0 | 217632 / 61244 | 17 |
| TextFilterFork.cfg (finding FILTER-LEFTOVER) | DoneLeavesNoProcess | 12 | 12 | 5229 / 2293 | trace 6 |
| TextFilterNoGuard.cfg (negative: no version check) | NoStaleApply | 12 | 12 | 1000 / 493 | trace 7 |
| TextFilterNoDeadline.cfg (negative: no FILTER_TIMEOUT) | EveryRunEnds | 13 | 13 | 2481 / 1176 | trace 4 |

FILTER-LEFTOVER trace: Start (the filter starts a job with stdout closed) → LeaderExit →
Poll reaps → Drain (pipes closed) → Apply → done. The job is still running.
