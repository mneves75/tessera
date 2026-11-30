# Findings: the save, reload and snapshot-payload models

Models: `safe-save/SafeSave.tla`, `reload/Reload.tla`, `snapshot-payload/SnapshotPayload.tla`,
checked with everystate 0.4.1. Run each folder with
`EVERYSTATE=<everystate> docs/formal/check.sh docs/formal/<folder>`; every line of its `EXPECT`
must match. Line numbers are at `572deb31` (v0.5.0).

## Results

| Machine | Positive configs (exit 0, distinct states) | Negative controls and findings (exit 12 unless noted) |
|---|---|---|
| `safe-save` | SafeSave 250, NoBackup 84, NoPrior 220, NoSwap 320, PowerFixed 746 | MutNoSwapCheck, MutNoRestore; Limit7 (×3), Limit1, PostPublish, Power, NoSwapCrash |
| `safe-save` conformance | `k7-5-swap-undone.jsonl` and `ok-with-backup.jsonl` conform (exit 0) | `bad-ok-over-racer.jsonl` rejected at line 8 (exit 20) |
| `reload` | Reload, with the fix below: 317,904 | MutNoVersionGuard, MutNoTwinScope, MutNoRefusal; AsShipped and AsShippedLoss (R1) |
| `snapshot-payload` | as shipped: 605,450 | MutRemoveEarlyUnchecked, MutNoNameCheck, MutPrimaryOnlyForReplaced, MutInPlaceOnFormatChange, MutSeedOverwrite; BackupStrict (accepted) |

`MutRemoveBeforePublish` passes (exit 0) on purpose. Even if retired payloads were removed before
the publish, the on-disk name check alone keeps every payload that is still named.

The conformance traces are hand-derived: one from `safe_save/src/tests.rs:657-671`, one from a
code walk. They show that the model admits those runs, not that the code took them.

## Findings, ranked by severity

### R1: a reload can silently overwrite a keystroke (real, low likelihood)

**Variant a, after a Tessera save.**

1. `ReloadNeeded` arrives for a clean buffer, and Zed starts the reload in a spawned task
   (`vendor/zed/project/src/project.rs:4140-4143`).
2. A key is typed before that task runs. `buffer.reload()` (`buffer_store.rs:893-895`) captures
   `prev_version` only when the task runs (`buffer.rs:1705`), so the typed key counts as part of
   the "before" version.
3. The claim is `Watched`, and it is not refused, because Tessera wrote those bytes
   (`crates/tessera/src/documents.rs:1258-1265`).

So the version guard passes, and the disk text replaces the keystroke.

**Variant b, after a Yes.**

1. The watcher event for the same external write arrives during the Yes reload, while the buffer
   is armed (`documents.rs:2858`).
2. The spawned reload replaces the Yes reload (`buffer.rs:1706`) and claims `Armed`.

A key typed after the Yes is lost.

**Status:** confirmed by code walk, not reproduced.

**Fix:** skip the `ReloadNeeded` reload when the buffer is dirty at the moment it calls
`reload()`, so VIEW-EXT-1 asks instead. The model passes with this fix. It is a vendored-project
patch, so it also needs a portability-ledger row.

**Repro sketch:** in a gpui test, save, emit `ReloadNeeded` (as `documents.rs:4892` does), type
one character before `run_until_parked`, then assert the character survives.

**Status: fixed** on `fix/formal-app`. Zed's `ReloadNeeded` arm reloads only while the buffer
is still not dirty when the task runs (`vendor/zed/project.patch`, portability-ledger row), so
VIEW-EXT-1 asks instead. Each variant has a test that fails on the parent:
`a_key_typed_before_the_watcher_reload_starts_is_kept` (a) and
`a_key_typed_after_yes_survives_a_late_watcher_reload` (b).

### S1: an error after the rename destroys the old bytes (real, very low likelihood)

**How it happens:**

1. The rename succeeds.
2. `seams.at(Step::Written)?` or `fstat(staged)?` then fails (`crates/safe_save/src/lib.rs:1781-1782`).
3. The stage drop unlinks the old file, which was marked removable at `:1707`.
4. `BackupCommit::restore` (`:1240-1251`, `:1036-1040`) puts the prior backup back and unlinks
   the new backup. That new backup was the only copy of the old bytes.

**Result:** the name holds the new bytes, the caller is told the save failed, and the old document
exists nowhere.

In production this needs `fstat` on an open descriptor to fail. No test covers it.

**Fix:** never return `Err` after the rename succeeds; take the identity before publishing.

**Status: fixed** in a436e516. `swap_staged` takes the written file's `stat`
before the rename and, once published, only re-reads it as a best effort. The test
`a_failure_after_publication_never_loses_the_old_bytes` fails on the parent: the old bytes are
gone and the caller is told `WriteFailed`.

