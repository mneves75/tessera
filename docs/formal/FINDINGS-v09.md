# Findings: v0.9.0 Track C (`library-undo`; durability residuals 8, 26, 35)

Model: `library-undo/LibraryUndo.tla`, checked with `everystate 0.4.1`. Run it with:

```sh
EVERYSTATE=<everystate> docs/formal/check.sh docs/formal/library-undo
```

## Results

| Machine | Positive config (exit 0, distinct states) | Negative controls and findings (exit 12) |
|---|---|---|
| `library-undo` | `LibraryUndo` 46 | `LibraryUndoAsShipped` (Residual 26); `MutPushOnTop` (rejected fix) |

## Findings, ranked by severity

### Residual 35 (fixed): an import could write a note before its exclusion list was durable

1. `notes_core::import_notes` (`crates/notes_core/src/import/mod.rs`) saved
   `.agentnotes/agent-exclude.json` through `PathList::save_locked` before the first note, but
   `save_locked` dropped the write's `Saved::unsynced`.
2. When the list folder's `fsync` failed, the import went on and wrote the notes; their folders'
   syncs could succeed. After a power cut, a flagged note could be on disk with the older list,
   unexcluded, and reach the next agent snapshot.

**Status: fixed.** `PathList::save_locked_durably` (`crates/notes_core/src/meta.rs`) returns
`MetaError::Unsynced` when the list is written but its folder's sync failed; the import uses it
for the list save before the first note and for the save that follows a note to a new name, and
stops before any note. The written list stays (it only adds exclusions). Verified by
`import::tests::an_unconfirmed_exclusion_list_stops_the_import_before_any_note` (fails against
v0.8.0's `save_locked`: the note is written).

Not covered: a `.agentnotes` folder the save creates (first list in a fresh vault) is made with
`mkdir` and the vault root is not synced, so its entry can still be lost in a power cut even when
the list's own folder sync succeeded (finding V9-2 below).

### Residual 26 (fixed): a Busy refusal consumed the library's undo

1. `Library::undo_last` (`crates/agentnotes/src/library.rs`) popped `Step::File(undo)` and
   dispatched `ops::undo` on a background thread.
2. `NoteMove::begin` refused with `MetaError::Busy` while a snapshot, an import or the CLI held
   `VaultLock`. The error became a notice, and nothing pushed the step back: the note stayed where
   it was, and Desfazer was no longer offered.

`LibraryUndoAsShipped.cfg` reproduces it in 5 states (`Rename(1)`, `TakeLock`, `UndoStart`,
`UndoBusy`; `UndoNeverLost` violated).

**Status: fixed.** `UndoStack` keeps the step on the stack, reserved, while its undo runs, and
blocks a second undo meanwhile. `ops::undo` returns `ops::Failed { refused }`: `refused` is true
for a failure before any list change was saved or any file moved (each operation's `prepare_*`
step). `Library::run` settles the reservation: the step leaves on success or on a failure after the
move started, and stays offered on a refusal. Verified by `LibraryUndo.cfg` (exit 0) and
`library::tests::an_undo_refused_while_the_vault_is_busy_stays_offered` (fails against v0.8.0:
the second Desfazer does nothing).

Rejected alternative: pop and push back on top after a refusal. `MutPushOnTop.cfg` shows a rename
made while the undo ran ends up below the refused step, so Desfazer then undoes the older
operation first (`NewestOnTop` violated, 6 states).

### Residual 8 (fixed): renames without a folder fsync

`safe_save::rename_bound`, `trash_bound_with` (behind `trash_bound` and `trash_bound_into`) and
`restore_trashed` (`crates/safe_save/src/lib.rs`) did not fsync the folders they changed.

**Status: fixed.** Each now syncs both folders after a successful move (`sync_folders`; one fsync
when a rename stays in one folder), each one tried, through the `Step::FolderSyncing` seam. A
failure comes after the move, so it never fails it: `rename_bound` returns `Saved` with
`unsynced`, `Trashed` carries `unsynced`, and `restore_trashed` returns `Ok(Some(reason))`. EINVAL
counts as nothing to sync, as in `write_into`. Agents Notes (`ops.rs`) and the editor's File ›
Rename (`crates/tessera/src/fs.rs`) log the failure. Verified by
`rename_bound_reports_a_folder_sync_failure_after_the_move` and
`a_move_to_the_trash_syncs_both_folders`, which exercise the shared `sync_at`; the restore's
own sync test was dropped in ticket 08 (`restore_trashed` and `sync_at` are at cognitive
complexity 3).

## Findings from Track C (`v1.0.0-beta` closure)

### V9-1 (fixed): a note move can be durable before the list that excludes it

`NoteMove::cover` and `NoteMove::exclude` (`crates/notes_core/src/meta.rs`) previously saved the
list with `save_locked`, which tolerates an unsynced folder, before the move. Now that the move
itself is synced (residual 8), a power cut after an unsynced list save could leave an excluded
note durable at its new, unlisted place.

**Status: fixed.** `NoteMove::exclude` (and `NoteMove::cover` through it) now saves with
`save_locked_durably`, taking `to` back out if the save wrote without confirming its folder so
a retry does not skip the save, and refusing the move before the file moves (`MetaError::Unsynced`,
reported as `Failed { refused: true }` so undo stays offered). Verified by `VaultMove.tla`
(`MutNoDurableCover.cfg` exit 12 -> `VaultMove.cfg` exit 0) and Rust tests
`notes_core::tests::a_note_move_waits_for_its_exclusion_to_be_durable` and
`notes_core::tests::a_note_move_into_a_listed_place_waits_for_the_list_to_be_durable`.

### V9-2 (fixed): a new `.agentnotes` folder is not synced into the vault root

`meta_folder_made` creates `.agentnotes` with `mkdir` and previously did not fsync the vault root.
The first list saved into a fresh vault could be lost with its folder after a power cut, even when
`save_locked_durably` confirmed the list's own folder. The same held for the Trash folder
(`run_workspace::private_trash`) and the import's note folders (`ensure_real_dir`).

**Status: fixed.** `meta_folder_made` (`crates/notes_core/src/meta.rs`) syncs the vault root via
`safe_save::sync_parent` when creating `.agentnotes` or when `sync_root` is true (used by
`save_locked_durably`), returning any root sync failure as `unsynced` so `save_locked_durably`
refuses with `MetaError::Unsynced`. `private_trash` (`crates/run_workspace/src/dir.rs`) syncs the
vault folder and propagates `unsynced` into `Trashed::unsynced`, and `ensure_real_dir`
(`crates/notes_core/src/import/mod.rs`) syncs each created folder into its parent and retries
unconfirmed folders on subsequent calls. Verified by
`notes_core::tests::a_durable_list_save_confirms_its_folder_in_the_vault_root`,
`run_workspace::tests::a_trash_folder_the_system_did_not_confirm_makes_its_note_unconfirmed`, and
`notes_core::import::tests::a_new_folder_the_system_did_not_confirm_makes_its_note_a_warning` (plus
`docs/formal/FINDINGS-v11.md`).

### V9-3 (fixed): `run_workspace` ignores the new `unsynced` reports

`run_workspace::apply` trashes and restores notes through `trash_bound_into` and `restore_trashed`
and previously ignored `Trashed::unsynced` and `restore_trashed`'s `Some(reason)`.

**Status: fixed.** `crates/run_workspace/src/apply.rs` surfaces `Trashed::unsynced` (from both
`ApplyReport` deletions and `Undo` trash-of-created-files) and `restore_trashed`'s `Ok(Some(reason))`
(also retaining trash context while unconfirmed) into `unconfirmed`. Verified by
`run_workspace::tests::aplicar_and_desfazer_report_trash_moves_the_system_did_not_confirm`,
`run_workspace::tests::desfazer_keeps_the_trash_context_of_an_unconfirmed_restore`, and
`run_workspace::tests::desfazer_reports_a_created_file_it_trashed_without_confirmation`.
