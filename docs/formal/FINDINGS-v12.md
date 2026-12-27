# Findings: v1.2 Formal Verification & Async State Machines (`install-proxy`, `find-session`, `preview-sync`)

Models checked with `everystate 0.4.1`:

```sh
EVERYSTATE=<everystate> docs/formal/check.sh
```

Total formal checks in `docs/formal/`: **106** (+9 new checks across 3 new models).

## Summary of New Models & Results

| Machine | Positive config (exit 0, distinct / generated) | Negative controls and findings (exit 12) |
|---|---|---|
| `install-proxy` | `InstallProxy` 6 / 10 | `MutSkipJoinOnWakeErr`, `MutTunnelAfterStop` |
| `find-session` | `FindSession` 17 / 36 | `MutNoGenCheck`, `MutOverlapReplace` |
| `preview-sync` | `PreviewSync` 49 / 113 | `MutStaleIndexClear`, `MutStaleNavOpen` |

## Formalized State Machines & Findings Resolved

### 1. `install-proxy` (`crates/agent_panel/src/install.rs`)

- **Refactored states**:
  - Replaced bare `Open::stopped: bool` with explicit `ProxyPhase { Running, Stopping, Stopped }`.
  - Added RAII `AcceptGuard` inside the accept thread so `ProxyPhase::Stopped` is entered unconditionally after the `TcpListener` drops.
- **Finding V12-1 (fixed)**: `EgressProxy::drop` previously skipped `accept.join()` whenever the self-wake `TcpStream::connect` returned an error (`MutSkipJoinOnWakeErr.cfg`, exit 12), leaving a narrow teardown race where `listener` remained bound briefly after `drop(proxy)` returned (`the_proxy_answers_403_to_anything_else_and_is_gone_when_dropped`). Switching to `connect_timeout` plus unconditional `accept.join()` guarantees the listener is unbound before `Drop` returns.
- **Negative control `MutTunnelAfterStop.cfg`**: Registers sockets without checking `ProxyPhase::Running` (`tunnel` registration guards prevent accepting sockets during/after `Stopping`).

### 2. `find-session` (`crates/tessera/src/find_window.rs`)

- **Refactored states**:
  - Replaced independent `FindDialog::replacing_in_files: bool` and untagged `find_in_files_task` with explicit `FilesSession { Idle, Searching { generation }, ReplacingInFiles }` + `next_search_gen: u64` and RAII `ReplaceSessionGuard`.
- **Finding V12-2 (fixed)**: A superseded `FindInFiles` task completing after another search or `ReplaceInFiles` had begun could previously clear session state or close/update the dialog for the wrong generation (`MutNoGenCheck.cfg`, exit 12). Checking `FilesSession::Searching { generation }` before mutating state or closing the dialog eliminates stale-search interference.
- **Negative control `MutOverlapReplace.cfg`**: Confirms `is_replacing_in_files()` refuses overlapping `ReplaceInFiles` runs.

### 3. `preview-sync` (`crates/agentnotes/src/preview/view.rs`)

- **Refactored states**:
  - Replaced scattered `index_generation`, `index_task`, and `nav_task` fields on `NotePreviewView` with explicit `IndexSync { Idle, Loading { generation, _task } }` and `NavSync { Idle, Resolving { generation, _task } }` enums.
- **Finding V12-3 (fixed)**: `reload_index` previously cleared `index_task = None` unconditionally even when superseded by a newer reload (`MutStaleIndexClear.cfg`, exit 12). Only clearing `IndexSync` on matching `generation` prevents a stale worker from resetting the active handle.
- **Finding V12-4 (fixed)**: `open_vault_target` and `open_markdown_link` previously lacked generation stamping on `nav_task` (`MutStaleNavOpen.cfg`, exit 12). Generation-checking `NavSync::Resolving { generation }` ensures only the latest clicked link navigates or triggers follow-up index reloads.
