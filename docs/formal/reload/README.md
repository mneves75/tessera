# Document reload (Reload.tla)

**Promise.** A reload replaces a buffer's unsaved text, or shows another program's bytes in a
buffer, only after that buffer's own Yes (VIEW-EXT-1) or when the bytes are Tessera's own; typing
during a reload is kept (ADR 0016), and twin buffers never cross authorizations (ADR 0018).

Two twin buffers A and B on one path; one external write, one Tessera save, two keystroke batches
and two questions per buffer (`TypeBudget = 2`, `AskBudget = 2`, trigger queue bounded at 4).

## Run

```sh
EVERYSTATE=<path to everystate 0.4.1> docs/formal/check.sh docs/formal/reload
```

Observed (2026-11-29, runner exit 0):

| Config | Purpose | Exit | Distinct / generated | Violated |
|---|---|---|---|---|
| Reload.cfg | with the proposed fix (`FixDirtyRecheck`) | 0 | 317904 / 940658 | |
| ReloadAsShipped.cfg | as shipped | 12 | 4031 / 7783 | NoUnaskedAdopt (finding R1, variant b) |
| ReloadAsShippedLoss.cfg | as shipped | 12 | 4031 / 7783 | NoSilentLoss (finding R1) |
| MutNoVersionGuard.cfg | negative: no `version == prev_version` guard | 12 | 5357 / 10632 | NoSilentLoss |
| MutNoTwinScope.cfg | negative: claim takes any twin's trigger | 12 | 526 / 844 | NoUnaskedAdopt |
| MutNoRefusal.cfg | negative: watched reloads never refused | 12 | 456 / 750 | NoUnaskedAdopt |

## States (per buffer)

| Variable | Values | Code |
|---|---|---|
| phase | idle, reading, applying | `reload_task` / `is_reloading` buffer.rs:1678 |
| watched, armed | flags | `Document` documents.rs:546-552 |
| trig | queue of (buffer, Armed/Watched) | `reload_triggers` documents.rs:860-882 |
| sched | Zed's reload task spawned, not yet polled | project.rs:4140-4143 |
| kind | the claim | `ReloadKind` documents.rs:844-857 |
| typedSince | version moved after `prev_version` | buffer.rs:1705, :1763 |

## Transitions

| Action | Code | Effect |
|---|---|---|
| ExtWrite | another program | disk = ext |
| Save(b) | `write_with_backup` fs.rs:220-382, `did_save` buffer.rs:1661 | disk = tess, b clean |
| Type(b) | editing; `edited` documents.rs:2304 | b dirty; withdraws a pending Yes's cover |
| FileUpdated(b) | `file_updated` buffer.rs:1829-1845; `watched()` documents.rs:2853-2862 | clean only: watched, Watched trigger unless armed, spawn the reload |
| ZedReload(b) | `reload_buffers` buffer_store.rs:886-895 calls `buffer.reload()`; `reload_impl` captures `prev_version` :1705, replaces `reload_task` :1706; `claim_reload_for` documents.rs:1138-1177 via fs.rs:1042-1050 | claim; may replace an in-flight reload |
| AskYes(b) | `reload_in_turn` external_change.rs:371; `reload` :448-461; `arm_reload` :569-580 | arm and reload in one update |
| AskNo(b) | external_change.rs:371-440 | known := disk |
| Read(b) | `Documents::reload` documents.rs:1245-1265 (claim), :1346-1359 (refusal); `read_failed` :2815-2851 | refused Watched read, or delivered |
| Apply(b) | buffer.rs:1760-1791; `Documents::reloaded` documents.rs:2248-2284 | adopt only if no typing since claim; clear armed/watched/triggers |

## Abstractions and assumptions

- Contents are names (base, ext, tess, typed); Forced (encoding) reloads, `kept_for` format
  handling, `drop_idle_reloads`, and the unclaimed `Fs::load_bytes` path
  (`claim_reload`, fs.rs:1558-1560; its Zed callers read images, yarn and agent caches, not
  documents) are not modeled.
- **Timing assumption.** While Zed's spawned reload is pending, the user cannot answer a question and
  no read completes for that buffer; only keystrokes interleave. Without it the model produced two
  counterexamples that need a person to answer a modal prompt, or a background read to finish,
  before a foreground task queued earlier is polled. Those were classified as model artifacts.
  A keystroke dispatched before that poll is allowed, because GPUI handles queued input on the
  same thread. That gap is finding R1, which is narrow but real.
- "Approval" means a Yes given for the text the buffer held at that moment. Keystrokes typed after the
  Yes are not covered.
