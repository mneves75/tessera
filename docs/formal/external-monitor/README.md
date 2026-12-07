# External-Change Prompt Queue & Monitoring (`ExternalMonitor.tla`)

**Promise.** External-change detection (`WorkspaceQueue` in `crates/tessera/src/documents/external_change.rs`) and View › Monitoring (`Monitoring` in `crates/tessera/src/commands/monitoring.rs`) use explicit generation-tagged state enums and RAII cleanup guards so closing a workspace/window, deleting a file, or toggling monitoring rapidly can never leave `Capability::Read` stuck, spawn duplicate polling loops, or orphan/clobber a running workspace queue.

## Run

```sh
EVERYSTATE=<path to everystate 0.4.1> docs/formal/check.sh docs/formal/external-monitor
```

Observed (`everystate 0.4.1`, runner exit 0):

| Config | Purpose | Exit | Distinct / generated | Violated |
|---|---|---|---|---|
| `ExternalMonitor.cfg` | `AsyncApp` monitor cleanup + generation-tagged monitor & queue guards (shipped: disarms on clean drain) | 0 | | |
| `ExternalMonitorNoDisarm.cfg` | defense-in-depth proof: `FixQueueGuardGen` alone preserves `QueueMatchesWorker` even without disarming on clean drain | 0 | | |
| `MutNoAppCleanupOnWindowClose.cfg` | negative (as shipped): `AsyncWindowContext` fails on window close, leaving `Capability::Read` stuck | 12 | | `NoStuckReadOnlyCapability` |
| `MutNoMonitorGeneration.cfg` | negative (as shipped): stop+restart within 250 ms leaves superseded polling task active | 12 | | `NoStaleMonitorTask` |
| `MutQueueGuardNoGen.cfg` | negative vs `ExternalMonitorNoDisarm.cfg`: removes only `QueueGuard::drop` generation check | 12 | | `QueueMatchesWorker` |

## Invariants

| Invariant | Meaning |
|---|---|
| `NoStuckReadOnlyCapability` | When monitoring is off or its window closed, buffer capability returns to its pre-monitoring capability |
| `NoStaleMonitorTask` | A polling task from a stopped or superseded generation exits without reloading or stopping newer monitoring |
| `QueueMatchesWorker` | `WorkspaceQueue::Running` holds iff its matching worker generation is active, and `Idle` has zero pending items |
