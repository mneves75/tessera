# safe_save write protocol (SafeSave.tla)

**Promise.** A save replaces exactly the file the document's bytes are based on, or changes nothing
and says so; neither the document's old bytes, another program's file nor the prior backup is lost
(ADR 0018, the one rule; ENC-SAVE-1, K1–K10).

Model of one call of `write_atomically_with_backup_with` (`crates/safe_save/src/lib.rs:1187-1255`)
and, with `WithBackup = FALSE`, `write_atomically_checking_revision` (`:783`, through
`resolve_and_write` `:1333`). Code read at the worktree's HEAD (572deb31 plus this branch's files;
no crate edits).

## Run

```sh
EVERYSTATE=<path to everystate 0.4.1> docs/formal/check.sh docs/formal/safe-save
```

`EXPECT` lists every configuration and its expected exit code. Observed (2026-11-29, runner exit 0):

| Config | Purpose | Exit | Distinct / generated states | Violated |
|---|---|---|---|---|
| SafeSave.cfg | swap volume, backup, prior backup, revision check | 0 | 250 / 336 | |
| SafeSaveNoBackup.cfg | no FILE-BACKUP-1 backup | 0 | 84 / 147 | |
| SafeSaveNoPrior.cfg | backup, none before | 0 | 220 / 306 | |
| SafeSaveNoSwap.cfg | volume without RENAME_SWAP, limit-7 promises left out | 0 | 320 / 469 | |
| SafeSavePowerFixed.cfg | power loss, with the proposed folder fsync | 0 | 746 / 1168 | |
| SafeSaveLimit7.cfg | no-swap: another program's file | 12 | 193 / 305 | NoRacerLoss (accepted, limit 7) |
| SafeSaveLimit7Bound.cfg | no-swap: what was replaced | 12 | 252 / 389 | OkReplacedBound (accepted, limit 7) |
| SafeSaveLimit7Edit.cfg | no-swap: in-place edit in the window | 12 | 254 / 391 | BackupIsWhatWasReplaced (accepted, limit 7) |
| SafeSaveLimit1.cfg | overwrite preference off | 12 | 170 / 255 | BackupIsWhatWasReplaced (accepted, limit 1) |
| SafeSavePostPublish.cfg | error after the rename | 12 | 157 / 240 | OldBytesKept (finding S1) |
| SafeSavePower.cfg | power loss, as shipped | 12 | 277 / 472 | DurableOk (finding S2) |
| SafeSaveNoSwapCrash.cfg | crash on a no-swap volume | 12 | 70 / 127 | BackupNameNeverEmpty (finding S3) |
| MutNoSwapCheck.cfg | negative control: no check of the swapped-out entry | 12 | 163 / 247 | OkReplacedBound |
| MutNoRestore.cfg | negative control: no `BackupCommit::restore` | 12 | 88 / 156 | PriorBackupSafe |
| conform k7-5-swap-undone.jsonl | trace of test `k7_5` | 0 | | conforms |
| conform ok-with-backup.jsonl | code walk, normal save with backup | 0 | | conforms |
| conform bad-ok-over-racer.jsonl | negative: "ok" after a racer | 20 | | rejected at line 8 |

Bounds: one save, `RacerBudget = 2` actions by another program, one crash, one power cut.

## States (`pc`)

| State | Meaning |
|---|---|
| resolve, validate, stage, recheck | before any visible change |
| bakStage, bakSwap / bakExcl / bakPark, bakPublish, bakPark2 | the backup is being published |
| swap, checkSwap (swap volume) / verify, rename (no swap) | the document is being published |
| written | the rename succeeded; post-publication steps |
| restore | `BackupCommit::restore` after a document error |
| done, crashed | final |

## Transitions

| Action | Code | Effect in the model |
|---|---|---|
| Resolve | `open_folder` lib.rs:2426-2440 (called :1199) | open folder or fail |
| Validate | `validate_write_target` :1366-1457 (identity :1413-1420, revision :1421-1427) | refuse unless the bound file at its revision |
| Stage | `stage_write` :1510-1592 (fsync :1575) | `.tessera-<uuid>/doc` holds the new bytes; fail drops it |
| Recheck | revision recheck :1594-1599 | refuse on an in-place edit |
| BakStage | `open_backup_folder` + `write_backup_from_open` :1079-1136 | stage a copy read from the source descriptor |
| BakSwap | `swap_staged(preserve_prior)` RENAME_SWAP / RENAME_EXCL :1681-1709, :1771-1779 | backup published, prior parked in the stage |
| BakExcl | `checked_rename` :1670-1677, :1774-1776 | first backup on a no-swap volume |
| BakPark | ENOTSUP + preserve_prior :1711-1720 | rename the prior backup into the stage (name empty) |
| BakPublish | :1740-1751 | publish, or put the prior back, or keep the stage |
| BakPark2 | :1753-1762 | park prior as `doc` for `BackupCommit`; on failure `keep` |
| Swap | `renameatx_np(RENAME_SWAP)` :1682 | whatever is at the name goes to the stage |
| CheckSwap | :1684-1705 | swapped-out entry must be the bound file; else undo, `FileChangedOnDisk` / `…KeptAside` |
| Verify | `verify_target` in `checked_rename` :1656-1667, :1764-1766 | identity + revision check (no swap) |
| Rename | `renameat` :1675 | replaces whatever is at the name now (limit 7 window) |
| Written | `seams.at(Step::Written)?`, `fstat(staged)?` :1781-1782; `Stage::drop` :2459-2494 | ok: stage drops old file; or error after publication (S1) |
| Restore | `BackupCommit::restore` :1019-1073, called :1240-1253 | put the prior backup back, unlink the new one |
| RacerReplace / RacerEdit / RacerDelete | another program | atomic save at the name, in-place rewrite, delete |
| Crash | process death | every completed syscall stays |
| FsFlush, PowerLoss | file system | an unsynced directory entry reverts on a power cut |

## Abstractions and what is not modeled

- Files are named by role ("old", "new", "racer", "bakPrior", "bakNew"), not inode numbers; byte
  contents are reduced to "old" or "edited" for the backup copy.
- Every syscall is atomic. Partial writes exist only inside the private stage, which the
  model treats as invisible until the rename (justified by `stage_write`'s fsync before the rename).
- Not modeled: the `within.rs` raw-root walks (ADR 0018 limits 8–10), folder-swap symlink races
  (the folder identity is checked at :1366-1380 and is equivalent to the entry checks modeled), the other
  program acting on the backup name, test-only seam failures other than `Step::Written`
  (`Step::Undoing`), free-space and ACL steps (they only refuse), and APFS ordering of data vs
  metadata under plain `fsync` (the model's power cut reverts only the directory entry).
- Power: only the document name is tracked for durability; the backup name has the same exposure.
- The conformance traces are **hand-derived**: no Rust helper was allowed, so
  `k7-5-swap-undone.jsonl` was written from `crates/safe_save/src/tests.rs:657-671` and
  `ok-with-backup.jsonl` from a walk of lib.rs:1187-1255. They show the model admits those runs; they
  do not prove the code took those steps.