### S2: a "Saved" document can revert after a power cut (real gap)

The document writer never fsyncs the folder after the rename. `lib.rs` fsyncs only the staged
file (`:1575`), while `settings.rs` does fsync its folder (`:599-600`, `:870-872`).

**Fix:** fsync the folder after publishing the document and the backup. The `SafeSavePowerFixed`
config confirms this fix.

**Status: fixed** in a436e516. `swap_staged`, which publishes both, fsyncs the folder after the
rename. That narrows the window and is no guarantee: a plain `fsync` can leave the rename in
the drive's cache, an SMB client reports success without sending it, and the error is ignored
because nothing could undo the rename (ENC-SAVE-1 step 5).

### S3: on a volume without swap, the prior backup can end up hidden (minor)

- **Crash:** a crash between `name -> stage/prior` and publishing the new backup
  (`lib.rs:1711-1751`) leaves the backup name empty. The prior backup survives inside
  `.tessera-*/prior`.
- **Failed park or restore-back:** a failed park (`:1753-1761`) or a failed restore-back
  (`:1744-1750`) keeps the prior backup but never reports where it is.

**Fix:** report the kept stage in those errors.

**Status: fixed** in a436e516 and c45e3b32. A failed put-back returns
`SaveError::NotPutBack { kept_at }`, and `BackupCommit::restore` names the entry the stage keeps,
recorded from the park rename's own result rather than looked up afterward. The crash case keeps
the prior backup in `.tessera-*/prior`, as before. Codex reviewed it in two rounds; round 2
came back scoped-clean.

## Accepted

- **Limit 7.** On a volume without swap, `checked_rename` can replace another program's file, or
  an in-place edit made after the check.
- **Limit 1.** With the overwrite check off, an in-place rewrite of the bound file is overwritten.
- **SES-EX-2.** The backup can name a removed payload of a clean document; `lifecycle.rs:878-881`
  accepts this.

## Model artifacts, fixed in the models

- **Impossible timing.** Three reload traces needed timing that cannot happen: someone answering
  a prompt, or a background read finishing, before an earlier-queued task runs. The reload model
  now lets only keystrokes interleave while a spawned reload is pending.
- **Power cut on the error path.** A power cut can revert the unsynced undo swap there. The error
  promises are now stated before a power cut, and this exposure falls under S2.
- **No-swap volumes.** Two promises fail there only through limit 7, so they moved to the Limit7
  configs.

## What holds within the bounds

- **safe-save:**
  - DocNeverVanishes
  - NoRacerLoss (swap volume)
  - OkReplacedBound
  - ErrLeavesDoc
  - PriorBackupSafe
  - PriorSurvivesCrash
  - OldBytesKept
  - BackupIsWhatWasReplaced
- **reload, with the fix:**
  - NoSilentLoss
  - NoUnaskedAdopt
  - twins never cross authorizations
- **snapshot payloads, as shipped:**
  - PrimarySound
  - BackupSound
  - OtherUntouched (SES-EX-1)

## Not modeled

- **safe-save:**
  - the `within.rs` walks (limits 8–10)
  - folder-swap symlink races
  - another program acting on the backup name
  - ACL and free-space refusals
  - APFS ordering of data against metadata
- **reload:**
  - Forced (encoding) reloads
  - `kept_for`
  - `drop_idle_reloads`
  - the unclaimed `Fs::load_bytes` path, whose Zed callers read images, yarn and agent caches,
    not documents
- **snapshot:**
  - quit, `busy`/`quitting` and rescue `Batch`; all of these are in `tools/verify_lifecycle_model.py`
  - the launch reader, which appears only as invariants

### S4: a failed undo of a swap reported "not saved" with the new bytes at the name (message only)

**How it happens:** the swap publishes the new bytes and takes out an entry that is not the bound
file (another program replaced it). The undo swap then fails, for example because the name was
removed in between. `swap_staged` keeps the taken-out entry in the stage and returns
`FileChangedOnDiskKeptAside`, while the name may hold the new bytes.

**Result:** no file is lost. The other program's file is in the stage that the error names
(`NoRacerLoss`), and the model already gives this path `result = "errKept"` with
`docName = "new"`, which `ErrLeavesDoc` (plain `err` only) deliberately does not cover. But the
variant's doc said nothing was written to the path, and its message said the document "was not
saved". Found by Codex (gpt-6.2-sol) reviewing a peer branch, 2026-11-30.

**Fix:** the doc and the message no longer claim either outcome. The message names the kept file
and asks the user to check the document before saving again. Outcomes, callers and the model are
unchanged.

**Status: fixed** in 0.6.0 (message and doc).
