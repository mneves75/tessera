# Agent Permission & Egress Proxy (`AgentPermission.tla`, `EgressProxy.tla`)

**Promise.**
1. **Permission prompt & policy (`AgentPermission.tla`):** A mode switch (`ToolKind::SwitchMode`) and any file change (`Edit`/`Delete`/`Move`) in `Mode::Perguntar` are always denied; `"Permitir uma vez"` (`AllowOnce`, never `AllowAlways`) answers only while the prompt's call kind, every location, and the whole raw input are unchanged since drawn; and `AgentRun::answer` re-judges the call before carrying out an approval.
2. **Egress proxy (`EgressProxy.tla`):** `EgressProxy` authenticates `Proxy-Authorization` and checks the allowed `CONNECT <host>:443` target *before* taking a `MAX_TUNNELS` slot, bounds total connections (`MAX_CONNECTIONS`) and tunnels (`MAX_TUNNELS`), and enforces a single wall-clock deadline (`PROXY_TIMEOUT`) across the whole `read_head` request so a trickling local client cannot hold a connection open indefinitely.

## Run

```sh
EVERYSTATE=<path to everystate 0.4.1> docs/formal/check.sh docs/formal/agent-permission
```

Observed (2026-12-01, runner exit 0):

| Config | Spec | Purpose | Exit | Distinct / generated | Violated |
|---|---|---|---|---|---|
| `AgentPermission.cfg` | `AgentPermission.tla` | policy + stale-click guard (`MaxReqs = 2`) | 0 | 44,586 / 607,004 | |
| `MutNoStaleCheck.cfg` | `AgentPermission.tla` | negative: disable `allow_seen` check | 12 | 6,549 / 32,363 | `NoStaleOrUnseenAllow` |
| `MutNoPolicyDeny.cfg` | `AgentPermission.tla` | negative: disable `policy::decide` denial | 12 | 1,657 / 10,194 | `NoDisallowedAllowed` |
| `MutNoJudgeOnAnswer.cfg` | `AgentPermission.tla` | negative: skip re-judging in `AgentRun::answer` | 12 | 396 / 684 | `NoDisallowedAllowed` |
| `MutAllowAlways.cfg` | `AgentPermission.tla` | negative: pick `AllowAlways` option | 12 | 1,553 / 9,372 | `NeverAllowAlways` |
| `EgressProxy.cfg` | `EgressProxy.tla` | auth-before-slot + single deadline (`MaxConns=2, MaxTunnels=1, Deadline=2`) | 0 | 4,992 / 11,296 | |
| `MutSlotBeforeAuth.cfg` | `EgressProxy.tla` | negative: take tunnel slot before auth/host check | 12 | 258 / 322 | `TunnelRequiresAuthAndHost` |
| `MutResetDeadline.cfg` | `EgressProxy.tla` | negative: reset `read_head` timeout per byte | 13 | 3,520 / 8,320 | `ReadingEventuallyFinishes` |

## Transitions (`AgentPermission.tla`)

| Action | Code | Effect |
|---|---|---|
| `SendRequest` | `AgentRun::decide` (`crates/agent_panel/src/store.rs:311-326`), `policy::decide` (`crates/agent_panel/src/policy.rs:40-49`) | Denies `SwitchMode` and `Edit`/`Delete`/`Move` in `Perguntar`; queues `AskUser` in `asking` |
| `MutateWaitingCall` | ACP `ToolCallUpdated` while request waits in `asking` | Agent updates call kind, locations, or raw input |
| `Render` | `PermissionView::render` (`crates/agent_panel/src/permission.rs:240-372`) | Sets `drawn` and disables `"Permitir uma vez"` (`shown = FALSE`) on change; enables on stable frame |
| `ClickAllow` | `PermissionView::allow_seen` (`crates/agent_panel/src/permission.rs:224-230`) | Answers `TRUE` only when `drawn == seen && prompt() == seen`; else redraws |
| `ClickDeny` | `PermissionView::deny` (`crates/agent_panel/src/permission.rs:216-220`) / `"Negar"` (`:355-357`) | Answers `FALSE` (always `Decision::Deny`) |
| `CarryOut` | `AgentRun::answer` (`crates/agent_panel/src/store.rs:296-309`), `carry_out` (`:347-371`), `policy::pick_option` (`crates/agent_panel/src/policy.rs:110-122`) | Re-judges `judge(id) != Deny`; allows via `AllowOnce` only |

## Transitions (`EgressProxy.tla`)

| Action | Code | Effect |
|---|---|---|
| `Accept` | `EgressProxy::start_with` accept loop (`crates/agent_panel/src/install.rs:194-224`) | Refuses with `503` past `MAX_CONNECTIONS` (32), else increments `live` and starts reading |
| `TickOrTrickle` | `read_head` deadline loop (`crates/agent_panel/src/install.rs:287-302`) | Single `Instant::now() + within` deadline; elapsed wall-clock advances monotonically toward `Deadline` |
| `ReadTimeout` | `read_head` `deadline.checked_duration_since` (`crates/agent_panel/src/install.rs:294-295`) | Closes timed-out reader and decrements `live` |
| `ProcessHead` | `tunnel` (`crates/agent_panel/src/install.rs:317-345`) | Checks `authorized` (`407`), `connect_target` (`403`), then acquires `MAX_TUNNELS` (16) slot |
| `CloseTunnel` | `tunnel` exit cleanup (`crates/agent_panel/src/install.rs:219-223`) | Removes socket entry and decrements `live` |
| `ProxyDrop` | `EgressProxy::drop` (`crates/agent_panel/src/install.rs:254-270`) | Sets `stopped = TRUE` and shuts down active sockets |
