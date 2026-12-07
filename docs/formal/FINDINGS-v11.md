# Findings: v1.1 Formal Verification & Durability (`vault-move` V9-1, `close-rescue`, `external-monitor`, `macro-playback`)

Models checked with `everystate 0.4.1`:

```sh
EVERYSTATE=<everystate> docs/formal/check.sh
```

Total formal checks in `docs/formal/`: **96** (up from 80 baseline: +1 in `vault-move`, +5 in `close-rescue`, +4 in `external-monitor`, +6 in `macro-playback`).

## Summary of Models & Results

| Machine | Positive config (exit 0, distinct / generated) | Negative controls and findings (exit 12) |
|---|---|---|
| `vault-move` | `VaultMove` 164 / 326 | `VaultMoveAsShipped` (Residual 25); `VaultMoveNoRollback` (V7-2); `MutNoLock`; `MutNoPreCover`; `MutNoDurableCover` (V9-1, 66 / 102) |
| `close-rescue` | `CloseRescue` 2,312 / 5,899 | `MutLeakClosingGuard` (925 / 1,792); `MutNoStaleCheck` (916 / 1,794); `MutKeepNoToAllOnStale` (933 / 1,811); `MutCloseBeforeRescue` (105 / 165) |
| `external-monitor` | `ExternalMonitor` 1,924 / 8,850 | `MutNoAppCleanupOnWindowClose` (32 / 41); `MutNoMonitorGeneration` (53 / 84); `MutQueueGuardNoGen` (101 / 205) |
| `macro-playback` | `MacroPlayback` 50 / 224 | `MutRecordDuringPlayback` (29 / 74); `MutSkipFlushOnStop` (9 / 14); `MutDoubleEndOnSuspendPanic` (41 / 125); `MutLeakPlaybackOnCancel` (30 / 76); `MutLeakHandingOnOnPanic` (7 / 10) |

## Part 1 — Closure of `FINDINGS-v09.md` (`V9-1`, `V9-2`, `V9-3`)

1. **V9-1 (fixed + formally verified in `VaultMove.tla`)**:
   - `NoteMove::cover` and `NoteMove::exclude` (`crates/notes_core/src/meta.rs`) save through `save_locked_durably` and roll back the unconfirmed destination entry on `MetaError::Unsynced`, refusing the move before any filesystem move runs.
   - `VaultMove.tla` now models `FolderSync` failures (`MoveCoverUnsynced`) and power cuts (`PowerCut`): `MutNoDurableCover.cfg` (`FixDurableCover = FALSE`) violates `ExcludedNoteStaysCovered` in 6 steps (exit 12), while `VaultMove.cfg` (`FixDurableCover = TRUE`) passes across 164 distinct states (exit 0).
   - Verified in Rust by `notes_core::tests::a_note_move_waits_for_its_exclusion_to_be_durable` and `notes_core::tests::a_note_move_into_a_listed_place_waits_for_the_list_to_be_durable`.
2. **V9-2 (fixed)**:
   - `meta_folder_made` (`crates/notes_core/src/meta.rs`) syncs the vault root via `safe_save::sync_parent` when `.agentnotes` is created or `sync_root` is requested, and `save_locked_durably` propagates a root sync failure as `MetaError::Unsynced`.
   - `run_workspace::private_trash` (`crates/run_workspace/src/dir.rs`) syncs the vault folder after creating/hardening `Trash/` and surfaces failures into `Trashed::unsynced`.
   - `ensure_real_dir` (`crates/notes_core/src/import/mod.rs`) syncs each newly created note folder into its parent via `sync_into_parent` (`safe_save::sync_parent`) and re-tries unconfirmed folders on subsequent calls, counting affected notes in `ImportReport::warnings`.
   - Verified in Rust by `notes_core::tests::a_durable_list_save_confirms_its_folder_in_the_vault_root`, `run_workspace::tests::a_trash_folder_the_system_did_not_confirm_makes_its_note_unconfirmed`, and `notes_core::import::tests::a_new_folder_the_system_did_not_confirm_makes_its_note_a_warning`.
3. **V9-3 (fixed)**:
   - `crates/run_workspace/src/apply.rs` surfaces `Trashed::unsynced` (from both `apply_one` deletions and `undo` trash-of-created-files) and `safe_save::restore_trashed`'s `Ok(Some(reason))` into `ApplyReport::unconfirmed` and `RunWorkspace::undo`'s returned `unconfirmed` list (retaining `trash_context` while a restore is unconfirmed).
   - Verified in Rust by `run_workspace::tests::aplicar_and_desfazer_report_trash_moves_the_system_did_not_confirm`, `run_workspace::tests::desfazer_keeps_the_trash_context_of_an_unconfirmed_restore`, and `run_workspace::tests::desfazer_reports_a_created_file_it_trashed_without_confirmation`.

## Part 2 — Formalized State Machines & Findings Discovered

### 1. `close-rescue` (`crates/tessera/src/commands/close.rs`, `crates/tessera/src/rescue.rs`)

