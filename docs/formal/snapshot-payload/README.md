# Snapshot payload write / publish / retire (SnapshotPayload.tla)

**Promise.** At every step, including after a crash, `session.xml` names only payloads that exist
and hold the format it records. Its SES-EX-2 backup does the same for every payload except a clean
document's. No other document's payload is ever replaced or removed (SES-EX-1).

Only the payload protocol is modeled. The quit and close questions, and the single-flight
`busy`/`quitting` interplay, belong to `tools/verify_lifecycle_model.py`. Here one snapshot runs at
a time, as `busy` guarantees (`lifecycle.rs:941-944`).

## Run

```sh
EVERYSTATE=<path to everystate 0.4.1> docs/formal/check.sh docs/formal/snapshot-payload
```

Observed (2026-11-29, runner exit 0):

| Config | Purpose | Exit | Distinct / generated | Violated |
|---|---|---|---|---|
| SnapshotPayload.cfg | as shipped | 0 | 605450 / 1446171 | |
| SnapshotBackupStrict.cfg | backup names even clean payloads | 12 | 11383 / 27790 | BackupSoundStrict (accepted, lifecycle.rs:878-881) |
| MutRemoveBeforePublish.cfg | removal moved before the publish | 0 | 477588 / 1115735 | none: the on-disk name check alone protects |
| MutRemoveEarlyUnchecked.cfg | negative: early removal without the name check | 12 | 3567 / 7477 | PrimarySound |
| MutNoNameCheck.cfg | negative: removal without the name check | 12 | 15589 / 37259 | BackupSound |
| MutPrimaryOnlyForReplaced.cfg | negative: Replaced checked against the primary only | 12 | 15589 / 37168 | BackupSound |
| MutInPlaceOnFormatChange.cfg | negative: in-place write on a format change | 12 | 4617 / 10619 | PrimarySound |
| MutSeedOverwrite.cfg | negative: a new payload may take a taken name | 12 | 33 / 41 | OtherUntouched |

Bounds: one document D under test plus document E's payload `e`; payload names {e, n1, n2, n3};
2 edits, 2 format changes, one corruption of `session.xml`, one crash.

## Transitions

| Action | Code | Effect |
|---|---|---|
| Edit, FormatChange, Save | user | dirty / new recorded format / clean |
| Start | `take_snapshot` sync part :941-1027 (clean retire :983-990; in place vs new :1003-1011) | retire or make a job |
| Write | `write_payload` :2134-2162 (`write_private` settings.rs:409-452, `seed_private` :462-493); results :1047-1065 | payload on disk; map updated; Replaced retired |
| Bak | `write_session` step 1 :2100-2114 (`before_write`) | session.xml.bak := primary when it parses; failure -> `session_stale` :1075-1077 |
| Pri | :2126-2127 | atomic write of session.xml naming the map; failure -> stale, retired kept |
| Remove | `remove_payloads` :882-918, `named_payloads` :2064-2085 | remove retired not named (Clean: primary; Replaced: primary and backup; unparsable file: keep all) |
| Corrupt | another program / torn disk | session.xml no longer parses |
| Crash | process death | stop; everything on disk stays |

## Abstractions

- A payload's content is its format; the text is reduced to "holds the current text". Every
  settings-door write is atomic (stage, fsync, rename, folder fsync: settings.rs:581-600).
- `QuarantinePrimaryAndRestoreBackup` / `RestoreBackup` are folded into "the primary is rewritten".
  The launch-time reader (`session::load`, npp_core session.rs:484) is represented by the two
  soundness invariants, not modeled as a step.
- Rescue `Batch` (rescue.rs) and the async ordering of quit's own snapshot are not modeled: the
  Python lifecycle model covers them.
