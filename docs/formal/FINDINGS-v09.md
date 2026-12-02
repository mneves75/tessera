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

## New findings (not fixed in Track C)

### V9-1: a note move can be durable before the list that excludes it

`NoteMove::cover` and `NoteMove::exclude` (`crates/notes_core/src/meta.rs`) save the list with
`save_locked`, which tolerates an unsynced folder, before the move. Now that the move itself is
synced (residual 8), a power cut after an unsynced list save can leave an excluded note durable at
its new, unlisted place. Proposed fix: `cover` and `exclude` use `save_locked_durably`, so the
move is refused before the file moves (`Failed { refused: true }` keeps the undo offered).

### V9-2: a new `.agentnotes` folder is not synced into the vault root

`meta_folder_made` creates `.agentnotes` with `mkdir` and does not fsync the vault root. The first
list saved into a fresh vault can be lost with its folder after a power cut, even when
`save_locked_durably` confirmed the list's own folder. The same holds for the Trash folder
(`run_workspace::private_trash`) and the import's note folders (`ensure_real_dir`). Proposed fix:
fsync the parent after each `mkdir` that created the folder, and treat a failure there as the list
being unconfirmed.

### V9-3: `run_workspace` ignores the new `unsynced` reports

`run_workspace::apply` trashes and restores notes through `trash_bound_into` and `restore_trashed`
and ignores `Trashed::unsynced` and `restore_trashed`'s `Some(reason)`. The folders are synced; a
failure is not shown to the user, unlike a write's `Saved::unsynced` (`apply.rs:219`).