- **Refactored states**:
  - Replaced independent `Asking::save_to_all` and `Asking::no_save_to_all` booleans with `PromptAll { AskEach, SaveToAll, NoSaveToAll }`.
  - Replaced bare `enter_closing_on_quit` / `cx.defer(leave_closing_on_quit)` with RAII `ClosingGuard` inside `with_closing_on_quit`.
  - Replaced `rescue::Batch::written` implicit lifecycle with explicit `BatchPhase { Prepared, Preserved { written }, Settled }` + `Drop` cleanup of uncommitted rescue files.
- **Finding V11-1 (fixed)**: If `remove()` panicked inside `close_windows_with_rescues` before `cx.defer(leave_closing_on_quit)` was scheduled (`MutLeakClosingGuard.cfg`, exit 12 in 8 steps), `ClosingOnQuit.active` leaked `> 0`, disabling `quit_on_empty` for the rest of the session. `ClosingGuard` restores the counter on unwind.

### 2. `external-monitor` (`crates/tessera/src/documents/external_change.rs`, `crates/tessera/src/commands/monitoring.rs`)

- **Refactored states**:
  - Replaced `WorkspaceQueue { running: bool, pending }` with `WorkspaceQueue::Running { generation, pending }` keyed by `PromptQueues { next_generation, by_workspace }`, and added generation checking to `QueueGuard::drop`.
  - Replaced `Monitoring(HashSet<EntityId>)` with `Monitoring { next_generation, active: HashMap<EntityId, MonitorPhase> }` where `MonitorPhase::Active { generation, capability: MonitorCapability }` tracks whether monitoring set `Capability::Read`, guarded by RAII `MonitorGuard` holding `AsyncApp`.
- **Finding V11-2 (fixed)**: Closing a window while monitoring a file failed `cx.update(|_, cx| stop(&buffer, cx))` because `cx` was an `AsyncWindowContext` bound to the closed window (`MutNoAppCleanupOnWindowClose.cfg`, exit 12 in 4 steps), leaving `Monitoring` populated and `Capability::Read` stuck on shared buffers. Switching `MonitorGuard` and cleanup to `AsyncApp` resolves this.
- **Finding V11-3 (fixed)**: Stopping and restarting View › Monitoring within the 250 ms `PERIOD` allowed the earlier polling loop to pass `monitored(id, cx)` and run concurrently with the new loop (`MutNoMonitorGeneration.cfg`, exit 12 in 5 steps). Checking `generation` exits superseded loops cleanly.
- **Finding V11-4 (fixed)**: `QueueGuard::drop` previously removed `PromptQueues` by `workspace` alone without matching `generation`, allowing a deferred cleanup from an exited task to clear a newer running queue (`MutQueueGuardNoGen.cfg`, exit 12 in 5 steps).

### 3. `macro-playback` (`crates/tessera/src/commands/macros.rs`, `crates/tessera/src/playback.rs`, `crates/tessera/src/panels/clipboard_history.rs`)

- **Refactored states**:
  - Replaced independent `Recorder::recording: bool`, `Recorder::pending_inputs`, and `Recorder::playing: usize` with `RecorderPhase::Idle | Recording { pending_inputs } | Playing { depth: NonZeroUsize }` + RAII `PlaybackGuard`.
  - Updated `UndoSteps::suspend` (`crates/tessera/src/playback.rs`) to remove the suspended buffer's opener from `open` before ending its transaction, and added `UndoSteps::resume` to re-insert it on `begin`.
  - Replaced bare `HANDING_ON.set(true)` / `HANDING_ON.set(false)` in `crates/tessera/src/panels/clipboard_history.rs` with RAII `HandingOnGuard` (`Drop`).
- **Finding V11-5 (fixed)**: `perform` (`IDM_MACRO_STARTRECORDINGMACRO` / `IDC_EDIT_TOGGLEMACRORECORDING`) did not check `playing > 0`, allowing recording to start while playback was running (`MutRecordDuringPlayback.cfg`, exit 12 in 6 steps). `RecorderPhase` makes simultaneous recording and playback unrepresentable.
- **Finding V11-6 (fixed)**: Cancelling a playback task at an `.await` skipped the post-`.await` `playing -= 1` update (`MutLeakPlaybackOnCancel.cfg`, exit 12 in 6 steps), permanently blocking future playback. `PlaybackGuard::drop` queues an async `leave_playing` cleanup (`cleanupPending` window until `FinishAsyncCleanup` runs) on cancellation.
- **Finding V11-7 (fixed)**: `UndoSteps::suspend` left `(buffer, opener)` inside `UndoSteps::open` while closing its transaction (`MutDoubleEndOnSuspendPanic.cfg`, exit 12 in 7 steps), so a panic during `dispatch_action` caused `UndoSteps::drop` to end an already-closed transaction.
- **Finding V11-8 (fixed)**: A panic inside `focused.dispatch_action` in `clipboard_history::copy_then_record` left `HANDING_ON` stuck `true`, permanently disabling clipboard history capture on that thread (`MutLeakHandingOnOnPanic.cfg`, exit 12 in 3 steps). `HandingOnGuard` resets `HANDING_ON` on unwind.
