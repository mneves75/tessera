# Close / Quit / Discarded-Untitled Rescue (`CloseRescue.tla`)

**Promise.** Every close/quit prompt sequence uses an explicit `PromptAll` state (`AskEach | SaveToAll | NoSaveToAll`), preserves discarded untitled documents via `rescue::Batch` before removing tabs, re-checks `stale_tabs` synchronously in the same update turn as `remove()` (resetting `PromptAll` to `AskEach` on stale re-prompts), and enters `ClosingOnQuit` through an RAII `ClosingGuard` so a panic/unwind inside `remove()` never leaks the active counter.

Model of `crates/tessera/src/commands/close.rs` (`Asking`, `PromptAll`, `ClosingOnQuit`, `ClosingGuard`, `rescue_and_close`, `stale_tabs`) and `crates/tessera/src/rescue.rs` (`Batch`, `BatchPhase`).

## Run

```sh
EVERYSTATE=<path to everystate 0.4.1> docs/formal/check.sh docs/formal/close-rescue
```

Observed (`everystate 0.4.1`, runner exit 0):

| Config | Purpose | Exit | Distinct / generated | Violated |
|---|---|---|---|---|
| `CloseRescue.cfg` | RAII `ClosingGuard` + `stale_tabs` + `PromptAll::AskEach` reset + rescue before close | 0 | 2,312 / 5,899 | |
| `MutLeakClosingGuard.cfg` | negative: omit RAII `ClosingGuard` on unwind inside `remove()` | 12 | 925 / 1,792 | `ClosingGuardBalanced` |
| `MutNoStaleCheck.cfg` | negative: skip `stale_tabs` check before removing tabs | 12 | 916 / 1,794 | `DirtyNeverClosedWithoutAnswer` |
| `MutKeepNoToAllOnStale.cfg` | negative: keep `SaveToAll`/`NoSaveToAll` across stale re-prompt | 12 | 933 / 1,811 | `NoSilentAutoDiscardAfterStale` |
| `MutCloseBeforeRescue.cfg` | negative: remove tabs before `rescue::Batch::preserve` | 12 | 105 / 165 | `NoUntitledSilentlyLost` |

## Invariants

| Invariant | Meaning |
|---|---|
| `ClosingGuardBalanced` | When close is idle or finished, `ClosingOnQuit.active = 0` |
| `NoUntitledSilentlyLost` | A dirty untitled document closed with No is preserved on disk before removal |
| `DirtyNeverClosedWithoutAnswer` | A dirty document is never removed unless explicitly discarded at its current version |
| `NoSilentAutoDiscardAfterStale` | Entering stale re-prompting always resets `PromptAll` to `AskEach` |
